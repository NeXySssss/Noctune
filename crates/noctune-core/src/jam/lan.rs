use super::{
    BROADCAST_CAPACITY, HostStateSnapshot, JamIncomingEvent, JamRole, JamSnapshot, JamTransport,
    JamWireMessage, compensate_sync_position,
};
use anyhow::{Context, Result};
use futures_util::{SinkExt, StreamExt};
use parking_lot::{Mutex, RwLock};
use std::net::{IpAddr, Ipv4Addr, TcpListener as StdTcpListener, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, broadcast, mpsc, watch};
use tokio_tungstenite::tungstenite::Message;

const WS_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const WS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const WS_SEND_TIMEOUT: Duration = Duration::from_secs(5);
const WS_CLOSE_TIMEOUT: Duration = Duration::from_millis(500);
const MAX_LAN_PEERS: usize = 64;

async fn ws_send<S>(ws_tx: &mut S, msg: Message, timeout: Duration) -> bool
where
    S: SinkExt<Message> + Unpin,
{
    matches!(
        tokio::time::timeout(timeout, ws_tx.send(msg)).await,
        Ok(Ok(()))
    )
}

pub struct LanHostSetup {
    pub my_session: u64,
    pub port: u16,
    pub initial_state: JamWireMessage,
    pub event_tx: mpsc::UnboundedSender<JamIncomingEvent>,
    pub snapshot: Arc<RwLock<JamSnapshot>>,
    pub latest_host_state: Arc<RwLock<Option<HostStateSnapshot>>>,
    pub session_id: Arc<AtomicU64>,
}

pub struct LanHostHandles {
    pub snapshot: JamSnapshot,
    pub bcast_tx: broadcast::Sender<JamWireMessage>,
    pub shut_tx: watch::Sender<bool>,
}

pub(crate) fn bind_lan_listener(port: u16) -> Result<(StdTcpListener, u16)> {
    let std_listener = StdTcpListener::bind(("0.0.0.0", port))
        .with_context(|| format!("Failed to bind Jam LAN listener on 0.0.0.0:{port}"))?;
    std_listener
        .set_nonblocking(true)
        .context("Failed to enable non-blocking mode on Jam LAN listener")?;
    let actual_port = std_listener
        .local_addr()
        .context("Failed to inspect Jam LAN listener address")?
        .port();
    Ok((std_listener, actual_port))
}

#[allow(dead_code)]
pub fn spawn_lan_host(
    rt: &tokio::runtime::Handle,
    setup: LanHostSetup,
) -> Result<LanHostHandles> {
    let (std_listener, actual_port) = bind_lan_listener(setup.port)?;
    spawn_lan_host_with_listener(rt, std_listener, actual_port, setup)
}

