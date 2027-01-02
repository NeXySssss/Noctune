use std::collections::{HashMap, HashSet};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use bytes::Bytes;
use chrono::Utc;
use parking_lot::{Mutex as SyncMutex, RwLock};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use tokio::sync::Mutex as AsyncMutex;

use noctune_api::{
    Album, AlbumWithTracks, Artist, ArtistBriefInfo, Cover, LandingBlock, LandingEntity,
    LandingResponse, LyricLine, Playlist, PlaylistOwner, PlaylistTrackEntry, Track, TrackLyrics,
    YT_ID_PREFIX,
};
use noctune_audio::TrackMediaInput;
use noctune_cache::{
    HybridPlaylistRecord, YouTubeMusicSettings, fnv1a_64_nonzero, is_canonical_track_match,
    normalize_match_text,
};
use noctune_connect_proto::{DeviceKind, YtGatewayInfo};
use noctune_ytmusic::{
    ChainedYtStreamResolver, CookieRotatedCallback, NativeYtStreamResolver, YtAlbum,
    YtArtistDetail, YtAudioFormat, YtCookieAuth, YtEndpointConfig, YtGatewayRouter, YtHomeItem,
    YtHomeShelf, YtLanPeer, YtLyrics, YtMusicClient, YtPlaylist, YtResolvedStream,
    YtStreamResolver, YtTrack, YtTransportConfig, YtTransportStatus, normalize_yt_proxy_url,
};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use noctune_ytmusic::{YtDlpStreamResolver, YtLanGatewayConfig, YtLanGatewayServer};

use crate::types::{TrackSource, UnifiedTrackGroup};

const STREAM_CACHE_MAX_ENTRIES: usize = 128;
const STREAM_CACHE_MAX_AGE: Duration = Duration::from_secs(1800);
// Avoid reusing a signed URL whose lifetime would end during playback.
const STREAM_EXPIRY_LEEWAY_SECS: i64 = 30;

fn covers_playback(stream: &YtResolvedStream, expires: i64, now: i64) -> bool {
    let duration = stream.duration_secs.unwrap_or(240).min(3600) as i64;
    expires > now + duration + STREAM_EXPIRY_LEEWAY_SECS
}

#[derive(Debug, Clone)]
struct CachedYtStream {
    resolved: YtResolvedStream,
    cached_at: Instant,
}

#[derive(Debug, Clone)]
pub struct ResolvedYtPlayback {
    pub video_id: String,
    pub media: TrackMediaInput,
    pub format: YtAudioFormat,
    pub badge: String,
    pub duration_ms: u64,
    pub r128_lufs: Option<f32>,
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
struct ActiveLanGateway {
    requested_port: u16,
    egress_proxy_url: Option<String>,
    server: YtLanGatewayServer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AuthDigest {
    cookie_len: usize,
    cookie_hash: u64,
    oauth_len: usize,
    oauth_hash: u64,
}

type InflightResolveRx =
    tokio::sync::watch::Receiver<Option<std::result::Result<YtResolvedStream, String>>>;

pub struct YtService {
    router: Arc<YtGatewayRouter>,
    client: Arc<YtMusicClient>,
    chained_resolver: Arc<ChainedYtStreamResolver>,
    custom_resolver: Option<Arc<dyn YtStreamResolver>>,
    stream_cache: RwLock<HashMap<String, CachedYtStream>>,
    /// Single-flight deduplication map: concurrent preload/prefetch + foreground play requests
    /// for the same `video_id` share one single `yt-dlp` / InnerTube resolution.
    inflight_resolves: Arc<SyncMutex<HashMap<String, InflightResolveRx>>>,
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    lan_gateway: AsyncMutex<Option<ActiveLanGateway>>,
    cookie_rotated_cb: RwLock<Option<CookieRotatedCallback>>,
    cached_gateway_addrs: RwLock<Option<(Vec<String>, String)>>,
    last_lan_peers: RwLock<Vec<YtLanPeer>>,
    last_group_key: RwLock<Option<[u8; 32]>>,
    last_use_lan_gateway: RwLock<bool>,
    last_auth_digest: RwLock<Option<AuthDigest>>,
    /// `None` = uninitialized or last init failed; `Some(proxy)` = initialized with that proxy.
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    last_dlp_proxy: RwLock<Option<Option<String>>>,
}

impl std::fmt::Debug for YtService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("YtService")
            .field("status", &self.router.status())
            .field("stream_cache_len", &self.stream_cache.read().len())
            .finish()
    }
}

impl YtService {
    pub fn new(settings: &YouTubeMusicSettings, proxy_override: Option<&str>) -> Self {
        match Self::try_new(settings, proxy_override) {
            Ok(svc) => svc,
            Err(err) => {
                tracing::warn!("Invalid persisted YT proxy config ({err}); starting with direct YT transport");
                let mut fallback = settings.clone();
                fallback.proxy_url.clear();
                Self::try_new(&fallback, None).unwrap_or_else(|e| {
                    tracing::error!("Fallback YtService init error: {e}");
                    let router = match YtGatewayRouter::new(YtTransportConfig::default()) {
                        Ok(r) => Arc::new(r),
                        Err(err) => {
                            // Only reachable if reqwest TLS backend fails completely at process init.
                            tracing::error!(
                                "Fatal: failed to initialize default YtGatewayRouter: {err}"
                            );
                            std::process::abort();
                        }
                    };
                    Self::from_parts(router, YtEndpointConfig::default(), false, None)
                })
            }
        }
    }

    pub fn try_new(settings: &YouTubeMusicSettings, proxy_override: Option<&str>) -> Result<Self> {
        let effective_proxy = resolve_effective_proxy(settings, proxy_override)?;
        let cfg = YtTransportConfig {
            proxy_url: effective_proxy.clone(),
            use_lan_gateway: settings.use_lan_gateway,
            lan_peers: Vec::new(),
            ..Default::default()
        };
        let router = Arc::new(YtGatewayRouter::new(cfg)?);
        let svc = Self::from_parts(
            router,
            YtEndpointConfig::default(),
            effective_yt_dlp_flag(settings),
            None,
        );
        *svc.last_use_lan_gateway.write() = settings.use_lan_gateway;
        svc.apply_auth_from_settings(settings);
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        match YtDlpStreamResolver::new(effective_proxy.clone(), None) {
            Ok(dlp) => {
                let cookie = (!settings.cookie_header.trim().is_empty())
                    .then(|| settings.cookie_header.trim().to_string());
                svc.chained_resolver
                    .set_yt_dlp_resolver(Some(dlp.with_cookie_header(cookie)));
                *svc.last_dlp_proxy.write() = Some(effective_proxy);
            }
            Err(err) => {
                tracing::warn!("Failed to initialize YtDlpStreamResolver: {err}");
                svc.chained_resolver.set_yt_dlp_resolver(None);
                *svc.last_dlp_proxy.write() = None;
            }
        }
        Ok(svc)
    }

    pub fn with_endpoints_and_resolver(
        router: Arc<YtGatewayRouter>,
        endpoints: YtEndpointConfig,
        yt_dlp_fallback: bool,
        custom_resolver: Option<Arc<dyn YtStreamResolver>>,
    ) -> Self {
        Self::from_parts(router, endpoints, yt_dlp_fallback, custom_resolver)
    }

    fn from_parts(
        router: Arc<YtGatewayRouter>,
        endpoints: YtEndpointConfig,
        yt_dlp_fallback: bool,
        custom_resolver: Option<Arc<dyn YtStreamResolver>>,
    ) -> Self {
        let client = Arc::new(YtMusicClient::with_endpoints(
            Arc::clone(&router),
            endpoints.clone(),
        ));
        let chained_native = NativeYtStreamResolver::with_endpoints(
            Arc::clone(&router),
            endpoints,
        );
        let chained_resolver = Arc::new(ChainedYtStreamResolver::new(
            chained_native,
            yt_dlp_fallback,
        ));
        Self {
            router,
            client,
            chained_resolver,
            custom_resolver,
            stream_cache: RwLock::new(HashMap::new()),
            inflight_resolves: Arc::new(SyncMutex::new(HashMap::new())),
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            lan_gateway: AsyncMutex::new(None),
            cookie_rotated_cb: RwLock::new(None),
            cached_gateway_addrs: RwLock::new(None),
            last_lan_peers: RwLock::new(Vec::new()),
            last_group_key: RwLock::new(None),
            last_use_lan_gateway: RwLock::new(false),
            last_auth_digest: RwLock::new(None),
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            last_dlp_proxy: RwLock::new(None),
        }
    }

    pub fn client(&self) -> &YtMusicClient {
        &self.client
    }

    pub fn client_arc(&self) -> &Arc<YtMusicClient> {
        &self.client
    }

    pub fn router(&self) -> &Arc<YtGatewayRouter> {
        &self.router
    }

    pub fn status(&self) -> YtTransportStatus {
        self.router.status()
    }

    pub fn status_text(&self) -> String {
        self.router.status().ui_label()
    }

    pub async fn check_connectivity(&self) -> YtTransportStatus {
        self.router.check_connectivity().await
    }

    pub fn update_lan_peers(&self, peers: Vec<YtLanPeer>) {
        let changed = {
            let mut last = self.last_lan_peers.write();
            if *last != peers {
                *last = peers.clone();
                true
            } else {
                false
            }
        };
        self.router.update_lan_peers(peers);
        if changed {
            self.clear_stream_cache();
        }
    }

    pub fn set_group_key(&self, group_key: Option<[u8; 32]>) {
        let changed = {
            let mut last = self.last_group_key.write();
            if *last != group_key {
                *last = group_key;
                true
            } else {
                false
            }
        };
        self.router.set_group_key(group_key);
        if changed {
            self.clear_stream_cache();
        }
    }

    pub fn group_key(&self) -> Option<[u8; 32]> {
        *self.last_group_key.read()
    }

