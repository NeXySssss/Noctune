use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::str::FromStr;

use hmac::{Hmac, KeyInit, Mac};
use http::{HeaderMap, HeaderName, HeaderValue};
use sha2::Sha256;
use subtle::ConstantTimeEq;
use url::Url;
use zeroize::Zeroizing;

use crate::error::{Result, YtMusicError};

pub const YT_GATEWAY_DEFAULT_PORT: u16 = 47480;
pub const YT_GATEWAY_HEADERS_HEADER: &str = "x-noctune-yt-headers";

const HKDF_SALT: &[u8] = b"noctune-connect:v2:yt-lan-gateway";
const HKDF_INFO: &[u8] = b"noctune-ytmusic:lan-gateway:v1";

type HmacSha256 = Hmac<Sha256>;

/// Derive the 64-char lowercase hex Bearer token for `YtLanGatewayServer` using RFC 5869 HKDF-SHA256
/// from a Connect v2 room `GroupKey`.
pub fn derive_yt_gateway_token(group_key: &[u8; 32]) -> Result<Zeroizing<String>> {
    let mut extractor = HmacSha256::new_from_slice(HKDF_SALT)
        .map_err(|_| YtMusicError::Unauthorized("HKDF extract init failed".to_string()))?;
    extractor.update(group_key);
    let prk = Zeroizing::new(<[u8; 32]>::from(extractor.finalize().into_bytes()));

    let mut expander = HmacSha256::new_from_slice(prk.as_slice())
        .map_err(|_| YtMusicError::Unauthorized("HKDF expand init failed".to_string()))?;
    expander.update(HKDF_INFO);
    expander.update(&[1u8]);
    let okm = Zeroizing::new(<[u8; 32]>::from(expander.finalize().into_bytes()));

    Ok(Zeroizing::new(hex::encode(okm.as_slice())))
}

/// Constant-time verification of `Authorization: Bearer <token>`.
pub fn verify_gateway_bearer(auth_header: Option<&str>, expected_token: &str) -> bool {
    let Some(raw) = auth_header else {
        return false;
    };
    let trimmed = raw.trim();
    let Some((scheme, token)) = trimmed.split_once(' ') else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("bearer") {
        return false;
    }
    let provided = token.trim();
    if provided.len() != expected_token.len() || provided.is_empty() {
        return false;
    }
    bool::from(provided.as_bytes().ct_eq(expected_token.as_bytes()))
}

/// Strict YouTube-only host allowlist:
/// - `music.youtube.com`
/// - `www.youtube.com`
/// - `youtubei.googleapis.com`
/// - `*.googlevideo.com` (and `googlevideo.com`)
/// - `*.ytimg.com` (and `ytimg.com`)
/// - `lh3.googleusercontent.com`
/// - `*.ggpht.com` (and `ggpht.com`)
///
/// Rejects IP literals, whitespace, empty hosts, and non-matching domains.
pub fn is_allowed_yt_host(host: &str) -> bool {
    let h = host.trim();
    if h.is_empty()
        || h.starts_with('[')
        || h.ends_with(']')
        || h.contains(char::is_whitespace)
        || h.contains('@')
        || h.contains(':')
        || h.ends_with('.')
    {
        return false;
    }
    if IpAddr::from_str(h).is_ok() {
        return false;
    }
    let lower = h.to_ascii_lowercase();
    lower == "music.youtube.com"
        || lower == "www.youtube.com"
        || lower == "youtubei.googleapis.com"
        || lower == "lh3.googleusercontent.com"
        || lower == "googlevideo.com"
        || lower.ends_with(".googlevideo.com")
        || lower == "ytimg.com"
        || lower.ends_with(".ytimg.com")
        || lower == "ggpht.com"
        || lower.ends_with(".ggpht.com")
}

