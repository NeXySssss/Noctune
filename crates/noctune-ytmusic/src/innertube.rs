use std::collections::HashSet;
use std::sync::Arc;

use bytes::Bytes;
use chrono::Utc;
use parking_lot::RwLock;
use reqwest::Method;
use serde_json::{Value, json};
use url::Url;

use crate::error::{Result, YtMusicError};
use crate::models::{
    InnerTubeClientKind, YtAccountInfo, YtAlbum, YtAlbumRef, YtArtistDetail, YtArtistRef,
    YtHomeItem, YtHomeShelf, YtLikeStatus, YtLyrics, YtPlaylist, YtSearchResults, YtTrack,
    YtTrackCategory,
};
use crate::transport::YtGatewayRouter;

/// Minimal RFC 3174 SHA-1 implementation used solely for YouTube `SAPISIDHASH` header generation.
pub fn sha1_hex(data: &[u8]) -> String {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity(data.len() + 72);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDCu32),
                _ => (b ^ c ^ d, 0xCA62_C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }

        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = String::with_capacity(40);
    for h in [h0, h1, h2, h3, h4] {
        use std::fmt::Write;
        let _ = write!(&mut out, "{h:08x}");
    }
    out
}

pub fn compute_sapisidhash(sapisid: &str, origin: &str, timestamp_secs: i64) -> String {
    let payload = format!("{timestamp_secs} {sapisid} {origin}");
    let digest = sha1_hex(payload.as_bytes());
    format!("SAPISIDHASH {timestamp_secs}_{digest}")
}

pub fn compute_sapisid_authorization(
    raw_cookie: &str,
    sapisid_override: Option<&str>,
    origin: &str,
    timestamp_secs: i64,
) -> Option<String> {
    let sapisid = sapisid_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| extract_named_cookie(raw_cookie, "SAPISID"));
    let s1p = extract_named_cookie(raw_cookie, "__Secure-1PAPISID");
    let s3p = extract_named_cookie(raw_cookie, "__Secure-3PAPISID");

    let primary = sapisid
        .as_deref()
        .or(s3p.as_deref())
        .or(s1p.as_deref())?;

    let mut parts = Vec::with_capacity(3);
    parts.push(compute_sapisidhash(primary, origin, timestamp_secs));
    if let Some(ref v1p) = s1p {
        let digest = sha1_hex(format!("{timestamp_secs} {v1p} {origin}").as_bytes());
        parts.push(format!("SAPISID1PHASH {timestamp_secs}_{digest}"));
    }
    if let Some(ref v3p) = s3p {
        let digest = sha1_hex(format!("{timestamp_secs} {v3p} {origin}").as_bytes());
        parts.push(format!("SAPISID3PHASH {timestamp_secs}_{digest}"));
    }
    Some(parts.join(" "))
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct YtCookieAuth {
    pub raw_cookie: String,
    pub sapisid: Option<String>,
    pub oauth_bearer: Option<String>,
}

impl YtCookieAuth {
    pub fn from_cookie_str(raw: &str) -> Self {
        let trimmed = raw.trim().to_string();
        let sapisid = extract_sapisid_from_cookie(&trimmed);
        Self {
            raw_cookie: trimmed,
            sapisid,
            oauth_bearer: None,
        }
    }

    pub fn with_oauth_bearer(mut self, token: impl Into<String>) -> Self {
        let tok = token.into().trim().to_string();
        self.oauth_bearer = (!tok.is_empty()).then_some(tok);
        self
    }

    pub fn is_authenticated(&self) -> bool {
        !self.raw_cookie.is_empty() || self.oauth_bearer.is_some()
    }

    pub fn build_auth_headers(&self, origin: &str, timestamp_secs: i64) -> Vec<(String, String)> {
        let mut headers = Vec::new();
        if !self.raw_cookie.trim().is_empty() {
            headers.push(("Cookie".to_string(), self.raw_cookie.trim().to_string()));
        }
        if let Some(ref bearer) = self.oauth_bearer
            && !bearer.trim().is_empty()
        {
            headers.push((
                "Authorization".to_string(),
                format!("Bearer {}", bearer.trim()),
            ));
        } else if let Some(auth_val) = compute_sapisid_authorization(
            &self.raw_cookie,
            self.sapisid.as_deref(),
            origin,
            timestamp_secs,
        ) {
            headers.push(("Authorization".to_string(), auth_val));
            headers.push(("X-Goog-AuthUser".to_string(), "0".to_string()));
        }
        headers
    }
}