    pub fn bump_network_generation(&self) {
        self.router.bump_network_generation();
        self.chained_resolver.reset_native_cooldown();
        self.clear_stream_cache();
    }

    pub fn apply_settings(
        &self,
        settings: &YouTubeMusicSettings,
        proxy_override: Option<&str>,
        yt_dlp_override: Option<bool>,
    ) -> Result<()> {
        let lan_peers = self.last_lan_peers.read().clone();
        self.apply_settings_with_peers(settings, proxy_override, yt_dlp_override, lan_peers)
    }

    pub fn apply_settings_with_peers(
        &self,
        settings: &YouTubeMusicSettings,
        proxy_override: Option<&str>,
        yt_dlp_override: Option<bool>,
        lan_peers: Vec<YtLanPeer>,
    ) -> Result<()> {
        let effective_proxy = resolve_effective_proxy(settings, proxy_override)?;
        let prev_proxy = self.router.active_proxy_url();
        let prev_use_lan = *self.last_use_lan_gateway.read();
        let prev_peers = self.last_lan_peers.read().clone();

        let proxy_changed = prev_proxy != effective_proxy;
        let lan_changed = prev_use_lan != settings.use_lan_gateway || prev_peers != lan_peers;

        let cfg = YtTransportConfig {
            proxy_url: effective_proxy.clone(),
            use_lan_gateway: settings.use_lan_gateway,
            lan_peers: lan_peers.clone(),
            ..Default::default()
        };
        self.router.update_config(cfg)?;
        *self.last_lan_peers.write() = lan_peers;
        *self.last_use_lan_gateway.write() = settings.use_lan_gateway;

        let auth_changed = self.apply_auth_from_settings(settings);

        let dlp_enabled = yt_dlp_override.unwrap_or_else(|| effective_yt_dlp_flag(settings));
        self.chained_resolver.set_yt_dlp_enabled(dlp_enabled);

        if proxy_changed || lan_changed || auth_changed {
            self.clear_stream_cache();
        }

        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            let cookie_trim = settings.cookie_header.trim();
            let cookie = (!cookie_trim.is_empty()).then(|| cookie_trim.to_string());
            let need_recreate = *self.last_dlp_proxy.read() != Some(effective_proxy.clone());
            if need_recreate {
                match YtDlpStreamResolver::new(effective_proxy.clone(), None) {
                    Ok(dlp) => {
                        let cb = self.cookie_rotated_cb.read().clone();
                        self.chained_resolver.set_yt_dlp_resolver(Some(
                            dlp.with_cookie_header(cookie).with_cookie_rotated_cb(cb),
                        ));
                        *self.last_dlp_proxy.write() = Some(effective_proxy);
                    }
                    Err(err) => {
                        self.chained_resolver.set_yt_dlp_resolver(None);
                        *self.last_dlp_proxy.write() = None;
                        return Err(err.into());
                    }
                }
            } else if auth_changed {
                self.chained_resolver.update_yt_dlp_cookie_header(cookie);
            }
        }
        Ok(())
    }

    pub fn set_cookie_rotated_callback(&self, cb: Option<CookieRotatedCallback>) {
        *self.cookie_rotated_cb.write() = cb.clone();
        self.chained_resolver.set_cookie_rotated_cb(cb);
    }

    pub async fn warm_native_tv_player(&self) {
        self.chained_resolver.warm_tv_player().await;
    }

    /// Update the active YouTube Music cookie header in-place after Google rotates
    /// `__Secure-1PSIDTS` / `SIDCC`, preserving HTTP keep-alive pools, the `yt-dlp`
    /// serialization lock, and the native InnerTube cooldown state.
    /// Clears cached stream URLs when auth actually changes so stale session URLs are not reused.
    pub fn update_cookie_header_in_place(&self, cookie_header: &str, oauth_token: &str) {
        let cookie = cookie_header.trim();
        let oauth = oauth_token.trim();
        let auth_changed = self.set_auth_internal(cookie, oauth);
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            let opt = (!cookie.is_empty()).then(|| cookie.to_string());
            self.chained_resolver.update_yt_dlp_cookie_header(opt);
        }
        if auth_changed {
            self.clear_stream_cache();
        }
    }

    fn apply_auth_from_settings(&self, settings: &YouTubeMusicSettings) -> bool {
        self.set_auth_internal(settings.cookie_header.trim(), settings.oauth_token.trim())
    }

    fn set_auth_internal(&self, cookie: &str, oauth: &str) -> bool {
        let new_digest = compute_auth_digest(cookie, oauth);
        let auth_changed = {
            let mut last = self.last_auth_digest.write();
            if *last != new_digest {
                *last = new_digest;
                true
            } else {
                false
            }
        };
        let auth = if cookie.is_empty() && oauth.is_empty() {
            None
        } else {
            let mut a = YtCookieAuth::from_cookie_str(cookie);
            if !oauth.is_empty() {
                a = a.with_oauth_bearer(oauth);
            }
            Some(a)
        };
        self.client.set_auth(auth.clone());
        self.chained_resolver.native().set_auth(auth);
        auth_changed
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    pub async fn start_or_update_lan_gateway(
        &self,
        enabled: bool,
        port: u16,
        egress_proxy_url: Option<String>,
        group_key: Option<[u8; 32]>,
    ) -> Result<Option<Vec<String>>> {
        let normalized_egress = match egress_proxy_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw) => Some(normalize_yt_proxy_url(raw)?),
            None => None,
        };

        if !enabled {
            self.stop_lan_gateway().await;
            return Ok(None);
        }
        let Some(key) = group_key else {
            self.stop_lan_gateway().await;
            return Ok(None);
        };

        let mut guard = self.lan_gateway.lock().await;
        if let Some(active) = guard.as_ref()
            && active.requested_port == port
            && active.egress_proxy_url == normalized_egress
        {
            active.server.update_group_key(&key)?;
            let addrs = active.server.lan_addrs();
            let egress = active.server.egress_description().to_string();
            *self.cached_gateway_addrs.write() = Some((addrs.clone(), egress));
            return Ok(Some(addrs));
        }

        if let Some(old) = guard.take() {
            *self.cached_gateway_addrs.write() = None;
            old.server.shutdown().await;
        }

        let mut cfg = YtLanGatewayConfig::new(port, key);
        cfg.bind_ip = IpAddr::V4(Ipv4Addr::UNSPECIFIED);
        cfg.egress_proxy_url = normalized_egress.clone();
        let server = YtLanGatewayServer::start(cfg).await?;
        let addrs = server.lan_addrs();
        let egress = server.egress_description().to_string();
        *self.cached_gateway_addrs.write() = Some((addrs.clone(), egress));
        *guard = Some(ActiveLanGateway {
            requested_port: port,
            egress_proxy_url: normalized_egress,
            server,
        });
        Ok(Some(addrs))
    }

    #[cfg(any(target_os = "android", target_os = "ios"))]
    pub async fn start_or_update_lan_gateway(
        &self,
        _enabled: bool,
        _port: u16,
        _egress_proxy_url: Option<String>,
        _group_key: Option<[u8; 32]>,
    ) -> Result<Option<Vec<String>>> {
        *self.cached_gateway_addrs.write() = None;
        Ok(None)
    }

    pub async fn stop_lan_gateway(&self) {
        *self.cached_gateway_addrs.write() = None;
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            let old = self.lan_gateway.lock().await.take();
            if let Some(active) = old {
                active.server.shutdown().await;
            }
        }
    }

    pub fn gateway_info(&self, device_kind: DeviceKind) -> Option<YtGatewayInfo> {
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            let _ = device_kind;
            None
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            let guard = self.cached_gateway_addrs.read();
            let (lan_addrs, egress) = guard.as_ref()?;
            Some(YtGatewayInfo {
                lan_addrs: lan_addrs.clone(),
                healthy: true,
                egress: egress.clone(),
                device_kind,
            })
        }
    }

    pub async fn fetch_cover_bytes_routed(&self, url: &str) -> Result<Bytes> {
        Ok(self.router.fetch_bytes_routed(url, &[]).await?)
    }

    pub fn invalidate_stream(&self, video_id: &str) {
        let clean = clean_video_id(video_id);
        if !clean.is_empty() {
            self.stream_cache.write().remove(clean);
        }
    }

    pub fn clear_stream_cache(&self) {
        let mut cache = self.stream_cache.write();
        cache.clear();
        cache.shrink_to_fit();
    }

    pub fn stream_cache_len(&self) -> usize {
        self.stream_cache.read().len()
    }

    pub async fn resolve_streams(&self, video_id: &str) -> Result<YtResolvedStream> {
        self.resolve_streams_priority(video_id, true).await
    }

    pub async fn resolve_streams_priority(
        &self,
        video_id: &str,
        foreground: bool,
    ) -> Result<YtResolvedStream> {
        let clean_id = clean_video_id(video_id);
        if clean_id.is_empty() {
            return Err(anyhow::anyhow!("empty YouTube video_id"));
        }
        let now = Utc::now().timestamp();
        {
            let cache = self.stream_cache.read();
            if let Some(entry) = cache.get(clean_id)
                && entry.cached_at.elapsed() < STREAM_CACHE_MAX_AGE
                && is_stream_unexpired(&entry.resolved, now)
            {
                return Ok(entry.resolved.clone());
            }
        }

        // Single-flight deduplication: if preload/prefetch is already resolving `clean_id`,
        // await its result instead of spawning a second `yt-dlp` call!
        enum FlightRole {
            Leader(tokio::sync::watch::Sender<Option<std::result::Result<YtResolvedStream, String>>>),
            Follower(InflightResolveRx),
        }
        loop {
            let role = {
                let mut map = self.inflight_resolves.lock();
                if let Some(existing_rx) = map.get(clean_id) {
                    FlightRole::Follower(existing_rx.clone())
                } else {
                    let (tx, rx) = tokio::sync::watch::channel(None);
                    map.insert(clean_id.to_string(), rx);
                    FlightRole::Leader(tx)
                }
            };
            match role {
                FlightRole::Follower(mut rx) => {
                    loop {
                        if let Some(res) = rx.borrow().clone() {
                            return res.map_err(|msg| anyhow::anyhow!("{msg}"));
                        }
                        if rx.changed().await.is_err() {
                            // Leader was cancelled/dropped before producing a result: retry loop!
                            break;
                        }
                    }
                    let cache = self.stream_cache.read();
                    if let Some(entry) = cache.get(clean_id)
                        && entry.cached_at.elapsed() < STREAM_CACHE_MAX_AGE
                        && is_stream_unexpired(&entry.resolved, Utc::now().timestamp())
                    {
                        return Ok(entry.resolved.clone());
                    }
                    continue;
                }
                FlightRole::Leader(tx) => {
                    struct InflightGuard {
                        map: Arc<SyncMutex<HashMap<String, InflightResolveRx>>>,
                        key: String,
                    }
                    impl Drop for InflightGuard {
                        fn drop(&mut self) {
                            self.map.lock().remove(&self.key);
                        }
                    }
                    let _guard = InflightGuard {
                        map: self.inflight_resolves.clone(),
                        key: clean_id.to_string(),
                    };

                    let resolved_res = if let Some(ref custom) = self.custom_resolver {
                        custom.resolve_streams(clean_id).await
                    } else {
                        self.chained_resolver
                            .resolve_streams_with_priority(clean_id, foreground)
                            .await
                    };

                    match resolved_res {
                        Ok(resolved) => {
                            let now_after = Utc::now().timestamp();
                            {
                                let mut cache = self.stream_cache.write();
                                if cache.len() >= STREAM_CACHE_MAX_ENTRIES
                                    && !cache.contains_key(clean_id)
                                {
                                    cache.retain(|_, v| {
                                        v.cached_at.elapsed() < STREAM_CACHE_MAX_AGE
                                            && is_stream_unexpired(&v.resolved, now_after)
                                    });
                                    if cache.len() >= STREAM_CACHE_MAX_ENTRIES
                                        && let Some(oldest_key) = cache
                                            .iter()
                                            .min_by_key(|(_, v)| v.cached_at)
                                            .map(|(k, _)| k.clone())
                                    {
                                        cache.remove(&oldest_key);
                                    }
                                }
                                cache.insert(
                                    clean_id.to_string(),
                                    CachedYtStream {
                                        resolved: resolved.clone(),
                                        cached_at: Instant::now(),
                                    },
                                );
                            }
                            let _ = tx.send(Some(Ok(resolved.clone())));
                            return Ok(resolved);
                        }
                        Err(err) => {
                            let msg = err.to_string();
                            let _ = tx.send(Some(Err(msg)));
                            return Err(err.into());
                        }
                    }
                }
            }
        }
    }

    /// Resolve a Symphonia-playable M4A/AAC (`141 > 140 > 139`) or Opus fallback stream
    /// and construct the routed `TrackMediaInput::YtStreamUrl` + R128 LUFS metadata.
    pub async fn resolve_playable_m4a_or_opus(
        &self,
        video_id: &str,
    ) -> Result<ResolvedYtPlayback> {
        self.resolve_playable_m4a_or_opus_priority(video_id, true)
            .await
    }

    pub async fn resolve_playable_m4a_or_opus_priority(
        &self,
        video_id: &str,
        foreground: bool,
    ) -> Result<ResolvedYtPlayback> {
        let clean_id = clean_video_id(video_id);
        if clean_id.is_empty() {
            return Err(anyhow::anyhow!("empty YouTube video_id"));
        }
        let mut resolved = self.resolve_streams_priority(clean_id, foreground).await?;
        let now = Utc::now().timestamp();

        let selected = pick_playable_format(&resolved);
        let fmt = match selected {
            Some(f) if covers_playback(&resolved, f.expires_at_unix, now) => f,
            _ => {
                self.invalidate_stream(clean_id);
                resolved = self.resolve_streams_priority(clean_id, foreground).await?;
                pick_playable_format(&resolved).filter(|f| f.expires_at_unix > Utc::now().timestamp() + STREAM_EXPIRY_LEEWAY_SECS).ok_or_else(|| {
                    anyhow::anyhow!("no playable YT audio format for {clean_id}")
                })?
            }
        };

        let headers = vec![("User-Agent".to_string(), fmt.user_agent.clone())];
        let routed = self.router.route_request(&fmt.url, &headers).await?;
        let routed_head_url = match fmt.head_url.as_deref() {
            Some(hurl) => match self.router.route_request(hurl, &headers).await {
                Ok(rh)
                    if rh.via_lan_gateway == routed.via_lan_gateway
                        && rh.headers == routed.headers =>
                {
                    Some(rh.request_url)
                }
                _ => None,
            },
            None => None,
        };
        let proxy_url = if routed.via_lan_gateway {
            None
        } else {
            self.router.active_proxy_url()
        };

        let media = TrackMediaInput::YtStreamUrl {
            url: routed.request_url,
            head_url: routed_head_url,
            codec_hint: Some(fmt.container.clone()),
            proxy_url,
            headers: routed.headers,
            content_length: fmt.content_length,
        };
        let duration_ms = resolved.duration_secs.unwrap_or(0).saturating_mul(1000);
        let r128_lufs = fmt.r128_lufs().or_else(|| {
            resolved
                .loudness_db
                .map(|db| (-14.0 + db).clamp(-40.0, 0.0))
        });

        Ok(ResolvedYtPlayback {
            video_id: clean_id.to_string(),
            media,
            format: fmt,
            badge: "YT".to_string(),
            duration_ms,
            r128_lufs,
        })
    }
}