pub(crate) fn spawn_lan_host_with_listener(
    rt: &tokio::runtime::Handle,
    std_listener: StdTcpListener,
    actual_port: u16,
    setup: LanHostSetup,
) -> Result<LanHostHandles> {
    let listener = {
        let _guard = rt.enter();
        TcpListener::from_std(std_listener)
            .context("Failed to register Jam LAN listener with Tokio runtime")?
    };

    let local_ip = detect_local_ipv4();
    let room_url = format!("ws://{local_ip}:{actual_port}");
    let snap = JamSnapshot {
        role: JamRole::Host,
        transport: JamTransport::LanWs,
        room_code: String::new(),
        room_url: room_url.clone(),
        peer_count: 0,
        relay_count: 0,
        p2p_peers: 0,
        status: format!("Локальная сеть · {local_ip}:{actual_port}"),
    };

    let (bcast_tx, _) = broadcast::channel::<JamWireMessage>(BROADCAST_CAPACITY);
    let (shut_tx, mut shut_rx) = watch::channel(false);

    *setup.latest_host_state.write() = Some(HostStateSnapshot::new(setup.initial_state));
    *setup.snapshot.write() = snap.clone();

    let peer_count = Arc::new(Mutex::new(0usize));
    let conn_limit = Arc::new(Semaphore::new(MAX_LAN_PEERS));
    let bcast_loop = bcast_tx.clone();
    let rt_clone = rt.clone();

    rt.spawn(async move {
        tracing::info!("Noctune Jam LAN host listening on 0.0.0.0:{actual_port} ({room_url})");

        loop {
            tokio::select! {
                biased;
                changed = shut_rx.changed() => {
                    if changed.is_err() || *shut_rx.borrow() {
                        break;
                    }
                }
                accepted = listener.accept() => {
                    match accepted {
                        Ok((stream, peer_addr)) => {
                            let Ok(permit) = conn_limit.clone().try_acquire_owned() else {
                                tracing::debug!("Noctune Jam LAN host reached max peers ({MAX_LAN_PEERS}), dropping {peer_addr}");
                                drop(stream);
                                continue;
                            };
                            let peer_ctx = LanPeerCtx {
                                my_session: setup.my_session,
                                shut_rx: shut_rx.clone(),
                                bcast_tx: bcast_loop.clone(),
                                latest_host_state: setup.latest_host_state.clone(),
                                snapshot: setup.snapshot.clone(),
                                session_id: setup.session_id.clone(),
                                peer_count: peer_count.clone(),
                                event_tx: setup.event_tx.clone(),
                            };

                            rt_clone.spawn(async move {
                                let _permit = permit;
                                handle_lan_peer(stream, peer_addr, peer_ctx).await;
                            });
                        }
                        Err(err) => {
                            tracing::warn!("Noctune Jam LAN host accept error: {err}");
                            tokio::time::sleep(Duration::from_millis(50)).await;
                        }
                    }
                }
            }
        }

        tracing::info!("Noctune Jam LAN host stopped ({room_url})");
    });

    Ok(LanHostHandles {
        snapshot: snap,
        bcast_tx,
        shut_tx,
    })
}

pub struct LanGuestSetup {
    pub my_session: u64,
    pub url: String,
    pub event_tx: mpsc::UnboundedSender<JamIncomingEvent>,
    pub snapshot: Arc<RwLock<JamSnapshot>>,
    pub session_id: Arc<AtomicU64>,
}

pub struct LanGuestHandles {
    pub snapshot: JamSnapshot,
    pub bcast_tx: broadcast::Sender<JamWireMessage>,
    pub shut_tx: watch::Sender<bool>,
}