pub fn extract_named_cookie(raw_cookie: &str, target: &str) -> Option<String> {
    for part in raw_cookie.split(';') {
        let Some((name, val)) = part.trim().split_once('=') else {
            continue;
        };
        if name.trim() == target {
            let value = val.trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

pub fn extract_sapisid_from_cookie(raw_cookie: &str) -> Option<String> {
    extract_named_cookie(raw_cookie, "SAPISID")
        .or_else(|| extract_named_cookie(raw_cookie, "__Secure-3PAPISID"))
        .or_else(|| extract_named_cookie(raw_cookie, "__Secure-1PAPISID"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YtEndpointConfig {
    pub music_base_url: String,
    pub youtubei_base_url: String,
    pub hl: String,
    pub gl: String,
    pub client_version: String,
}

impl Default for YtEndpointConfig {
    fn default() -> Self {
        Self {
            music_base_url: "https://music.youtube.com".to_string(),
            youtubei_base_url: "https://youtubei.googleapis.com".to_string(),
            hl: "ru".to_string(),
            gl: "RU".to_string(),
            client_version: InnerTubeClientKind::WebRemix.client_version().to_string(),
        }
    }
}

impl YtEndpointConfig {
    pub fn with_mock_base(base_url: impl Into<String>) -> Self {
        let base = base_url.into().trim_end_matches('/').to_string();
        Self {
            music_base_url: base.clone(),
            youtubei_base_url: base,
            ..Default::default()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum YtSearchFilter {
    #[default]
    All,
    Songs,
    Videos,
    Albums,
    Artists,
    Playlists,
}

impl YtSearchFilter {
    pub const fn params(self) -> Option<&'static str> {
        match self {
            Self::All => None,
            Self::Songs => Some("EgWKAQIIAWoKEAMQBBAJEAoQBQ%3D%3D"),
            Self::Videos => Some("EgWKAQIQAWoKEAMQBBAJEAoQBQ%3D%3D"),
            Self::Albums => Some("EgWKAQIYAWoKEAMQBBAJEAoQBQ%3D%3D"),
            Self::Artists => Some("EgWKAQIgAWoKEAMQBBAJEAoQBQ%3D%3D"),
            Self::Playlists => Some("EgeKAQQoAEABagoQAxAEEAkQChAF"),
        }
    }
}

/// Extract a clean YouTube Music playlist ID from a URL (`music.youtube.com/playlist?list=...`)
/// or raw ID (`VLPL...`, `PL...`, `OLAK5uy_...`).
pub fn parse_playlist_id(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Ok(url) = Url::parse(trimmed) {
        if let Some((_, list_id)) = url.query_pairs().find(|(k, _)| k == "list") {
            let clean = list_id.trim();
            if !clean.is_empty() && !clean.contains(char::is_whitespace) {
                return Some(clean.strip_prefix("VL").unwrap_or(clean).to_string());
            }
        }
        return None;
    }

    if trimmed.contains(char::is_whitespace) {
        return None;
    }

    let stripped = trimmed.strip_prefix("VL").unwrap_or(trimmed);
    if stripped.len() >= 2
        && stripped
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        Some(stripped.to_string())
    } else {
        None
    }
}

pub struct YtMusicClient {
    router: Arc<YtGatewayRouter>,
    endpoints: YtEndpointConfig,
    auth: RwLock<Option<YtCookieAuth>>,
    visitor_data: RwLock<Option<String>>,
}

impl std::fmt::Debug for YtMusicClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("YtMusicClient")
            .field("music_base_url", &self.endpoints.music_base_url)
            .field("youtubei_base_url", &self.endpoints.youtubei_base_url)
            .field("has_visitor_data", &self.visitor_data.read().is_some())
            .finish()
    }
}

impl YtMusicClient {
    pub fn new(router: Arc<YtGatewayRouter>) -> Self {
        Self::with_endpoints(router, YtEndpointConfig::default())
    }

    pub fn with_endpoints(router: Arc<YtGatewayRouter>, endpoints: YtEndpointConfig) -> Self {
        Self {
            router,
            endpoints,
            auth: RwLock::new(None),
            visitor_data: RwLock::new(None),
        }
    }

    pub fn router(&self) -> &Arc<YtGatewayRouter> {
        &self.router
    }

    pub fn endpoints(&self) -> &YtEndpointConfig {
        &self.endpoints
    }

    pub fn set_auth(&self, auth: Option<YtCookieAuth>) {
        *self.auth.write() = auth;
    }

    pub fn set_visitor_data(&self, visitor_data: Option<String>) {
        *self.visitor_data.write() = visitor_data.filter(|s| !s.trim().is_empty());
    }

    pub fn cached_visitor_data(&self) -> Option<String> {
        self.visitor_data.read().clone()
    }

    pub async fn ensure_visitor_data(&self) -> Option<String> {
        if let Some(existing) = self.visitor_data.read().clone() {
            return Some(existing);
        }

        let headers = vec![
            (
                "User-Agent".to_string(),
                InnerTubeClientKind::WebRemix.user_agent().to_string(),
            ),
            (
                "Accept-Language".to_string(),
                format!("{};q=0.9,en;q=0.8", self.endpoints.hl),
            ),
        ];

        if let Ok(bytes) = self
            .router
            .fetch_bytes_routed(&self.endpoints.music_base_url, &headers)
            .await
            && let Ok(html) = std::str::from_utf8(&bytes)
            && let Some(vd) = extract_visitor_data_from_html(html)
        {
            *self.visitor_data.write() = Some(vd.clone());
            return Some(vd);
        }

        // Fallback: InnerTube visitor_id endpoint
        let url = format!(
            "{}/youtubei/v1/visitor_id?prettyPrint=false",
            self.endpoints.youtubei_base_url.trim_end_matches('/')
        );
        let body = json!({
            "context": {
                "client": {
                    "clientName": InnerTubeClientKind::WebRemix.client_name(),
                    "clientVersion": self.endpoints.client_version,
                    "hl": self.endpoints.hl,
                    "gl": self.endpoints.gl,
                }
            }
        });
        if let Ok(val) = self.post_raw(&url, &body, None).await
            && let Some(vd) = val
                .pointer("/responseContext/visitorData")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
        {
            let vd_str = vd.to_string();
            *self.visitor_data.write() = Some(vd_str.clone());
            return Some(vd_str);
        }

        None
    }

    async fn post_innertube(
        &self,
        endpoint: &str,
        payload: Value,
        visitor_override: Option<&str>,
    ) -> Result<Value> {
        let auth = self.auth.read().clone();
        self.post_innertube_with_auth(endpoint, payload, visitor_override, auth.as_ref())
            .await
    }

    async fn post_innertube_with_auth(
        &self,
        endpoint: &str,
        mut payload: Value,
        visitor_override: Option<&str>,
        auth_override: Option<&YtCookieAuth>,
    ) -> Result<Value> {
        let vd = match visitor_override.map(str::trim).filter(|s| !s.is_empty()) {
            Some(v) => Some(v.to_string()),
            None => self.ensure_visitor_data().await,
        };

        let client_ctx = json!({
            "clientName": InnerTubeClientKind::WebRemix.client_name(),
            "clientVersion": self.endpoints.client_version,
            "hl": self.endpoints.hl,
            "gl": self.endpoints.gl,
            "visitorData": vd.as_deref().unwrap_or(""),
        });

        if let Some(obj) = payload.as_object_mut() {
            obj.insert(
                "context".to_string(),
                json!({
                    "client": client_ctx,
                    "user": { "lockedSafetyMode": false }
                }),
            );
        }

        let url = format!(
            "{}/youtubei/v1/{}?prettyPrint=false",
            self.endpoints.music_base_url.trim_end_matches('/'),
            endpoint.trim_start_matches('/')
        );

        let val = self
            .post_raw_with_auth(&url, &payload, vd.as_deref(), auth_override)
            .await?;
        if let Some(new_vd) = val
            .pointer("/responseContext/visitorData")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            *self.visitor_data.write() = Some(new_vd.to_string());
        }
        Ok(val)
    }

    async fn post_raw(
        &self,
        url: &str,
        payload: &Value,
        visitor_data: Option<&str>,
    ) -> Result<Value> {
        let auth = self.auth.read().clone();
        self.post_raw_with_auth(url, payload, visitor_data, auth.as_ref())
            .await
    }

    async fn post_raw_with_auth(
        &self,
        url: &str,
        payload: &Value,
        visitor_data: Option<&str>,
        auth_override: Option<&YtCookieAuth>,
    ) -> Result<Value> {
        let origin = self.endpoints.music_base_url.trim_end_matches('/');
        let mut headers = vec![
            ("Content-Type".to_string(), "application/json".to_string()),
            (
                "User-Agent".to_string(),
                InnerTubeClientKind::WebRemix.user_agent().to_string(),
            ),
            ("Origin".to_string(), origin.to_string()),
            ("X-Origin".to_string(), origin.to_string()),
            ("Referer".to_string(), format!("{origin}/")),
            (
                "X-YouTube-Client-Name".to_string(),
                InnerTubeClientKind::WebRemix.client_id_header().to_string(),
            ),
            (
                "X-YouTube-Client-Version".to_string(),
                self.endpoints.client_version.clone(),
            ),
            (
                "Accept-Language".to_string(),
                format!("{};q=0.9,en;q=0.8", self.endpoints.hl),
            ),
        ];

        if let Some(vd) = visitor_data.filter(|s| !s.trim().is_empty()) {
            headers.push(("X-Goog-Visitor-Id".to_string(), vd.to_string()));
        }

        if let Some(auth) = auth_override {
            headers.extend(auth.build_auth_headers(origin, Utc::now().timestamp()));
        }

        let body_bytes = Bytes::from(
            serde_json::to_vec(payload)
                .map_err(|e| YtMusicError::InnerTubeError(e.to_string()))?,
        );
        let resp = self
            .router
            .send_routed(Method::POST, url, &headers, Some(body_bytes))
            .await?;

        let status = resp.status();
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            return Err(YtMusicError::Unauthorized(format!(
                "InnerTube HTTP {}",
                status.as_u16()
            )));
        }
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(YtMusicError::RateLimited("InnerTube HTTP 429".to_string()));
        }
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err(YtMusicError::NotFound(url.to_string()));
        }
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            let preview: String = text.chars().take(240).collect();
            return Err(YtMusicError::InnerTubeError(format!(
                "HTTP {}: {preview}",
                status.as_u16()
            )));
        }

        let text = resp.text().await?;
        serde_json::from_str(&text)
            .map_err(|e| YtMusicError::InnerTubeError(format!("invalid JSON: {e}")))
    }

    pub async fn search(&self, query: &str, filter: YtSearchFilter) -> Result<YtSearchResults> {
        let mut payload = json!({ "query": query });
        if let Some(params) = filter.params()
            && let Some(obj) = payload.as_object_mut()
        {
            obj.insert("params".to_string(), Value::String(params.to_string()));
        }
        let val = self.post_innertube("search", payload, None).await?;
        Ok(parse_search_response(&val, filter))
    }

    pub async fn search_versions(&self, artist: &str, title: &str) -> Result<Vec<YtTrack>> {
        let base_query = format!("{} {}", artist.trim(), title.trim()).trim().to_string();
        if base_query.is_empty() {
            return Ok(Vec::new());
        }

        let variant_query = format!("{base_query} live remix slowed acoustic");
        let (songs_res, videos_res, variants_res) = tokio::join!(
            self.search(&base_query, YtSearchFilter::Songs),
            self.search(&base_query, YtSearchFilter::Videos),
            self.search(&variant_query, YtSearchFilter::All),
        );

        let mut seen: HashSet<String> = HashSet::new();
        let mut out: Vec<YtTrack> = Vec::new();

        let mut push_tracks = |tracks: Vec<YtTrack>, force_video: bool| {
            for mut t in tracks {
                if t.video_id.is_empty() || !seen.insert(t.video_id.clone()) {
                    continue;
                }
                if force_video && t.category == YtTrackCategory::Song {
                    t.category = YtTrackCategory::classify(&t.title, true);
                }
                out.push(t);
            }
        };

        if let Ok(ref r) = songs_res {
            push_tracks(r.tracks.clone(), false);
        }
        if let Ok(r) = videos_res {
            push_tracks(r.videos, true);
            push_tracks(r.tracks, true);
        }
        if let Ok(r) = variants_res {
            push_tracks(r.tracks, false);
            push_tracks(r.videos, true);
        }

        if out.is_empty() {
            // Propagate error only if all three failed
            songs_res?;
        }

        Ok(out)
    }

    pub async fn get_artist(&self, browse_id: &str) -> Result<YtArtistDetail> {
        let clean_id = browse_id.trim().strip_prefix("yt:").unwrap_or(browse_id.trim());
        let val = self
            .post_innertube("browse", json!({ "browseId": clean_id }), None)
            .await?;
        parse_artist_response(clean_id, &val)
    }

    pub async fn get_album(&self, browse_id: &str) -> Result<YtAlbum> {
        let clean_id = browse_id.trim().strip_prefix("yt:").unwrap_or(browse_id.trim());
        let val = self
            .post_innertube("browse", json!({ "browseId": clean_id }), None)
            .await?;
        parse_album_response(clean_id, &val)
    }

    pub async fn get_playlist(&self, playlist_id_or_url: &str) -> Result<YtPlaylist> {
        let playlist_id = parse_playlist_id(playlist_id_or_url).ok_or_else(|| {
            YtMusicError::NotFound(format!("invalid YouTube playlist id/url: {playlist_id_or_url}"))
        })?;
        let browse_id = if playlist_id.starts_with("VL") {
            playlist_id.clone()
        } else {
            format!("VL{playlist_id}")
        };

        let val = self
            .post_innertube("browse", json!({ "browseId": browse_id }), None)
            .await?;
        let mut playlist = parse_playlist_response(&playlist_id, &browse_id, &val)?;

        let mut seen_ids: HashSet<String> =
            playlist.tracks.iter().map(|t| t.video_id.clone()).collect();
        let mut next_cont = playlist.continuation.clone();
        let mut pages = 0usize;

        while let Some(cont_token) = next_cont.take() {
            if pages >= 10 || playlist.tracks.len() >= 1000 {
                break;
            }
            pages += 1;
            let cont_val = self
                .post_innertube("browse", json!({ "continuation": cont_token }), None)
                .await?;
            let (more_tracks, following_cont) = parse_playlist_continuation(&cont_val);
            let mut added = 0usize;
            for t in more_tracks {
                if !t.video_id.is_empty() && seen_ids.insert(t.video_id.clone()) {
                    playlist.tracks.push(t);
                    added += 1;
                }
            }
            if added == 0 {
                break;
            }
            next_cont = following_cont;
        }
        playlist.continuation = next_cont;
        Ok(playlist)
    }

    pub async fn get_next_radio(
        &self,
        video_id: Option<&str>,
        playlist_id: Option<&str>,
        visitor_data_override: Option<&str>,
    ) -> Result<Vec<YtTrack>> {
        let mut payload = serde_json::Map::new();
        payload.insert("enablePersistentPlaylistPanel".to_string(), json!(true));
        payload.insert("isAudioOnly".to_string(), json!(true));
        if let Some(vid) = video_id.map(str::trim).filter(|s| !s.is_empty()) {
            payload.insert("videoId".to_string(), json!(vid));
            if playlist_id.is_none() {
                payload.insert("playlistId".to_string(), json!(format!("RDAMVM{vid}")));
            }
        }
        if let Some(pid) = playlist_id.map(str::trim).filter(|s| !s.is_empty()) {
            payload.insert("playlistId".to_string(), json!(pid));
        }

        let val = self
            .post_innertube("next", Value::Object(payload), visitor_data_override)
            .await?;
        Ok(parse_next_tracks(&val))
    }

    pub async fn get_track_meta(&self, video_id: &str) -> Result<Option<YtTrack>> {
        let tracks = self.get_next_radio(Some(video_id), None, None).await?;
        Ok(tracks.into_iter().find(|t| t.video_id == video_id))
    }

    pub async fn get_liked_songs(&self) -> Result<Vec<YtTrack>> {
        let pl = self.get_playlist("LM").await?;
        Ok(pl.tracks)
    }

    pub async fn get_library_playlists(&self) -> Result<Vec<YtPlaylist>> {
        let val = self
            .post_innertube("browse", json!({ "browseId": "FEmusic_liked_playlists" }), None)
            .await?;
        Ok(parse_library_playlists(&val))
    }

    pub async fn get_library_albums(&self) -> Result<Vec<YtAlbum>> {
        let val = self
            .post_innertube("browse", json!({ "browseId": "FEmusic_liked_albums" }), None)
            .await?;
        Ok(parse_library_albums(&val))
    }

    pub async fn get_library_artists(&self) -> Result<Vec<YtArtistDetail>> {
        let val = self
            .post_innertube(
                "browse",
                json!({ "browseId": "FEmusic_library_corpus_track_artists" }),
                None,
            )
            .await?;
        Ok(parse_library_artists(&val))
    }

    /// Fetch YouTube Music Home shelves (`FEmusic_home`), supplementing with Explore/Charts
    /// when guest/cold-start Home returns fewer than 2 shelves.
    pub async fn get_home_shelves(&self) -> Result<Vec<YtHomeShelf>> {
        let mut shelves = match self
            .post_innertube("browse", json!({ "browseId": "FEmusic_home" }), None)
            .await
        {
            Ok(val) => parse_home_shelves(&val),
            Err(first_err) => {
                let fallback = self
                    .post_innertube("browse", json!({ "browseId": "FEmusic_explore" }), None)
                    .await
                    .map_err(|_| first_err)?;
                parse_home_shelves(&fallback)
            }
        };

        if shelves.len() < 3
            && let Ok(explore) = self
                .post_innertube("browse", json!({ "browseId": "FEmusic_explore" }), None)
                .await
        {
            let mut seen_titles: HashSet<String> = shelves
                .iter()
                .map(|s| s.title.to_lowercase())
                .collect();
            for shelf in parse_home_shelves(&explore) {
                if seen_titles.insert(shelf.title.to_lowercase()) {
                    shelves.push(shelf);
                }
            }
        }
        Ok(shelves)
    }

    /// Fetch native YouTube Music lyrics via `next` (lyrics tab `MPLYt_...`) -> `browse`.
    pub async fn get_lyrics(&self, video_id: &str) -> Result<Option<YtLyrics>> {
        let vid = video_id.trim();
        if vid.is_empty() {
            return Ok(None);
        }
        let next_val = self
            .post_innertube(
                "next",
                json!({
                    "videoId": vid,
                    "isAudioOnly": true,
                    "enablePersistentPlaylistPanel": true,
                }),
                None,
            )
            .await?;
        let Some(lyrics_browse_id) = extract_lyrics_browse_id(&next_val) else {
            return Ok(None);
        };
        let browse_val = self
            .post_innertube("browse", json!({ "browseId": lyrics_browse_id }), None)
            .await?;
        Ok(parse_lyrics_response(&browse_val))
    }

    /// Sync track like/unlike/dislike status back to the authenticated YouTube Music account.
    pub async fn set_like_status(&self, video_id: &str, status: YtLikeStatus) -> Result<()> {
        let vid = video_id.trim();
        if vid.is_empty() {
            return Ok(());
        }
        let auth = self
            .auth
            .read()
            .clone()
            .filter(YtCookieAuth::is_authenticated)
            .ok_or_else(|| {
                YtMusicError::Unauthorized("YouTube Music session is not configured".into())
            })?;
        let endpoint = match status {
            YtLikeStatus::Like => "like/like",
            YtLikeStatus::Dislike => "like/dislike",
            YtLikeStatus::Indifferent => "like/removelike",
        };
        let _ = self
            .post_innertube_with_auth(
                endpoint,
                json!({ "target": { "videoId": vid } }),
                None,
                Some(&auth),
            )
            .await?;
        Ok(())
    }

    /// Verify the currently configured session and fetch the Google / YouTube Music profile.
    pub async fn get_account_info(&self) -> Result<YtAccountInfo> {
        let auth = self
            .auth
            .read()
            .clone()
            .filter(YtCookieAuth::is_authenticated)
            .ok_or_else(|| YtMusicError::Unauthorized("YouTube Music session is not configured".into()))?;
        self.get_account_info_with_auth(&auth).await
    }

    /// Verify an arbitrary candidate session against `account/account_menu` without mutating
    /// the active client credentials.
    pub async fn get_account_info_with_auth(&self, auth: &YtCookieAuth) -> Result<YtAccountInfo> {
        if !auth.is_authenticated() {
            return Err(YtMusicError::Unauthorized(
                "empty YouTube Music credentials".into(),
            ));
        }
        let val = self
            .post_innertube_with_auth("account/account_menu", json!({}), None, Some(auth))
            .await?;
        parse_account_menu(&val).ok_or_else(|| {
            YtMusicError::Unauthorized(
                "Сессия YouTube Music не авторизована или устарела".into(),
            )
        })
    }
}

