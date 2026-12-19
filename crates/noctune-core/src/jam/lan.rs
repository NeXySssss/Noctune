use super::{
    BROADCAST_CAPACITY, HostStateSnapshot, JamIncomingEvent, JamRole, JamSnapshot, JamTransport,
    JamWireMessage, compensate_sync_position,
};
use anyhow::{Context, Result};
use futures_util::{SinkExt, StreamExt};
use parking_lot::RwLock;
use std::net::{IpAddr, Ipv4Addr, TcpListener as StdTcpListener, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::{broadcast, mpsc, watch};
use tokio_tungstenite::tungstenite::Message;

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

pub fn spawn_lan_host(
    rt: &tokio::runtime::Handle,
    setup: LanHostSetup,
) -> Result<LanHostHandles> {
    let std_listener = StdTcpListener::bind(("0.0.0.0", setup.port))
        .with_context(|| format!("Failed to bind Jam LAN listener on 0.0.0.0:{}", setup.port))?;
    std_listener
        .set_nonblocking(true)
        .context("Failed to enable non-blocking mode on Jam LAN listener")?;
    let actual_port = std_listener
        .local_addr()
        .context("Failed to inspect Jam LAN listener address")?
        .port();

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

    let peer_count = Arc::new(AtomicUsize::new(0));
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
        let connect_res = tokio::select! {
            biased;
            _ = shut_rx.changed() => return,
            res = tokio_tungstenite::connect_async(&normalized_url) => res,
        };

        let ws_stream = match connect_res {
            Ok((stream, _response)) => stream,
            Err(err) => {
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
                        let _ = ws_tx.send(Message::Close(None)).await;
                        break;
                    }
                }
                outgoing = outgoing_rx.recv() => {
                    match outgoing {
                        Ok(wire_msg @ JamWireMessage::AddTrack { .. }) => {
                            if let Ok(text) = serde_json::to_string(&wire_msg)
                                && let Err(err) = ws_tx.send(Message::Text(text.into())).await
                            {
                                tracing::warn!("Noctune Jam LAN guest send error: {err}");
                                if session_arc.load(Ordering::SeqCst) == my_session {
                                    let _ = event_tx.send(JamIncomingEvent::Error(format!(
                                        "Ошибка отправки Jam: {err}"
                                    )));
                                }
                                break;
                            }
                        }
                        Ok(_) => {}
                        Err(broadcast::error::RecvError::Lagged(_)) => {}
                        Err(broadcast::error::RecvError::Closed) => {
                            local_shutdown = true;
                            let _ = ws_tx.send(Message::Close(None)).await;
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
                            if ws_tx.send(Message::Pong(payload)).await.is_err() {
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
    peer_count: Arc<AtomicUsize>,
    event_tx: mpsc::UnboundedSender<JamIncomingEvent>,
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
    let accept_res = tokio::select! {
        biased;
        _ = shut_rx.changed() => return,
        res = tokio_tungstenite::accept_async(stream) => res,
    };

    let ws_stream = match accept_res {
        Ok(ws) => ws,
        Err(err) => {
            tracing::debug!("Noctune Jam LAN upgrade failed for {peer_addr}: {err}");
            return;
        }
    };

    let mut bcast_rx = bcast_tx.subscribe();
    let initial_state = latest_host_state
        .read()
        .as_ref()
        .map(HostStateSnapshot::fresh_message);

    let count = peer_count.fetch_add(1, Ordering::SeqCst) + 1;
    if session_id.load(Ordering::SeqCst) == my_session {
        let updated = {
            let mut st = snapshot.write();
            st.peer_count = count;
            st.clone()
        };
        let _ = event_tx.send(JamIncomingEvent::SnapshotChanged(updated));
    }
    let _ = bcast_tx.send(JamWireMessage::PeerCount { count });

    let (mut ws_tx, mut ws_rx) = ws_stream.split();

    if let Some(state_msg) = initial_state
        && let Ok(text) = serde_json::to_string(&state_msg)
        && ws_tx.send(Message::Text(text.into())).await.is_err()
    {
        decrement_lan_peer(
            my_session,
            &bcast_tx,
            &snapshot,
            &session_id,
            &peer_count,
            &event_tx,
        );
        return;
    }

    loop {
        tokio::select! {
            biased;
            changed = shut_rx.changed() => {
                if changed.is_err() || *shut_rx.borrow() {
                    let _ = ws_tx.send(Message::Close(None)).await;
                    break;
                }
            }
            bcast = bcast_rx.recv() => {
                match bcast {
                    Ok(wire_msg) => {
                        if let Ok(text) = serde_json::to_string(&wire_msg)
                            && ws_tx.send(Message::Text(text.into())).await.is_err()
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
                            && ws_tx.send(Message::Text(text.into())).await.is_err()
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
                        if ws_tx.send(Message::Pong(payload)).await.is_err() {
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

    decrement_lan_peer(
        my_session,
        &bcast_tx,
        &snapshot,
        &session_id,
        &peer_count,
        &event_tx,
    );
}

fn decrement_lan_peer(
    my_session: u64,
    bcast_tx: &broadcast::Sender<JamWireMessage>,
    snapshot: &Arc<RwLock<JamSnapshot>>,
    session_id: &Arc<AtomicU64>,
    peer_count: &Arc<AtomicUsize>,
    event_tx: &mpsc::UnboundedSender<JamIncomingEvent>,
) {
    let prev = peer_count.fetch_sub(1, Ordering::SeqCst);
    let count = prev.saturating_sub(1);
    if session_id.load(Ordering::SeqCst) == my_session {
        let updated = {
            let mut st = snapshot.write();
            st.peer_count = count;
            st.clone()
        };
        let _ = event_tx.send(JamIncomingEvent::SnapshotChanged(updated));
        let _ = bcast_tx.send(JamWireMessage::PeerCount { count });
    }
}

fn detect_local_ipv4() -> Ipv4Addr {
    UdpSocket::bind("0.0.0.0:0")
        .and_then(|sock| {
            sock.connect("8.8.8.8:80")?;
            sock.local_addr()
        })
        .ok()
        .and_then(|addr| match addr.ip() {
            IpAddr::V4(v4) if !v4.is_unspecified() => Some(v4),
            _ => None,
        })
        .unwrap_or(Ipv4Addr::LOCALHOST)
}

pub fn normalize_ws_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with("ws://") || trimmed.starts_with("wss://") {
        trimmed.to_string()
    } else {
        format!("ws://{trimmed}")
    }
}
