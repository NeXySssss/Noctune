use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use std::path::PathBuf;
#[cfg(feature = "native-js-solver")]
use std::sync::atomic::AtomicU8;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use bytes::Bytes;
use chrono::Utc;
use futures_util::future::join_all;
use parking_lot::RwLock;
use reqwest::Method;
use serde_json::{Value, json};
use url::Url;

use crate::error::{Result, YtMusicError};
use crate::innertube::{YtCookieAuth, YtEndpointConfig};
use crate::models::{InnerTubeClientKind, YtAudioFormat, YtResolvedStream};
use crate::transport::YtGatewayRouter;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use crate::transport::normalize_yt_proxy_url;

pub type YtResolverFuture<'a> =
    Pin<Box<dyn Future<Output = Result<YtResolvedStream>> + Send + 'a>>;

pub trait YtStreamResolver: Send + Sync {
    fn resolve_streams<'a>(&'a self, video_id: &'a str) -> YtResolverFuture<'a>;
}

pub type CookieRotatedCallback = Arc<dyn Fn(String) + Send + Sync>;

#[cfg(feature = "native-js-solver")]
const TV_SAMSUNG_UA: &str = "Mozilla/5.0 (SMART-TV; Linux; Tizen 2.4.0) AppleWebKit/538.1 (KHTML, like Gecko) Version/2.4.0 TV Safari/538.1";
#[cfg(feature = "native-js-solver")]
const TV_PLAYER_CACHE_TTL: Duration = Duration::from_secs(6 * 3600);
#[cfg(feature = "native-js-solver")]
const TV_DISK_CACHE_MAX_AGE_SECS: i64 = 6 * 3600;
#[cfg(feature = "native-js-solver")]
const TV_AD_FREE_SKIP_PYV_THRESHOLD: u8 = 3;

#[cfg(feature = "native-js-solver")]
#[derive(Debug, Clone)]
struct LoadedTvPlayer {
    sts: u32,
    loaded_at: Instant,
}

pub struct NativeYtStreamResolver {
    router: Arc<YtGatewayRouter>,
    endpoints: YtEndpointConfig,
    auth: RwLock<Option<YtCookieAuth>>,
    auth_gen: AtomicUsize,
    visitor_data: RwLock<Option<String>>,
    clients: Vec<InnerTubeClientKind>,
    cookie_rotated_cb: Arc<RwLock<Option<CookieRotatedCallback>>>,
    #[cfg(feature = "native-js-solver")]
    js_solver: Arc<crate::js_solver::YtJsSolver>,
    #[cfg(feature = "native-js-solver")]
    tv_player: Arc<RwLock<Option<LoadedTvPlayer>>>,
    #[cfg(feature = "native-js-solver")]
    tv_init_lock: Arc<tokio::sync::Mutex<()>>,
    #[cfg(feature = "native-js-solver")]
    tv_account_ad_free_streak: AtomicU8,
}

impl std::fmt::Debug for NativeYtStreamResolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativeYtStreamResolver")
            .field("clients", &self.clients)
            .field("youtubei_base_url", &self.endpoints.youtubei_base_url)
            .finish()
    }
}

impl NativeYtStreamResolver {
    pub fn new(router: Arc<YtGatewayRouter>) -> Self {
        Self::with_endpoints(router, YtEndpointConfig::default())
    }

    pub fn with_endpoints(router: Arc<YtGatewayRouter>, endpoints: YtEndpointConfig) -> Self {
        Self {
            router,
            endpoints,
            auth: RwLock::new(None),
            auth_gen: AtomicUsize::new(0),
            visitor_data: RwLock::new(None),
            clients: vec![
                InnerTubeClientKind::AndroidVr,
                InnerTubeClientKind::Ios,
                InnerTubeClientKind::Tv,
                InnerTubeClientKind::WebRemix,
            ],
            cookie_rotated_cb: Arc::new(RwLock::new(None)),
            #[cfg(feature = "native-js-solver")]
            js_solver: Arc::new(crate::js_solver::YtJsSolver::new()),
            #[cfg(feature = "native-js-solver")]
            tv_player: Arc::new(RwLock::new(None)),
            #[cfg(feature = "native-js-solver")]
            tv_init_lock: Arc::new(tokio::sync::Mutex::new(())),
            #[cfg(feature = "native-js-solver")]
            tv_account_ad_free_streak: AtomicU8::new(0),
        }
    }

    pub fn with_clients(mut self, clients: Vec<InnerTubeClientKind>) -> Self {
        if !clients.is_empty() {
            self.clients = clients;
        }
        self
    }

    pub fn set_auth(&self, auth: Option<YtCookieAuth>) {
        let mut guard = self.auth.write();
        *guard = auth;
        self.auth_gen.fetch_add(1, Ordering::AcqRel);
        #[cfg(feature = "native-js-solver")]
        self.tv_account_ad_free_streak.store(0, Ordering::Release);
    }

    pub fn set_cookie_rotated_cb(&self, cb: Option<CookieRotatedCallback>) {
        *self.cookie_rotated_cb.write() = cb;
    }

    pub fn set_visitor_data(&self, visitor_data: Option<String>) {
        *self.visitor_data.write() = visitor_data.filter(|s| !s.trim().is_empty());
    }

    #[cfg(feature = "native-js-solver")]
    fn is_real_youtube_endpoint(&self) -> bool {
        let base = self.endpoints.youtubei_base_url.trim_end_matches('/');
        base.eq_ignore_ascii_case("https://music.youtube.com")
            || base.eq_ignore_ascii_case("https://www.youtube.com")
            || base.eq_ignore_ascii_case("https://youtubei.googleapis.com")
    }

