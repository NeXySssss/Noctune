use crate::crypto::{client_header, sign_get_file_info, sign_lyrics};
use crate::models::*;
use anyhow::{Context, Result};
use chrono::Utc;
use reqwest::{Client, Method, RequestBuilder};
use serde::de::DeserializeOwned;
use serde_json::json;
use std::time::Duration;

pub const API_BASE: &str = "https://api.music.yandex.net";

/// Deserializes either a bare JSON payload or a `{"result": ...}` / `{"invocationInfo": ..., "result": ...}` envelope.
/// Always checks for a Yandex envelope BEFORE deserializing `T` directly so all-default structs
/// never silently parse an envelope wrapper into an empty `Default::default()` value.
fn parse_maybe_wrapped_json<T: DeserializeOwned>(text: &str) -> Result<T> {
    let val: serde_json::Value = serde_json::from_str(text).with_context(|| {
        let preview: String = text.chars().take(200).collect();
        format!("Invalid JSON from Yandex API: {preview}")
    })?;
    if let Some(obj) = val.as_object() {
        if let Some(err_val) = obj.get("error").filter(|v| !v.is_null()) {
            let is_error_envelope = err_val.is_object()
                || obj.contains_key("invocationInfo")
                || obj.contains_key("result")
                || obj
                    .keys()
                    .all(|k| k == "error" || k == "invocationInfo" || k == "result");
            if is_error_envelope {
                let name = err_val
                    .get("name")
                    .and_then(|v| v.as_str())
                    .or_else(|| err_val.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("api-error");
                let msg = err_val
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if msg.is_empty() {
                    anyhow::bail!("Yandex API error: {name}");
                }
                anyhow::bail!("Yandex API error ({name}): {msg}");
            }
        }
        if let Some(inner) = obj.get("result") {
            return Ok(serde_json::from_value(inner.clone())?);
        }
    }
    Ok(serde_json::from_value(val)?)
}

#[derive(Clone)]
pub struct NoctuneApiClient {
    http: Client,
    token: String,
    uid: u64,
    #[cfg(test)]
    base_url_override: Option<String>,
}

fn is_retryable_http_status(code: u16) -> bool {
    matches!(code, 408 | 425 | 429 | 500 | 502 | 503 | 504)
}

fn is_retryable_reqwest_err(e: &reqwest::Error) -> bool {
    e.is_timeout() || e.is_connect() || e.is_request() || e.is_body()
}

fn parse_like_revision(val: &serde_json::Value) -> Option<i64> {
    val.get("revision").and_then(|v| v.as_i64())
}

impl NoctuneApiClient {
    pub fn new(token: impl Into<String>, uid: u64) -> Result<Self> {
        crate::init_tls_crypto_provider();
        let http = Client::builder()
            .connect_timeout(Duration::from_secs(12))
            .read_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(30))
            .tcp_keepalive(Duration::from_secs(20))
            .pool_max_idle_per_host(8)
            .user_agent("YandexMusicDesktop/5.128.0")
            .build()?;
        Ok(Self {
            http,
            token: token.into(),
            uid,
            #[cfg(test)]
            base_url_override: None,
        })
    }

    #[cfg(test)]
    pub(crate) fn new_with_base_url(
        token: impl Into<String>,
        uid: u64,
        base_url: impl Into<String>,
    ) -> Result<Self> {
        let mut cli = Self::new(token, uid)?;
        cli.base_url_override = Some(base_url.into().trim_end_matches('/').to_string());
        Ok(cli)
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn uid(&self) -> u64 {
        self.uid
    }

    pub fn with_uid(mut self, uid: u64) -> Self {
        self.uid = uid;
        self
    }

    pub fn http(&self) -> &Client {
        &self.http
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        let url = if path.starts_with("http://") || path.starts_with("https://") {
            path.to_string()
        } else {
            #[cfg(test)]
            let base = self.base_url_override.as_deref().unwrap_or(API_BASE);
            #[cfg(not(test))]
            let base = API_BASE;
            format!("{base}/{}", path.trim_start_matches('/'))
        };
        self.http
            .request(method, url)
            .header("Authorization", format!("OAuth {}", self.token))
            .header("X-Yandex-Music-Client", client_header())
            .header("X-Yandex-Music-Without-Invocation-Info", "1")
            .header("Accept-Language", "ru")
    }

    async fn send_json_no_retry<T: DeserializeOwned>(&self, rb: RequestBuilder) -> Result<T> {
        self.send_json_inner(rb, false).await
    }

    async fn send_json<T: DeserializeOwned>(&self, rb: RequestBuilder) -> Result<T> {
        self.send_json_inner(rb, true).await
    }

    async fn send_json_inner<T: DeserializeOwned>(
        &self,
        rb: RequestBuilder,
        allow_retry: bool,
    ) -> Result<T> {
        const BACKOFF_MS: [u64; 2] = [250, 700];
        let mut pending = Some(rb);
        let schedule: &[Option<u64>] = if allow_retry {
            &[Some(BACKOFF_MS[0]), Some(BACKOFF_MS[1]), None]
        } else {
            &[None]
        };
        for (attempt, &delay_ms) in schedule.iter().enumerate() {
            let can_retry = delay_ms.is_some();
            let req = if can_retry {
                match pending.as_ref().and_then(|r| r.try_clone()) {
                    Some(cloned) => cloned,
                    None => match pending.take() {
                        Some(last) => last,
                        None => anyhow::bail!("Request builder exhausted"),
                    },
                }
            } else {
                match pending.take() {
                    Some(last) => last,
                    None => anyhow::bail!("Request builder exhausted"),
                }
            };
            let retry_delay = delay_ms.filter(|_| pending.is_some());

            let resp = match req.send().await {
                Ok(r) => r,
                Err(e) if is_retryable_reqwest_err(&e) => {
                    if let Some(ms) = retry_delay {
                        tracing::debug!(
                            "Yandex API transient error (attempt {}): {e}",
                            attempt + 1
                        );
                        tokio::time::sleep(Duration::from_millis(ms)).await;
                        continue;
                    }
                    return Err(e.into());
                }
                Err(e) => return Err(e.into()),
            };

            let status = resp.status();
            let text = match resp.text().await {
                Ok(t) => t,
                Err(e) if is_retryable_reqwest_err(&e) => {
                    if let Some(ms) = retry_delay {
                        tracing::debug!(
                            "Yandex API transient body read error (attempt {}): {e}",
                            attempt + 1
                        );
                        tokio::time::sleep(Duration::from_millis(ms)).await;
                        continue;
                    }
                    return Err(e.into());
                }
                Err(e) => return Err(e.into()),
            };

            if !status.is_success() {
                if is_retryable_http_status(status.as_u16())
                    && let Some(ms) = retry_delay
                {
                    tracing::debug!(
                        "Yandex API HTTP {} (attempt {}), retrying",
                        status.as_u16(),
                        attempt + 1
                    );
                    tokio::time::sleep(Duration::from_millis(ms)).await;
                    continue;
                }
                let preview: String = text.chars().take(300).collect();
                anyhow::bail!("Yandex API HTTP {}: {preview}", status.as_u16());
            }
            return parse_maybe_wrapped_json(&text);
        }
        anyhow::bail!("Yandex API request failed after retries")
    }

    pub async fn account_status(&self) -> Result<AccountStatus> {
        self.send_json(self.request(Method::GET, "account/status")).await
    }

    pub async fn account_about(&self) -> Result<AccountAbout> {
        self.send_json(self.request(Method::GET, "account/about")).await
    }

    /// Fallback Passport lookup for accounts where `/account/about` does not include `avatarId`.
    async fn passport_avatar_id(&self) -> Option<String> {
        #[derive(serde::Deserialize)]
        struct PassportInfo {
            #[serde(default)]
            default_avatar_id: Option<String>,
            #[serde(default)]
            is_avatar_empty: bool,
        }
        let resp = self
            .http
            .get("https://login.yandex.ru/info?format=json")
            .header("Authorization", format!("OAuth {}", self.token))
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let info: PassportInfo = resp.json().await.ok()?;
        if info.is_avatar_empty {
            return None;
        }
        normalize_avatar_id(info.default_avatar_id.as_deref())
    }

    /// Fetch `account/status` and `account/about` in parallel and merge avatar/Plus metadata.
    pub async fn account_status_full(&self) -> Result<AccountStatus> {
        let (status_res, about_res) = tokio::join!(self.account_status(), self.account_about());
        let mut status = status_res?;
        if let Ok(about) = about_res {
            status.merge_about(about);
        }
        if status.avatar_id.is_none()
            && let Some(id) = self.passport_avatar_id().await
        {
            status.avatar_id = Some(id);
        }
        Ok(status)
    }

    async fn request_file_info(
        &self,
        track_id: &str,
        quality_str: &str,
        codecs: &[&str],
    ) -> Result<DownloadFileInfo> {
        let ts = Utc::now().timestamp();
        let transport = "encraw";
        let sign = sign_get_file_info(ts, track_id, quality_str, codecs, transport);
        let codecs_csv = codecs.join(",");

        let rb = self.request(Method::GET, "get-file-info").query(&[
            ("ts", ts.to_string()),
            ("trackId", track_id.to_string()),
            ("quality", quality_str.to_string()),
            ("codecs", codecs_csv),
            ("transports", transport.to_string()),
            ("sign", sign),
        ]);

        let resp: GetFileInfoResponse = self.send_json(rb).await?;
        Ok(resp.download_info)
    }

    /// Fetch signed `encraw` download info for a track at the requested quality.
    /// Avoids HE-AAC (SBR) on primary requests because Symphonia's AAC decoder drops SBR highs,
    /// falling back to a lower tier / HE-AAC only when no FLAC/AAC-LC/MP3 stream is available.
    pub async fn get_file_info(&self, track_id: &str, quality: AudioQuality) -> Result<DownloadFileInfo> {
        let codecs = quality.codecs();
        match self.request_file_info(track_id, quality.api_str(), codecs).await {
            Ok(info) => Ok(info),
            Err(primary_err) => {
                let err_str = primary_err.to_string();
                if err_str.contains("no-rights")
                    || err_str.contains("track-download-info-error")
                    || err_str.contains("401")
                    || err_str.contains("403")
                    || err_str.contains("timed out")
                    || err_str.contains("error sending request")
                    || err_str.contains("dns error")
                {
                    return Err(primary_err);
                }
                let fallback_q = quality.fallback_api_str();
                let fallback_codecs = quality.fallback_codecs();
                if fallback_q == quality.api_str() && fallback_codecs == codecs {
                    return Err(primary_err);
                }
                self.request_file_info(track_id, fallback_q, fallback_codecs)
                    .await
                    .map_err(|_| primary_err)
            }
        }
    }

    pub async fn get_liked_track_ids(&self) -> Result<LikesLibrary> {
        let path = format!("users/{}/likes/tracks", self.uid);
        let resp: LikesTracksResponse = self.send_json(self.request(Method::GET, &path)).await?;
        Ok(resp.library)
    }

    pub async fn get_disliked_track_ids(&self) -> Result<LikesLibrary> {
        let path = format!("users/{}/dislikes/tracks", self.uid);
        let resp: LikesTracksResponse = self.send_json(self.request(Method::GET, &path)).await?;
        Ok(resp.library)
    }

    /// Fetch full track metadata for arbitrary number of track IDs (batched in chunks of 100).
    pub async fn get_tracks(&self, track_ids: &[String]) -> Result<Vec<Track>> {
        let mut all = Vec::with_capacity(track_ids.len());
        for chunk in track_ids.chunks(100) {
            let joined = chunk.join(",");
            let rb = self
                .request(Method::POST, "tracks")
                .form(&[("track-ids", joined.as_str()), ("with-positions", "false")]);
            let batch: Vec<Track> = self.send_json(rb).await?;
            all.extend(batch);
        }
        Ok(all)
    }

    pub async fn like_track(&self, track_id: &str) -> Result<Option<i64>> {
        let path = format!("users/{}/likes/tracks/add-multiple", self.uid);
        let val: serde_json::Value = self
            .send_json(
                self.request(Method::POST, &path)
                    .form(&[("track-ids", track_id)]),
            )
            .await?;
        Ok(parse_like_revision(&val))
    }

    pub async fn unlike_track(&self, track_id: &str) -> Result<Option<i64>> {
        let path = format!("users/{}/likes/tracks/remove", self.uid);
        let val: serde_json::Value = self
            .send_json(
                self.request(Method::POST, &path)
                    .form(&[("track-ids", track_id)]),
            )
            .await?;
        Ok(parse_like_revision(&val))
    }

    pub async fn dislike_track(&self, track_id: &str) -> Result<()> {
        let path = format!("users/{}/dislikes/tracks/add-multiple", self.uid);
        let _: serde_json::Value = self
            .send_json(
                self.request(Method::POST, &path)
                    .form(&[("track-ids", track_id)]),
            )
            .await?;
        Ok(())
    }

    pub async fn undislike_track(&self, track_id: &str) -> Result<()> {
        let path = format!("users/{}/dislikes/tracks/remove", self.uid);
        let _: serde_json::Value = self
            .send_json(
                self.request(Method::POST, &path)
                    .form(&[("track-ids", track_id)]),
            )
            .await?;
        Ok(())
    }

    pub async fn like_artist(&self, artist_id: &str) -> Result<()> {
        let path = format!("users/{}/likes/artists/add-multiple", self.uid);
        let _: serde_json::Value = self
            .send_json(
                self.request(Method::POST, &path)
                    .form(&[("artist-ids", artist_id)]),
            )
            .await?;
        Ok(())
    }

    pub async fn unlike_artist(&self, artist_id: &str) -> Result<()> {
        let path = format!("users/{}/likes/artists/remove", self.uid);
        let _: serde_json::Value = self
            .send_json(
                self.request(Method::POST, &path)
                    .form(&[("artist-ids", artist_id)]),
            )
            .await?;
        Ok(())
    }

    pub async fn like_album(&self, album_id: &str) -> Result<()> {
        let path = format!("users/{}/likes/albums/add-multiple", self.uid);
        let _: serde_json::Value = self
            .send_json(
                self.request(Method::POST, &path)
                    .form(&[("album-ids", album_id)]),
            )
            .await?;
        Ok(())
    }

    pub async fn unlike_album(&self, album_id: &str) -> Result<()> {
        let path = format!("users/{}/likes/albums/remove", self.uid);
        let _: serde_json::Value = self
            .send_json(
                self.request(Method::POST, &path)
                    .form(&[("album-ids", album_id)]),
            )
            .await?;
        Ok(())
    }

    pub async fn like_playlist(&self, owner_uid: u64, kind: u64) -> Result<()> {
        let path = format!("users/{}/likes/playlists/add-multiple", self.uid);
        let pid = format!("{owner_uid}:{kind}");
        let _: serde_json::Value = self
            .send_json(
                self.request(Method::POST, &path)
                    .form(&[("playlist-ids", pid.as_str())]),
            )
            .await?;
        Ok(())
    }

    pub async fn unlike_playlist(&self, owner_uid: u64, kind: u64) -> Result<()> {
        let path = format!("users/{}/likes/playlists/remove", self.uid);
        let pid = format!("{owner_uid}:{kind}");
        let _: serde_json::Value = self
            .send_json(
                self.request(Method::POST, &path)
                    .form(&[("playlist-ids", pid.as_str())]),
            )
            .await?;
        Ok(())
    }

    /// Fetch full album metadata for arbitrary album IDs in batches of 100 (`POST /albums`),
    /// preserving Yandex's returned order.
    pub async fn get_albums_by_ids(&self, album_ids: &[String]) -> Result<Vec<Album>> {
        let valid_ids: Vec<&str> = album_ids
            .iter()
            .map(String::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .collect();
        if valid_ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = Vec::with_capacity(valid_ids.len());
        for chunk in valid_ids.chunks(100) {
            let joined = chunk.join(",");
            let rb = self
                .request(Method::POST, "albums")
                .form(&[("album-ids", joined.as_str())]);
            let mut batch: Vec<Album> = self.send_json(rb).await?;
            out.append(&mut batch);
        }
        Ok(out)
    }

    pub async fn get_liked_albums(&self) -> Result<Vec<Album>> {
        let path = format!("users/{}/likes/albums", self.uid);
        let entries: Vec<LikedAlbumEntry> = self
            .send_json(self.request(Method::GET, &path).query(&[("rich", "false")]))
            .await?;
        let ids: Vec<String> = entries
            .into_iter()
            .map(|e| e.id.to_string())
            .collect();
        self.get_albums_by_ids(&ids).await
    }

    pub async fn get_liked_artists(&self) -> Result<Vec<Artist>> {
        let path = format!("users/{}/likes/artists", self.uid);
        self.send_json(self.request(Method::GET, &path)).await
    }

    pub async fn get_playlists(&self) -> Result<Vec<Playlist>> {
        let path = format!("users/{}/playlists/list", self.uid);
        self.send_json(self.request(Method::GET, &path)).await
    }

    pub async fn get_liked_playlists(&self) -> Result<Vec<Playlist>> {
        let path = format!("users/{}/likes/playlists", self.uid);
        let entries: Vec<LikedPlaylistEntry> =
            self.send_json(self.request(Method::GET, &path)).await?;
        Ok(entries.into_iter().map(|e| e.playlist).collect())
    }

    pub async fn get_playlist(&self, owner_uid: u64, kind: u64) -> Result<Playlist> {
        let path = format!("users/{owner_uid}/playlists/{kind}");
        self.send_json(
            self.request(Method::GET, &path)
                .query(&[("rich-tracks", "true")]),
        )
        .await
    }

    pub async fn create_playlist(&self, title: &str, visibility: &str) -> Result<Playlist> {
        let path = format!("users/{}/playlists/create", self.uid);
        self.send_json_no_retry(
            self.request(Method::POST, &path)
                .query(&[("title", title), ("visibility", visibility)]),
        )
        .await
    }

    pub async fn rename_playlist(&self, kind: u64, new_title: &str) -> Result<Playlist> {
        let path = format!("users/{}/playlists/{kind}/name", self.uid);
        self.send_json(
            self.request(Method::POST, &path)
                .form(&[("value", new_title)]),
        )
        .await
    }

    pub async fn delete_playlist(&self, kind: u64) -> Result<()> {
        let path = format!("users/{}/playlists/{kind}/delete", self.uid);
        let _: serde_json::Value = self.send_json(self.request(Method::POST, &path)).await?;
        Ok(())
    }

    pub async fn playlist_add_track(
        &self,
        kind: u64,
        revision: i64,
        track_id: &str,
        album_id: Option<&str>,
    ) -> Result<Playlist> {
        self.playlist_add_tracks_batch(kind, revision, &[(track_id, album_id)], 0)
            .await
    }

    pub async fn playlist_add_tracks_batch(
        &self,
        kind: u64,
        revision: i64,
        tracks: &[(&str, Option<&str>)],
        at_index: usize,
    ) -> Result<Playlist> {
        let path = format!("users/{}/playlists/{kind}/change-relative", self.uid);
        let track_objs: Vec<serde_json::Value> = tracks
            .iter()
            .map(|(tid, aid)| match aid {
                Some(a) => json!({ "id": tid, "albumId": a }),
                None => json!({ "id": tid }),
            })
            .collect();
        let diff = json!([{ "op": "insert", "at": at_index, "tracks": track_objs }]).to_string();
        let rev_str = revision.to_string();
        self.send_json(
            self.request(Method::POST, &path)
                .form(&[("diff", diff.as_str()), ("revision", rev_str.as_str())]),
        )
        .await
    }

    pub async fn playlist_remove_track(
        &self,
        kind: u64,
        revision: i64,
        index: usize,
    ) -> Result<Playlist> {
        let path = format!("users/{}/playlists/{kind}/change-relative", self.uid);
        let diff = json!([{ "op": "delete", "from": index, "to": index + 1 }]).to_string();
        let rev_str = revision.to_string();
        self.send_json(
            self.request(Method::POST, &path)
                .form(&[("diff", diff.as_str()), ("revision", rev_str.as_str())]),
        )
        .await
    }

    pub async fn get_landing(&self) -> Result<LandingResponse> {
        self.send_json(self.request(Method::GET, "landing3").query(&[(
            "blocks",
            "personalplaylists,new-releases,new-playlists,mixes,chart",
        )]))
        .await
    }

    /// Fetch the full list of new release album IDs (`GET /landing3/new-releases`, up to 100 items).
    pub async fn get_new_release_ids(&self) -> Result<NewReleasesResponse> {
        self.send_json(self.request(Method::GET, "landing3/new-releases"))
            .await
    }

    /// Resolve up to `limit` (capped at 100) new releases into full `Album` objects preserving order.
    pub async fn get_new_releases(&self, limit: usize) -> Result<(String, Vec<Album>)> {
        let resp = self.get_new_release_ids().await?;
        let ids: Vec<String> = resp
            .new_releases
            .into_iter()
            .filter(|id| !id.is_empty())
            .take(limit.min(100))
            .collect();
        let albums = self.get_albums_by_ids(&ids).await?;
        let title = if resp.title.trim().is_empty() {
            "Новые релизы".to_string()
        } else {
            resp.title
        };
        Ok((title, albums))
    }

    pub async fn search(&self, query: &str, kind: &str, page: u32) -> Result<SearchResponse> {
        self.send_json(self.request(Method::GET, "search").query(&[
            ("text", query),
            ("type", kind),
            ("page", &page.to_string()),
            ("nocorrect", "false"),
        ]))
        .await
    }

    pub async fn get_artist_brief(&self, artist_id: &str) -> Result<ArtistBriefInfo> {
        let path = format!("artists/{artist_id}/brief-info");
        self.send_json(
            self.request(Method::GET, &path)
                .query(&[("popular-tracks-count", "15")]),
        )
        .await
    }

    /// Fetch paginated direct albums for an artist (`GET /artists/{id}/direct-albums`).
    /// Always passes explicit `page` and `page-size` (clamped 1..=100) because omitting `page-size`
    /// causes Yandex to return thousands of albums in a single response for prolific artists.
    pub async fn get_artist_direct_albums(
        &self,
        artist_id: &str,
        page: u32,
        page_size: u32,
        sort_by: &str,
    ) -> Result<ArtistDirectAlbumsResponse> {
        let path = format!("artists/{artist_id}/direct-albums");
        let safe_size = page_size.clamp(1, 100);
        let sort = if sort_by.trim().is_empty() {
            "year"
        } else {
            sort_by
        };
        self.send_json(self.request(Method::GET, &path).query(&[
            ("page", page.to_string()),
            ("page-size", safe_size.to_string()),
            ("sort-by", sort.to_string()),
        ]))
        .await
    }

    pub async fn get_album_with_tracks(&self, album_id: &str) -> Result<AlbumWithTracks> {
        let path = format!("albums/{album_id}/with-tracks");
        self.send_json(self.request(Method::GET, &path)).await
    }

    async fn fetch_text_with_retry(&self, url: &str) -> Result<String> {
        const BACKOFF_MS: [u64; 2] = [200, 500];
        for (attempt, delay_ms) in BACKOFF_MS.iter().copied().map(Some).chain([None]).enumerate() {
            let resp = match self.http.get(url).send().await {
                Ok(r) => r,
                Err(e) if is_retryable_reqwest_err(&e) => {
                    if let Some(ms) = delay_ms {
                        tracing::debug!(
                            "Lyrics download transient error (attempt {}): {e}",
                            attempt + 1
                        );
                        tokio::time::sleep(Duration::from_millis(ms)).await;
                        continue;
                    }
                    return Err(e.into());
                }
                Err(e) => return Err(e.into()),
            };
            let status = resp.status();
            if !status.is_success() {
                if is_retryable_http_status(status.as_u16())
                    && let Some(ms) = delay_ms
                {
                    tracing::debug!(
                        "Lyrics download HTTP {} (attempt {}), retrying",
                        status.as_u16(),
                        attempt + 1
                    );
                    tokio::time::sleep(Duration::from_millis(ms)).await;
                    continue;
                }
                anyhow::bail!("Lyrics download HTTP {}", status.as_u16());
            }
            match resp.text().await {
                Ok(t) => return Ok(t),
                Err(e) if is_retryable_reqwest_err(&e) => {
                    if let Some(ms) = delay_ms {
                        tracing::debug!(
                            "Lyrics download body read error (attempt {}): {e}",
                            attempt + 1
                        );
                        tokio::time::sleep(Duration::from_millis(ms)).await;
                        continue;
                    }
                    return Err(e.into());
                }
                Err(e) => return Err(e.into()),
            }
        }
        anyhow::bail!("Lyrics download failed after retries")
    }

    /// Fetch synced LRC lyrics (falls back to plain TEXT if synced isn't available).
    pub async fn get_lyrics(&self, track_id: &str) -> Result<TrackLyrics> {
        let mut last_err: Option<anyhow::Error> = None;
        for (fmt, synced) in [("LRC", true), ("TEXT", false)] {
            let ts = Utc::now().timestamp();
            let sign = sign_lyrics(track_id, ts);
            let path = format!("tracks/{track_id}/lyrics");
            let rb = self.request(Method::GET, &path).query(&[
                ("sign", sign),
                ("timeStamp", ts.to_string()),
                ("format", fmt.to_string()),
            ]);
            let meta = match self.send_json::<LyricsApiResponse>(rb).await {
                Ok(m) => m,
                Err(e) => {
                    let msg = e.to_string();
                    if msg.contains("HTTP 401")
                        || msg.contains("HTTP 403")
                        || msg.contains("HTTP 429")
                    {
                        tracing::warn!(
                            track_id,
                            format = fmt,
                            "Lyrics metadata request failed: {msg}"
                        );
                        return Err(e).context("Failed to fetch lyrics metadata");
                    }
                    if msg.contains("HTTP 404")
                        || msg.contains("not-found")
                        || msg.contains("no-lyrics")
                    {
                        tracing::debug!(
                            track_id,
                            format = fmt,
                            "Lyrics format unavailable: {msg}"
                        );
                    } else {
                        tracing::warn!(track_id, format = fmt, "Lyrics metadata error: {msg}");
                        last_err = Some(e);
                    }
                    continue;
                }
            };
            let Some(url) = meta.download_url.filter(|u| !u.trim().is_empty()) else {
                continue;
            };
            let text = match self.fetch_text_with_retry(&url).await {
                Ok(t) => t,
                Err(e) => {
                    tracing::warn!(track_id, format = fmt, "Lyrics download failed: {e}");
                    last_err = Some(e);
                    continue;
                }
            };
            let lines = if synced {
                parse_lrc(&text)
            } else {
                text.lines()
                    .map(|l| LyricLine {
                        time_secs: 0.0,
                        text: l.trim().to_string(),
                    })
                    .collect()
            };
            if !lines.is_empty() {
                return Ok(TrackLyrics {
                    track_id: track_id.to_string(),
                    synced,
                    lines,
                    writers: meta.writers,
                });
            }
        }
        if let Some(err) = last_err {
            return Err(err).context("Не удалось загрузить текст песни");
        }
        anyhow::bail!("Текст песни недоступен")
    }

    pub async fn rotor_session_new(&self, seeds: Vec<String>) -> Result<RotorSessionResponse> {
        self.rotor_session_new_full(&RotorSessionNewOptions {
            seeds,
            allow_explicit: true,
            ..Default::default()
        })
        .await
    }

    pub async fn rotor_session_new_full(
        &self,
        opts: &RotorSessionNewOptions,
    ) -> Result<RotorSessionResponse> {
        let mut body = serde_json::Map::new();
        body.insert("seeds".into(), json!(opts.seeds));
        body.insert("includeTracksInResponse".into(), json!(true));
        body.insert("includeWaveModel".into(), json!(true));
        body.insert("interactive".into(), json!(true));
        body.insert("useIchwill".into(), json!(true));
        if opts.incognito {
            body.insert("incognito".into(), json!(true));
        }
        body.insert("allowExplicit".into(), json!(opts.allow_explicit));
        if opts.child {
            body.insert("child".into(), json!(true));
        }
        if let Some(ref tid) = opts.track_to_start_from {
            body.insert("trackToStartFrom".into(), json!(tid));
        }
        if !opts.queue.is_empty() {
            body.insert("queue".into(), json!(opts.queue));
        }
        if !opts.sessions.is_empty() {
            body.insert("sessions".into(), json!(opts.sessions));
        }
        let mut req = self.request(Method::POST, "rotor/session/new").json(&body);
        if opts.ai_content_reduced {
            req = req.header("X-Yandex-Music-AI-Content-Rate", "reduced");
        }
        self.send_json(req).await
    }

    pub async fn rotor_session_clone(
        &self,
        session_id: &str,
        queue: &[String],
        feedbacks: &[RotorFeedbackPayload],
        incognito: bool,
        allow_explicit: bool,
        ai_content_reduced: bool,
    ) -> Result<RotorSessionResponse> {
        let path = format!("rotor/session/{session_id}/clone");
        let mut body = serde_json::Map::new();
        body.insert("queue".into(), json!(queue));
        body.insert("allowExplicit".into(), json!(allow_explicit));
        if incognito {
            body.insert("incognito".into(), json!(true));
        }
        if !feedbacks.is_empty() {
            body.insert("feedbacks".into(), json!(feedbacks));
        }
        let mut req = self.request(Method::POST, &path).json(&body);
        if ai_content_reduced {
            req = req.header("X-Yandex-Music-AI-Content-Rate", "reduced");
        }
        self.send_json(req).await
    }

    pub async fn rotor_session_tracks(
        &self,
        session_id: &str,
        queue: &[String],
    ) -> Result<RotorSessionResponse> {
        self.rotor_session_tracks_full(session_id, queue, &[], false)
            .await
    }

    pub async fn rotor_session_tracks_full(
        &self,
        session_id: &str,
        queue: &[String],
        feedbacks: &[RotorFeedbackPayload],
        ai_content_reduced: bool,
    ) -> Result<RotorSessionResponse> {
        let path = format!("rotor/session/{session_id}/tracks");
        let mut body = serde_json::Map::new();
        body.insert("queue".into(), json!(queue));
        if !feedbacks.is_empty() {
            body.insert("feedbacks".into(), json!(feedbacks));
        }
        let mut req = self.request(Method::POST, &path).json(&body);
        if ai_content_reduced {
            req = req.header("X-Yandex-Music-AI-Content-Rate", "reduced");
        }
        self.send_json(req).await
    }

    pub async fn rotor_session_feedbacks_batch(
        &self,
        session_id: &str,
        feedbacks: &[RotorFeedbackPayload],
    ) -> Result<()> {
        if feedbacks.is_empty() {
            return Ok(());
        }
        let path = format!("rotor/session/{session_id}/feedbacks/");
        let body = json!({ "feedbacks": feedbacks });
        let _: serde_json::Value = self
            .send_json(self.request(Method::POST, &path).json(&body))
            .await?;
        Ok(())
    }

    pub async fn rotor_wave_settings(&self) -> Result<WaveSettingsResponse> {
        self.send_json(
            self.request(Method::GET, "rotor/wave/settings")
                .query(&[("seeds", "user:onyourwave")]),
        )
        .await
    }

    pub async fn rotor_stations_list(&self) -> Result<Vec<RotorStationItem>> {
        self.send_json(self.request(Method::GET, "rotor/stations/list"))
            .await
    }

    pub async fn rotor_stations_dashboard(&self) -> Result<RotorDashboardResponse> {
        self.send_json(self.request(Method::GET, "rotor/stations/dashboard"))
            .await
    }

    pub async fn rotor_station_info(&self, station_id: &str) -> Result<Option<RotorStationItem>> {
        let path = format!("rotor/station/{station_id}/info");
        let list: Vec<RotorStationItem> = self.send_json(self.request(Method::GET, &path)).await?;
        Ok(list.into_iter().next())
    }

    pub async fn rotor_station_settings2(
        &self,
        station_id: &str,
        mood_energy: &str,
        diversity: &str,
        language: &str,
    ) -> Result<()> {
        let path = format!("rotor/station/{station_id}/settings2");
        let body = json!({
            "moodEnergy": mood_energy,
            "diversity": diversity,
            "language": language,
        });
        let _: serde_json::Value = self
            .send_json(self.request(Method::POST, &path).json(&body))
            .await?;
        Ok(())
    }

    pub async fn rotor_wave_last(&self) -> Result<Option<RotorLastWave>> {
        let val: serde_json::Value = self
            .send_json(self.request(Method::GET, "rotor/wave/last"))
            .await?;
        if val.is_null() {
            return Ok(None);
        }
        let parsed: RotorLastWave = serde_json::from_value(val)?;
        if parsed.seeds.is_empty() && parsed.name.is_empty() {
            Ok(None)
        } else {
            Ok(Some(parsed))
        }
    }

    pub async fn rotor_wave_last_reset(&self) -> Result<()> {
        let _: serde_json::Value = self
            .send_json(self.request(Method::POST, "rotor/wave/last/reset").json(&json!({})))
            .await?;
        Ok(())
    }

    pub async fn rotor_generative_stream(
        &self,
        station_id: &str,
    ) -> Result<GenerativeStreamResponse> {
        let path = format!("rotor/station/{station_id}/stream");
        self.send_json(self.request(Method::GET, &path)).await
    }

    pub async fn rotor_generative_feedback(
        &self,
        station_id: &str,
        stream_id: &str,
        event_type: &str,
    ) -> Result<()> {
        let path = format!("rotor/station/{station_id}/feedback");
        let body = json!({
            "type": event_type,
            "timestamp": Utc::now().to_rfc3339(),
            "streamId": stream_id,
        });
        let _: serde_json::Value = self
            .send_json(self.request(Method::POST, &path).json(&body))
            .await?;
        Ok(())
    }

    // ─────────────────────────── Multivibe ("Моя волна на двоих") ───────────────────────────

    fn multivibe_request(&self, method: Method, path: &str) -> RequestBuilder {
        self.request(method, path)
            .header("X-Yandex-Music-Without-Invocation-Info", "true")
    }

    /// List all "My Wave for Two" rooms (`GET /wave/rooms`).
    pub async fn get_multivibe_rooms(&self) -> Result<Vec<MultivibeRoom>> {
        self.send_json(self.multivibe_request(Method::GET, "wave/rooms"))
            .await
    }

    /// Fetch details for a single "My Wave for Two" room (`GET /wave/rooms/{roomId}`).
    pub async fn get_multivibe_room(&self, room_id: &str) -> Result<MultivibeRoom> {
        let path = format!("wave/rooms/{room_id}");
        self.send_json(self.multivibe_request(Method::GET, &path))
            .await
    }

    /// Create a new "My Wave for Two" invite room (`POST /wave/rooms`).
    pub async fn create_multivibe_room(&self) -> Result<MultivibeRoom> {
        let resp = self
            .multivibe_request(Method::POST, "wave/rooms")
            .send()
            .await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&text)
                && val.get("name").and_then(|v| v.as_str()) == Some("ROOM_LIMIT_EXCEEDED")
            {
                anyhow::bail!(
                    "Достигнут лимит совместных волн в Яндекс Музыке — удали лишнюю комнату"
                );
            }
            let snippet: String = text.chars().take(300).collect();
            anyhow::bail!(
                "Yandex API HTTP {}: {}",
                status.as_u16(),
                snippet
            );
        }
        parse_maybe_wrapped_json(&text)
    }

    /// Accept a friend's invite link and merge waves (`PUT /wave/rooms/{roomId}/enter`).
    pub async fn enter_multivibe_room(&self, room_id: &str) -> Result<MultivibeEnterResult> {
        let path = format!("wave/rooms/{room_id}/enter");
        let resp = self.multivibe_request(Method::PUT, &path).send().await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) {
                match val.get("name").and_then(|v| v.as_str()) {
                    Some("ROOM_DUPLICATION") => {
                        let existing_room_id = val
                            .pointer("/details/correctRoomId")
                            .and_then(|v| v.as_str())
                            .unwrap_or(room_id)
                            .to_string();
                        return Ok(MultivibeEnterResult::Duplicate { existing_room_id });
                    }
                    Some("ROOM_LIMIT_EXCEEDED") => {
                        anyhow::bail!(
                            "Достигнут лимит совместных волн в Яндекс Музыке — удали лишнюю комнату"
                        );
                    }
                    _ => {}
                }
            }
            let snippet: String = text.chars().take(300).collect();
            anyhow::bail!(
                "Yandex API HTTP {}: {}",
                status.as_u16(),
                snippet
            );
        }
        let room: MultivibeRoom = parse_maybe_wrapped_json(&text)?;
        Ok(MultivibeEnterResult::Joined(Box::new(room)))
    }

    /// Rename a "My Wave for Two" room (`PUT /wave/rooms/{roomId}`).
    pub async fn rename_multivibe_room(
        &self,
        room_id: &str,
        new_name: &str,
    ) -> Result<MultivibeRoom> {
        let path = format!("wave/rooms/{room_id}");
        let body = json!({ "name": new_name });
        self.send_json(self.multivibe_request(Method::PUT, &path).json(&body))
            .await
    }

    /// Leave / remove a "My Wave for Two" room (`PUT /wave/rooms/{roomId}/exit`).
    pub async fn exit_multivibe_room(&self, room_id: &str) -> Result<()> {
        let path = format!("wave/rooms/{room_id}/exit");
        let resp = self.multivibe_request(Method::PUT, &path).send().await?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            let snippet: String = text.chars().take(300).collect();
            anyhow::bail!(
                "Yandex API HTTP {}: {}",
                status.as_u16(),
                snippet
            );
        }
        Ok(())
    }

    /// Fetch cross-device listening history from Yandex Music (`GET /music-history`).
    pub async fn get_music_history(&self, full_models_count: usize) -> Result<Vec<Track>> {
        let resp: MusicHistoryResponse = self
            .send_json(
                self.request(Method::GET, "music-history")
                    .query(&[("fullModelsCount", full_models_count.to_string())]),
            )
            .await?;
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for tab in resp.history_tabs {
            for item in tab.items {
                for entry in item.tracks {
                    if let Some(track) = entry.data.and_then(|d| d.full_model)
                        && !track.id.is_empty() && seen.insert(track.id.clone()) {
                            out.push(track);
                        }
                }
            }
        }
        Ok(out)
    }

    /// Fetch tracks similar to a given track (`GET /tracks/{id}/similar`).
    pub async fn get_similar_tracks(&self, track_id: &str) -> Result<Vec<Track>> {
        let path = format!("tracks/{track_id}/similar");
        let resp: SimilarTracksResponse = self.send_json(self.request(Method::GET, &path)).await?;
        Ok(resp.similar_tracks)
    }

    /// Fetch track credits (performers, authors, producers, etc.) via `GET tracks/{id}/credits`.
    pub async fn get_track_credits(&self, track_id: &str) -> Result<Vec<TrackCreditItem>> {
        let path = format!("tracks/{track_id}/credits");
        let resp: TrackCreditsResponse = self.send_json(self.request(Method::GET, &path)).await?;
        Ok(resp.credits)
    }

    /// Translate lyric lines via Google Translate `gtx` endpoint in batches of up to 20 lines
    /// (keeping each chunk <= 1400 chars). Preserves empty lines and always aligns to `lines.len()`.
    pub async fn translate_lyrics_lines(
        &self,
        lines: &[String],
        target_lang: &str,
    ) -> Result<Vec<String>> {
        if lines.is_empty() {
            return Ok(Vec::new());
        }
        let tl = target_lang.trim();
        let tl = if tl.is_empty() { "ru" } else { tl };
        let mut translated = vec![String::new(); lines.len()];
        let batches = batch_non_empty_lines(lines);
        for batch in batches {
            let joined = batch
                .iter()
                .map(|(_, text)| *text)
                .collect::<Vec<_>>()
                .join("\n");
            let resp = self
                .http
                .post("https://translate.googleapis.com/translate_a/single")
                .query(&[
                    ("client", "gtx"),
                    ("sl", "auto"),
                    ("tl", tl),
                    ("dt", "t"),
                ])
                .form(&[("q", joined.as_str())])
                .send()
                .await
                .context("translate request failed")?;
            let status = resp.status();
            let text = resp.text().await.context("translate response read failed")?;
            if !status.is_success() {
                let snippet: String = text.chars().take(200).collect();
                anyhow::bail!("Translate HTTP {}: {}", status.as_u16(), snippet);
            }
            let val: serde_json::Value =
                serde_json::from_str(&text).context("Invalid JSON from translate endpoint")?;
            let block = parse_gtx_response(&val);
            let aligned = align_translated_batch(&block, batch.len());
            for ((orig_idx, _), line) in batch.into_iter().zip(aligned) {
                translated[orig_idx] = line;
            }
        }
        Ok(translated)
    }

    /// Report playback progress / completion to Yandex Music so recommendations & history stay in sync.
    pub async fn send_play_audio(
        &self,
        track: &Track,
        play_id: &str,
        from: &str,
        total_played_seconds: f64,
        end_position_seconds: f64,
    ) -> Result<()> {
        let track_len = track.duration_secs();
        let mut form: Vec<(&str, String)> = vec![
            ("track-id", track.id.clone()),
            ("play-id", play_id.to_string()),
            ("from", from.to_string()),
            ("uid", self.uid.to_string()),
            ("timestamp", Utc::now().to_rfc3339()),
            ("track-length-seconds", format!("{track_len:.3}")),
            ("total-played-seconds", format!("{total_played_seconds:.3}")),
            ("end-position-seconds", format!("{end_position_seconds:.3}")),
        ];
        if let Some(aid) = track.album_id() {
            form.push(("album-id", aid.to_string()));
        }
        let resp = self
            .request(Method::POST, "play-audio")
            .form(&form)
            .send()
            .await?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            let snippet: String = text.chars().take(200).collect();
            tracing::warn!(
                track_id = %track.id,
                status = status.as_u16(),
                "play-audio returned non-success status: {snippet}"
            );
            anyhow::bail!("play-audio HTTP {}: {snippet}", status.as_u16());
        }
        Ok(())
    }
}

