use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures_util::stream::{FuturesUnordered, StreamExt};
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
const YT_GATEWAY_ERROR_HEADER: &str = "x-noctune-gateway-error";

/// Normalize and validate a YouTube proxy URL.
///
/// - Automatically upgrades `socks5://` to `socks5h://` so DNS resolution stays remote.
/// - Accepts `socks5h://`, `http://`, `https://`, or bare `host:port` / `user:pass@host:port`
///   (defaulting bare endpoints to `socks5h://`).
/// - Rejects whitespace, control characters, missing host, port 0, missing port for SOCKS5,
///   and unsupported schemes.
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

    if parsed.port() == Some(0) {
        return Err(YtMusicError::InvalidProxyUrl(
            "proxy URL port must be non-zero".to_string(),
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
        if proxy_changed || peers_changed {
            state.network_generation = state.network_generation.saturating_add(1);
        }
        if peers_changed {
            self.unreachable_peers.lock().clear();
        }
        state.config = config;
        if proxy_changed || peers_changed {
            refresh_status_locked(&mut state);
        }
        Ok(())
    }

    pub fn update_lan_peers(&self, peers: Vec<YtLanPeer>) {
        let mut state = self.state.write();
        if state.config.lan_peers != peers {
            state.config.lan_peers = peers;
            state.network_generation = state.network_generation.saturating_add(1);
            self.unreachable_peers.lock().clear();
            refresh_status_locked(&mut state);
        }
    }

    pub fn set_group_key(&self, group_key: Option<[u8; 32]>) {
        let mut state = self.state.write();
        if state.group_key != group_key {
            state.group_key = group_key;
            state.network_generation = state.network_generation.saturating_add(1);
            self.unreachable_peers.lock().clear();
            refresh_status_locked(&mut state);
        }
    }

    pub fn bump_network_generation(&self) {
        let mut state = self.state.write();
        state.network_generation = state.network_generation.saturating_add(1);
        self.unreachable_peers.lock().clear();
    }

    pub fn clear_unreachable_cache(&self) {
        let mut state = self.state.write();
        state.network_generation = state.network_generation.saturating_add(1);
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

    fn mark_peer_unreachable(&self, expected_gen: u64, dev_id: String, addr: String) {
        let state = self.state.read();
        if state.network_generation == expected_gen {
            self.unreachable_peers
                .lock()
                .insert((dev_id, addr), Instant::now());
        }
    }

    fn mark_peers_unreachable(&self, expected_gen: u64, peers: Vec<(String, String)>) {
        if peers.is_empty() {
            return;
        }
        let state = self.state.read();
        if state.network_generation == expected_gen {
            let now = Instant::now();
            let mut cache = self.unreachable_peers.lock();
            for pair in peers {
                cache.insert(pair, now);
            }
        }
    }

    fn update_status_if_gen_matches(
        &self,
        expected_gen: u64,
        new_status: &YtTransportStatus,
        preserve_unavailable: bool,
    ) {
        let should_write = {
            let state = self.state.read();
            if state.network_generation != expected_gen {
                return;
            }
            if preserve_unavailable
                && matches!(state.last_status, YtTransportStatus::Unavailable { .. })
            {
                false
            } else {
                state.last_status != *new_status
            }
        };
        if should_write {
            let mut state = self.state.write();
            if state.network_generation == expected_gen
                && !(preserve_unavailable
                    && matches!(state.last_status, YtTransportStatus::Unavailable { .. }))
                && state.last_status != *new_status
            {
                state.last_status = new_status.clone();
            }
        }
    }

    pub async fn select_transport(&self) -> Result<(YtTransportStatus, Option<SelectedLanPeer>)> {
        let (status, lan_peer, _client, _gen) = self.select_transport_with_client().await?;
        Ok((status, lan_peer))
    }

    async fn select_transport_with_client(
        &self,
    ) -> Result<(YtTransportStatus, Option<SelectedLanPeer>, Client, u64)> {
        let (
            network_generation,
            normalized_proxy,
            proxied_client,
            use_lan_gateway,
            group_key,
            mut peers,
            probe_timeout,
        ) = {
            let state = self.state.read();
            (
                state.network_generation,
                state.normalized_proxy.clone(),
                state.proxied_client.as_ref().map(|(_, c)| c.clone()),
                state.config.use_lan_gateway,
                state.group_key,
                state.config.lan_peers.clone(),
                state.config.clamped_probe_timeout(),
            )
        };

        // Priority 1: Local configured proxy
        if normalized_proxy.is_some() {
            let st = status_for_proxy(normalized_proxy.as_deref());
            let Some(client) = proxied_client else {
                return Err(YtMusicError::TransportUnavailable(
                    "configured proxy client unavailable".to_string(),
                ));
            };
            self.update_status_if_gen_matches(network_generation, &st, true);
            return Ok((st, None, client, network_generation));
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

            struct ProbeCandidate {
                device_id: String,
                device_name: String,
                addr: String,
                sock_addr: SocketAddr,
            }

            let now = Instant::now();
            let mut candidates: Vec<ProbeCandidate> = Vec::new();
            let mut failed_peers: Vec<(String, String)> = Vec::new();
            {
                let mut cache = self.unreachable_peers.lock();
                cache.retain(|_, ts| now.duration_since(*ts) < UNREACHABLE_PEER_TTL);

                for peer in peers
                    .into_iter()
                    .filter(|p| p.healthy && !p.lan_addrs.is_empty())
                {
                    for addr in peer.lan_addrs {
                        let key_pair = (peer.device_id.clone(), addr.clone());
                        if cache.contains_key(&key_pair) {
                            continue;
                        }
                        let Ok(sock_addr) = addr.parse::<SocketAddr>() else {
                            failed_peers.push(key_pair);
                            continue;
                        };
                        if sock_addr.port() == 0
                            || matches!(sock_addr, SocketAddr::V6(v6) if v6.scope_id() != 0)
                        {
                            failed_peers.push(key_pair);
                            continue;
                        }
                        candidates.push(ProbeCandidate {
                            device_id: peer.device_id.clone(),
                            device_name: peer.device_name.clone(),
                            addr,
                            sock_addr,
                        });
                    }
                }
            }

            let mut best_idx: Option<usize> = None;
            if !candidates.is_empty() {
                let mut probes = FuturesUnordered::new();
                for (idx, cand) in candidates.iter().enumerate() {
                    let sock_addr = cand.sock_addr;
                    probes.push(async move {
                        let ok = matches!(
                            tokio::time::timeout(probe_timeout, TcpStream::connect(sock_addr)).await,
                            Ok(Ok(_stream))
                        );
                        (idx, ok)
                    });
                }

                let mut done = vec![false; candidates.len()];
                while let Some((idx, ok)) = probes.next().await {
                    if let Some(slot) = done.get_mut(idx) {
                        *slot = true;
                    }
                    if ok {
                        best_idx = Some(best_idx.map_or(idx, |b| b.min(idx)));
                    } else if let Some(cand) = candidates.get(idx) {
                        failed_peers.push((cand.device_id.clone(), cand.addr.clone()));
                    }
                    if let Some(best) = best_idx
                        && done.iter().take(best).all(|&d| d)
                    {
                        break;
                    }
                }
            }

            self.mark_peers_unreachable(network_generation, failed_peers);

            if let Some(best) = best_idx
                && let Some(winner) = candidates.get(best)
            {
                let st = YtTransportStatus::LanGateway {
                    device_id: winner.device_id.clone(),
                    device_name: winner.device_name.clone(),
                };
                self.update_status_if_gen_matches(network_generation, &st, true);
                return Ok((
                    st,
                    Some(SelectedLanPeer {
                        device_id: winner.device_id.clone(),
                        device_name: winner.device_name.clone(),
                        addr: winner.addr.clone(),
                        bearer_token: token,
                    }),
                    self.direct_client.clone(),
                    network_generation,
                ));
            }
        }

        // Priority 3: Direct
        let st = YtTransportStatus::Direct;
        self.update_status_if_gen_matches(network_generation, &st, true);
        Ok((st, None, self.direct_client.clone(), network_generation))
    }

    pub async fn route_request(
        &self,
        target_url: &str,
        headers: &[(String, String)],
    ) -> Result<RoutedHttpRequest> {
        let (routed, _gen) = self.route_request_with_gen(target_url, headers).await?;
        Ok(routed)
    }

    async fn route_request_with_gen(
        &self,
        target_url: &str,
        headers: &[(String, String)],
    ) -> Result<(RoutedHttpRequest, u64)> {
        let (status, lan_peer, client, network_generation) =
            self.select_transport_with_client().await?;
        let routed = self.build_routed_request(status, lan_peer, client, target_url, headers)?;
        Ok((routed, network_generation))
    }

    fn build_routed_request(
        &self,
        status: YtTransportStatus,
        lan_peer: Option<SelectedLanPeer>,
        http_client: Client,
        target_url: &str,
        headers: &[(String, String)],
    ) -> Result<RoutedHttpRequest> {
        if let Some(peer) = lan_peer {
            let encoded_target: String =
                url::form_urlencoded::byte_serialize(target_url.as_bytes()).collect();
            let gateway_url = format!("http://{}/yt/proxy?url={encoded_target}", peer.addr);
            if let Err(err) = Url::parse(&gateway_url) {
                return Err(YtMusicError::TransportUnavailable(format!(
                    "invalid LAN gateway URL for '{}': {err}",
                    peer.addr
                )));
            }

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
                http_client,
                request_url: gateway_url,
                headers: out_headers,
                via_lan_gateway: true,
                lan_peer_used: Some((peer.device_id, peer.addr)),
                status,
            });
        }

        Ok(RoutedHttpRequest {
            http_client,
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
            let (routed, req_gen) = self.route_request_with_gen(target_url, headers).await?;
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
                        && is_gateway_error_response(&resp)
                        && let Some((dev_id, addr)) = routed.lan_peer_used
                    {
                        self.mark_peer_unreachable(req_gen, dev_id, addr);
                        last_err = Some(YtMusicError::TransportUnavailable(format!(
                            "LAN gateway returned HTTP {}",
                            resp.status().as_u16()
                        )));
                        continue;
                    }
                    if resp.status().as_u16() < 500 {
                        self.update_status_if_gen_matches(req_gen, &routed.status, false);
                    }
                    return Ok(resp);
                }
                Err(err) => {
                    if routed.via_lan_gateway
                        && let Some((dev_id, addr)) = routed.lan_peer_used
                    {
                        self.mark_peer_unreachable(req_gen, dev_id, addr);
                        last_err = Some(YtMusicError::Http(err));
                        continue;
                    }
                    if err.is_connect() || err.is_timeout() {
                        self.update_status_if_gen_matches(
                            req_gen,
                            &YtTransportStatus::Unavailable {
                                reason: err.to_string(),
                            },
                            false,
                        );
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
        let mut last_gen: Option<u64> = None;

        for _attempt in 0..max_attempts {
            let (routed, req_gen) = match self.route_request_with_gen(&check_url, &[]).await {
                Ok(r) => r,
                Err(e) => {
                    last_reason = e.to_string();
                    break;
                }
            };
            last_gen = Some(req_gen);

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
                    let gateway_failed =
                        routed.via_lan_gateway && is_gateway_error_response(&resp);
                    if gateway_failed {
                        if let Some((dev_id, addr)) = routed.lan_peer_used {
                            self.mark_peer_unreachable(req_gen, dev_id, addr);
                        }
                        last_reason = format!("LAN gateway HTTP {code}");
                        continue;
                    }
                    if code < 500 {
                        self.update_status_if_gen_matches(req_gen, &routed.status, false);
                        return routed.status;
                    }
                    last_reason = format!("HTTP {code}");
                    break;
                }
                Err(e) => {
                    if routed.via_lan_gateway
                        && let Some((dev_id, addr)) = routed.lan_peer_used
                    {
                        self.mark_peer_unreachable(req_gen, dev_id, addr);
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
        if let Some(g) = last_gen {
            self.update_status_if_gen_matches(g, &st, false);
        } else {
            self.state.write().last_status = st.clone();
        }
        st
    }
}

pub fn make_arc_router(config: YtTransportConfig) -> Result<Arc<YtGatewayRouter>> {
    Ok(Arc::new(YtGatewayRouter::new(config)?))
}

fn is_gateway_error_response(resp: &Response) -> bool {
    if let Some(val) = resp.headers().get(YT_GATEWAY_ERROR_HEADER) {
        return val
            .to_str()
            .map(|s| !matches!(s.trim().to_ascii_lowercase().as_str(), "0" | "false"))
            .unwrap_or(true);
    }
    let status = resp.status();
    if status == reqwest::StatusCode::BAD_GATEWAY {
        return true;
    }
    if status == reqwest::StatusCode::UNAUTHORIZED {
        // Upstream YouTube Music 401 responses carry JSON/HTML content types;
        // gateway auth rejections are plain text (or untyped in tests) until
        // YtLanGatewayServer emits X-Noctune-Gateway-Error.
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        return !content_type.contains("application/json")
            && !content_type.contains("text/html");
    }
    false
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