fn extract_visitor_data_from_html(html: &str) -> Option<String> {
    for needle in [
        r#""VISITOR_DATA":""#,
        r#""visitorData":""#,
        r#"\"VISITOR_DATA\":\""#,
    ] {
        if let Some(pos) = html.find(needle) {
            let rest = &html[pos + needle.len()..];
            if let Some(end) = rest.find('"') {
                let candidate = rest[..end].trim_end_matches('\\');
                if !candidate.is_empty() && candidate.len() >= 8 {
                    return Some(candidate.to_string());
                }
            }
        }
    }
    None
}

fn join_runs_text(val: &Value) -> String {
    if let Some(s) = val.get("simpleText").and_then(Value::as_str) {
        return s.trim().to_string();
    }
    if let Some(runs) = val.get("runs").and_then(Value::as_array) {
        return runs
            .iter()
            .filter_map(|r| r.get("text").and_then(Value::as_str))
            .collect::<String>()
            .trim()
            .to_string();
    }
    String::new()
}

fn best_thumbnail_url(val: &Value) -> Option<String> {
    let thumbs = val
        .pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails")
        .or_else(|| val.pointer("/thumbnails"))
        .or_else(|| val.pointer("/thumbnail/thumbnails"))
        .and_then(Value::as_array)?;

    thumbs
        .iter()
        .max_by_key(|t| {
            let w = t.get("width").and_then(Value::as_u64).unwrap_or(0);
            let h = t.get("height").and_then(Value::as_u64).unwrap_or(0);
            w.saturating_mul(h)
        })
        .and_then(|t| t.get("url").and_then(Value::as_str))
        .map(|u| {
            if let Some(rest) = u.strip_prefix("//") {
                format!("https://{rest}")
            } else if let Some(rest) = u.strip_prefix("http://") {
                format!("https://{rest}")
            } else {
                u.to_string()
            }
        })
}

