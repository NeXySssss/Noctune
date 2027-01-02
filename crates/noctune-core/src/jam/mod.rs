pub mod crypto;
mod lan;
pub(crate) mod nostr;
#[cfg(feature = "jam-p2p")]
mod p2p;

use anyhow::{Result, anyhow};
use crypto::{RoomCrypto, generate_room_code, looks_like_ws_target, normalize_room_code};
use nostr::{DEFAULT_NOSTR_RELAYS, NostrEnvelope, NostrMesh, compact_sync_for_nostr};
#[cfg(feature = "jam-p2p")]
use p2p::{
    P2pFrame, bind_guest_endpoint, bind_host_endpoint, compute_p2p_auth_token, dial_host,
    format_p2p_status, read_frame, verify_p2p_auth_token, write_frame,
};
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, watch};
use noctune_api::Track;

pub(crate) const BROADCAST_CAPACITY: usize = 128;
const NOSTR_SYNC_DEBOUNCE_MS: u64 = 220;
const NOSTR_PEER_TTL_SECS: u64 = 45;
const MESH_SHUTDOWN_FLUSH_MS: u64 = 80;
#[cfg(feature = "jam-p2p")]
const P2P_DIAL_TIMEOUT_SECS: u64 = 12;
#[cfg(feature = "jam-p2p")]
const P2P_ONLINE_WAIT_SECS: u64 = 6;
#[cfg(feature = "jam-p2p")]
const P2P_IO_TIMEOUT_SECS: u64 = 5;
#[cfg(feature = "jam-p2p")]
const P2P_RETRY_BASE_SECS: u64 = 5;
#[cfg(feature = "jam-p2p")]
const P2P_RETRY_MAX_SECS: u64 = 60;

struct MeshShutdownGuard(watch::Sender<bool>);

