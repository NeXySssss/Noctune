use crate::config::RelayConfig;
use crate::limits::{
    DeviceRateLimiter, HTTP_BODY_READ_TIMEOUT, HTTP_HEADER_READ_TIMEOUT, IpConnGuard,
    IpLimiterTable, MAX_FRAME_BYTES, MAX_HTTP_PAIR_BODY_BYTES, PRE_AUTH_TIMEOUT, WS_IDLE_TIMEOUT,
};
use crate::pair::PairingManager;
use crate::room::{JoinDeviceParams, RoomEvent, RoomHandle, RoomRegistry, serialize_wire_arc};
use crate::socket_queue::{SocketWriterHandle, create_socket_queue, run_socket_writer};
use anyhow::{Context, Result};
use bytes::Bytes;
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::Incoming;
use hyper::header::{CONNECTION, CONTENT_TYPE, SEC_WEBSOCKET_ACCEPT, SEC_WEBSOCKET_KEY, UPGRADE};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use noctune_connect_proto::{
    DeviceIdentity, PairRequest, PubKey32, RoomId, WireMessage, sign_room_assignment_with_key,
    verify_auth_challenge,
};
use parking_lot::Mutex;
use rand::Rng;
use rand::rngs::SysRng;
use rand::rand_core::UnwrapErr;
use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, oneshot, watch};
use tokio::task::JoinSet;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};
use uuid::Uuid;

const RESOLVE_CACHE_TTL: Duration = Duration::from_secs(60);
const RESOLVE_CACHE_MAX_ENTRIES: usize = 2048;
const ACCEPT_ERROR_BACKOFF: Duration = Duration::from_millis(75);
const ACCEPT_ERROR_LOG_INTERVAL: Duration = Duration::from_secs(1);
const MAX_CONCURRENT_REJECT_TASKS: usize = 64;
const REJECT_WRITE_TIMEOUT: Duration = Duration::from_secs(2);
const HTTP_SHUTDOWN_GRACE: Duration = Duration::from_secs(2);
const ACCEPT_LOOP_DRAIN_TIMEOUT: Duration = Duration::from_secs(3);
const WS_ERROR_SEND_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone)]
struct RelayState {
    config: RelayConfig,
    trusted_proxies: Arc<HashSet<IpAddr>>,
    relay_identity: DeviceIdentity,
    server_generation: Uuid,
    started_at: Instant,
    ws_url: String,
    ip_limits: IpLimiterTable,
    rooms: RoomRegistry,
    pairing: PairingManager,
    resolve_cache: Arc<Mutex<HashMap<RoomId, (Instant, serde_json::Value)>>>,
    next_conn_id: Arc<AtomicU64>,
    shutdown_rx: watch::Receiver<bool>,
}

pub struct RelayHandle {
    bound_addr: SocketAddr,
    ws_url: String,
    http_url: String,
    relay_pk: PubKey32,
    server_generation: Uuid,
    shutdown_tx: watch::Sender<bool>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl RelayHandle {
    pub fn addr(&self) -> SocketAddr {
        self.bound_addr
    }

    pub fn ws_url(&self) -> &str {
        &self.ws_url
    }

    pub fn http_url(&self) -> &str {
        &self.http_url
    }

    pub fn relay_pk(&self) -> PubKey32 {
        self.relay_pk
    }

    pub fn server_generation(&self) -> Uuid {
        self.server_generation
    }

    pub async fn shutdown(mut self) {
        let _ = self.shutdown_tx.send(true);
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

impl Drop for RelayHandle {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

pub async fn spawn_relay(config: RelayConfig) -> Result<RelayHandle> {
    config.validate()?;

    let relay_identity = match &config.relay_signing_key_hex {
        Some(hex_key) => DeviceIdentity::from_secret_hex(hex_key)
            .context("invalid relay_signing_key_hex in config")?,
        None => DeviceIdentity::generate().context("failed to generate ephemeral relay key")?,
    };

    let listener = TcpListener::bind(&config.listen_addr)
        .await
        .with_context(|| format!("failed to bind relay listener on {}", config.listen_addr))?;
    let bound_addr = listener.local_addr()?;

    let ws_url = config.effective_ws_url(bound_addr);
    let http_url = config.effective_http_url(bound_addr);
    let server_generation = Uuid::new_v4();
    let relay_pk = relay_identity.device_pk;

    let trusted_proxies = Arc::new(config.parsed_trusted_proxies()?);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let ip_limits = IpLimiterTable::with_limits(
        config.max_conns_per_ip,
        config.max_total_conns,
        config.handshake_burst,
        config.handshake_refill_per_sec,
        config.resolve_burst,
        config.resolve_refill_per_sec,
    );
    let max_pairing_slots_per_ip = config.max_pairing_slots_per_ip;
    let rooms = RoomRegistry::new(config.clone(), server_generation);

    let state = Arc::new(RelayState {
        config,
        trusted_proxies,
        relay_identity,
        server_generation,
        started_at: Instant::now(),
        ws_url: ws_url.clone(),
        ip_limits,
        rooms,
        pairing: PairingManager::with_max_slots_per_ip(max_pairing_slots_per_ip),
        resolve_cache: Arc::new(Mutex::new(HashMap::new())),
        next_conn_id: Arc::new(AtomicU64::new(1)),
        shutdown_rx: shutdown_rx.clone(),
    });

    tracing::info!(
        listen = %bound_addr,
        ws_url = %ws_url,
        mode = %state.config.mode,
        relay_pk = %relay_pk,
        server_generation = %server_generation,
        "noctune-relay listening"
    );

    let task = tokio::spawn(run_accept_loop(listener, state, shutdown_rx));

    Ok(RelayHandle {
        bound_addr,
        ws_url,
        http_url,
        relay_pk,
        server_generation,
        shutdown_tx,
        task: Some(task),
    })
}

async fn run_accept_loop(
    listener: TcpListener,
    state: Arc<RelayState>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let reject_sem = Arc::new(Semaphore::new(MAX_CONCURRENT_REJECT_TASKS));
    let mut conn_tasks = JoinSet::new();
    let mut last_accept_err_log: Option<Instant> = None;
    let mut suppressed_accept_errs: u64 = 0;

    loop {
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            _ = conn_tasks.join_next(), if !conn_tasks.is_empty() => {}
            accepted = listener.accept() => {
                let (stream, peer_addr) = match accepted {
                    Ok(pair) => pair,
                    Err(err) => {
                        let now = Instant::now();
                        let should_log = last_accept_err_log
                            .is_none_or(|last| now.duration_since(last) >= ACCEPT_ERROR_LOG_INTERVAL);
                        if should_log {
                            tracing::warn!(
                                error = %err,
                                suppressed = suppressed_accept_errs,
                                "TCP accept error; backing off"
                            );
                            last_accept_err_log = Some(now);
                            suppressed_accept_errs = 0;
                        } else {
                            suppressed_accept_errs = suppressed_accept_errs.saturating_add(1);
                        }
                        tokio::select! {
                            _ = shutdown_rx.changed() => {
                                if *shutdown_rx.borrow() {
                                    break;
                                }
                            }
                            _ = tokio::time::sleep(ACCEPT_ERROR_BACKOFF) => {}
                        }
                        continue;
                    }
                };
                let _ = stream.set_nodelay(true);
                let peer_ip = peer_addr.ip().to_canonical();
                let is_trusted_proxy = state.trusted_proxies.contains(&peer_ip);
                let conn_guard = if is_trusted_proxy {
                    state.ip_limits.try_acquire_global_conn()
                } else {
                    state.ip_limits.try_acquire_conn(peer_ip)
                };
                let Some(conn_guard) = conn_guard else {
                    if let Ok(permit) = Arc::clone(&reject_sem).try_acquire_owned() {
                        tokio::spawn(async move {
                            let _permit = permit;
                            reject_too_many_conns(stream).await;
                        });
                    } else {
                        drop(stream);
                    }
                    continue;
                };
                let conn_guard = Arc::new(conn_guard);
                let state_cloned = Arc::clone(&state);
                conn_tasks.spawn(async move {
                    serve_tcp_connection(stream, peer_ip, is_trusted_proxy, conn_guard, state_cloned).await;
                });
            }
        }
    }

    drop(listener);
    let _ = tokio::time::timeout(ACCEPT_LOOP_DRAIN_TIMEOUT, async {
        while conn_tasks.join_next().await.is_some() {}
    })
    .await;
    conn_tasks.abort_all();
}

async fn reject_too_many_conns(mut stream: TcpStream) {
    let body = r#"{"error":"too_many_connections","message":"per-IP connection limit reached"}"#;
    let resp = format!(
        "HTTP/1.1 429 Too Many Requests\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let _ = tokio::time::timeout(REJECT_WRITE_TIMEOUT, async {
        let _ = stream.write_all(resp.as_bytes()).await;
        let _ = stream.shutdown().await;
    })
    .await;
}

async fn serve_tcp_connection(
    stream: TcpStream,
    peer_ip: IpAddr,
    is_trusted_proxy: bool,
    conn_guard: Arc<IpConnGuard>,
    state: Arc<RelayState>,
) {
    let mut shutdown_rx = state.shutdown_rx.clone();
    let io = TokioIo::new(stream);
    let service = service_fn(move |req: Request<Incoming>| {
        let state_inner = Arc::clone(&state);
        let guard_inner = Arc::clone(&conn_guard);
        async move {
            Ok::<_, Infallible>(
                handle_http_request(req, peer_ip, is_trusted_proxy, guard_inner, state_inner).await,
            )
        }
    });

    let conn = http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(HTTP_HEADER_READ_TIMEOUT)
        .serve_connection(io, service)
        .with_upgrades();
    let mut conn = std::pin::pin!(conn);

    loop {
        if *shutdown_rx.borrow() {
            conn.as_mut().graceful_shutdown();
            let _ = tokio::time::timeout(HTTP_SHUTDOWN_GRACE, &mut conn).await;
            break;
        }
        tokio::select! {
            res = &mut conn => {
                let _ = res;
                break;
            }
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    conn.as_mut().graceful_shutdown();
                    let _ = tokio::time::timeout(HTTP_SHUTDOWN_GRACE, &mut conn).await;
                    break;
                }
            }
        }
    }
}