fn parse_duration_text(text: &str) -> Option<u64> {
    let t = text.trim();
    if t.is_empty() || !t.contains(':') {
        return None;
    }
    let parts: Vec<u64> = t.split(':').map(|p| p.trim().parse::<u64>().ok()).collect::<Option<Vec<_>>>()?;
    match parts.as_slice() {
        [m, s] => Some(m.saturating_mul(60).saturating_add(*s)),
        [h, m, s] => Some(
            h.saturating_mul(3600)
                .saturating_add(m.saturating_mul(60))
                .saturating_add(*s),
        ),
        _ => None,
    }
}

fn has_explicit_badge(item: &Value) -> bool {
    item.get("badges")
        .and_then(Value::as_array)
        .is_some_and(|badges| {
            badges.iter().any(|b| {
                b.pointer("/musicInlineBadgeRenderer/icon/iconType")
                    .and_then(Value::as_str)
                    == Some("MUSIC_EXPLICIT_BADGE")
            })
        })
}

fn extract_artists_and_album_from_runs(runs: &[Value]) -> (Vec<YtArtistRef>, Option<YtAlbumRef>, Option<u64>, Option<String>) {
    let mut artists = Vec::new();
    let mut album: Option<YtAlbumRef> = None;
    let mut duration_secs: Option<u64> = None;
    let mut views_text: Option<String> = None;

    for run in runs {
        let text = run.get("text").and_then(Value::as_str).unwrap_or("").trim();
        if text.is_empty() || text == "•" || text == "·" || text == "," || text == "&" {
            continue;
        }
        let browse_id = run
            .pointer("/navigationEndpoint/browseEndpoint/browseId")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let page_type = run
            .pointer("/navigationEndpoint/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
            .and_then(Value::as_str)
            .unwrap_or("");

        if page_type.contains("ALBUM")
            || browse_id.as_deref().is_some_and(|id| id.starts_with("MPREb"))
        {
            album = Some(YtAlbumRef {
                browse_id,
                title: text.to_string(),
                year: text.parse::<i32>().ok(),
                album_type: None,
            });
            continue;
        }
        if page_type.contains("ARTIST")
            || browse_id
                .as_deref()
                .is_some_and(|id| id.starts_with("UC") || id.starts_with("FEmusic"))
        {
            artists.push(YtArtistRef {
                browse_id,
                name: text.to_string(),
            });
            continue;
        }
        if let Some(d) = parse_duration_text(text) {
            duration_secs = Some(d);
            continue;
        }
        let lower = text.to_ascii_lowercase();
        if lower.contains("view") || lower.contains("просм") || lower.contains("прослуш") {
            views_text = Some(text.to_string());
            continue;
        }
        if !matches!(
            lower.as_str(),
            "song" | "video" | "песня" | "видео" | "трек" | "клип" | "single" | "ep" | "album"
        ) && artists.is_empty()
            && text.parse::<i32>().is_err()
        {
            artists.push(YtArtistRef {
                browse_id: None,
                name: text.to_string(),
            });
        }
    }

    (artists, album, duration_secs, views_text)
}

fn parse_responsive_track(item: &Value, is_video_section: bool) -> Option<YtTrack> {
    let flex_cols = item.get("flexColumns").and_then(Value::as_array)?;
    let title_runs = flex_cols
        .first()
        .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs"))
        .and_then(Value::as_array);
    let title = flex_cols
        .first()
        .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text"))
        .map(join_runs_text)
        .unwrap_or_default();

    let video_id = item
        .pointer("/playlistItemData/videoId")
        .and_then(Value::as_str)
        .or_else(|| {
            item.pointer("/overlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchEndpoint/videoId")
                .and_then(Value::as_str)
        })
        .or_else(|| {
            title_runs.and_then(|runs| {
                runs.iter().find_map(|r| {
                    r.pointer("/navigationEndpoint/watchEndpoint/videoId")
                        .and_then(Value::as_str)
                })
            })
        })
        .or_else(|| {
            item.pointer("/navigationEndpoint/watchEndpoint/videoId")
                .and_then(Value::as_str)
        })?
        .trim()
        .to_string();

    if video_id.is_empty() || title.is_empty() {
        return None;
    }

    let mut subtitle_runs: Vec<Value> = Vec::new();
    for col in flex_cols.iter().skip(1) {
        if let Some(runs) = col
            .pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs")
            .and_then(Value::as_array)
        {
            subtitle_runs.extend(runs.iter().cloned());
        }
    }
    let (artists, album, mut duration_secs, views_text) =
        extract_artists_and_album_from_runs(&subtitle_runs);

    if duration_secs.is_none()
        && let Some(fixed_cols) = item.get("fixedColumns").and_then(Value::as_array)
    {
        for col in fixed_cols {
            if let Some(txt) = col
                .pointer("/musicResponsiveListItemFixedColumnRenderer/text")
                .map(join_runs_text)
                && let Some(d) = parse_duration_text(&txt)
            {
                duration_secs = Some(d);
                break;
            }
        }
    }

    Some(YtTrack {
        video_id,
        category: YtTrackCategory::classify(&title, is_video_section),
        title,
        artists,
        album,
        duration_secs,
        cover_url: best_thumbnail_url(item),
        is_explicit: has_explicit_badge(item),
        views_text,
    })
}

fn parse_responsive_album(item: &Value) -> Option<YtAlbum> {
    let browse_id = item
        .pointer("/navigationEndpoint/browseEndpoint/browseId")
        .and_then(Value::as_str)?
        .to_string();
    let flex_cols = item.get("flexColumns").and_then(Value::as_array)?;
    let title = flex_cols
        .first()
        .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text"))
        .map(join_runs_text)?;
    if title.is_empty() {
        return None;
    }

    let mut subtitle_runs: Vec<Value> = Vec::new();
    for col in flex_cols.iter().skip(1) {
        if let Some(runs) = col
            .pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs")
            .and_then(Value::as_array)
        {
            subtitle_runs.extend(runs.iter().cloned());
        }
    }

    let (artists, _, _, _) = extract_artists_and_album_from_runs(&subtitle_runs);
    let mut year = None;
    let mut album_type = None;
    for r in &subtitle_runs {
        let t = r.get("text").and_then(Value::as_str).unwrap_or("").trim();
        if let Ok(y) = t.parse::<i32>()
            && (1900..=2100).contains(&y)
        {
            year = Some(y);
        }
        let lower = t.to_ascii_lowercase();
        if lower == "single" || lower == "сингл" {
            album_type = Some("single".to_string());
        } else if lower == "ep" {
            album_type = Some("ep".to_string());
        } else if lower == "album" || lower == "альбом" {
            album_type = Some("album".to_string());
        }
    }

    Some(YtAlbum {
        browse_id,
        title,
        artists,
        year,
        album_type,
        cover_url: best_thumbnail_url(item),
        tracks: Vec::new(),
    })
}

fn parse_responsive_artist(item: &Value) -> Option<YtArtistDetail> {
    let browse_id = item
        .pointer("/navigationEndpoint/browseEndpoint/browseId")
        .and_then(Value::as_str)?
        .to_string();
    let flex_cols = item.get("flexColumns").and_then(Value::as_array)?;
    let name = flex_cols
        .first()
        .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text"))
        .map(join_runs_text)?;
    if name.is_empty() {
        return None;
    }
    let subscribers = flex_cols
        .get(1)
        .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text"))
        .map(join_runs_text)
        .filter(|s| !s.is_empty());

    Some(YtArtistDetail {
        browse_id,
        name,
        cover_url: best_thumbnail_url(item),
        subscribers,
        top_tracks: Vec::new(),
        albums: Vec::new(),
        singles: Vec::new(),
    })
}

fn parse_responsive_playlist(item: &Value) -> Option<YtPlaylist> {
    let raw_browse_id = item
        .pointer("/navigationEndpoint/browseEndpoint/browseId")
        .and_then(Value::as_str)?
        .to_string();
    let playlist_id = raw_browse_id
        .strip_prefix("VL")
        .unwrap_or(&raw_browse_id)
        .to_string();
    let flex_cols = item.get("flexColumns").and_then(Value::as_array)?;
    let title = flex_cols
        .first()
        .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text"))
        .map(join_runs_text)?;
    if title.is_empty() {
        return None;
    }
    let author = flex_cols
        .get(1)
        .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text"))
        .map(join_runs_text)
        .filter(|s| !s.is_empty());

    Some(YtPlaylist {
        playlist_id,
        browse_id: raw_browse_id,
        title,
        author,
        cover_url: best_thumbnail_url(item),
        tracks: Vec::new(),
        continuation: None,
    })
}

fn parse_two_row_album(item: &Value, default_type: Option<&str>) -> Option<YtAlbum> {
    let browse_id = item
        .pointer("/navigationEndpoint/browseEndpoint/browseId")
        .and_then(Value::as_str)?
        .to_string();
    let title = item.get("title").map(join_runs_text)?;
    if title.is_empty() {
        return None;
    }
    let mut year = None;
    let mut album_type = default_type.map(ToString::to_string);
    if let Some(runs) = item.pointer("/subtitle/runs").and_then(Value::as_array) {
        for r in runs {
            let t = r.get("text").and_then(Value::as_str).unwrap_or("").trim();
            if let Ok(y) = t.parse::<i32>()
                && (1900..=2100).contains(&y)
            {
                year = Some(y);
            }
            let lower = t.to_ascii_lowercase();
            if lower == "single" || lower == "сингл" {
                album_type = Some("single".to_string());
            } else if lower == "ep" {
                album_type = Some("ep".to_string());
            } else if lower == "album" || lower == "альбом" {
                album_type = Some("album".to_string());
            }
        }
    }
    Some(YtAlbum {
        browse_id,
        title,
        artists: Vec::new(),
        year,
        album_type,
        cover_url: item
            .pointer("/thumbnailRenderer/musicThumbnailRenderer/thumbnail/thumbnails")
            .and_then(|_| best_thumbnail_url(&json!({ "thumbnails": item.pointer("/thumbnailRenderer/musicThumbnailRenderer/thumbnail/thumbnails") }))),
        tracks: Vec::new(),
    })
}

fn parse_two_row_playlist(item: &Value) -> Option<YtPlaylist> {
    let browse_id = item
        .pointer("/navigationEndpoint/browseEndpoint/browseId")
        .and_then(Value::as_str)?
        .to_string();
    let playlist_id = browse_id.strip_prefix("VL").unwrap_or(&browse_id).to_string();
    let title = item.get("title").map(join_runs_text)?;
    if title.is_empty() {
        return None;
    }
    let author = item
        .get("subtitle")
        .map(join_runs_text)
        .filter(|s| !s.is_empty());
    let cover_url = item
        .pointer("/thumbnailRenderer/musicThumbnailRenderer/thumbnail/thumbnails")
        .and_then(|t| best_thumbnail_url(&json!({ "thumbnails": t })));
    Some(YtPlaylist {
        playlist_id,
        browse_id,
        title,
        author,
        cover_url,
        tracks: Vec::new(),
        continuation: None,
    })
}

fn collect_shelves(val: &Value, out: &mut Vec<Value>) {
    match val {
        Value::Object(map) => {
            if let Some(shelf) = map.get("musicShelfRenderer") {
                out.push(shelf.clone());
            }
            if let Some(shelf) = map.get("musicPlaylistShelfRenderer") {
                out.push(shelf.clone());
            }
            if let Some(carousel) = map.get("musicCarouselShelfRenderer") {
                out.push(carousel.clone());
            }
            for child in map.values() {
                collect_shelves(child, out);
            }
        }
        Value::Array(arr) => {
            for child in arr {
                collect_shelves(child, out);
            }
        }
        _ => {}
    }
}

fn parse_search_response(val: &Value, filter: YtSearchFilter) -> YtSearchResults {
    let mut results = YtSearchResults::default();
    let mut shelves = Vec::new();
    collect_shelves(val, &mut shelves);

    for shelf in shelves {
        let shelf_title = shelf
            .get("title")
            .map(join_runs_text)
            .unwrap_or_default()
            .to_ascii_lowercase();
        let is_videos_shelf = filter == YtSearchFilter::Videos
            || shelf_title.contains("video")
            || shelf_title.contains("видео")
            || shelf_title.contains("клип");

        let Some(contents) = shelf.get("contents").and_then(Value::as_array) else {
            continue;
        };
        for entry in contents {
            let Some(item) = entry.get("musicResponsiveListItemRenderer") else {
                continue;
            };
            let page_type = item
                .pointer("/navigationEndpoint/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
                .and_then(Value::as_str)
                .unwrap_or("");
            let browse_id = item
                .pointer("/navigationEndpoint/browseEndpoint/browseId")
                .and_then(Value::as_str)
                .unwrap_or("");

            if filter == YtSearchFilter::Artists
                || page_type.contains("ARTIST")
                || browse_id.starts_with("UC")
            {
                if let Some(artist) = parse_responsive_artist(item) {
                    results.artists.push(artist);
                }
            } else if filter == YtSearchFilter::Albums
                || page_type.contains("ALBUM")
                || browse_id.starts_with("MPREb")
            {
                if let Some(album) = parse_responsive_album(item) {
                    results.albums.push(album);
                }
            } else if filter == YtSearchFilter::Playlists
                || page_type.contains("PLAYLIST")
                || browse_id.starts_with("VL")
                || browse_id.starts_with("PL")
            {
                if let Some(playlist) = parse_responsive_playlist(item) {
                    results.playlists.push(playlist);
                }
            } else if let Some(track) = parse_responsive_track(item, is_videos_shelf) {
                if is_videos_shelf || track.category == YtTrackCategory::Video {
                    results.videos.push(track);
                } else {
                    results.tracks.push(track);
                }
            }
        }
    }

    results
}

fn parse_artist_response(browse_id: &str, val: &Value) -> Result<YtArtistDetail> {
    let header = val
        .pointer("/header/musicImmersiveHeaderRenderer")
        .or_else(|| val.pointer("/header/musicVisualHeaderRenderer"))
        .or_else(|| val.pointer("/header/musicHeaderRenderer"));

    let name = header
        .and_then(|h| h.get("title"))
        .map(join_runs_text)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| YtMusicError::NotFound(format!("artist {browse_id} not found")))?;

    let cover_url = header.and_then(|h| {
        h.pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails")
            .and_then(|t| best_thumbnail_url(&json!({ "thumbnails": t })))
    });
    let subscribers = header
        .and_then(|h| {
            h.pointer("/subscriptionButton/subscribeButtonRenderer/subscriberCountText")
                .or_else(|| h.get("description"))
        })
        .map(join_runs_text)
        .filter(|s| !s.is_empty());

    let mut top_tracks = Vec::new();
    let mut albums = Vec::new();
    let mut singles = Vec::new();

    let mut shelves = Vec::new();
    collect_shelves(val, &mut shelves);
    for shelf in shelves {
        let shelf_title = shelf
            .pointer("/header/musicCarouselShelfBasicHeaderRenderer/title")
            .or_else(|| shelf.get("title"))
            .map(join_runs_text)
            .unwrap_or_default()
            .to_ascii_lowercase();
        let is_singles = shelf_title.contains("single") || shelf_title.contains("сингл");

        let Some(contents) = shelf.get("contents").and_then(Value::as_array) else {
            continue;
        };
        for entry in contents {
            if let Some(item) = entry.get("musicResponsiveListItemRenderer")
                && let Some(track) = parse_responsive_track(item, false)
            {
                top_tracks.push(track);
            } else if let Some(two_row) = entry.get("musicTwoRowItemRenderer")
                && let Some(mut alb) = parse_two_row_album(
                    two_row,
                    if is_singles { Some("single") } else { Some("album") },
                )
            {
                if alb.artists.is_empty() {
                    alb.artists.push(YtArtistRef {
                        browse_id: Some(browse_id.to_string()),
                        name: name.clone(),
                    });
                }
                if is_singles || alb.album_type.as_deref() == Some("single") {
                    singles.push(alb);
                } else {
                    albums.push(alb);
                }
            }
        }
    }

    Ok(YtArtistDetail {
        browse_id: browse_id.to_string(),
        name,
        cover_url,
        subscribers,
        top_tracks,
        albums,
        singles,
    })
}

fn parse_album_response(browse_id: &str, val: &Value) -> Result<YtAlbum> {
    let header = val
        .pointer("/header/musicDetailHeaderRenderer")
        .or_else(|| val.pointer("/header/musicResponsiveHeaderRenderer"));

    let title = header
        .and_then(|h| h.get("title"))
        .map(join_runs_text)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| YtMusicError::NotFound(format!("album {browse_id} not found")))?;

    let mut artists = Vec::new();
    let mut year = None;
    let mut album_type = None;
    if let Some(runs) = header.and_then(|h| h.pointer("/subtitle/runs")).and_then(Value::as_array) {
        let (a, _, _, _) = extract_artists_and_album_from_runs(runs);
        artists = a;
        for r in runs {
            let t = r.get("text").and_then(Value::as_str).unwrap_or("").trim();
            if let Ok(y) = t.parse::<i32>()
                && (1900..=2100).contains(&y)
            {
                year = Some(y);
            }
            let lower = t.to_ascii_lowercase();
            if lower == "single" || lower == "сингл" {
                album_type = Some("single".to_string());
            } else if lower == "ep" {
                album_type = Some("ep".to_string());
            } else if lower == "album" || lower == "альбом" {
                album_type = Some("album".to_string());
            }
        }
    }

    let cover_url = header.and_then(|h| {
        h.pointer("/thumbnail/croppedSquareThumbnailRenderer/thumbnail/thumbnails")
            .or_else(|| h.pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails"))
            .and_then(|t| best_thumbnail_url(&json!({ "thumbnails": t })))
    });

    let mut tracks = Vec::new();
    let mut shelves = Vec::new();
    collect_shelves(val, &mut shelves);
    for shelf in shelves {
        let Some(contents) = shelf.get("contents").and_then(Value::as_array) else {
            continue;
        };
        for entry in contents {
            if let Some(item) = entry.get("musicResponsiveListItemRenderer")
                && let Some(mut track) = parse_responsive_track(item, false)
            {
                if track.artists.is_empty() {
                    track.artists = artists.clone();
                }
                if track.album.is_none() {
                    track.album = Some(YtAlbumRef {
                        browse_id: Some(browse_id.to_string()),
                        title: title.clone(),
                        year,
                        album_type: album_type.clone(),
                    });
                }
                if track.cover_url.is_none() {
                    track.cover_url = cover_url.clone();
                }
                tracks.push(track);
            }
        }
    }

    Ok(YtAlbum {
        browse_id: browse_id.to_string(),
        title,
        artists,
        year,
        album_type,
        cover_url,
        tracks,
    })
}

fn extract_continuation_token(val: &Value) -> Option<String> {
    if let Some(token) = val
        .pointer("/continuations/0/nextContinuationData/continuation")
        .and_then(Value::as_str)
    {
        return Some(token.to_string());
    }
    if let Some(arr) = val.as_array() {
        for item in arr {
            if let Some(t) = extract_continuation_token(item) {
                return Some(t);
            }
        }
    } else if let Some(obj) = val.as_object() {
        if let Some(token) = obj
            .get("continuationItemRenderer")
            .and_then(|r| r.pointer("/continuationEndpoint/continuationCommand/token"))
            .and_then(Value::as_str)
        {
            return Some(token.to_string());
        }
        for child in obj.values() {
            if let Some(t) = extract_continuation_token(child) {
                return Some(t);
            }
        }
    }
    None
}

fn parse_playlist_response(
    playlist_id: &str,
    browse_id: &str,
    val: &Value,
) -> Result<YtPlaylist> {
    let header = val
        .pointer("/header/musicDetailHeaderRenderer")
        .or_else(|| val.pointer("/header/musicEditablePlaylistDetailHeaderRenderer/header/musicDetailHeaderRenderer"))
        .or_else(|| val.pointer("/header/musicResponsiveHeaderRenderer"));

    let title = header
        .and_then(|h| h.get("title"))
        .map(join_runs_text)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            val.pointer("/microformat/microformatDataRenderer/title")
                .and_then(Value::as_str)
                .map(ToString::to_string)
        })
        .ok_or_else(|| YtMusicError::NotFound(format!("playlist {playlist_id} not found")))?;

    let author = header
        .and_then(|h| h.get("subtitle"))
        .map(join_runs_text)
        .filter(|s| !s.is_empty());

    let cover_url = header.and_then(|h| {
        h.pointer("/thumbnail/croppedSquareThumbnailRenderer/thumbnail/thumbnails")
            .or_else(|| h.pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails"))
            .and_then(|t| best_thumbnail_url(&json!({ "thumbnails": t })))
    });

    let mut tracks = Vec::new();
    let mut continuation = None;
    let mut shelves = Vec::new();
    collect_shelves(val, &mut shelves);
    for shelf in shelves {
        if continuation.is_none() {
            continuation = extract_continuation_token(&shelf);
        }
        let Some(contents) = shelf.get("contents").and_then(Value::as_array) else {
            continue;
        };
        for entry in contents {
            if let Some(item) = entry.get("musicResponsiveListItemRenderer")
                && let Some(track) = parse_responsive_track(item, false)
            {
                tracks.push(track);
            }
        }
    }

    if continuation.is_none() {
        continuation = extract_continuation_token(val);
    }

    Ok(YtPlaylist {
        playlist_id: playlist_id.to_string(),
        browse_id: browse_id.to_string(),
        title,
        author,
        cover_url,
        tracks,
        continuation,
    })
}