pub fn spawn_lan_guest(rt: &tokio::runtime::Handle, setup: LanGuestSetup) -> LanGuestHandles {
    let normalized_url = normalize_ws_url(&setup.url);

    let snap = JamSnapshot {
        role: JamRole::Guest,
        transport: JamTransport::LanWs,
        room_code: String::new(),
        room_url: normalized_url.clone(),
        peer_count: 0,
        relay_count: 0,
        p2p_peers: 0,
        status: format!("Подключение к {normalized_url}…"),
    };

    let (bcast_tx, mut outgoing_rx) = broadcast::channel::<JamWireMessage>(BROADCAST_CAPACITY);
    let (shut_tx, mut shut_rx) = watch::channel(false);
    *setup.snapshot.write() = snap.clone();

    let snapshot_arc = setup.snapshot;
    let session_arc = setup.session_id;
    let event_tx = setup.event_tx;
    let my_session = setup.my_session;

    rt.spawn(async move {
        let connect_fut = tokio::time::timeout(
            WS_CONNECT_TIMEOUT,
            tokio_tungstenite::connect_async(&normalized_url),
        );
        let connect_res = tokio::select! {
            biased;
            _ = shut_rx.changed() => return,
            res = connect_fut => res,
        };

        let ws_stream = match connect_res {
            Ok(Ok((stream, _response))) => stream,
            Ok(Err(err)) => {
                tracing::warn!("Noctune Jam LAN guest failed to connect to {normalized_url}: {err}");
                if session_arc.load(Ordering::SeqCst) == my_session {
                    let failed_snap = JamSnapshot {
                        role: JamRole::Off,
                        transport: JamTransport::Off,
                        room_code: String::new(),
                        room_url: String::new(),
                        peer_count: 0,
                        relay_count: 0,
                        p2p_peers: 0,
                        status: format!("Ошибка подключения: {err}"),
                    };
                    *snapshot_arc.write() = failed_snap.clone();
                    let _ = event_tx.send(JamIncomingEvent::SnapshotChanged(failed_snap));
                    let _ = event_tx.send(JamIncomingEvent::Error(format!(
                        "Не удалось подключиться к {normalized_url}: {err}"
                    )));
                }
                return;
            }
            Err(_) => {
                tracing::warn!("Noctune Jam LAN guest timed out connecting to {normalized_url}");
                if session_arc.load(Ordering::SeqCst) == my_session {
                    let failed_snap = JamSnapshot {
                        role: JamRole::Off,
                        transport: JamTransport::Off,
                        room_code: String::new(),
                        room_url: String::new(),
                        peer_count: 0,
                        relay_count: 0,
                        p2p_peers: 0,
                        status: "Таймаут подключения".to_string(),
                    };
                    *snapshot_arc.write() = failed_snap.clone();
                    let _ = event_tx.send(JamIncomingEvent::SnapshotChanged(failed_snap));
                    let _ = event_tx.send(JamIncomingEvent::Error(format!(
                        "Не удалось подключиться к {normalized_url}: истёк таймаут"
                    )));
                }
                return;
            }
        };

        if session_arc.load(Ordering::SeqCst) == my_session {
            let connected_snap = {
                let mut st = snapshot_arc.write();
                st.status = format!("Локальная сеть · {normalized_url}");
                st.clone()
            };
            let _ = event_tx.send(JamIncomingEvent::SnapshotChanged(connected_snap));
        }

        let (mut ws_tx, mut ws_rx) = ws_stream.split();
        let mut local_shutdown = false;

        loop {
            tokio::select! {
                biased;
                changed = shut_rx.changed() => {
                    if changed.is_err() || *shut_rx.borrow() {
                        local_shutdown = true;
                        let _ = ws_send(&mut ws_tx, Message::Close(None), WS_CLOSE_TIMEOUT).await;
                        break;
                    }
                }
                outgoing = outgoing_rx.recv() => {
                    match outgoing {
                        Ok(wire_msg @ JamWireMessage::AddTrack { .. }) => {
                            if let Ok(text) = serde_json::to_string(&wire_msg)
                                && !ws_send(&mut ws_tx, Message::Text(text.into()), WS_SEND_TIMEOUT).await
                            {
                                tracing::warn!("Noctune Jam LAN guest send error or timeout");
                                if session_arc.load(Ordering::SeqCst) == my_session {
                                    let _ = event_tx.send(JamIncomingEvent::Error(
                                        "Ошибка отправки Jam".to_string(),
                                    ));
                                }
                                break;
                            }
                        }
                        Ok(_) => {}
                        Err(broadcast::error::RecvError::Lagged(_)) => {}
                        Err(broadcast::error::RecvError::Closed) => {
                            local_shutdown = true;
                            let _ = ws_send(&mut ws_tx, Message::Close(None), WS_CLOSE_TIMEOUT).await;
                            break;
                        }
                    }
                }
                incoming = ws_rx.next() => {
                    match incoming {
                        Some(Ok(Message::Text(text))) => {
                            match serde_json::from_str::<JamWireMessage>(text.as_str()) {
                                Ok(JamWireMessage::SyncState {
                                    track,
                                    position_secs,
                                    is_playing,
                                    queue,
                                    queue_index,
                                    sent_at_ms,
                                }) => {
                                    if session_arc.load(Ordering::SeqCst) == my_session {
                                        let compensated = compensate_sync_position(
                                            position_secs,
                                            is_playing,
                                            sent_at_ms,
                                        );
                                        let _ = event_tx.send(JamIncomingEvent::StateSynced {
                                            track,
                                            position_secs: compensated,
                                            is_playing,
                                            queue,
                                            queue_index,
                                            received_at: std::time::Instant::now(),
                                        });
                                    }
                                }
                                Ok(JamWireMessage::PeerCount { count }) => {
                                    if session_arc.load(Ordering::SeqCst) == my_session {
                                        let updated = {
                                            let mut st = snapshot_arc.write();
                                            st.peer_count = count;
                                            st.clone()
                                        };
                                        let _ = event_tx.send(JamIncomingEvent::SnapshotChanged(updated));
                                    }
                                }
                                Ok(JamWireMessage::AddTrack { .. }) => {}
                                Err(err) => {
                                    tracing::debug!("Noctune Jam LAN guest ignoring malformed frame: {err}");
                                }
                            }
                        }
                        Some(Ok(Message::Ping(payload))) => {
                            if !ws_send(&mut ws_tx, Message::Pong(payload), WS_SEND_TIMEOUT).await {
                                break;
                            }
                        }
                        Some(Ok(Message::Close(_))) | None => break,
                        Some(Ok(_)) => {}
                        Some(Err(err)) => {
                            tracing::warn!("Noctune Jam LAN guest read error: {err}");
                            if !*shut_rx.borrow() && session_arc.load(Ordering::SeqCst) == my_session {
                                let _ = event_tx.send(JamIncomingEvent::Error(format!(
                                    "Jam connection error: {err}"
                                )));
                            }
                            break;
                        }
                    }
                }
            }
        }

        if !local_shutdown && session_arc.load(Ordering::SeqCst) == my_session {
            let off_snap = JamSnapshot {
                role: JamRole::Off,
                transport: JamTransport::Off,
                room_code: String::new(),
                room_url: String::new(),
                peer_count: 0,
                relay_count: 0,
                p2p_peers: 0,
                status: "Отключено от хоста".to_string(),
            };
            *snapshot_arc.write() = off_snap.clone();
            let _ = event_tx.send(JamIncomingEvent::SnapshotChanged(off_snap));
        }
    });

    LanGuestHandles {
        snapshot: snap,
        bcast_tx,
        shut_tx,
    }
}