    #[cfg(any(
        feature = "native-js-solver",
        not(any(target_os = "android", target_os = "ios"))
    ))]
    fn has_authenticated_tv_auth(&self) -> bool {
        #[cfg(feature = "native-js-solver")]
        {
            self.is_real_youtube_endpoint()
                && self
                    .auth
                    .read()
                    .as_ref()
                    .is_some_and(YtCookieAuth::is_authenticated)
        }
        #[cfg(not(feature = "native-js-solver"))]
        {
            false
        }
    }

    /// Pre-warm the embedded QuickJS `TVHTML5` cipher/`n` solver in the background at app startup
    /// (loading from disk cache in ~10 ms or fetching `tv-player-ias.js` once if stale).
    pub async fn warm_tv_player(&self) {
        #[cfg(feature = "native-js-solver")]
        if self.has_authenticated_tv_auth()
            && let Err(e) = self.ensure_tv_player_ready(false).await
        {
            tracing::debug!("Background TV player JS pre-warm skipped: {e}");
        }
    }

    #[cfg(feature = "native-js-solver")]
    async fn ensure_tv_player_ready(&self, force_refresh: bool) -> Result<u32> {
        if !force_refresh
            && let Some(ref loaded) = *self.tv_player.read()
            && loaded.loaded_at.elapsed() < TV_PLAYER_CACHE_TTL
        {
            return Ok(loaded.sts);
        }

        let _lock = self.tv_init_lock.lock().await;
        if !force_refresh
            && let Some(ref loaded) = *self.tv_player.read()
            && loaded.loaded_at.elapsed() < TV_PLAYER_CACHE_TTL
        {
            return Ok(loaded.sts);
        }

        // Fast path: restore pre-processed solver from disk cache (~10 ms, zero network!).
        if !force_refresh
            && let Ok(Some(disk)) = tokio::task::spawn_blocking(|| {
                crate::js_solver::load_disk_cached_tv_player(TV_DISK_CACHE_MAX_AGE_SECS)
            })
            .await
        {
            match self.js_solver.load_prepared(disk.preprocessed_player).await {
                Ok(()) => {
                    tracing::info!(
                        sts = disk.sts,
                        "Loaded cached YouTube TV JS solver from disk into QuickJS"
                    );
                    *self.tv_player.write() = Some(LoadedTvPlayer {
                        sts: disk.sts,
                        loaded_at: Instant::now(),
                    });
                    return Ok(disk.sts);
                }
                Err(e) => {
                    tracing::debug!("Cached TV JS solver rejected by QuickJS ({e}); re-fetching");
                }
            }
        }

        // Fetch `https://www.youtube.com/tv` ANONYMOUSLY (zero cookies — never touches user session!)
        let tv_headers = vec![("User-Agent".to_string(), TV_SAMSUNG_UA.to_string())];
        let tv_resp = self
            .router
            .send_routed(Method::GET, "https://www.youtube.com/tv", &tv_headers, None)
            .await?;
        if !tv_resp.status().is_success() {
            return Err(YtMusicError::StreamExtractionFailed(format!(
                "YouTube /tv config returned HTTP {}",
                tv_resp.status().as_u16()
            )));
        }
        let tv_html = tv_resp.text().await?;
        let js_url = crate::js_solver::extract_tv_js_url(&tv_html).ok_or_else(|| {
            YtMusicError::StreamExtractionFailed("missing jsUrl in YouTube /tv HTML".into())
        })?;

        let js_resp = self
            .router
            .send_routed(Method::GET, &js_url, &tv_headers, None)
            .await?;
        if !js_resp.status().is_success() {
            return Err(YtMusicError::StreamExtractionFailed(format!(
                "YouTube player JS returned HTTP {}",
                js_resp.status().as_u16()
            )));
        }
        let player_js = js_resp.text().await?;
        let sts = crate::js_solver::extract_sts_from_js(&player_js).ok_or_else(|| {
            YtMusicError::StreamExtractionFailed("missing signatureTimestamp in player JS".into())
        })?;

        let t0 = Instant::now();
        let prepared = self.js_solver.preprocess(player_js).await?;
        tracing::info!(
            sts,
            preprocess_ms = t0.elapsed().as_millis(),
            "Preprocessed YouTube TV player JS natively in embedded QuickJS"
        );

        let cache_entry = crate::js_solver::DiskCachedTvPlayer {
            player_url: js_url,
            sts,
            preprocessed_player: prepared,
            saved_at_unix: Utc::now().timestamp(),
        };
        let _ = tokio::task::spawn_blocking(move || {
            crate::js_solver::save_disk_cached_tv_player(&cache_entry);
        })
        .await;

        *self.tv_player.write() = Some(LoadedTvPlayer {
            sts,
            loaded_at: Instant::now(),
        });
        Ok(sts)
    }

    fn persist_set_cookie_rotations(&self, headers: &reqwest::header::HeaderMap, auth_gen: usize) {
        let mut rotated_pairs = Vec::new();
        for val in headers.get_all(reqwest::header::SET_COOKIE) {
            if let Ok(s) = val.to_str()
                && let Some(first) = s.split(';').next()
                && first.contains('=')
            {
                rotated_pairs.push(first.trim().to_string());
            }
        }
        if rotated_pairs.is_empty() {
            return;
        }
        let joined = rotated_pairs.join("; ");
        let merged = {
            let mut auth_guard = self.auth.write();
            if self.auth_gen.load(Ordering::Acquire) != auth_gen {
                return;
            }
            let Some(current) = auth_guard.as_mut() else {
                return;
            };
            if current.raw_cookie.is_empty() {
                return;
            }
            let Some(merged) = merge_rotated_cookies(&current.raw_cookie, &joined) else {
                return;
            };
            current.raw_cookie = merged.clone();
            current.sapisid = crate::innertube::extract_sapisid_from_cookie(&merged);
            merged
        };

        let cb = self.cookie_rotated_cb.read().clone();
        if let Some(cb) = cb {
            tracing::info!("Persisting rotated YouTube cookies from native YouTube response");
            cb(merged);
        }
    }

    #[cfg(feature = "native-js-solver")]
    async fn send_tv_player_request(
        &self,
        video_id: &str,
        sts: u32,
        pyv: bool,
        auth: &YtCookieAuth,
        auth_gen: usize,
    ) -> Result<Value> {
        let vd = self.visitor_data.read().clone();
        let mut client_obj = serde_json::Map::new();
        client_obj.insert("clientName".to_string(), json!("TVHTML5"));
        client_obj.insert("clientVersion".to_string(), json!("5.20260707"));
        client_obj.insert("deviceMake".to_string(), json!("Samsung"));
        client_obj.insert("deviceModel".to_string(), json!("UKS9800"));
        client_obj.insert("osName".to_string(), json!("Tizen"));
        client_obj.insert("osVersion".to_string(), json!("2.4.0"));
        client_obj.insert("userAgent".to_string(), json!(TV_SAMSUNG_UA));
        client_obj.insert("hl".to_string(), json!(self.endpoints.hl));
        client_obj.insert("gl".to_string(), json!(self.endpoints.gl));
        if let Some(ref v) = vd {
            client_obj.insert("visitorData".to_string(), json!(v));
        }

        let mut playback_ctx = serde_json::Map::new();
        playback_ctx.insert(
            "contentPlaybackContext".to_string(),
            json!({
                "html5Preference": "HTML5_PREF_WANTS",
                "signatureTimestamp": sts,
            }),
        );
        if pyv {
            playback_ctx.insert("adPlaybackContext".to_string(), json!({ "pyv": true }));
        }

        let payload = json!({
            "videoId": video_id,
            "contentCheckOk": true,
            "racyCheckOk": true,
            "context": {
                "client": Value::Object(client_obj),
                "user": { "lockedSafetyMode": false }
            },
            "playbackContext": Value::Object(playback_ctx),
        });

        let origin = "https://www.youtube.com";
        let mut headers = vec![
            ("Content-Type".to_string(), "application/json".to_string()),
            ("User-Agent".to_string(), TV_SAMSUNG_UA.to_string()),
            ("X-YouTube-Client-Name".to_string(), "7".to_string()),
            ("X-YouTube-Client-Version".to_string(), "5.20260707".to_string()),
            ("Origin".to_string(), origin.to_string()),
            ("Referer".to_string(), format!("{origin}/")),
        ];
        if let Some(ref v) = vd {
            headers.push(("X-Goog-Visitor-Id".to_string(), v.clone()));
        }
        headers.extend(auth.build_auth_headers(origin, Utc::now().timestamp()));

        let body_bytes = Bytes::from(
            serde_json::to_vec(&payload)
                .map_err(|e| YtMusicError::StreamExtractionFailed(e.to_string()))?,
        );
        let resp = self
            .router
            .send_routed(
                Method::POST,
                "https://www.youtube.com/youtubei/v1/player?prettyPrint=false",
                &headers,
                Some(body_bytes),
            )
            .await?;

        self.persist_set_cookie_rotations(resp.headers(), auth_gen);

        let status = resp.status();
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(YtMusicError::RateLimited("TVHTML5 player HTTP 429".into()));
        }
        if !status.is_success() {
            return Err(YtMusicError::StreamExtractionFailed(format!(
                "TVHTML5 native player returned HTTP {}",
                status.as_u16()
            )));
        }

        let text = resp.text().await?;
        let parsed: Value = serde_json::from_str(&text).map_err(|e| {
            YtMusicError::StreamExtractionFailed(format!("invalid TVHTML5 JSON: {e}"))
        })?;

        if let Some(new_vd) = parsed
            .pointer("/responseContext/visitorData")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            *self.visitor_data.write() = Some(new_vd.to_string());
        }

        let play_status = parsed
            .pointer("/playabilityStatus/status")
            .and_then(Value::as_str)
            .unwrap_or("OK");
        let play_reason = parsed
            .pointer("/playabilityStatus/reason")
            .and_then(Value::as_str)
            .unwrap_or(play_status);

        if play_status.eq_ignore_ascii_case("LOGIN_REQUIRED") {
            return Err(YtMusicError::Unauthorized(format!(
                "TVHTML5 LOGIN_REQUIRED: {play_reason}"
            )));
        }
        if !play_status.eq_ignore_ascii_case("OK") {
            return Err(YtMusicError::StreamExtractionFailed(format!(
                "TVHTML5 playability={play_status}: {play_reason}"
            )));
        }

        Ok(parsed)
    }

    /// Pure-Rust authenticated `TVHTML5` (`Samsung`) Dual-URL resolver with in-process QuickJS
    /// `signatureCipher` + `n` deciphering (~250 ms total, zero Python/yt-dlp!).
    ///
    /// Fires `pyv=false` (full `0..EOF` stream) and `pyv=true` (instant `0..1 MiB` head stream)
    /// in parallel in a single RTT. When `pyv=false` carries a pre-roll ad gate (non-Premium
    /// accounts), attaches the byte-identical `head_url` (`pyv=true`) for instant Chunk 0..7
    /// playback (~65s buffer) while `url` (`pyv=false`) warms up for seamless `1 MiB..EOF` handoff.
    #[cfg(feature = "native-js-solver")]
    async fn probe_tv_authenticated_native(&self, video_id: &str) -> Result<YtResolvedStream> {
        let (auth, auth_gen) = {
            let guard = self.auth.read();
            let cur_gen = self.auth_gen.load(Ordering::Acquire);
            let auth = guard
                .clone()
                .filter(YtCookieAuth::is_authenticated)
                .ok_or_else(|| {
                    YtMusicError::Unauthorized(
                        "YouTube cookies required for authenticated TVHTML5".into(),
                    )
                })?;
            (auth, cur_gen)
        };
        let mut sts = self.ensure_tv_player_ready(false).await?;
        let mut retried_stale_sts = false;
        let skip_speculative_pyv = self.tv_account_ad_free_streak.load(Ordering::Acquire)
            >= TV_AD_FREE_SKIP_PYV_THRESHOLD;

        let (full_val, mut head_val): (Value, Option<Value>) = loop {
            let (full_res, head_res) = if skip_speculative_pyv {
                (
                    self.send_tv_player_request(video_id, sts, false, &auth, auth_gen)
                        .await,
                    None,
                )
            } else {
                let (full_r, head_r) = tokio::join!(
                    self.send_tv_player_request(video_id, sts, false, &auth, auth_gen),
                    self.send_tv_player_request(video_id, sts, true, &auth, auth_gen),
                );
                (full_r, head_r.ok())
            };
            match full_res {
                Ok(v) => break (v, head_res),
                Err(YtMusicError::StreamExtractionFailed(ref msg))
                    if !retried_stale_sts && msg.contains("page needs to be reloaded") =>
                {
                    retried_stale_sts = true;
                    sts = self.ensure_tv_player_ready(true).await?;
                }
                Err(e) => return Err(e),
            }
        };

        let has_ads = tv_response_has_ads(&full_val);
        if has_ads {
            if self.auth_gen.load(Ordering::Acquire) == auth_gen {
                self.tv_account_ad_free_streak.store(0, Ordering::Release);
            }
            if skip_speculative_pyv && head_val.is_none() {
                head_val = self
                    .send_tv_player_request(video_id, sts, true, &auth, auth_gen)
                    .await
                    .ok();
            }
        } else if self.auth_gen.load(Ordering::Acquire) == auth_gen {
            let cur = self.tv_account_ad_free_streak.load(Ordering::Acquire);
            if cur < TV_AD_FREE_SKIP_PYV_THRESHOLD {
                self.tv_account_ad_free_streak
                    .store(cur.saturating_add(1), Ordering::Release);
            }
        }
        let loudness_db = full_val
            .pointer("/playerConfig/audioConfig/loudnessDb")
            .or_else(|| full_val.pointer("/audioConfig/loudnessDb"))
            .and_then(Value::as_f64)
            .map(|f| f as f32);
        let (raw_full, mut duration_secs) = extract_raw_tv_audio_entries(&full_val);
        if raw_full.is_empty() {
            return Err(YtMusicError::StreamExtractionFailed(format!(
                "TVHTML5 returned no audio formats for {video_id}"
            )));
        }

        let raw_head = if has_ads {
            head_val
                .as_ref()
                .map(|v| extract_raw_tv_audio_entries(v).0)
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        let mut sig_challenges: Vec<String> = Vec::new();
        let mut n_challenges: Vec<String> = Vec::new();
        for raw in raw_full.iter().chain(raw_head.iter()) {
            if let Some(ref s) = raw.sig_s
                && !sig_challenges.contains(s)
            {
                sig_challenges.push(s.clone());
            }
            if let Some(ref n) = raw.n_val
                && !n_challenges.contains(n)
            {
                n_challenges.push(n.clone());
            }
        }

        let solved = self.js_solver.solve(sig_challenges, n_challenges).await?;

        let mut head_by_itag: std::collections::HashMap<u32, (String, Option<u64>)> =
            std::collections::HashMap::new();
        for raw in raw_head {
            if let Some(hurl) = decipher_raw_tv_entry(&raw, &solved) {
                head_by_itag.insert(raw.itag, (hurl, raw.content_length));
            }
        }

        let mut formats = Vec::with_capacity(raw_full.len());
        for raw in raw_full {
            let Some(final_url) = decipher_raw_tv_entry(&raw, &solved) else {
                continue;
            };
            if duration_secs.is_none() {
                duration_secs = raw.approx_duration_secs;
            }
            let head_url = head_by_itag.get(&raw.itag).and_then(|(hurl, hlen)| {
                let len_compatible = match (*hlen, raw.content_length) {
                    (Some(a), Some(b)) => a == b,
                    _ => true,
                };
                if len_compatible {
                    Some(hurl.clone())
                } else {
                    None
                }
            });
            formats.push(YtAudioFormat {
                itag: raw.itag,
                expires_at_unix: parse_expire_unix(&final_url),
                url: final_url,
                head_url,
                mime_type: raw.mime_type,
                codec: raw.codec,
                container: raw.container,
                bitrate_bps: raw.bitrate_bps,
                sample_rate_hz: raw.sample_rate_hz,
                content_length: raw.content_length,
                loudness_db,
                client_used: InnerTubeClientKind::Tv,
                user_agent: TV_SAMSUNG_UA.to_string(),
            });
        }

        if formats.is_empty() {
            return Err(YtMusicError::StreamExtractionFailed(format!(
                "TVHTML5 native decipher produced no playable audio URLs for {video_id}"
            )));
        }

        tracing::debug!(
            video_id,
            has_ads,
            formats = formats.len(),
            dual_head_count = formats.iter().filter(|f| f.head_url.is_some()).count(),
            "Resolved YouTube audio stream natively via TVHTML5 + embedded QuickJS"
        );

        let preferred_opus = select_preferred_opus(&formats);
        let preferred_m4a = select_preferred_m4a(&formats);
        Ok(YtResolvedStream {
            video_id: video_id.to_string(),
            formats,
            preferred_opus,
            preferred_m4a,
            loudness_db,
            duration_secs,
        })
    }

    async fn probe_client(
        &self,
        client_kind: InnerTubeClientKind,
        video_id: &str,
    ) -> Result<(Vec<YtAudioFormat>, Option<f32>, Option<u64>)> {
        let vd = self.visitor_data.read().clone();
        let mut client_obj = serde_json::Map::new();
        client_obj.insert("clientName".to_string(), json!(client_kind.client_name()));
        client_obj.insert(
            "clientVersion".to_string(),
            json!(match client_kind {
                InnerTubeClientKind::WebRemix => self.endpoints.client_version.as_str(),
                _ => client_kind.client_version(),
            }),
        );
        client_obj.insert("hl".to_string(), json!(self.endpoints.hl));
        client_obj.insert("gl".to_string(), json!(self.endpoints.gl));
        if let Some(ref v) = vd {
            client_obj.insert("visitorData".to_string(), json!(v));
        }

        match client_kind {
            InnerTubeClientKind::AndroidVr => {
                client_obj.insert("deviceMake".to_string(), json!("Oculus"));
                client_obj.insert("deviceModel".to_string(), json!("Quest 3"));
                client_obj.insert("androidSdkVersion".to_string(), json!(32));
                client_obj.insert("osName".to_string(), json!("Android"));
                client_obj.insert("osVersion".to_string(), json!("12L"));
            }
            InnerTubeClientKind::Ios => {
                client_obj.insert("deviceMake".to_string(), json!("Apple"));
                client_obj.insert("deviceModel".to_string(), json!("iPhone16,2"));
                client_obj.insert("osName".to_string(), json!("iPhone"));
                client_obj.insert("osVersion".to_string(), json!("18.3.2.22D82"));
            }
            InnerTubeClientKind::Tv | InnerTubeClientKind::WebRemix => {}
        }

        let payload = json!({
            "videoId": video_id,
            "contentCheckOk": true,
            "racyCheckOk": true,
            "context": {
                "client": Value::Object(client_obj),
                "user": { "lockedSafetyMode": false }
            }
        });

        let configured_base = self.endpoints.youtubei_base_url.trim_end_matches('/');
        let base_url = if client_kind != InnerTubeClientKind::WebRemix
            && configured_base.eq_ignore_ascii_case("https://music.youtube.com")
        {
            "https://www.youtube.com"
        } else {
            configured_base
        };
        let url = format!("{base_url}/youtubei/v1/player?prettyPrint=false");

        let origin = if client_kind == InnerTubeClientKind::WebRemix {
            self.endpoints.music_base_url.trim_end_matches('/')
        } else if client_kind == InnerTubeClientKind::Tv
            && (base_url.eq_ignore_ascii_case("https://youtubei.googleapis.com")
                || base_url.eq_ignore_ascii_case("https://www.youtube.com"))
        {
            "https://www.youtube.com"
        } else {
            base_url
        };
        let mut headers = vec![
            ("Content-Type".to_string(), "application/json".to_string()),
            (
                "User-Agent".to_string(),
                client_kind.user_agent().to_string(),
            ),
            (
                "X-YouTube-Client-Name".to_string(),
                client_kind.client_id_header().to_string(),
            ),
            (
                "X-YouTube-Client-Version".to_string(),
                match client_kind {
                    InnerTubeClientKind::WebRemix => self.endpoints.client_version.clone(),
                    _ => client_kind.client_version().to_string(),
                },
            ),
        ];
        if matches!(client_kind, InnerTubeClientKind::WebRemix | InnerTubeClientKind::Tv) {
            headers.push(("Origin".to_string(), origin.to_string()));
        }

        if let Some(ref v) = vd {
            headers.push(("X-Goog-Visitor-Id".to_string(), v.clone()));
        }
        let (auth_opt, auth_gen) =
            if matches!(client_kind, InnerTubeClientKind::WebRemix | InnerTubeClientKind::Tv) {
                let guard = self.auth.read();
                let cur_gen = self.auth_gen.load(Ordering::Acquire);
                (guard.clone().filter(YtCookieAuth::is_authenticated), cur_gen)
            } else {
                (None, 0)
            };
        if let Some(ref auth) = auth_opt {
            headers.extend(auth.build_auth_headers(origin, Utc::now().timestamp()));
        }

        let body_bytes = Bytes::from(
            serde_json::to_vec(&payload)
                .map_err(|e| YtMusicError::StreamExtractionFailed(e.to_string()))?,
        );
        let resp = self
            .router
            .send_routed(Method::POST, &url, &headers, Some(body_bytes))
            .await?;

        if auth_opt.as_ref().is_some_and(|a| !a.raw_cookie.is_empty()) {
            self.persist_set_cookie_rotations(resp.headers(), auth_gen);
        }

        let status = resp.status();
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(YtMusicError::RateLimited("player HTTP 429".to_string()));
        }
        if !status.is_success() {
            return Err(YtMusicError::StreamExtractionFailed(format!(
                "{} player returned HTTP {}",
                client_kind.client_name(),
                status.as_u16()
            )));
        }

        let text = resp.text().await?;
        let val: Value = serde_json::from_str(&text)
            .map_err(|e| YtMusicError::StreamExtractionFailed(format!("invalid player JSON: {e}")))?;

        if let Some(new_vd) = val
            .pointer("/responseContext/visitorData")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            *self.visitor_data.write() = Some(new_vd.to_string());
        }

        let playability_status = val
            .pointer("/playabilityStatus/status")
            .and_then(Value::as_str)
            .unwrap_or("OK");
        if !playability_status.eq_ignore_ascii_case("OK") {
            let reason = val
                .pointer("/playabilityStatus/reason")
                .and_then(Value::as_str)
                .unwrap_or(playability_status);
            return Err(YtMusicError::StreamExtractionFailed(format!(
                "{} playability={playability_status}: {reason}",
                client_kind.client_name()
            )));
        }

        Ok(parse_player_formats(&val, client_kind))
    }
}