fn parse_playlist_continuation(val: &Value) -> (Vec<YtTrack>, Option<String>) {
    let mut tracks = Vec::new();
    let mut seen = HashSet::new();

    fn walk_items(node: &Value, tracks: &mut Vec<YtTrack>, seen: &mut HashSet<String>) {
        match node {
            Value::Object(map) => {
                if let Some(item) = map.get("musicResponsiveListItemRenderer")
                    && let Some(track) = parse_responsive_track(item, false)
                    && seen.insert(track.video_id.clone())
                {
                    tracks.push(track);
                }
                for child in map.values() {
                    walk_items(child, tracks, seen);
                }
            }
            Value::Array(arr) => {
                for child in arr {
                    walk_items(child, tracks, seen);
                }
            }
            _ => {}
        }
    }

    walk_items(val, &mut tracks, &mut seen);
    let cont = extract_continuation_token(val);
    (tracks, cont)
}

fn parse_next_tracks(val: &Value) -> Vec<YtTrack> {
    let mut tracks = Vec::new();
    let mut seen = HashSet::new();

    fn walk(node: &Value, tracks: &mut Vec<YtTrack>, seen: &mut HashSet<String>) {
        match node {
            Value::Object(map) => {
                if let Some(panel_item) = map.get("playlistPanelVideoRenderer")
                    && let Some(vid) = panel_item.get("videoId").and_then(Value::as_str)
                    && !vid.is_empty()
                    && seen.insert(vid.to_string())
                {
                    let title = panel_item
                        .get("title")
                        .map(join_runs_text)
                        .unwrap_or_default();
                    let runs = panel_item
                        .pointer("/longBylineText/runs")
                        .or_else(|| panel_item.pointer("/shortBylineText/runs"))
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let (artists, album, _, _) = extract_artists_and_album_from_runs(&runs);
                    let duration_secs = panel_item
                        .get("lengthText")
                        .map(join_runs_text)
                        .and_then(|s| parse_duration_text(&s));
                    let cover_url = panel_item
                        .pointer("/thumbnail/thumbnails")
                        .and_then(|t| best_thumbnail_url(&json!({ "thumbnails": t })));
                    if !title.is_empty() {
                        tracks.push(YtTrack {
                            video_id: vid.to_string(),
                            category: YtTrackCategory::classify(&title, false),
                            title,
                            artists,
                            album,
                            duration_secs,
                            cover_url,
                            is_explicit: has_explicit_badge(panel_item),
                            views_text: None,
                        });
                    }
                }
                for child in map.values() {
                    walk(child, tracks, seen);
                }
            }
            Value::Array(arr) => {
                for child in arr {
                    walk(child, tracks, seen);
                }
            }
            _ => {}
        }
    }

    walk(val, &mut tracks, &mut seen);
    tracks
}