pub fn parse_lrc(lrc: &str) -> Vec<LyricLine> {
    let mut lines = Vec::new();
    let mut offset_secs = 0.0f64;
    for raw in lrc.lines() {
        let mut rest = raw.trim();
        let mut timestamps = Vec::new();
        while rest.starts_with('[') {
            let Some(close) = rest.find(']') else {
                break;
            };
            let tag = &rest[1..close];
            if let Some((m, sec)) = tag.split_once(':')
                && let (Ok(mins), Ok(secs)) = (m.trim().parse::<f64>(), sec.trim().parse::<f64>())
                && mins.is_finite()
                && mins >= 0.0
                && secs.is_finite()
                && secs >= 0.0
                && (mins * 60.0 + secs).is_finite()
            {
                timestamps.push(mins * 60.0 + secs);
                rest = rest[close + 1..].trim_start();
            } else {
                // Support standard LRC `[offset:±ms]` header (positive shifts lyrics earlier).
                if timestamps.is_empty()
                    && let Some((key, val)) = tag.split_once(':')
                    && key.trim().eq_ignore_ascii_case("offset")
                    && let Ok(ms) = val.trim().parse::<f64>()
                    && ms.is_finite()
                {
                    offset_secs = ms / 1000.0;
                }
                // Stop if this leading tag is metadata like [ar:...] or malformed
                if timestamps.is_empty() {
                    rest = "";
                }
                break;
            }
        }
        if !timestamps.is_empty() {
            let text = rest.trim();
            for t in timestamps {
                let adjusted = t - offset_secs;
                if adjusted.is_finite() {
                    lines.push(LyricLine {
                        time_secs: adjusted.max(0.0),
                        text: text.to_string(),
                    });
                }
            }
        }
    }
    lines.sort_by(|a, b| {
        a.time_secs
            .partial_cmp(&b.time_secs)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    lines
}

fn batch_non_empty_lines(lines: &[String]) -> Vec<Vec<(usize, &str)>> {
    const MAX_LINES: usize = 20;
    const MAX_CHARS: usize = 1400;

    let mut batches: Vec<Vec<(usize, &str)>> = Vec::new();
    let mut current: Vec<(usize, &str)> = Vec::new();
    let mut current_chars: usize = 0;

    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let line_chars = trimmed.chars().count();
        let added_chars = if current.is_empty() {
            line_chars
        } else {
            1 + line_chars
        };
        if !current.is_empty()
            && (current.len() >= MAX_LINES || current_chars + added_chars > MAX_CHARS)
        {
            batches.push(std::mem::take(&mut current));
            current_chars = 0;
        }
        if !current.is_empty() {
            current_chars += 1;
        }
        current_chars += line_chars;
        current.push((idx, trimmed));
    }
    if !current.is_empty() {
        batches.push(current);
    }
    batches
}

fn parse_gtx_response(val: &serde_json::Value) -> String {
    let mut out = String::new();
    if let Some(segments) = val.get(0).and_then(|v| v.as_array()) {
        for seg in segments {
            if let Some(piece) = seg
                .as_array()
                .and_then(|a| a.first())
                .and_then(|v| v.as_str())
            {
                out.push_str(piece);
            }
        }
    }
    out
}

fn align_translated_batch(translated_block: &str, expected_len: usize) -> Vec<String> {
    if expected_len == 0 {
        return Vec::new();
    }
    let mut parts: Vec<String> = translated_block
        .split('\n')
        .map(|s| s.trim_end_matches('\r').to_string())
        .collect();
    if parts.len() == expected_len + 1 && parts.last().is_some_and(|s| s.is_empty()) {
        parts.pop();
    }
    if parts.len() > expected_len {
        let tail = parts.split_off(expected_len - 1);
        let merged = tail
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        parts.push(merged);
    }
    while parts.len() < expected_len {
        parts.push(String::new());
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_credits_response_unwraps_live_envelope() {
        let raw = r#"{"result": {"credits": [{"title": "Исполнитель", "value": "Кино"}, {"title": "Автор слов", "value": "Виктор Цой"}]}}"#;
        // Must not prematurely match outer object with empty credits
        assert!(serde_json::from_str::<TrackCreditsResponse>(raw).is_err());
        let val: serde_json::Value = serde_json::from_str(raw).unwrap();
        let parsed: TrackCreditsResponse =
            serde_json::from_value(val.get("result").unwrap().clone()).unwrap();
        assert_eq!(parsed.credits.len(), 2);
        assert_eq!(parsed.credits[0].title, "Исполнитель");
        assert_eq!(parsed.credits[0].value, "Кино");

        let unwrapped = r#"{"credits": [{"title": "Лейбл", "value": "Maschina"}]}"#;
        let direct: TrackCreditsResponse = serde_json::from_str(unwrapped).unwrap();
        assert_eq!(direct.credits.len(), 1);
        assert_eq!(direct.credits[0].value, "Maschina");
    }

    #[test]
    fn gtx_batching_parsing_and_alignment() {
        let lines: Vec<String> = vec![
            "Hello".into(),
            "".into(),
            "World".into(),
            "   ".into(),
            "Bye".into(),
        ];
        let batches = batch_non_empty_lines(&lines);
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0], vec![(0, "Hello"), (2, "World"), (4, "Bye")]);

        let resp = serde_json::json!([
            [
                ["Привет\n", "Hello\n", null, null, 10],
                ["Мир\n", "World\n", null, null, 10],
                ["Пока", "Bye", null, null, 10],
                [null, null, "Privet"]
            ],
            null,
            "en"
        ]);
        let block = parse_gtx_response(&resp);
        let aligned = align_translated_batch(&block, 3);
        assert_eq!(aligned, vec!["Привет", "Мир", "Пока"]);

        // Under-split pads cleanly
        assert_eq!(align_translated_batch("OnlyOne", 3), vec!["OnlyOne", "", ""]);
        // Over-split merges cleanly without losing text
        assert_eq!(align_translated_batch("A\nB\nC", 2), vec!["A", "B C"]);
        // Trailing newline stripped
        assert_eq!(align_translated_batch("A\nB\n", 2), vec!["A", "B"]);

        // Batch respects 20-line and 1400-char caps
        let many: Vec<String> = (0..45).map(|i| format!("Line number {i}")).collect();
        let b_many = batch_non_empty_lines(&many);
        assert_eq!(b_many.len(), 3);
        assert_eq!(b_many[0].len(), 20);
        assert_eq!(b_many[1].len(), 20);
        assert_eq!(b_many[2].len(), 5);

        let long_lines: Vec<String> = (0..5).map(|_| "x".repeat(500)).collect();
        let b_long = batch_non_empty_lines(&long_lines);
        assert!(b_long.len() >= 3);
        for b in b_long {
            let joined_len: usize = b.iter().map(|(_, s)| s.chars().count()).sum::<usize>()
                + b.len().saturating_sub(1);
            assert!(joined_len <= 1400);
        }
    }

    #[test]
    fn parse_lrc_expands_multi_timestamps_and_ignores_meta() {
        let sample = "[ar:Artist]\n[00:10.00][01:05.50]Repeated chorus\n[00:20.25]Verse line";
        let parsed = parse_lrc(sample);
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].text, "Repeated chorus");
        assert!((parsed[0].time_secs - 10.0).abs() < 1e-6);
        assert_eq!(parsed[1].text, "Verse line");
        assert!((parsed[1].time_secs - 20.25).abs() < 1e-6);
        assert_eq!(parsed[2].text, "Repeated chorus");
        assert!((parsed[2].time_secs - 65.5).abs() < 1e-6);

        let with_offset = "[offset:500]\n[00:10.00]Shifted earlier\n[00:00.20]Clamped to zero";
        let shifted = parse_lrc(with_offset);
        assert_eq!(shifted.len(), 2);
        assert!((shifted[0].time_secs - 0.0).abs() < 1e-6);
        assert!((shifted[1].time_secs - 9.5).abs() < 1e-6);

        let malformed = "[offset:inf]\n[inf:00.00]Bad inf\n[-01:00.00]Negative min\n[00:-5.00]Negative sec\n[00:NaN]Bad nan\n[1e308:00.00]Overflow\n[00:05.00]Valid";
        let filtered = parse_lrc(malformed);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].text, "Valid");
        assert!((filtered[0].time_secs - 5.0).abs() < 1e-6);
    }

    #[test]
    fn parse_maybe_wrapped_json_unwraps_envelope_for_all_default_structs() {
        let wrapped_artist = r#"{
            "invocationInfo": {"req-id": "123"},
            "result": {
                "artist": {"id": 6373919, "name": "плм"},
                "lastReleases": [{"id": 45451495, "title": "коммершл", "year": 2026}]
            }
        }"#;
        let parsed: ArtistBriefInfo = parse_maybe_wrapped_json(wrapped_artist).unwrap();
        assert_eq!(parsed.artist.id, "6373919");
        assert_eq!(parsed.artist.name, "плм");
        assert_eq!(parsed.last_releases.len(), 1);
        assert_eq!(parsed.last_releases[0].id, "45451495");

        let wrapped_direct = r#"{
            "result": {
                "pager": {"page": 0, "perPage": 60, "total": 29},
                "albums": [{"id": 45451495, "title": "коммершл", "year": 2026}]
            }
        }"#;
        let direct: ArtistDirectAlbumsResponse = parse_maybe_wrapped_json(wrapped_direct).unwrap();
        assert_eq!(direct.pager.total, 29);
        assert_eq!(direct.albums.len(), 1);
        assert_eq!(direct.albums[0].id, "45451495");

        let bare_nr = r#"{"id": "new-releases", "title": "Новые релизы", "newReleases": [45451495]}"#;
        let nr: NewReleasesResponse = parse_maybe_wrapped_json(bare_nr).unwrap();
        assert_eq!(nr.new_releases, vec!["45451495"]);

        let wrapped_null = r#"{"result": null}"#;
        let null_val: serde_json::Value = parse_maybe_wrapped_json(wrapped_null).unwrap();
        assert!(null_val.is_null());

        let bare_array = r#"[{"id": 45451495, "title": "коммершл"}]"#;
        let albums: Vec<Album> = parse_maybe_wrapped_json(bare_array).unwrap();
        assert_eq!(albums.len(), 1);
        assert_eq!(albums[0].id, "45451495");

        let error_envelope = r#"{
            "invocationInfo": {"req-id": "err-1"},
            "error": {"name": "not-found", "message": "Artist not found"}
        }"#;
        let err = parse_maybe_wrapped_json::<ArtistBriefInfo>(error_envelope).unwrap_err();
        assert!(err.to_string().contains("not-found"));
        assert!(err.to_string().contains("Artist not found"));

        let error_with_null_result = r#"{
            "result": null,
            "error": {"name": "validate", "message": "Bad param"}
        }"#;
        let err2 = parse_maybe_wrapped_json::<ArtistBriefInfo>(error_with_null_result).unwrap_err();
        assert!(err2.to_string().contains("validate"));
        assert!(err2.to_string().contains("Bad param"));

        let error_with_extra_key = r#"{
            "error": {"name": "rate-limit", "message": "Too many requests"},
            "extra": true
        }"#;
        let err3 = parse_maybe_wrapped_json::<ArtistBriefInfo>(error_with_extra_key).unwrap_err();
        assert!(err3.to_string().contains("rate-limit"));

        let mismatched_result_with_extra = r#"{
            "result": "unexpected-string",
            "extra": 1
        }"#;
        assert!(parse_maybe_wrapped_json::<ArtistBriefInfo>(mismatched_result_with_extra).is_err());

        let unavailable_track = r#"{
            "id": 123,
            "title": "Blocked",
            "available": false,
            "error": "no-rights"
        }"#;
        let tr: Track = parse_maybe_wrapped_json(unavailable_track).unwrap();
        assert_eq!(tr.id, "123");
        assert_eq!(tr.error.as_deref(), Some("no-rights"));
    }

    #[test]
    fn retryable_http_status_excludes_auth_and_rights_errors() {
        for code in [408, 425, 429, 500, 502, 503, 504] {
            assert!(is_retryable_http_status(code), "expected {code} retryable");
        }
        for code in [400, 401, 403, 404, 410, 451] {
            assert!(!is_retryable_http_status(code), "expected {code} fatal");
        }
    }

    #[tokio::test]
    async fn track_like_and_dislike_endpoints_use_canonical_paths_and_parse_revision() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let responses = [
                r#"{"result":{"revision":1527}}"#,
                r#"{"result":{"revision":1528}}"#,
                r#"{"result":"ok"}"#,
                r#"{"result":"ok"}"#,
            ];
            let mut captured = Vec::new();
            for body in responses {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap();
                let raw = String::from_utf8_lossy(&buf[..n]).to_string();
                captured.push(raw);
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
            captured
        });

        let cli =
            NoctuneApiClient::new_with_base_url("test-token", 42, format!("http://{addr}"))
                .unwrap();
        assert_eq!(cli.like_track("6228762").await.unwrap(), Some(1527));
        assert_eq!(cli.unlike_track("6228762").await.unwrap(), Some(1528));
        cli.dislike_track("6228762").await.unwrap();
        cli.undislike_track("6228762").await.unwrap();

        let captured = server.await.unwrap();
        let expected_paths = [
            "POST /users/42/likes/tracks/add-multiple HTTP/1.1",
            "POST /users/42/likes/tracks/remove HTTP/1.1",
            "POST /users/42/dislikes/tracks/add-multiple HTTP/1.1",
            "POST /users/42/dislikes/tracks/remove HTTP/1.1",
        ];
        for (req, expected_line) in captured.iter().zip(expected_paths.iter()) {
            assert!(
                req.starts_with(expected_line),
                "expected request line `{expected_line}`, got:\n{req}"
            );
            assert!(
                req.ends_with("track-ids=6228762"),
                "expected form body `track-ids=6228762`, got:\n{req}"
            );
        }
        assert_eq!(
            parse_like_revision(&serde_json::json!("ok")),
            None
        );
        assert_eq!(
            parse_like_revision(&serde_json::json!({"revision": 99})),
            Some(99)
        );
    }

    #[tokio::test]
    async fn create_playlist_does_not_retry_on_500_and_send_play_audio_checks_status() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = Arc::clone(&hits);
        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                hits_srv.fetch_add(1, Ordering::SeqCst);
                let mut buf = vec![0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let body = r#"{"error":"boom"}"#;
                let resp = format!(
                    "HTTP/1.1 500 Internal Server Error\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let cli =
            NoctuneApiClient::new_with_base_url("test-token", 42, format!("http://{addr}"))
                .unwrap();
        assert!(cli.create_playlist("Test", "private").await.is_err());
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        let track = Track {
            id: "1".into(),
            duration_ms: 10_000,
            ..Default::default()
        };
        assert!(cli.send_play_audio(&track, "pid", "test", 5.0, 5.0).await.is_err());
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn get_lyrics_propagates_auth_error_instead_of_unavailable() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let body = r#"{"error":"unauthorized"}"#;
            let resp = format!(
                "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        });

        let cli =
            NoctuneApiClient::new_with_base_url("test-token", 42, format!("http://{addr}"))
                .unwrap();
        let err = cli.get_lyrics("123").await.unwrap_err();
        let full = format!("{err:#}");
        assert!(
            full.contains("401"),
            "expected HTTP 401 error to propagate, got: {full}"
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn get_liked_albums_fetches_beyond_300() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            // 1 GET for liked album IDs (305 items) + 4 chunked POST /albums calls
            let ids_body = serde_json::to_string(
                &(1..=305u64)
                    .map(|id| serde_json::json!({ "id": id }))
                    .collect::<Vec<_>>(),
            )
            .unwrap();
            let mut post_count = 0usize;
            for i in 0..5 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap();
                let raw = String::from_utf8_lossy(&buf[..n]);
                let body = if i == 0 {
                    ids_body.clone()
                } else {
                    assert!(raw.starts_with("POST /albums HTTP/1.1"));
                    post_count += 1;
                    let start = (i - 1) * 100 + 1;
                    let end = (i * 100).min(305);
                    serde_json::to_string(
                        &(start..=end)
                            .map(|id| serde_json::json!({ "id": id, "title": format!("A{id}") }))
                            .collect::<Vec<_>>(),
                    )
                    .unwrap()
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
            post_count
        });

        let cli =
            NoctuneApiClient::new_with_base_url("test-token", 42, format!("http://{addr}"))
                .unwrap();
        let albums = cli.get_liked_albums().await.unwrap();
        assert_eq!(albums.len(), 305);
        assert_eq!(server.await.unwrap(), 4);
    }
}