impl YtStreamResolver for NativeYtStreamResolver {
    fn resolve_streams<'a>(&'a self, video_id: &'a str) -> YtResolverFuture<'a> {
        Box::pin(async move {
            validate_video_id(video_id)?;

            // Fast native path for authenticated real YouTube sessions:
            // Pure-Rust `TVHTML5` (`Samsung`) + `adPlaybackContext.pyv = true` (zero pre-roll ad
            // 403 gate!) + embedded QuickJS `sig`/`n` deciphering (~200 ms, zero Python/yt-dlp!).
            #[cfg(feature = "native-js-solver")]
            let mut tv_opus_fallback: Option<YtResolvedStream> = None;
            #[cfg(feature = "native-js-solver")]
            if self.has_authenticated_tv_auth() {
                match self.probe_tv_authenticated_native(video_id).await {
                    Ok(stream) if stream.preferred_m4a.is_some() => return Ok(stream),
                    Ok(stream) if stream.preferred_opus.is_some() => {
                        tracing::debug!(
                            "TVHTML5 native returned Opus-only for {video_id}; falling through for M4A"
                        );
                        tv_opus_fallback = Some(stream);
                    }
                    Err(err @ YtMusicError::Unauthorized(_)) => {
                        return Err(err);
                    }
                    Ok(_) => {}
                    Err(e) => {
                        tracing::debug!(
                            "TVHTML5 native QuickJS path failed for {video_id} ({e}); falling through"
                        );
                    }
                }
            }

            let mut all_formats: Vec<YtAudioFormat> = Vec::new();
            let mut best_loudness: Option<f32> = None;
            let mut best_duration: Option<u64> = None;
            #[cfg(feature = "native-js-solver")]
            if let Some(stream) = tv_opus_fallback {
                best_loudness = stream.loudness_db;
                best_duration = stream.duration_secs;
                all_formats.extend(stream.formats);
            }
            let mut last_err: Option<YtMusicError> = None;
            let mut login_err: Option<YtMusicError> = None;

            let mut found_m4a = false;
            let mut ingest = |client_kind: InnerTubeClientKind,
                              res: Result<(Vec<YtAudioFormat>, Option<f32>, Option<u64>)>|
             -> bool {
                match res {
                    Ok((formats, loudness, duration)) => {
                        if best_loudness.is_none() {
                            best_loudness = loudness;
                        }
                        if best_duration.is_none() {
                            best_duration = duration;
                        }
                        all_formats.extend(formats);
                    }
                    Err(e) => {
                        tracing::debug!(
                            "YT player probe failed on {} for {video_id}: {e}",
                            client_kind.client_name()
                        );
                        if login_err.is_none() && e.to_string().contains("LOGIN_REQUIRED") {
                            login_err = Some(e);
                        } else {
                            last_err = Some(e);
                        }
                    }
                }
                select_preferred_m4a(&all_formats).is_some()
            };

            // Probe primary anonymous clients (`AndroidVr`, `Ios`) in deterministic order so
            // residential IPs short-circuit immediately on M4A; fan out remaining clients in parallel.
            let split_at = self.clients.len().min(2);
            for &client_kind in &self.clients[..split_at] {
                let res = self.probe_client(client_kind, video_id).await;
                if ingest(client_kind, res) {
                    found_m4a = true;
                    break;
                }
            }
            if !found_m4a && split_at < self.clients.len() {
                let rest_futs = self.clients[split_at..].iter().copied().map(|client_kind| async move {
                    (client_kind, self.probe_client(client_kind, video_id).await)
                });
                for (client_kind, res) in join_all(rest_futs).await {
                    let _ = ingest(client_kind, res);
                }
            }

            if all_formats.is_empty() {
                return Err(login_err.or(last_err).unwrap_or_else(|| {
                    YtMusicError::StreamExtractionFailed(format!(
                        "no playable audio streams found for {video_id}"
                    ))
                }));
            }

            let preferred_opus = select_preferred_opus(&all_formats);
            let preferred_m4a = select_preferred_m4a(&all_formats);

            Ok(YtResolvedStream {
                video_id: video_id.to_string(),
                formats: all_formats,
                preferred_opus,
                preferred_m4a,
                loudness_db: best_loudness,
                duration_secs: best_duration,
            })
        })
    }
}