fn parse_library_playlists(val: &Value) -> Vec<YtPlaylist> {
    let mut playlists = Vec::new();
    let mut seen = HashSet::new();

    fn walk(node: &Value, playlists: &mut Vec<YtPlaylist>, seen: &mut HashSet<String>) {
        match node {
            Value::Object(map) => {
                if let Some(item) = map.get("musicTwoRowItemRenderer")
                    && let Some(pl) = parse_two_row_playlist(item)
                    && seen.insert(pl.playlist_id.clone())
                {
                    playlists.push(pl);
                }
                if let Some(item) = map.get("musicResponsiveListItemRenderer")
                    && let Some(pl) = parse_responsive_playlist(item)
                    && seen.insert(pl.playlist_id.clone())
                {
                    playlists.push(pl);
                }
                for child in map.values() {
                    walk(child, playlists, seen);
                }
            }
            Value::Array(arr) => {
                for child in arr {
                    walk(child, playlists, seen);
                }
            }
            _ => {}
        }
    }

    walk(val, &mut playlists, &mut seen);
    playlists
}

pub fn parse_account_menu(val: &Value) -> Option<YtAccountInfo> {
    let mut header_node: Option<&Value> = None;
    let mut saw_upsell_premium = false;
    let mut saw_paid_membership = false;

    fn walk<'a>(
        node: &'a Value,
        header_node: &mut Option<&'a Value>,
        saw_upsell: &mut bool,
        saw_paid: &mut bool,
    ) {
        match node {
            Value::Object(map) => {
                if header_node.is_none()
                    && let Some(hdr) = map.get("activeAccountHeaderRenderer")
                {
                    *header_node = Some(hdr);
                }
                if let Some(link) = map.get("compactLinkRenderer") {
                    let icon_type = link
                        .pointer("/icon/iconType")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let title = link
                        .get("title")
                        .map(join_runs_text)
                        .unwrap_or_default()
                        .to_lowercase();
                    if icon_type == "UNLIMITED"
                        && (title.contains("оформить")
                            || title.contains("get music premium")
                            || title.contains("try")
                            || title.contains("upgrade"))
                    {
                        *saw_upsell = true;
                    } else if icon_type == "MONETIZATION_ON"
                        || title.contains("платные подписки")
                        || title.contains("paid memberships")
                        || title.contains("управление подпиской")
                    {
                        *saw_paid = true;
                    }
                }
                for child in map.values() {
                    walk(child, header_node, saw_upsell, saw_paid);
                }
            }
            Value::Array(arr) => {
                for child in arr {
                    walk(child, header_node, saw_upsell, saw_paid);
                }
            }
            _ => {}
        }
    }

    walk(val, &mut header_node, &mut saw_upsell_premium, &mut saw_paid_membership);

    let hdr = header_node?;
    let name = hdr
        .get("accountName")
        .map(join_runs_text)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())?;
    let handle = hdr
        .get("channelHandle")
        .or_else(|| hdr.get("email"))
        .map(join_runs_text)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let avatar_url = hdr.get("accountPhoto").and_then(best_thumbnail_url);
    let is_premium = saw_paid_membership && !saw_upsell_premium;

    Some(YtAccountInfo {
        name,
        handle,
        avatar_url,
        is_premium,
    })
}