struct LanPeerCtx {
    my_session: u64,
    shut_rx: watch::Receiver<bool>,
    bcast_tx: broadcast::Sender<JamWireMessage>,
    latest_host_state: Arc<RwLock<Option<HostStateSnapshot>>>,
    snapshot: Arc<RwLock<JamSnapshot>>,
    session_id: Arc<AtomicU64>,
    peer_count: Arc<Mutex<usize>>,
    event_tx: mpsc::UnboundedSender<JamIncomingEvent>,
}

struct LanPeerCountGuard<'a> {
    my_session: u64,
    bcast_tx: &'a broadcast::Sender<JamWireMessage>,
    snapshot: &'a Arc<RwLock<JamSnapshot>>,
    session_id: &'a Arc<AtomicU64>,
    peer_count: &'a Arc<Mutex<usize>>,
    event_tx: &'a mpsc::UnboundedSender<JamIncomingEvent>,
}

impl Drop for LanPeerCountGuard<'_> {
    fn drop(&mut self) {
        update_lan_peer_count(
            self.my_session,
            -1,
            self.bcast_tx,
            self.snapshot,
            self.session_id,
            self.peer_count,
            self.event_tx,
        );
    }
}

async fn handle_lan_peer(
    stream: tokio::net::TcpStream,
    peer_addr: std::net::SocketAddr,
    ctx: LanPeerCtx,
) {
    let LanPeerCtx {
        my_session,
        mut shut_rx,
        bcast_tx,
        latest_host_state,
        snapshot,
        session_id,
        peer_count,
        event_tx,
    } = ctx;
    let accept_fut = tokio::time::timeout(
        WS_HANDSHAKE_TIMEOUT,
        tokio_tungstenite::accept_async(stream),
    );
    let accept_res = tokio::select! {
        biased;
        _ = shut_rx.changed() => return,
        res = accept_fut => res,
    };

    let ws_stream = match accept_res {
        Ok(Ok(ws)) => ws,
        Ok(Err(err)) => {
            tracing::debug!("Noctune Jam LAN upgrade failed for {peer_addr}: {err}");
            return;
        }
        Err(_) => {
            tracing::debug!("Noctune Jam LAN upgrade timed out for {peer_addr}");
            return;
        }
    };

    let mut bcast_rx = bcast_tx.subscribe();
    let initial_state = latest_host_state
        .read()
        .as_ref()
        .map(HostStateSnapshot::fresh_message);

    update_lan_peer_count(
        my_session,
        1,
        &bcast_tx,
        &snapshot,
        &session_id,
        &peer_count,
        &event_tx,
    );
    let _peer_guard = LanPeerCountGuard {
        my_session,
        bcast_tx: &bcast_tx,
        snapshot: &snapshot,
        session_id: &session_id,
        peer_count: &peer_count,
        event_tx: &event_tx,
    };

    let (mut ws_tx, mut ws_rx) = ws_stream.split();

    if let Some(state_msg) = initial_state
        && let Ok(text) = serde_json::to_string(&state_msg)
        && !ws_send(&mut ws_tx, Message::Text(text.into()), WS_SEND_TIMEOUT).await
    {
        return;
    }

    loop {
        tokio::select! {
            biased;
            changed = shut_rx.changed() => {
                if changed.is_err() || *shut_rx.borrow() {
                    let _ = ws_send(&mut ws_tx, Message::Close(None), WS_CLOSE_TIMEOUT).await;
                    break;
                }
            }
            bcast = bcast_rx.recv() => {
                match bcast {
                    Ok(wire_msg) => {
                        if let Ok(text) = serde_json::to_string(&wire_msg)
                            && !ws_send(&mut ws_tx, Message::Text(text.into()), WS_SEND_TIMEOUT).await
                        {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        let latest = latest_host_state
                            .read()
                            .as_ref()
                            .map(HostStateSnapshot::fresh_message);
                        if let Some(state_msg) = latest
                            && let Ok(text) = serde_json::to_string(&state_msg)
                            && !ws_send(&mut ws_tx, Message::Text(text.into()), WS_SEND_TIMEOUT).await
                        {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            incoming = ws_rx.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        if let Ok(JamWireMessage::AddTrack { track }) =
                            serde_json::from_str::<JamWireMessage>(text.as_str())
                            && session_id.load(Ordering::SeqCst) == my_session
                        {
                            let _ = event_tx.send(JamIncomingEvent::GuestAddedTrack(track));
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        if !ws_send(&mut ws_tx, Message::Pong(payload), WS_SEND_TIMEOUT).await {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(_)) => {}
                    Some(Err(_)) => break,
                }
            }
        }
    }
}

fn update_lan_peer_count(
    my_session: u64,
    delta: isize,
    bcast_tx: &broadcast::Sender<JamWireMessage>,
    snapshot: &Arc<RwLock<JamSnapshot>>,
    session_id: &Arc<AtomicU64>,
    peer_count: &Arc<Mutex<usize>>,
    event_tx: &mpsc::UnboundedSender<JamIncomingEvent>,
) {
    let mut guard = peer_count.lock();
    let next = if delta >= 0 {
        guard.saturating_add(delta.unsigned_abs())
    } else {
        guard.saturating_sub(delta.unsigned_abs())
    };
    *guard = next;
    if session_id.load(Ordering::SeqCst) == my_session {
        let updated = {
            let mut st = snapshot.write();
            st.peer_count = next;
            st.clone()
        };
        let _ = event_tx.send(JamIncomingEvent::SnapshotChanged(updated));
        let _ = bcast_tx.send(JamWireMessage::PeerCount { count: next });
    }
}

fn ipv4_lan_score(ip: Ipv4Addr, preferred_route: Option<Ipv4Addr>) -> Option<u16> {
    let oct = ip.octets();
    if ip.is_loopback() || ip.is_unspecified() || ip.is_link_local() || ip.is_multicast() || ip.is_broadcast() {
        return None;
    }
    let mut score = if oct[0] == 192 && oct[1] == 168 {
        100
    } else if oct[0] == 10 {
        90
    } else if oct[0] == 172 && (16..=31).contains(&oct[1]) {
        if oct == [172, 17, 0, 1] {
            50
        } else {
            80
        }
    } else if oct[0] == 100 && (64..=127).contains(&oct[1]) {
        // CGNAT / Tailscale VPN range
        30
    } else if oct[0] == 198 && (18..=19).contains(&oct[1]) {
        // Benchmarking / TUN fake-IP proxy range
        20
    } else {
        60
    };
    if preferred_route == Some(ip) {
        score += 5;
    }
    Some(score)
}

fn probe_udp_ipv4(target: &str) -> Option<Ipv4Addr> {
    UdpSocket::bind("0.0.0.0:0")
        .and_then(|sock| {
            sock.connect(target)?;
            sock.local_addr()
        })
        .ok()
        .and_then(|addr| match addr.ip() {
            IpAddr::V4(v4) if !v4.is_unspecified() && !v4.is_loopback() => Some(v4),
            _ => None,
        })
}

#[cfg(target_os = "linux")]
fn collect_linux_local_ipv4s() -> Vec<Ipv4Addr> {
    let Ok(content) = std::fs::read_to_string("/proc/net/fib_trie") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut prev_ip: Option<Ipv4Addr> = None;
    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("|-- ") {
            prev_ip = rest.trim().parse::<Ipv4Addr>().ok();
        } else if trimmed.starts_with("/32 host LOCAL")
            && let Some(ip) = prev_ip.take()
            && !out.contains(&ip)
        {
            out.push(ip);
        }
    }
    out
}

fn detect_local_ipv4() -> Ipv4Addr {
    let route_ip = probe_udp_ipv4("8.8.8.8:80");
    let mut candidates = Vec::new();

    #[cfg(target_os = "linux")]
    candidates.extend(collect_linux_local_ipv4s());

    for probe in [
        "192.168.1.1:80",
        "192.168.0.1:80",
        "10.0.0.1:80",
        "172.16.0.1:80",
    ] {
        if let Some(ip) = probe_udp_ipv4(probe)
            && !candidates.contains(&ip)
        {
            candidates.push(ip);
        }
    }
    if let Some(ip) = route_ip
        && !candidates.contains(&ip)
    {
        candidates.push(ip);
    }

    candidates
        .into_iter()
        .filter_map(|ip| ipv4_lan_score(ip, route_ip).map(|score| (score, ip)))
        .max_by_key(|(score, _)| *score)
        .map(|(_, ip)| ip)
        .unwrap_or(Ipv4Addr::LOCALHOST)
}

fn strip_prefix_ascii_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    if head.eq_ignore_ascii_case(prefix) {
        s.get(prefix.len()..)
    } else {
        None
    }
}

pub fn normalize_ws_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = strip_prefix_ascii_ci(trimmed, "ws://") {
        format!("ws://{rest}")
    } else if let Some(rest) = strip_prefix_ascii_ci(trimmed, "wss://") {
        format!("wss://{rest}")
    } else {
        format!("ws://{trimmed}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_ws_url_is_case_insensitive() {
        assert_eq!(
            normalize_ws_url("  WS://192.168.1.5:47470  "),
            "ws://192.168.1.5:47470"
        );
        assert_eq!(
            normalize_ws_url("Wss://host.local/jam"),
            "wss://host.local/jam"
        );
        assert_eq!(
            normalize_ws_url("192.168.1.5:47470"),
            "ws://192.168.1.5:47470"
        );
        assert_eq!(normalize_ws_url("ж"), "ws://ж");
    }

    #[test]
    fn ipv4_lan_score_prefers_rfc1918_over_vpn_and_loopback() {
        let lan = Ipv4Addr::new(192, 168, 88, 14);
        let tailscale = Ipv4Addr::new(100, 99, 90, 78);
        let fake_ip = Ipv4Addr::new(198, 18, 0, 1);
        let loopback = Ipv4Addr::new(127, 0, 0, 1);
        let link_local = Ipv4Addr::new(169, 254, 1, 2);

        assert!(ipv4_lan_score(loopback, None).is_none());
        assert!(ipv4_lan_score(link_local, None).is_none());
        assert!(ipv4_lan_score(lan, Some(tailscale)) > ipv4_lan_score(tailscale, Some(tailscale)));
        assert!(ipv4_lan_score(lan, Some(fake_ip)) > ipv4_lan_score(fake_ip, Some(fake_ip)));
    }
}