fn validate_video_id(video_id: &str) -> Result<()> {
    let trimmed = video_id.trim();
    if trimmed.is_empty()
        || trimmed.len() > 32
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(YtMusicError::NotFound(format!(
            "invalid YouTube video id: {video_id}"
        )));
    }
    Ok(())
}

fn json_u64(v: Option<&Value>) -> Option<u64> {
    let val = v?;
    val.as_u64()
        .or_else(|| val.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
}

fn json_u32(v: Option<&Value>) -> Option<u32> {
    json_u64(v).and_then(|n| u32::try_from(n).ok())
}

fn parse_expire_unix(stream_url: &str) -> i64 {
    if let Ok(parsed) = Url::parse(stream_url)
        && let Some((_, exp)) = parsed.query_pairs().find(|(k, _)| k == "expire")
        && let Ok(ts) = exp.parse::<i64>()
    {
        return ts;
    }
    Utc::now().timestamp() + 6 * 3600
}

fn parse_player_formats(
    val: &Value,
    client_kind: InnerTubeClientKind,
) -> (Vec<YtAudioFormat>, Option<f32>, Option<u64>) {
    let loudness_db = val
        .pointer("/playerConfig/audioConfig/loudnessDb")
        .or_else(|| val.pointer("/audioConfig/loudnessDb"))
        .and_then(Value::as_f64)
        .map(|f| f as f32);

    let mut duration_secs = json_u64(val.pointer("/videoDetails/lengthSeconds"));

    let mut formats = Vec::new();
    let adaptive = val
        .pointer("/streamingData/adaptiveFormats")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();

    for entry in adaptive {
        let Some(url_str) = entry.get("url").and_then(Value::as_str) else {
            // Skip ciphered entries; fallback clients or yt-dlp will handle them.
            continue;
        };
        if url_str.trim().is_empty() {
            continue;
        }
        let mime_type = entry
            .get("mimeType")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let mime_lower = mime_type.to_ascii_lowercase();
        let itag = json_u32(entry.get("itag")).unwrap_or(0);

        let is_audio = mime_lower.starts_with("audio/")
            || matches!(itag, 774 | 249..=251 | 139..=141);
        if !is_audio {
            continue;
        }

        let (codec, container) = if mime_lower.contains("opus") || matches!(itag, 774 | 249..=251) {
            ("opus".to_string(), "webm".to_string())
        } else if mime_lower.contains("mp4a") || mime_lower.contains("aac") || matches!(itag, 139..=141) {
            ("aac".to_string(), "m4a".to_string())
        } else {
            continue;
        };

        if duration_secs.is_none()
            && let Some(ms) = json_u64(entry.get("approxDurationMs"))
        {
            duration_secs = Some(ms / 1000);
        }

        formats.push(YtAudioFormat {
            itag,
            url: url_str.to_string(),
            head_url: None,
            mime_type,
            codec,
            container,
            bitrate_bps: json_u32(entry.get("bitrate"))
                .or_else(|| json_u32(entry.get("averageBitrate")))
                .unwrap_or(0),
            sample_rate_hz: json_u32(entry.get("audioSampleRate")),
            content_length: json_u64(entry.get("contentLength")),
            expires_at_unix: parse_expire_unix(url_str),
            loudness_db,
            client_used: client_kind,
            user_agent: client_kind.user_agent().to_string(),
        });
    }

    (formats, loudness_db, duration_secs)
}

#[cfg(feature = "native-js-solver")]
struct RawTvAudioEntry {
    base_url: String,
    sig_sp: Option<String>,
    sig_s: Option<String>,
    n_val: Option<String>,
    itag: u32,
    mime_type: String,
    codec: String,
    container: String,
    bitrate_bps: u32,
    sample_rate_hz: Option<u32>,
    content_length: Option<u64>,
    approx_duration_secs: Option<u64>,
}

#[cfg(feature = "native-js-solver")]
fn tv_response_has_ads(val: &Value) -> bool {
    let has_non_empty_array = |key: &str| {
        val.get(key)
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty())
    };
    has_non_empty_array("adPlacements")
        || has_non_empty_array("adSlots")
        || has_non_empty_array("playerAds")
        || val
            .get("adBreakHeartbeatParams")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty())
}