/// Extract the effective client IP for rate-limiting and per-IP connection accounting.
/// Only honors `X-Real-IP` when the TCP peer is explicitly listed in `trusted_proxies`.
fn extract_client_ip(req: &Request<Incoming>, peer_ip: IpAddr, is_trusted_proxy: bool) -> IpAddr {
    if is_trusted_proxy
        && let Some(raw) = req.headers().get("x-real-ip").and_then(|v| v.to_str().ok())
        && let Ok(parsed) = raw.trim().parse::<IpAddr>()
    {
        return parsed.to_canonical();
    }
    peer_ip
}

async fn handle_http_request(
    mut req: Request<Incoming>,
    peer_ip: IpAddr,
    is_trusted_proxy: bool,
    conn_guard: Arc<IpConnGuard>,
    state: Arc<RelayState>,
) -> Response<Full<Bytes>> {
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let client_ip = extract_client_ip(&req, peer_ip, is_trusted_proxy);

    match (method, path.as_str()) {
        (Method::GET, "/healthz") => handle_healthz(&state),
        (Method::GET, "/v1/resolve") => handle_resolve(&req, client_ip, &state),
        (Method::POST, "/v1/pair") => handle_pair(req, client_ip, is_trusted_proxy, &state).await,
        (Method::GET, "/v1/ws") => {
            handle_ws_upgrade(&mut req, client_ip, is_trusted_proxy, conn_guard, state)
        }
        _ => json_response(
            StatusCode::NOT_FOUND,
            serde_json::json!({ "error": "not_found" }),
        ),
    }
}

fn handle_healthz(state: &RelayState) -> Response<Full<Bytes>> {
    let body = if state.config.expose_healthz_metrics {
        serde_json::json!({
            "status": "ok",
            "mode": state.config.mode.as_str(),
            "server_generation": state.server_generation.to_string(),
            "active_rooms": state.rooms.active_rooms_count(),
            "active_conns": state.ip_limits.total_active_conns(),
            "bulk_mem_used_bytes": state.rooms.bulk_mem_used_bytes(),
            "uptime_secs": state.started_at.elapsed().as_secs(),
        })
    } else {
        serde_json::json!({
            "status": "ok",
            "mode": state.config.mode.as_str(),
        })
    };
    json_response(StatusCode::OK, body)
}

fn handle_resolve(
    req: &Request<Incoming>,
    client_ip: IpAddr,
    state: &RelayState,
) -> Response<Full<Bytes>> {
    if !state.ip_limits.allow_resolve(client_ip) {
        return json_response(
            StatusCode::TOO_MANY_REQUESTS,
            serde_json::json!({ "error": "rate_limited", "message": "resolve rate limit exceeded" }),
        );
    }

    let query = req.uri().query().unwrap_or("");
    let room_id_str = query.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        if k == "room_id" { Some(v) } else { None }
    });

    let Some(raw_room_id) = room_id_str else {
        return json_response(
            StatusCode::BAD_REQUEST,
            serde_json::json!({ "error": "missing_room_id" }),
        );
    };
    let Ok(room_id) = RoomId::from_hex(raw_room_id) else {
        return json_response(
            StatusCode::BAD_REQUEST,
            serde_json::json!({ "error": "invalid_room_id" }),
        );
    };

    let now = Instant::now();
    {
        let cache = state.resolve_cache.lock();
        if let Some((expires_at, cached)) = cache.get(&room_id)
            && *expires_at > now
        {
            return json_response(StatusCode::OK, cached.clone());
        }
    }

    let Ok(sk) = state.relay_identity.signing_key() else {
        return json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            serde_json::json!({ "error": "relay_key_error" }),
        );
    };
    let lease_until_ms = Utc::now().timestamp_millis().saturating_add(3_600_000);
    let Ok(assignment) = sign_room_assignment_with_key(
        &sk,
        room_id,
        state.ws_url.clone(),
        state.relay_identity.device_pk,
        state.config.relay_epoch,
        lease_until_ms,
    ) else {
        return json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            serde_json::json!({ "error": "sign_error" }),
        );
    };

    match serde_json::to_value(assignment) {
        Ok(v) => {
            let mut cache = state.resolve_cache.lock();
            if cache.len() >= RESOLVE_CACHE_MAX_ENTRIES && !cache.contains_key(&room_id) {
                cache.retain(|_, (exp, _)| *exp > now);
                if cache.len() >= RESOLVE_CACHE_MAX_ENTRIES
                    && let Some(oldest_key) = cache
                        .iter()
                        .min_by_key(|(_, (exp, _))| *exp)
                        .map(|(k, _)| *k)
                {
                    cache.remove(&oldest_key);
                }
            }
            cache.insert(room_id, (now + RESOLVE_CACHE_TTL, v.clone()));
            json_response(StatusCode::OK, v)
        }
        Err(_) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            serde_json::json!({ "error": "serialize_error" }),
        ),
    }
}

async fn handle_pair(
    req: Request<Incoming>,
    client_ip: IpAddr,
    is_trusted_proxy: bool,
    state: &RelayState,
) -> Response<Full<Bytes>> {
    if !state.ip_limits.allow_handshake(client_ip) {
        return json_response(
            StatusCode::TOO_MANY_REQUESTS,
            serde_json::json!({ "error": "rate_limited", "message": "handshake rate limit exceeded" }),
        );
    }

    let _proxied_ip_guard = if is_trusted_proxy {
        match state.ip_limits.try_acquire_ip_conn(client_ip) {
            Some(g) => Some(g),
            None => {
                return json_response(
                    StatusCode::TOO_MANY_REQUESTS,
                    serde_json::json!({ "error": "too_many_connections", "message": "per-IP connection limit reached" }),
                );
            }
        }
    } else {
        None
    };

    let limited = Limited::new(req.into_body(), MAX_HTTP_PAIR_BODY_BYTES);
    let collected = match tokio::time::timeout(HTTP_BODY_READ_TIMEOUT, limited.collect()).await {
        Ok(Ok(c)) => c,
        Ok(Err(err)) => {
            if err.is::<LengthLimitError>() {
                return json_response(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    serde_json::json!({ "error": "payload_too_large" }),
                );
            }
            return json_response(
                StatusCode::BAD_REQUEST,
                serde_json::json!({ "error": "body_read_error" }),
            );
        }
        Err(_) => {
            return json_response(
                StatusCode::REQUEST_TIMEOUT,
                serde_json::json!({ "error": "body_timeout" }),
            );
        }
    };
    let body_bytes = collected.to_bytes();

    let Ok(pair_req) = serde_json::from_slice::<PairRequest>(&body_bytes) else {
        return json_response(
            StatusCode::BAD_REQUEST,
            serde_json::json!({ "error": "invalid_json" }),
        );
    };

    let resp = state.pairing.handle_for_ip(pair_req, client_ip).await;
    let status = StatusCode::from_u16(resp.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    json_response(status, resp.body)
}

fn handle_ws_upgrade(
    req: &mut Request<Incoming>,
    client_ip: IpAddr,
    is_trusted_proxy: bool,
    conn_guard: Arc<IpConnGuard>,
    state: Arc<RelayState>,
) -> Response<Full<Bytes>> {
    if !state.ip_limits.allow_handshake(client_ip) {
        return json_response(
            StatusCode::TOO_MANY_REQUESTS,
            serde_json::json!({ "error": "rate_limited", "message": "handshake rate limit exceeded" }),
        );
    }

    // When fronted by a trusted reverse proxy, enforce per-real-IP WebSocket concurrency here
    // (total TCP concurrency is already held by `conn_guard`).
    let proxied_ip_guard = if is_trusted_proxy {
        match state.ip_limits.try_acquire_ip_conn(client_ip) {
            Some(g) => Some(g),
            None => {
                return json_response(
                    StatusCode::TOO_MANY_REQUESTS,
                    serde_json::json!({ "error": "too_many_connections", "message": "per-IP connection limit reached" }),
                );
            }
        }
    } else {
        None
    };

    let is_upgrade = req
        .headers()
        .get(UPGRADE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
    let has_connection_upgrade = req
        .headers()
        .get(CONNECTION)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.split(',')
                .any(|part| part.trim().eq_ignore_ascii_case("upgrade"))
        });
    let sec_key = req
        .headers()
        .get(SEC_WEBSOCKET_KEY)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    let Some(key) = sec_key.filter(|k| !k.is_empty() && is_upgrade && has_connection_upgrade)
    else {
        return json_response(
            StatusCode::BAD_REQUEST,
            serde_json::json!({ "error": "expected_websocket_upgrade" }),
        );
    };

    let accept_key = derive_accept_key(key.as_bytes());
    let on_upgrade = hyper::upgrade::on(req);

    tokio::spawn(async move {
        let _guard = conn_guard;
        let _ip_guard = proxied_ip_guard;
        let Ok(upgraded) = on_upgrade.await else {
            return;
        };
        let mut ws_config = WebSocketConfig::default();
        ws_config.max_message_size = Some(MAX_FRAME_BYTES);
        ws_config.max_frame_size = Some(MAX_FRAME_BYTES);

        let ws = WebSocketStream::from_raw_socket(
            TokioIo::new(upgraded),
            Role::Server,
            Some(ws_config),
        )
        .await;
        handle_ws_connection(ws, state).await;
    });

    Response::builder()
        .status(StatusCode::SWITCHING_PROTOCOLS)
        .header(UPGRADE, "websocket")
        .header(CONNECTION, "Upgrade")
        .header(SEC_WEBSOCKET_ACCEPT, accept_key)
        .body(Full::new(Bytes::new()))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())))
}

