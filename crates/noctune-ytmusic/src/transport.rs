use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use parking_lot::{Mutex, RwLock};
use reqwest::{Client, Method, Response};
use serde::{Deserialize, Serialize};
use tokio::net::TcpStream;
use url::Url;
use zeroize::Zeroizing;

use crate::error::{Result, YtMusicError};
use crate::gateway::{YT_GATEWAY_HEADERS_HEADER, derive_yt_gateway_token};

pub const DEFAULT_PROBE_TIMEOUT_MS: u64 = 550;
pub const MIN_PROBE_TIMEOUT_MS: u64 = 500;
pub const MAX_PROBE_TIMEOUT_MS: u64 = 600;
pub const UNREACHABLE_PEER_TTL: Duration = Duration::from_secs(30);
const DEFAULT_CONNECTIVITY_CHECK_URL: &str = "https://music.youtube.com/generate_204";

/// Normalize and validate a YouTube proxy URL.
///
/// - Automatically upgrades `socks5://` to `socks5h://` so DNS resolution stays remote.
/// - Accepts `socks5h://`, `http://`, `https://`, or bare `host:port` / `user:pass@host:port`
///   (defaulting bare endpoints to `socks5h://`).
/// - Rejects whitespace, control characters, missing host/port, and unsupported schemes.
pub fn normalize_yt_proxy_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(YtMusicError::InvalidProxyUrl(
            "proxy URL cannot be empty".to_string(),
        ));
    }
    if trimmed
        .bytes()
        .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
    {
        return Err(YtMusicError::InvalidProxyUrl(
            "proxy URL must not contain whitespace or control characters".to_string(),
        ));
    }

    let candidate = if let Some(idx) = trimmed.find("://") {
        let scheme = &trimmed[..idx];
        let rest = &trimmed[idx + 3..];
        if scheme.eq_ignore_ascii_case("socks5") || scheme.eq_ignore_ascii_case("socks5h") {
            format!("socks5h://{rest}")
        } else if scheme.eq_ignore_ascii_case("http") {
            format!("http://{rest}")
        } else if scheme.eq_ignore_ascii_case("https") {
            format!("https://{rest}")
        } else {
            return Err(YtMusicError::InvalidProxyUrl(format!(
                "unsupported proxy scheme '{scheme}'"
            )));
        }
    } else {
        format!("socks5h://{trimmed}")
    };

    let parsed = Url::parse(&candidate)
        .map_err(|e| YtMusicError::InvalidProxyUrl(format!("invalid proxy URL: {e}")))?;

    let Some(host) = parsed.host_str() else {
        return Err(YtMusicError::InvalidProxyUrl(
            "proxy URL is missing host".to_string(),
        ));
    };
    if host.is_empty() {
        return Err(YtMusicError::InvalidProxyUrl(
            "proxy URL has empty host".to_string(),
        ));
    }

    if parsed.scheme() == "socks5h" && parsed.port().is_none() {
        return Err(YtMusicError::InvalidProxyUrl(
            "SOCKS5 proxy URL must specify a port".to_string(),
        ));
    }
    if parsed.port_or_known_default().is_none() {
        return Err(YtMusicError::InvalidProxyUrl(
            "proxy URL must specify a port".to_string(),
        ));
    }

    Ok(parsed.to_string().trim_end_matches('/').to_string())
}