fn compute_auth_digest(cookie: &str, oauth: &str) -> Option<AuthDigest> {
    if cookie.is_empty() && oauth.is_empty() {
        return None;
    }
    Some(AuthDigest {
        cookie_len: cookie.len(),
        cookie_hash: fnv1a_64_nonzero(cookie),
        oauth_len: oauth.len(),
        oauth_hash: fnv1a_64_nonzero(oauth),
    })
}

fn clean_playlist_id(yt: &YtPlaylist) -> &str {
    let raw_pid = yt.playlist_id.trim();
    let pid = raw_pid.strip_prefix("VL").unwrap_or(raw_pid).trim();
    if !pid.is_empty() {
        return pid;
    }
    let raw_bid = yt.browse_id.trim();
    raw_bid.strip_prefix("VL").unwrap_or(raw_bid).trim()
}

fn playlist_record_id(yt: &YtPlaylist, clean_pid: &str) -> String {
    if clean_pid.is_empty() {
        format!("ytpl:title:{}", normalize_match_text(&yt.title))
    } else {
        format!("ytpl:{clean_pid}")
    }
}

fn clean_video_id(raw: &str) -> &str {
    raw.trim().strip_prefix(YT_ID_PREFIX).unwrap_or(raw.trim()).trim()
}

fn resolve_effective_proxy(
    settings: &YouTubeMusicSettings,
    proxy_override: Option<&str>,
) -> Result<Option<String>> {
    let candidate = proxy_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| settings.proxy_url.trim());
    if candidate.is_empty() {
        Ok(None)
    } else {
        Ok(Some(normalize_yt_proxy_url(candidate)?))
    }
}

fn effective_yt_dlp_flag(settings: &YouTubeMusicSettings) -> bool {
    settings.effective_yt_dlp_fallback()
}

fn is_stream_unexpired(stream: &YtResolvedStream, now_unix: i64) -> bool {
    pick_playable_format(stream)
        .is_some_and(|f| covers_playback(stream, f.expires_at_unix, now_unix))
}

fn pick_playable_format(stream: &YtResolvedStream) -> Option<YtAudioFormat> {
    stream
        .preferred_m4a
        .clone()
        .or_else(|| {
            noctune_ytmusic::select_preferred_m4a(&stream.formats)
        })
        .or_else(|| stream.preferred_opus.clone())
        .or_else(|| noctune_ytmusic::select_preferred_opus(&stream.formats))
        .or_else(|| stream.formats.first().cloned())
}

// ─────────────────────────── Model Conversions ───────────────────────────

pub fn yt_track_to_model(yt: &YtTrack) -> Track {
    let artists: Vec<Artist> = yt
        .artists
        .iter()
        .map(|a| Artist {
            id: a
                .browse_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|bid| format!("{YT_ID_PREFIX}{bid}"))
                .unwrap_or_default(),
            name: a.name.clone(),
            ..Default::default()
        })
        .collect();

    let album = yt.album.as_ref().map(|alb| Album {
        id: alb
            .browse_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|bid| format!("{YT_ID_PREFIX}{bid}"))
            .unwrap_or_default(),
        title: alb.title.clone(),
        year: alb.year,
        album_type: alb.album_type.clone(),
        cover_uri: yt.cover_url.clone(),
        og_image: yt.cover_url.clone(),
        artists: artists.clone(),
        available: Some(true),
        ..Default::default()
    });

    let duration_ms = yt.duration_secs.unwrap_or(0).saturating_mul(1000);
    Track::from_youtube(
        &yt.video_id,
        yt.title.clone(),
        artists,
        album,
        duration_ms,
        yt.cover_url.clone(),
        yt.is_explicit,
    )
    .with_loudness_db(None)
}