impl Drop for MeshShutdownGuard {
    fn drop(&mut self) {
        let _ = self.0.send(true);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum JamRole {
    #[default]
    Off,
    Host,
    Guest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum JamTransport {
    #[default]
    Off,
    /// Encrypted Nostr ephemeral relay mesh (instant fallback & signaling).
    HybridNostr,
    /// Direct or iroh-relayed QUIC P2P upgraded via Nostr signaling.
    HybridP2p,
    /// Direct local WebSocket (`ws://` / `wss://`).
    LanWs,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JamSnapshot {
    pub role: JamRole,
    pub transport: JamTransport,
    /// Canonical human-friendly room code (`NOCT-XXXX-XXXX`) when in Hybrid mode.
    pub room_code: String,
    /// Primary shareable string (equals `room_code` in Hybrid mode or `ws://ip:port` in LAN mode).
    pub room_url: String,
    pub peer_count: usize,
    pub relay_count: usize,
    pub p2p_peers: usize,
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
        #[serde(default)]
        sent_at_ms: i64,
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
        received_at: Instant,
    },
    GuestAddedTrack(Track),
    SnapshotChanged(JamSnapshot),
    Error(String),
}

/// Host playback snapshot tagged with its monotonic capture instant so newly connecting
/// or reconnecting guests ALWAYS receive the live progressed position (never frozen/clamped!).
#[derive(Debug, Clone)]
pub(crate) struct HostStateSnapshot {
    pub msg: JamWireMessage,
    pub captured_at: Instant,
}

impl HostStateSnapshot {
    pub fn new(msg: JamWireMessage) -> Self {
        Self {
            msg,
            captured_at: Instant::now(),
        }
    }

    pub fn fresh_message(&self) -> JamWireMessage {
        match &self.msg {
            JamWireMessage::SyncState {
                track,
                position_secs,
                is_playing,
                queue,
                queue_index,
                sent_at_ms,
            } => {
                // Keep synthetic test fixtures (`sent_at_ms == 0`) deterministic while advancing
                // every live playing host snapshot by monotonic elapsed time!
                let (next_pos, next_sent_at) = if *is_playing && *sent_at_ms > 0 {
                    let base = if position_secs.is_finite() {
                        *position_secs
                    } else {
                        0.0
                    };
                    let mut advanced = base + self.captured_at.elapsed().as_secs_f64();
                    if let Some(tr) = track {
                        let dur = tr.duration_secs();
                        if dur.is_finite() && dur > 0.5 {
                            advanced = advanced.clamp(0.0, dur);
                        }
                    }
                    (advanced.max(0.0), chrono::Utc::now().timestamp_millis())
                } else if *sent_at_ms > 0 {
                    let base = if position_secs.is_finite() {
                        position_secs.max(0.0)
                    } else {
                        0.0
                    };
                    (base, chrono::Utc::now().timestamp_millis())
                } else {
                    (*position_secs, 0)
                };
                JamWireMessage::SyncState {
                    track: track.clone(),
                    position_secs: next_pos,
                    is_playing: *is_playing,
                    queue: queue.clone(),
                    queue_index: *queue_index,
                    sent_at_ms: next_sent_at,
                }
            }
            other => other.clone(),
        }
    }
}

/// Compensates playback position for network transit latency when host is actively playing.
pub(crate) fn compensate_sync_position(
    position_secs: f64,
    is_playing: bool,
    sent_at_ms: i64,
) -> f64 {
    if !position_secs.is_finite() {
        return 0.0;
    }
    if !is_playing || sent_at_ms <= 0 {
        return position_secs.max(0.0);
    }
    let now_ms = chrono::Utc::now().timestamp_millis();
    // Host now always stamps a fresh `sent_at_ms` right before transmitting; cap transit
    // compensation at 2.5s so wall-clock skew between devices cannot throw position off.
    let delta_secs = (now_ms.saturating_sub(sent_at_ms) as f64 / 1000.0).clamp(0.0, 2.5);
    (position_secs + delta_secs).max(0.0)
}

pub struct JamController {
    snapshot: Arc<RwLock<JamSnapshot>>,
    latest_host_state: Arc<RwLock<Option<HostStateSnapshot>>>,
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

    /// Starts the default free global Hybrid room (Nostr E2E + lazy `iroh` P2P QUIC)
    /// with an auto-generated short room code `NOCT-XXXX-XXXX`.
    pub fn start_hybrid_host(
        &self,
        rt: &tokio::runtime::Handle,
        initial_state: JamWireMessage,
        event_tx: mpsc::UnboundedSender<JamIncomingEvent>,
    ) -> Result<JamSnapshot> {
        let code = generate_room_code();
        let relays = DEFAULT_NOSTR_RELAYS.iter().map(|s| (*s).to_string()).collect();
        self.start_hybrid_host_with_config(rt, code, relays, true, initial_state, event_tx)
    }

    /// Starts a Hybrid room with explicit code, relay pool, and `use_n0` flag (used by tests too).
    pub(crate) fn start_hybrid_host_with_config(
        &self,
        rt: &tokio::runtime::Handle,
        room_code: String,
        relays: Vec<String>,
        use_n0: bool,
        initial_state: JamWireMessage,
        event_tx: mpsc::UnboundedSender<JamIncomingEvent>,
    ) -> Result<JamSnapshot> {
        let crypto = Arc::new(RoomCrypto::from_room_code(&room_code)?);
        let canonical_code = crypto.room_code().to_string();
        let my_session = self.reset_session(false);

        let snap = JamSnapshot {
            role: JamRole::Host,
            transport: JamTransport::HybridNostr,
            room_code: canonical_code.clone(),
            room_url: canonical_code.clone(),
            peer_count: 0,
            relay_count: 0,
            p2p_peers: 0,
            status: "Запуск комнаты синхронизации…".to_string(),
        };

        let (bcast_tx, bcast_rx) = broadcast::channel::<JamWireMessage>(BROADCAST_CAPACITY);
        let (shut_tx, shut_rx) = watch::channel(false);
        let (mesh_shut_tx, mesh_shut_rx) = watch::channel(false);

        *self.latest_host_state.write() = Some(HostStateSnapshot::new(initial_state));
        *self.outgoing_tx.write() = Some(bcast_tx.clone());
        *self.shutdown_tx.write() = Some(shut_tx);
        *self.event_tx.write() = Some(event_tx.clone());
        *self.snapshot.write() = snap.clone();
        let _ = event_tx.send(JamIncomingEvent::SnapshotChanged(snap.clone()));

        let host_id = uuid::Uuid::new_v4().to_string();
        let (mesh, nostr_rx, relay_count_rx) =
            NostrMesh::spawn(rt, crypto, host_id.clone(), relays, mesh_shut_rx);
        let mesh = Arc::new(mesh);

        #[cfg(feature = "jam-p2p")]
        let iroh_addr: Arc<RwLock<Option<iroh::EndpointAddr>>> = Arc::new(RwLock::new(None));
        #[cfg(not(feature = "jam-p2p"))]
        let iroh_addr: Arc<RwLock<Option<serde_json::Value>>> = Arc::new(RwLock::new(None));
        #[cfg_attr(not(feature = "jam-p2p"), allow(unused_variables))]
        let (iroh_ready_tx, iroh_ready_rx) = watch::channel(false);
        let peers: Arc<Mutex<HashMap<String, HostPeerEntry>>> =
            Arc::new(Mutex::new(HashMap::new()));
        #[cfg_attr(not(feature = "jam-p2p"), allow(unused_variables))]
        let (peer_event_tx, peer_event_rx) = mpsc::unbounded_channel::<HostPeerEvent>();

        // Lazy iroh P2P acceptor task (zero resources until Jam host is started).
        #[cfg(feature = "jam-p2p")]
        {
            let p2p_ctx = HybridHostP2pCtx {
                my_session,
                room_code: canonical_code.clone(),
                use_n0,
                shut_rx: shut_rx.clone(),
                bcast_tx: bcast_tx.clone(),
                latest_host_state: self.latest_host_state.clone(),
                session_id: self.session_id.clone(),
                next_conn_id: Arc::new(AtomicU64::new(0)),
                iroh_addr: iroh_addr.clone(),
                iroh_ready_tx,
                peer_event_tx: peer_event_tx.clone(),
                event_tx: event_tx.clone(),
                rt: rt.clone(),
            };
            rt.spawn(async move {
                run_hybrid_host_p2p(p2p_ctx).await;
            });
        }
        #[cfg(not(feature = "jam-p2p"))]
        let _ = use_n0;

        // Hybrid Host coordinator (merges Nostr signaling + P2P peers + debounced Nostr sync).
        let coord_ctx = HybridHostCoordCtx {
            my_session,
            host_id,
            mesh,
            nostr_rx,
            relay_count_rx,
            iroh_addr,
            iroh_ready_rx,
            bcast_tx,
            bcast_rx,
            latest_host_state: self.latest_host_state.clone(),
            snapshot: self.snapshot.clone(),
            session_id: self.session_id.clone(),
            event_tx,
            peers,
            peer_event_rx,
            shut_rx,
            _mesh_shut_guard: MeshShutdownGuard(mesh_shut_tx),
        };
        rt.spawn(async move {
            run_hybrid_host_coordinator(coord_ctx).await;
        });

        Ok(snap)
    }

    /// Starts a local LAN WebSocket host on `0.0.0.0:port`.
    pub fn start_host(
        &self,
        rt: &tokio::runtime::Handle,
        port: u16,
        initial_state: JamWireMessage,
        event_tx: mpsc::UnboundedSender<JamIncomingEvent>,
    ) -> Result<JamSnapshot> {
        // Bind before tearing down the existing Jam session so bind failures keep it alive.
        let (std_listener, actual_port) = lan::bind_lan_listener(port)?;
        let my_session = self.reset_session(false);
        let handles = lan::spawn_lan_host_with_listener(
            rt,
            std_listener,
            actual_port,
            lan::LanHostSetup {
                my_session,
                port: actual_port,
                initial_state,
                event_tx: event_tx.clone(),
                snapshot: self.snapshot.clone(),
                latest_host_state: self.latest_host_state.clone(),
                session_id: self.session_id.clone(),
            },
        )?;

        *self.outgoing_tx.write() = Some(handles.bcast_tx);
        *self.shutdown_tx.write() = Some(handles.shut_tx);
        *self.event_tx.write() = Some(event_tx.clone());
        let _ = event_tx.send(JamIncomingEvent::SnapshotChanged(handles.snapshot.clone()));
        Ok(handles.snapshot)
    }

    /// Smart join: automatically routes `NOCT-XXXX-XXXX` codes to Hybrid Nostr+P2P
    /// and `ws://` / `wss://` / `ip:port` targets to LAN WebSocket.
    pub fn join_guest(
        &self,
        rt: &tokio::runtime::Handle,
        target: String,
        event_tx: mpsc::UnboundedSender<JamIncomingEvent>,
    ) {
        let trimmed = target.trim().to_string();
        if looks_like_ws_target(&trimmed) {
            let my_session = self.reset_session(false);
            let handles = lan::spawn_lan_guest(
                rt,
                lan::LanGuestSetup {
                    my_session,
                    url: trimmed,
                    event_tx: event_tx.clone(),
                    snapshot: self.snapshot.clone(),
                    session_id: self.session_id.clone(),
                },
            );
            *self.outgoing_tx.write() = Some(handles.bcast_tx);
            *self.shutdown_tx.write() = Some(handles.shut_tx);
            *self.event_tx.write() = Some(event_tx.clone());
            let _ = event_tx.send(JamIncomingEvent::SnapshotChanged(handles.snapshot));
            return;
        }

        let relays = DEFAULT_NOSTR_RELAYS.iter().map(|s| (*s).to_string()).collect();
        if let Err(err) = self.join_hybrid_guest_with_config(rt, trimmed, relays, true, event_tx.clone()) {
            let _ = event_tx.send(JamIncomingEvent::Error(err.to_string()));
        }
    }

    pub(crate) fn join_hybrid_guest_with_config(
        &self,
        rt: &tokio::runtime::Handle,
        raw_code: String,
        relays: Vec<String>,
        use_n0: bool,
        event_tx: mpsc::UnboundedSender<JamIncomingEvent>,
    ) -> Result<JamSnapshot> {
        let canonical = normalize_room_code(&raw_code)
            .ok_or_else(|| anyhow!("Укажи код комнаты (например NOCT-7K4M-9P2X) или ws:// адрес"))?;
        let crypto = Arc::new(RoomCrypto::from_room_code(&canonical)?);
        let my_session = self.reset_session(false);

        let snap = JamSnapshot {
            role: JamRole::Guest,
            transport: JamTransport::HybridNostr,
            room_code: canonical.clone(),
            room_url: canonical.clone(),
            peer_count: 0,
            relay_count: 0,
            p2p_peers: 0,
            status: format!("Поиск комнаты {canonical}…"),
        };

        let (bcast_tx, outgoing_rx) = broadcast::channel::<JamWireMessage>(BROADCAST_CAPACITY);
        let (shut_tx, shut_rx) = watch::channel(false);
        let (mesh_shut_tx, mesh_shut_rx) = watch::channel(false);

        *self.outgoing_tx.write() = Some(bcast_tx.clone());
        *self.shutdown_tx.write() = Some(shut_tx);
        *self.event_tx.write() = Some(event_tx.clone());
        *self.snapshot.write() = snap.clone();
        let _ = event_tx.send(JamIncomingEvent::SnapshotChanged(snap.clone()));

        let guest_id = uuid::Uuid::new_v4().to_string();
        let (mesh, nostr_rx, relay_count_rx) =
            NostrMesh::spawn(rt, crypto, guest_id.clone(), relays, mesh_shut_rx.clone());

        let ctx = HybridGuestCtx {
            my_session,
            guest_id,
            room_code: canonical,
            use_n0,
            mesh: Arc::new(mesh),
            nostr_rx,
            relay_count_rx,
            bcast_tx,
            outgoing_rx,
            snapshot: self.snapshot.clone(),
            session_id: self.session_id.clone(),
            event_tx,
            shut_rx,
            mesh_shut_rx,
            _mesh_shut_guard: MeshShutdownGuard(mesh_shut_tx),
            rt: rt.clone(),
        };
        rt.spawn(async move {
            run_hybrid_guest(ctx).await;
        });

        Ok(snap)
    }

    pub fn broadcast_host_state(&self, msg: JamWireMessage) {
        if self.snapshot.read().role != JamRole::Host {
            return;
        }
        if matches!(msg, JamWireMessage::SyncState { .. }) {
            *self.latest_host_state.write() = Some(HostStateSnapshot::new(msg.clone()));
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
        if emit_off_event
            && prev_role != JamRole::Off
            && let Some(tx) = prev_tx
        {
            let _ = tx.send(JamIncomingEvent::SnapshotChanged(JamSnapshot::default()));
        }

        next_session
    }
}

// ─────────────────────────── Hybrid Host internals ───────────────────────────

struct HostPeerEntry {
    p2p_conns: HashSet<u64>,
    last_seen: Instant,
}

impl HostPeerEntry {
    fn new_nostr() -> Self {
        Self {
            p2p_conns: HashSet::new(),
            last_seen: Instant::now(),
        }
    }

    fn is_p2p(&self) -> bool {
        !self.p2p_conns.is_empty()
    }
}

#[cfg_attr(not(feature = "jam-p2p"), allow(dead_code))]
enum HostPeerEvent {
    P2pConnected { peer_id: String, conn_id: u64 },
    P2pDisconnected { peer_id: String, conn_id: u64 },
}

#[cfg(feature = "jam-p2p")]
struct HybridHostP2pCtx {
    my_session: u64,
    room_code: String,
    use_n0: bool,
    shut_rx: watch::Receiver<bool>,
    bcast_tx: broadcast::Sender<JamWireMessage>,
    latest_host_state: Arc<RwLock<Option<HostStateSnapshot>>>,
    session_id: Arc<AtomicU64>,
    next_conn_id: Arc<AtomicU64>,
    #[cfg(feature = "jam-p2p")]
    iroh_addr: Arc<RwLock<Option<iroh::EndpointAddr>>>,
    #[cfg(not(feature = "jam-p2p"))]
    iroh_addr: Arc<RwLock<Option<serde_json::Value>>>,
    iroh_ready_tx: watch::Sender<bool>,
    peer_event_tx: mpsc::UnboundedSender<HostPeerEvent>,
    event_tx: mpsc::UnboundedSender<JamIncomingEvent>,
    rt: tokio::runtime::Handle,
}

#[cfg(feature = "jam-p2p")]
async fn run_hybrid_host_p2p(mut ctx: HybridHostP2pCtx) {
    let ep = match bind_host_endpoint(ctx.use_n0).await {
        Ok(ep) => ep,
        Err(err) => {
            tracing::warn!("Jam iroh host bind failed (falling back to Nostr only): {err}");
            return;
        }
    };

    if ctx.use_n0 {
        tokio::select! {
            biased;
            _ = ctx.shut_rx.changed() => {
                ep.close().await;
                return;
            }
            _ = tokio::time::timeout(Duration::from_secs(P2P_ONLINE_WAIT_SECS), ep.online()) => {}
        }
    }

    let addr = ep.addr();
    tracing::info!("Jam iroh P2P host ready: id={}", addr.id);
    *ctx.iroh_addr.write() = Some(addr);
    let _ = ctx.iroh_ready_tx.send(true);

    loop {
        tokio::select! {
            biased;
            changed = ctx.shut_rx.changed() => {
                if changed.is_err() || *ctx.shut_rx.borrow() {
                    break;
                }
            }
            incoming = ep.accept() => {
                let Some(inc) = incoming else {
                    break;
                };
                let conn_id = ctx.next_conn_id.fetch_add(1, Ordering::Relaxed) + 1;
                let peer_ctx = HostP2pConnCtx {
                    my_session: ctx.my_session,
                    conn_id,
                    room_code: ctx.room_code.clone(),
                    shut_rx: ctx.shut_rx.clone(),
                    bcast_tx: ctx.bcast_tx.clone(),
                    latest_host_state: ctx.latest_host_state.clone(),
                    session_id: ctx.session_id.clone(),
                    peer_event_tx: ctx.peer_event_tx.clone(),
                    event_tx: ctx.event_tx.clone(),
                };
                ctx.rt.spawn(async move {
                    handle_host_p2p_connection(inc, peer_ctx).await;
                });
            }
        }
    }

    ep.close().await;
    tracing::info!("Jam iroh P2P host closed cleanly");
}

#[cfg(feature = "jam-p2p")]
struct HostP2pConnCtx {
    my_session: u64,
    conn_id: u64,
    room_code: String,
    shut_rx: watch::Receiver<bool>,
    bcast_tx: broadcast::Sender<JamWireMessage>,
    latest_host_state: Arc<RwLock<Option<HostStateSnapshot>>>,
    session_id: Arc<AtomicU64>,
    peer_event_tx: mpsc::UnboundedSender<HostPeerEvent>,
    event_tx: mpsc::UnboundedSender<JamIncomingEvent>,
}

#[cfg(feature = "jam-p2p")]
async fn handle_host_p2p_connection(inc: iroh::endpoint::Incoming, mut ctx: HostP2pConnCtx) {
    let conn = tokio::select! {
        biased;
        _ = ctx.shut_rx.changed() => return,
        res = inc => match res {
            Ok(c) => c,
            Err(err) => {
                tracing::debug!("Jam iroh incoming handshake failed: {err}");
                return;
            }
        }
    };

    let accept_bi_fut = tokio::time::timeout(
        Duration::from_secs(P2P_IO_TIMEOUT_SECS),
        conn.accept_bi(),
    );
    let (mut send, mut recv) = tokio::select! {
        biased;
        _ = ctx.shut_rx.changed() => {
            conn.close(0u32.into(), b"shutdown");
            return;
        }
        res = accept_bi_fut => match res {
            Ok(Ok(pair)) => pair,
            Ok(Err(err)) => {
                tracing::debug!("Jam iroh accept_bi failed: {err}");
                conn.close(0u32.into(), b"accept-bi-failed");
                return;
            }
            Err(_) => {
                tracing::debug!("Jam iroh accept_bi timed out");
                conn.close(0u32.into(), b"accept-bi-timeout");
                return;
            }
        }
    };

    let hello_fut = tokio::time::timeout(Duration::from_secs(P2P_IO_TIMEOUT_SECS), read_frame(&mut recv));
    let hello_res = tokio::select! {
        biased;
        _ = ctx.shut_rx.changed() => {
            conn.close(0u32.into(), b"shutdown");
            return;
        }
        res = hello_fut => res,
    };

    let peer_id = match hello_res {
        Ok(Ok(Some(P2pFrame::GuestHello {
            peer_id,
            auth_token,
        }))) if !peer_id.is_empty()
            && peer_id.len() <= 128
            && verify_p2p_auth_token(&ctx.room_code, &peer_id, &auth_token) =>
        {
            peer_id
        }
        _ => {
            tracing::debug!("Jam iroh rejecting unauthenticated or malformed GuestHello");
            conn.close(1u32.into(), b"unauthorized");
            return;
        }
    };

    let conn_id = ctx.conn_id;
    let mut bcast_rx = ctx.bcast_tx.subscribe();
    let _ = ctx.peer_event_tx.send(HostPeerEvent::P2pConnected {
        peer_id: peer_id.clone(),
        conn_id,
    });

    let initial = ctx
        .latest_host_state
        .read()
        .as_ref()
        .map(HostStateSnapshot::fresh_message);
    if let Some(state_msg) = initial
        && !matches!(
            tokio::time::timeout(
                Duration::from_secs(P2P_IO_TIMEOUT_SECS),
                write_frame(&mut send, &P2pFrame::Wire(Box::new(state_msg))),
            )
            .await,
            Ok(Ok(()))
        )
    {
        let _ = ctx.peer_event_tx.send(HostPeerEvent::P2pDisconnected {
            peer_id,
            conn_id,
        });
        return;
    }

    loop {
        tokio::select! {
            biased;
            changed = ctx.shut_rx.changed() => {
                if changed.is_err() || *ctx.shut_rx.borrow() {
                    let _ = send.finish();
                    conn.close(0u32.into(), b"host-stop");
                    break;
                }
            }
            bcast = bcast_rx.recv() => {
                match bcast {
                    Ok(wire) => {
                        if !matches!(
                            tokio::time::timeout(
                                Duration::from_secs(P2P_IO_TIMEOUT_SECS),
                                write_frame(&mut send, &P2pFrame::Wire(Box::new(wire))),
                            )
                            .await,
                            Ok(Ok(()))
                        ) {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        let latest = ctx
                            .latest_host_state
                            .read()
                            .as_ref()
                            .map(HostStateSnapshot::fresh_message);
                        if let Some(state_msg) = latest
                            && !matches!(
                                tokio::time::timeout(
                                    Duration::from_secs(P2P_IO_TIMEOUT_SECS),
                                    write_frame(&mut send, &P2pFrame::Wire(Box::new(state_msg))),
                                )
                                .await,
                                Ok(Ok(()))
                            )
                        {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            incoming = read_frame(&mut recv) => {
                match incoming {
                    Ok(Some(P2pFrame::Wire(wire))) => {
                        if let JamWireMessage::AddTrack { track } = *wire
                            && ctx.session_id.load(Ordering::SeqCst) == ctx.my_session
                        {
                            let _ = ctx.event_tx.send(JamIncomingEvent::GuestAddedTrack(track));
                        }
                    }
                    Ok(Some(_)) => {}
                    Ok(None) | Err(_) => break,
                }
            }
        }
    }

    let _ = ctx.peer_event_tx.send(HostPeerEvent::P2pDisconnected {
        peer_id,
        conn_id,
    });
}

struct HybridHostCoordCtx {
    my_session: u64,
    host_id: String,
    mesh: Arc<NostrMesh>,
    nostr_rx: mpsc::UnboundedReceiver<NostrEnvelope>,
    relay_count_rx: watch::Receiver<usize>,
    #[cfg(feature = "jam-p2p")]
    iroh_addr: Arc<RwLock<Option<iroh::EndpointAddr>>>,
    #[cfg(not(feature = "jam-p2p"))]
    iroh_addr: Arc<RwLock<Option<serde_json::Value>>>,
    iroh_ready_rx: watch::Receiver<bool>,
    bcast_tx: broadcast::Sender<JamWireMessage>,
    bcast_rx: broadcast::Receiver<JamWireMessage>,
    latest_host_state: Arc<RwLock<Option<HostStateSnapshot>>>,
    snapshot: Arc<RwLock<JamSnapshot>>,
    session_id: Arc<AtomicU64>,
    event_tx: mpsc::UnboundedSender<JamIncomingEvent>,
    peers: Arc<Mutex<HashMap<String, HostPeerEntry>>>,
    peer_event_rx: mpsc::UnboundedReceiver<HostPeerEvent>,
    shut_rx: watch::Receiver<bool>,
    _mesh_shut_guard: MeshShutdownGuard,
}

async fn run_hybrid_host_coordinator(mut ctx: HybridHostCoordCtx) {
    let mut prune_tick = tokio::time::interval(Duration::from_secs(10));
    prune_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    let mut pending_nostr_state: Option<JamWireMessage> = None;
    let mut debounce_tick = tokio::time::interval(Duration::from_millis(NOSTR_SYNC_DEBOUNCE_MS));
    debounce_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut announced_on_relay = false;

    loop {
        tokio::select! {
            biased;
            changed = ctx.shut_rx.changed() => {
                if changed.is_err() || *ctx.shut_rx.borrow() {
                    ctx.mesh.publish(&NostrEnvelope::HostClosed {
                        sender_id: ctx.host_id.clone(),
                    });
                    // Relay workers stay alive on their separate mesh_shut_rx until flush finishes.
                    tokio::time::sleep(Duration::from_millis(MESH_SHUTDOWN_FLUSH_MS)).await;
                    break;
                }
            }
            Ok(()) = ctx.relay_count_rx.changed() => {
                let relays = *ctx.relay_count_rx.borrow();
                update_host_snapshot(&ctx, relays);
                if relays > 0 && !announced_on_relay {
                    announced_on_relay = true;
                    publish_host_offer(&ctx);
                }
            }
            Ok(()) = ctx.iroh_ready_rx.changed() => {
                if *ctx.iroh_ready_rx.borrow() {
                    let relays = ctx.mesh.connected_relays();
                    update_host_snapshot(&ctx, relays);
                    if relays > 0 {
                        publish_host_offer(&ctx);
                    }
                }
            }
            Some(pe) = ctx.peer_event_rx.recv() => {
                let count = {
                    let mut map = ctx.peers.lock();
                    match pe {
                        HostPeerEvent::P2pConnected { peer_id, conn_id } => {
                            let entry = map
                                .entry(peer_id)
                                .or_insert_with(HostPeerEntry::new_nostr);
                            entry.p2p_conns.insert(conn_id);
                            entry.last_seen = Instant::now();
                        }
                        HostPeerEvent::P2pDisconnected { peer_id, conn_id } => {
                            if let Some(entry) = map.get_mut(&peer_id) {
                                entry.p2p_conns.remove(&conn_id);
                                if entry.p2p_conns.is_empty() {
                                    map.remove(&peer_id);
                                }
                            }
                        }
                    }
                    map.len()
                };
                update_host_snapshot(&ctx, ctx.mesh.connected_relays());
                let _ = ctx.bcast_tx.send(JamWireMessage::PeerCount { count });
                ctx.mesh.publish(&NostrEnvelope::HostPeers {
                    sender_id: ctx.host_id.clone(),
                    count,
                });
            }
            bcast = ctx.bcast_rx.recv() => {
                match bcast {
                    Ok(state_msg @ JamWireMessage::SyncState { .. }) => {
                        pending_nostr_state = Some(state_msg);
                    }
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        pending_nostr_state = ctx
                            .latest_host_state
                            .read()
                            .as_ref()
                            .map(HostStateSnapshot::fresh_message);
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            _ = debounce_tick.tick() => {
                if pending_nostr_state.is_some() {
                    let has_nostr_only_peers = {
                        let map = ctx.peers.lock();
                        map.is_empty() || map.values().any(|p| !p.is_p2p())
                    };
                    if !has_nostr_only_peers {
                        pending_nostr_state = None;
                    } else if ctx.mesh.connected_relays() > 0
                        && let Some(state_msg) = pending_nostr_state.take()
                    {
                        ctx.mesh.publish(&NostrEnvelope::HostState {
                            sender_id: ctx.host_id.clone(),
                            state: compact_sync_for_nostr(&state_msg),
                        });
                    }
                }
            }
            Some(env) = ctx.nostr_rx.recv() => {
                handle_host_nostr_envelope(&ctx, env);
            }
            _ = prune_tick.tick() => {
                let now = Instant::now();
                let (changed, count) = {
                    let mut map = ctx.peers.lock();
                    let before = map.len();
                    map.retain(|_, entry| {
                        entry.is_p2p() || now.duration_since(entry.last_seen).as_secs() < NOSTR_PEER_TTL_SECS
                    });
                    (map.len() != before, map.len())
                };
                if changed {
                    update_host_snapshot(&ctx, ctx.mesh.connected_relays());
                    let _ = ctx.bcast_tx.send(JamWireMessage::PeerCount { count });
                    ctx.mesh.publish(&NostrEnvelope::HostPeers {
                        sender_id: ctx.host_id.clone(),
                        count,
                    });
                }
            }
        }
    }
}

fn handle_host_nostr_envelope(ctx: &HybridHostCoordCtx, env: NostrEnvelope) {
    match env {
        NostrEnvelope::GuestHello { sender_id } => {
            let count = {
                let mut map = ctx.peers.lock();
                map.entry(sender_id)
                    .and_modify(|e| e.last_seen = Instant::now())
                    .or_insert_with(HostPeerEntry::new_nostr);
                map.len()
            };
            update_host_snapshot(ctx, ctx.mesh.connected_relays());
            publish_host_offer(ctx);
            let _ = ctx.bcast_tx.send(JamWireMessage::PeerCount { count });
            ctx.mesh.publish(&NostrEnvelope::HostPeers {
                sender_id: ctx.host_id.clone(),
                count,
            });
        }
        NostrEnvelope::GuestPing { sender_id } => {
            let (is_new, count) = {
                let mut map = ctx.peers.lock();
                let existed = map.contains_key(&sender_id);
                map.entry(sender_id)
                    .and_modify(|e| e.last_seen = Instant::now())
                    .or_insert_with(HostPeerEntry::new_nostr);
                (!existed, map.len())
            };
            if is_new {
                update_host_snapshot(ctx, ctx.mesh.connected_relays());
                publish_host_offer(ctx);
                let _ = ctx.bcast_tx.send(JamWireMessage::PeerCount { count });
                ctx.mesh.publish(&NostrEnvelope::HostPeers {
                    sender_id: ctx.host_id.clone(),
                    count,
                });
            }
        }
        NostrEnvelope::GuestBye { sender_id } => {
            let (removed, count) = {
                let mut map = ctx.peers.lock();
                let should_remove = map.get(&sender_id).is_some_and(|e| !e.is_p2p());
                if should_remove {
                    map.remove(&sender_id);
                }
                (should_remove, map.len())
            };
            if removed {
                update_host_snapshot(ctx, ctx.mesh.connected_relays());
                let _ = ctx.bcast_tx.send(JamWireMessage::PeerCount { count });
                ctx.mesh.publish(&NostrEnvelope::HostPeers {
                    sender_id: ctx.host_id.clone(),
                    count,
                });
            }
        }
        NostrEnvelope::GuestAddTrack { sender_id, track } => {
            {
                let mut map = ctx.peers.lock();
                map.entry(sender_id)
                    .and_modify(|e| e.last_seen = Instant::now())
                    .or_insert_with(HostPeerEntry::new_nostr);
            }
            if ctx.session_id.load(Ordering::SeqCst) == ctx.my_session {
                let _ = ctx.event_tx.send(JamIncomingEvent::GuestAddedTrack(track));
            }
        }
        _ => {}
    }
}

fn publish_host_offer(ctx: &HybridHostCoordCtx) {
    let addr = ctx.iroh_addr.read().clone();
    let state = ctx
        .latest_host_state
        .read()
        .as_ref()
        .map(HostStateSnapshot::fresh_message)
        .map(|fresh| compact_sync_for_nostr(&fresh));
    let peer_count = ctx.peers.lock().len();
    ctx.mesh.publish(&NostrEnvelope::HostOffer {
        sender_id: ctx.host_id.clone(),
        iroh_addr: addr,
        state,
        peer_count,
    });
}

fn update_host_snapshot(ctx: &HybridHostCoordCtx, relays: usize) {
    if ctx.session_id.load(Ordering::SeqCst) != ctx.my_session {
        return;
    }
    let (peer_count, p2p_peers) = {
        let map = ctx.peers.lock();
        let p2p = map.values().filter(|e| e.is_p2p()).count();
        (map.len(), p2p)
    };
    let (transport, status) = if p2p_peers > 0 {
        (
            JamTransport::HybridP2p,
            format!("Прямое соединение ({p2p_peers})"),
        )
    } else if relays > 0 {
        (JamTransport::HybridNostr, "Комната готова".to_string())
    } else {
        (JamTransport::HybridNostr, "Подключение…".to_string())
    };

    let updated = {
        let mut st = ctx.snapshot.write();
        let changed = st.transport != transport
            || st.peer_count != peer_count
            || st.relay_count != relays
            || st.p2p_peers != p2p_peers
            || st.status != status;
        if !changed {
            return;
        }
        st.transport = transport;
        st.peer_count = peer_count;
        st.relay_count = relays;
        st.p2p_peers = p2p_peers;
        st.status = status;
        st.clone()
    };
    let _ = ctx.event_tx.send(JamIncomingEvent::SnapshotChanged(updated));
}

// ─────────────────────────── Hybrid Guest internals ───────────────────────────

#[cfg_attr(not(feature = "jam-p2p"), allow(dead_code))]
struct HybridGuestCtx {
    my_session: u64,
    guest_id: String,
    room_code: String,
    use_n0: bool,
    mesh: Arc<NostrMesh>,
    nostr_rx: mpsc::UnboundedReceiver<NostrEnvelope>,
    relay_count_rx: watch::Receiver<usize>,
    bcast_tx: broadcast::Sender<JamWireMessage>,
    outgoing_rx: broadcast::Receiver<JamWireMessage>,
    snapshot: Arc<RwLock<JamSnapshot>>,
    session_id: Arc<AtomicU64>,
    event_tx: mpsc::UnboundedSender<JamIncomingEvent>,
    shut_rx: watch::Receiver<bool>,
    #[cfg_attr(not(feature = "jam-p2p"), allow(dead_code))]
    mesh_shut_rx: watch::Receiver<bool>,
    _mesh_shut_guard: MeshShutdownGuard,
    rt: tokio::runtime::Handle,
}

#[cfg_attr(not(feature = "jam-p2p"), allow(dead_code))]
enum GuestP2pSignal {
    Connected(String),
    PathUpdated(String),
    Disconnected,
    #[cfg(feature = "jam-p2p")]
    AttemptFailed(iroh::EndpointId),
}

async fn run_hybrid_guest(mut ctx: HybridGuestCtx) {
    let p2p_active = Arc::new(AtomicBool::new(false));
    #[cfg(feature = "jam-p2p")]
    let mut p2p_attempted_id: Option<iroh::EndpointId> = None;
    #[cfg(feature = "jam-p2p")]
    let mut p2p_retry_after: Option<(iroh::EndpointId, Instant)> = None;
    #[cfg(feature = "jam-p2p")]
    let mut p2p_fail_count: u32 = 0;
    let mut host_seen = false;
    #[cfg_attr(not(feature = "jam-p2p"), allow(unused_variables))]
    let (p2p_sig_tx, mut p2p_sig_rx) = mpsc::unbounded_channel::<GuestP2pSignal>();

    let mut hello_tick = tokio::time::interval(Duration::from_secs(3));
    hello_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut ping_tick = tokio::time::interval(Duration::from_secs(15));
    ping_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            biased;
            changed = ctx.shut_rx.changed() => {
                if changed.is_err() || *ctx.shut_rx.borrow() {
                    ctx.mesh.publish(&NostrEnvelope::GuestBye {
                        sender_id: ctx.guest_id.clone(),
                    });
                    // Relay workers stay alive on their separate mesh_shut_rx until flush finishes.
                    tokio::time::sleep(Duration::from_millis(MESH_SHUTDOWN_FLUSH_MS)).await;
                    break;
                }
            }
            Ok(()) = ctx.relay_count_rx.changed() => {
                let relays = *ctx.relay_count_rx.borrow();
                if relays > 0 && !host_seen {
                    ctx.mesh.publish(&NostrEnvelope::GuestHello {
                        sender_id: ctx.guest_id.clone(),
                    });
                }
                if !p2p_active.load(Ordering::SeqCst) {
                    update_guest_nostr_snapshot(&ctx, relays, host_seen);
                } else if ctx.session_id.load(Ordering::SeqCst) == ctx.my_session {
                    let updated = {
                        let mut st = ctx.snapshot.write();
                        st.relay_count = relays;
                        st.clone()
                    };
                    let _ = ctx.event_tx.send(JamIncomingEvent::SnapshotChanged(updated));
                }
            }
            _ = hello_tick.tick() => {
                if !host_seen && ctx.mesh.connected_relays() > 0 {
                    ctx.mesh.publish(&NostrEnvelope::GuestHello {
                        sender_id: ctx.guest_id.clone(),
                    });
                }
            }
            _ = ping_tick.tick() => {
                if host_seen && !p2p_active.load(Ordering::SeqCst) && ctx.mesh.connected_relays() > 0 {
                    ctx.mesh.publish(&NostrEnvelope::GuestPing {
                        sender_id: ctx.guest_id.clone(),
                    });
                }
            }
            outgoing = ctx.outgoing_rx.recv() => {
                if let Ok(JamWireMessage::AddTrack { track }) = outgoing {
                    // When P2P is active, the P2P worker receives the same broadcast and sends it over QUIC.
                    if !p2p_active.load(Ordering::SeqCst) {
                        ctx.mesh.publish(&NostrEnvelope::GuestAddTrack {
                            sender_id: ctx.guest_id.clone(),
                            track,
                        });
                    }
                }
            }
            Some(sig) = p2p_sig_rx.recv() => {
                match sig {
                    GuestP2pSignal::Connected(status) | GuestP2pSignal::PathUpdated(status) => {
                        host_seen = true;
                        #[cfg(feature = "jam-p2p")]
                        {
                            p2p_fail_count = 0;
                            p2p_retry_after = None;
                        }
                        if ctx.session_id.load(Ordering::SeqCst) == ctx.my_session {
                            let updated = {
                                let mut st = ctx.snapshot.write();
                                st.transport = JamTransport::HybridP2p;
                                st.relay_count = ctx.mesh.connected_relays();
                                st.peer_count = st.peer_count.max(1);
                                st.p2p_peers = 1;
                                st.status = status;
                                st.clone()
                            };
                            let _ = ctx.event_tx.send(JamIncomingEvent::SnapshotChanged(updated));
                        }
                    }
                    GuestP2pSignal::Disconnected => {
                        #[cfg(feature = "jam-p2p")]
                        {
                            if let Some(id) = p2p_attempted_id.take() {
                                p2p_retry_after = Some((id, Instant::now() + Duration::from_secs(2)));
                            }
                        }
                        update_guest_nostr_snapshot(&ctx, ctx.mesh.connected_relays(), host_seen);
                        if ctx.mesh.connected_relays() > 0 {
                            ctx.mesh.publish(&NostrEnvelope::GuestHello {
                                sender_id: ctx.guest_id.clone(),
                            });
                        }
                    }
                    #[cfg(feature = "jam-p2p")]
                    GuestP2pSignal::AttemptFailed(failed_id) => {
                        if p2p_attempted_id == Some(failed_id) {
                            p2p_attempted_id = None;
                        }
                        let shift = p2p_fail_count.min(4);
                        let delay_secs = P2P_RETRY_BASE_SECS
                            .saturating_mul(1u64 << shift)
                            .min(P2P_RETRY_MAX_SECS);
                        p2p_fail_count = p2p_fail_count.saturating_add(1);
                        p2p_retry_after =
                            Some((failed_id, Instant::now() + Duration::from_secs(delay_secs)));
                    }
                }
            }
            Some(env) = ctx.nostr_rx.recv() => {
                match env {
                    NostrEnvelope::HostOffer { iroh_addr, state, peer_count, .. } => {
                        host_seen = true;
                        let effective_peers = peer_count.max(1);
                        if ctx.session_id.load(Ordering::SeqCst) == ctx.my_session {
                            let maybe_updated = {
                                let mut st = ctx.snapshot.write();
                                if st.peer_count != effective_peers {
                                    st.peer_count = effective_peers;
                                    Some(st.clone())
                                } else {
                                    None
                                }
                            };
                            if let Some(updated) = maybe_updated {
                                let _ = ctx.event_tx.send(JamIncomingEvent::SnapshotChanged(updated));
                            }
                        }
                        if !p2p_active.load(Ordering::SeqCst) {
                            update_guest_nostr_snapshot(&ctx, ctx.mesh.connected_relays(), true);
                            if let Some(st_msg) = state {
                                emit_wire_to_guest(
                                    &ctx.event_tx,
                                    &ctx.session_id,
                                    ctx.my_session,
                                    st_msg,
                                );
                            }
                        }
                        #[cfg(feature = "jam-p2p")]
                        if let Some(addr) = iroh_addr {
                            let in_flight = p2p_attempted_id == Some(addr.id);
                            let cooling_down = p2p_retry_after
                                .as_ref()
                                .is_some_and(|(id, until)| *id == addr.id && Instant::now() < *until);
                            if !p2p_active.load(Ordering::SeqCst) && !in_flight && !cooling_down {
                                p2p_attempted_id = Some(addr.id);
                                let upgrade_ctx = GuestP2pUpgradeCtx {
                                    my_session: ctx.my_session,
                                    guest_id: ctx.guest_id.clone(),
                                    room_code: ctx.room_code.clone(),
                                    use_n0: ctx.use_n0,
                                    addr,
                                    p2p_active: p2p_active.clone(),
                                    p2p_sig_tx: p2p_sig_tx.clone(),
                                    bcast_rx: ctx.bcast_tx.subscribe(),
                                    snapshot: ctx.snapshot.clone(),
                                    session_id: ctx.session_id.clone(),
                                    event_tx: ctx.event_tx.clone(),
                                    shut_rx: ctx.mesh_shut_rx.clone(),
                                };
                                ctx.rt.spawn(async move {
                                    run_guest_p2p_upgrade(upgrade_ctx).await;
                                });
                            }
                        }
                        #[cfg(not(feature = "jam-p2p"))]
                        let _ = iroh_addr;
                    }
                    NostrEnvelope::HostState { state, .. } => {
                        host_seen = true;
                        if !p2p_active.load(Ordering::SeqCst) {
                            update_guest_nostr_snapshot(&ctx, ctx.mesh.connected_relays(), true);
                            emit_wire_to_guest(
                                &ctx.event_tx,
                                &ctx.session_id,
                                ctx.my_session,
                                state,
                            );
                        }
                    }
                    NostrEnvelope::HostPeers { count, .. } => {
                        if ctx.session_id.load(Ordering::SeqCst) == ctx.my_session {
                            let updated = {
                                let mut st = ctx.snapshot.write();
                                st.peer_count = count;
                                st.clone()
                            };
                            let _ = ctx.event_tx.send(JamIncomingEvent::SnapshotChanged(updated));
                        }
                    }
                    NostrEnvelope::HostClosed { .. } => {
                        if ctx.session_id.load(Ordering::SeqCst) == ctx.my_session {
                            let off = JamSnapshot {
                                role: JamRole::Off,
                                transport: JamTransport::Off,
                                room_code: String::new(),
                                room_url: String::new(),
                                peer_count: 0,
                                relay_count: 0,
                                p2p_peers: 0,
                                status: "Хост закрыл комнату".to_string(),
                            };
                            *ctx.snapshot.write() = off.clone();
                            let _ = ctx.event_tx.send(JamIncomingEvent::SnapshotChanged(off));
                        }
                        break;
                    }
                    _ => {}
                }
            }
        }
    }
}

fn update_guest_nostr_snapshot(ctx: &HybridGuestCtx, relays: usize, host_seen: bool) {
    if ctx.session_id.load(Ordering::SeqCst) != ctx.my_session {
        return;
    }
    let status = if host_seen {
        "Подключено (облачная синхронизация)".to_string()
    } else if relays > 0 {
        format!("Жду хоста {}…", ctx.room_code)
    } else {
        "Подключение к серверу синхронизации…".to_string()
    };
    let maybe_updated = {
        let mut st = ctx.snapshot.write();
        let next_peers = if host_seen { st.peer_count.max(1) } else { st.peer_count };
        let changed = st.transport != JamTransport::HybridNostr
            || st.relay_count != relays
            || st.p2p_peers != 0
            || st.peer_count != next_peers
            || st.status != status;
        if !changed {
            None
        } else {
            st.transport = JamTransport::HybridNostr;
            st.relay_count = relays;
            st.p2p_peers = 0;
            st.peer_count = next_peers;
            st.status = status;
            Some(st.clone())
        }
    };
    if let Some(updated) = maybe_updated {
        let _ = ctx.event_tx.send(JamIncomingEvent::SnapshotChanged(updated));
    }
}

#[cfg(feature = "jam-p2p")]
struct GuestP2pUpgradeCtx {
    my_session: u64,
    guest_id: String,
    room_code: String,
    use_n0: bool,
    addr: iroh::EndpointAddr,
    p2p_active: Arc<AtomicBool>,
    p2p_sig_tx: mpsc::UnboundedSender<GuestP2pSignal>,
    bcast_rx: broadcast::Receiver<JamWireMessage>,
    snapshot: Arc<RwLock<JamSnapshot>>,
    session_id: Arc<AtomicU64>,
    event_tx: mpsc::UnboundedSender<JamIncomingEvent>,
    shut_rx: watch::Receiver<bool>,
}

#[cfg(feature = "jam-p2p")]
async fn run_guest_p2p_upgrade(mut ctx: GuestP2pUpgradeCtx) {
    let target_id = ctx.addr.id;
    let ep = match bind_guest_endpoint(ctx.use_n0).await {
        Ok(ep) => ep,
        Err(err) => {
            tracing::debug!("Jam guest iroh bind failed (staying on Nostr): {err}");
            if !*ctx.shut_rx.borrow() {
                let _ = ctx.p2p_sig_tx.send(GuestP2pSignal::AttemptFailed(target_id));
            }
            return;
        }
    };

    let dial_fut = tokio::time::timeout(
        Duration::from_secs(P2P_DIAL_TIMEOUT_SECS),
        dial_host(&ep, ctx.addr),
    );
    let conn = tokio::select! {
        biased;
        _ = ctx.shut_rx.changed() => {
            ep.close().await;
            return;
        }
        res = dial_fut => match res {
            Ok(Ok(c)) => c,
            Ok(Err(err)) => {
                tracing::debug!("Jam guest iroh dial failed (staying on Nostr): {err}");
                ep.close().await;
                if !*ctx.shut_rx.borrow() {
                    let _ = ctx.p2p_sig_tx.send(GuestP2pSignal::AttemptFailed(target_id));
                }
                return;
            }
            Err(_) => {
                tracing::debug!("Jam guest iroh dial timed out (staying on Nostr)");
                ep.close().await;
                if !*ctx.shut_rx.borrow() {
                    let _ = ctx.p2p_sig_tx.send(GuestP2pSignal::AttemptFailed(target_id));
                }
                return;
            }
        }
    };

    let (mut send, mut recv) = match tokio::time::timeout(
        Duration::from_secs(P2P_IO_TIMEOUT_SECS),
        conn.open_bi(),
    )
    .await
    {
        Ok(Ok(pair)) => pair,
        Ok(Err(err)) => {
            tracing::debug!("Jam guest iroh open_bi failed: {err}");
            conn.close(0u32.into(), b"open-bi-failed");
            ep.close().await;
            if !*ctx.shut_rx.borrow() {
                let _ = ctx.p2p_sig_tx.send(GuestP2pSignal::AttemptFailed(target_id));
            }
            return;
        }
        Err(_) => {
            tracing::debug!("Jam guest iroh open_bi timed out");
            conn.close(0u32.into(), b"open-bi-timeout");
            ep.close().await;
            if !*ctx.shut_rx.borrow() {
                let _ = ctx.p2p_sig_tx.send(GuestP2pSignal::AttemptFailed(target_id));
            }
            return;
        }
    };

    let auth_token = compute_p2p_auth_token(&ctx.room_code, &ctx.guest_id);
    if !matches!(
        tokio::time::timeout(
            Duration::from_secs(P2P_IO_TIMEOUT_SECS),
            write_frame(
                &mut send,
                &P2pFrame::GuestHello {
                    peer_id: ctx.guest_id.clone(),
                    auth_token,
                },
            ),
        )
        .await,
        Ok(Ok(()))
    ) {
        conn.close(0u32.into(), b"hello-failed");
        ep.close().await;
        if !*ctx.shut_rx.borrow() {
            let _ = ctx.p2p_sig_tx.send(GuestP2pSignal::AttemptFailed(target_id));
        }
        return;
    }

    ctx.p2p_active.store(true, Ordering::SeqCst);
    let mut last_path_status = format_p2p_status(&conn);
    tracing::info!("Jam guest upgraded to iroh P2P: {last_path_status}");
    let _ = ctx
        .p2p_sig_tx
        .send(GuestP2pSignal::Connected(last_path_status.clone()));

    let mut path_tick = tokio::time::interval(Duration::from_secs(3));
    path_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            biased;
            changed = ctx.shut_rx.changed() => {
                if changed.is_err() || *ctx.shut_rx.borrow() {
                    let _ = send.finish();
                    conn.close(0u32.into(), b"guest-stop");
                    break;
                }
            }
            _ = path_tick.tick() => {
                let now_status = format_p2p_status(&conn);
                if now_status != last_path_status {
                    last_path_status = now_status.clone();
                    let _ = ctx.p2p_sig_tx.send(GuestP2pSignal::PathUpdated(now_status));
                }
            }
            outgoing = ctx.bcast_rx.recv() => {
                if let Ok(wire @ JamWireMessage::AddTrack { .. }) = outgoing
                    && !matches!(
                        tokio::time::timeout(
                            Duration::from_secs(P2P_IO_TIMEOUT_SECS),
                            write_frame(&mut send, &P2pFrame::Wire(Box::new(wire))),
                        )
                        .await,
                        Ok(Ok(()))
                    )
                {
                    break;
                }
            }
            incoming = read_frame(&mut recv) => {
                match incoming {
                    Ok(Some(P2pFrame::Wire(wire))) => match *wire {
                        JamWireMessage::PeerCount { count } => {
                            if ctx.session_id.load(Ordering::SeqCst) == ctx.my_session {
                                let updated = {
                                    let mut st = ctx.snapshot.write();
                                    st.peer_count = count;
                                    st.clone()
                                };
                                let _ = ctx.event_tx.send(JamIncomingEvent::SnapshotChanged(updated));
                            }
                        }
                        other => emit_wire_to_guest(
                            &ctx.event_tx,
                            &ctx.session_id,
                            ctx.my_session,
                            other,
                        ),
                    },
                    Ok(Some(_)) => {}
                    Ok(None) | Err(_) => break,
                }
            }
        }
    }

    ctx.p2p_active.store(false, Ordering::SeqCst);
    ep.close().await;
    if !*ctx.shut_rx.borrow() {
        let _ = ctx.p2p_sig_tx.send(GuestP2pSignal::Disconnected);
    }
}

fn emit_wire_to_guest(
    event_tx: &mpsc::UnboundedSender<JamIncomingEvent>,
    session_id: &AtomicU64,
    my_session: u64,
    wire: JamWireMessage,
) {
    if session_id.load(Ordering::SeqCst) != my_session {
        return;
    }
    if let JamWireMessage::SyncState {
        track,
        position_secs,
        is_playing,
        queue,
        queue_index,
        sent_at_ms,
    } = wire
    {
        let compensated = compensate_sync_position(position_secs, is_playing, sent_at_ms);
        let _ = event_tx.send(JamIncomingEvent::StateSynced {
            track,
            position_secs: compensated,
            is_playing,
            queue,
            queue_index,
            received_at: Instant::now(),
        });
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
            sent_at_ms: 1_700_000_000_000,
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
                sent_at_ms,
            } => {
                assert_eq!(track.unwrap().id, "42");
                assert!((position_secs - 15.5).abs() < 1e-6);
                assert!(is_playing);
                assert_eq!(queue.len(), 1);
                assert_eq!(queue_index, 0);
                assert_eq!(sent_at_ms, 1_700_000_000_000);
            }
            other => panic!("unexpected variant: {other:?}"),
        }
    }

    #[tokio::test]
    async fn test_jam_host_and_guest_sync_loopback() {
        let rt = tokio::runtime::Handle::current();
        let host = JamController::new();
        let guest = JamController::new();
        let (host_tx, mut host_rx) = mpsc::unbounded_channel();
        let (guest_tx, mut guest_rx) = mpsc::unbounded_channel();

        let initial_track = sample_track("101", "Initial Groove");
        let initial_state = JamWireMessage::SyncState {
            track: Some(initial_track.clone()),
            position_secs: 24.0,
            is_playing: true,
            queue: vec![initial_track],
            queue_index: 0,
            sent_at_ms: 0,
        };

        let host_snap = host
            .start_host(&rt, 0, initial_state, host_tx)
            .expect("host start");
        assert_eq!(host_snap.role, JamRole::Host);
        assert_eq!(host_snap.transport, JamTransport::LanWs);

        let port = host_snap
            .room_url
            .rsplit(':')
            .next()
            .expect("port")
            .to_string();
        guest.join_guest(&rt, format!("ws://127.0.0.1:{port}"), guest_tx);

        // Wait for guest initial StateSynced.
        let synced = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match guest_rx.recv().await {
                    Some(JamIncomingEvent::StateSynced {
                        track,
                        position_secs,
                        is_playing,
                        ..
                    }) => break (track, position_secs, is_playing),
                    Some(_) => continue,
                    None => panic!("guest channel closed"),
                }
            }
        })
        .await
        .expect("timed out waiting for guest sync");
        assert_eq!(synced.0.unwrap().id, "101");
        assert!((synced.1 - 24.0).abs() < 1e-6);
        assert!(synced.2);

        // Guest adds a track -> Host receives GuestAddedTrack.
        guest.send_guest_add_track(sample_track("202", "Guest Pick"));
        let added = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match host_rx.recv().await {
                    Some(JamIncomingEvent::GuestAddedTrack(tr)) => break tr,
                    Some(_) => continue,
                    None => panic!("host channel closed"),
                }
            }
        })
        .await
        .expect("timed out waiting for GuestAddedTrack");
        assert_eq!(added.id, "202");