pub fn mask_proxy_display(normalized_url: &str) -> String {
    if let Ok(mut parsed) = Url::parse(normalized_url) {
        if !parsed.username().is_empty() || parsed.password().is_some() {
            let _ = parsed.set_username("***");
            let _ = parsed.set_password(None);
        }
        return parsed.to_string().trim_end_matches('/').to_string();
    }
    normalized_url.to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum YtPeerKind {
    Speaker,
    #[default]
    Desktop,
}

impl YtPeerKind {
    const fn priority_rank(self) -> u8 {
        match self {
            Self::Speaker => 0,
            Self::Desktop => 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct YtLanPeer {
    pub device_id: String,
    pub device_name: String,
    pub device_kind: YtPeerKind,
    pub lan_addrs: Vec<String>,
    pub healthy: bool,
    pub egress: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct YtTransportConfig {
    pub proxy_url: Option<String>,
    pub use_lan_gateway: bool,
    pub lan_peers: Vec<YtLanPeer>,
    pub probe_timeout_ms: u64,
    pub connectivity_check_url: Option<String>,
}

impl Default for YtTransportConfig {
    fn default() -> Self {
        Self {
            proxy_url: None,
            use_lan_gateway: true,
            lan_peers: Vec::new(),
            probe_timeout_ms: DEFAULT_PROBE_TIMEOUT_MS,
            connectivity_check_url: None,
        }
    }
}

impl YtTransportConfig {
    pub fn clamped_probe_timeout(&self) -> Duration {
        let ms = self
            .probe_timeout_ms
            .clamp(MIN_PROBE_TIMEOUT_MS, MAX_PROBE_TIMEOUT_MS);
        Duration::from_millis(ms)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum YtTransportStatus {
    Socks5 {
        proxy_display: String,
    },
    HttpProxy {
        proxy_display: String,
    },
    LanGateway {
        device_id: String,
        device_name: String,
    },
    #[default]
    Direct,
    Unavailable {
        reason: String,
    },
}

impl YtTransportStatus {
    pub fn ui_label(&self) -> String {
        match self {
            Self::Socks5 { .. } => "YT: через SOCKS5".to_string(),
            Self::HttpProxy { .. } => "YT: через HTTP-прокси".to_string(),
            Self::LanGateway { device_name, .. } => {
                format!("YT: через {device_name} (LAN)")
            }
            Self::Direct => "YT: напрямую".to_string(),
            Self::Unavailable { .. } => "YT: недоступен".to_string(),
        }
    }
}

#[derive(Clone)]
pub struct SelectedLanPeer {
    pub device_id: String,
    pub device_name: String,
    pub addr: String,
    pub bearer_token: Zeroizing<String>,
}

#[derive(Clone)]
pub struct RoutedHttpRequest {
    pub http_client: Client,
    pub request_url: String,
    pub headers: Vec<(String, String)>,
    pub via_lan_gateway: bool,
    pub lan_peer_used: Option<(String, String)>,
    pub status: YtTransportStatus,
}

struct RouterState {
    config: YtTransportConfig,
    normalized_proxy: Option<String>,
    group_key: Option<[u8; 32]>,
    network_generation: u64,
    last_status: YtTransportStatus,
    proxied_client: Option<(String, Client)>,
}

pub struct YtGatewayRouter {
    state: RwLock<RouterState>,
    direct_client: Client,
    unreachable_peers: Mutex<HashMap<(String, String), Instant>>,
}

impl std::fmt::Debug for YtGatewayRouter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let st = self.state.read();
        f.debug_struct("YtGatewayRouter")
            .field("normalized_proxy", &st.normalized_proxy)
            .field("use_lan_gateway", &st.config.use_lan_gateway)
            .field("lan_peers_count", &st.config.lan_peers.len())
            .field("last_status", &st.last_status)
            .finish()
    }
}

impl YtGatewayRouter {
    pub fn new(config: YtTransportConfig) -> Result<Self> {
        let normalized_proxy = normalize_optional_proxy(config.proxy_url.as_deref())?;
        let proxied_client = match normalized_proxy.as_deref() {
            Some(url) => Some((url.to_string(), build_proxied_client(url)?)),
            None => None,
        };
        let direct_client = build_direct_client()?;
        let initial_status = status_for_proxy(normalized_proxy.as_deref());

        Ok(Self {
            state: RwLock::new(RouterState {
                config,
                normalized_proxy,
                group_key: None,
                network_generation: 0,
                last_status: initial_status,
                proxied_client,
            }),
            direct_client,
            unreachable_peers: Mutex::new(HashMap::new()),
        })
    }

    pub fn update_config(&self, config: YtTransportConfig) -> Result<()> {
        let normalized_proxy = normalize_optional_proxy(config.proxy_url.as_deref())?;
        let mut state = self.state.write();

        let peers_changed = state.config.lan_peers != config.lan_peers
            || state.config.use_lan_gateway != config.use_lan_gateway;
        let proxy_changed = state.normalized_proxy != normalized_proxy;

        if proxy_changed {
            state.proxied_client = match normalized_proxy.as_deref() {
                Some(url) => Some((url.to_string(), build_proxied_client(url)?)),
                None => None,
            };
            state.normalized_proxy = normalized_proxy;
        }
        if peers_changed {
            self.unreachable_peers.lock().clear();
        }
        state.config = config;
        refresh_status_locked(&mut state);
        Ok(())
    }

    pub fn update_lan_peers(&self, peers: Vec<YtLanPeer>) {
        let mut state = self.state.write();
        if state.config.lan_peers != peers {
            state.config.lan_peers = peers;
            self.unreachable_peers.lock().clear();
        }
        refresh_status_locked(&mut state);
    }

    pub fn set_group_key(&self, group_key: Option<[u8; 32]>) {
        let mut state = self.state.write();
        if state.group_key != group_key {
            state.group_key = group_key;
            self.unreachable_peers.lock().clear();
        }
        refresh_status_locked(&mut state);
    }

    pub fn bump_network_generation(&self) {
        let mut state = self.state.write();
        state.network_generation = state.network_generation.saturating_add(1);
        self.unreachable_peers.lock().clear();
    }

    pub fn clear_unreachable_cache(&self) {
        self.unreachable_peers.lock().clear();
    }

    pub fn unreachable_cache_len(&self) -> usize {
        let mut cache = self.unreachable_peers.lock();
        let now = Instant::now();
        cache.retain(|_, ts| now.duration_since(*ts) < UNREACHABLE_PEER_TTL);
        cache.len()
    }

    pub fn status(&self) -> YtTransportStatus {
        self.state.read().last_status.clone()
    }

    pub fn direct_client(&self) -> Client {
        self.direct_client.clone()
    }

    pub fn active_proxy_url(&self) -> Option<String> {
        self.state.read().normalized_proxy.clone()
    }

    pub async fn select_transport(&self) -> Result<(YtTransportStatus, Option<SelectedLanPeer>)> {
        let (normalized_proxy, use_lan_gateway, group_key, mut peers, probe_timeout) = {
            let state = self.state.read();
            (
                state.normalized_proxy.clone(),
                state.config.use_lan_gateway,
                state.group_key,
                state.config.lan_peers.clone(),
                state.config.clamped_probe_timeout(),
            )
        };

        // Priority 1: Local configured proxy
        if normalized_proxy.is_some() {
            let st = status_for_proxy(normalized_proxy.as_deref());
            self.state.write().last_status = st.clone();
            return Ok((st, None));
        }

        // Priority 2: Healthy Connect LAN gateway (Speaker strictly before Desktop)
        if use_lan_gateway && let Some(ref key) = group_key {
            let token = derive_yt_gateway_token(key)?;
            peers.sort_by(|a, b| {
                a.device_kind
                    .priority_rank()
                    .cmp(&b.device_kind.priority_rank())
                    .then_with(|| a.device_id.cmp(&b.device_id))
            });

            let now = Instant::now();
            {
                let mut cache = self.unreachable_peers.lock();
                cache.retain(|_, ts| now.duration_since(*ts) < UNREACHABLE_PEER_TTL);
            }

            for peer in peers.into_iter().filter(|p| p.healthy && !p.lan_addrs.is_empty()) {
                for addr in &peer.lan_addrs {
                    let key_pair = (peer.device_id.clone(), addr.clone());
                    let is_cached_unreachable = {
                        let cache = self.unreachable_peers.lock();
                        cache
                            .get(&key_pair)
                            .is_some_and(|ts| now.duration_since(*ts) < UNREACHABLE_PEER_TTL)
                    };
                    if is_cached_unreachable {
                        continue;
                    }

                    let Ok(sock_addr) = addr.parse::<SocketAddr>() else {
                        self.unreachable_peers.lock().insert(key_pair, Instant::now());
                        continue;
                    };

                    let probe = tokio::time::timeout(probe_timeout, TcpStream::connect(sock_addr)).await;
                    match probe {
                        Ok(Ok(stream)) => {
                            drop(stream);
                            let st = YtTransportStatus::LanGateway {
                                device_id: peer.device_id.clone(),
                                device_name: peer.device_name.clone(),
                            };
                            self.state.write().last_status = st.clone();
                            return Ok((
                                st,
                                Some(SelectedLanPeer {
                                    device_id: peer.device_id,
                                    device_name: peer.device_name,
                                    addr: addr.clone(),
                                    bearer_token: token,
                                }),
                            ));
                        }
                        Ok(Err(_)) | Err(_) => {
                            self.unreachable_peers.lock().insert(key_pair, Instant::now());
                        }
                    }
                }
            }
        }

        // Priority 3: Direct
        let st = YtTransportStatus::Direct;
        self.state.write().last_status = st.clone();
        Ok((st, None))
    }

    pub async fn route_request(
        &self,
        target_url: &str,
        headers: &[(String, String)],
    ) -> Result<RoutedHttpRequest> {
        let (status, lan_peer) = self.select_transport().await?;
        self.build_routed_request(status, lan_peer, target_url, headers)
    }

    fn build_routed_request(
        &self,
        status: YtTransportStatus,
        lan_peer: Option<SelectedLanPeer>,
        target_url: &str,
        headers: &[(String, String)],
    ) -> Result<RoutedHttpRequest> {
        if let Some(peer) = lan_peer {
            let encoded_target: String =
                url::form_urlencoded::byte_serialize(target_url.as_bytes()).collect();
            let gateway_url = format!("http://{}/yt/proxy?url={encoded_target}", peer.addr);

            let mut out_headers: Vec<(String, String)> = Vec::with_capacity(4);
            out_headers.push((
                "Authorization".to_string(),
                format!("Bearer {}", peer.bearer_token.as_str()),
            ));

            let mut yt_bundle: Vec<(&str, &str)> = Vec::new();
            for (k, v) in headers {
                let lower = k.to_ascii_lowercase();
                if matches!(
                    lower.as_str(),
                    "range" | "user-agent" | "content-type" | "accept" | "accept-language"
                ) {
                    out_headers.push((k.clone(), v.clone()));
                } else {
                    yt_bundle.push((k.as_str(), v.as_str()));
                }
            }
            if !yt_bundle.is_empty()
                && let Ok(json_bundle) = serde_json::to_string(&yt_bundle)
            {
                out_headers.push((YT_GATEWAY_HEADERS_HEADER.to_string(), json_bundle));
            }

            return Ok(RoutedHttpRequest {
                http_client: self.direct_client.clone(),
                request_url: gateway_url,
                headers: out_headers,
                via_lan_gateway: true,
                lan_peer_used: Some((peer.device_id, peer.addr)),
                status,
            });
        }

        let client = {
            let state = self.state.read();
            if let Some((_, ref proxied)) = state.proxied_client {
                proxied.clone()
            } else {
                self.direct_client.clone()
            }
        };

        Ok(RoutedHttpRequest {
            http_client: client,
            request_url: target_url.to_string(),
            headers: headers.to_vec(),
            via_lan_gateway: false,
            lan_peer_used: None,
            status,
        })
    }

    /// Execute an HTTP request routed through `(1) local proxy -> (2) Connect LAN gateway -> (3) direct`,
    /// automatically marking a failed LAN gateway peer unreachable and failing over across remaining
    /// LAN peers and finally to `Direct`.
    pub async fn send_routed(
        &self,
        method: Method,
        target_url: &str,
        headers: &[(String, String)],
        body: Option<Bytes>,
    ) -> Result<Response> {
        let max_attempts = {
            let state = self.state.read();
            let addr_count: usize = state.config.lan_peers.iter().map(|p| p.lan_addrs.len()).sum();
            addr_count.saturating_add(4).max(8)
        };
        let mut last_err: Option<YtMusicError> = None;

        for _attempt in 0..max_attempts {
            let routed = self.route_request(target_url, headers).await?;
            let mut rb = routed
                .http_client
                .request(method.clone(), &routed.request_url);
            for (k, v) in &routed.headers {
                rb = rb.header(k, v);
            }
            if let Some(ref b) = body {
                rb = rb.body(b.clone());
            }

            match rb.send().await {
                Ok(resp) => {
                    if routed.via_lan_gateway
                        && (resp.status() == reqwest::StatusCode::UNAUTHORIZED
                            || resp.status().is_server_error())
                        && let Some((dev_id, addr)) = routed.lan_peer_used
                    {
                        self.unreachable_peers
                            .lock()
                            .insert((dev_id, addr), Instant::now());
                        last_err = Some(YtMusicError::TransportUnavailable(format!(
                            "LAN gateway returned HTTP {}",
                            resp.status().as_u16()
                        )));
                        continue;
                    }
                    return Ok(resp);
                }
                Err(err) => {
                    if routed.via_lan_gateway
                        && let Some((dev_id, addr)) = routed.lan_peer_used
                    {
                        self.unreachable_peers
                            .lock()
                            .insert((dev_id, addr), Instant::now());
                        last_err = Some(YtMusicError::Http(err));
                        continue;
                    }
                    return Err(YtMusicError::Http(err));
                }
            }
        }

        Err(last_err.unwrap_or_else(|| {
            YtMusicError::TransportUnavailable("all YT transports failed".to_string())
        }))
    }

    pub async fn fetch_bytes_routed(
        &self,
        target_url: &str,
        headers: &[(String, String)],
    ) -> Result<Bytes> {
        let resp = self
            .send_routed(Method::GET, target_url, headers, None)
            .await?;
        let status = resp.status();
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(YtMusicError::RateLimited("HTTP 429".to_string()));
        }
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err(YtMusicError::NotFound(target_url.to_string()));
        }
        if !status.is_success() {
            return Err(YtMusicError::TransportUnavailable(format!(
                "HTTP {}",
                status.as_u16()
            )));
        }
        Ok(resp.bytes().await?)
    }

    /// Actively check YouTube Music reachability (failing over unhealthy LAN peers to remaining peers
    /// or `Direct`) and update the live `YtTransportStatus`.
    pub async fn check_connectivity(&self) -> YtTransportStatus {
        let (check_url, max_attempts) = {
            let state = self.state.read();
            let url = state
                .config
                .connectivity_check_url
                .clone()
                .unwrap_or_else(|| DEFAULT_CONNECTIVITY_CHECK_URL.to_string());
            let addr_count: usize = state.config.lan_peers.iter().map(|p| p.lan_addrs.len()).sum();
            (url, addr_count.saturating_add(4).max(8))
        };

        let mut last_reason = "all YT transports failed".to_string();

        for _attempt in 0..max_attempts {
            let routed = match self.route_request(&check_url, &[]).await {
                Ok(r) => r,
                Err(e) => {
                    last_reason = e.to_string();
                    break;
                }
            };

            let mut rb = routed
                .http_client
                .get(&routed.request_url)
                .timeout(Duration::from_secs(6));
            for (k, v) in &routed.headers {
                rb = rb.header(k, v);
            }

            match rb.send().await {
                Ok(resp) => {
                    let code = resp.status().as_u16();
                    let gateway_failed = routed.via_lan_gateway
                        && (resp.status() == reqwest::StatusCode::UNAUTHORIZED
                            || resp.status().is_server_error());
                    if gateway_failed {
                        if let Some((dev_id, addr)) = routed.lan_peer_used {
                            self.unreachable_peers
                                .lock()
                                .insert((dev_id, addr), Instant::now());
                        }
                        last_reason = format!("LAN gateway HTTP {code}");
                        continue;
                    }
                    if code < 500 {
                        self.state.write().last_status = routed.status.clone();
                        return routed.status;
                    }
                    last_reason = format!("HTTP {code}");
                    break;
                }
                Err(e) => {
                    if routed.via_lan_gateway
                        && let Some((dev_id, addr)) = routed.lan_peer_used
                    {
                        self.unreachable_peers
                            .lock()
                            .insert((dev_id, addr), Instant::now());
                        last_reason = e.to_string();
                        continue;
                    }
                    last_reason = e.to_string();
                    break;
                }
            }
        }

        let st = YtTransportStatus::Unavailable {
            reason: last_reason,
        };
        self.state.write().last_status = st.clone();
        st
    }
}

pub fn make_arc_router(config: YtTransportConfig) -> Result<Arc<YtGatewayRouter>> {
    Ok(Arc::new(YtGatewayRouter::new(config)?))
}

fn normalize_optional_proxy(raw: Option<&str>) -> Result<Option<String>> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => Ok(Some(normalize_yt_proxy_url(s)?)),
        None => Ok(None),
    }
}

fn refresh_status_locked(state: &mut RouterState) {
    if state.normalized_proxy.is_some() {
        state.last_status = status_for_proxy(state.normalized_proxy.as_deref());
        return;
    }
    if state.config.use_lan_gateway && state.group_key.is_some() {
        if let YtTransportStatus::LanGateway { ref device_id, .. } = state.last_status
            && let Some(peer) = state
                .config
                .lan_peers
                .iter()
                .find(|p| p.device_id == *device_id && p.healthy && !p.lan_addrs.is_empty())
        {
            state.last_status = YtTransportStatus::LanGateway {
                device_id: peer.device_id.clone(),
                device_name: peer.device_name.clone(),
            };
            return;
        }
        state.last_status = YtTransportStatus::Direct;
        return;
    }
    state.last_status = YtTransportStatus::Direct;
}

fn status_for_proxy(normalized_proxy: Option<&str>) -> YtTransportStatus {
    match normalized_proxy {
        Some(url) if url.starts_with("socks5") => YtTransportStatus::Socks5 {
            proxy_display: mask_proxy_display(url),
        },
        Some(url) => YtTransportStatus::HttpProxy {
            proxy_display: mask_proxy_display(url),
        },
        None => YtTransportStatus::Direct,
    }
}

fn build_direct_client() -> Result<Client> {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    Ok(Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(12))
        .read_timeout(Duration::from_secs(30))
        .timeout(Duration::from_secs(45))
        .tcp_keepalive(Duration::from_secs(20))
        .pool_max_idle_per_host(8)
        .build()?)
}

fn build_proxied_client(normalized_proxy: &str) -> Result<Client> {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let proxy = reqwest::Proxy::all(normalized_proxy)
        .map_err(|e| YtMusicError::InvalidProxyUrl(e.to_string()))?;
    Ok(Client::builder()
        .proxy(proxy)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
        .timeout(Duration::from_secs(45))
        .tcp_keepalive(Duration::from_secs(20))
        .pool_max_idle_per_host(8)
        .build()?)
}