async fn handle_ws_connection<S>(ws: WebSocketStream<S>, state: Arc<RelayState>)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (mut ws_sink, mut ws_stream) = ws.split();

    let mut nonce = [0u8; 32];
    UnwrapErr(SysRng).fill_bytes(&mut nonce);

    let challenge = WireMessage::AuthChallenge {
        nonce,
        server_generation: state.server_generation,
        server_time_ms: Utc::now().timestamp_millis(),
        relay_pk: state.relay_identity.device_pk,
    };
    let Ok(challenge_json) = serde_json::to_string(&challenge) else {
        return;
    };
    if !matches!(
        tokio::time::timeout(
            PRE_AUTH_TIMEOUT,
            ws_sink.send(Message::Text(challenge_json.into())),
        )
        .await,
        Ok(Ok(()))
    ) {
        return;
    }

    enum PreAuthOutcome {
        Message(Box<WireMessage>),
        InvalidFrame(&'static str),
        FrameTooLarge,
        Closed,
    }

    let auth_res = tokio::time::timeout(PRE_AUTH_TIMEOUT, async {
        while let Some(frame_res) = ws_stream.next().await {
            let Ok(frame) = frame_res else {
                return PreAuthOutcome::Closed;
            };
            match frame {
                Message::Text(txt) => {
                    if txt.len() > MAX_FRAME_BYTES {
                        return PreAuthOutcome::FrameTooLarge;
                    }
                    return match serde_json::from_str::<WireMessage>(&txt) {
                        Ok(msg) => PreAuthOutcome::Message(Box::new(msg)),
                        Err(_) => PreAuthOutcome::InvalidFrame("invalid JSON in AuthResponse"),
                    };
                }
                Message::Binary(bin) => {
                    if bin.len() > MAX_FRAME_BYTES {
                        return PreAuthOutcome::FrameTooLarge;
                    }
                    return match serde_json::from_slice::<WireMessage>(&bin) {
                        Ok(msg) => PreAuthOutcome::Message(Box::new(msg)),
                        Err(_) => PreAuthOutcome::InvalidFrame("invalid JSON in AuthResponse"),
                    };
                }
                Message::Ping(payload) => {
                    let _ = ws_sink.send(Message::Pong(payload)).await;
                }
                Message::Pong(_) => {}
                Message::Close(_) | Message::Frame(_) => return PreAuthOutcome::Closed,
            }
        }
        PreAuthOutcome::Closed
    })
    .await;

    let first_msg = match auth_res {
        Ok(PreAuthOutcome::Message(msg)) => *msg,
        Ok(PreAuthOutcome::InvalidFrame(detail)) => {
            let _ = send_auth_error(&mut ws_sink, "invalid_frame", detail).await;
            return;
        }
        Ok(PreAuthOutcome::FrameTooLarge) => {
            let _ = send_auth_error(
                &mut ws_sink,
                "frame_too_large",
                "AuthResponse exceeded maximum frame size",
            )
            .await;
            return;
        }
        Ok(PreAuthOutcome::Closed) => return,
        Err(_) => {
            let _ = send_auth_error(
                &mut ws_sink,
                "auth_timeout",
                "valid AuthResponse required within 5s",
            )
            .await;
            return;
        }
    };

    let WireMessage::AuthResponse {
        room_id,
        device_pk,
        device_name,
        device_kind,
        cert,
        capabilities,
        last_playback_epoch,
        sig,
    } = first_msg
    else {
        let _ = send_auth_error(
            &mut ws_sink,
            "unexpected_message",
            "expected AuthResponse as first frame",
        )
        .await;
        return;
    };

    if device_name.trim().is_empty() || device_name.len() > 128 {
        let _ = send_auth_error(&mut ws_sink, "invalid_device_name", "device_name is invalid").await;
        return;
    }
    if cert.room_id != room_id || cert.device_pk != device_pk || cert.verify().is_err() {
        let _ = send_auth_error(&mut ws_sink, "invalid_cert", "DeviceCert verification failed").await;
        return;
    }
    if verify_auth_challenge(room_id, device_pk, &nonce, state.server_generation, &sig).is_err() {
        let _ = send_auth_error(&mut ws_sink, "invalid_signature", "AuthChallenge signature invalid").await;
        return;
    }

    let conn_id = state.next_conn_id.fetch_add(1, Ordering::Relaxed);
    let (writer, writer_rx) = create_socket_queue();

    let mut chosen_room_handle: Option<RoomHandle> = None;
    let mut join_result: Option<std::result::Result<(), crate::room::JoinFailure>> = None;
    for _ in 0..4 {
        let Some(candidate_handle) = state.rooms.get_or_spawn(room_id) else {
            let _ = send_auth_error(
                &mut ws_sink,
                "relay_at_capacity",
                "maximum active rooms reached",
            )
            .await;
            return;
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        if candidate_handle
            .tx
            .send(RoomEvent::JoinDevice(JoinDeviceParams {
                device_pk,
                device_name: device_name.clone(),
                device_kind,
                capabilities: capabilities.clone(),
                last_playback_epoch,
                writer: writer.clone(),
                conn_id,
                reply: reply_tx,
            }))
            .await
            .is_err()
        {
            continue;
        }

        match reply_rx.await {
            Ok(Err(ref err)) if err.code == "room_retrying" => continue,
            Ok(res) => {
                chosen_room_handle = Some(candidate_handle);
                join_result = Some(res);
                break;
            }
            Err(_) => continue,
        }
    }

    let (Some(room_handle), Some(join_result)) = (chosen_room_handle, join_result) else {
        let _ = send_auth_error(&mut ws_sink, "room_unavailable", "room actor unavailable").await;
        return;
    };

    if let Err(err) = join_result {
        let _ = send_auth_error(&mut ws_sink, &err.code, &err.message).await;
        return;
    }

    let writer_task = tokio::spawn(run_socket_writer(ws_sink, writer_rx));

    run_ws_read_loop(
        &mut ws_stream,
        room_id,
        device_pk,
        conn_id,
        &room_handle,
        &writer,
        state.shutdown_rx.clone(),
    )
    .await;

    let _ = room_handle
        .tx
        .send(RoomEvent::LeaveDevice { device_pk, conn_id })
        .await;
    writer.kick();
    let _ = writer_task.await;
}

async fn run_ws_read_loop<S>(
    ws_stream: &mut S,
    _room_id: RoomId,
    device_pk: PubKey32,
    conn_id: u64,
    room_handle: &RoomHandle,
    writer: &SocketWriterHandle,
    mut shutdown_rx: watch::Receiver<bool>,
) where
    S: futures_util::Stream<Item = std::result::Result<Message, tokio_tungstenite::tungstenite::Error>>
        + Unpin,
{
    let mut critical_rl = DeviceRateLimiter::new();
    let mut realtime_rl = DeviceRateLimiter::new();
    let mut bulk_rl = DeviceRateLimiter::new();
    let mut last_activity = tokio::time::Instant::now();

    loop {
        if *shutdown_rx.borrow() || writer.is_closed() {
            break;
        }
        let idle_deadline = last_activity + WS_IDLE_TIMEOUT;

        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            _ = writer.closed() => {
                break;
            }
            _ = tokio::time::sleep_until(idle_deadline) => {
                tracing::debug!(device = %device_pk, "kicking idle WS connection (55s)");
                break;
            }
            maybe_frame = ws_stream.next() => {
                let Some(Ok(frame)) = maybe_frame else {
                    break;
                };
                last_activity = tokio::time::Instant::now();

                let raw_bytes: &[u8] = match &frame {
                    Message::Text(txt) => txt.as_bytes(),
                    Message::Binary(bin) => bin.as_ref(),
                    Message::Ping(payload) => {
                        if let Ok(text) = std::str::from_utf8(payload)
                            && let Ok(WireMessage::Ping { client_ms }) = serde_json::from_str::<WireMessage>(text)
                        {
                            let pong = WireMessage::Pong {
                                client_ms,
                                server_ms: Utc::now().timestamp_millis(),
                            };
                            if let Some(arc) = serialize_wire_arc(&pong) {
                                writer.send_pong(arc);
                            }
                        }
                        writer.send_ws_pong(payload.clone());
                        continue;
                    }
                    Message::Pong(_) => continue,
                    Message::Close(_) | Message::Frame(_) => break,
                };

                let frame_len = raw_bytes.len();
                if frame_len > MAX_FRAME_BYTES {
                    tracing::warn!(device = %device_pk, frame_len, "frame exceeded MAX_FRAME_BYTES; kicking");
                    break;
                }

                let Ok(msg) = serde_json::from_slice::<WireMessage>(raw_bytes) else {
                    continue;
                };

                let allowed = match &msg {
                    WireMessage::BulkTransfer(_) => bulk_rl.allow(frame_len),
                    WireMessage::StateRealtime(_) => realtime_rl.allow(frame_len),
                    _ => critical_rl.allow(frame_len),
                };
                if !allowed {
                    tracing::debug!(device = %device_pk, frame_len, "device lane rate limit exceeded; dropping frame");
                    continue;
                }

                if let WireMessage::Ping { client_ms } = msg {
                    let pong = WireMessage::Pong {
                        client_ms,
                        server_ms: Utc::now().timestamp_millis(),
                    };
                    if let Some(arc) = serialize_wire_arc(&pong) {
                        writer.send_pong(arc);
                    }
                    continue;
                }

                if room_handle
                    .tx
                    .send(RoomEvent::IncomingMessage {
                        device_pk,
                        conn_id,
                        frame_bytes: frame_len,
                        msg: Box::new(msg),
                    })
                    .await
                    .is_err()
                {
                    break;
                }
            }
        }
    }
}