pub fn yt_album_to_model(yt: &YtAlbum) -> Album {
    let clean_id = yt
        .browse_id
        .trim()
        .strip_prefix(YT_ID_PREFIX)
        .unwrap_or(yt.browse_id.trim());
    let artists: Vec<Artist> = yt
        .artists
        .iter()
        .map(|a| Artist {
            id: a
                .browse_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|bid| format!("{YT_ID_PREFIX}{bid}"))
                .unwrap_or_default(),
            name: a.name.clone(),
            ..Default::default()
        })
        .collect();
    Album {
        id: if clean_id.is_empty() {
            String::new()
        } else {
            format!("{YT_ID_PREFIX}{clean_id}")
        },
        title: yt.title.clone(),
        year: yt.year,
        album_type: yt.album_type.clone(),
        available: Some(true),
        track_count: (!yt.tracks.is_empty()).then_some(yt.tracks.len() as u32),
        cover_uri: yt.cover_url.clone(),
        og_image: yt.cover_url.clone(),
        artists,
        ..Default::default()
    }
}

pub fn yt_album_with_tracks(yt: &YtAlbum) -> AlbumWithTracks {
    let alb = yt_album_to_model(yt);
    let tracks: Vec<Track> = yt.tracks.iter().map(yt_track_to_model).collect();
    AlbumWithTracks {
        id: alb.id,
        title: alb.title,
        year: alb.year,
        release_date: None,
        album_type: alb.album_type,
        version: None,
        available: Some(true),
        meta_type: None,
        likes_count: None,
        genre: None,
        cover_uri: alb.cover_uri,
        og_image: alb.og_image,
        artists: alb.artists,
        content_warning: None,
        volumes: if tracks.is_empty() {
            Vec::new()
        } else {
            vec![tracks]
        },
    }
}

pub fn yt_artist_to_model(yt: &YtArtistDetail) -> Artist {
    let clean_id = yt
        .browse_id
        .trim()
        .strip_prefix(YT_ID_PREFIX)
        .unwrap_or(yt.browse_id.trim());
    Artist {
        id: if clean_id.is_empty() {
            String::new()
        } else {
            format!("{YT_ID_PREFIX}{clean_id}")
        },
        name: yt.name.clone(),
        cover: yt.cover_url.as_ref().map(|u| Cover {
            uri: Some(u.clone()),
            items_uri: Vec::new(),
        }),
        og_image: yt.cover_url.clone(),
        genres: Vec::new(),
    }
}

pub fn yt_artist_to_brief_info(yt: &YtArtistDetail) -> ArtistBriefInfo {
    let artist = yt_artist_to_model(yt);
    let albums: Vec<Album> = yt
        .albums
        .iter()
        .chain(yt.singles.iter())
        .map(yt_album_to_model)
        .collect();
    let popular_tracks: Vec<Track> = yt.top_tracks.iter().map(yt_track_to_model).collect();
    let similar_artists: Vec<Artist> = yt
        .similar_artists
        .iter()
        .map(yt_artist_to_model)
        .collect();
    ArtistBriefInfo {
        artist,
        albums,
        popular_tracks,
        similar_artists,
        ..Default::default()
    }
}

pub fn yt_playlist_to_hybrid_record(yt: &YtPlaylist) -> HybridPlaylistRecord {
    let clean_pid = clean_playlist_id(yt);
    let record_id = playlist_record_id(yt, clean_pid);
    let kind = fnv1a_64_nonzero(&record_id);
    let tracks: Vec<Track> = yt.tracks.iter().map(yt_track_to_model).collect();
    let cover_url = yt
        .cover_url
        .clone()
        .or_else(|| yt.tracks.first().and_then(|t| t.cover_url.clone()));
    let title = if yt.title.trim().is_empty() {
        "YouTube Music Плейлист".to_string()
    } else {
        yt.title.trim().to_string()
    };
    let description = Some(
        match (
            yt.author.as_deref().map(str::trim).filter(|s| !s.is_empty()),
            !clean_pid.is_empty(),
        ) {
            (Some(author), true) => format!(
                "Импорт из YouTube Music ({author}) • https://music.youtube.com/playlist?list={clean_pid}"
            ),
            (None, true) => format!(
                "Импорт из YouTube Music • https://music.youtube.com/playlist?list={clean_pid}"
            ),
            (Some(author), false) => format!("Импорт из YouTube Music ({author})"),
            (None, false) => "Импорт из YouTube Music".to_string(),
        },
    );
    HybridPlaylistRecord {
        id: record_id,
        kind,
        title,
        description,
        cover_url,
        source_yt_playlist_id: (!clean_pid.is_empty()).then(|| clean_pid.to_string()),
        tracks,
        updated_at: Utc::now().timestamp(),
    }
}

pub fn yt_playlist_to_model(yt: &YtPlaylist) -> Playlist {
    let clean_pid = clean_playlist_id(yt);
    let kind = fnv1a_64_nonzero(&playlist_record_id(yt, clean_pid));
    let tracks: Vec<PlaylistTrackEntry> = yt
        .tracks
        .iter()
        .map(|t| {
            let model = yt_track_to_model(t);
            PlaylistTrackEntry {
                id: model.id.clone(),
                track: Some(model),
            }
        })
        .collect();
    let cover_url = yt
        .cover_url
        .clone()
        .or_else(|| yt.tracks.first().and_then(|t| t.cover_url.clone()));
    Playlist {
        uid: 0,
        kind,
        title: yt.title.clone(),
        description: (!clean_pid.is_empty())
            .then(|| format!("https://music.youtube.com/playlist?list={clean_pid}")),
        track_count: tracks.len() as u32,
        revision: 1,
        visibility: Some("public".to_string()),
        cover: cover_url.as_ref().map(|u| Cover {
            uri: Some(u.clone()),
            items_uri: Vec::new(),
        }),
        og_image: cover_url,
        owner: Some(PlaylistOwner {
            uid: 0,
            login: String::new(),
            name: yt
                .author
                .clone()
                .or_else(|| Some("YouTube Music".to_string())),
        }),
        tracks,
    }
}

/// Convert YouTube Music Home / Explore shelves into Noctune's native `LandingResponse`
/// (`chart` for track shelves, `new-releases` for album shelves, `personal-playlists` for
/// playlist shelves, `artists` for artist shelves) plus the list of discovered YT playlists so
/// clicking any shelf card resolves immediately via `resolve_yt_or_hybrid_playlist_with_client`.
pub fn yt_home_shelves_to_landing(
    shelves: &[YtHomeShelf],
) -> (LandingResponse, Vec<Playlist>) {
    const SHELF_CAP: usize = 24;

    let mut blocks = Vec::new();
    let mut discovered_playlists = Vec::new();

    for (idx, shelf) in shelves.iter().enumerate() {
        let mut tracks = Vec::new();
        let mut albums = Vec::new();
        let mut playlists = Vec::new();
        let mut artists = Vec::new();

        for item in &shelf.items {
            match item {
                YtHomeItem::Track(t) => tracks.push(yt_track_to_model(t)),
                YtHomeItem::Album(a) => albums.push(yt_album_to_model(a)),
                YtHomeItem::Playlist(p) => {
                    let pl = yt_playlist_to_model(p);
                    discovered_playlists.push(pl.clone());
                    playlists.push(pl);
                }
                YtHomeItem::Artist(a) => artists.push(yt_artist_to_model(a)),
            }
        }

        let bucket_counts = [
            (!tracks.is_empty(), tracks.len(), 0u8),
            (!albums.is_empty(), albums.len(), 1u8),
            (!playlists.is_empty(), playlists.len(), 2u8),
            (!artists.is_empty(), artists.len(), 3u8),
        ];
        let non_empty_buckets = bucket_counts.iter().filter(|(non_empty, _, _)| *non_empty).count();
        if non_empty_buckets == 0 {
            continue;
        }
        let primary_kind = bucket_counts
            .iter()
            .filter(|(non_empty, _, _)| *non_empty)
            .max_by_key(|(_, len, kind)| (*len, std::cmp::Reverse(*kind)))
            .map(|(_, _, kind)| *kind)
            .unwrap_or(0);

        let block_title = |kind: u8, suffix: &str| -> String {
            let base = shelf.title.trim();
            if non_empty_buckets == 1 || kind == primary_kind {
                shelf.title.clone()
            } else if base.is_empty() {
                suffix.to_string()
            } else {
                format!("{base} · {suffix}")
            }
        };

        if !tracks.is_empty() {
            let entities = tracks
                .into_iter()
                .take(SHELF_CAP)
                .enumerate()
                .filter_map(|(i, tr)| {
                    serde_json::to_value(&tr).ok().map(|v| LandingEntity {
                        id: format!("yt-track-{idx}-{i}"),
                        entity_type: "track".to_string(),
                        data: serde_json::json!({ "track": v }),
                    })
                })
                .collect();
            blocks.push(LandingBlock {
                id: format!("yt-home-tracks-{idx}"),
                block_type: "chart".to_string(),
                title: block_title(0, "Треки"),
                entities,
            });
        }

        if !albums.is_empty() {
            let entities = albums
                .into_iter()
                .take(SHELF_CAP)
                .enumerate()
                .filter_map(|(i, alb)| {
                    serde_json::to_value(&alb).ok().map(|v| LandingEntity {
                        id: format!("yt-album-{idx}-{i}"),
                        entity_type: "album".to_string(),
                        data: v,
                    })
                })
                .collect();
            blocks.push(LandingBlock {
                id: format!("yt-home-albums-{idx}"),
                block_type: "new-releases".to_string(),
                title: block_title(1, "Альбомы"),
                entities,
            });
        }

        if !playlists.is_empty() {
            let entities = playlists
                .into_iter()
                .take(SHELF_CAP)
                .enumerate()
                .filter_map(|(i, pl)| {
                    serde_json::to_value(&pl).ok().map(|v| LandingEntity {
                        id: format!("yt-pl-{idx}-{i}"),
                        entity_type: "playlist".to_string(),
                        data: v,
                    })
                })
                .collect();
            blocks.push(LandingBlock {
                id: format!("yt-home-playlists-{idx}"),
                block_type: "personal-playlists".to_string(),
                title: block_title(2, "Плейлисты"),
                entities,
            });
        }

        if !artists.is_empty() {
            let entities = artists
                .into_iter()
                .take(SHELF_CAP)
                .enumerate()
                .filter_map(|(i, art)| {
                    serde_json::to_value(&art).ok().map(|v| LandingEntity {
                        id: format!("yt-artist-{idx}-{i}"),
                        entity_type: "artist".to_string(),
                        data: v,
                    })
                })
                .collect();
            blocks.push(LandingBlock {
                id: format!("yt-home-artists-{idx}"),
                block_type: "artists".to_string(),
                title: block_title(3, "Исполнители"),
                entities,
            });
        }
    }

    (LandingResponse { blocks }, discovered_playlists)
}

