use crate::config::RelayConfig;
use crate::limits::{MAX_FRAME_BYTES, ROOM_BYTES_BURST, ROOM_BYTES_REFILL_PER_SEC, TokenBucket};
use crate::socket_queue::{SocketWriterHandle, TrackedBulkFrame};
use bytes::Bytes;
use chrono::Utc;
use noctune_connect_proto::{
    DeviceCapabilities, DeviceCert, DeviceKind, E2eMsgKind, PubKey32, RegisterDevice, RevokeDevice,
    RoomDeviceInfo, RoomId, RoomManifest, SessionVersion, Sig64, TransferProof, WireMessage,
    WrappedGroupKey, verify_recovery_claim, verify_sync_wrapped_keys,
};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::{Semaphore, mpsc, oneshot};
use tokio::time::Instant;
use uuid::Uuid;

pub const ROOM_CHANNEL_CAP: usize = 256;
pub const TRANSFER_PREPARE_TIMEOUT: Duration = Duration::from_secs(6);
pub const TRANSFER_FREEZE_TIMEOUT: Duration = Duration::from_secs(2);
pub const RECOVERY_COLLECTION_WINDOW: Duration = Duration::from_millis(1500);
pub const RECOVERY_YIELD_WAIT_TIMEOUT: Duration = Duration::from_secs(2);
pub const EMPTY_ROOM_STATE_TTL: Duration = Duration::from_secs(60);

const MAX_RECOVERY_EPOCH_JUMP: u64 = 1_000_000;
const MAX_PENDING_WRAPPED_KEYS: usize = 64;
const MAX_STORED_STATE_BYTES: usize = 40 * 1024;
const ROOM_REALTIME_BYTES_BURST: f64 = ROOM_BYTES_BURST / 2.0;
const ROOM_REALTIME_BYTES_REFILL_PER_SEC: f64 = ROOM_BYTES_REFILL_PER_SEC / 2.0;

#[derive(Debug, Clone)]
pub struct JoinFailure {
    pub code: String,
    pub message: String,
}

#[derive(Debug)]
pub struct JoinDeviceParams {
    pub device_pk: PubKey32,
    pub device_name: String,
    pub device_kind: DeviceKind,
    pub capabilities: DeviceCapabilities,
    pub last_playback_epoch: u64,
    pub writer: SocketWriterHandle,
    pub conn_id: u64,
    pub reply: oneshot::Sender<std::result::Result<(), JoinFailure>>,
}

#[derive(Debug)]
pub enum RoomEvent {
    JoinDevice(JoinDeviceParams),
    LeaveDevice {
        device_pk: PubKey32,
        conn_id: u64,
    },
    IncomingMessage {
        device_pk: PubKey32,
        conn_id: u64,
        frame_bytes: usize,
        msg: Box<WireMessage>,
    },
}

#[derive(Debug, Clone)]
pub struct RoomHandle {
    pub actor_id: u64,
    pub tx: mpsc::Sender<RoomEvent>,
}

#[derive(Clone)]
pub struct RoomRegistry {
    config: RelayConfig,
    server_generation: Uuid,
    global_bulk_sem: Arc<Semaphore>,
    rooms: Arc<Mutex<HashMap<RoomId, RoomHandle>>>,
    next_actor_id: Arc<AtomicU64>,
}

impl RoomRegistry {
    pub fn new(config: RelayConfig, server_generation: Uuid) -> Self {
        let global_bulk_sem = Arc::new(Semaphore::new(config.global_bulk_mem_bytes));
        Self {
            config,
            server_generation,
            global_bulk_sem,
            rooms: Arc::new(Mutex::new(HashMap::new())),
            next_actor_id: Arc::new(AtomicU64::new(1)),
        }
    }

    pub fn get_or_spawn(&self, room_id: RoomId) -> Option<RoomHandle> {
        let mut rooms = self.rooms.lock();
        if let Some(existing) = rooms.get(&room_id)
            && !existing.tx.is_closed()
        {
            return Some(existing.clone());
        }
        rooms.retain(|_, h| !h.tx.is_closed());
        if rooms.len() >= self.config.max_rooms {
            return None;
        }

        let actor_id = self.next_actor_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel(ROOM_CHANNEL_CAP);
        let handle = RoomHandle {
            actor_id,
            tx: tx.clone(),
        };
        rooms.insert(room_id, handle.clone());
        drop(rooms);

        let actor = RoomActor::new(
            actor_id,
            room_id,
            self.config.clone(),
            self.server_generation,
            Arc::clone(&self.global_bulk_sem),
            self.clone(),
        );
        tokio::spawn(actor.run(rx));
        Some(handle)
    }

    pub fn get_existing(&self, room_id: &RoomId) -> Option<RoomHandle> {
        let rooms = self.rooms.lock();
        rooms
            .get(room_id)
            .filter(|h| !h.tx.is_closed())
            .cloned()
    }

    fn try_retire_room(
        &self,
        room_id: RoomId,
        actor_id: u64,
        rx: &mut mpsc::Receiver<RoomEvent>,
    ) -> bool {
        let mut rooms = self.rooms.lock();
        if !rx.is_empty() {
            return false;
        }
        rx.close();
        if rooms.get(&room_id).is_some_and(|h| h.actor_id == actor_id) {
            rooms.remove(&room_id);
        }
        true
    }

    pub fn active_rooms_count(&self) -> usize {
        self.rooms.lock().len()
    }