fn parse_two_row_track(item: &Value) -> Option<YtTrack> {
    let vid = item
        .pointer("/navigationEndpoint/watchEndpoint/videoId")
        .or_else(|| {
            item.pointer(
                "/thumbnailOverlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchEndpoint/videoId",
            )
        })
        .and_then(Value::as_str)?
        .trim()
        .to_string();
    if vid.is_empty() {
        return None;
    }
    let title = item.get("title").map(join_runs_text).unwrap_or_default();
    if title.is_empty() {
        return None;
    }
    let runs = item
        .pointer("/subtitle/runs")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let (mut artists, album, duration_secs, views_text) = extract_artists_and_album_from_runs(&runs);
    if artists.is_empty() {
        let sub = item.get("subtitle").map(join_runs_text).unwrap_or_default();
        if let Some(first) = sub.split(['•', '·']).next().map(str::trim)
            && !first.is_empty()
            && !first.eq_ignore_ascii_case("song")
            && !first.eq_ignore_ascii_case("трек")
            && !first.eq_ignore_ascii_case("video")
        {
            artists.push(YtArtistRef {
                browse_id: None,
                name: first.to_string(),
            });
        }
    }
    let cover_url = item
        .pointer("/thumbnailRenderer/musicThumbnailRenderer/thumbnail/thumbnails")
        .and_then(|t| best_thumbnail_url(&json!({ "thumbnails": t })));
    Some(YtTrack {
        video_id: vid,
        category: YtTrackCategory::classify(&title, false),
        title,
        artists,
        album,
        duration_secs,
        cover_url,
        is_explicit: has_explicit_badge(item),
        views_text,
    })
}

fn parse_two_row_artist(item: &Value) -> Option<YtArtistDetail> {
    let browse_id = item
        .pointer("/navigationEndpoint/browseEndpoint/browseId")
        .and_then(Value::as_str)?
        .trim()
        .to_string();
    if browse_id.is_empty() {
        return None;
    }
    let name = item.get("title").map(join_runs_text).unwrap_or_default();
    if name.is_empty() {
        return None;
    }
    let subscribers = item
        .get("subtitle")
        .map(join_runs_text)
        .filter(|s| !s.is_empty());
    let cover_url = item
        .pointer("/thumbnailRenderer/musicThumbnailRenderer/thumbnail/thumbnails")
        .and_then(|t| best_thumbnail_url(&json!({ "thumbnails": t })));
    Some(YtArtistDetail {
        browse_id,
        name,
        cover_url,
        subscribers,
        top_tracks: Vec::new(),
        albums: Vec::new(),
        singles: Vec::new(),
    })
}