pub fn yt_lyrics_to_model(track_id: &str, lyr: YtLyrics) -> TrackLyrics {
    let writers: Vec<String> = lyr.source.into_iter().collect();
    if !lyr.timed_lines.is_empty() {
        let lines = lyr
            .timed_lines
            .into_iter()
            .map(|(ms, text)| LyricLine {
                time_secs: ms as f64 / 1000.0,
                text: text.trim_end().to_string(),
            })
            .collect();
        return TrackLyrics {
            track_id: track_id.to_string(),
            synced: true,
            lines,
            writers,
        };
    }
    let lines = lyr
        .text
        .lines()
        .map(|l| LyricLine {
            time_secs: 0.0,
            text: l.trim_end().to_string(),
        })
        .collect();
    TrackLyrics {
        track_id: track_id.to_string(),
        synced: false,
        lines,
        writers,
    }
}

// ─────────────────────────── Unified Search Deduplication ───────────────────────────

fn canonical_group_key(artist: &str, title: &str, fallback_id: &str) -> String {
    let norm_a = normalize_match_text(artist);
    let norm_t = normalize_match_text(title);
    if norm_a.is_empty() && norm_t.is_empty() {
        fallback_id.to_string()
    } else {
        format!("{norm_a}::{norm_t}")
    }
}

pub fn deduplicate_unified_tracks(
    ym_tracks: Vec<Track>,
    yt_tracks: Vec<YtTrack>,
) -> Vec<UnifiedTrackGroup> {
    let mut used_yt = vec![false; yt_tracks.len()];
    let mut seen_ym_ids: HashSet<String> = HashSet::new();
    let mut seen_yt_vids: HashSet<String> = HashSet::new();
    let mut out = Vec::with_capacity(ym_tracks.len() + yt_tracks.len());

    for ym in ym_tracks {
        if !ym.id.is_empty() && !seen_ym_ids.insert(ym.id.clone()) {
            continue;
        }
        let ym_artist = ym.artist_names();
        let ym_title = ym.display_title();
        let matched_idx = yt_tracks.iter().enumerate().position(|(idx, yt)| {
            !used_yt[idx]
                && is_canonical_track_match(
                    &ym_artist,
                    &ym_title,
                    ym.duration_ms,
                    None,
                    &yt.artist_names(),
                    &yt.title,
                    yt.duration_secs.unwrap_or(0).saturating_mul(1000),
                    None,
                )
        });

        let yt_model = matched_idx.map(|idx| {
            used_yt[idx] = true;
            let trimmed_vid = yt_tracks[idx].video_id.trim();
            if !trimmed_vid.is_empty() {
                seen_yt_vids.insert(trimmed_vid.to_string());
            }
            yt_track_to_model(&yt_tracks[idx])
        });

        let ym_intact = !ym.is_unavailable();
        let (default_source, badge) = match (&yt_model, ym_intact) {
            (Some(_), true) => (TrackSource::Yandex, "FLAC · YT"),
            (Some(yt_tr), false) => {
                let vid = yt_tr
                    .youtube_video_id()
                    .unwrap_or(yt_tr.id.as_str())
                    .to_string();
                (TrackSource::YouTube { video_id: vid }, "YM · YT")
            }
            (None, _) => (TrackSource::Yandex, "YM"),
        };

        let canonical_key = canonical_group_key(&ym_artist, &ym_title, &ym.id);
        out.push(UnifiedTrackGroup {
            canonical_key,
            ym_track: Some(ym),
            yt_track: yt_model,
            selected_source: default_source.clone(),
            default_source,
            badge,
        });
    }

    for (idx, yt) in yt_tracks.into_iter().enumerate() {
        let trimmed_vid = yt.video_id.trim();
        if used_yt[idx] || trimmed_vid.is_empty() {
            continue;
        }
        if !seen_yt_vids.insert(trimmed_vid.to_string()) {
            continue;
        }
        let artist_str = yt.artist_names();
        let title_str = yt.title.clone();
        let vid = yt.video_id.clone();
        let yt_model = yt_track_to_model(&yt);
        let canonical_key = canonical_group_key(&artist_str, &title_str, &yt_model.id);
        let src = TrackSource::YouTube { video_id: vid };
        out.push(UnifiedTrackGroup {
            canonical_key,
            ym_track: None,
            yt_track: Some(yt_model),
            default_source: src.clone(),
            selected_source: src,
            badge: "YT",
        });
    }

    out
}

pub fn merge_unified_albums(ym_albums: Vec<Album>, yt_albums: Vec<YtAlbum>) -> Vec<Album> {
    let mut out = ym_albums;
    for yt in yt_albums {
        let candidate = yt_album_to_model(&yt);
        let norm_title = normalize_match_text(&candidate.title);
        let norm_artist = normalize_match_text(&candidate.artist_names());
        let dup = out.iter().any(|existing| {
            let ex_title = normalize_match_text(&existing.title);
            if ex_title.is_empty() || ex_title != norm_title {
                return false;
            }
            let year_ok = match (existing.year, candidate.year) {
                (Some(a), Some(b)) => a.abs_diff(b) <= 1,
                _ => true,
            };
            let ex_artist = normalize_match_text(&existing.artist_names());
            let artist_ok =
                ex_artist.is_empty() || norm_artist.is_empty() || ex_artist == norm_artist;
            year_ok && artist_ok
        });
        if !dup {
            out.push(candidate);
        }
    }
    out
}