/// Validate a target URL for the LAN gateway:
/// must be `https://`, no userinfo, default/443 port, and host on `is_allowed_yt_host`.
pub fn validate_yt_upstream_url(raw_url: &str) -> Result<Url> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty()
        || trimmed
            .bytes()
            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
    {
        return Err(YtMusicError::ForbiddenHost(
            "empty or whitespace/control chars in target URL".to_string(),
        ));
    }

    let parsed = Url::parse(trimmed)
        .map_err(|e| YtMusicError::ForbiddenHost(format!("invalid URL: {e}")))?;

    if !parsed.scheme().eq_ignore_ascii_case("https") {
        return Err(YtMusicError::ForbiddenHost(format!(
            "unsupported scheme: {}",
            parsed.scheme()
        )));
    }

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(YtMusicError::ForbiddenHost(
            "userinfo not allowed in gateway target URL".to_string(),
        ));
    }

    if let Some(port) = parsed.port()
        && port != 443
    {
        return Err(YtMusicError::ForbiddenHost(format!(
            "non-443 port {port} forbidden"
        )));
    }

    let Some(host) = parsed.host_str() else {
        return Err(YtMusicError::ForbiddenHost("missing host".to_string()));
    };

    if !is_allowed_yt_host(host) {
        return Err(YtMusicError::ForbiddenHost(host.to_string()));
    }

    Ok(parsed)
}

fn has_unsafe_header_chars(s: &str) -> bool {
    s.bytes()
        .any(|b| b == b'\r' || b == b'\n' || b == 0 || (b < 0x20 && b != b'\t') || b == 0x7f)
}

fn is_hop_by_hop_or_forbidden_header(lower_name: &str) -> bool {
    matches!(
        lower_name,
        "host"
            | "connection"
            | "transfer-encoding"
            | "keep-alive"
            | "proxy-authorization"
            | "proxy-authenticate"
            | "proxy-connection"
            | "te"
            | "trailer"
            | "upgrade"
            | "content-length"
            | "x-noctune-yt-headers"
    )
}

fn is_allowed_upstream_header(lower_name: &str, from_yt_bundle: bool) -> bool {
    if is_hop_by_hop_or_forbidden_header(lower_name) {
        return false;
    }
    match lower_name {
        "range" | "user-agent" | "content-type" | "accept" | "accept-language" => true,
        "cookie"
        | "authorization"
        | "x-origin"
        | "x-goog-visitor-id"
        | "x-goog-authuser"
        | "x-youtube-client-name"
        | "x-youtube-client-version"
        | "origin"
        | "referer" => from_yt_bundle,
        _ => false,
    }
}

/// Build sanitized upstream headers from direct request headers + JSON-encoded `X-Noctune-Yt-Headers`.
/// Strictly strips the gateway's outer `Authorization` header so the HKDF Bearer token NEVER leaks
/// to YouTube/Google upstream.
pub fn sanitize_upstream_headers(incoming_headers: &HeaderMap) -> HeaderMap {
    let mut out = HeaderMap::new();

    // 1. Copy only safe non-auth direct headers (`Range`, `User-Agent`, `Content-Type`, `Accept`, `Accept-Language`).
    for (name, value) in incoming_headers {
        let lower = name.as_str().to_ascii_lowercase();
        if !is_allowed_upstream_header(&lower, false) {
            continue;
        }
        let Ok(val_str) = value.to_str() else {
            continue;
        };
        if has_unsafe_header_chars(&lower) || has_unsafe_header_chars(val_str) {
            continue;
        }
        if let (Ok(hn), Ok(hv)) = (
            HeaderName::from_bytes(lower.as_bytes()),
            HeaderValue::from_str(val_str),
        ) {
            out.insert(hn, hv);
        }
    }

    // 2. Decode explicit YouTube upstream headers from `X-Noctune-Yt-Headers`.
    if let Some(raw_bundle) = incoming_headers
        .get(YT_GATEWAY_HEADERS_HEADER)
        .and_then(|v| v.to_str().ok())
        && !has_unsafe_header_chars(raw_bundle)
        && let Ok(parsed) = serde_json::from_str::<serde_json::Value>(raw_bundle)
    {
        let pairs: Vec<(String, String)> = match parsed {
            serde_json::Value::Object(map) => map
                .into_iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_string())))
                .collect(),
            serde_json::Value::Array(arr) => arr
                .into_iter()
                .filter_map(|item| {
                    let pair = item.as_array()?;
                    if pair.len() != 2 {
                        return None;
                    }
                    Some((
                        pair[0].as_str()?.to_string(),
                        pair[1].as_str()?.to_string(),
                    ))
                })
                .collect(),
            _ => Vec::new(),
        };

        for (k, v) in pairs {
            let lower = k.trim().to_ascii_lowercase();
            if lower.is_empty()
                || !is_allowed_upstream_header(&lower, true)
                || has_unsafe_header_chars(&lower)
                || has_unsafe_header_chars(&v)
            {
                continue;
            }
            if let (Ok(hn), Ok(hv)) = (
                HeaderName::from_bytes(lower.as_bytes()),
                HeaderValue::from_str(&v),
            ) {
                out.insert(hn, hv);
            }
        }
    }

    out
}