#[cfg(feature = "native-js-solver")]
fn extract_raw_tv_audio_entries(val: &Value) -> (Vec<RawTvAudioEntry>, Option<u64>) {
    let mut duration_secs = json_u64(val.pointer("/videoDetails/lengthSeconds"));
    let mut raw_entries = Vec::new();
    let adaptive = val
        .pointer("/streamingData/adaptiveFormats")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();

    for entry in adaptive {
        let mime_type = entry
            .get("mimeType")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let mime_lower = mime_type.to_ascii_lowercase();
        let itag = json_u32(entry.get("itag")).unwrap_or(0);
        let is_audio = mime_lower.starts_with("audio/")
            || matches!(itag, 774 | 249..=251 | 139..=141);
        if !is_audio {
            continue;
        }
        let (codec, container) = if mime_lower.contains("opus") || matches!(itag, 774 | 249..=251) {
            ("opus".to_string(), "webm".to_string())
        } else if mime_lower.contains("mp4a")
            || mime_lower.contains("aac")
            || matches!(itag, 139..=141)
        {
            ("aac".to_string(), "m4a".to_string())
        } else {
            continue;
        };

        let (base_url, sig_sp, sig_s) = if let Some(u) = entry
            .get("url")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            (u.to_string(), None, None)
        } else if let Some(cipher_str) = entry
            .get("signatureCipher")
            .or_else(|| entry.get("cipher"))
            .and_then(Value::as_str)
            && let Some(parsed_c) = crate::js_solver::parse_signature_cipher(cipher_str)
        {
            (parsed_c.url, Some(parsed_c.sp), Some(parsed_c.s))
        } else {
            continue;
        };

        let n_val = crate::js_solver::extract_n_param(&base_url);
        let approx_duration_secs = json_u64(entry.get("approxDurationMs")).map(|ms| ms / 1000);
        if duration_secs.is_none() {
            duration_secs = approx_duration_secs;
        }

        raw_entries.push(RawTvAudioEntry {
            base_url,
            sig_sp,
            sig_s,
            n_val,
            itag,
            mime_type,
            codec,
            container,
            bitrate_bps: json_u32(entry.get("bitrate"))
                .or_else(|| json_u32(entry.get("averageBitrate")))
                .unwrap_or(0),
            sample_rate_hz: json_u32(entry.get("audioSampleRate")),
            content_length: json_u64(entry.get("contentLength")),
            approx_duration_secs,
        });
    }

    (raw_entries, duration_secs)
}

#[cfg(feature = "native-js-solver")]
fn decipher_raw_tv_entry(
    raw: &RawTvAudioEntry,
    solved: &crate::js_solver::SolvedChallenges,
) -> Option<String> {
    let sig_pair = match (&raw.sig_sp, &raw.sig_s) {
        (Some(sp), Some(s)) => {
            let dec_s = solved.sig.get(s)?;
            Some((sp.as_str(), dec_s.as_str()))
        }
        _ => None,
    };
    let new_n = raw
        .n_val
        .as_deref()
        .and_then(|n| solved.n.get(n).map(String::as_str));
    crate::js_solver::apply_deciphered_url(&raw.base_url, sig_pair, new_n)
}

pub fn select_preferred_opus(formats: &[YtAudioFormat]) -> Option<YtAudioFormat> {
    formats
        .iter()
        .filter(|f| f.is_opus())
        .max_by_key(|f| {
            let itag_rank = match f.itag {
                774 => 30,
                251 => 20,
                250 => 10,
                _ => 0,
            };
            (itag_rank, f.bitrate_bps)
        })
        .cloned()
}