async fn send_auth_error<S>(ws_sink: &mut S, code: &str, message: &str) -> Result<(), ()>
where
    S: futures_util::Sink<Message> + Unpin,
{
    let err_msg = WireMessage::AuthError {
        code: code.to_string(),
        message: message.to_string(),
    };
    let _ = tokio::time::timeout(WS_ERROR_SEND_TIMEOUT, async {
        if let Ok(json) = serde_json::to_string(&err_msg) {
            let _ = ws_sink.send(Message::Text(json.into())).await;
        }
        let _ = ws_sink.send(Message::Close(None)).await;
    })
    .await;
    Ok(())
}

fn json_response(status: StatusCode, value: serde_json::Value) -> Response<Full<Bytes>> {
    let body = serde_json::to_vec(&value).unwrap_or_else(|_| b"{}".to_vec());
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "application/json")
        .body(Full::new(Bytes::from(body)))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::from_static(b"{}"))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use noctune_connect_proto::{
        DeviceCapabilities, DeviceCert, DeviceKind, RoomAssignment, RoomManifest,
        TrustedDeviceEntry, WrappedGroupKey,
    };
    use std::collections::HashSet;
    use tokio::io::AsyncReadExt;
    use tokio_tungstenite::{MaybeTlsStream, connect_async};

    type WsClient = WebSocketStream<MaybeTlsStream<TcpStream>>;

    fn test_config() -> RelayConfig {
        RelayConfig {
            listen_addr: "127.0.0.1:0".to_string(),
            public_url: "ws://127.0.0.1:0/v1/ws".to_string(),
            max_conns_per_ip: 128,
            handshake_burst: 128,
            handshake_refill_per_sec: 128.0,
            ..RelayConfig::default()
        }
    }

    async fn connect_authed(
        ws_url: &str,
        room_id: RoomId,
        dev: &DeviceIdentity,
        cert: &DeviceCert,
        name: &str,
    ) -> Result<(WsClient, Uuid, Option<WrappedGroupKey>), String> {
        let (mut ws, _) = connect_async(ws_url).await.map_err(|e| e.to_string())?;
        let challenge_msg = ws.next().await.unwrap().unwrap();
        let challenge_txt = challenge_msg.into_text().unwrap();
        let WireMessage::AuthChallenge {
            nonce,
            server_generation,
            ..
        } = serde_json::from_str::<WireMessage>(&challenge_txt).unwrap()
        else {
            panic!("expected AuthChallenge");
        };

        let sig = dev
            .sign_auth_challenge(room_id, &nonce, server_generation)
            .unwrap();
        let resp = WireMessage::AuthResponse {
            room_id,
            device_pk: dev.device_pk,
            device_name: name.to_string(),
            device_kind: DeviceKind::Desktop,
            cert: cert.clone(),
            capabilities: DeviceCapabilities::default(),
            last_playback_epoch: 0,
            sig,
        };
        ws.send(Message::Text(serde_json::to_string(&resp).unwrap().into()))
            .await
            .unwrap();

        let reply_msg = ws.next().await.unwrap().unwrap();
        let reply_txt = reply_msg.into_text().unwrap();
        match serde_json::from_str::<WireMessage>(&reply_txt).unwrap() {
            WireMessage::AuthOk {
                server_generation,
                wrapped_key,
                ..
            } => Ok((ws, server_generation, wrapped_key)),
            WireMessage::AuthError { code, .. } => Err(code),
            other => panic!("unexpected auth reply: {other:?}"),
        }
    }

    async fn send_wire(ws: &mut WsClient, msg: &WireMessage) {
        let txt = serde_json::to_string(msg).unwrap();
        ws.send(Message::Text(txt.into())).await.unwrap();
    }

    async fn recv_until<F>(ws: &mut WsClient, mut pred: F) -> WireMessage
    where
        F: FnMut(&WireMessage) -> bool,
    {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let next = tokio::time::timeout_at(deadline, ws.next())
                .await
                .expect("timed out waiting for expected WireMessage")
                .expect("ws stream ended")
                .expect("ws error");
            match next {
                Message::Text(txt) => {
                    if let Ok(parsed) = serde_json::from_str::<WireMessage>(&txt)
                        && pred(&parsed)
                    {
                        return parsed;
                    }
                }
                Message::Binary(bin) => {
                    if let Ok(parsed) = serde_json::from_slice::<WireMessage>(&bin)
                        && pred(&parsed)
                    {
                        return parsed;
                    }
                }
                Message::Ping(p) => {
                    let _ = ws.send(Message::Pong(p)).await;
                }
                Message::Pong(_) => {}
                Message::Close(_) | Message::Frame(_) => {
                    panic!("ws closed while waiting for expected WireMessage");
                }
            }
        }
    }

    async fn http_get(addr: SocketAddr, path: &str) -> (u16, String) {
        let mut stream = TcpStream::connect(addr).await.unwrap();
        let req = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut buf = Vec::new();
        stream.read_to_end(&mut buf).await.unwrap();
        let raw = String::from_utf8(buf).unwrap();
        let (head, body) = raw.split_once("\r\n\r\n").unwrap();
        let status_line = head.lines().next().unwrap();
        let code: u16 = status_line.split_whitespace().nth(1).unwrap().parse().unwrap();
        (code, body.to_string())
    }

    #[tokio::test]
    async fn resolve_and_healthz_work_over_http() {
        let handle = spawn_relay(test_config()).await.unwrap();
        let room = noctune_connect_proto::RoomIdentity::generate().unwrap();

        let (code, health_body) = http_get(handle.addr(), "/healthz").await;
        assert_eq!(code, 200);
        let health: serde_json::Value = serde_json::from_str(&health_body).unwrap();
        assert_eq!(health["status"], "ok");

        let path = format!("/v1/resolve?room_id={}", room.room_id());
        let (code, resolve_body) = http_get(handle.addr(), &path).await;
        assert_eq!(code, 200);
        let assignment: RoomAssignment = serde_json::from_str(&resolve_body).unwrap();
        assert_eq!(assignment.room_id, room.room_id());
        assert_eq!(assignment.relay_pk, handle.relay_pk());
        assert!(assignment.verify(None).is_ok());

        handle.shutdown().await;
    }

    #[tokio::test]
    async fn two_pc_transfer_rollback_concurrent_and_offline_player() {
        let handle = spawn_relay(test_config()).await.unwrap();
        let room = noctune_connect_proto::RoomIdentity::generate().unwrap();
        let dev_a = DeviceIdentity::generate().unwrap();
        let dev_b = DeviceIdentity::generate().unwrap();
        let cert_a = room.sign_device_cert(dev_a.device_pk, 100).unwrap();
        let cert_b = room.sign_device_cert(dev_b.device_pk, 100).unwrap();

        let (mut ws_a, _, _) = connect_authed(
            handle.ws_url(),
            room.room_id(),
            &dev_a,
            &cert_a,
            "A",
        )
        .await
        .unwrap();
        let (mut ws_b, _, _) = connect_authed(
            handle.ws_url(),
            room.room_id(),
            &dev_b,
            &cert_b,
            "B",
        )
        .await
        .unwrap();

        // Fast commit to A at epoch 1
        let proof1 = dev_a
            .sign_transfer_proof(
                room.room_id(),
                cert_a.clone(),
                dev_a.device_pk,
                [1u8; 16],
                1,
                false,
            )
            .unwrap();
        send_wire(
            &mut ws_a,
            &WireMessage::TransferBegin {
                target_device_pk: dev_a.device_pk,
                expected_playback_epoch: 1,
                proof: proof1,
            },
        )
        .await;
        let committed_a = recv_until(&mut ws_a, |m| matches!(m, WireMessage::TransferCommit { .. })).await;
        assert!(matches!(
            committed_a,
            WireMessage::TransferCommit {
                new_playback_epoch: 1,
                ..
            }
        ));

        // 5-step 2PC transfer A -> B at epoch 2
        let proof2 = dev_b
            .sign_transfer_proof(
                room.room_id(),
                cert_b.clone(),
                dev_b.device_pk,
                [2u8; 16],
                2,
                false,
            )
            .unwrap();
        send_wire(
            &mut ws_b,
            &WireMessage::TransferBegin {
                target_device_pk: dev_b.device_pk,
                expected_playback_epoch: 2,
                proof: proof2,
            },
        )
        .await;

        let WireMessage::TransferPrepare { transfer_id, .. } =
            recv_until(&mut ws_b, |m| matches!(m, WireMessage::TransferPrepare { .. })).await
        else {
            unreachable!();
        };

        // Concurrent TransferBegin while Preparing must abort the second request
        let proof_race = dev_a
            .sign_transfer_proof(
                room.room_id(),
                cert_a.clone(),
                dev_a.device_pk,
                [99u8; 16],
                2,
                false,
            )
            .unwrap();
        send_wire(
            &mut ws_a,
            &WireMessage::TransferBegin {
                target_device_pk: dev_a.device_pk,
                expected_playback_epoch: 2,
                proof: proof_race,
            },
        )
        .await;
        let abort_race = recv_until(&mut ws_a, |m| matches!(m, WireMessage::TransferAbort { .. })).await;
        assert!(matches!(
            abort_race,
            WireMessage::TransferAbort { reason, .. } if reason == "transfer_in_progress"
        ));

        // Complete first transfer: Ready -> FreezeAndYield -> YieldAck -> Commit(42_500)
        send_wire(
            &mut ws_b,
            &WireMessage::TransferReady {
                transfer_id,
                target_device_pk: dev_b.device_pk,
            },
        )
        .await;
        let WireMessage::FreezeAndYield {
            transfer_id: freeze_tid,
            ..
        } = recv_until(&mut ws_a, |m| matches!(m, WireMessage::FreezeAndYield { .. })).await
        else {
            unreachable!();
        };
        assert_eq!(freeze_tid, transfer_id);
        send_wire(
            &mut ws_a,
            &WireMessage::YieldAck {
                transfer_id: freeze_tid,
                exact_pos_ms: 42_500,
            },
        )
        .await;
        let committed_b = recv_until(&mut ws_b, |m| matches!(m, WireMessage::TransferCommit { .. })).await;
        assert!(matches!(
            committed_b,
            WireMessage::TransferCommit {
                new_playback_epoch: 2,
                start_pos_ms: Some(42_500),
                ..
            }
        ));

        // Rollback on TransferPrepareError (B -> A epoch 3): B must NOT get FreezeAndYield
        let proof3 = dev_a
            .sign_transfer_proof(
                room.room_id(),
                cert_a.clone(),
                dev_a.device_pk,
                [3u8; 16],
                3,
                false,
            )
            .unwrap();
        send_wire(
            &mut ws_a,
            &WireMessage::TransferBegin {
                target_device_pk: dev_a.device_pk,
                expected_playback_epoch: 3,
                proof: proof3,
            },
        )
        .await;
        let WireMessage::TransferPrepare {
            transfer_id: tid3, ..
        } = recv_until(&mut ws_a, |m| matches!(m, WireMessage::TransferPrepare { .. })).await
        else {
            unreachable!();
        };
        send_wire(
            &mut ws_a,
            &WireMessage::TransferPrepareError {
                transfer_id: tid3,
                reason: "track_unavailable".to_string(),
            },
        )
        .await;
        let abort_err = recv_until(&mut ws_a, |m| matches!(m, WireMessage::TransferAbort { .. })).await;
        assert!(matches!(
            abort_err,
            WireMessage::TransferAbort { reason, .. } if reason == "track_unavailable"
        ));

        // Offline active player B: disconnect B, then A transfers to itself -> skips 2s wait & commits start_pos_ms: None
        let _ = ws_b.close(None).await;
        drop(ws_b);
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;

        let proof4 = dev_a
            .sign_transfer_proof(
                room.room_id(),
                cert_a.clone(),
                dev_a.device_pk,
                [4u8; 16],
                3,
                false,
            )
            .unwrap();
        send_wire(
            &mut ws_a,
            &WireMessage::TransferBegin {
                target_device_pk: dev_a.device_pk,
                expected_playback_epoch: 3,
                proof: proof4,
            },
        )
        .await;
        let WireMessage::TransferPrepare {
            transfer_id: tid4, ..
        } = recv_until(&mut ws_a, |m| matches!(m, WireMessage::TransferPrepare { .. })).await
        else {
            unreachable!();
        };
        send_wire(
            &mut ws_a,
            &WireMessage::TransferReady {
                transfer_id: tid4,
                target_device_pk: dev_a.device_pk,
            },
        )
        .await;
        let committed_offline =
            recv_until(&mut ws_a, |m| matches!(m, WireMessage::TransferCommit { .. })).await;
        assert!(matches!(
            committed_offline,
            WireMessage::TransferCommit {
                new_playback_epoch: 3,
                start_pos_ms: None,
                ..
            }
        ));

        handle.shutdown().await;
    }

    #[tokio::test]
    async fn recovery_claim_selects_winner_and_broadcasts_pause_and_yield() {
        let handle = spawn_relay(test_config()).await.unwrap();
        let room = noctune_connect_proto::RoomIdentity::generate().unwrap();
        let dev_a = DeviceIdentity::generate().unwrap();
        let dev_b = DeviceIdentity::generate().unwrap();
        let cert_a = room.sign_device_cert(dev_a.device_pk, 100).unwrap();
        let cert_b = room.sign_device_cert(dev_b.device_pk, 100).unwrap();

        let (mut ws_a, gen_a, _) = connect_authed(
            handle.ws_url(),
            room.room_id(),
            &dev_a,
            &cert_a,
            "A",
        )
        .await
        .unwrap();
        let (mut ws_b, gen_b, _) = connect_authed(
            handle.ws_url(),
            room.room_id(),
            &dev_b,
            &cert_b,
            "B",
        )
        .await
        .unwrap();
        assert_eq!(gen_a, gen_b);

        let sig_a = dev_a
            .sign_recovery_claim(room.room_id(), gen_a, 4, 1000, false)
            .unwrap();
        let sig_b = dev_b
            .sign_recovery_claim(room.room_id(), gen_b, 3, 2000, true)
            .unwrap();

        send_wire(
            &mut ws_a,
            &WireMessage::RecoveryClaim {
                last_epoch: 4,
                is_playing: false,
                last_user_action_ms: 1000,
                device_pk: dev_a.device_pk,
                cert: cert_a,
                sig: sig_a,
            },
        )
        .await;
        send_wire(
            &mut ws_b,
            &WireMessage::RecoveryClaim {
                last_epoch: 3,
                is_playing: true,
                last_user_action_ms: 2000,
                device_pk: dev_b.device_pk,
                cert: cert_b.clone(),
                sig: sig_b,
            },
        )
        .await;

        // Winner B (is_playing=true) receives RecoveryWon with new_playback_epoch = max(4,3)+1 = 5
        let WireMessage::RecoveryWon {
            new_playback_epoch,
            losing_device_pks,
        } = recv_until(&mut ws_b, |m| matches!(m, WireMessage::RecoveryWon { .. })).await
        else {
            unreachable!();
        };
        assert_eq!(new_playback_epoch, 5);
        assert_eq!(losing_device_pks, vec![dev_a.device_pk]);

        let recovery_proof = dev_b
            .sign_transfer_proof(
                room.room_id(),
                cert_b,
                dev_b.device_pk,
                [77u8; 16],
                new_playback_epoch,
                true,
            )
            .unwrap();
        send_wire(
            &mut ws_b,
            &WireMessage::RecoveryYieldBroadcast {
                new_playback_epoch,
                proof: recovery_proof,
            },
        )
        .await;

        let WireMessage::PauseAndYield {
            new_active_device_pk,
            new_playback_epoch: yield_epoch,
            proof,
            ..
        } = recv_until(&mut ws_a, |m| matches!(m, WireMessage::PauseAndYield { .. })).await
        else {
            unreachable!();
        };
        assert_eq!(new_active_device_pk, dev_b.device_pk);
        assert_eq!(yield_epoch, 5);
        assert!(proof.verify(room.room_id(), 4, &HashSet::new()).is_ok());

        handle.shutdown().await;
    }

    #[tokio::test]
    async fn revoke_kicks_target_delivers_offline_key_and_resyncs_after_restart() {
        let handle = spawn_relay(test_config()).await.unwrap();
        let room = noctune_connect_proto::RoomIdentity::generate().unwrap();
        let dev_a = DeviceIdentity::generate().unwrap();
        let dev_b = DeviceIdentity::generate().unwrap();
        let dev_c = DeviceIdentity::generate().unwrap();
        let cert_a = room.sign_device_cert(dev_a.device_pk, 100).unwrap();
        let cert_b = room.sign_device_cert(dev_b.device_pk, 100).unwrap();
        let cert_c = room.sign_device_cert(dev_c.device_pk, 100).unwrap();

        let mut manifest = RoomManifest::new_signed(
            &room,
            vec![
                TrustedDeviceEntry {
                    device_pk: dev_a.device_pk,
                    device_name: "A".to_string(),
                    device_kind: DeviceKind::Desktop,
                    cert: cert_a.clone(),
                    added_at_ms: 100,
                },
                TrustedDeviceEntry {
                    device_pk: dev_b.device_pk,
                    device_name: "B".to_string(),
                    device_kind: DeviceKind::Desktop,
                    cert: cert_b.clone(),
                    added_at_ms: 100,
                },
                TrustedDeviceEntry {
                    device_pk: dev_c.device_pk,
                    device_name: "C".to_string(),
                    device_kind: DeviceKind::Android,
                    cert: cert_c.clone(),
                    added_at_ms: 100,
                },
            ],
            100,
        )
        .unwrap();

        // Connect A and C (B stays offline during revocation)
        let (mut ws_a, _, _) =
            connect_authed(handle.ws_url(), room.room_id(), &dev_a, &cert_a, "A")
                .await
                .unwrap();
        let (mut ws_c, _, _) =
            connect_authed(handle.ws_url(), room.room_id(), &dev_c, &cert_c, "C")
                .await
                .unwrap();

        let (revoke, _new_key, wrapped_keys) = room
            .revoke_device_and_rotate(&mut manifest, dev_c.device_pk, 2, 200)
            .unwrap();
        let manifest_blob = Bytes::from(serde_json::to_vec(&manifest).unwrap());
        send_wire(
            &mut ws_a,
            &WireMessage::RevokeDeviceMsg {
                revoke,
                wrapped_keys: wrapped_keys.clone(),
                manifest_blob: manifest_blob.clone(),
            },
        )
        .await;

        // C must be kicked immediately
        let c_closed = tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while let Some(Ok(frame)) = ws_c.next().await {
                if matches!(frame, Message::Close(_)) {
                    return true;
                }
            }
            true
        })
        .await
        .unwrap();
        assert!(c_closed);

        // C reconnect must be rejected with AuthError("revoked")
        let err_c = connect_authed(handle.ws_url(), room.room_id(), &dev_c, &cert_c, "C")
            .await
            .unwrap_err();
        assert_eq!(err_c, "revoked");

        // Offline B reconnects and receives its WrappedGroupKey in AuthOk
        let (_ws_b, _, wrapped_opt) =
            connect_authed(handle.ws_url(), room.room_id(), &dev_b, &cert_b, "B")
                .await
                .unwrap();
        let wk = wrapped_opt.expect("offline B must receive wrapped_key on AuthOk");
        assert_eq!(wk.recipient_device_pk, dev_b.device_pk);

        handle.shutdown().await;

        // Relay restart simulation: fresh relay has empty RAM revoked_pks
        let handle2 = spawn_relay(test_config()).await.unwrap();
        let (mut ws_c2, _, _) =
            connect_authed(handle2.ws_url(), room.room_id(), &dev_c, &cert_c, "C")
                .await
                .unwrap();
        let (mut ws_a2, _, _) =
            connect_authed(handle2.ws_url(), room.room_id(), &dev_a, &cert_a, "A")
                .await
                .unwrap();

        // Unsigned SyncManifest with non-empty wrapped_keys must be rejected
        send_wire(
            &mut ws_a2,
            &WireMessage::SyncManifest {
                manifest_seq: manifest.manifest_seq,
                manifest_blob: manifest_blob.clone(),
                wrapped_keys: wrapped_keys.clone(),
                wrapped_keys_sig: None,
                register_device: None,
            },
        )
        .await;
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;

        let wrapped_keys_sig = room
            .sign_sync_wrapped_keys(manifest.manifest_seq, &wrapped_keys)
            .unwrap();
        send_wire(
            &mut ws_a2,
            &WireMessage::SyncManifest {
                manifest_seq: manifest.manifest_seq,
                manifest_blob,
                wrapped_keys,
                wrapped_keys_sig: Some(wrapped_keys_sig),
                register_device: None,
            },
        )
        .await;

        // C2 must be immediately kicked once A2 resyncs the signed manifest!
        let c2_kicked = tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while let Some(Ok(frame)) = ws_c2.next().await {
                if matches!(frame, Message::Close(_)) {
                    return true;
                }
            }
            true
        })
        .await
        .unwrap();
        assert!(c2_kicked);

        handle2.shutdown().await;
    }

    #[tokio::test]
    async fn enforces_room_device_limit_and_ip_conn_limit() {
        let mut cfg = test_config();
        cfg.max_devices_per_room = 2;
        cfg.max_conns_per_ip = 3;
        let handle = spawn_relay(cfg).await.unwrap();
        let room = noctune_connect_proto::RoomIdentity::generate().unwrap();

        let d1 = DeviceIdentity::generate().unwrap();
        let d2 = DeviceIdentity::generate().unwrap();
        let d3 = DeviceIdentity::generate().unwrap();
        let c1 = room.sign_device_cert(d1.device_pk, 100).unwrap();
        let c2 = room.sign_device_cert(d2.device_pk, 100).unwrap();
        let c3 = room.sign_device_cert(d3.device_pk, 100).unwrap();

        let (_ws1, _, _) = connect_authed(handle.ws_url(), room.room_id(), &d1, &c1, "D1")
            .await
            .unwrap();
        let (_ws2, _, _) = connect_authed(handle.ws_url(), room.room_id(), &d2, &c2, "D2")
            .await
            .unwrap();

        // 3rd distinct device in room gets AuthError("room_full")
        let err = connect_authed(handle.ws_url(), room.room_id(), &d3, &c3, "D3")
            .await
            .unwrap_err();
        assert_eq!(err, "room_full");

        // 4th concurrent TCP connection from 127.0.0.1 hits max_conns_per_ip=3 and receives HTTP 429
        let _extra_tcp = TcpStream::connect(handle.addr()).await.unwrap();
        let (code, _) = http_get(handle.addr(), "/healthz").await;
        assert_eq!(code, 429);

        handle.shutdown().await;
    }

    #[tokio::test]
    async fn concurrent_room_joins_always_deliver_auth_ok_first() {
        let handle = spawn_relay(test_config()).await.unwrap();
        let room = noctune_connect_proto::RoomIdentity::generate().unwrap();
        let mut tasks = Vec::new();
        for i in 0..16 {
            let ws_url = handle.ws_url().to_string();
            let room_id = room.room_id();
            let dev = DeviceIdentity::generate().unwrap();
            let cert = room.sign_device_cert(dev.device_pk, 100).unwrap();
            tasks.push(tokio::spawn(async move {
                connect_authed(&ws_url, room_id, &dev, &cert, &format!("dev-{i}")).await
            }));
        }
        for t in tasks {
            assert!(t.await.unwrap().is_ok());
        }
        handle.shutdown().await;
    }

    async fn connect_authed_full(
        ws_url: &str,
        room_id: RoomId,
        dev: &DeviceIdentity,
        cert: &DeviceCert,
        name: &str,
    ) -> (
        WsClient,
        noctune_connect_proto::SessionVersion,
        Option<PubKey32>,
        Option<Bytes>,
    ) {
        let (mut ws, _) = connect_async(ws_url).await.unwrap();
        let challenge_msg = ws.next().await.unwrap().unwrap();
        let WireMessage::AuthChallenge {
            nonce,
            server_generation,
            ..
        } = serde_json::from_str::<WireMessage>(&challenge_msg.into_text().unwrap()).unwrap()
        else {
            panic!("expected AuthChallenge");
        };
        let sig = dev
            .sign_auth_challenge(room_id, &nonce, server_generation)
            .unwrap();
        send_wire(
            &mut ws,
            &WireMessage::AuthResponse {
                room_id,
                device_pk: dev.device_pk,
                device_name: name.to_string(),
                device_kind: DeviceKind::Desktop,
                cert: cert.clone(),
                capabilities: DeviceCapabilities::default(),
                last_playback_epoch: 0,
                sig,
            },
        )
        .await;
        let reply = ws.next().await.unwrap().unwrap();
        match serde_json::from_str::<WireMessage>(&reply.into_text().unwrap()).unwrap() {
            WireMessage::AuthOk {
                session_version,
                active_device_pk,
                latest_state,
                ..
            } => (ws, session_version, active_device_pk, latest_state),
            other => panic!("expected AuthOk, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn empty_room_preserves_state_across_transient_disconnect() {
        let handle = spawn_relay(test_config()).await.unwrap();
        let room = noctune_connect_proto::RoomIdentity::generate().unwrap();
        let group_key = room.initial_group_key().unwrap();
        let dev_a = DeviceIdentity::generate().unwrap();
        let dev_b = DeviceIdentity::generate().unwrap();
        let cert_a = room.sign_device_cert(dev_a.device_pk, 100).unwrap();
        let cert_b = room.sign_device_cert(dev_b.device_pk, 100).unwrap();

        let (mut ws_a, _, _) =
            connect_authed(handle.ws_url(), room.room_id(), &dev_a, &cert_a, "A")
                .await
                .unwrap();

        let proof1 = dev_a
            .sign_transfer_proof(
                room.room_id(),
                cert_a.clone(),
                dev_a.device_pk,
                [1u8; 16],
                1,
                false,
            )
            .unwrap();
        send_wire(
            &mut ws_a,
            &WireMessage::TransferBegin {
                target_device_pk: dev_a.device_pk,
                expected_playback_epoch: 1,
                proof: proof1,
            },
        )
        .await;
        let _ = recv_until(&mut ws_a, |m| matches!(m, WireMessage::TransferCommit { .. })).await;

        let snap_payload = noctune_connect_proto::E2ePayload::StateSnapshot {
            cmd_id: [10u8; 16],
            clock: noctune_connect_proto::PlaybackClock::new(
                77_000,
                1_700_000_000_000,
                1.0,
                noctune_connect_proto::ClockState::Playing,
            ),
            queue_rev: 1,
            active_item_id: Some(1),
            current_track: None,
            context: noctune_connect_proto::PlaybackContext::Liked,
            shuffle: false,
            smart_shuffle: false,
            repeat: noctune_connect_proto::RepeatModeWire::None,
            dj_enabled: false,
            volume: 0.9,
            muted: false,
            speed_pitch: 1.0,
            uncensor: None,
        };
        let snap_env = noctune_connect_proto::E2eEnvelope::seal(
            room.room_id(),
            &group_key,
            dev_a.device_pk,
            1,
            1,
            &snap_payload,
        )
        .unwrap();
        send_wire(&mut ws_a, &WireMessage::StateRealtime(snap_env.clone())).await;
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;

        // Disconnect last device (room has 0 connected devices now).
        let _ = ws_a.close(None).await;
        drop(ws_a);
        tokio::time::sleep(std::time::Duration::from_millis(120)).await;

        // Reconnecting/joining device within EMPTY_ROOM_STATE_TTL must still get epoch, active_device_pk, and latest_state.
        let (_ws_b, ver, active_pk, latest_state) =
            connect_authed_full(handle.ws_url(), room.room_id(), &dev_b, &cert_b, "B").await;
        assert_eq!(ver.playback_epoch, 1);
        assert_eq!(active_pk, Some(dev_a.device_pk));
        let state_bytes = latest_state.expect("latest_state preserved while room temporarily empty");
        let parsed: noctune_connect_proto::E2eEnvelope =
            serde_json::from_slice(&state_bytes).unwrap();
        assert_eq!(parsed, snap_env);

        handle.shutdown().await;
    }

    #[tokio::test]
    async fn transfer_begin_rejected_during_active_recovery_window() {
        let handle = spawn_relay(test_config()).await.unwrap();
        let room = noctune_connect_proto::RoomIdentity::generate().unwrap();
        let dev_a = DeviceIdentity::generate().unwrap();
        let dev_b = DeviceIdentity::generate().unwrap();
        let cert_a = room.sign_device_cert(dev_a.device_pk, 100).unwrap();
        let cert_b = room.sign_device_cert(dev_b.device_pk, 100).unwrap();

        let (mut ws_a, server_gen, _) =
            connect_authed(handle.ws_url(), room.room_id(), &dev_a, &cert_a, "A")
                .await
                .unwrap();
        let (mut ws_b, _, _) =
            connect_authed(handle.ws_url(), room.room_id(), &dev_b, &cert_b, "B")
                .await
                .unwrap();

        let sig_a = dev_a
            .sign_recovery_claim(room.room_id(), server_gen, 2, 1000, true)
            .unwrap();
        send_wire(
            &mut ws_a,
            &WireMessage::RecoveryClaim {
                last_epoch: 2,
                is_playing: true,
                last_user_action_ms: 1000,
                device_pk: dev_a.device_pk,
                cert: cert_a,
                sig: sig_a,
            },
        )
        .await;
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;

        let proof_b = dev_b
            .sign_transfer_proof(
                room.room_id(),
                cert_b,
                dev_b.device_pk,
                [44u8; 16],
                1,
                false,
            )
            .unwrap();
        send_wire(
            &mut ws_b,
            &WireMessage::TransferBegin {
                target_device_pk: dev_b.device_pk,
                expected_playback_epoch: 1,
                proof: proof_b,
            },
        )
        .await;

        let abort = recv_until(&mut ws_b, |m| matches!(m, WireMessage::TransferAbort { .. })).await;
        assert!(matches!(
            abort,
            WireMessage::TransferAbort { reason, .. } if reason == "recovery_in_progress"
        ));

        handle.shutdown().await;
    }

    #[tokio::test]
    async fn clock_sync_does_not_overwrite_latest_state_snapshot() {
        let handle = spawn_relay(test_config()).await.unwrap();
        let room = noctune_connect_proto::RoomIdentity::generate().unwrap();
        let group_key = room.initial_group_key().unwrap();
        let dev_a = DeviceIdentity::generate().unwrap();
        let dev_b = DeviceIdentity::generate().unwrap();
        let dev_c = DeviceIdentity::generate().unwrap();
        let cert_a = room.sign_device_cert(dev_a.device_pk, 100).unwrap();
        let cert_b = room.sign_device_cert(dev_b.device_pk, 100).unwrap();
        let cert_c = room.sign_device_cert(dev_c.device_pk, 100).unwrap();

        let (mut ws_a, _, _) =
            connect_authed(handle.ws_url(), room.room_id(), &dev_a, &cert_a, "A")
                .await
                .unwrap();
        let (mut ws_b, _, _) =
            connect_authed(handle.ws_url(), room.room_id(), &dev_b, &cert_b, "B")
                .await
                .unwrap();

        let snap_payload = noctune_connect_proto::E2ePayload::StateSnapshot {
            cmd_id: [1u8; 16],
            clock: noctune_connect_proto::PlaybackClock::new(
                55_000,
                1_700_000_000_000,
                1.0,
                noctune_connect_proto::ClockState::Playing,
            ),
            queue_rev: 1,
            active_item_id: Some(5),
            current_track: None,
            context: noctune_connect_proto::PlaybackContext::Liked,
            shuffle: false,
            smart_shuffle: false,
            repeat: noctune_connect_proto::RepeatModeWire::None,
            dj_enabled: false,
            volume: 1.0,
            muted: false,
            speed_pitch: 1.0,
            uncensor: None,
        };
        let snap_env = noctune_connect_proto::E2eEnvelope::seal(
            room.room_id(),
            &group_key,
            dev_a.device_pk,
            0,
            1,
            &snap_payload,
        )
        .unwrap();
        send_wire(&mut ws_a, &WireMessage::StateRealtime(snap_env.clone())).await;
        let _ = recv_until(&mut ws_b, |m| matches!(m, WireMessage::StateRealtime(_))).await;

        let clock_payload = noctune_connect_proto::E2ePayload::ClockSync {
            cmd_id: [2u8; 16],
            clock: noctune_connect_proto::PlaybackClock::new(
                56_000,
                1_700_000_001_000,
                1.0,
                noctune_connect_proto::ClockState::Playing,
            ),
        };
        let clock_env = noctune_connect_proto::E2eEnvelope::seal(
            room.room_id(),
            &group_key,
            dev_a.device_pk,
            0,
            2,
            &clock_payload,
        )
        .unwrap();
        send_wire(&mut ws_a, &WireMessage::StateRealtime(clock_env.clone())).await;
        let rx_clock = recv_until(&mut ws_b, |m| matches!(m, WireMessage::StateRealtime(_))).await;
        assert!(matches!(
            rx_clock,
            WireMessage::StateRealtime(env) if env == clock_env
        ));

        // New device C joining must receive StateSnapshot in AuthOk.latest_state, NOT ClockSync!
        let (_ws_c, _, _, latest_state) =
            connect_authed_full(handle.ws_url(), room.room_id(), &dev_c, &cert_c, "C").await;
        let state_bytes = latest_state.expect("latest_state should be present");
        let parsed: noctune_connect_proto::E2eEnvelope =
            serde_json::from_slice(&state_bytes).unwrap();
        assert_eq!(parsed, snap_env);

        handle.shutdown().await;
    }

    #[tokio::test]
    async fn spoofed_envelope_sender_is_rejected_and_kicked() {
        let handle = spawn_relay(test_config()).await.unwrap();
        let room = noctune_connect_proto::RoomIdentity::generate().unwrap();
        let group_key = room.initial_group_key().unwrap();
        let dev_a = DeviceIdentity::generate().unwrap();
        let dev_b = DeviceIdentity::generate().unwrap();
        let cert_a = room.sign_device_cert(dev_a.device_pk, 100).unwrap();
        let cert_b = room.sign_device_cert(dev_b.device_pk, 100).unwrap();

        let (mut ws_a, _, _) =
            connect_authed(handle.ws_url(), room.room_id(), &dev_a, &cert_a, "A")
                .await
                .unwrap();
        let (mut ws_b, _, _) =
            connect_authed(handle.ws_url(), room.room_id(), &dev_b, &cert_b, "B")
                .await
                .unwrap();

        // A spoofs sender_device_pk = dev_b.device_pk inside CommandCritical
        let spoof_payload = noctune_connect_proto::E2ePayload::RemoteCommand {
            cmd_id: [88u8; 16],
            command: noctune_connect_proto::RemotePlaybackCmd::Pause,
        };
        let spoof_env = noctune_connect_proto::E2eEnvelope::seal(
            room.room_id(),
            &group_key,
            dev_b.device_pk,
            0,
            999,
            &spoof_payload,
        )
        .unwrap();
        send_wire(&mut ws_a, &WireMessage::CommandCritical(spoof_env)).await;

        // A must be kicked immediately
        let a_kicked = tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while let Some(item) = ws_a.next().await {
                match item {
                    Ok(Message::Close(_)) | Err(_) => return true,
                    Ok(_) => {}
                }
            }
            true
        })
        .await
        .unwrap();
        assert!(a_kicked);

        // B must NOT receive the spoofed CommandCritical
        let got_spoof = tokio::time::timeout(std::time::Duration::from_millis(150), async {
            while let Some(Ok(Message::Text(txt))) = ws_b.next().await {
                if let Ok(WireMessage::CommandCritical(_)) = serde_json::from_str::<WireMessage>(&txt)
                {
                    return true;
                }
            }
            false
        })
        .await
        .unwrap_or(false);
        assert!(!got_spoof);

        handle.shutdown().await;
    }

    async fn http_req_with_real_ip(
        addr: SocketAddr,
        method: &str,
        path: &str,
        body: &str,
        x_real_ip: Option<&str>,
    ) -> (u16, String) {
        let mut sock = TcpStream::connect(addr).await.unwrap();
        let ip_hdr = x_real_ip
            .map(|ip| format!("X-Real-IP: {ip}\r\n"))
            .unwrap_or_default();
        let raw = format!(
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\n{ip_hdr}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        sock.write_all(raw.as_bytes()).await.unwrap();
        let mut resp = Vec::new();
        sock.read_to_end(&mut resp).await.unwrap();
        let text = String::from_utf8_lossy(&resp).to_string();
        let code = text
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(0);
        let body_out = text
            .split_once("\r\n\r\n")
            .map(|(_, b)| b.to_string())
            .unwrap_or_default();
        (code, body_out)
    }

    async fn connect_ws_with_real_ip(
        ws_url: &str,
        x_real_ip: &str,
    ) -> Result<WsClient, String> {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        let mut req = ws_url.into_client_request().map_err(|e| e.to_string())?;
        req.headers_mut().insert(
            "X-Real-IP",
            x_real_ip.parse().map_err(|e: hyper::header::InvalidHeaderValue| e.to_string())?,
        );
        let (ws, _) = connect_async(req).await.map_err(|e| e.to_string())?;
        Ok(ws)
    }

    #[tokio::test]
    async fn trusted_proxy_x_real_ip_isolates_rate_limits_and_prevents_direct_spoofing() {
        // 1. Direct mode (trusted_proxies empty): spoofing X-Real-IP MUST NOT bypass /v1/resolve limit
        let mut direct_cfg = test_config();
        direct_cfg.resolve_burst = 2;
        direct_cfg.resolve_refill_per_sec = 0.01;
        let direct_handle = spawn_relay(direct_cfg).await.unwrap();
        let room_hex = noctune_connect_proto::RoomIdentity::generate()
            .unwrap()
            .room_id()
            .to_hex();
        let resolve_path = format!("/v1/resolve?room_id={room_hex}");

        let (c1, _) = http_req_with_real_ip(direct_handle.addr(), "GET", &resolve_path, "", Some("198.51.100.1")).await;
        let (c2, _) = http_req_with_real_ip(direct_handle.addr(), "GET", &resolve_path, "", Some("198.51.100.2")).await;
        let (c3, _) = http_req_with_real_ip(direct_handle.addr(), "GET", &resolve_path, "", Some("198.51.100.3")).await;
        assert_eq!(c1, 200);
        assert_eq!(c2, 200);
        assert_eq!(c3, 429, "spoofed X-Real-IP must be ignored without trusted_proxies");
        direct_handle.shutdown().await;

        // 2. Trusted proxy mode (127.0.0.1 trusted): attacker IP gets rate-limited/capped on
        //    /v1/resolve, /v1/pair, and /v1/ws while an honest client IP stays completely unaffected!
        let mut proxy_cfg = test_config();
        proxy_cfg.trusted_proxies = vec!["127.0.0.1".to_string(), "::1".to_string()];
        proxy_cfg.resolve_burst = 2;
        proxy_cfg.resolve_refill_per_sec = 0.01;
        proxy_cfg.max_pairing_slots_per_ip = 2;
        proxy_cfg.max_conns_per_ip = 2;
        proxy_cfg.handshake_burst = 10;
        proxy_cfg.handshake_refill_per_sec = 10.0;
        let proxy_handle = spawn_relay(proxy_cfg).await.unwrap();

        let attacker = "203.0.113.10";
        let honest = "198.51.100.7";

        // 2a. /v1/resolve per-real-IP isolation + 60s signature cache hit
        let (r1, b1) = http_req_with_real_ip(proxy_handle.addr(), "GET", &resolve_path, "", Some(attacker)).await;
        let (r2, b2) = http_req_with_real_ip(proxy_handle.addr(), "GET", &resolve_path, "", Some(attacker)).await;
        let (r3, _) = http_req_with_real_ip(proxy_handle.addr(), "GET", &resolve_path, "", Some(attacker)).await;
        assert_eq!(r1, 200);
        assert_eq!(r2, 200);
        assert_eq!(b1, b2, "repeated /v1/resolve for same room_id must serve cached signed assignment");
        assert_eq!(r3, 429, "attacker IP must be rate-limited on /v1/resolve");
        let (rh, _) = http_req_with_real_ip(proxy_handle.addr(), "GET", &resolve_path, "", Some(honest)).await;
        assert_eq!(rh, 200, "honest user IP behind same Caddy proxy must NOT be affected by attacker");

        // 2b. /v1/pair per-real-IP active slot cap
        let create_body = r#"{"action":"create"}"#;
        let (p1, _) = http_req_with_real_ip(proxy_handle.addr(), "POST", "/v1/pair", create_body, Some(attacker)).await;
        let (p2, _) = http_req_with_real_ip(proxy_handle.addr(), "POST", "/v1/pair", create_body, Some(attacker)).await;
        let (p3, b3) = http_req_with_real_ip(proxy_handle.addr(), "POST", "/v1/pair", create_body, Some(attacker)).await;
        assert_eq!(p1, 200);
        assert_eq!(p2, 200);
        assert_eq!(p3, 429);
        assert!(b3.contains("too_many_pairing_slots"));
        let (ph, _) = http_req_with_real_ip(proxy_handle.addr(), "POST", "/v1/pair", create_body, Some(honest)).await;
        assert_eq!(ph, 200, "honest user IP must still create SPAKE2 pairing slots");

        // 2c. /v1/ws per-real-IP connection cap behind trusted proxy
        let _ws_att_1 = connect_ws_with_real_ip(proxy_handle.ws_url(), attacker).await.unwrap();
        let _ws_att_2 = connect_ws_with_real_ip(proxy_handle.ws_url(), attacker).await.unwrap();
        let ws_att_3 = connect_ws_with_real_ip(proxy_handle.ws_url(), attacker).await;
        assert!(ws_att_3.is_err(), "3rd WS from attacker IP must fail with 429");
        let _ws_honest = connect_ws_with_real_ip(proxy_handle.ws_url(), honest)
            .await
            .expect("honest user IP must still connect over WS behind same proxy");

        proxy_handle.shutdown().await;
    }

    #[tokio::test]
    async fn enforces_max_rooms_and_minimal_healthz_metrics() {
        let mut cfg = test_config();
        cfg.max_rooms = 2;
        cfg.expose_healthz_metrics = false;
        let handle = spawn_relay(cfg).await.unwrap();

        let (code, body) = http_get(handle.addr(), "/healthz").await;
        assert_eq!(code, 200);
        let parsed: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(parsed["status"], "ok");
        assert!(parsed.get("active_conns").is_none());
        assert!(parsed.get("active_rooms").is_none());
        assert!(parsed.get("bulk_mem_used_bytes").is_none());

        let r1 = noctune_connect_proto::RoomIdentity::generate().unwrap();
        let r2 = noctune_connect_proto::RoomIdentity::generate().unwrap();
        let r3 = noctune_connect_proto::RoomIdentity::generate().unwrap();

        let d1 = DeviceIdentity::generate().unwrap();
        let d1b = DeviceIdentity::generate().unwrap();
        let d2 = DeviceIdentity::generate().unwrap();
        let d3 = DeviceIdentity::generate().unwrap();
        let c1 = r1.sign_device_cert(d1.device_pk, 100).unwrap();
        let c1b = r1.sign_device_cert(d1b.device_pk, 100).unwrap();
        let c2 = r2.sign_device_cert(d2.device_pk, 100).unwrap();
        let c3 = r3.sign_device_cert(d3.device_pk, 100).unwrap();

        let (_ws1, _, _) = connect_authed(handle.ws_url(), r1.room_id(), &d1, &c1, "R1-A")
            .await
            .unwrap();
        let (_ws2, _, _) = connect_authed(handle.ws_url(), r2.room_id(), &d2, &c2, "R2-A")
            .await
            .unwrap();

        // Joining an ALREADY active room still succeeds even when at max_rooms
        let (_ws1b, _, _) = connect_authed(handle.ws_url(), r1.room_id(), &d1b, &c1b, "R1-B")
            .await
            .unwrap();

        // Spawning a 3rd room above max_rooms=2 MUST be rejected cleanly
        let err = connect_authed(handle.ws_url(), r3.room_id(), &d3, &c3, "R3-A")
            .await
            .unwrap_err();
        assert_eq!(err, "relay_at_capacity");

        handle.shutdown().await;
    }
}