pub fn merge_unified_artists(ym_artists: Vec<Artist>, yt_artists: Vec<YtArtistDetail>) -> Vec<Artist> {
    let mut out = ym_artists;
    for yt in yt_artists {
        let candidate = yt_artist_to_model(&yt);
        let norm_name = normalize_match_text(&candidate.name);
        let dup = !norm_name.is_empty()
            && out
                .iter()
                .any(|existing| normalize_match_text(&existing.name) == norm_name);
        if !dup {
            out.push(candidate);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use noctune_ytmusic::{InnerTubeClientKind, YtAlbumRef, YtArtistRef, YtTrackCategory};

    fn mk_ym_track(id: &str, artist: &str, title: &str, duration_ms: u64, available: bool) -> Track {
        Track {
            id: id.to_string(),
            title: title.to_string(),
            duration_ms,
            available,
            artists: vec![Artist {
                id: "10".to_string(),
                name: artist.to_string(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn mk_yt_track(vid: &str, artist: &str, title: &str, duration_secs: u64) -> YtTrack {
        YtTrack {
            video_id: vid.to_string(),
            title: title.to_string(),
            artists: vec![YtArtistRef {
                browse_id: Some("UC123".to_string()),
                name: artist.to_string(),
            }],
            album: Some(YtAlbumRef {
                browse_id: Some("MPREb123".to_string()),
                title: "Album".to_string(),
                year: Some(2024),
                album_type: Some("album".to_string()),
            }),
            duration_secs: Some(duration_secs),
            cover_url: Some("https://lh3.googleusercontent.com/cover".to_string()),
            is_explicit: true,
            category: YtTrackCategory::Song,
            views_text: None,
        }
    }

    #[test]
    fn conversion_helpers_preserve_youtube_prefixes_and_hybrid_fields() {
        let yt_tr = mk_yt_track("abc123", "Kino", "Gruppa Krovi", 280);
        let tr = yt_track_to_model(&yt_tr);
        assert!(tr.is_youtube());
        assert_eq!(tr.youtube_video_id(), Some("abc123"));
        assert_eq!(tr.id, "yt:abc123");
        assert_eq!(tr.duration_ms, 280_000);
        assert!(tr.is_explicit());
        assert_eq!(tr.artists[0].id, "yt:UC123");
        assert_eq!(tr.albums[0].id, "yt:MPREb123");

        let yt_alb = YtAlbum {
            browse_id: "MPREb999".to_string(),
            title: "Zvezda".to_string(),
            artists: vec![YtArtistRef {
                browse_id: Some("UC123".to_string()),
                name: "Kino".to_string(),
            }],
            year: Some(1988),
            album_type: Some("album".to_string()),
            cover_url: Some("https://lh3.googleusercontent.com/a".to_string()),
            tracks: vec![yt_tr.clone()],
        };
        let alb = yt_album_to_model(&yt_alb);
        assert!(alb.is_youtube());
        assert_eq!(alb.youtube_browse_id(), Some("MPREb999"));
        assert_eq!(alb.track_count, Some(1));

        let yt_art = YtArtistDetail {
            browse_id: "UC123".to_string(),
            name: "Kino".to_string(),
            cover_url: Some("https://lh3.googleusercontent.com/art".to_string()),
            subscribers: None,
            top_tracks: vec![yt_tr.clone()],
            albums: vec![yt_alb],
            singles: Vec::new(),
            similar_artists: vec![YtArtistDetail {
                browse_id: "UC999".to_string(),
                name: "Nautilus Pompilius".to_string(),
                ..Default::default()
            }],
        };
        let art = yt_artist_to_model(&yt_art);
        assert!(art.is_youtube());
        assert_eq!(art.youtube_browse_id(), Some("UC123"));
        let brief = yt_artist_to_brief_info(&yt_art);
        assert_eq!(brief.similar_artists.len(), 1);
        assert_eq!(brief.similar_artists[0].id, "yt:UC999");
        assert_eq!(brief.similar_artists[0].name, "Nautilus Pompilius");

        let yt_pl = YtPlaylist {
            playlist_id: "PLxyz".to_string(),
            browse_id: "VLPLxyz".to_string(),
            title: "Night Drive".to_string(),
            author: Some("Alice".to_string()),
            cover_url: None,
            tracks: vec![yt_tr],
            continuation: None,
        };
        let rec = yt_playlist_to_hybrid_record(&yt_pl);
        assert_eq!(rec.id, "ytpl:PLxyz");
        assert!(rec.kind > 0);
        assert_eq!(rec.tracks.len(), 1);
        let pl = rec.to_playlist();
        assert!(pl.is_hybrid_or_youtube());
        assert_eq!(pl.owner_uid(), 0);
    }

    #[test]
    fn deduplicate_unified_tracks_prioritizes_intact_ym_flac_and_switches_sources() {
        let ym = vec![
            mk_ym_track("101", "Daft Punk", "Instant Crush", 337_000, true),
            mk_ym_track("102", "Blocked Artist", "RKN Song", 200_000, false),
            mk_ym_track("103", "Yandex Exclusive", "Only YM", 180_000, true),
        ];
        let yt = vec![
            mk_yt_track("vid1", "Daft Punk", "Instant Crush (feat. Julian Casablancas)", 338),
            mk_yt_track("vid2", "Blocked Artist", "RKN Song", 201),
            mk_yt_track("vid3", "YT Exclusive", "Only YT", 190),
        ];

        let mut groups = deduplicate_unified_tracks(ym, yt);
        assert_eq!(groups.len(), 4);

        // 1. Intact YM + matched YT => default Yandex ("YM FLAC"), badge "FLAC · YT"
        assert_eq!(groups[0].badge, "FLAC · YT");
        assert_eq!(groups[0].default_source, TrackSource::Yandex);
        assert_eq!(groups[0].selected_source, TrackSource::Yandex);
        assert!(groups[0].can_switch_source());
        assert_eq!(groups[0].active_track().unwrap().id, "101");
        groups[0].toggle_source();
        assert_eq!(groups[0].active_track().unwrap().id, "yt:vid1");

        // 2. Unavailable YM + matched YT => default YouTube, badge "YM · YT"
        assert_eq!(groups[1].badge, "YM · YT");
        assert_eq!(
            groups[1].default_source,
            TrackSource::YouTube {
                video_id: "vid2".to_string()
            }
        );
        assert_eq!(groups[1].active_track().unwrap().id, "yt:vid2");

        // 3. YM-only => "YM"
        assert_eq!(groups[2].badge, "YM");
        assert!(!groups[2].can_switch_source());

        // 4. YT-only => "YT"
        assert_eq!(groups[3].badge, "YT");
        assert_eq!(groups[3].active_track().unwrap().id, "yt:vid3");
    }

    #[derive(Debug)]
    struct MockResolver {
        calls: std::sync::atomic::AtomicUsize,
    }

    impl YtStreamResolver for MockResolver {
        fn resolve_streams<'a>(&'a self, video_id: &'a str) -> noctune_ytmusic::YtResolverFuture<'a> {
            let vid = video_id.to_string();
            Box::pin(async move {
                self.calls.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                let exp = Utc::now().timestamp() + 3600;
                let m4a = YtAudioFormat {
                    itag: 141,
                    url: format!("https://rr1.googlevideo.com/videoplayback?id={vid}&itag=141"),
                    head_url: None,
                    mime_type: "audio/mp4; codecs=\"mp4a.40.2\"".to_string(),
                    codec: "aac".to_string(),
                    container: "m4a".to_string(),
                    bitrate_bps: 256_000,
                    sample_rate_hz: Some(44100),
                    content_length: Some(5_000_000),
                    expires_at_unix: exp,
                    loudness_db: Some(-3.5),
                    client_used: InnerTubeClientKind::Ios,
                    user_agent: InnerTubeClientKind::Ios.user_agent().to_string(),
                };
                let opus = YtAudioFormat {
                    itag: 251,
                    url: format!("https://rr1.googlevideo.com/videoplayback?id={vid}&itag=251"),
                    head_url: None,
                    mime_type: "audio/webm; codecs=\"opus\"".to_string(),
                    codec: "opus".to_string(),
                    container: "webm".to_string(),
                    bitrate_bps: 160_000,
                    sample_rate_hz: Some(48000),
                    content_length: Some(3_000_000),
                    expires_at_unix: exp,
                    loudness_db: Some(-3.5),
                    client_used: InnerTubeClientKind::AndroidVr,
                    user_agent: InnerTubeClientKind::AndroidVr.user_agent().to_string(),
                };
                Ok(YtResolvedStream {
                    video_id: vid,
                    formats: vec![opus.clone(), m4a.clone()],
                    preferred_opus: Some(opus),
                    preferred_m4a: Some(m4a),
                    loudness_db: Some(-3.5),
                    duration_secs: Some(215),
                })
            })
        }
    }

    #[tokio::test]
    async fn cached_url_must_last_through_the_song() {
        let mock = MockResolver { calls: std::sync::atomic::AtomicUsize::new(0) };
        let stream = mock.resolve_streams("test").await.unwrap();
        assert!(!covers_playback(&stream, 1245, 1000));
        assert!(covers_playback(&stream, 1246, 1000));
    }

    #[tokio::test]
    async fn resolve_playable_m4a_cache_lufs_and_routed_proxy_construction() {
        let router = Arc::new(
            YtGatewayRouter::new(YtTransportConfig {
                proxy_url: Some("socks5://127.0.0.1:1080".to_string()),
                use_lan_gateway: false,
                ..Default::default()
            })
            .unwrap(),
        );
        let resolver = Arc::new(MockResolver {
            calls: std::sync::atomic::AtomicUsize::new(0),
        });
        let svc = YtService::with_endpoints_and_resolver(
            router,
            YtEndpointConfig::default(),
            false,
            Some(resolver.clone()),
        );

        let play1 = svc.resolve_playable_m4a_or_opus("yt:testVid1").await.unwrap();
        assert_eq!(play1.video_id, "testVid1");
        assert_eq!(play1.format.itag, 141);
        assert_eq!(play1.duration_ms, 215_000);
        // loudness_db = -3.5 -> (-14.0 + -3.5) = -17.5 LUFS
        assert!((play1.r128_lufs.unwrap() - (-17.5)).abs() < 1e-4);
        match play1.media {
            TrackMediaInput::YtStreamUrl {
                ref url,
                ref codec_hint,
                ref proxy_url,
                ref headers,
                content_length,
                ..
            } => {
                assert!(url.contains("itag=141"));
                assert_eq!(codec_hint.as_deref(), Some("m4a"));
                assert_eq!(proxy_url.as_deref(), Some("socks5h://127.0.0.1:1080"));
                assert_eq!(content_length, Some(5_000_000));
                assert!(headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("user-agent")));
            }
            other => panic!("expected YtStreamUrl, got {other:?}"),
        }
        assert_eq!(resolver.calls.load(std::sync::atomic::Ordering::Acquire), 1);

        // Second resolve hits cache without calling resolver again
        let _play2 = svc.resolve_playable_m4a_or_opus("testVid1").await.unwrap();
        assert_eq!(resolver.calls.load(std::sync::atomic::Ordering::Acquire), 1);

        // Invalidate forces re-resolve
        svc.invalidate_stream("yt:testVid1");
        assert_eq!(svc.stream_cache_len(), 0);
        let _play3 = svc.resolve_playable_m4a_or_opus("testVid1").await.unwrap();
        assert_eq!(resolver.calls.load(std::sync::atomic::Ordering::Acquire), 2);
    }

    #[test]
    fn yt_home_shelves_to_landing_and_lyrics_model_conversion() {
        let shelves = vec![
            YtHomeShelf {
                title: "Quick Picks".to_string(),
                items: vec![
                    YtHomeItem::Track(mk_yt_track("homeVid1", "Kavinsky", "Nightcall", 258)),
                    YtHomeItem::Track(mk_yt_track("homeVid2", "M83", "Midnight City", 243)),
                ],
            },
            YtHomeShelf {
                title: "New Albums".to_string(),
                items: vec![YtHomeItem::Album(YtAlbum {
                    browse_id: "MPREb_HOME_ALB".to_string(),
                    title: "OutRun".to_string(),
                    artists: vec![YtArtistRef {
                        browse_id: Some("UC_KAV".to_string()),
                        name: "Kavinsky".to_string(),
                    }],
                    year: Some(2013),
                    album_type: Some("album".to_string()),
                    cover_url: Some("https://lh3.googleusercontent.com/outrun".to_string()),
                    tracks: Vec::new(),
                })],
            },
            YtHomeShelf {
                title: "Mixed For You".to_string(),
                items: vec![
                    YtHomeItem::Playlist(YtPlaylist {
                        playlist_id: "PL_HOME_1".to_string(),
                        browse_id: "VLPL_HOME_1".to_string(),
                        title: "Synthwave Drive".to_string(),
                        author: Some("YouTube Music".to_string()),
                        cover_url: Some("https://lh3.googleusercontent.com/mix1".to_string()),
                        tracks: Vec::new(),
                        continuation: None,
                    }),
                    YtHomeItem::Playlist(YtPlaylist {
                        playlist_id: "PL_HOME_2".to_string(),
                        browse_id: "VLPL_HOME_2".to_string(),
                        title: "Focus Beats".to_string(),
                        author: Some("YouTube Music".to_string()),
                        cover_url: None,
                        tracks: Vec::new(),
                        continuation: None,
                    }),
                ],
            },
            YtHomeShelf {
                title: "Artists Only".to_string(),
                items: vec![YtHomeItem::Artist(YtArtistDetail {
                    browse_id: "UC_ONLY".to_string(),
                    name: "Solo Artist".to_string(),
                    ..Default::default()
                })],
            },
        ];

        let (landing, discovered) = yt_home_shelves_to_landing(&shelves);

        // Track/album/playlist/artist shelves all map cleanly to chart/new-releases/personal-playlists/artists.
        assert_eq!(landing.blocks.len(), 4);

        let chart = &landing.blocks[0];
        assert_eq!(chart.block_type, "chart");
        assert_eq!(chart.title, "Quick Picks");
        assert_eq!(chart.entities.len(), 2);
        assert_eq!(chart.entities[0].entity_type, "track");
        let parsed_track: Track = serde_json::from_value(
            chart.entities[0]
                .data
                .get("track")
                .cloned()
                .expect("chart track entity must wrap track object"),
        )
        .expect("deserialize chart track");
        assert!(parsed_track.is_youtube());
        assert_eq!(parsed_track.id, "yt:homeVid1");
        assert_eq!(parsed_track.title, "Nightcall");

        let releases = &landing.blocks[1];
        assert_eq!(releases.block_type, "new-releases");
        assert_eq!(releases.title, "New Albums");
        assert_eq!(releases.entities.len(), 1);
        assert_eq!(releases.entities[0].entity_type, "album");
        let parsed_album: Album =
            serde_json::from_value(releases.entities[0].data.clone()).expect("deserialize album");
        assert!(parsed_album.is_youtube());
        assert_eq!(parsed_album.id, "yt:MPREb_HOME_ALB");
        assert_eq!(parsed_album.year, Some(2013));

        let pl_block = &landing.blocks[2];
        assert_eq!(pl_block.block_type, "personal-playlists");
        assert_eq!(pl_block.title, "Mixed For You");
        assert_eq!(pl_block.entities.len(), 2);
        assert_eq!(pl_block.entities[0].entity_type, "playlist");
        let parsed_pl: Playlist = serde_json::from_value(pl_block.entities[0].data.clone())
            .expect("deserialize playlist");
        assert_eq!(parsed_pl.owner_uid(), 0);
        assert!(parsed_pl.kind > 0);
        assert_eq!(parsed_pl.title, "Synthwave Drive");

        let art_block = &landing.blocks[3];
        assert_eq!(art_block.block_type, "artists");
        assert_eq!(art_block.title, "Artists Only");
        assert_eq!(art_block.entities.len(), 1);
        assert_eq!(art_block.entities[0].entity_type, "artist");
        let parsed_art: Artist =
            serde_json::from_value(art_block.entities[0].data.clone()).expect("deserialize artist");
        assert_eq!(parsed_art.id, "yt:UC_ONLY");
        assert_eq!(parsed_art.name, "Solo Artist");

        // Mixed shelf emits separate blocks for each type, and track shelf cap is 24.
        let mut mixed_items: Vec<YtHomeItem> = (0..28)
            .map(|i| YtHomeItem::Track(mk_yt_track(&format!("vid{i}"), "Art", &format!("Song {i}"), 180)))
            .collect();
        mixed_items.push(YtHomeItem::Album(YtAlbum {
            browse_id: "MPREb_MIX".to_string(),
            title: "Mixed Album".to_string(),
            ..Default::default()
        }));
        mixed_items.push(YtHomeItem::Artist(YtArtistDetail {
            browse_id: "UC_MIX".to_string(),
            name: "Mixed Artist".to_string(),
            ..Default::default()
        }));
        let (mixed_landing, _) = yt_home_shelves_to_landing(&[YtHomeShelf {
            title: "Mixed Shelf".to_string(),
            items: mixed_items,
        }]);
        assert_eq!(mixed_landing.blocks.len(), 3);
        assert_eq!(mixed_landing.blocks[0].block_type, "chart");
        assert_eq!(mixed_landing.blocks[0].entities.len(), 24);
        assert_eq!(mixed_landing.blocks[1].block_type, "new-releases");
        assert_eq!(mixed_landing.blocks[1].entities.len(), 1);
        assert_eq!(mixed_landing.blocks[2].block_type, "artists");
        assert_eq!(mixed_landing.blocks[2].entities.len(), 1);

        // Discovered playlists match personal-playlists entries for `yt_discovered_playlists`.
        assert_eq!(discovered.len(), 2);
        assert_eq!(discovered[0].kind, parsed_pl.kind);
        assert_eq!(discovered[0].title, "Synthwave Drive");
        assert!(
            discovered[0]
                .description
                .as_deref()
                .is_some_and(|d| d.contains("list=PL_HOME_1"))
        );
        assert_eq!(discovered[1].title, "Focus Beats");
        assert!(
            discovered[1]
                .description
                .as_deref()
                .is_some_and(|d| d.contains("list=PL_HOME_2"))
        );

        // Lyrics model conversion: multiline + source -> synced == false
        let lyr = yt_lyrics_to_model(
            "yt:homeVid1",
            YtLyrics {
                text: "First line\r\nSecond line   \n\nThird line".to_string(),
                source: Some("Source: LyricFind".to_string()),
                timed_lines: Vec::new(),
            },
        );
        assert_eq!(lyr.track_id, "yt:homeVid1");
        assert!(!lyr.synced);
        assert_eq!(lyr.lines.len(), 4);
        assert!(lyr.lines.iter().all(|l| l.time_secs == 0.0));
        assert_eq!(
            lyr.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
            vec!["First line", "Second line", "", "Third line"]
        );
        assert_eq!(lyr.writers, vec!["Source: LyricFind".to_string()]);

        let lyr_no_src = yt_lyrics_to_model(
            "yt:homeVid2",
            YtLyrics {
                text: "Single line".to_string(),
                source: None,
                timed_lines: Vec::new(),
            },
        );
        assert!(!lyr_no_src.synced);
        assert!(lyr_no_src.writers.is_empty());
        assert_eq!(lyr_no_src.lines.len(), 1);
        assert_eq!(lyr_no_src.lines[0].text, "Single line");

        // Timed lyrics -> synced == true with seconds converted from ms
        let lyr_synced = yt_lyrics_to_model(
            "yt:homeVid3",
            YtLyrics {
                text: "ignored fallback".to_string(),
                source: Some("Musixmatch".to_string()),
                timed_lines: vec![(12_500, "Line one ".to_string()), (25_000, "Line two".to_string())],
            },
        );
        assert!(lyr_synced.synced);
        assert_eq!(lyr_synced.lines.len(), 2);
        assert!((lyr_synced.lines[0].time_secs - 12.5).abs() < 1e-6);
        assert_eq!(lyr_synced.lines[0].text, "Line one");
        assert!((lyr_synced.lines[1].time_secs - 25.0).abs() < 1e-6);
        assert_eq!(lyr_synced.writers, vec!["Musixmatch".to_string()]);
    }

    #[tokio::test]
    #[ignore = "live network test against real YouTube Music + Symphonia AAC decode"]
    async fn live_yt_wave_stream_resolves_and_decodes_real_audio() {
        let mut yt_cfg = noctune_cache::AppSettings::load().yt_music;
        yt_cfg.enabled = true;
        // Explicitly disable yt-dlp fallback to PROVE 100% pure native Rust + QuickJS + pyv=true!
        yt_cfg.yt_dlp_fallback = false;
        yt_cfg.yt_dlp_fallback_explicit = true;
        let svc = YtService::new(&yt_cfg, None);
        if svc.client().get_account_info().await.is_err() {
            for cand in noctune_ytmusic::extract_browser_candidates(None, None).await {
                let auth = noctune_ytmusic::YtCookieAuth::from_cookie_str(&cand.cookie_header);
                if svc.client().get_account_info_with_auth(&auth).await.is_ok() {
                    svc.update_cookie_header_in_place(&cand.cookie_header, "");
                    break;
                }
            }
        }
        let t_warm = std::time::Instant::now();
        svc.warm_native_tv_player().await;
        eprintln!(
            "[LIVE NATIVE RUST] warm_native_tv_player finished in {}ms",
            t_warm.elapsed().as_millis()
        );

        // 1. Real YT Radio page (exact Wave seed path)
        let (tracks, cont) = svc
            .client()
            .get_next_radio_page(Some("5qZQEq_C3vc"), None, None, None)
            .await
            .expect("get_next_radio_page must succeed");
        eprintln!(
            "[LIVE WAVE] radio tracks={} cont={} first={:?}",
            tracks.len(),
            cont.is_some(),
            tracks.first().map(|t| (&t.video_id, &t.title))
        );
        assert!(!tracks.is_empty(), "YT Radio must return tracks");

        // 2. Cold random tracks (#0, #1, #2): time resolve + open Chunk 0 + first 4 KiB audio!
        for (idx, tr) in tracks.iter().take(3).enumerate() {
            let vid = tr.video_id.clone();
            let t_all = std::time::Instant::now();
            let resolved = svc
                .resolve_playable_m4a_or_opus(&vid)
                .await
                .expect("Pure native Rust stream resolution must succeed without yt-dlp");
            let resolve_ms = t_all.elapsed().as_millis();
            assert!(
                resolved.format.is_aac_m4a(),
                "Must resolve Symphonia-playable M4A/AAC"
            );

            let media = resolved.media.clone();
            let t_open = std::time::Instant::now();
            let read_bytes = tokio::task::spawn_blocking(move || -> anyhow::Result<usize> {
                let mut src = noctune_audio::source::open_media_source(&media)?;
                let mut head = [0u8; 4096];
                let n = std::io::Read::read(&mut src, &mut head)?;
                Ok(n)
            })
            .await
            .expect("blocking join")
            .expect("HTTP open + Chunk 0 read must succeed");
            let open_ms = t_open.elapsed().as_millis();
            eprintln!(
                "[LIVE NATIVE RUST] track[{idx}] ({vid}): resolve={resolve_ms}ms open_chunk0={open_ms}ms TOTAL={}ms itag={} dual_head={} head={}B",
                t_all.elapsed().as_millis(),
                resolved.format.itag,
                resolved.format.head_url.is_some(),
                read_bytes
            );
            assert!(read_bytes >= 512);
        }

        // 3. Verify explicit seek past 1.0 MiB + full Symphonia AAC decode on track[0] (0..EOF!)
        let resolved0 = svc
            .resolve_playable_m4a_or_opus(&tracks[0].video_id)
            .await
            .expect("cached track[0]");
        let media0 = resolved0.media.clone();
        let media0_seek = resolved0.media.clone();
        let seek_read = tokio::task::spawn_blocking(move || -> anyhow::Result<(u64, usize)> {
            use std::io::{Read as _, Seek as _, SeekFrom};
            let mut src = noctune_audio::source::open_media_source(&media0_seek)?;
            let total = src.byte_len().unwrap_or(0);
            let target = (1536 * 1024u64).min(total.saturating_sub(4096));
            src.seek(SeekFrom::Start(target))?;
            let mut buf = [0u8; 4096];
            let n = src.read(&mut buf)?;
            Ok((total, n))
        })
        .await
        .expect("blocking seek join")
        .expect("Seek past 1 MiB must succeed via primary pyv=false URL");
        eprintln!(
            "[LIVE NATIVE RUST] Seek past 1 MiB OK: total={}B read={}B",
            seek_read.0, seek_read.1
        );
        assert!(seek_read.1 >= 512);

        let dur0 = resolved0.duration_ms.max(180_000);
        let dj = tokio::task::spawn_blocking(move || noctune_audio::dj::analyze_track_media(&media0, dur0))
            .await
            .expect("blocking join")
            .expect("Symphonia AAC decode must succeed");
        eprintln!(
            "[LIVE NATIVE RUST] Symphonia AAC decode OK: bpm={:.1} key={} energy={:.2}",
            dj.bpm, dj.key_name, dj.energy
        );
        assert!(dj.bpm > 40.0);
    }

    #[tokio::test]
    async fn single_flight_dedup_invokes_resolver_once_for_concurrent_requests() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct SlowCountingResolver {
            calls: Arc<AtomicUsize>,
        }
        impl YtStreamResolver for SlowCountingResolver {
            fn resolve_streams<'a>(
                &'a self,
                video_id: &'a str,
            ) -> noctune_ytmusic::YtResolverFuture<'a> {
                let calls = self.calls.clone();
                let vid = video_id.to_string();
                Box::pin(async move {
                    calls.fetch_add(1, Ordering::AcqRel);
                    tokio::time::sleep(Duration::from_millis(80)).await;
                    let fmt = YtAudioFormat {
                        itag: 140,
                        url: format!("https://example.invalid/audio/{vid}"),
                        head_url: None,
                        mime_type: "audio/mp4".into(),
                        codec: "aac".into(),
                        container: "m4a".into(),
                        bitrate_bps: 128_000,
                        sample_rate_hz: Some(44_100),
                        content_length: Some(1_000_000),
                        expires_at_unix: Utc::now().timestamp() + 3600,
                        loudness_db: Some(-14.0),
                        client_used: noctune_ytmusic::InnerTubeClientKind::Tv,
                        user_agent: "TestUA".into(),
                    };
                    Ok(YtResolvedStream {
                        video_id: vid,
                        formats: vec![fmt.clone()],
                        preferred_opus: None,
                        preferred_m4a: Some(fmt),
                        loudness_db: Some(-14.0),
                        duration_secs: Some(180),
                    })
                })
            }
        }

        let calls = Arc::new(AtomicUsize::new(0));
        let router = Arc::new(
            YtGatewayRouter::new(YtTransportConfig::default()).expect("router"),
        );
        let svc = Arc::new(YtService::with_endpoints_and_resolver(
            router,
            YtEndpointConfig::default(),
            false,
            Some(Arc::new(SlowCountingResolver {
                calls: calls.clone(),
            })),
        ));

        let mut handles = Vec::new();
        for i in 0..5 {
            let s = svc.clone();
            handles.push(tokio::spawn(async move {
                s.resolve_streams_priority("dQw4w9WgXcQ", i == 0).await
            }));
        }
        for h in handles {
            let resolved = h.await.expect("join").expect("resolve");
            assert_eq!(resolved.video_id, "dQw4w9WgXcQ");
        }
        assert_eq!(
            calls.load(Ordering::Acquire),
            1,
            "5 concurrent requests for the same video_id must collapse into 1 resolver call"
        );
    }

    #[test]
    fn deduplicate_unified_tracks_skips_duplicate_matched_yt_vids_and_uses_display_title() {
        let mut remix = mk_ym_track("201", "Artist", "Track", 200_000, true);
        remix.version = Some("Remix".to_string());
        let orig = mk_ym_track("202", "Artist", "Track", 200_000, true);
        let yt = vec![
            mk_yt_track("dup_vid", "Artist", "Track", 200),
            mk_yt_track("dup_vid", "Artist", "Track", 200),
            mk_yt_track("uniq_vid", "Artist", "Other", 180),
        ];

        let groups = deduplicate_unified_tracks(vec![orig, remix], yt);
        assert_eq!(
            groups.len(),
            3,
            "duplicate matched YT video_id must not leak as a standalone YT group"
        );
        assert_ne!(
            groups[0].canonical_key, groups[1].canonical_key,
            "canonical_key must include track version from display_title()"
        );
        assert_eq!(groups[2].badge, "YT");
        assert_eq!(groups[2].active_track().unwrap().id, "yt:uniq_vid");
    }

    #[test]
    fn yt_playlist_falls_back_to_browse_id_and_avoids_empty_collision() {
        let from_browse = YtPlaylist {
            playlist_id: String::new(),
            browse_id: "VLPL_FALLBACK_1".to_string(),
            title: "Fallback".to_string(),
            author: None,
            cover_url: None,
            tracks: Vec::new(),
            continuation: None,
        };
        let rec = yt_playlist_to_hybrid_record(&from_browse);
        let model = yt_playlist_to_model(&from_browse);
        assert_eq!(rec.id, "ytpl:PL_FALLBACK_1");
        assert_eq!(rec.source_yt_playlist_id.as_deref(), Some("PL_FALLBACK_1"));
        assert_eq!(rec.kind, model.kind);
        assert!(
            model
                .description
                .as_deref()
                .is_some_and(|d| d.contains("list=PL_FALLBACK_1"))
        );

        let empty_a = YtPlaylist {
            title: "Alpha Mix".to_string(),
            ..Default::default()
        };
        let empty_b = YtPlaylist {
            title: "Beta Mix".to_string(),
            ..Default::default()
        };
        let rec_a = yt_playlist_to_hybrid_record(&empty_a);
        let rec_b = yt_playlist_to_hybrid_record(&empty_b);
        assert_ne!(rec_a.kind, rec_b.kind);
        assert!(rec_a.source_yt_playlist_id.is_none());
        assert!(yt_playlist_to_model(&empty_a).description.is_none());
        assert!(
            rec_a
                .description
                .as_deref()
                .is_some_and(|d| !d.contains("?list="))
        );
    }

    #[tokio::test]
    async fn yt_service_clears_stream_cache_on_network_cookie_and_settings_changes() {
        let router = Arc::new(YtGatewayRouter::new(YtTransportConfig::default()).expect("router"));
        let resolver = Arc::new(MockResolver {
            calls: std::sync::atomic::AtomicUsize::new(0),
        });
        let svc = YtService::with_endpoints_and_resolver(
            router,
            YtEndpointConfig::default(),
            false,
            Some(resolver),
        );

        // Reject empty video_id
        assert!(svc.resolve_playable_m4a_or_opus("").await.is_err());
        assert!(svc.resolve_playable_m4a_or_opus("yt:   ").await.is_err());

        // Populate cache
        let _ = svc.resolve_streams("vidA").await.expect("resolve");
        assert_eq!(svc.stream_cache_len(), 1);

        // bump_network_generation clears stream cache
        svc.bump_network_generation();
        assert_eq!(svc.stream_cache_len(), 0);

        // update_cookie_header_in_place clears only when auth changes
        let _ = svc.resolve_streams("vidA").await.expect("resolve");
        assert_eq!(svc.stream_cache_len(), 1);
        svc.update_cookie_header_in_place("SID=abc", "");
        assert_eq!(svc.stream_cache_len(), 0);

        let _ = svc.resolve_streams("vidA").await.expect("resolve");
        svc.update_cookie_header_in_place("SID=abc", "");
        assert_eq!(svc.stream_cache_len(), 1);

        // apply_settings clears when proxy changes (keep use_lan_gateway: false to isolate proxy_changed)
        let settings = YouTubeMusicSettings {
            cookie_header: "SID=abc".to_string(),
            proxy_url: "socks5://127.0.0.1:1080".to_string(),
            use_lan_gateway: false,
            ..Default::default()
        };
        svc.apply_settings(&settings, None, None)
            .expect("apply proxy settings");
        assert_eq!(svc.stream_cache_len(), 0);

        // apply_settings with identical settings preserves cache
        let _ = svc.resolve_streams("vidA").await.expect("resolve");
        assert_eq!(svc.stream_cache_len(), 1);
        svc.apply_settings(&settings, None, None)
            .expect("re-apply identical settings");
        assert_eq!(svc.stream_cache_len(), 1);

        // apply_settings clears when use_lan_gateway changes
        let lan_settings = YouTubeMusicSettings {
            use_lan_gateway: true,
            ..settings
        };
        svc.apply_settings(&lan_settings, None, None)
            .expect("apply lan_gateway change");
        assert_eq!(svc.stream_cache_len(), 0);
    }
}