fn parse_two_row_home_item(item: &Value) -> Option<YtHomeItem> {
    let page_type = item
        .pointer("/navigationEndpoint/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
        .and_then(Value::as_str)
        .unwrap_or("");
    let browse_id = item
        .pointer("/navigationEndpoint/browseEndpoint/browseId")
        .and_then(Value::as_str)
        .unwrap_or("");
    let has_watch = item
        .pointer("/navigationEndpoint/watchEndpoint/videoId")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());

    if has_watch {
        return parse_two_row_track(item).map(YtHomeItem::Track);
    }
    if page_type.contains("ALBUM") || browse_id.starts_with("MPREb") {
        let mut alb = parse_two_row_album(item, None)?;
        if alb.artists.is_empty()
            && let Some(runs) = item.pointer("/subtitle/runs").and_then(Value::as_array)
        {
            let (artists, _, _, _) = extract_artists_and_album_from_runs(runs);
            alb.artists = artists;
        }
        return Some(YtHomeItem::Album(alb));
    }
    if page_type.contains("ARTIST") || browse_id.starts_with("UC") {
        return parse_two_row_artist(item).map(YtHomeItem::Artist);
    }
    if page_type.contains("PLAYLIST")
        || browse_id.starts_with("VL")
        || browse_id.starts_with("PL")
        || browse_id.starts_with("RDCLAK")
    {
        return parse_two_row_playlist(item).map(YtHomeItem::Playlist);
    }
    parse_two_row_track(item).map(YtHomeItem::Track)
}

fn parse_responsive_home_item(item: &Value) -> Option<YtHomeItem> {
    let page_type = item
        .pointer("/navigationEndpoint/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
        .and_then(Value::as_str)
        .unwrap_or("");
    let browse_id = item
        .pointer("/navigationEndpoint/browseEndpoint/browseId")
        .and_then(Value::as_str)
        .unwrap_or("");
    if page_type.contains("ALBUM") || browse_id.starts_with("MPREb") {
        return parse_responsive_album(item).map(YtHomeItem::Album);
    }
    if page_type.contains("ARTIST") || browse_id.starts_with("UC") {
        return parse_responsive_artist(item).map(YtHomeItem::Artist);
    }
    if page_type.contains("PLAYLIST")
        || browse_id.starts_with("VL")
        || browse_id.starts_with("PL")
        || browse_id.starts_with("RDCLAK")
    {
        return parse_responsive_playlist(item).map(YtHomeItem::Playlist);
    }
    parse_responsive_track(item, false).map(YtHomeItem::Track)
}

fn shelf_header_title(shelf: &Value) -> String {
    shelf
        .pointer("/header/musicCarouselShelfBasicHeaderRenderer/title")
        .or_else(|| shelf.pointer("/header/musicShelfBasicHeaderRenderer/title"))
        .or_else(|| shelf.get("title"))
        .map(join_runs_text)
        .unwrap_or_default()
}

pub fn parse_home_shelves(val: &Value) -> Vec<YtHomeShelf> {
    let mut raw_shelves = Vec::new();
    collect_shelves(val, &mut raw_shelves);
    let mut out = Vec::new();

    for shelf in raw_shelves {
        let title = shelf_header_title(&shelf);
        let Some(contents) = shelf.get("contents").and_then(Value::as_array) else {
            continue;
        };
        let mut items = Vec::new();
        for entry in contents {
            if let Some(two_row) = entry.get("musicTwoRowItemRenderer")
                && let Some(item) = parse_two_row_home_item(two_row)
            {
                items.push(item);
            } else if let Some(resp) = entry.get("musicResponsiveListItemRenderer")
                && let Some(item) = parse_responsive_home_item(resp)
            {
                items.push(item);
            }
        }
        if !items.is_empty() {
            let final_title = if title.trim().is_empty() {
                "YouTube Music".to_string()
            } else {
                title
            };
            out.push(YtHomeShelf {
                title: final_title,
                items,
            });
        }
    }
    out
}

fn parse_library_albums(val: &Value) -> Vec<YtAlbum> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    fn walk(node: &Value, out: &mut Vec<YtAlbum>, seen: &mut HashSet<String>) {
        match node {
            Value::Object(map) => {
                if let Some(item) = map.get("musicTwoRowItemRenderer")
                    && let Some(mut alb) = parse_two_row_album(item, Some("album"))
                    && alb.browse_id.starts_with("MPREb")
                    && seen.insert(alb.browse_id.clone())
                {
                    if alb.artists.is_empty()
                        && let Some(runs) = item.pointer("/subtitle/runs").and_then(Value::as_array)
                    {
                        let (artists, _, _, _) = extract_artists_and_album_from_runs(runs);
                        alb.artists = artists;
                    }
                    out.push(alb);
                }
                if let Some(item) = map.get("musicResponsiveListItemRenderer")
                    && let Some(alb) = parse_responsive_album(item)
                    && seen.insert(alb.browse_id.clone())
                {
                    out.push(alb);
                }
                for child in map.values() {
                    walk(child, out, seen);
                }
            }
            Value::Array(arr) => {
                for child in arr {
                    walk(child, out, seen);
                }
            }
            _ => {}
        }
    }
    walk(val, &mut out, &mut seen);
    out
}

fn parse_library_artists(val: &Value) -> Vec<YtArtistDetail> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    fn walk(node: &Value, out: &mut Vec<YtArtistDetail>, seen: &mut HashSet<String>) {
        match node {
            Value::Object(map) => {
                if let Some(item) = map.get("musicTwoRowItemRenderer")
                    && let Some(art) = parse_two_row_artist(item)
                    && seen.insert(art.browse_id.clone())
                {
                    out.push(art);
                }
                if let Some(item) = map.get("musicResponsiveListItemRenderer")
                    && let Some(art) = parse_responsive_artist(item)
                    && seen.insert(art.browse_id.clone())
                {
                    out.push(art);
                }
                for child in map.values() {
                    walk(child, out, seen);
                }
            }
            Value::Array(arr) => {
                for child in arr {
                    walk(child, out, seen);
                }
            }
            _ => {}
        }
    }
    walk(val, &mut out, &mut seen);
    out
}

pub fn extract_lyrics_browse_id(next_val: &Value) -> Option<String> {
    fn walk(node: &Value) -> Option<String> {
        match node {
            Value::Object(map) => {
                if let Some(tab) = map.get("tabRenderer") {
                    let bid = tab
                        .pointer("/endpoint/browseEndpoint/browseId")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if bid.starts_with("MPLYt") {
                        return Some(bid.to_string());
                    }
                    let title = tab
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_lowercase();
                    if (title.contains("lyric") || title.contains("текст")) && !bid.is_empty() {
                        return Some(bid.to_string());
                    }
                }
                for child in map.values() {
                    if let Some(found) = walk(child) {
                        return Some(found);
                    }
                }
            }
            Value::Array(arr) => {
                for child in arr {
                    if let Some(found) = walk(child) {
                        return Some(found);
                    }
                }
            }
            _ => {}
        }
        None
    }
    walk(next_val)
}

pub fn parse_lyrics_response(val: &Value) -> Option<YtLyrics> {
    fn walk(node: &Value) -> Option<YtLyrics> {
        match node {
            Value::Object(map) => {
                if let Some(shelf) = map.get("musicDescriptionShelfRenderer") {
                    let text = shelf
                        .get("description")
                        .map(join_runs_text)
                        .unwrap_or_default();
                    if !text.trim().is_empty() {
                        let source = shelf
                            .get("footer")
                            .map(join_runs_text)
                            .filter(|s| !s.is_empty());
                        return Some(YtLyrics { text, source });
                    }
                }
                for child in map.values() {
                    if let Some(found) = walk(child) {
                        return Some(found);
                    }
                }
            }
            Value::Array(arr) => {
                for child in arr {
                    if let Some(found) = walk(child) {
                        return Some(found);
                    }
                }
            }
            _ => {}
        }
        None
    }
    walk(val)
}