pub fn select_preferred_m4a(formats: &[YtAudioFormat]) -> Option<YtAudioFormat> {
    formats
        .iter()
        .filter(|f| f.is_aac_m4a())
        .max_by_key(|f| {
            let itag_rank = match f.itag {
                141 => 30,
                140 => 20,
                139 => 10,
                _ => 0,
            };
            (itag_rank, f.bitrate_bps)
        })
        .cloned()
}

/// Merge updated auth cookies written back by `yt-dlp` (or `Set-Cookie`) into an existing
/// `Cookie` header string. Returns `Some(merged)` only when at least one tracked YouTube auth
/// cookie changed value or was newly added.
pub fn merge_rotated_cookies(original: &str, updated_header: &str) -> Option<String> {
    const ROTATABLE_KEYS: &[&str] = &[
        "__Secure-1PSIDTS",
        "__Secure-3PSIDTS",
        "SIDCC",
        "__Secure-1PSIDCC",
        "__Secure-3PSIDCC",
        "SAPISID",
        "__Secure-1PAPISID",
        "__Secure-3PAPISID",
        "SID",
        "__Secure-1PSID",
        "__Secure-3PSID",
        "HSID",
        "SSID",
        "APISID",
        "LOGIN_INFO",
    ];
    let mut updates: Vec<(String, String)> = Vec::new();
    for part in updated_header.split(';') {
        let Some((k, v)) = part.trim().split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        if val.is_empty() || !ROTATABLE_KEYS.contains(&key) {
            continue;
        }
        if let Some(existing) = updates.iter_mut().find(|(ek, _)| ek == key) {
            existing.1 = val.to_string();
        } else {
            updates.push((key.to_string(), val.to_string()));
        }
    }
    if updates.is_empty() {
        return None;
    }

    let mut pairs: Vec<(String, String)> = Vec::new();
    for part in original.split(';') {
        let Some((k, v)) = part.trim().split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        if key.is_empty() || val.is_empty() {
            continue;
        }
        if let Some(existing) = pairs.iter_mut().find(|(ek, _)| ek == key) {
            existing.1 = val.to_string();
        } else {
            pairs.push((key.to_string(), val.to_string()));
        }
    }

    let mut changed = false;
    for (uk, uv) in updates {
        if let Some(existing) = pairs.iter_mut().find(|(ek, _)| ek == &uk) {
            if existing.1 != uv {
                existing.1 = uv;
                changed = true;
            }
        } else {
            pairs.push((uk, uv));
            changed = true;
        }
    }

    if !changed {
        return None;
    }
    Some(
        pairs
            .into_iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("; "),
    )
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
struct ForegroundWaiterGuard {
    counter: Arc<AtomicUsize>,
    notify: Arc<tokio::sync::Notify>,
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl Drop for ForegroundWaiterGuard {
    fn drop(&mut self) {
        if self.counter.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.notify.notify_waiters();
        }
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[derive(Clone)]
pub struct YtDlpStreamResolver {
    pub binary_path: String,
    pub proxy_url: Option<String>,
    pub cookies_file: Option<PathBuf>,
    cookie_header: Arc<RwLock<Option<String>>>,
    pub timeout: Duration,
    cookie_rotated_cb: Arc<RwLock<Option<CookieRotatedCallback>>>,
    /// Serializes optional fallback `yt-dlp` invocations sharing the rotating cookie jar.
    exec_lock: Arc<tokio::sync::Mutex<()>>,
    /// Foreground track switches jump ahead of background lookahead prefetch.
    foreground_waiters: Arc<AtomicUsize>,
    foreground_done: Arc<tokio::sync::Notify>,
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl std::fmt::Debug for YtDlpStreamResolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("YtDlpStreamResolver")
            .field("binary_path", &self.binary_path)
            .field("has_proxy", &self.proxy_url.is_some())
            .field("has_cookies_file", &self.cookies_file.is_some())
            .field("has_cookie_header", &self.cookie_header.read().is_some())
            .field("timeout", &self.timeout)
            .finish()
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl Default for YtDlpStreamResolver {
    fn default() -> Self {
        Self {
            binary_path: "yt-dlp".to_string(),
            proxy_url: None,
            cookies_file: None,
            cookie_header: Arc::new(RwLock::new(None)),
            timeout: Duration::from_secs(20),
            cookie_rotated_cb: Arc::new(RwLock::new(None)),
            exec_lock: Arc::new(tokio::sync::Mutex::new(())),
            foreground_waiters: Arc::new(AtomicUsize::new(0)),
            foreground_done: Arc::new(tokio::sync::Notify::new()),
        }
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl YtDlpStreamResolver {
    pub fn new(proxy_url: Option<String>, cookies_file: Option<PathBuf>) -> Result<Self> {
        let normalized_proxy = match proxy_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => Some(normalize_yt_proxy_url(raw)?),
            None => None,
        };
        Ok(Self {
            binary_path: "yt-dlp".to_string(),
            proxy_url: normalized_proxy,
            cookies_file,
            cookie_header: Arc::new(RwLock::new(None)),
            timeout: Duration::from_secs(20),
            cookie_rotated_cb: Arc::new(RwLock::new(None)),
            exec_lock: Arc::new(tokio::sync::Mutex::new(())),
            foreground_waiters: Arc::new(AtomicUsize::new(0)),
            foreground_done: Arc::new(tokio::sync::Notify::new()),
        })
    }

    pub fn with_cookie_header(self, raw_cookie: Option<String>) -> Self {
        self.set_cookie_header(raw_cookie);
        self
    }

    pub fn set_cookie_header(&self, raw_cookie: Option<String>) {
        *self.cookie_header.write() = raw_cookie
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
    }

    pub fn with_cookie_rotated_cb(self, cb: Option<CookieRotatedCallback>) -> Self {
        self.set_cookie_rotated_cb(cb);
        self
    }

    pub fn set_cookie_rotated_cb(&self, cb: Option<CookieRotatedCallback>) {
        *self.cookie_rotated_cb.write() = cb;
    }

    pub async fn resolve_streams_with_priority(
        &self,
        video_id: &str,
        foreground: bool,
    ) -> Result<YtResolvedStream> {
        validate_video_id(video_id)?;

        let _fg_guard = if foreground {
            self.foreground_waiters.fetch_add(1, Ordering::AcqRel);
            Some(ForegroundWaiterGuard {
                counter: self.foreground_waiters.clone(),
                notify: self.foreground_done.clone(),
            })
        } else {
            while self.foreground_waiters.load(Ordering::Acquire) > 0 {
                let mut notified = std::pin::pin!(self.foreground_done.notified());
                notified.as_mut().enable();
                if self.foreground_waiters.load(Ordering::Acquire) == 0 {
                    break;
                }
                notified.await;
            }
            None
        };

        let _exec_guard = self.exec_lock.lock().await;
        let current_cookie = if self.cookies_file.is_none() {
            self.cookie_header.read().clone()
        } else {
            None
        };

        let watch_url = format!("https://www.youtube.com/watch?v={video_id}");
        let mut temp_cookies = match current_cookie.clone() {
            Some(cookie) => {
                tokio::task::spawn_blocking(move || write_temp_netscape_cookies(&cookie))
                    .await
                    .ok()
                    .flatten()
            }
            None => None,
        };

        let configured_binary = self.binary_path.clone();
        let binary = tokio::task::spawn_blocking(move || resolve_yt_dlp_binary(&configured_binary))
            .await
            .unwrap_or_else(|_| self.binary_path.clone());
        let run_yt_dlp = |extractor_args: Option<&str>| {
            let mut cmd = tokio::process::Command::new(&binary);
            cmd.args(["-j", "--no-playlist", "--no-warnings"]);
            if let Some(ref proxy) = self.proxy_url {
                cmd.args(["--proxy", proxy]);
            }
            if let Some(ref cookies) = self.cookies_file {
                cmd.arg("--cookies").arg(cookies);
            } else if let Some(path) = temp_cookies.as_ref().and_then(TempCookieFileGuard::path) {
                cmd.arg("--cookies").arg(path);
            }
            if let Some(ea) = extractor_args {
                cmd.args(["--extractor-args", ea]);
            }
            cmd.arg(&watch_url);
            cmd.kill_on_drop(true);
            cmd
        };

        let has_cookies = self.cookies_file.is_some() || temp_cookies.is_some();
        let primary_args = has_cookies
            .then_some("youtube:player_client=tv_downgraded;player_skip=webpage,initial_data");
        let mut output = tokio::time::timeout(self.timeout, run_yt_dlp(primary_args).output())
            .await
            .map_err(|_| {
                YtMusicError::StreamExtractionFailed("yt-dlp timed out".to_string())
            })?
            .map_err(|e| {
                YtMusicError::StreamExtractionFailed(format!("yt-dlp spawn failed: {e}"))
            })?;

        if !output.status.success() && has_cookies {
            let stderr_primary = String::from_utf8_lossy(&output.stderr);
            let is_auth_fail = stderr_primary.contains("cookies are no longer valid")
                || stderr_primary.contains("Sign in to confirm you")
                || stderr_primary.contains("LOGIN_REQUIRED");
            if !is_auth_fail
                && let Ok(Ok(fallback_out)) = tokio::time::timeout(
                    self.timeout,
                    run_yt_dlp(Some(
                        "youtube:player_client=tv_samsung;player_skip=webpage,initial_data",
                    ))
                    .output(),
                )
                .await
            {
                output = fallback_out;
            }
        }

        let rotated_merged = if let (Some(path), Some(orig_cookie)) = (
            temp_cookies.as_ref().and_then(TempCookieFileGuard::path),
            current_cookie.as_deref(),
        ) && let Ok(jar_text) = tokio::fs::read_to_string(path).await
        {
            let updated_header = crate::auth::parse_netscape_cookies_str(&jar_text);
            merge_rotated_cookies(orig_cookie, &updated_header)
        } else {
            None
        };
        if let Some(ref merged) = rotated_merged {
            *self.cookie_header.write() = Some(merged.clone());
        }
        let cb_opt = self.cookie_rotated_cb.read().clone();
        if let Some(temp) = temp_cookies.take() {
            temp.remove().await;
        }
        drop(_exec_guard);
        if let (Some(merged), Some(cb)) = (rotated_merged, cb_opt) {
            tracing::info!("Persisting rotated YouTube cookies updated by yt-dlp");
            cb(merged);
        }

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let preview: String = stderr.chars().take(240).collect();
            if stderr.contains("cookies are no longer valid")
                || stderr.contains("Sign in to confirm you")
                || stderr.contains("LOGIN_REQUIRED")
            {
                return Err(YtMusicError::Unauthorized(format!(
                    "yt-dlp LOGIN_REQUIRED (cookies rotated or bot-check): {preview}"
                )));
            }
            return Err(YtMusicError::StreamExtractionFailed(format!(
                "yt-dlp exited with {}: {preview}",
                output.status
            )));
        }

        let val: Value = serde_json::from_slice(&output.stdout).map_err(|e| {
            YtMusicError::StreamExtractionFailed(format!("yt-dlp invalid JSON: {e}"))
        })?;

        parse_yt_dlp_json(video_id, &val)
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
struct TempCookieFileGuard(Option<PathBuf>);

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl TempCookieFileGuard {
    fn path(&self) -> Option<&std::path::Path> {
        self.0.as_deref()
    }

    async fn remove(mut self) {
        if let Some(path) = self.0.take() {
            let _ = tokio::fs::remove_file(path).await;
        }
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl Drop for TempCookieFileGuard {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn write_temp_netscape_cookies(raw_cookie: &str) -> Option<TempCookieFileGuard> {
    let mut out = String::from("# Netscape HTTP Cookie File\n");
    let mut count = 0usize;
    for part in raw_cookie.split(';') {
        let Some((k, v)) = part.trim().split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        if key.is_empty() || key.contains(['\t', '\r', '\n']) || val.contains(['\r', '\n']) {
            continue;
        }
        out.push_str(".youtube.com\tTRUE\t/\tTRUE\t2147483647\t");
        out.push_str(key);
        out.push('\t');
        out.push_str(val);
        out.push('\n');
        count += 1;
    }
    if count == 0 {
        return None;
    }
    let path = std::env::temp_dir().join(format!(
        "noctune-ytc-{}-{}.txt",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&path)
            .ok()?;
        f.write_all(out.as_bytes()).ok()?;
    }
    #[cfg(not(unix))]
    {
        std::fs::write(&path, out.as_bytes()).ok()?;
    }
    Some(TempCookieFileGuard(Some(path)))
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn resolve_yt_dlp_binary(configured: &str) -> String {
    let trimmed = configured.trim();
    let candidate = if trimmed.is_empty() { "yt-dlp" } else { trimmed };
    if candidate != "yt-dlp" {
        return candidate.to_string();
    }
    if let Ok(path_env) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_env) {
            let p = dir.join(if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp" });
            if p.is_file() {
                return p.to_string_lossy().to_string();
            }
        }
    }
    #[cfg(unix)]
    {
        for fallback in [
            "/opt/homebrew/bin/yt-dlp",
            "/usr/local/bin/yt-dlp",
            "/usr/bin/yt-dlp",
        ] {
            if std::path::Path::new(fallback).is_file() {
                return fallback.to_string();
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            let user_bin = PathBuf::from(home).join(".local/bin/yt-dlp");
            if user_bin.is_file() {
                return user_bin.to_string_lossy().to_string();
            }
        }
    }
    candidate.to_string()
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl YtStreamResolver for YtDlpStreamResolver {
    fn resolve_streams<'a>(&'a self, video_id: &'a str) -> YtResolverFuture<'a> {
        Box::pin(async move { self.resolve_streams_with_priority(video_id, true).await })
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn parse_yt_dlp_json(video_id: &str, val: &Value) -> Result<YtResolvedStream> {
    let duration_secs = val.get("duration").and_then(Value::as_f64).map(|d| d.max(0.0) as u64);
    let loudness_db = val
        .get("loudness_db")
        .and_then(Value::as_f64)
        .map(|f| f as f32);

    let mut formats = Vec::new();
    if let Some(arr) = val.get("formats").and_then(Value::as_array) {
        for entry in arr {
            let Some(url_str) = entry.get("url").and_then(Value::as_str) else {
                continue;
            };
            if url_str.trim().is_empty() {
                continue;
            }
            let acodec = entry
                .get("acodec")
                .and_then(Value::as_str)
                .unwrap_or("none")
                .to_ascii_lowercase();
            let vcodec = entry
                .get("vcodec")
                .and_then(Value::as_str)
                .unwrap_or("none")
                .to_ascii_lowercase();
            if acodec == "none" || vcodec != "none" {
                continue;
            }

            let ext = entry
                .get("ext")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            let (codec, container) = if acodec.contains("opus") || ext == "webm" {
                ("opus".to_string(), "webm".to_string())
            } else if acodec.contains("mp4a") || acodec.contains("aac") || ext == "m4a" {
                ("aac".to_string(), "m4a".to_string())
            } else {
                continue;
            };

            let itag = entry
                .get("format_id")
                .and_then(Value::as_str)
                .and_then(|s| s.split('-').next())
                .and_then(|s| s.trim().parse::<u32>().ok())
                .unwrap_or(0);
            let bitrate_bps = entry
                .get("abr")
                .and_then(Value::as_f64)
                .map(|k| (k * 1000.0).max(0.0) as u32)
                .unwrap_or(0);
            let sample_rate_hz = json_u32(entry.get("asr"));
            let content_length = json_u64(entry.get("filesize"))
                .or_else(|| json_u64(entry.get("filesize_approx")));
            let user_agent = entry
                .pointer("/http_headers/User-Agent")
                .and_then(Value::as_str)
                .unwrap_or(InnerTubeClientKind::WebRemix.user_agent())
                .to_string();

            formats.push(YtAudioFormat {
                itag,
                url: url_str.to_string(),
                head_url: None,
                mime_type: format!("audio/{container}"),
                codec,
                container,
                bitrate_bps,
                sample_rate_hz,
                content_length,
                expires_at_unix: parse_expire_unix(url_str),
                loudness_db,
                client_used: InnerTubeClientKind::WebRemix,
                user_agent,
            });
        }
    }

    if formats.is_empty() {
        return Err(YtMusicError::StreamExtractionFailed(format!(
            "yt-dlp found no playable audio streams for {video_id}"
        )));
    }

    let preferred_opus = select_preferred_opus(&formats);
    let preferred_m4a = select_preferred_m4a(&formats);

    Ok(YtResolvedStream {
        video_id: video_id.to_string(),
        formats,
        preferred_opus,
        preferred_m4a,
        loudness_db,
        duration_secs,
    })
}

const NATIVE_BOT_COOLDOWN: Duration = Duration::from_secs(900);

pub struct ChainedYtStreamResolver {
    native: NativeYtStreamResolver,
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    yt_dlp: RwLock<Option<YtDlpStreamResolver>>,
    yt_dlp_enabled: RwLock<bool>,
    native_bot_blocked_until: RwLock<Option<Instant>>,
}

impl std::fmt::Debug for ChainedYtStreamResolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChainedYtStreamResolver")
            .field("yt_dlp_enabled", &*self.yt_dlp_enabled.read())
            .finish()
    }
}

impl ChainedYtStreamResolver {
    pub fn new(native: NativeYtStreamResolver, yt_dlp_enabled: bool) -> Self {
        Self {
            native,
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            yt_dlp: RwLock::new(Some(YtDlpStreamResolver::default())),
            yt_dlp_enabled: RwLock::new(yt_dlp_enabled),
            native_bot_blocked_until: RwLock::new(None),
        }
    }

    pub fn native(&self) -> &NativeYtStreamResolver {
        &self.native
    }

    pub fn reset_native_cooldown(&self) {
        *self.native_bot_blocked_until.write() = None;
    }

    pub fn set_yt_dlp_enabled(&self, enabled: bool) {
        *self.yt_dlp_enabled.write() = enabled;
        self.reset_native_cooldown();
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    pub fn set_yt_dlp_resolver(&self, resolver: Option<YtDlpStreamResolver>) {
        *self.yt_dlp.write() = resolver;
        self.reset_native_cooldown();
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    pub fn update_yt_dlp_cookie_header(&self, raw_cookie: Option<String>) {
        if let Some(ref dlp) = *self.yt_dlp.read() {
            dlp.set_cookie_header(raw_cookie);
        }
    }

    pub fn set_cookie_rotated_cb(&self, cb: Option<CookieRotatedCallback>) {
        self.native.set_cookie_rotated_cb(cb.clone());
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        if let Some(ref dlp) = *self.yt_dlp.read() {
            dlp.set_cookie_rotated_cb(cb);
        }
    }

    pub async fn warm_tv_player(&self) {
        self.native.warm_tv_player().await;
    }

    pub async fn resolve_streams_with_priority(
        &self,
        video_id: &str,
        foreground: bool,
    ) -> Result<YtResolvedStream> {
        #[cfg(any(target_os = "android", target_os = "ios"))]
        let _ = foreground;

        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        let yt_dlp_opt = if *self.yt_dlp_enabled.read() {
            self.yt_dlp.read().clone()
        } else {
            None
        };

        // Only bypass native if it previously hit IP bot-check AND has no native QuickJS TV auth.
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        let skip_native = yt_dlp_opt.is_some()
            && !self.native.has_authenticated_tv_auth()
            && self
                .native_bot_blocked_until
                .read()
                .is_some_and(|until| Instant::now() < until);

        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        let mut yt_dlp_attempted = false;

        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        if skip_native
            && let Some(ref yt_dlp) = yt_dlp_opt
        {
            yt_dlp_attempted = true;
            match yt_dlp.resolve_streams_with_priority(video_id, foreground).await {
                Ok(stream) => return Ok(stream),
                Err(err @ YtMusicError::Unauthorized(_)) => {
                    return Err(err);
                }
                Err(e) => {
                    tracing::debug!(
                        "yt-dlp fast-path failed for {video_id} ({e}); retrying native InnerTube"
                    );
                    self.reset_native_cooldown();
                }
            }
        }

        let native_res = self.native.resolve_streams(video_id).await;
        if let Err(err @ YtMusicError::Unauthorized(_)) = native_res {
            // Cookies themselves were rejected — let Core refresh rotated cookies immediately
            // rather than wasting time invoking fallback CLI tools with the same expired jar!
            return Err(err);
        }
        let needs_fallback = match &native_res {
            Ok(stream) => stream.preferred_m4a.is_none(),
            Err(_) => true,
        };

        if !needs_fallback {
            return native_res;
        }

        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            if !yt_dlp_attempted
                && let Some(yt_dlp) = yt_dlp_opt
            {
                match yt_dlp.resolve_streams_with_priority(video_id, foreground).await {
                    Ok(mut fallback_stream) => {
                        if !self.native.has_authenticated_tv_auth()
                            && let Err(ref native_err) = native_res
                            && native_err.to_string().contains("LOGIN_REQUIRED")
                        {
                            *self.native_bot_blocked_until.write() =
                                Some(Instant::now() + NATIVE_BOT_COOLDOWN);
                        }
                        if let Ok(ref native_stream) = native_res {
                            if fallback_stream.preferred_opus.is_none() {
                                fallback_stream.preferred_opus =
                                    native_stream.preferred_opus.clone();
                            }
                            if fallback_stream.loudness_db.is_none() {
                                fallback_stream.loudness_db = native_stream.loudness_db;
                            }
                        }
                        return Ok(fallback_stream);
                    }
                    Err(err @ YtMusicError::Unauthorized(_)) => {
                        // Surface rotated/invalid YouTube cookie failure directly so Core
                        // triggers silent browser session refresh instead of hiding it!
                        return Err(err);
                    }
                    Err(_) => {}
                }
            }
        }

        native_res
    }
}

impl YtStreamResolver for ChainedYtStreamResolver {
    fn resolve_streams<'a>(&'a self, video_id: &'a str) -> YtResolverFuture<'a> {
        Box::pin(async move { self.resolve_streams_with_priority(video_id, true).await })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_rotated_cookies_updates_sidts_and_ignores_non_auth_junk() {
        let orig = "SID=sid1; SAPISID=sapi1; __Secure-1PSIDTS=old_ts1; __Secure-3PSIDTS=old_ts3; SIDCC=old_cc";
        let updated = "__Secure-1PSIDTS=new_ts1; __Secure-3PSIDTS=new_ts3; SIDCC=new_cc; VISITOR_INFO1_LIVE=junk_visitor; YSC=junk_ysc";
        let merged = merge_rotated_cookies(orig, updated).expect("rotated cookies should merge");
        assert!(merged.contains("SID=sid1"));
        assert!(merged.contains("SAPISID=sapi1"));
        assert!(merged.contains("__Secure-1PSIDTS=new_ts1"));
        assert!(merged.contains("__Secure-3PSIDTS=new_ts3"));
        assert!(merged.contains("SIDCC=new_cc"));
        assert!(!merged.contains("old_ts1"));
        assert!(!merged.contains("old_ts3"));
        assert!(!merged.contains("old_cc"));
        assert!(!merged.contains("VISITOR_INFO1_LIVE"));
        assert!(!merged.contains("YSC="));
    }

    #[test]
    fn merge_rotated_cookies_returns_none_when_unchanged_or_only_junk_changes() {
        let orig = "SID=sid1; SAPISID=sapi1; __Secure-1PSIDTS=same_ts";
        let same = "SID=sid1; __Secure-1PSIDTS=same_ts; YSC=random123";
        assert_eq!(merge_rotated_cookies(orig, same), None);
        assert_eq!(merge_rotated_cookies(orig, ""), None);
    }

    #[test]
    fn merge_rotated_cookies_appends_newly_issued_sidcc() {
        let orig = "SID=sid1; SAPISID=sapi1";
        let updated = "__Secure-1PSIDCC=fresh_1pcc; __Secure-3PSIDCC=fresh_3pcc";
        let merged = merge_rotated_cookies(orig, updated).expect("new SIDCC should be appended");
        assert!(merged.contains("SID=sid1"));
        assert!(merged.contains("SAPISID=sapi1"));
        assert!(merged.contains("__Secure-1PSIDCC=fresh_1pcc"));
        assert!(merged.contains("__Secure-3PSIDCC=fresh_3pcc"));
    }
}
