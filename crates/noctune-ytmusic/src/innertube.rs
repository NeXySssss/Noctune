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
    YtHomeItem, YtHomeShelf, YtLikeStatus, YtLyrics, YtMoodGenreItem, YtMoodGenreSection,
    YtPlaylist, YtSearchResults, YtTrack, YtTrackCategory,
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
    visitor_fetch_lock: tokio::sync::Mutex<()>,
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
            visitor_fetch_lock: tokio::sync::Mutex::new(()),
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

        let _guard = self.visitor_fetch_lock.lock().await;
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

        let mut client_ctx = serde_json::Map::new();
        client_ctx.insert(
            "clientName".to_string(),
            json!(InnerTubeClientKind::WebRemix.client_name()),
        );
        client_ctx.insert(
            "clientVersion".to_string(),
            json!(self.endpoints.client_version),
        );
        client_ctx.insert("hl".to_string(), json!(self.endpoints.hl));
        client_ctx.insert("gl".to_string(), json!(self.endpoints.gl));
        if let Some(ref v) = vd
            && !v.trim().is_empty()
        {
            client_ctx.insert("visitorData".to_string(), json!(v));
        }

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

    pub async fn search_continuation(
        &self,
        token: &str,
        filter: YtSearchFilter,
    ) -> Result<YtSearchResults> {
        let clean = token.trim();
        if clean.is_empty() {
            return Ok(YtSearchResults::default());
        }
        let val = self
            .post_innertube("search", json!({ "continuation": clean }), None)
            .await?;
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

        let mut any_ok = false;
        if let Ok(ref r) = songs_res {
            any_ok = true;
            push_tracks(r.tracks.clone(), false);
        }
        if let Ok(r) = videos_res {
            any_ok = true;
            push_tracks(r.videos, true);
            push_tracks(r.tracks, true);
        }
        if let Ok(r) = variants_res {
            any_ok = true;
            push_tracks(r.tracks, false);
            push_tracks(r.videos, true);
        }

        if out.is_empty() && !any_ok {
            // Propagate error only if all three failed
            songs_res?;
        }

        Ok(out)
    }

    pub async fn get_artist(&self, browse_id: &str) -> Result<YtArtistDetail> {
        let stripped = browse_id
            .trim()
            .strip_prefix("yt:")
            .unwrap_or(browse_id.trim());
        let clean_id = normalize_artist_browse_id(stripped);
        let val = self
            .post_innertube("browse", json!({ "browseId": clean_id }), None)
            .await?;
        parse_artist_response(&clean_id, &val)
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

        if is_radio_mix_playlist_id(&playlist_id) {
            let val = self
                .post_next_radio(None, Some(&playlist_id), None, None, None)
                .await?;
            let tracks = parse_next_tracks(&val);
            let continuation = extract_next_radio_continuation(&val);
            let title = extract_next_panel_title(&val)
                .unwrap_or_else(|| "YouTube Music Mix".to_string());
            let cover_url = tracks.first().and_then(|t| t.cover_url.clone());
            return Ok(YtPlaylist {
                playlist_id,
                browse_id,
                title,
                author: Some("YouTube Music".to_string()),
                cover_url,
                tracks,
                continuation,
            });
        }

        let val = self
            .post_innertube("browse", json!({ "browseId": browse_id }), None)
            .await?;
        let mut playlist = parse_playlist_response(&playlist_id, &browse_id, &val)?;

        let mut seen_ids: HashSet<String> =
            playlist.tracks.iter().map(|t| t.video_id.clone()).collect();
        let mut next_cont = playlist.continuation.clone();
        let mut seen_tokens: HashSet<String> = HashSet::new();
        let mut pages = 0usize;

        while let Some(cont_token) = next_cont.take() {
            if pages >= 10
                || playlist.tracks.len() >= 1000
                || !seen_tokens.insert(cont_token.clone())
            {
                break;
            }
            pages += 1;
            let cont_val = match self
                .post_innertube("browse", json!({ "continuation": cont_token }), None)
                .await
            {
                Ok(v) => v,
                Err(err) => {
                    tracing::warn!(
                        "Playlist continuation page {pages} failed for {playlist_id}: {err}"
                    );
                    next_cont = Some(cont_token);
                    break;
                }
            };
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

    async fn post_next_radio(
        &self,
        video_id: Option<&str>,
        playlist_id: Option<&str>,
        params: Option<&str>,
        continuation: Option<&str>,
        visitor_data_override: Option<&str>,
    ) -> Result<Value> {
        let mut payload = serde_json::Map::new();
        payload.insert("enablePersistentPlaylistPanel".to_string(), json!(true));
        payload.insert("isAudioOnly".to_string(), json!(true));

        let clean_playlist_id = playlist_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.strip_prefix("VL").unwrap_or(s))
            .filter(|s| !s.is_empty());

        if let Some(cont) = continuation.map(str::trim).filter(|s| !s.is_empty()) {
            payload.insert("continuation".to_string(), json!(cont));
        } else {
            if let Some(vid) = video_id.map(str::trim).filter(|s| !s.is_empty()) {
                payload.insert("videoId".to_string(), json!(vid));
                if clean_playlist_id.is_none() {
                    payload.insert("playlistId".to_string(), json!(format!("RDAMVM{vid}")));
                }
            }
            if let Some(pid) = clean_playlist_id {
                payload.insert("playlistId".to_string(), json!(pid));
            }
        }

        if let Some(p) = params.map(str::trim).filter(|s| !s.is_empty()) {
            payload.insert("params".to_string(), json!(p));
        }

        self.post_innertube("next", Value::Object(payload), visitor_data_override)
            .await
    }

    pub async fn get_next_radio_page(
        &self,
        video_id: Option<&str>,
        playlist_id: Option<&str>,
        params: Option<&str>,
        continuation: Option<&str>,
    ) -> Result<(Vec<YtTrack>, Option<String>)> {
        let val = self
            .post_next_radio(video_id, playlist_id, params, continuation, None)
            .await?;
        Ok((
            parse_next_tracks(&val),
            extract_next_radio_continuation(&val),
        ))
    }

    pub async fn get_next_radio(
        &self,
        video_id: Option<&str>,
        playlist_id: Option<&str>,
        visitor_data_override: Option<&str>,
    ) -> Result<Vec<YtTrack>> {
        if visitor_data_override.is_none() {
            return self
                .get_next_radio_page(video_id, playlist_id, None, None)
                .await
                .map(|(tracks, _)| tracks);
        }
        let val = self
            .post_next_radio(video_id, playlist_id, None, None, visitor_data_override)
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

    async fn browse_library_paginated<T, F, K>(
        &self,
        browse_id: &str,
        mut parse_page: F,
        key_fn: K,
    ) -> Result<Vec<T>>
    where
        F: FnMut(&Value) -> Vec<T>,
        K: Fn(&T) -> String,
    {
        let first = self
            .post_innertube("browse", json!({ "browseId": browse_id }), None)
            .await?;
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for item in parse_page(&first) {
            let key = key_fn(&item);
            if !key.is_empty() && seen.insert(key) {
                out.push(item);
            }
        }

        let mut next_cont = extract_continuation_token(&first);
        let mut seen_tokens = HashSet::new();
        let mut pages = 0usize;
        while let Some(token) = next_cont.take() {
            if pages >= 4 || !seen_tokens.insert(token.clone()) {
                break;
            }
            pages += 1;
            let Ok(cont_val) = self
                .post_innertube("browse", json!({ "continuation": token }), None)
                .await
            else {
                break;
            };
            let mut added = 0usize;
            for item in parse_page(&cont_val) {
                let key = key_fn(&item);
                if !key.is_empty() && seen.insert(key) {
                    out.push(item);
                    added += 1;
                }
            }
            if added == 0 {
                break;
            }
            next_cont = extract_continuation_token(&cont_val);
        }

        Ok(out)
    }

    pub async fn get_library_playlists(&self) -> Result<Vec<YtPlaylist>> {
        self.browse_library_paginated("FEmusic_liked_playlists", parse_library_playlists, |p| {
            p.playlist_id.clone()
        })
        .await
    }

    pub async fn get_library_albums(&self) -> Result<Vec<YtAlbum>> {
        self.browse_library_paginated("FEmusic_liked_albums", parse_library_albums, |a| {
            a.browse_id.clone()
        })
        .await
    }

    pub async fn get_library_artists(&self) -> Result<Vec<YtArtistDetail>> {
        let (subscribed_res, track_artists_res) = tokio::join!(
            self.browse_library_paginated(
                "FEmusic_library_corpus_artists",
                parse_library_artists,
                |a| normalize_artist_browse_id(&a.browse_id),
            ),
            self.browse_library_paginated(
                "FEmusic_library_corpus_track_artists",
                parse_library_artists,
                |a| normalize_artist_browse_id(&a.browse_id),
            ),
        );

        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut merge = |list: Vec<YtArtistDetail>| {
            for mut artist in list {
                artist.browse_id = normalize_artist_browse_id(&artist.browse_id);
                if !artist.browse_id.is_empty() && seen.insert(artist.browse_id.clone()) {
                    out.push(artist);
                }
            }
        };

        match (subscribed_res, track_artists_res) {
            (Ok(sub), Ok(track)) => {
                merge(sub);
                merge(track);
                Ok(out)
            }
            (Ok(sub), Err(_)) => {
                merge(sub);
                Ok(out)
            }
            (Err(_), Ok(track)) => {
                merge(track);
                Ok(out)
            }
            (Err(first_err), Err(_)) => Err(first_err),
        }
    }

    /// Fetch YouTube Music Home (`FEmusic_home`) and Explore (`FEmusic_explore`) shelves in parallel
    /// and merge them (Home shelves first, then unique Explore shelves deduplicated by lowercase title).
    pub async fn get_home_shelves(&self) -> Result<Vec<YtHomeShelf>> {
        let (home_res, explore_res) = tokio::join!(
            self.post_innertube("browse", json!({ "browseId": "FEmusic_home" }), None),
            self.post_innertube("browse", json!({ "browseId": "FEmusic_explore" }), None),
        );

        match (home_res, explore_res) {
            (Ok(home_val), Ok(explore_val)) => {
                let mut shelves = parse_home_shelves(&home_val);
                let mut seen_titles: HashSet<String> = shelves
                    .iter()
                    .map(|s| s.title.trim().to_lowercase())
                    .collect();
                for shelf in parse_home_shelves(&explore_val) {
                    if seen_titles.insert(shelf.title.trim().to_lowercase()) {
                        shelves.push(shelf);
                    }
                }
                Ok(shelves)
            }
            (Ok(home_val), Err(_)) => Ok(parse_home_shelves(&home_val)),
            (Err(_), Ok(explore_val)) => Ok(parse_home_shelves(&explore_val)),
            (Err(home_err), Err(_)) => Err(home_err),
        }
    }

    /// Fetch YouTube Music native Moods & Genres (`FEmusic_moods_and_genres`).
    pub async fn get_moods_and_genres(&self) -> Result<Vec<YtMoodGenreSection>> {
        let val = self
            .post_innertube(
                "browse",
                json!({ "browseId": "FEmusic_moods_and_genres" }),
                None,
            )
            .await?;
        Ok(parse_moods_and_genres(&val))
    }

    /// Fetch curated shelves (playlists, mixes, tracks, albums) for a specific YouTube Music
    /// mood or genre category (`FEmusic_moods_and_genres_category` + `params`).
    pub async fn get_mood_genre_category(
        &self,
        browse_id: &str,
        params: &str,
    ) -> Result<Vec<YtHomeShelf>> {
        let bid = browse_id.trim();
        let prm = params.trim();
        if bid.is_empty() {
            return Ok(Vec::new());
        }
        let body = if prm.is_empty() {
            json!({ "browseId": bid })
        } else {
            json!({ "browseId": bid, "params": prm })
        };
        let val = self.post_innertube("browse", body, None).await?;
        Ok(parse_home_shelves(&val))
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

    fn require_auth(&self) -> Result<YtCookieAuth> {
        self.auth
            .read()
            .clone()
            .filter(YtCookieAuth::is_authenticated)
            .ok_or_else(|| {
                YtMusicError::Unauthorized("YouTube Music session is not configured".into())
            })
    }

    /// Sync track like/unlike/dislike status back to the authenticated YouTube Music account.
    pub async fn set_like_status(&self, video_id: &str, status: YtLikeStatus) -> Result<()> {
        let vid = video_id.trim();
        if vid.is_empty() {
            return Ok(());
        }
        let auth = self.require_auth()?;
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

    /// Subscribe or unsubscribe from a YouTube Music artist channel (`UC...`).
    pub async fn set_artist_subscribed(&self, channel_id: &str, subscribe: bool) -> Result<()> {
        let trimmed = channel_id.trim();
        let clean = normalize_artist_browse_id(trimmed.strip_prefix("yt:").unwrap_or(trimmed));
        if clean.is_empty() {
            return Ok(());
        }
        let auth = self.require_auth()?;
        let endpoint = if subscribe {
            "subscription/subscribe"
        } else {
            "subscription/unsubscribe"
        };
        let _ = self
            .post_innertube_with_auth(
                endpoint,
                json!({ "channelIds": [clean] }),
                None,
                Some(&auth),
            )
            .await?;
        Ok(())
    }

    /// Like or remove-like a YouTube Music playlist in the authenticated YouTube Music account.
    pub async fn set_playlist_liked(&self, playlist_id: &str, like: bool) -> Result<()> {
        let trimmed = playlist_id.trim();
        let stripped = trimmed.strip_prefix("yt:").unwrap_or(trimmed);
        let clean = parse_playlist_id(stripped)
            .unwrap_or_else(|| stripped.strip_prefix("VL").unwrap_or(stripped).to_string());
        if clean.is_empty() {
            return Ok(());
        }
        let auth = self.require_auth()?;
        let endpoint = if like {
            "like/like"
        } else {
            "like/removelike"
        };
        let _ = self
            .post_innertube_with_auth(
                endpoint,
                json!({ "target": { "playlistId": clean } }),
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
        let mut search_from = 0usize;
        while let Some(rel_pos) = html[search_from..].find(needle) {
            let after_needle = search_from + rel_pos + needle.len();
            let rest = &html[after_needle..];
            if let Some(end) = rest.find('"') {
                let candidate = rest[..end].trim_end_matches('\\');
                if !candidate.trim().is_empty() && candidate.len() >= 8 {
                    return Some(candidate.to_string());
                }
                search_from = after_needle + end;
            } else {
                break;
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

fn best_thumbnail_from_array(thumbs: &[Value]) -> Option<String> {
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

fn best_thumbnail_url(val: &Value) -> Option<String> {
    let thumbs = val
        .pointer("/thumbnail/croppedSquareThumbnailRenderer/thumbnail/thumbnails")
        .or_else(|| val.pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails"))
        .or_else(|| val.pointer("/thumbnailRenderer/musicThumbnailRenderer/thumbnail/thumbnails"))
        .or_else(|| val.pointer("/thumbnails"))
        .or_else(|| val.pointer("/thumbnail/thumbnails"))
        .and_then(Value::as_array)?;
    best_thumbnail_from_array(thumbs)
}

fn microformat_thumbnail_url(val: &Value) -> Option<String> {
    val.pointer("/microformat/microformatDataRenderer/thumbnail/thumbnails")
        .and_then(Value::as_array)
        .and_then(|arr| best_thumbnail_from_array(arr))
}

fn normalize_artist_browse_id(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(stripped) = trimmed.strip_prefix("MPLA")
        && !stripped.is_empty()
    {
        stripped.to_string()
    } else {
        trimmed.to_string()
    }
}

fn is_radio_mix_playlist_id(playlist_id: &str) -> bool {
    playlist_id.starts_with("RDTMAK")
        || playlist_id.starts_with("RDAM")
        || playlist_id.starts_with("RDQM")
        || playlist_id.starts_with("RDEM")
        || playlist_id == "RDMM"
}

fn is_playlist_id_prefix(id: &str) -> bool {
    id.starts_with("VL")
        || id.starts_with("PL")
        || id.starts_with("RDCLAK")
        || id.starts_with("OLAK5uy_")
        || id.starts_with("RDAM")
        || id.starts_with("RDTMAK")
        || id.starts_with("RDQM")
        || id.starts_with("RDEM")
        || id == "RDMM"
}

fn is_ignored_metadata_token(lower: &str) -> bool {
    matches!(
        lower,
        "song"
            | "video"
            | "трек"
            | "песня"
            | "видео"
            | "клип"
            | "album"
            | "альбом"
            | "single"
            | "сингл"
            | "ep"
            | "мини-альбом"
            | "playlist"
            | "плейлист"
            | "подкаст"
            | "эпизод"
            | "podcast"
            | "episode"
            | "live"
            | "выпуск"
    )
}

fn parse_album_type_token(text: &str) -> Option<&'static str> {
    match text.trim().to_lowercase().as_str() {
        "single" | "сингл" => Some("single"),
        "ep" | "мини-альбом" => Some("ep"),
        "album" | "альбом" => Some("album"),
        _ => None,
    }
}

fn item_browse_id_and_page_type(item: &Value) -> (&str, &str) {
    let browse_id = item
        .pointer("/navigationEndpoint/browseEndpoint/browseId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let page_type = item
        .pointer("/navigationEndpoint/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
        .and_then(Value::as_str)
        .unwrap_or("");
    (browse_id, page_type)
}

fn walk_browse_header(node: &Value) -> Option<&Value> {
    match node {
        Value::Object(map) => {
            if let Some(h) = map.get("musicResponsiveHeaderRenderer") {
                return Some(h);
            }
            if let Some(h) = map.get("musicDetailHeaderRenderer") {
                return Some(h);
            }
            if let Some(editable) = map.get("musicEditablePlaylistDetailHeaderRenderer")
                && let Some(found) = walk_browse_header(editable)
            {
                return Some(found);
            }
            for child in map.values() {
                if let Some(found) = walk_browse_header(child) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => arr.iter().find_map(walk_browse_header),
        _ => None,
    }
}

fn find_browse_header(val: &Value) -> Option<&Value> {
    val.pointer("/header/musicDetailHeaderRenderer")
        .or_else(|| {
            val.pointer(
                "/header/musicEditablePlaylistDetailHeaderRenderer/header/musicDetailHeaderRenderer",
            )
        })
        .or_else(|| {
            val.pointer(
                "/header/musicEditablePlaylistDetailHeaderRenderer/header/musicResponsiveHeaderRenderer",
            )
        })
        .or_else(|| val.pointer("/header/musicResponsiveHeaderRenderer"))
        .or_else(|| {
            val.pointer(
                "/contents/twoColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents/0/musicResponsiveHeaderRenderer",
            )
        })
        .or_else(|| {
            val.pointer(
                "/contents/twoColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents/0/musicEditablePlaylistDetailHeaderRenderer/header/musicResponsiveHeaderRenderer",
            )
        })
        .or_else(|| {
            val.pointer(
                "/contents/twoColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents/0/musicDetailHeaderRenderer",
            )
        })
        .or_else(|| {
            val.pointer("/contents/twoColumnBrowseResultsRenderer/tabs")
                .and_then(walk_browse_header)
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

fn is_views_or_plays_token(lower: &str) -> bool {
    let trimmed = lower.trim();
    trimmed.chars().next().is_some_and(|c| c.is_ascii_digit())
        && (trimmed.contains("view")
            || trimmed.contains("просм")
            || trimmed.contains("прослуш")
            || trimmed.ends_with(" plays"))
}

fn has_explicit_badge(item: &Value) -> bool {
    let check_arr = |arr: &[Value]| {
        arr.iter().any(|b| {
            b.pointer("/musicInlineBadgeRenderer/icon/iconType")
                .and_then(Value::as_str)
                == Some("MUSIC_EXPLICIT_BADGE")
        })
    };
    item.get("badges").and_then(Value::as_array).is_some_and(|a| check_arr(a))
        || item
            .get("subtitleBadges")
            .and_then(Value::as_array)
            .is_some_and(|a| check_arr(a))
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
                .is_some_and(|id| id.starts_with("UC") || id.starts_with("MPLA") || id.starts_with("FEmusic"))
        {
            artists.push(YtArtistRef {
                browse_id: browse_id.map(|id| normalize_artist_browse_id(&id)),
                name: text.to_string(),
            });
            continue;
        }
        if let Some(d) = parse_duration_text(text) {
            duration_secs = Some(d);
            continue;
        }
        let lower = text.to_lowercase();
        if is_views_or_plays_token(&lower) {
            views_text = Some(text.to_string());
            continue;
        }
        if !is_ignored_metadata_token(&lower)
            && artists.is_empty()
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
        .trim()
        .to_string();
    if browse_id.is_empty() {
        return None;
    }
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
        if let Some(kind) = parse_album_type_token(t) {
            album_type = Some(kind.to_string());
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
    let raw_browse_id = item
        .pointer("/navigationEndpoint/browseEndpoint/browseId")
        .and_then(Value::as_str)?;
    let browse_id = normalize_artist_browse_id(raw_browse_id);
    if browse_id.is_empty() {
        return None;
    }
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
        similar_artists: Vec::new(),
    })
}

fn parse_responsive_playlist(item: &Value) -> Option<YtPlaylist> {
    let raw_browse_id = item
        .pointer("/navigationEndpoint/browseEndpoint/browseId")
        .and_then(Value::as_str)?
        .trim()
        .to_string();
    if raw_browse_id.is_empty() {
        return None;
    }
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
        .trim()
        .to_string();
    if browse_id.is_empty() {
        return None;
    }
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
            if let Some(kind) = parse_album_type_token(t) {
                album_type = Some(kind.to_string());
            }
        }
    }
    Some(YtAlbum {
        browse_id,
        title,
        artists: Vec::new(),
        year,
        album_type,
        cover_url: best_thumbnail_url(item),
        tracks: Vec::new(),
    })
}

fn parse_two_row_playlist(item: &Value) -> Option<YtPlaylist> {
    let raw_id = item
        .pointer("/navigationEndpoint/browseEndpoint/browseId")
        .or_else(|| item.pointer("/navigationEndpoint/watchPlaylistEndpoint/playlistId"))
        .or_else(|| {
            item.pointer(
                "/thumbnailOverlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchPlaylistEndpoint/playlistId",
            )
        })
        .and_then(Value::as_str)?
        .trim()
        .to_string();
    if raw_id.is_empty() {
        return None;
    }
    let playlist_id = raw_id.strip_prefix("VL").unwrap_or(&raw_id).to_string();
    let title = item.get("title").map(join_runs_text)?;
    if title.is_empty() {
        return None;
    }
    let author = item
        .get("subtitle")
        .map(join_runs_text)
        .filter(|s| !s.is_empty());
    let cover_url = best_thumbnail_url(item);
    Some(YtPlaylist {
        playlist_id,
        browse_id: raw_id,
        title,
        author,
        cover_url,
        tracks: Vec::new(),
        continuation: None,
    })
}

fn collect_shelves<'a>(val: &'a Value, out: &mut Vec<&'a Value>) {
    match val {
        Value::Object(map) => {
            if let Some(shelf) = map.get("musicShelfRenderer") {
                out.push(shelf);
            }
            if let Some(shelf) = map.get("musicPlaylistShelfRenderer") {
                out.push(shelf);
            }
            if let Some(carousel) = map.get("musicCarouselShelfRenderer") {
                out.push(carousel);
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

fn collect_home_shelves<'a>(val: &'a Value, out: &mut Vec<&'a Value>) {
    match val {
        Value::Object(map) => {
            if let Some(shelf) = map.get("musicShelfRenderer") {
                out.push(shelf);
            }
            if let Some(shelf) = map.get("musicPlaylistShelfRenderer") {
                out.push(shelf);
            }
            if let Some(carousel) = map.get("musicCarouselShelfRenderer") {
                out.push(carousel);
            }
            if let Some(grid) = map.get("gridRenderer") {
                out.push(grid);
            }
            for child in map.values() {
                collect_home_shelves(child, out);
            }
        }
        Value::Array(arr) => {
            for child in arr {
                collect_home_shelves(child, out);
            }
        }
        _ => {}
    }
}

fn collect_search_cards_and_shelves<'a>(
    val: &'a Value,
    cards: &mut Vec<&'a Value>,
    shelves: &mut Vec<&'a Value>,
) {
    match val {
        Value::Object(map) => {
            if let Some(card) = map.get("musicCardShelfRenderer") {
                cards.push(card);
            }
            if let Some(shelf) = map.get("musicShelfRenderer") {
                shelves.push(shelf);
            }
            if let Some(shelf) = map.get("musicShelfContinuation") {
                shelves.push(shelf);
            }
            if let Some(shelf) = map.get("musicPlaylistShelfRenderer") {
                shelves.push(shelf);
            }
            if let Some(carousel) = map.get("musicCarouselShelfRenderer") {
                shelves.push(carousel);
            }
            if let Some(section) = map.get("itemSectionRenderer") {
                shelves.push(section);
            }
            for child in map.values() {
                collect_search_cards_and_shelves(child, cards, shelves);
            }
        }
        Value::Array(arr) => {
            for child in arr {
                collect_search_cards_and_shelves(child, cards, shelves);
            }
        }
        _ => {}
    }
}

#[derive(Default)]
struct SearchDedupe {
    tracks: HashSet<String>,
    albums: HashSet<String>,
    artists: HashSet<String>,
    playlists: HashSet<String>,
}

fn push_search_responsive_item(
    results: &mut YtSearchResults,
    seen: &mut SearchDedupe,
    item: &Value,
    filter: YtSearchFilter,
    is_videos_shelf: bool,
) {
    let (browse_id, page_type) = item_browse_id_and_page_type(item);

    if filter == YtSearchFilter::Artists
        || page_type.contains("ARTIST")
        || browse_id.starts_with("UC")
        || browse_id.starts_with("MPLA")
    {
        if let Some(artist) = parse_responsive_artist(item)
            && seen.artists.insert(artist.browse_id.clone())
        {
            results.artists.push(artist);
        }
    } else if filter == YtSearchFilter::Albums
        || page_type.contains("ALBUM")
        || browse_id.starts_with("MPREb")
    {
        if let Some(album) = parse_responsive_album(item)
            && seen.albums.insert(album.browse_id.clone())
        {
            results.albums.push(album);
        }
    } else if filter == YtSearchFilter::Playlists
        || page_type.contains("PLAYLIST")
        || is_playlist_id_prefix(browse_id)
    {
        if let Some(playlist) = parse_responsive_playlist(item)
            && seen.playlists.insert(playlist.playlist_id.clone())
        {
            results.playlists.push(playlist);
        }
    } else if let Some(track) = parse_responsive_track(item, is_videos_shelf)
        && seen.tracks.insert(track.video_id.clone())
    {
        if is_videos_shelf || track.category == YtTrackCategory::Video {
            results.videos.push(track);
        } else {
            results.tracks.push(track);
        }
    }
}

fn parse_search_card_shelf(
    results: &mut YtSearchResults,
    seen: &mut SearchDedupe,
    card: &Value,
    filter: YtSearchFilter,
) {
    let title = card.get("title").map(join_runs_text).unwrap_or_default();
    let nav = card
        .pointer("/title/runs/0/navigationEndpoint")
        .or_else(|| card.get("onTap"))
        .or_else(|| card.get("navigationEndpoint"));

    let browse_id = nav
        .and_then(|n| n.pointer("/browseEndpoint/browseId"))
        .or_else(|| card.pointer("/onTap/browseEndpoint/browseId"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let page_type = nav
        .and_then(|n| {
            n.pointer("/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
        })
        .or_else(|| {
            card.pointer("/onTap/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
        })
        .and_then(Value::as_str)
        .unwrap_or("");
    let video_id = nav
        .and_then(|n| n.pointer("/watchEndpoint/videoId"))
        .or_else(|| card.pointer("/onTap/watchEndpoint/videoId"))
        .or_else(|| {
            card.pointer(
                "/thumbnailOverlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchEndpoint/videoId",
            )
        })
        .or_else(|| {
            card.get("buttons")
                .and_then(Value::as_array)
                .and_then(|btns| {
                    btns.iter().find_map(|b| {
                        b.pointer("/buttonRenderer/command/watchEndpoint/videoId")
                    })
                })
        })
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let watch_playlist_id = nav
        .and_then(|n| n.pointer("/watchPlaylistEndpoint/playlistId"))
        .or_else(|| card.pointer("/onTap/watchPlaylistEndpoint/playlistId"))
        .or_else(|| {
            card.get("buttons")
                .and_then(Value::as_array)
                .and_then(|btns| {
                    btns.iter().find_map(|b| {
                        b.pointer("/buttonRenderer/command/watchPlaylistEndpoint/playlistId")
                    })
                })
        })
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let video_type = nav
        .and_then(|n| {
            n.pointer("/watchEndpoint/watchEndpointMusicSupportedConfigs/watchEndpointMusicConfig/musicVideoType")
        })
        .and_then(Value::as_str)
        .unwrap_or("");

    let subtitle_runs = card
        .pointer("/subtitle/runs")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let subtitle_text = card
        .get("subtitle")
        .map(join_runs_text)
        .filter(|s| !s.is_empty());
    let cover_url = best_thumbnail_url(card);

    if !title.is_empty() {
        if page_type.contains("ARTIST")
            || browse_id.starts_with("UC")
            || browse_id.starts_with("MPLA")
        {
            let norm_id = normalize_artist_browse_id(browse_id);
            if !norm_id.is_empty() && seen.artists.insert(norm_id.clone()) {
                results.artists.push(YtArtistDetail {
                    browse_id: norm_id,
                    name: title,
                    cover_url,
                    subscribers: subtitle_text,
                    top_tracks: Vec::new(),
                    albums: Vec::new(),
                    singles: Vec::new(),
                    similar_artists: Vec::new(),
                });
            }
        } else if page_type.contains("ALBUM") || browse_id.starts_with("MPREb") {
            if !browse_id.is_empty() && seen.albums.insert(browse_id.to_string()) {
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
                    if let Some(kind) = parse_album_type_token(t) {
                        album_type = Some(kind.to_string());
                    }
                }
                results.albums.push(YtAlbum {
                    browse_id: browse_id.to_string(),
                    title,
                    artists,
                    year,
                    album_type,
                    cover_url,
                    tracks: Vec::new(),
                });
            }
        } else if page_type.contains("PLAYLIST")
            || is_playlist_id_prefix(browse_id)
            || !watch_playlist_id.is_empty()
        {
            let raw_id = if !browse_id.is_empty() {
                browse_id
            } else {
                watch_playlist_id
            };
            let playlist_id = raw_id.strip_prefix("VL").unwrap_or(raw_id).to_string();
            if !playlist_id.is_empty() && seen.playlists.insert(playlist_id.clone()) {
                results.playlists.push(YtPlaylist {
                    playlist_id,
                    browse_id: raw_id.to_string(),
                    title,
                    author: subtitle_text,
                    cover_url,
                    tracks: Vec::new(),
                    continuation: None,
                });
            }
        } else if !video_id.is_empty() && seen.tracks.insert(video_id.to_string()) {
            let (artists, album, duration_secs, views_text) =
                extract_artists_and_album_from_runs(&subtitle_runs);
            let sub_lower = subtitle_text.as_deref().unwrap_or("").to_lowercase();
            let is_video_card = filter == YtSearchFilter::Videos
                || video_type == "MUSIC_VIDEO_TYPE_OMV"
                || video_type == "MUSIC_VIDEO_TYPE_UGC"
                || sub_lower.starts_with("видео")
                || sub_lower.starts_with("video")
                || sub_lower.starts_with("клип");
            let track = YtTrack {
                video_id: video_id.to_string(),
                category: YtTrackCategory::classify(&title, is_video_card),
                title,
                artists,
                album,
                duration_secs,
                cover_url,
                is_explicit: has_explicit_badge(card),
                views_text,
            };
            if is_video_card || track.category == YtTrackCategory::Video {
                results.videos.push(track);
            } else {
                results.tracks.push(track);
            }
        }
    }

    if let Some(contents) = card.get("contents").and_then(Value::as_array) {
        for entry in contents {
            if let Some(item) = entry.get("musicResponsiveListItemRenderer") {
                push_search_responsive_item(
                    results,
                    seen,
                    item,
                    filter,
                    filter == YtSearchFilter::Videos,
                );
            }
        }
    }
}

fn parse_search_response(val: &Value, filter: YtSearchFilter) -> YtSearchResults {
    let mut results = YtSearchResults::default();
    let mut seen = SearchDedupe::default();
    let mut cards = Vec::new();
    let mut shelves = Vec::new();
    collect_search_cards_and_shelves(val, &mut cards, &mut shelves);

    for card in cards {
        parse_search_card_shelf(&mut results, &mut seen, card, filter);
    }

    for shelf in shelves {
        if results.continuation.is_none() {
            results.continuation = extract_continuation_token(shelf);
        }
        let shelf_title = shelf
            .get("title")
            .map(join_runs_text)
            .unwrap_or_default()
            .to_lowercase();
        let is_videos_shelf = filter == YtSearchFilter::Videos
            || shelf_title.contains("video")
            || shelf_title.contains("видео")
            || shelf_title.contains("клип");

        let Some(contents) = shelf.get("contents").and_then(Value::as_array) else {
            continue;
        };
        for entry in contents {
            if let Some(item) = entry.get("musicResponsiveListItemRenderer") {
                push_search_responsive_item(&mut results, &mut seen, item, filter, is_videos_shelf);
            }
        }
    }

    for actions_key in ["onResponseReceivedActions", "onResponseReceivedCommands"] {
        if let Some(actions) = val.get(actions_key).and_then(Value::as_array) {
            for action in actions {
                if let Some(append) = action.get("appendContinuationItemsAction") {
                    if results.continuation.is_none() {
                        results.continuation = extract_continuation_token(append);
                    }
                    if let Some(entries) = append.get("continuationItems").and_then(Value::as_array)
                    {
                        for entry in entries {
                            if let Some(item) = entry.get("musicResponsiveListItemRenderer") {
                                push_search_responsive_item(
                                    &mut results,
                                    &mut seen,
                                    item,
                                    filter,
                                    filter == YtSearchFilter::Videos,
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    if results.continuation.is_none() {
        results.continuation = extract_continuation_token(val);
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

    let cover_url = header.and_then(best_thumbnail_url);
    let subscribers = header
        .and_then(|h| {
            h.pointer("/subscriptionButton/subscribeButtonRenderer/subscriberCountText")
                .or_else(|| h.get("description"))
        })
        .map(join_runs_text)
        .filter(|s| !s.is_empty());

    let self_norm_id = normalize_artist_browse_id(browse_id);
    let mut top_tracks = Vec::new();
    let mut albums = Vec::new();
    let mut singles = Vec::new();
    let mut similar_artists = Vec::new();
    let mut seen_similar: HashSet<String> = HashSet::new();
    if !self_norm_id.is_empty() {
        seen_similar.insert(self_norm_id.clone());
    }

    let mut shelves = Vec::new();
    collect_shelves(val, &mut shelves);
    for shelf in shelves {
        let shelf_title = shelf
            .pointer("/header/musicCarouselShelfBasicHeaderRenderer/title")
            .or_else(|| shelf.get("title"))
            .map(join_runs_text)
            .unwrap_or_default()
            .to_lowercase();
        let is_singles = shelf_title.contains("single")
            || shelf_title.contains("сингл")
            || shelf_title.contains("мини-альбом");
        let is_similar_shelf = shelf_title.contains("похожие")
            || shelf_title.contains("fans might also like")
            || shelf_title.contains("related")
            || shelf_title.contains("similar");

        let Some(contents) = shelf.get("contents").and_then(Value::as_array) else {
            continue;
        };
        for entry in contents {
            if let Some(item) = entry.get("musicResponsiveListItemRenderer")
                && let Some(track) = parse_responsive_track(item, false)
            {
                top_tracks.push(track);
            } else if let Some(two_row) = entry.get("musicTwoRowItemRenderer") {
                let (item_bid, page_type) = item_browse_id_and_page_type(two_row);
                if item_bid.starts_with("MPREb") || page_type.contains("ALBUM") {
                    if let Some(mut alb) = parse_two_row_album(
                        two_row,
                        if is_singles { Some("single") } else { Some("album") },
                    ) {
                        if alb.artists.is_empty() {
                            alb.artists.push(YtArtistRef {
                                browse_id: Some(self_norm_id.clone()),
                                name: name.clone(),
                            });
                        }
                        if is_singles || alb.album_type.as_deref() == Some("single") {
                            singles.push(alb);
                        } else {
                            albums.push(alb);
                        }
                    }
                } else if (item_bid.starts_with("UC")
                    || item_bid.starts_with("MPLA")
                    || page_type.contains("ARTIST")
                    || (is_similar_shelf
                        && !is_playlist_id_prefix(item_bid)
                        && !page_type.contains("PLAYLIST")))
                    && let Some(art) = parse_two_row_artist(two_row)
                    && seen_similar.insert(art.browse_id.clone())
                {
                    similar_artists.push(art);
                }
            }
        }
    }

    Ok(YtArtistDetail {
        browse_id: self_norm_id,
        name,
        cover_url,
        subscribers,
        top_tracks,
        albums,
        singles,
        similar_artists,
    })
}

fn parse_album_response(browse_id: &str, val: &Value) -> Result<YtAlbum> {
    let header = find_browse_header(val);

    let title = header
        .and_then(|h| h.get("title"))
        .map(join_runs_text)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            val.pointer("/microformat/microformatDataRenderer/title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        })
        .ok_or_else(|| YtMusicError::NotFound(format!("album {browse_id} not found")))?;

    let mut artists = Vec::new();
    if let Some(strapline_runs) = header
        .and_then(|h| h.pointer("/straplineTextOne/runs"))
        .and_then(Value::as_array)
    {
        let (a, _, _, _) = extract_artists_and_album_from_runs(strapline_runs);
        artists = a;
    } else if let Some(strapline_text) = header
        .and_then(|h| h.pointer("/straplineTextOne"))
        .map(join_runs_text)
        .filter(|s| !s.is_empty())
        && !is_ignored_metadata_token(&strapline_text.to_lowercase())
    {
        artists.push(YtArtistRef {
            browse_id: None,
            name: strapline_text,
        });
    }

    if artists.is_empty()
        && let Some(sub_runs) = header
            .and_then(|h| h.pointer("/subtitle/runs"))
            .and_then(Value::as_array)
    {
        let (a, _, _, _) = extract_artists_and_album_from_runs(sub_runs);
        artists = a;
    }

    let mut year = None;
    let mut album_type = None;
    for ptr in ["/subtitle/runs", "/secondSubtitle/runs"] {
        if let Some(runs) = header.and_then(|h| h.pointer(ptr)).and_then(Value::as_array) {
            for r in runs {
                let t = r.get("text").and_then(Value::as_str).unwrap_or("").trim();
                if year.is_none()
                    && let Ok(y) = t.parse::<i32>()
                    && (1900..=2100).contains(&y)
                {
                    year = Some(y);
                }
                if album_type.is_none()
                    && let Some(kind) = parse_album_type_token(t)
                {
                    album_type = Some(kind.to_string());
                }
            }
        }
    }

    let cover_url = header
        .and_then(best_thumbnail_url)
        .or_else(|| microformat_thumbnail_url(val));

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

fn extract_continuation_from_continuations_array(
    continuations: &[Value],
    allow_radio: bool,
) -> Option<String> {
    for entry in continuations {
        if allow_radio
            && let Some(token) = entry
                .pointer("/nextRadioContinuationData/continuation")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            return Some(token.to_string());
        }
        if let Some(token) = entry
            .pointer("/nextContinuationData/continuation")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(token.to_string());
        }
    }
    None
}

fn extract_continuation_token(val: &Value) -> Option<String> {
    if let Some(arr) = val.get("continuations").and_then(Value::as_array)
        && let Some(token) = extract_continuation_from_continuations_array(arr, false)
    {
        return Some(token);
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
            .map(str::trim)
            .filter(|s| !s.is_empty())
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

fn extract_next_radio_continuation(val: &Value) -> Option<String> {
    fn walk_panel(node: &Value) -> Option<String> {
        match node {
            Value::Object(map) => {
                for key in ["playlistPanelRenderer", "playlistPanelContinuation"] {
                    if let Some(panel) = map.get(key) {
                        if let Some(arr) = panel.get("continuations").and_then(Value::as_array)
                            && let Some(tok) =
                                extract_continuation_from_continuations_array(arr, true)
                        {
                            return Some(tok);
                        }
                        if let Some(contents) = panel.get("contents").and_then(Value::as_array) {
                            for entry in contents {
                                if let Some(tok) = entry
                                    .pointer("/continuationItemRenderer/continuationEndpoint/continuationCommand/token")
                                    .and_then(Value::as_str)
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                {
                                    return Some(tok.to_string());
                                }
                            }
                        }
                    }
                }
                for child in map.values() {
                    if let Some(found) = walk_panel(child) {
                        return Some(found);
                    }
                }
                None
            }
            Value::Array(arr) => arr.iter().find_map(walk_panel),
            _ => None,
        }
    }

    fn walk_any_continuations(node: &Value) -> Option<String> {
        match node {
            Value::Object(map) => {
                if let Some(arr) = map.get("continuations").and_then(Value::as_array)
                    && let Some(tok) = extract_continuation_from_continuations_array(arr, true)
                {
                    return Some(tok);
                }
                for child in map.values() {
                    if let Some(found) = walk_any_continuations(child) {
                        return Some(found);
                    }
                }
                None
            }
            Value::Array(arr) => arr.iter().find_map(walk_any_continuations),
            _ => None,
        }
    }

    walk_panel(val).or_else(|| walk_any_continuations(val))
}

fn extract_next_panel_title(val: &Value) -> Option<String> {
    fn walk(node: &Value) -> Option<String> {
        match node {
            Value::Object(map) => {
                if let Some(panel) = map.get("playlistPanelRenderer") {
                    if let Some(s) = panel
                        .get("title")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        return Some(s.to_string());
                    }
                    if let Some(s) = panel
                        .get("titleText")
                        .or_else(|| panel.get("title"))
                        .map(join_runs_text)
                        .filter(|s| !s.is_empty())
                    {
                        return Some(s);
                    }
                }
                for child in map.values() {
                    if let Some(found) = walk(child) {
                        return Some(found);
                    }
                }
                None
            }
            Value::Array(arr) => arr.iter().find_map(walk),
            _ => None,
        }
    }
    walk(val)
}

fn find_first_object_by_key<'a>(node: &'a Value, target_key: &str) -> Option<&'a Value> {
    match node {
        Value::Object(map) => {
            if let Some(found) = map.get(target_key) {
                return Some(found);
            }
            for child in map.values() {
                if let Some(found) = find_first_object_by_key(child, target_key) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => arr
            .iter()
            .find_map(|child| find_first_object_by_key(child, target_key)),
        _ => None,
    }
}

fn find_primary_playlist_shelf(val: &Value) -> Option<&Value> {
    let secondary_contents = val
        .pointer("/contents/twoColumnBrowseResultsRenderer/secondaryContents/sectionListRenderer/contents")
        .and_then(Value::as_array);

    if let Some(entries) = secondary_contents
        && let Some(shelf) = entries
            .iter()
            .find_map(|entry| entry.get("musicPlaylistShelfRenderer"))
    {
        return Some(shelf);
    }

    if let Some(shelf) = find_first_object_by_key(val, "musicPlaylistShelfRenderer") {
        return Some(shelf);
    }

    if let Some(entries) = secondary_contents
        && let Some(shelf) = entries
            .iter()
            .find_map(|entry| entry.get("musicShelfRenderer"))
    {
        return Some(shelf);
    }

    find_first_object_by_key(val, "musicShelfRenderer")
}

fn parse_playlist_response(
    playlist_id: &str,
    browse_id: &str,
    val: &Value,
) -> Result<YtPlaylist> {
    let header = find_browse_header(val);

    let title = header
        .and_then(|h| h.get("title"))
        .map(join_runs_text)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            val.pointer("/microformat/microformatDataRenderer/title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        })
        .ok_or_else(|| YtMusicError::NotFound(format!("playlist {playlist_id} not found")))?;

    let author = header
        .and_then(|h| h.pointer("/straplineTextOne"))
        .map(join_runs_text)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            header
                .and_then(|h| h.pointer("/subtitle"))
                .map(join_runs_text)
                .filter(|s| !s.is_empty())
        });

    let cover_url = header
        .and_then(best_thumbnail_url)
        .or_else(|| microformat_thumbnail_url(val));

    let mut tracks = Vec::new();
    let mut continuation = None;
    if let Some(shelf) = find_primary_playlist_shelf(val) {
        continuation = extract_continuation_token(shelf);
        if let Some(contents) = shelf.get("contents").and_then(Value::as_array) {
            for entry in contents {
                if let Some(item) = entry.get("musicResponsiveListItemRenderer")
                    && let Some(track) = parse_responsive_track(item, false)
                {
                    tracks.push(track);
                }
            }
        }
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
    let mut continuation = None;

    fn process_entries(
        entries: &[Value],
        tracks: &mut Vec<YtTrack>,
        seen: &mut HashSet<String>,
        continuation: &mut Option<String>,
    ) {
        for entry in entries {
            if let Some(item) = entry.get("musicResponsiveListItemRenderer")
                && let Some(track) = parse_responsive_track(item, false)
                && seen.insert(track.video_id.clone())
            {
                tracks.push(track);
            } else if continuation.is_none()
                && let Some(token) = entry
                    .pointer("/continuationItemRenderer/continuationEndpoint/continuationCommand/token")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            {
                *continuation = Some(token.to_string());
            }
        }
    }

    for ptr in [
        "/continuationContents/musicPlaylistShelfContinuation",
        "/continuationContents/musicShelfContinuation",
    ] {
        if let Some(shelf_cont) = val.pointer(ptr) {
            if let Some(entries) = shelf_cont.get("contents").and_then(Value::as_array) {
                process_entries(entries, &mut tracks, &mut seen, &mut continuation);
            }
            if continuation.is_none() {
                continuation = extract_continuation_token(shelf_cont);
            }
        }
    }

    for actions_key in ["onResponseReceivedActions", "onResponseReceivedCommands"] {
        if let Some(actions) = val.get(actions_key).and_then(Value::as_array) {
            for action in actions {
                if let Some(append) = action.get("appendContinuationItemsAction") {
                    if let Some(entries) = append.get("continuationItems").and_then(Value::as_array)
                    {
                        process_entries(entries, &mut tracks, &mut seen, &mut continuation);
                    }
                    if continuation.is_none() {
                        continuation = extract_continuation_token(append);
                    }
                }
            }
        }
    }

    (tracks, continuation)
}

fn parse_next_tracks(val: &Value) -> Vec<YtTrack> {
    let mut tracks = Vec::new();
    let mut seen = HashSet::new();

    fn walk(node: &Value, tracks: &mut Vec<YtTrack>, seen: &mut HashSet<String>) {
        match node {
            Value::Object(map) => {
                if let Some(wrapper) = map.get("playlistPanelVideoWrapperRenderer") {
                    if let Some(primary) = wrapper.get("primaryRenderer") {
                        walk(primary, tracks, seen);
                    }
                    return;
                }
                if map.contains_key("counterpart")
                    && let Some(primary) = map.get("primaryRenderer")
                {
                    walk(primary, tracks, seen);
                    return;
                }
                if let Some(panel_item) = map.get("playlistPanelVideoRenderer") {
                    if let Some(vid) = panel_item.get("videoId").and_then(Value::as_str)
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
                            .and_then(Value::as_array)
                            .and_then(|arr| best_thumbnail_from_array(arr));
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
                    return;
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
        for seg in sub.split(['•', '·']).map(str::trim) {
            if seg.is_empty() {
                continue;
            }
            let lower = seg.to_lowercase();
            if is_ignored_metadata_token(&lower)
                || parse_duration_text(seg).is_some()
                || seg.parse::<i32>().is_ok()
                || is_views_or_plays_token(&lower)
            {
                continue;
            }
            artists.push(YtArtistRef {
                browse_id: None,
                name: seg.to_string(),
            });
            break;
        }
    }
    let cover_url = best_thumbnail_url(item);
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
    let raw_browse_id = item
        .pointer("/navigationEndpoint/browseEndpoint/browseId")
        .and_then(Value::as_str)?;
    let browse_id = normalize_artist_browse_id(raw_browse_id);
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
    let cover_url = best_thumbnail_url(item);
    Some(YtArtistDetail {
        browse_id,
        name,
        cover_url,
        subscribers,
        top_tracks: Vec::new(),
        albums: Vec::new(),
        singles: Vec::new(),
        similar_artists: Vec::new(),
    })
}

fn parse_two_row_home_item(item: &Value) -> Option<YtHomeItem> {
    let (browse_id, page_type) = item_browse_id_and_page_type(item);
    let has_watch = item
        .pointer("/navigationEndpoint/watchEndpoint/videoId")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());
    let watch_playlist_id = item
        .pointer("/navigationEndpoint/watchPlaylistEndpoint/playlistId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();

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
    if page_type.contains("ARTIST")
        || browse_id.starts_with("UC")
        || browse_id.starts_with("MPLA")
    {
        return parse_two_row_artist(item).map(YtHomeItem::Artist);
    }
    if page_type.contains("PLAYLIST")
        || is_playlist_id_prefix(browse_id)
        || !watch_playlist_id.is_empty()
    {
        return parse_two_row_playlist(item).map(YtHomeItem::Playlist);
    }
    parse_two_row_track(item).map(YtHomeItem::Track)
}

fn parse_responsive_home_item(item: &Value) -> Option<YtHomeItem> {
    let (browse_id, page_type) = item_browse_id_and_page_type(item);
    if page_type.contains("ALBUM") || browse_id.starts_with("MPREb") {
        return parse_responsive_album(item).map(YtHomeItem::Album);
    }
    if page_type.contains("ARTIST")
        || browse_id.starts_with("UC")
        || browse_id.starts_with("MPLA")
    {
        return parse_responsive_artist(item).map(YtHomeItem::Artist);
    }
    if page_type.contains("PLAYLIST") || is_playlist_id_prefix(browse_id) {
        return parse_responsive_playlist(item).map(YtHomeItem::Playlist);
    }
    parse_responsive_track(item, false).map(YtHomeItem::Track)
}

fn parse_multi_row_home_item(item: &Value) -> Option<YtHomeItem> {
    let title = item.get("title").map(join_runs_text).unwrap_or_default();
    if title.is_empty() {
        return None;
    }

    let video_id = item
        .pointer("/onTap/watchEndpoint/videoId")
        .or_else(|| {
            item.pointer(
                "/overlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchEndpoint/videoId",
            )
        })
        .or_else(|| item.pointer("/title/runs/0/navigationEndpoint/watchEndpoint/videoId"))
        .or_else(|| item.pointer("/navigationEndpoint/watchEndpoint/videoId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let subtitle_runs = item
        .pointer("/subtitle/runs")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let cover_url = best_thumbnail_url(item);

    if let Some(vid) = video_id {
        let (mut artists, album, duration_secs, views_text) =
            extract_artists_and_album_from_runs(&subtitle_runs);
        if artists.is_empty()
            && let Some(second_runs) = item.pointer("/secondTitle/runs").and_then(Value::as_array)
        {
            let (a, _, _, _) = extract_artists_and_album_from_runs(second_runs);
            artists = a;
        }
        return Some(YtHomeItem::Track(YtTrack {
            video_id: vid.to_string(),
            category: YtTrackCategory::classify(&title, false),
            title,
            artists,
            album,
            duration_secs,
            cover_url,
            is_explicit: has_explicit_badge(item),
            views_text,
        }));
    }

    let browse_ep = item
        .pointer("/onTap/browseEndpoint")
        .or_else(|| item.pointer("/navigationEndpoint/browseEndpoint"))
        .or_else(|| item.pointer("/title/runs/0/navigationEndpoint/browseEndpoint"));
    let browse_id = browse_ep
        .and_then(|b| b.get("browseId"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let page_type = browse_ep
        .and_then(|b| {
            b.pointer("/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
        })
        .and_then(Value::as_str)
        .unwrap_or("");

    if browse_id.is_empty() {
        return None;
    }

    if page_type.contains("ALBUM") || browse_id.starts_with("MPREb") {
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
            if let Some(kind) = parse_album_type_token(t) {
                album_type = Some(kind.to_string());
            }
        }
        return Some(YtHomeItem::Album(YtAlbum {
            browse_id: browse_id.to_string(),
            title,
            artists,
            year,
            album_type,
            cover_url,
            tracks: Vec::new(),
        }));
    }

    if page_type.contains("ARTIST")
        || browse_id.starts_with("UC")
        || browse_id.starts_with("MPLA")
    {
        return Some(YtHomeItem::Artist(YtArtistDetail {
            browse_id: normalize_artist_browse_id(browse_id),
            name: title,
            cover_url,
            subscribers: item
                .get("subtitle")
                .map(join_runs_text)
                .filter(|s| !s.is_empty()),
            top_tracks: Vec::new(),
            albums: Vec::new(),
            singles: Vec::new(),
            similar_artists: Vec::new(),
        }));
    }

    if page_type.contains("PLAYLIST") || is_playlist_id_prefix(browse_id) {
        let playlist_id = browse_id.strip_prefix("VL").unwrap_or(browse_id).to_string();
        return Some(YtHomeItem::Playlist(YtPlaylist {
            playlist_id,
            browse_id: browse_id.to_string(),
            title,
            author: item
                .get("subtitle")
                .map(join_runs_text)
                .filter(|s| !s.is_empty()),
            cover_url,
            tracks: Vec::new(),
            continuation: None,
        }));
    }

    None
}

fn shelf_header_title(shelf: &Value) -> String {
    shelf
        .pointer("/header/musicCarouselShelfBasicHeaderRenderer/title")
        .or_else(|| shelf.pointer("/header/musicShelfBasicHeaderRenderer/title"))
        .or_else(|| shelf.pointer("/header/gridHeaderRenderer/title"))
        .or_else(|| shelf.get("title"))
        .map(join_runs_text)
        .unwrap_or_default()
}

pub fn parse_home_shelves(val: &Value) -> Vec<YtHomeShelf> {
    let mut raw_shelves = Vec::new();
    collect_home_shelves(val, &mut raw_shelves);
    let mut out = Vec::new();

    for shelf in raw_shelves {
        let title = shelf_header_title(shelf);
        let Some(contents) = shelf
            .get("contents")
            .or_else(|| shelf.get("items"))
            .and_then(Value::as_array)
        else {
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
            } else if let Some(multi) = entry.get("musicMultiRowListItemRenderer")
                && let Some(item) = parse_multi_row_home_item(multi)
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

pub fn parse_moods_and_genres(val: &Value) -> Vec<YtMoodGenreSection> {
    let mut out = Vec::new();
    let mut seen_sections = HashSet::new();

    fn walk(node: &Value, out: &mut Vec<YtMoodGenreSection>, seen: &mut HashSet<String>) {
        match node {
            Value::Object(map) => {
                if let Some(grid) = map.get("gridRenderer") {
                    let title = grid
                        .pointer("/header/gridHeaderRenderer/title")
                        .map(join_runs_text)
                        .unwrap_or_default();
                    let items_arr = grid
                        .get("items")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let mut items = Vec::new();
                    let mut seen_params = HashSet::new();
                    for entry in &items_arr {
                        let Some(btn) = entry.get("musicNavigationButtonRenderer") else {
                            continue;
                        };
                        let label = btn
                            .get("buttonText")
                            .map(join_runs_text)
                            .unwrap_or_default();
                        let ep = btn.pointer("/clickCommand/browseEndpoint");
                        let browse_id = ep
                            .and_then(|e| e.get("browseId"))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        let params = ep
                            .and_then(|e| e.get("params"))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        if label.is_empty() || browse_id.is_empty() {
                            continue;
                        }
                        let dedup_key = format!("{browse_id}|{params}|{label}");
                        if !seen_params.insert(dedup_key) {
                            continue;
                        }
                        let color_hex = btn
                            .pointer("/solid/leftStripeColor")
                            .and_then(Value::as_u64)
                            .map(|argb| format!("#{:06X}", argb & 0x00FF_FFFF));
                        items.push(YtMoodGenreItem {
                            title: label,
                            browse_id,
                            params,
                            color_hex,
                        });
                    }
                    if !items.is_empty() {
                        let sec_title = if title.trim().is_empty() {
                            "Настроения и жанры".to_string()
                        } else {
                            title
                        };
                        if seen.insert(sec_title.to_lowercase()) {
                            out.push(YtMoodGenreSection {
                                title: sec_title,
                                items,
                            });
                        }
                    }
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

    walk(val, &mut out, &mut seen_sections);
    out
}

fn parse_library_albums(val: &Value) -> Vec<YtAlbum> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    fn walk(node: &Value, out: &mut Vec<YtAlbum>, seen: &mut HashSet<String>) {
        match node {
            Value::Object(map) => {
                if let Some(item) = map.get("musicTwoRowItemRenderer") {
                    let (bid, page_type) = item_browse_id_and_page_type(item);
                    if (bid.starts_with("MPREb") || page_type.contains("ALBUM"))
                        && let Some(mut alb) = parse_two_row_album(item, Some("album"))
                        && seen.insert(alb.browse_id.clone())
                    {
                        if alb.artists.is_empty()
                            && let Some(runs) =
                                item.pointer("/subtitle/runs").and_then(Value::as_array)
                        {
                            let (artists, _, _, _) = extract_artists_and_album_from_runs(runs);
                            alb.artists = artists;
                        }
                        out.push(alb);
                    }
                }
                if let Some(item) = map.get("musicResponsiveListItemRenderer") {
                    let (bid, page_type) = item_browse_id_and_page_type(item);
                    if (bid.starts_with("MPREb") || page_type.contains("ALBUM"))
                        && let Some(alb) = parse_responsive_album(item)
                        && seen.insert(alb.browse_id.clone())
                    {
                        out.push(alb);
                    }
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
                if let Some(item) = map.get("musicTwoRowItemRenderer") {
                    let (bid, page_type) = item_browse_id_and_page_type(item);
                    if (bid.starts_with("UC")
                        || bid.starts_with("MPLA")
                        || page_type.contains("ARTIST"))
                        && let Some(mut art) = parse_two_row_artist(item)
                    {
                        art.browse_id = normalize_artist_browse_id(&art.browse_id);
                        if !art.browse_id.is_empty() && seen.insert(art.browse_id.clone()) {
                            out.push(art);
                        }
                    }
                }
                if let Some(item) = map.get("musicResponsiveListItemRenderer") {
                    let (bid, page_type) = item_browse_id_and_page_type(item);
                    if (bid.starts_with("UC")
                        || bid.starts_with("MPLA")
                        || page_type.contains("ARTIST"))
                        && let Some(mut art) = parse_responsive_artist(item)
                    {
                        art.browse_id = normalize_artist_browse_id(&art.browse_id);
                        if !art.browse_id.is_empty() && seen.insert(art.browse_id.clone()) {
                            out.push(art);
                        }
                    }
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

fn parse_u64_json(val: &Value) -> Option<u64> {
    val.as_u64()
        .or_else(|| val.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
}

fn extract_string_or_runs(val: &Value) -> Option<String> {
    val.as_str()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let joined = join_runs_text(val);
            (!joined.is_empty()).then_some(joined)
        })
}

fn extract_lyric_line(val: &Value) -> Option<String> {
    if let Some(s) = val.as_str() {
        return Some(s.trim().to_string());
    }
    if val.get("simpleText").and_then(Value::as_str).is_some()
        || val.get("runs").and_then(Value::as_array).is_some()
    {
        return Some(join_runs_text(val));
    }
    None
}

pub fn parse_lyrics_response(val: &Value) -> Option<YtLyrics> {
    let mut plain_text = String::new();
    let mut source: Option<String> = None;
    let mut timed_lines: Vec<(u64, String)> = Vec::new();

    fn walk(
        node: &Value,
        plain_text: &mut String,
        source: &mut Option<String>,
        timed_lines: &mut Vec<(u64, String)>,
    ) {
        match node {
            Value::Object(map) => {
                if let Some(timed) = map.get("musicTimedLyricsRenderer") {
                    if timed_lines.is_empty()
                        && let Some(entries) = timed
                            .pointer("/lyricsData/timedLyricsData")
                            .or_else(|| timed.get("timedLyricsData"))
                            .and_then(Value::as_array)
                    {
                        for entry in entries {
                            let line = entry
                                .get("lyricLine")
                                .and_then(extract_lyric_line)
                                .or_else(|| entry.get("text").and_then(extract_lyric_line));
                            let start_ms = entry
                                .pointer("/cueRange/startTimeMilliseconds")
                                .or_else(|| entry.get("startTimeMilliseconds"))
                                .and_then(parse_u64_json);
                            if let (Some(ms), Some(text)) = (start_ms, line) {
                                timed_lines.push((ms, text));
                            }
                        }
                    }
                    if source.is_none() {
                        *source = timed
                            .pointer("/lyricsData/sourceMessage")
                            .or_else(|| timed.get("sourceMessage"))
                            .or_else(|| timed.get("footer"))
                            .and_then(extract_string_or_runs);
                    }
                }
                if let Some(shelf) = map.get("musicDescriptionShelfRenderer") {
                    let text = shelf
                        .get("description")
                        .map(join_runs_text)
                        .unwrap_or_default();
                    if plain_text.is_empty() && !text.trim().is_empty() {
                        *plain_text = text;
                    }
                    if source.is_none() {
                        *source = shelf
                            .get("footer")
                            .map(join_runs_text)
                            .filter(|s| !s.is_empty());
                    }
                }
                for child in map.values() {
                    walk(child, plain_text, source, timed_lines);
                }
            }
            Value::Array(arr) => {
                for child in arr {
                    walk(child, plain_text, source, timed_lines);
                }
            }
            _ => {}
        }
    }

    walk(val, &mut plain_text, &mut source, &mut timed_lines);

    if plain_text.trim().is_empty() && timed_lines.iter().all(|(_, line)| line.trim().is_empty()) {
        return None;
    }

    if plain_text.trim().is_empty() && !timed_lines.is_empty() {
        plain_text = timed_lines
            .iter()
            .map(|(_, line)| line.as_str())
            .collect::<Vec<_>>()
            .join("\n");
    }

    Some(YtLyrics {
        text: plain_text,
        source,
        timed_lines,
    })
}