    pub fn bulk_mem_used_bytes(&self) -> usize {
        self.config
            .global_bulk_mem_bytes
            .saturating_sub(self.global_bulk_sem.available_permits())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TransferStage {
    Preparing,
    Freezing,
}

#[derive(Debug, Clone)]
struct PendingTransfer {
    transfer_id: u64,
    initiator_pk: PubKey32,
    from_pk: PubKey32,
    target_pk: PubKey32,
    expected_epoch: u64,
    proof: TransferProof,
    stage: TransferStage,
    deadline: Instant,
}

#[derive(Debug, Clone)]
struct RecoveryClaimData {
    last_epoch: u64,
    is_playing: bool,
    last_user_action_ms: i64,
    device_pk: PubKey32,
    cert: DeviceCert,
    sig: Sig64,
}

#[derive(Debug, Clone)]
struct StoredRecoveryClaim {
    claim: RecoveryClaimData,
}

#[derive(Debug, Clone)]
struct RecoveryYieldWait {
    winner_pk: PubKey32,
    new_playback_epoch: u64,
    losers: Vec<PubKey32>,
    deadline: Instant,
}

#[derive(Debug, Clone)]
struct RecoveryWindow {
    deadline: Instant,
    claims: Vec<StoredRecoveryClaim>,
    yield_wait: Option<RecoveryYieldWait>,
}

impl RecoveryWindow {
    fn active_deadline(&self) -> Instant {
        match &self.yield_wait {
            Some(yw) => yw.deadline,
            None => self.deadline,
        }
    }
}

#[derive(Debug, Clone)]
struct ConnectedDevice {
    conn_id: u64,
    info: RoomDeviceInfo,
    writer: SocketWriterHandle,
}

struct RoomActor {
    actor_id: u64,
    room_id: RoomId,
    config: RelayConfig,
    server_generation: Uuid,
    global_bulk_sem: Arc<Semaphore>,
    registry: RoomRegistry,

    version: SessionVersion,
    active_device_pk: Option<PubKey32>,
    pending_transfer: Option<PendingTransfer>,
    devices: HashMap<PubKey32, ConnectedDevice>,
    latest_state: Option<Arc<Bytes>>,
    latest_manifest_seq: u64,
    manifest_blob: Option<Arc<Bytes>>,
    pending_wrapped_keys: HashMap<PubKey32, WrappedGroupKey>,
    revoked_pks: HashSet<PubKey32>,
    recovery_window: Option<RecoveryWindow>,
    bulk_room_bytes: Arc<AtomicUsize>,
    critical_rate_limiter: TokenBucket,
    realtime_rate_limiter: TokenBucket,
    bulk_rate_limiter: TokenBucket,
    next_transfer_id: u64,
    empty_since: Option<Instant>,
}

impl RoomActor {
    fn new(
        actor_id: u64,
        room_id: RoomId,
        config: RelayConfig,
        server_generation: Uuid,
        global_bulk_sem: Arc<Semaphore>,
        registry: RoomRegistry,
    ) -> Self {
        Self {
            actor_id,
            room_id,
            version: SessionVersion {
                relay_epoch: config.relay_epoch,
                playback_epoch: 0,
                state_revision: 0,
            },
            config,
            server_generation,
            global_bulk_sem,
            registry,
            active_device_pk: None,
            pending_transfer: None,
            devices: HashMap::new(),
            latest_state: None,
            latest_manifest_seq: 0,
            manifest_blob: None,
            pending_wrapped_keys: HashMap::new(),
            revoked_pks: HashSet::new(),
            recovery_window: None,
            bulk_room_bytes: Arc::new(AtomicUsize::new(0)),
            critical_rate_limiter: TokenBucket::new(ROOM_BYTES_BURST, ROOM_BYTES_REFILL_PER_SEC),
            realtime_rate_limiter: TokenBucket::new(
                ROOM_REALTIME_BYTES_BURST,
                ROOM_REALTIME_BYTES_REFILL_PER_SEC,
            ),
            bulk_rate_limiter: TokenBucket::new(ROOM_BYTES_BURST, ROOM_BYTES_REFILL_PER_SEC),
            next_transfer_id: 1,
            empty_since: None,
        }
    }

    async fn run(mut self, mut rx: mpsc::Receiver<RoomEvent>) {
        loop {
            let next_deadline = self.compute_next_deadline();
            tokio::select! {
                maybe_ev = rx.recv() => {
                    let Some(ev) = maybe_ev else {
                        break;
                    };
                    self.handle_event(ev);
                    if self.should_shutdown_immediately()
                        && self.registry.try_retire_room(self.room_id, self.actor_id, &mut rx)
                    {
                        break;
                    }
                }
                () = wait_until_opt(next_deadline), if next_deadline.is_some() => {
                    self.handle_timers();
                    if self.should_shutdown_immediately()
                        && self.registry.try_retire_room(self.room_id, self.actor_id, &mut rx)
                    {
                        break;
                    }
                }
            }
        }

        // Drain any residual events if channel was closed externally; writers are kicked.
        while let Ok(ev) = rx.try_recv() {
            if let RoomEvent::JoinDevice(params) = ev {
                let _ = params.reply.send(Err(JoinFailure {
                    code: "room_retrying".to_string(),
                    message: "room actor retired; retry join".to_string(),
                }));
            }
        }
        for dev in self.devices.values() {
            dev.writer.kick();
        }
    }

    fn compute_next_deadline(&self) -> Option<Instant> {
        let mut earliest: Option<Instant> = None;
        if let Some(pt) = &self.pending_transfer {
            earliest = Some(pt.deadline);
        }
        if let Some(rw) = &self.recovery_window {
            let d = rw.active_deadline();
            earliest = Some(match earliest {
                Some(cur) => cur.min(d),
                None => d,
            });
        }
        if self.devices.is_empty()
            && self.pending_transfer.is_none()
            && self.recovery_window.is_none()
            && let Some(since) = self.empty_since
        {
            let d = since + EMPTY_ROOM_STATE_TTL;
            earliest = Some(match earliest {
                Some(cur) => cur.min(d),
                None => d,
            });
        }
        earliest
    }

    fn should_shutdown_immediately(&self) -> bool {
        self.devices.is_empty()
            && self.pending_transfer.is_none()
            && self.recovery_window.is_none()
            && self.active_device_pk.is_none()
            && self.version.playback_epoch == 0
            && self.latest_state.is_none()
            && self.revoked_pks.is_empty()
            && self.manifest_blob.is_none()
            && self.pending_wrapped_keys.is_empty()
    }

    fn handle_timers(&mut self) {
        let now = Instant::now();

        if let Some(pt) = self.pending_transfer.clone()
            && now >= pt.deadline
        {
            match pt.stage {
                TransferStage::Preparing => {
                    tracing::debug!(
                        room = %self.room_id,
                        transfer_id = pt.transfer_id,
                        "2PC prepare timeout (6s); aborting without interrupting active player"
                    );
                    self.pending_transfer = None;
                    self.send_critical_to(
                        pt.initiator_pk,
                        &WireMessage::TransferAbort {
                            transfer_id: pt.transfer_id,
                            reason: "prepare_timeout".to_string(),
                        },
                    );
                    if pt.target_pk != pt.initiator_pk {
                        self.send_critical_to(
                            pt.target_pk,
                            &WireMessage::TransferAbort {
                                transfer_id: pt.transfer_id,
                                reason: "prepare_timeout".to_string(),
                            },
                        );
                    }
                }
                TransferStage::Freezing => {
                    tracing::debug!(
                        room = %self.room_id,
                        transfer_id = pt.transfer_id,
                        "2PC freeze timeout (2s); committing with start_pos_ms=None"
                    );
                    self.commit_pending_transfer(None);
                }
            }
        }

        if let Some(rw) = self.recovery_window.clone() {
            if let Some(yw) = &rw.yield_wait {
                if now >= yw.deadline {
                    tracing::warn!(
                        room = %self.room_id,
                        winner = %yw.winner_pk,
                        "recovery winner timed out before sending RecoveryYieldBroadcast; falling back"
                    );
                    self.fallback_recovery_winner(yw.winner_pk);
                }
            } else if now >= rw.deadline {
                self.finalize_recovery_window();
            }
        }

        if self.devices.is_empty()
            && self.pending_transfer.is_none()
            && self.recovery_window.is_none()
            && let Some(since) = self.empty_since
            && now >= since + EMPTY_ROOM_STATE_TTL
        {
            self.active_device_pk = None;
            self.version.playback_epoch = 0;
            self.latest_state = None;
            self.latest_manifest_seq = 0;
            self.revoked_pks.clear();
            self.manifest_blob = None;
            self.pending_wrapped_keys.clear();
        }
    }

    fn handle_event(&mut self, ev: RoomEvent) {
        match ev {
            RoomEvent::JoinDevice(params) => {
                self.handle_join(params);
            }
            RoomEvent::LeaveDevice { device_pk, conn_id } => {
                self.handle_leave(device_pk, conn_id);
            }
            RoomEvent::IncomingMessage {
                device_pk,
                conn_id,
                frame_bytes,
                msg,
            } => {
                let Some(dev) = self.devices.get(&device_pk) else {
                    return;
                };
                if dev.conn_id != conn_id {
                    return;
                }
                self.handle_incoming_message(device_pk, frame_bytes, *msg);
            }
        }
    }

    fn handle_join(&mut self, params: JoinDeviceParams) {
        let JoinDeviceParams {
            device_pk,
            device_name,
            device_kind,
            capabilities,
            last_playback_epoch: _,
            writer,
            conn_id,
            reply,
        } = params;

        if self.revoked_pks.contains(&device_pk) {
            let _ = reply.send(Err(JoinFailure {
                code: "revoked".to_string(),
                message: "device has been revoked from this room".to_string(),
            }));
            return;
        }

        let already_present = self.devices.contains_key(&device_pk);
        if !already_present && self.devices.len() >= self.config.max_devices_per_room {
            let _ = reply.send(Err(JoinFailure {
                code: "room_full".to_string(),
                message: "room reached maximum device capacity".to_string(),
            }));
            return;
        }

        let next_state_rev = self.version.state_revision.saturating_add(1);
        let mut session_version = self.version;
        session_version.state_revision = next_state_rev;

        let now_ms = Utc::now().timestamp_millis();
        let info = RoomDeviceInfo {
            device_pk,
            device_id: device_pk.to_hex(),
            device_name,
            device_kind,
            capabilities,
            is_sleeping: false,
            volume: 1.0,
            muted: false,
            connected_at_ms: now_ms,
            yt_gateway: None,
        };

        let mut devices_snapshot: Vec<RoomDeviceInfo> = self
            .devices
            .iter()
            .filter(|(pk, _)| **pk != device_pk)
            .map(|(_, d)| d.info.clone())
            .collect();
        devices_snapshot.push(info.clone());
        devices_snapshot.sort_by_key(|d| d.device_pk);

        let wrapped_key = self.pending_wrapped_keys.get(&device_pk).cloned();
        let auth_ok_msg = WireMessage::AuthOk {
            server_generation: self.server_generation,
            session_version,
            active_device_pk: self.active_device_pk,
            devices: devices_snapshot,
            latest_state: self.latest_state.as_ref().map(|b| (**b).clone()),
            manifest_blob: self.manifest_blob.as_ref().map(|b| (**b).clone()),
            wrapped_key,
            server_time_ms: now_ms,
        };
        let Some(auth_ok_frame) = self.build_auth_ok_frame(auth_ok_msg) else {
            let _ = reply.send(Err(JoinFailure {
                code: "internal_error".to_string(),
                message: "failed to serialize AuthOk within MAX_FRAME_BYTES".to_string(),
            }));
            return;
        };

        // Enqueue AuthOk BEFORE inserting `writer` into `self.devices` so no peer
        // `RoomPresence` broadcast can ever overtake `AuthOk` in the Critical FIFO.
        if !writer.send_critical(auth_ok_frame) {
            let _ = reply.send(Err(JoinFailure {
                code: "socket_closed".to_string(),
                message: "socket writer closed before AuthOk".to_string(),
            }));
            return;
        }

        if reply.send(Ok(())).is_ok() {
            self.empty_since = None;
            if let Some(old) = self.devices.remove(&device_pk) {
                old.writer.kick();
            }
            self.version.state_revision = next_state_rev;
            self.devices.insert(
                device_pk,
                ConnectedDevice {
                    conn_id,
                    info,
                    writer,
                },
            );
            self.broadcast_presence_except(Some(device_pk));
        }
    }

    fn build_auth_ok_frame(&self, mut msg: WireMessage) -> Option<Arc<Bytes>> {
        let frame = serialize_wire_arc(&msg)?;
        if frame.len() <= MAX_FRAME_BYTES {
            return Some(frame);
        }

        let dropped_state = if let WireMessage::AuthOk { latest_state, .. } = &mut msg {
            latest_state.take().is_some()
        } else {
            false
        };
        if dropped_state {
            tracing::warn!(
                room = %self.room_id,
                bytes = frame.len(),
                limit = MAX_FRAME_BYTES,
                "AuthOk exceeded MAX_FRAME_BYTES; omitting latest_state"
            );
            let trimmed = serialize_wire_arc(&msg)?;
            if trimmed.len() <= MAX_FRAME_BYTES {
                return Some(trimmed);
            }
        }
        let dropped_manifest = if let WireMessage::AuthOk { manifest_blob, .. } = &mut msg {
            manifest_blob.take().is_some()
        } else {
            false
        };
        if dropped_manifest {
            tracing::warn!(
                room = %self.room_id,
                limit = MAX_FRAME_BYTES,
                "AuthOk still exceeded MAX_FRAME_BYTES without latest_state; omitting manifest_blob"
            );
            let trimmed = serialize_wire_arc(&msg)?;
            if trimmed.len() <= MAX_FRAME_BYTES {
                return Some(trimmed);
            }
        }
        None
    }

    fn handle_leave(&mut self, device_pk: PubKey32, conn_id: u64) {
        let matches = self
            .devices
            .get(&device_pk)
            .is_some_and(|d| d.conn_id == conn_id);
        if !matches {
            return;
        }
        self.remove_device_and_handle_transfer(device_pk);
    }

    fn remove_device_and_handle_transfer(&mut self, device_pk: PubKey32) {
        if let Some(dev) = self.devices.remove(&device_pk) {
            dev.writer.kick();
        }
        self.version.state_revision = self.version.state_revision.saturating_add(1);

        if let Some(pt) = self.pending_transfer.clone() {
            if pt.target_pk == device_pk {
                self.pending_transfer = None;
                self.send_critical_to(
                    pt.initiator_pk,
                    &WireMessage::TransferAbort {
                        transfer_id: pt.transfer_id,
                        reason: "target_disconnected".to_string(),
                    },
                );
                if pt.stage == TransferStage::Freezing && pt.from_pk != pt.initiator_pk {
                    self.send_critical_to(
                        pt.from_pk,
                        &WireMessage::TransferAbort {
                            transfer_id: pt.transfer_id,
                            reason: "target_disconnected".to_string(),
                        },
                    );
                }
            } else if pt.from_pk == device_pk && pt.stage == TransferStage::Freezing {
                // Old player A disconnected during Freezing -> commit immediately with None.
                self.commit_pending_transfer(None);
            }
        }

        if self.devices.is_empty() {
            self.empty_since = Some(Instant::now());
        } else {
            self.broadcast_presence_except(None);
        }
    }

    fn handle_incoming_message(
        &mut self,
        sender_pk: PubKey32,
        frame_bytes: usize,
        msg: WireMessage,
    ) {
        match msg {
            WireMessage::DeviceStatusUpdate {
                is_sleeping,
                volume,
                muted,
                device_name,
            } => {
                if let Some(dev) = self.devices.get_mut(&sender_pk) {
                    dev.info.is_sleeping = is_sleeping;
                    dev.info.volume = volume.clamp(0.0, 1.0);
                    dev.info.muted = muted;
                    let trimmed = device_name.trim();
                    if !trimmed.is_empty() && trimmed.len() <= 128 {
                        dev.info.device_name = trimmed.to_string();
                    }
                    self.version.state_revision = self.version.state_revision.saturating_add(1);
                    self.broadcast_presence_except(None);
                }
            }
            WireMessage::DeviceSleep { device_pk } => {
                if device_pk == sender_pk
                    && let Some(dev) = self.devices.get_mut(&sender_pk)
                {
                    dev.info.is_sleeping = true;
                    self.version.state_revision = self.version.state_revision.saturating_add(1);
                    self.broadcast_presence_except(None);
                }
            }
            WireMessage::TransferBegin {
                target_device_pk,
                expected_playback_epoch,
                proof,
            } => {
                self.handle_transfer_begin(
                    sender_pk,
                    target_device_pk,
                    expected_playback_epoch,
                    proof,
                );
            }
            WireMessage::TransferReady {
                transfer_id,
                target_device_pk,
            } => {
                self.handle_transfer_ready(sender_pk, transfer_id, target_device_pk);
            }
            WireMessage::TransferPrepareError {
                transfer_id,
                reason,
            } => {
                self.handle_transfer_prepare_error(sender_pk, transfer_id, reason);
            }
            WireMessage::YieldAck {
                transfer_id,
                exact_pos_ms,
            } => {
                self.handle_yield_ack(sender_pk, transfer_id, exact_pos_ms);
            }
            WireMessage::RecoveryClaim {
                last_epoch,
                is_playing,
                last_user_action_ms,
                device_pk,
                cert,
                sig,
            } => {
                self.handle_recovery_claim(
                    sender_pk,
                    RecoveryClaimData {
                        last_epoch,
                        is_playing,
                        last_user_action_ms,
                        device_pk,
                        cert,
                        sig,
                    },
                );
            }
            WireMessage::RecoveryYieldBroadcast {
                new_playback_epoch,
                proof,
            } => {
                self.handle_recovery_yield_broadcast(sender_pk, new_playback_epoch, proof);
            }
            WireMessage::RevokeDeviceMsg {
                revoke,
                wrapped_keys,
                manifest_blob,
            } => {
                self.handle_revoke_device(sender_pk, revoke, wrapped_keys, manifest_blob);
            }
            WireMessage::SyncManifest {
                manifest_seq,
                manifest_blob,
                wrapped_keys,
                wrapped_keys_sig,
                register_device,
            } => {
                self.handle_sync_manifest(
                    sender_pk,
                    manifest_seq,
                    manifest_blob,
                    wrapped_keys,
                    wrapped_keys_sig,
                    register_device,
                );
            }
            WireMessage::StateRealtime(env) => {
                if env.sender_device_pk != sender_pk || env.room_id != self.room_id {
                    tracing::warn!(
                        room = %self.room_id,
                        sender = %sender_pk,
                        env_sender = %env.sender_device_pk,
                        env_room = %env.room_id,
                        "kicking device that sent spoofed StateRealtime E2eEnvelope"
                    );
                    self.remove_device_and_handle_transfer(sender_pk);
                    return;
                }
                if !self
                    .realtime_rate_limiter
                    .try_consume(frame_bytes as f64, std::time::Instant::now())
                {
                    tracing::debug!(room = %self.room_id, "room rate limit dropped StateRealtime");
                    return;
                }
                let frame_opt = if env.msg_kind == E2eMsgKind::StateSnapshot {
                    if let Ok(env_bytes) = serde_json::to_vec(&env) {
                        let frame = wrap_state_realtime_frame(&env_bytes);
                        if env_bytes.len() <= MAX_STORED_STATE_BYTES {
                            self.latest_state = Some(Arc::new(Bytes::from(env_bytes)));
                        }
                        frame
                    } else {
                        serialize_wire_arc(&WireMessage::StateRealtime(env))
                    }
                } else {
                    serialize_wire_arc(&WireMessage::StateRealtime(env))
                };
                self.version.state_revision = self.version.state_revision.saturating_add(1);
                if let Some(frame) = frame_opt {
                    for (pk, dev) in &self.devices {
                        if *pk != sender_pk {
                            dev.writer.send_realtime(Arc::clone(&frame));
                        }
                    }
                }
            }
            WireMessage::CommandCritical(env) => {
                if env.sender_device_pk != sender_pk || env.room_id != self.room_id {
                    tracing::warn!(
                        room = %self.room_id,
                        sender = %sender_pk,
                        env_sender = %env.sender_device_pk,
                        env_room = %env.room_id,
                        "kicking device that sent spoofed CommandCritical E2eEnvelope"
                    );
                    self.remove_device_and_handle_transfer(sender_pk);
                    return;
                }
                if !self
                    .critical_rate_limiter
                    .try_consume(frame_bytes as f64, std::time::Instant::now())
                {
                    tracing::debug!(room = %self.room_id, "room rate limit dropped CommandCritical");
                    return;
                }
                if let Some(frame) = serialize_wire_arc(&WireMessage::CommandCritical(env)) {
                    let peers: Vec<SocketWriterHandle> = self
                        .devices
                        .iter()
                        .filter(|(pk, _)| **pk != sender_pk)
                        .map(|(_, d)| d.writer.clone())
                        .collect();
                    for writer in peers {
                        writer.send_critical(Arc::clone(&frame));
                    }
                }
            }
            WireMessage::BulkTransfer(env) => {
                if env.sender_device_pk != sender_pk || env.room_id != self.room_id {
                    tracing::warn!(
                        room = %self.room_id,
                        sender = %sender_pk,
                        env_sender = %env.sender_device_pk,
                        env_room = %env.room_id,
                        "kicking device that sent spoofed BulkTransfer E2eEnvelope"
                    );
                    self.remove_device_and_handle_transfer(sender_pk);
                    return;
                }
                if !self
                    .bulk_rate_limiter
                    .try_consume(frame_bytes as f64, std::time::Instant::now())
                {
                    tracing::debug!(room = %self.room_id, "room rate limit dropped BulkTransfer");
                    return;
                }
                if let Some(frame) = serialize_wire_arc(&WireMessage::BulkTransfer(env)) {
                    let Some(tracked) = TrackedBulkFrame::try_allocate(
                        frame,
                        &self.global_bulk_sem,
                        &self.bulk_room_bytes,
                        self.config.room_bulk_mem_bytes,
                    ) else {
                        tracing::warn!(
                            room = %self.room_id,
                            "bulk memory budget exhausted; dropping bulk frame without stalling critical/realtime"
                        );
                        return;
                    };
                    for (pk, dev) in &self.devices {
                        if *pk != sender_pk {
                            let _ = dev.writer.send_bulk(tracked.clone());
                        }
                    }
                }
            }
            // Server-to-client or pre-auth messages ignored post-auth
            WireMessage::AuthChallenge { .. }
            | WireMessage::AuthResponse { .. }
            | WireMessage::AuthOk { .. }
            | WireMessage::AuthError { .. }
            | WireMessage::RoomPresence { .. }
            | WireMessage::Ping { .. }
            | WireMessage::Pong { .. }
            | WireMessage::TransferPrepare { .. }
            | WireMessage::FreezeAndYield { .. }
            | WireMessage::TransferAbort { .. }
            | WireMessage::TransferCommit { .. }
            | WireMessage::PauseAndYield { .. }
            | WireMessage::RecoveryWon { .. } => {}
        }
    }

    fn handle_transfer_begin(
        &mut self,
        sender_pk: PubKey32,
        target_device_pk: PubKey32,
        expected_playback_epoch: u64,
        proof: TransferProof,
    ) {
        if self.recovery_window.is_some() {
            self.send_critical_to(
                sender_pk,
                &WireMessage::TransferAbort {
                    transfer_id: 0,
                    reason: "recovery_in_progress".to_string(),
                },
            );
            return;
        }

        if self.pending_transfer.is_some() {
            self.send_critical_to(
                sender_pk,
                &WireMessage::TransferAbort {
                    transfer_id: 0,
                    reason: "transfer_in_progress".to_string(),
                },
            );
            return;
        }

        if expected_playback_epoch != self.version.playback_epoch.saturating_add(1) {
            self.send_critical_to(
                sender_pk,
                &WireMessage::TransferAbort {
                    transfer_id: 0,
                    reason: "epoch_mismatch".to_string(),
                },
            );
            return;
        }

        if self.revoked_pks.contains(&target_device_pk)
            || self.revoked_pks.contains(&proof.signer_device_pk)
            || !self.devices.contains_key(&target_device_pk)
        {
            self.send_critical_to(
                sender_pk,
                &WireMessage::TransferAbort {
                    transfer_id: 0,
                    reason: "target_unavailable".to_string(),
                },
            );
            return;
        }

        if proof.target_device_pk != target_device_pk
            || proof.expected_playback_epoch != expected_playback_epoch
            || proof
                .verify(
                    self.room_id,
                    self.version.playback_epoch,
                    &self.revoked_pks,
                )
                .is_err()
        {
            self.send_critical_to(
                sender_pk,
                &WireMessage::TransferAbort {
                    transfer_id: 0,
                    reason: "invalid_transfer_proof".to_string(),
                },
            );
            return;
        }

        let transfer_id = self.next_transfer_id;
        self.next_transfer_id = self.next_transfer_id.saturating_add(1);

        match self.active_device_pk {
            None => {
                self.version.playback_epoch = expected_playback_epoch;
                self.version.state_revision = self.version.state_revision.saturating_add(1);
                self.active_device_pk = Some(target_device_pk);
                self.send_critical_to(
                    target_device_pk,
                    &WireMessage::TransferCommit {
                        transfer_id,
                        new_active_device_pk: target_device_pk,
                        new_playback_epoch: expected_playback_epoch,
                        start_pos_ms: None,
                    },
                );
                self.broadcast_presence_except(None);
            }
            Some(from_pk) if from_pk == target_device_pk => {
                self.version.playback_epoch = expected_playback_epoch;
                self.version.state_revision = self.version.state_revision.saturating_add(1);
                self.active_device_pk = Some(target_device_pk);
                self.send_critical_to(
                    target_device_pk,
                    &WireMessage::TransferCommit {
                        transfer_id,
                        new_active_device_pk: target_device_pk,
                        new_playback_epoch: expected_playback_epoch,
                        start_pos_ms: None,
                    },
                );
                self.broadcast_presence_except(None);
            }
            Some(from_pk) => {
                self.pending_transfer = Some(PendingTransfer {
                    transfer_id,
                    initiator_pk: sender_pk,
                    from_pk,
                    target_pk: target_device_pk,
                    expected_epoch: expected_playback_epoch,
                    proof: proof.clone(),
                    stage: TransferStage::Preparing,
                    deadline: Instant::now() + TRANSFER_PREPARE_TIMEOUT,
                });

                self.send_critical_to(
                    target_device_pk,
                    &WireMessage::TransferPrepare {
                        transfer_id,
                        target_device_pk,
                        expected_playback_epoch,
                        proof,
                        state_snapshot: self.latest_state.as_ref().map(|b| (**b).clone()),
                    },
                );
            }
        }
    }

    fn handle_transfer_ready(
        &mut self,
        sender_pk: PubKey32,
        transfer_id: u64,
        target_device_pk: PubKey32,
    ) {
        let Some(mut pt) = self.pending_transfer.clone() else {
            return;
        };
        if pt.stage != TransferStage::Preparing
            || pt.transfer_id != transfer_id
            || pt.target_pk != sender_pk
            || pt.target_pk != target_device_pk
        {
            return;
        }

        if !self.devices.contains_key(&pt.from_pk) {
            // Old player A is offline — skip 2s wait and commit immediately with None.
            self.commit_pending_transfer(None);
            return;
        }

        pt.stage = TransferStage::Freezing;
        pt.deadline = Instant::now() + TRANSFER_FREEZE_TIMEOUT;
        let from_pk = pt.from_pk;
        let expected_epoch = pt.expected_epoch;
        let proof = pt.proof.clone();
        self.pending_transfer = Some(pt);

        self.send_critical_to(
            from_pk,
            &WireMessage::FreezeAndYield {
                transfer_id,
                from_device_pk: from_pk,
                expected_playback_epoch: expected_epoch,
                proof,
            },
        );
    }

    fn handle_transfer_prepare_error(
        &mut self,
        sender_pk: PubKey32,
        transfer_id: u64,
        reason: String,
    ) {
        let Some(pt) = self.pending_transfer.clone() else {
            return;
        };
        if pt.stage != TransferStage::Preparing
            || pt.transfer_id != transfer_id
            || pt.target_pk != sender_pk
        {
            return;
        }
        self.pending_transfer = None;
        self.send_critical_to(
            pt.initiator_pk,
            &WireMessage::TransferAbort {
                transfer_id,
                reason,
            },
        );
    }

    fn handle_yield_ack(&mut self, sender_pk: PubKey32, transfer_id: u64, exact_pos_ms: u64) {
        let Some(pt) = &self.pending_transfer else {
            return;
        };
        if pt.stage != TransferStage::Freezing
            || pt.transfer_id != transfer_id
            || pt.from_pk != sender_pk
        {
            return;
        }
        self.commit_pending_transfer(Some(exact_pos_ms));
    }

    fn commit_pending_transfer(&mut self, start_pos_ms: Option<u64>) {
        let Some(pt) = self.pending_transfer.take() else {
            return;
        };
        self.version.playback_epoch = pt.expected_epoch;
        self.version.state_revision = self.version.state_revision.saturating_add(1);
        self.active_device_pk = Some(pt.target_pk);

        self.send_critical_to(
            pt.target_pk,
            &WireMessage::TransferCommit {
                transfer_id: pt.transfer_id,
                new_active_device_pk: pt.target_pk,
                new_playback_epoch: pt.expected_epoch,
                start_pos_ms,
            },
        );
        self.broadcast_presence_except(None);
    }

    fn handle_recovery_claim(&mut self, sender_pk: PubKey32, claim: RecoveryClaimData) {
        if claim.device_pk != sender_pk || self.revoked_pks.contains(&sender_pk) {
            return;
        }
        if claim.last_epoch >= u64::MAX - 1
            || claim.last_epoch > self.version.playback_epoch.saturating_add(MAX_RECOVERY_EPOCH_JUMP)
        {
            tracing::warn!(
                room = %self.room_id,
                sender = %sender_pk,
                last_epoch = claim.last_epoch,
                current_epoch = self.version.playback_epoch,
                "rejected RecoveryClaim with out-of-bounds last_epoch"
            );
            return;
        }
        if claim.cert.room_id != self.room_id
            || claim.cert.device_pk != sender_pk
            || claim.cert.verify().is_err()
        {
            return;
        }
        if verify_recovery_claim(
            self.room_id,
            claim.device_pk,
            self.server_generation,
            claim.last_epoch,
            claim.last_user_action_ms,
            claim.is_playing,
            &claim.sig,
        )
        .is_err()
        {
            return;
        }

        if let Some(rw) = &mut self.recovery_window {
            if rw.yield_wait.is_some() {
                return;
            }
            if let Some(existing) = rw
                .claims
                .iter_mut()
                .find(|c| c.claim.device_pk == claim.device_pk)
            {
                existing.claim = claim;
            } else {
                rw.claims.push(StoredRecoveryClaim { claim });
            }
        } else if self.active_device_pk.is_none() {
            self.recovery_window = Some(RecoveryWindow {
                deadline: Instant::now() + RECOVERY_COLLECTION_WINDOW,
                claims: vec![StoredRecoveryClaim { claim }],
                yield_wait: None,
            });
        }
    }

    fn finalize_recovery_window(&mut self) {
        let Some(mut rw) = self.recovery_window.take() else {
            return;
        };
        if rw.claims.is_empty() {
            return;
        }
        self.promote_next_recovery_winner(&mut rw);
        if rw.yield_wait.is_some() {
            self.recovery_window = Some(rw);
        }
    }

    fn fallback_recovery_winner(&mut self, failed_winner_pk: PubKey32) {
        let Some(mut rw) = self.recovery_window.take() else {
            return;
        };
        rw.claims.retain(|c| c.claim.device_pk != failed_winner_pk);
        rw.yield_wait = None;
        if rw.claims.is_empty() {
            self.active_device_pk = None;
            self.version.state_revision = self.version.state_revision.saturating_add(1);
            self.broadcast_presence_except(None);
            return;
        }
        self.promote_next_recovery_winner(&mut rw);
        if rw.yield_wait.is_some() {
            self.recovery_window = Some(rw);
        }
    }

    fn promote_next_recovery_winner(&mut self, rw: &mut RecoveryWindow) {
        let winner_opt = rw
            .claims
            .iter()
            .filter(|c| {
                self.devices.contains_key(&c.claim.device_pk)
                    && !self.revoked_pks.contains(&c.claim.device_pk)
            })
            .max_by_key(|c| {
                (
                    c.claim.is_playing,
                    c.claim.last_user_action_ms,
                    c.claim.last_epoch,
                    c.claim.device_pk.0,
                )
            })
            .cloned();

        let Some(winner) = winner_opt else {
            if self.active_device_pk.take().is_some() {
                self.version.state_revision = self.version.state_revision.saturating_add(1);
                self.broadcast_presence_except(None);
            }
            return;
        };

        let max_claimed_epoch = rw
            .claims
            .iter()
            .map(|c| c.claim.last_epoch)
            .max()
            .unwrap_or(0);
        let Some(new_playback_epoch) = max_claimed_epoch
            .max(self.version.playback_epoch)
            .checked_add(1)
        else {
            tracing::error!(
                room = %self.room_id,
                current_epoch = self.version.playback_epoch,
                "playback_epoch exhausted u64::MAX during recovery; clearing active device"
            );
            if self.active_device_pk.take().is_some() {
                self.version.state_revision = self.version.state_revision.saturating_add(1);
                self.broadcast_presence_except(None);
            }
            return;
        };
        self.version.playback_epoch = new_playback_epoch;
        self.version.state_revision = self.version.state_revision.saturating_add(1);
        self.active_device_pk = Some(winner.claim.device_pk);

        let mut losers: Vec<PubKey32> = rw
            .claims
            .iter()
            .map(|c| c.claim.device_pk)
            .chain(self.devices.keys().copied())
            .filter(|pk| *pk != winner.claim.device_pk && !self.revoked_pks.contains(pk))
            .collect();
        losers.sort();
        losers.dedup();

        self.send_critical_to(
            winner.claim.device_pk,
            &WireMessage::RecoveryWon {
                new_playback_epoch,
                losing_device_pks: losers.clone(),
            },
        );
        self.send_critical_to(
            winner.claim.device_pk,
            &WireMessage::TransferCommit {
                transfer_id: 0,
                new_active_device_pk: winner.claim.device_pk,
                new_playback_epoch,
                start_pos_ms: None,
            },
        );
        self.broadcast_presence_except(None);

        rw.yield_wait = Some(RecoveryYieldWait {
            winner_pk: winner.claim.device_pk,
            new_playback_epoch,
            losers,
            deadline: Instant::now() + RECOVERY_YIELD_WAIT_TIMEOUT,
        });
    }

    fn handle_recovery_yield_broadcast(
        &mut self,
        sender_pk: PubKey32,
        new_playback_epoch: u64,
        proof: TransferProof,
    ) {
        let Some(rw) = &self.recovery_window else {
            return;
        };
        let Some(yw) = &rw.yield_wait else {
            return;
        };
        if sender_pk != yw.winner_pk || new_playback_epoch != yw.new_playback_epoch {
            return;
        }
        if proof.signer_device_pk != sender_pk
            || proof.target_device_pk != sender_pk
            || !proof.is_recovery
            || proof.expected_playback_epoch != new_playback_epoch
            || proof
                .verify(self.room_id, new_playback_epoch, &self.revoked_pks)
                .is_err()
        {
            return;
        }

        let mut recipients = yw.losers.clone();
        for pk in self.devices.keys() {
            if *pk != sender_pk && !recipients.contains(pk) {
                recipients.push(*pk);
            }
        }
        let winner_pk = yw.winner_pk;
        self.recovery_window = None;

        for loser_pk in recipients {
            if self.devices.contains_key(&loser_pk) {
                self.send_critical_to(
                    loser_pk,
                    &WireMessage::PauseAndYield {
                        from_device_pk: loser_pk,
                        new_active_device_pk: winner_pk,
                        new_playback_epoch,
                        proof: proof.clone(),
                    },
                );
            }
        }
    }

    fn handle_revoke_device(
        &mut self,
        sender_pk: PubKey32,
        revoke: RevokeDevice,
        wrapped_keys: Vec<WrappedGroupKey>,
        manifest_blob: Bytes,
    ) {
        if revoke.room_id != self.room_id || revoke.verify(&wrapped_keys).is_err() {
            tracing::warn!(room = %self.room_id, sender = %sender_pk, "rejected invalid RevokeDeviceMsg");
            return;
        }

        let Ok(manifest) = serde_json::from_slice::<RoomManifest>(&manifest_blob) else {
            tracing::warn!(room = %self.room_id, "rejected RevokeDeviceMsg with invalid manifest JSON");
            return;
        };
        if manifest.room_id != self.room_id
            || manifest.verify().is_err()
            || !manifest.is_revoked(&revoke.target_device_pk)
        {
            tracing::warn!(room = %self.room_id, "rejected RevokeDeviceMsg with invalid manifest");
            return;
        }

        if manifest.manifest_seq < self.latest_manifest_seq {
            tracing::debug!(
                room = %self.room_id,
                sender = %sender_pk,
                manifest_seq = manifest.manifest_seq,
                latest = self.latest_manifest_seq,
                "ignoring stale RevokeDeviceMsg"
            );
            return;
        }

        let mut newly_revoked = self.revoked_pks.insert(revoke.target_device_pk);
        for pk in &manifest.revoked_pks {
            newly_revoked |= self.revoked_pks.insert(*pk);
        }

        if manifest.manifest_seq > self.latest_manifest_seq {
            self.latest_manifest_seq = manifest.manifest_seq;
            self.manifest_blob = Some(Arc::new(manifest_blob.clone()));
            self.store_pending_wrapped_keys(&wrapped_keys);
        } else if !newly_revoked {
            tracing::debug!(
                room = %self.room_id,
                sender = %sender_pk,
                manifest_seq = manifest.manifest_seq,
                "ignoring replayed RevokeDeviceMsg at equal manifest_seq"
            );
            return;
        }

        let kicked_pks = self.kick_revoked_connected_devices();

        self.pending_wrapped_keys
            .retain(|pk, _| !self.revoked_pks.contains(pk));

        let msg = WireMessage::RevokeDeviceMsg {
            revoke,
            wrapped_keys,
            manifest_blob,
        };
        if let Some(frame) = serialize_wire_arc(&msg) {
            let recipients: Vec<SocketWriterHandle> = self
                .devices
                .iter()
                .filter(|(pk, _)| **pk != sender_pk)
                .map(|(_, d)| d.writer.clone())
                .collect();
            for writer in recipients {
                writer.send_critical(Arc::clone(&frame));
            }
        }

        if !kicked_pks.is_empty() {
            self.version.state_revision = self.version.state_revision.saturating_add(1);
            self.broadcast_presence_except(None);
        }
    }

    fn handle_sync_manifest(
        &mut self,
        sender_pk: PubKey32,
        mut manifest_seq: u64,
        mut manifest_blob: Bytes,
        mut wrapped_keys: Vec<WrappedGroupKey>,
        mut wrapped_keys_sig: Option<Sig64>,
        mut register_device: Option<RegisterDevice>,
    ) {
        if verify_sync_wrapped_keys(
            self.room_id,
            manifest_seq,
            &wrapped_keys,
            wrapped_keys_sig.as_ref(),
        )
        .is_err()
        {
            tracing::warn!(
                room = %self.room_id,
                sender = %sender_pk,
                manifest_seq,
                "rejected SyncManifest with invalid or missing wrapped_keys_sig"
            );
            return;
        }

        if let Some(ref reg) = register_device
            && (reg.room_id != self.room_id
                || self.revoked_pks.contains(&reg.device_pk)
                || reg.verify().is_err())
        {
            return;
        }

        let mut kicked_any = false;
        if !manifest_blob.is_empty() {
            let Ok(manifest) = serde_json::from_slice::<RoomManifest>(&manifest_blob) else {
                return;
            };
            if manifest.room_id != self.room_id
                || manifest.verify().is_err()
                || manifest.manifest_seq != manifest_seq
            {
                return;
            }
            if manifest.manifest_seq > self.latest_manifest_seq {
                self.latest_manifest_seq = manifest.manifest_seq;
                self.manifest_blob = Some(Arc::new(manifest_blob.clone()));
                for pk in &manifest.revoked_pks {
                    self.revoked_pks.insert(*pk);
                }
                self.store_pending_wrapped_keys(&wrapped_keys);
                kicked_any = !self.kick_revoked_connected_devices().is_empty();
            } else if manifest.manifest_seq == self.latest_manifest_seq
                && self
                    .manifest_blob
                    .as_deref()
                    .is_some_and(|cur| cur.as_ref() != manifest_blob.as_ref())
            {
                // Equal-seq competing manifest (e.g., two peers joining a fresh room
                // simultaneously at seq=1). Keep the relay's stored manifest/wrapped_keys
                // intact, never store/rebroadcast old wrapped_keys, and forward the
                // verified manifest so peers converge via deterministic tie-breaking.
                for pk in &manifest.revoked_pks {
                    self.revoked_pks.insert(*pk);
                }
                kicked_any = !self.kick_revoked_connected_devices().is_empty();
                wrapped_keys = Vec::new();
                wrapped_keys_sig = None;
            } else if register_device.is_some() {
                // Do not overwrite or rebroadcast stale manifest/wrapped_keys;
                // forward only the verified RegisterDevice announcement.
                manifest_seq = 0;
                manifest_blob = Bytes::new();
                wrapped_keys = Vec::new();
                wrapped_keys_sig = None;
            } else {
                tracing::debug!(
                    room = %self.room_id,
                    sender = %sender_pk,
                    manifest_seq = manifest.manifest_seq,
                    latest = self.latest_manifest_seq,
                    "ignoring stale SyncManifest"
                );
                return;
            }
        } else if register_device.is_none() {
            return;
        }

        if let Some(ref reg) = register_device
            && self.revoked_pks.contains(&reg.device_pk)
        {
            register_device = None;
        }

        if kicked_any {
            self.version.state_revision = self.version.state_revision.saturating_add(1);
            self.broadcast_presence_except(None);
        }

        if manifest_blob.is_empty() && register_device.is_none() {
            return;
        }

        let msg = WireMessage::SyncManifest {
            manifest_seq,
            manifest_blob,
            wrapped_keys,
            wrapped_keys_sig,
            register_device,
        };
        if let Some(frame) = serialize_wire_arc(&msg) {
            let peers: Vec<SocketWriterHandle> = self
                .devices
                .iter()
                .filter(|(pk, _)| **pk != sender_pk)
                .map(|(_, d)| d.writer.clone())
                .collect();
            for writer in peers {
                writer.send_critical(Arc::clone(&frame));
            }
        }
    }

    fn store_pending_wrapped_keys(&mut self, wrapped_keys: &[WrappedGroupKey]) {
        for wk in wrapped_keys {
            if !self.revoked_pks.contains(&wk.recipient_device_pk)
                && (self.pending_wrapped_keys.contains_key(&wk.recipient_device_pk)
                    || self.pending_wrapped_keys.len() < MAX_PENDING_WRAPPED_KEYS)
            {
                self.pending_wrapped_keys
                    .insert(wk.recipient_device_pk, wk.clone());
            }
        }
        self.pending_wrapped_keys
            .retain(|pk, _| !self.revoked_pks.contains(pk));
    }

    fn kick_revoked_connected_devices(&mut self) -> Vec<PubKey32> {
        let to_kick: Vec<PubKey32> = self
            .devices
            .keys()
            .filter(|pk| self.revoked_pks.contains(pk))
            .copied()
            .collect();
        for pk in &to_kick {
            if let Some(dev) = self.devices.remove(pk) {
                dev.writer.kick();
            }
            if self.active_device_pk == Some(*pk) {
                self.active_device_pk = None;
            }
            if let Some(pt) = self.pending_transfer.clone()
                && (pt.target_pk == *pk || pt.from_pk == *pk)
            {
                self.pending_transfer = None;
                self.send_critical_to(
                    pt.initiator_pk,
                    &WireMessage::TransferAbort {
                        transfer_id: pt.transfer_id,
                        reason: "device_revoked".to_string(),
                    },
                );
            }
        }
        to_kick
    }

    fn device_infos(&self) -> Vec<RoomDeviceInfo> {
        let mut out: Vec<RoomDeviceInfo> = self.devices.values().map(|d| d.info.clone()).collect();
        out.sort_by_key(|d| d.device_pk);
        out
    }

    fn broadcast_presence_except(&self, skip: Option<PubKey32>) {
        let msg = WireMessage::RoomPresence {
            session_version: self.version,
            active_device_pk: self.active_device_pk,
            devices: self.device_infos(),
        };
        let Some(frame) = serialize_wire_arc(&msg) else {
            return;
        };
        let recipients: Vec<SocketWriterHandle> = self
            .devices
            .iter()
            .filter(|(pk, _)| Some(**pk) != skip)
            .map(|(_, d)| d.writer.clone())
            .collect();
        for writer in recipients {
            writer.send_critical(Arc::clone(&frame));
        }
    }

    fn send_critical_to(&self, target_pk: PubKey32, msg: &WireMessage) {
        let Some(dev) = self.devices.get(&target_pk) else {
            return;
        };
        if let Some(frame) = serialize_wire_arc(msg) {
            dev.writer.send_critical(frame);
        }
    }
}

pub fn serialize_wire_arc(msg: &WireMessage) -> Option<Arc<Bytes>> {
    serde_json::to_vec(msg)
        .ok()
        .map(|v| Arc::new(Bytes::from(v)))
}

fn wrap_state_realtime_frame(env_bytes: &[u8]) -> Option<Arc<Bytes>> {
    let rest = env_bytes.strip_prefix(b"{")?;
    const PREFIX: &[u8] = br#"{"msg":"state_realtime","#;
    if rest == b"}" {
        return Some(Arc::new(Bytes::from_static(br#"{"msg":"state_realtime"}"#)));
    }
    let mut out = Vec::with_capacity(PREFIX.len() + rest.len());
    out.extend_from_slice(PREFIX);
    out.extend_from_slice(rest);
    Some(Arc::new(Bytes::from(out)))
}

async fn wait_until_opt(deadline: Option<Instant>) {
    if let Some(d) = deadline {
        tokio::time::sleep_until(d).await;
    } else {
        std::future::pending::<()>().await;
    }
}