        guest.stop();
        host.stop();
        assert_eq!(guest.snapshot().role, JamRole::Off);
        assert_eq!(host.snapshot().role, JamRole::Off);
    }

    #[test]
    fn host_state_snapshot_advances_playing_position_beyond_five_seconds() {
        let tr = sample_track("77", "Long Song");
        let now_ms = chrono::Utc::now().timestamp_millis();
        let snap = HostStateSnapshot {
            msg: JamWireMessage::SyncState {
                track: Some(tr.clone()),
                position_secs: 10.0,
                is_playing: true,
                queue: vec![tr],
                queue_index: 0,
                sent_at_ms: now_ms - 45_000,
            },
            captured_at: Instant::now() - Duration::from_secs(45),
        };
        match snap.fresh_message() {
            JamWireMessage::SyncState {
                position_secs,
                sent_at_ms,
                ..
            } => {
                assert!(
                    (54.5..=56.0).contains(&position_secs),
                    "expected position advanced to ~55s (not clamped to 15s!), got {position_secs}"
                );
                assert!(
                    (chrono::Utc::now().timestamp_millis() - sent_at_ms).abs() < 500,
                    "sent_at_ms must be refreshed to now"
                );
            }
            other => panic!("unexpected variant: {other:?}"),
        }
    }

    #[tokio::test]
    async fn jam_lan_ws_cross_service_yt_and_ym_sync() {
        let rt = tokio::runtime::Handle::current();
        let host = JamController::new();
        let guest = JamController::new();
        let (host_tx, mut host_rx) = mpsc::unbounded_channel();
        let (guest_tx, mut guest_rx) = mpsc::unbounded_channel();

        let yt_track = sample_track("yt:dQw4w9WgXcQ", "Never Gonna Give You Up");
        let ym_track = sample_track("101", "Yandex Track");
        let initial_state = JamWireMessage::SyncState {
            track: Some(yt_track.clone()),
            position_secs: 42.5,
            is_playing: true,
            queue: vec![yt_track.clone(), ym_track.clone()],
            queue_index: 0,
            sent_at_ms: chrono::Utc::now().timestamp_millis(),
        };

        let host_snap = host
            .start_host(&rt, 0, initial_state, host_tx)
            .expect("host start");
        let port = host_snap
            .room_url
            .rsplit(':')
            .next()
            .expect("port")
            .to_string();
        guest.join_guest(&rt, format!("ws://127.0.0.1:{port}"), guest_tx);

        let synced = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match guest_rx.recv().await {
                    Some(JamIncomingEvent::StateSynced {
                        track,
                        position_secs,
                        is_playing,
                        queue,
                        queue_index,
                        ..
                    }) => break (track, position_secs, is_playing, queue, queue_index),
                    Some(_) => continue,
                    None => panic!("guest channel closed"),
                }
            }
        })
        .await
        .expect("timed out waiting for cross-service guest sync");

        let synced_tr = synced.0.expect("active track present");
        assert_eq!(synced_tr.id, "yt:dQw4w9WgXcQ");
        assert!(synced_tr.is_youtube());
        assert_eq!(synced_tr.youtube_video_id(), Some("dQw4w9WgXcQ"));
        assert!(
            (42.49..=44.5).contains(&synced.1),
            "expected cross-service Jam position around 42.5s (with real-time compensation), got {}",
            synced.1
        );
        assert!(synced.2);
        assert_eq!(synced.3.len(), 2);
        assert_eq!(synced.3[0].id, "yt:dQw4w9WgXcQ");
        assert_eq!(synced.3[1].id, "101");
        assert_eq!(synced.4, 0);

        // Guest adds another YouTube track cross-service -> Host receives intact yt: ID.
        guest.send_guest_add_track(sample_track("yt:kJQP7kiw5Fk", "Guest YT Pick"));
        let added = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match host_rx.recv().await {
                    Some(JamIncomingEvent::GuestAddedTrack(tr)) => break tr,
                    Some(_) => continue,
                    None => panic!("host channel closed"),
                }
            }
        })
        .await
        .expect("timed out waiting for YT GuestAddedTrack");
        assert_eq!(added.id, "yt:kJQP7kiw5Fk");
        assert!(added.is_youtube());
        assert_eq!(added.youtube_video_id(), Some("kJQP7kiw5Fk"));

        guest.stop();
        host.stop();
        tokio::time::sleep(Duration::from_millis(80)).await;
    }

    /// Live end-to-end smoke test through real public Nostr relays + real iroh P2P upgrade!
    /// Run manually with: `cargo test -p noctune-core live_hybrid_nostr_and_iroh_upgrade -- --ignored --nocapture`
    #[cfg(feature = "jam-p2p")]
    #[tokio::test]
    #[ignore]
    async fn live_hybrid_nostr_and_iroh_upgrade() {
        let rt = tokio::runtime::Handle::current();
        let host = JamController::new();
        let guest = JamController::new();
        let (host_tx, mut host_rx) = mpsc::unbounded_channel();
        let (guest_tx, mut guest_rx) = mpsc::unbounded_channel();

        let track1 = sample_track("9001", "Nostr + P2P Live");
        let init_state = JamWireMessage::SyncState {
            track: Some(track1.clone()),
            position_secs: 33.0,
            is_playing: true,
            queue: vec![track1],
            queue_index: 0,
            sent_at_ms: chrono::Utc::now().timestamp_millis(),
        };

        let host_snap = host
            .start_hybrid_host(&rt, init_state, host_tx)
            .expect("start hybrid host");
        let code = host_snap.room_code.clone();
        println!("LIVE ROOM CODE: {code}");

        // Wait briefly for at least 1 Nostr relay to connect on host.
        tokio::time::sleep(Duration::from_secs(2)).await;
        guest.join_guest(&rt, code, guest_tx);

        // Expect guest to receive initial sync (via Nostr first, then upgrade to iroh P2P).
        let mut saw_sync = false;
        let mut saw_p2p = false;
        let deadline = Instant::now() + Duration::from_secs(18);
        while Instant::now() < deadline && !(saw_sync && saw_p2p) {
            match tokio::time::timeout(Duration::from_secs(2), guest_rx.recv()).await {
                Ok(Some(JamIncomingEvent::StateSynced { track, .. })) => {
                    println!("GUEST SYNCED: {:?}", track.map(|t| t.title));
                    saw_sync = true;
                }
                Ok(Some(JamIncomingEvent::SnapshotChanged(snap))) => {
                    println!(
                        "GUEST SNAP: {:?} peers={} relays={} status={}",
                        snap.transport, snap.peer_count, snap.relay_count, snap.status
                    );
                    if snap.transport == JamTransport::HybridP2p {
                        saw_p2p = true;
                    }
                }
                Ok(Some(other)) => println!("GUEST EV: {other:?}"),
                _ => {}
            }
        }
        assert!(saw_sync, "guest never received StateSynced over Nostr/P2P");
        assert!(saw_p2p, "guest did not upgrade to iroh P2P QUIC");

        // Verify Guest -> Host AddTrack over upgraded P2P QUIC!
        guest.send_guest_add_track(sample_track("9002", "Added over P2P QUIC"));
        let added = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match host_rx.recv().await {
                    Some(JamIncomingEvent::GuestAddedTrack(tr)) => break tr,
                    Some(_) => continue,
                    None => panic!("host rx closed"),
                }
            }
        })
        .await
        .expect("timed out waiting for P2P AddTrack");
        assert_eq!(added.id, "9002");

        guest.stop();
        host.stop();
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}