/// Discover non-loopback local IPv4 addresses formatted as `ip:port` for Connect `DevicePresence`.
pub fn get_lan_addrs(port: u16) -> Vec<String> {
    let mut ips: HashSet<Ipv4Addr> = HashSet::new();

    for probe in [
        "192.168.1.1:80",
        "10.0.0.1:80",
        "172.16.0.1:80",
        "8.8.8.8:80",
    ] {
        if let Ok(sock) = UdpSocket::bind("0.0.0.0:0")
            && sock.connect(probe).is_ok()
            && let Ok(local) = sock.local_addr()
            && let IpAddr::V4(v4) = local.ip()
            && !v4.is_loopback()
            && !v4.is_unspecified()
            && !v4.is_link_local()
            && !v4.is_multicast()
        {
            ips.insert(v4);
        }
    }

    #[cfg(target_os = "linux")]
    if let Ok(trie) = std::fs::read_to_string("/proc/net/fib_trie") {
        let mut prev_ip: Option<Ipv4Addr> = None;
        for line in trie.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("|-- ")
                && let Ok(ip) = Ipv4Addr::from_str(rest.trim())
            {
                prev_ip = Some(ip);
            } else if trimmed.contains("/32 host LOCAL")
                && let Some(ip) = prev_ip.take()
                && !ip.is_loopback()
                && !ip.is_unspecified()
                && !ip.is_link_local()
                && !ip.is_multicast()
            {
                ips.insert(ip);
            }
        }
    }

    let mut out: Vec<String> = ips.into_iter().map(|ip| format!("{ip}:{port}")).collect();
    out.sort();
    out
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod server_impl {
    use std::convert::Infallible;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use std::sync::Arc;
    use std::time::Duration;

    use bytes::Bytes;
    use futures_util::TryStreamExt;
    use http::{Method, Request, Response, StatusCode};
    use http_body_util::combinators::UnsyncBoxBody;
    use http_body_util::{BodyExt, Full, Limited, StreamBody};
    use hyper::body::{Frame, Incoming};
    use hyper::service::service_fn;
    use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
    use hyper_util::server::conn::auto;
    use parking_lot::RwLock;
    use tokio::net::TcpListener;
    use tokio::sync::{Semaphore, watch};
    use tokio::task::JoinSet;

    use super::*;
    use crate::transport::normalize_yt_proxy_url;

    const MAX_GATEWAY_CONNECTIONS: usize = 64;
    const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(10);
    const MAX_POST_BODY_BYTES: usize = 4 * 1024 * 1024;
    const POST_BODY_READ_TIMEOUT: Duration = Duration::from_secs(15);
    const UPSTREAM_RESPONSE_TIMEOUT: Duration = Duration::from_secs(30);
    const CONN_SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

    type BoxRespBody = UnsyncBoxBody<Bytes, std::io::Error>;

    #[derive(Clone)]
    pub struct YtLanGatewayConfig {
        pub listen_port: u16,
        pub bind_ip: IpAddr,
        pub group_key: [u8; 32],
        pub egress_proxy_url: Option<String>,
        /// Test-only hook: after strict `validate_yt_upstream_url` passes on the incoming `?url=`,
        /// redirects the outbound TCP/HTTP connection to this base URL (e.g. `http://127.0.0.1:<port>`).
        /// Always `None` in production.
        #[doc(hidden)]
        pub upstream_override_for_tests: Option<String>,
    }

    impl std::fmt::Debug for YtLanGatewayConfig {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("YtLanGatewayConfig")
                .field("listen_port", &self.listen_port)
                .field("bind_ip", &self.bind_ip)
                .field("egress_proxy_url", &self.egress_proxy_url)
                .finish_non_exhaustive()
        }
    }

    impl YtLanGatewayConfig {
        pub fn new(listen_port: u16, group_key: [u8; 32]) -> Self {
            Self {
                listen_port,
                bind_ip: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
                group_key,
                egress_proxy_url: None,
                upstream_override_for_tests: None,
            }
        }
    }

    struct GatewayState {
        expected_token: RwLock<Zeroizing<String>>,
        egress_client: reqwest::Client,
        egress_description: String,
        upstream_override_for_tests: Option<String>,
    }

    pub struct YtLanGatewayServer {
        bound_addr: SocketAddr,
        state: Arc<GatewayState>,
        shutdown_tx: watch::Sender<bool>,
        join_handle: Option<tokio::task::JoinHandle<()>>,
    }

    impl std::fmt::Debug for YtLanGatewayServer {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("YtLanGatewayServer")
                .field("bound_addr", &self.bound_addr)
                .finish_non_exhaustive()
        }
    }

    impl YtLanGatewayServer {
        pub async fn start(config: YtLanGatewayConfig) -> Result<Self> {
            let token = derive_yt_gateway_token(&config.group_key)?;
            let (egress_client, egress_description) =
                build_egress_client(config.egress_proxy_url.as_deref())?;

            let bind_addr = SocketAddr::new(config.bind_ip, config.listen_port);
            let listener = TcpListener::bind(bind_addr).await?;
            let bound_addr = listener.local_addr()?;

            let state = Arc::new(GatewayState {
                expected_token: RwLock::new(token),
                egress_client,
                egress_description,
                upstream_override_for_tests: config.upstream_override_for_tests,
            });

            let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
            let accept_state = Arc::clone(&state);

            let join_handle = tokio::spawn(async move {
                let mut server = auto::Builder::new(TokioExecutor::new());
                server
                    .http1()
                    .timer(TokioTimer::new())
                    .header_read_timeout(HEADER_READ_TIMEOUT);
                let conn_semaphore = Arc::new(Semaphore::new(MAX_GATEWAY_CONNECTIONS));
                let mut conn_tasks = JoinSet::new();
                loop {
                    while conn_tasks.try_join_next().is_some() {}
                    tokio::select! {
                        biased;
                        res = shutdown_rx.changed() => {
                            if res.is_err() || *shutdown_rx.borrow() {
                                break;
                            }
                        }
                        Some(_) = conn_tasks.join_next(), if !conn_tasks.is_empty() => {}
                        accepted = listener.accept() => {
                            let Ok((stream, _peer)) = accepted else {
                                tokio::time::sleep(Duration::from_millis(50)).await;
                                continue;
                            };
                            let Ok(permit) = Arc::clone(&conn_semaphore).try_acquire_owned() else {
                                tracing::warn!(
                                    "YT LAN gateway reached max concurrent connections ({MAX_GATEWAY_CONNECTIONS}); dropping connection"
                                );
                                drop(stream);
                                continue;
                            };
                            let conn_state = Arc::clone(&accept_state);
                            let io = TokioIo::new(stream);
                            let svc = service_fn(move |req| {
                                let req_state = Arc::clone(&conn_state);
                                async move { Ok::<_, Infallible>(handle_request(req_state, req).await) }
                            });
                            let conn = server.serve_connection(io, svc).into_owned();
                            let mut conn_shutdown = shutdown_rx.clone();
                            conn_tasks.spawn(async move {
                                let _permit = permit;
                                tokio::pin!(conn);
                                tokio::select! {
                                    res = &mut conn => {
                                        if let Err(err) = res {
                                            tracing::debug!("YT LAN gateway connection ended: {err}");
                                        }
                                    }
                                    _ = conn_shutdown.changed() => {
                                        conn.as_mut().graceful_shutdown();
                                        let _ = tokio::time::timeout(
                                            CONN_SHUTDOWN_GRACE,
                                            &mut conn,
                                        )
                                        .await;
                                    }
                                }
                            });
                        }
                    }
                }
                let _ = tokio::time::timeout(CONN_SHUTDOWN_GRACE, async {
                    while conn_tasks.join_next().await.is_some() {}
                })
                .await;
                conn_tasks.shutdown().await;
            });

            tracing::info!(
                "YT LAN gateway listening on {} (egress={})",
                bound_addr,
                state.egress_description
            );

            Ok(Self {
                bound_addr,
                state,
                shutdown_tx,
                join_handle: Some(join_handle),
            })
        }

        pub fn bound_addr(&self) -> SocketAddr {
            self.bound_addr
        }

        pub fn port(&self) -> u16 {
            self.bound_addr.port()
        }

        pub fn egress_description(&self) -> &str {
            &self.state.egress_description
        }

        pub fn lan_addrs(&self) -> Vec<String> {
            let ip = self.bound_addr.ip();
            let port = self.bound_addr.port();
            if ip.is_unspecified() {
                get_lan_addrs(port)
            } else if ip.is_loopback() {
                Vec::new()
            } else {
                vec![SocketAddr::new(ip, port).to_string()]
            }
        }

        /// Rotate the Bearer token when Connect v2 rotates `GroupKey`.
        pub fn update_group_key(&self, group_key: &[u8; 32]) -> Result<()> {
            let token = derive_yt_gateway_token(group_key)?;
            *self.state.expected_token.write() = token;
            Ok(())
        }

        pub async fn shutdown(mut self) {
            let _ = self.shutdown_tx.send(true);
            if let Some(handle) = self.join_handle.take() {
                let _ = tokio::time::timeout(
                    CONN_SHUTDOWN_GRACE.saturating_add(Duration::from_secs(2)),
                    handle,
                )
                .await;
            }
        }
    }

    impl Drop for YtLanGatewayServer {
        fn drop(&mut self) {
            let _ = self.shutdown_tx.send(true);
        }
    }

    fn build_egress_client(proxy_url: Option<&str>) -> Result<(reqwest::Client, String)> {
        let redirect_policy = reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 {
                return attempt.error("too many redirects");
            }
            if let Err(err) = validate_yt_upstream_url(attempt.url().as_str()) {
                return attempt.error(err);
            }
            attempt.follow()
        });

        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let mut builder = reqwest::Client::builder()
            .redirect(redirect_policy)
            .connect_timeout(Duration::from_secs(12))
            .read_timeout(Duration::from_secs(30))
            .tcp_keepalive(Duration::from_secs(20))
            .pool_max_idle_per_host(8);

        if let Some(raw) = proxy_url.map(str::trim).filter(|s| !s.is_empty()) {
            let normalized = normalize_yt_proxy_url(raw)?;
            let proxy = reqwest::Proxy::all(&normalized)
                .map_err(|e| YtMusicError::InvalidProxyUrl(e.to_string()))?;
            builder = builder.proxy(proxy);
            let client = builder.build()?;
            let desc = if normalized.starts_with("socks5") {
                "socks5h".to_string()
            } else {
                "http_proxy".to_string()
            };
            Ok((client, desc))
        } else {
            builder = builder.no_proxy();
            let client = builder.build()?;
            Ok((client, "direct".to_string()))
        }
    }

    fn text_response(status: StatusCode, msg: &str) -> Response<BoxRespBody> {
        let body = Full::new(Bytes::copy_from_slice(msg.as_bytes()))
            .map_err(|never| match never {})
            .boxed_unsync();
        let mut resp = Response::new(body);
        *resp.status_mut() = status;
        resp.headers_mut().insert(
            http::header::CONTENT_TYPE,
            HeaderValue::from_static("text/plain; charset=utf-8"),
        );
        resp
    }

    fn json_response(status: StatusCode, json: &str) -> Response<BoxRespBody> {
        let body = Full::new(Bytes::copy_from_slice(json.as_bytes()))
            .map_err(|never| match never {})
            .boxed_unsync();
        let mut resp = Response::new(body);
        *resp.status_mut() = status;
        resp.headers_mut().insert(
            http::header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        resp
    }

    async fn handle_request(
        state: Arc<GatewayState>,
        req: Request<Incoming>,
    ) -> Response<BoxRespBody> {
        let path = req.uri().path();

        if path == "/healthz" {
            return json_response(StatusCode::OK, r#"{"ok":true}"#);
        }

        // All other endpoints require HKDF Bearer authentication.
        let auth_hdr = req
            .headers()
            .get(http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok());
        let authorized = {
            let expected = state.expected_token.read();
            verify_gateway_bearer(auth_hdr, &expected)
        };
        if !authorized {
            return text_response(StatusCode::UNAUTHORIZED, "unauthorized");
        }

        if path == "/yt/health" {
            let target = state
                .upstream_override_for_tests
                .as_deref()
                .map(|b| format!("{}/generate_204", b.trim_end_matches('/')))
                .unwrap_or_else(|| "https://music.youtube.com/generate_204".to_string());
            return match state
                .egress_client
                .get(&target)
                .timeout(Duration::from_secs(5))
                .send()
                .await
            {
                Ok(r) if r.status().as_u16() < 500 => {
                    json_response(StatusCode::OK, r#"{"ok":true,"egress":"healthy"}"#)
                }
                Ok(r) => json_response(
                    StatusCode::BAD_GATEWAY,
                    &format!(r#"{{"ok":false,"status":{}}}"#, r.status().as_u16()),
                ),
                Err(e) => {
                    let body = serde_json::json!({
                        "ok": false,
                        "error": e.to_string(),
                    })
                    .to_string();
                    json_response(StatusCode::BAD_GATEWAY, &body)
                }
            };
        }

        if path != "/yt/proxy" {
            return text_response(StatusCode::NOT_FOUND, "not found");
        }

        let method = req.method().clone();
        if method != Method::GET && method != Method::POST && method != Method::HEAD {
            return text_response(StatusCode::METHOD_NOT_ALLOWED, "method not allowed");
        }

        let raw_target_url = req
            .uri()
            .query()
            .and_then(|q| {
                url::form_urlencoded::parse(q.as_bytes())
                    .find(|(k, _)| k == "url")
                    .map(|(_, v)| v.into_owned())
            })
            .unwrap_or_default();

        let validated_url = match validate_yt_upstream_url(&raw_target_url) {
            Ok(u) => u,
            Err(e) => {
                tracing::warn!("YT LAN gateway rejected target URL ({raw_target_url}): {e}");
                return text_response(StatusCode::FORBIDDEN, "forbidden target host");
            }
        };

        let effective_url = if let Some(ref override_base) = state.upstream_override_for_tests {
            match rewrite_url_for_test(&validated_url, override_base) {
                Some(u) => u,
                None => return text_response(StatusCode::BAD_GATEWAY, "invalid test upstream"),
            }
        } else {
            validated_url
        };

        let upstream_headers = sanitize_upstream_headers(req.headers());

        let mut upstream_req = state
            .egress_client
            .request(method.clone(), effective_url)
            .headers(upstream_headers);

        if method == Method::POST {
            if let Some(cl) = req
                .headers()
                .get(http::header::CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.trim().parse::<u64>().ok())
                && cl > MAX_POST_BODY_BYTES as u64
            {
                return text_response(StatusCode::PAYLOAD_TOO_LARGE, "request body too large");
            }
            let limited = Limited::new(req.into_body(), MAX_POST_BODY_BYTES);
            let collected =
                match tokio::time::timeout(POST_BODY_READ_TIMEOUT, limited.collect()).await {
                    Ok(Ok(c)) => c,
                    Ok(Err(e)) => {
                        if e.is::<http_body_util::LengthLimitError>() {
                            return text_response(
                                StatusCode::PAYLOAD_TOO_LARGE,
                                "request body too large",
                            );
                        }
                        tracing::debug!("YT LAN gateway failed reading POST body: {e}");
                        return text_response(
                            StatusCode::BAD_REQUEST,
                            "failed to read request body",
                        );
                    }
                    Err(_) => {
                        return text_response(
                            StatusCode::REQUEST_TIMEOUT,
                            "request body read timed out",
                        );
                    }
                };
            upstream_req = upstream_req.body(collected.to_bytes());
        }

        let upstream_resp =
            match tokio::time::timeout(UPSTREAM_RESPONSE_TIMEOUT, upstream_req.send()).await {
                Ok(Ok(r)) => r,
                Ok(Err(e)) => {
                    if is_forbidden_redirect_err(&e) {
                        tracing::warn!("YT LAN gateway blocked forbidden redirect target: {e}");
                        return text_response(StatusCode::FORBIDDEN, "forbidden redirect target");
                    }
                    tracing::debug!("YT LAN gateway upstream request failed: {e}");
                    return text_response(StatusCode::BAD_GATEWAY, "upstream request failed");
                }
                Err(_) => {
                    tracing::debug!("YT LAN gateway upstream request timed out");
                    return text_response(StatusCode::GATEWAY_TIMEOUT, "upstream request timed out");
                }
            };

        let status = upstream_resp.status();
        let resp_headers = upstream_resp.headers().clone();

        let stream = upstream_resp
            .bytes_stream()
            .map_ok(Frame::data)
            .map_err(std::io::Error::other);
        let body: BoxRespBody = StreamBody::new(stream).boxed_unsync();

        let mut out = Response::new(body);
        *out.status_mut() = status;

        for name in [
            http::header::CONTENT_TYPE,
            http::header::CONTENT_LENGTH,
            http::header::CONTENT_RANGE,
            http::header::ACCEPT_RANGES,
            http::header::CACHE_CONTROL,
            http::header::ETAG,
            http::header::LAST_MODIFIED,
        ] {
            if let Some(val) = resp_headers.get(&name) {
                out.headers_mut().insert(name, val.clone());
            }
        }

        out
    }

    fn is_forbidden_redirect_err(err: &reqwest::Error) -> bool {
        let mut cur: Option<&(dyn std::error::Error + 'static)> = Some(err);
        while let Some(e) = cur {
            if matches!(
                e.downcast_ref::<YtMusicError>(),
                Some(YtMusicError::ForbiddenHost(_))
            ) {
                return true;
            }
            cur = e.source();
        }
        false
    }

    fn rewrite_url_for_test(original: &Url, override_base: &str) -> Option<Url> {
        let base = Url::parse(override_base).ok()?;
        let mut rewritten = base;
        rewritten.set_path(original.path());
        rewritten.set_query(original.query());
        Some(rewritten)
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub use server_impl::{YtLanGatewayConfig, YtLanGatewayServer};
