use anyhow::{Context, Result};
use futures_util::{SinkExt, StreamExt};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, TcpListener as StdTcpListener, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::{broadcast, mpsc, watch};
use tokio_tungstenite::tungstenite::Message;
use ym_api::Track;

const BROADCAST_CAPACITY: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum JamRole {
    #[default]
    Off,
    Host,
    Guest,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JamSnapshot {
    pub role: JamRole,
    pub room_url: String,
    pub peer_count: usize,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum JamWireMessage {
    SyncState {
        track: Option<Track>,
        position_secs: f64,
        is_playing: bool,
        queue: Vec<Track>,
        queue_index: usize,
    },
    AddTrack {
        track: Track,
    },
    PeerCount {
        count: usize,
    },
}

#[derive(Debug, Clone)]
pub enum JamIncomingEvent {
    StateSynced {
        track: Option<Track>,
        position_secs: f64,
        is_playing: bool,
        queue: Vec<Track>,
        queue_index: usize,
    },
    GuestAddedTrack(Track),
    SnapshotChanged(JamSnapshot),
    Error(String),
}

pub struct JamController {
    snapshot: Arc<RwLock<JamSnapshot>>,
    latest_host_state: Arc<RwLock<Option<JamWireMessage>>>,
    outgoing_tx: RwLock<Option<broadcast::Sender<JamWireMessage>>>,
    shutdown_tx: RwLock<Option<watch::Sender<bool>>>,
    event_tx: RwLock<Option<mpsc::UnboundedSender<JamIncomingEvent>>>,
    session_id: Arc<AtomicU64>,
}

impl Default for JamController {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for JamController {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.get_mut().take() {
            let _ = tx.send(true);
        }
    }
}

impl JamController {
    pub fn new() -> Self {
        Self {
            snapshot: Arc::new(RwLock::new(JamSnapshot::default())),
            latest_host_state: Arc::new(RwLock::new(None)),
            outgoing_tx: RwLock::new(None),
            shutdown_tx: RwLock::new(None),
            event_tx: RwLock::new(None),
            session_id: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn snapshot(&self) -> JamSnapshot {
        self.snapshot.read().clone()
    }

    pub fn start_host(
        &self,
        rt: &tokio::runtime::Handle,
        port: u16,
        initial_state: JamWireMessage,
        event_tx: mpsc::UnboundedSender<JamIncomingEvent>,
    ) -> Result<JamSnapshot> {
        let my_session = self.reset_session(false);

        let std_listener = StdTcpListener::bind(("0.0.0.0", port))
            .with_context(|| format!("Failed to bind Jam host listener on 0.0.0.0:{port}"))?;
        std_listener
            .set_nonblocking(true)
            .context("Failed to enable non-blocking mode on Jam host listener")?;
        let actual_port = std_listener
            .local_addr()
            .context("Failed to inspect Jam host listener address")?
            .port();

        let listener = {
            let _guard = rt.enter();
            TcpListener::from_std(std_listener)
                .context("Failed to register Jam host listener with Tokio runtime")?
        };

        let local_ip = detect_local_ipv4();
        let room_url = format!("ws://{local_ip}:{actual_port}");
        let snap = JamSnapshot {
            role: JamRole::Host,
            room_url: room_url.clone(),
            peer_count: 0,
            status: format!("Hosting on {local_ip}:{actual_port}"),
        };

        let (bcast_tx, _) = broadcast::channel::<JamWireMessage>(BROADCAST_CAPACITY);
        let (shut_tx, mut shut_rx) = watch::channel(false);

        *self.latest_host_state.write() = Some(initial_state);
        *self.outgoing_tx.write() = Some(bcast_tx.clone());
        *self.shutdown_tx.write() = Some(shut_tx);
        *self.event_tx.write() = Some(event_tx.clone());
        *self.snapshot.write() = snap.clone();

        let _ = event_tx.send(JamIncomingEvent::SnapshotChanged(snap.clone()));

        let snapshot_arc = self.snapshot.clone();
        let latest_state_arc = self.latest_host_state.clone();
        let session_arc = self.session_id.clone();
        let peer_count = Arc::new(AtomicUsize::new(0));
        let rt_clone = rt.clone();

        rt.spawn(async move {
            tracing::info!("Noctune Jam host listening on 0.0.0.0:{actual_port} ({room_url})");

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
                                let peer_shut_rx = shut_rx.clone();
                                let peer_bcast_tx = bcast_tx.clone();
                                let peer_latest = latest_state_arc.clone();
                                let peer_snapshot = snapshot_arc.clone();
                                let peer_session = session_arc.clone();
                                let peer_counter = peer_count.clone();
                                let peer_event_tx = event_tx.clone();

                                rt_clone.spawn(async move {
                                    handle_host_peer(
                                        stream,
                                        peer_addr,
                                        my_session,
                                        peer_shut_rx,
                                        peer_bcast_tx,
                                        peer_latest,
                                        peer_snapshot,
                                        peer_session,
                                        peer_counter,
                                        peer_event_tx,
                                    )
                                    .await;
                                });
                            }
                            Err(err) => {
                                tracing::warn!("Noctune Jam host accept error: {err}");
                                tokio::time::sleep(Duration::from_millis(50)).await;
                            }
                        }
                    }
                }
            }

            tracing::info!("Noctune Jam host stopped ({room_url})");
        });

        Ok(snap)
    }

    pub fn join_guest(
        &self,
        rt: &tokio::runtime::Handle,
        url: String,
        event_tx: mpsc::UnboundedSender<JamIncomingEvent>,
    ) {
        let my_session = self.reset_session(false);
        let normalized_url = normalize_ws_url(&url);

        let snap = JamSnapshot {
            role: JamRole::Guest,
            room_url: normalized_url.clone(),
            peer_count: 0,
            status: format!("Connecting to {normalized_url}..."),
        };

        let (bcast_tx, mut outgoing_rx) = broadcast::channel::<JamWireMessage>(BROADCAST_CAPACITY);
        let (shut_tx, mut shut_rx) = watch::channel(false);

        *self.outgoing_tx.write() = Some(bcast_tx);
        *self.shutdown_tx.write() = Some(shut_tx);
        *self.event_tx.write() = Some(event_tx.clone());
        *self.snapshot.write() = snap.clone();

        let _ = event_tx.send(JamIncomingEvent::SnapshotChanged(snap));

        let snapshot_arc = self.snapshot.clone();
        let session_arc = self.session_id.clone();

        rt.spawn(async move {
            let connect_res = tokio::select! {
                biased;
                _ = shut_rx.changed() => {
                    return;
                }
                res = tokio_tungstenite::connect_async(&normalized_url) => res,
            };

            let ws_stream = match connect_res {
                Ok((stream, _response)) => stream,
                Err(err) => {
                    tracing::warn!("Noctune Jam guest failed to connect to {normalized_url}: {err}");
                    if session_arc.load(Ordering::SeqCst) == my_session {
                        let failed_snap = JamSnapshot {
                            role: JamRole::Off,
                            room_url: String::new(),
                            peer_count: 0,
                            status: format!("Connection failed: {err}"),
                        };
                        *snapshot_arc.write() = failed_snap.clone();
                        let _ = event_tx.send(JamIncomingEvent::SnapshotChanged(failed_snap));
                        let _ = event_tx.send(JamIncomingEvent::Error(format!(
                            "Failed to connect to Jam room {normalized_url}: {err}"
                        )));
                    }
                    return;
                }
            };

            if session_arc.load(Ordering::SeqCst) == my_session {
                let connected_snap = {
                    let mut st = snapshot_arc.write();
                    st.status = format!("Connected to {normalized_url}");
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
                                match serde_json::to_string(&wire_msg) {
                                    Ok(text) => {
                                        if let Err(err) = ws_tx.send(Message::Text(text.into())).await {
                                            tracing::warn!("Noctune Jam guest send error: {err}");
                                            if session_arc.load(Ordering::SeqCst) == my_session {
                                                let _ = event_tx.send(JamIncomingEvent::Error(format!(
                                                    "Jam send error: {err}"
                                                )));
                                            }
                                            break;
                                        }
                                    }
                                    Err(err) => {
                                        tracing::warn!("Noctune Jam guest serialize error: {err}");
                                    }
                                }
                            }
                            Ok(_) => {}
                            Err(broadcast::error::RecvError::Lagged(skipped)) => {
                                tracing::debug!("Noctune Jam guest outgoing lagged by {skipped}");
                            }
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
                                    }) => {
                                        let _ = event_tx.send(JamIncomingEvent::StateSynced {
                                            track,
                                            position_secs,
                                            is_playing,
                                            queue,
                                            queue_index,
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
                                        tracing::debug!("Noctune Jam guest ignoring malformed frame: {err}");
                                    }
                                }
                            }
                            Some(Ok(Message::Ping(payload))) => {
                                if ws_tx.send(Message::Pong(payload)).await.is_err() {
                                    break;
                                }
                            }
                            Some(Ok(Message::Close(_))) | None => {
                                break;
                            }
                            Some(Ok(_)) => {}
                            Some(Err(err)) => {
                                tracing::warn!("Noctune Jam guest read error: {err}");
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
                    room_url: String::new(),
                    peer_count: 0,
                    status: "Disconnected from host".to_string(),
                };
                *snapshot_arc.write() = off_snap.clone();
                let _ = event_tx.send(JamIncomingEvent::SnapshotChanged(off_snap));
            }
        });
    }

    pub fn broadcast_host_state(&self, msg: JamWireMessage) {
        if self.snapshot.read().role != JamRole::Host {
            return;
        }
        if matches!(msg, JamWireMessage::SyncState { .. }) {
            *self.latest_host_state.write() = Some(msg.clone());
        }
        if let Some(tx) = self.outgoing_tx.read().as_ref() {
            let _ = tx.send(msg);
        }
    }

    pub fn send_guest_add_track(&self, track: Track) {
        if self.snapshot.read().role != JamRole::Guest {
            return;
        }
        if let Some(tx) = self.outgoing_tx.read().as_ref() {
            let _ = tx.send(JamWireMessage::AddTrack { track });
        }
    }

    pub fn stop(&self) {
        let _ = self.reset_session(true);
    }

    fn reset_session(&self, emit_off_event: bool) -> u64 {
        let next_session = self.session_id.fetch_add(1, Ordering::SeqCst) + 1;

        if let Some(tx) = self.shutdown_tx.write().take() {
            let _ = tx.send(true);
        }
        *self.outgoing_tx.write() = None;
        *self.latest_host_state.write() = None;

        let prev_role = {
            let mut st = self.snapshot.write();
            let role = st.role;
            *st = JamSnapshot::default();
            role
        };

        let prev_tx = self.event_tx.write().take();
        if emit_off_event && prev_role != JamRole::Off {
            if let Some(tx) = prev_tx {
                let _ = tx.send(JamIncomingEvent::SnapshotChanged(JamSnapshot::default()));
            }
        }

        next_session
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_host_peer(
    stream: tokio::net::TcpStream,
    peer_addr: std::net::SocketAddr,
    my_session: u64,
    mut shut_rx: watch::Receiver<bool>,
    bcast_tx: broadcast::Sender<JamWireMessage>,
    latest_host_state: Arc<RwLock<Option<JamWireMessage>>>,
    snapshot: Arc<RwLock<JamSnapshot>>,
    session_id: Arc<AtomicU64>,
    peer_count: Arc<AtomicUsize>,
    event_tx: mpsc::UnboundedSender<JamIncomingEvent>,
) {
    let accept_res = tokio::select! {
        biased;
        _ = shut_rx.changed() => {
            return;
        }
        res = tokio_tungstenite::accept_async(stream) => res,
    };

    let ws_stream = match accept_res {
        Ok(ws) => ws,
        Err(err) => {
            tracing::debug!("Noctune Jam host WebSocket upgrade failed for {peer_addr}: {err}");
            return;
        }
    };

    // Subscribe before snapshotting latest state so no intermediate broadcast is missed.
    let mut bcast_rx = bcast_tx.subscribe();
    let initial_state = latest_host_state.read().clone();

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

    if let Some(state_msg) = initial_state {
        if let Ok(text) = serde_json::to_string(&state_msg) {
            if ws_tx.send(Message::Text(text.into())).await.is_err() {
                decrement_host_peer(
                    my_session,
                    &bcast_tx,
                    &snapshot,
                    &session_id,
                    &peer_count,
                    &event_tx,
                );
                return;
            }
        }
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
                        if let Ok(text) = serde_json::to_string(&wire_msg) {
                            if ws_tx.send(Message::Text(text.into())).await.is_err() {
                                break;
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        tracing::debug!(
                            "Noctune Jam peer {peer_addr} lagged by {skipped} messages, resending latest state"
                        );
                        let latest = latest_host_state.read().clone();
                        if let Some(state_msg) = latest {
                            if let Ok(text) = serde_json::to_string(&state_msg) {
                                if ws_tx.send(Message::Text(text.into())).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            incoming = ws_rx.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        match serde_json::from_str::<JamWireMessage>(text.as_str()) {
                            Ok(JamWireMessage::AddTrack { track }) => {
                                if session_id.load(Ordering::SeqCst) == my_session {
                                    let _ = event_tx.send(JamIncomingEvent::GuestAddedTrack(track));
                                }
                            }
                            Ok(_) => {}
                            Err(err) => {
                                tracing::debug!(
                                    "Noctune Jam host ignoring malformed message from {peer_addr}: {err}"
                                );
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
                        tracing::debug!("Noctune Jam peer {peer_addr} read error: {err}");
                        break;
                    }
                }
            }
        }
    }

    decrement_host_peer(
        my_session,
        &bcast_tx,
        &snapshot,
        &session_id,
        &peer_count,
        &event_tx,
    );
}

fn decrement_host_peer(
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

fn normalize_ws_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with("ws://") || trimmed.starts_with("wss://") {
        trimmed.to_string()
    } else {
        format!("ws://{trimmed}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_track(id: &str, title: &str) -> Track {
        Track {
            id: id.to_string(),
            title: title.to_string(),
            duration_ms: 180_000,
            available: true,
            ..Default::default()
        }
    }

    #[test]
    fn test_jam_wire_message_serde_roundtrip() {
        let track = sample_track("42", "Midnight Signal");
        let msg = JamWireMessage::SyncState {
            track: Some(track.clone()),
            position_secs: 15.5,
            is_playing: true,
            queue: vec![track],
            queue_index: 0,
        };
        let json = serde_json::to_string(&msg).expect("serialize SyncState");
        assert!(json.contains("\"type\":\"syncState\""));
        let decoded: JamWireMessage = serde_json::from_str(&json).expect("deserialize SyncState");
        match decoded {
            JamWireMessage::SyncState {
                track,
                position_secs,
                is_playing,
                queue,
                queue_index,
            } => {
                assert_eq!(track.unwrap().id, "42");
                assert!((position_secs - 15.5).abs() < 1e-6);
                assert!(is_playing);
                assert_eq!(queue.len(), 1);
                assert_eq!(queue_index, 0);
            }
            _ => panic!("expected SyncState"),
        }
    }

    #[tokio::test]
    async fn test_jam_host_and_guest_sync_loopback() {
        let rt = tokio::runtime::Handle::current();
        let host = JamController::new();
        let guest = JamController::new();

        let (host_tx, mut host_rx) = mpsc::unbounded_channel();
        let (guest_tx, mut guest_rx) = mpsc::unbounded_channel();

        let track1 = sample_track("101", "Initial Jam Track");
        let initial_state = JamWireMessage::SyncState {
            track: Some(track1.clone()),
            position_secs: 12.5,
            is_playing: true,
            queue: vec![track1.clone()],
            queue_index: 0,
        };

        let host_snap = host
            .start_host(&rt, 0, initial_state, host_tx)
            .expect("host should bind ephemeral port");
        assert_eq!(host_snap.role, JamRole::Host);
        assert!(host_snap.room_url.starts_with("ws://"));

        let port: u16 = host_snap
            .room_url
            .rsplit_once(':')
            .expect("room_url must contain port")
            .1
            .parse()
            .expect("port must be numeric");
        assert_ne!(port, 0);

        let loopback_url = format!("ws://127.0.0.1:{port}");
        guest.join_guest(&rt, loopback_url, guest_tx);

        // 1. Guest receives initial SyncState immediately on connect.
        let initial_received = tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(ev) = guest_rx.recv().await {
                if let JamIncomingEvent::StateSynced {
                    track,
                    position_secs,
                    is_playing,
                    queue,
                    queue_index,
                } = ev
                {
                    return (track, position_secs, is_playing, queue, queue_index);
                }
            }
            panic!("guest channel closed before receiving initial SyncState");
        })
        .await
        .expect("timed out waiting for initial SyncState");

        assert_eq!(
            initial_received.0.as_ref().map(|t| t.id.as_str()),
            Some("101")
        );
        assert!((initial_received.1 - 12.5).abs() < 1e-6);
        assert!(initial_received.2);
        assert_eq!(initial_received.3.len(), 1);
        assert_eq!(initial_received.4, 0);

        // Wait until host reflects peer_count == 1.
        tokio::time::timeout(Duration::from_secs(5), async {
            if host.snapshot().peer_count == 1 {
                return;
            }
            while let Some(ev) = host_rx.recv().await {
                if let JamIncomingEvent::SnapshotChanged(snap) = ev {
                    if snap.peer_count == 1 {
                        return;
                    }
                }
            }
            panic!("host channel closed before peer_count reached 1");
        })
        .await
        .expect("timed out waiting for host peer_count == 1");

        // 2. Host broadcasts an updated SyncState; Guest receives it.
        let track2 = sample_track("202", "Synced Next Track");
        host.broadcast_host_state(JamWireMessage::SyncState {
            track: Some(track2.clone()),
            position_secs: 42.25,
            is_playing: false,
            queue: vec![track1.clone(), track2.clone()],
            queue_index: 1,
        });

        let updated_received = tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(ev) = guest_rx.recv().await {
                if let JamIncomingEvent::StateSynced {
                    track,
                    position_secs,
                    is_playing,
                    queue,
                    queue_index,
                } = ev
                {
                    return (track, position_secs, is_playing, queue, queue_index);
                }
            }
            panic!("guest channel closed before receiving broadcast SyncState");
        })
        .await
        .expect("timed out waiting for broadcast SyncState");

        assert_eq!(
            updated_received.0.as_ref().map(|t| t.id.as_str()),
            Some("202")
        );
        assert!((updated_received.1 - 42.25).abs() < 1e-6);
        assert!(!updated_received.2);
        assert_eq!(updated_received.3.len(), 2);
        assert_eq!(updated_received.4, 1);

        // 3. Guest sends AddTrack; Host receives GuestAddedTrack.
        let guest_track = sample_track("303", "Guest Requested Track");
        guest.send_guest_add_track(guest_track.clone());

        let added_track = tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(ev) = host_rx.recv().await {
                if let JamIncomingEvent::GuestAddedTrack(t) = ev {
                    return t;
                }
            }
            panic!("host channel closed before receiving GuestAddedTrack");
        })
        .await
        .expect("timed out waiting for GuestAddedTrack");

        assert_eq!(added_track.id, "303");
        assert_eq!(added_track.title, "Guest Requested Track");

        // 4. Clean shutdown of both Guest and Host.
        guest.stop();
        host.stop();

        assert_eq!(guest.snapshot().role, JamRole::Off);
        assert_eq!(host.snapshot().role, JamRole::Off);
        assert_eq!(host.snapshot().peer_count, 0);
        assert!(host.snapshot().room_url.is_empty());
        assert!(guest.snapshot().room_url.is_empty());
    }
}
