use crate::connect::snapshot::{
    ConnectDeviceUi, ConnectUiSnapshot, PlaybackTarget, TrustedDeviceUi, format_key_fingerprint,
};
use crate::connect::transport::{
    AuthOkPayload, ConnectTransport, TransportConnectError, TransportConnectParams,
    TransportConnection, TransportEvent, TransportSession,
};
use crate::connect::ws_relay::{ReconnectBackoff, Spake2HostSession, WsRelayTransport};
use anyhow::Result;
use bytes::Bytes;
use chrono::Utc;
use noctune_cache::{
    CloudSyncConfig, ConnectConfig, ConnectRelayMode, ConnectSecretsBlob,
    OFFICIAL_UNAVAILABLE_ERROR_RU, StoredDeviceIdentity, derive_room_secret_from_sync,
    load_connect_config, load_or_init_connect_secrets, save_connect_config, save_connect_secrets,
};
use noctune_connect_proto::{
    BULK_COMPRESS_THRESHOLD_BYTES, BulkAssembler, ClockState, CompactTrackMeta, DeviceCapabilities,
    DeviceCert, DeviceIdentity, DeviceKind, DevicePresence, E2eEnvelope, E2ePayload, GroupKey,
    PairingBundle, PlaybackClock, PlaybackContext, PubKey32, QueueDelta, QueueManifest,
    QueueWindow, RegisterDevice, RemotePlaybackCmd, RepeatModeWire, ReplayGuard, RevokeDevice,
    RoomDeviceInfo, RoomIdentity, RoomManifest, SessionVersion, Sig64, TransferProof,
    TrustedDeviceEntry, WireMessage, WrappedGroupKey, YtGatewayInfo, decode_manifest_compressed,
    encode_connect_pairing_uri, encode_manifest_compressed, normalize_relay_ws_url,
    parse_connect_pairing_uri, split_into_bulk_chunks, unwrap_group_key, verify_sync_wrapped_keys,
    wrap_group_key_for_device,
};
use parking_lot::RwLock;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use uuid::Uuid;

const SEQ_CHECKPOINT_INTERVAL: u32 = 64;
const BULK_PAYLOAD_CAP_BYTES: usize = 30 * 1024;

/// Local playback metadata snapshot supplied by `PlayerCore` into [`ConnectEngine`].
#[derive(Debug, Clone)]
pub struct ConnectLocalState {
    pub is_playing: bool,
    pub is_buffering: bool,
    pub position_ms: u64,
    pub speed_pitch: f32,
    pub dj_enabled: bool,
    pub dj_mixing: bool,
    pub dj_next_item_id: Option<u64>,
    pub dj_mix_progress: f32,
    pub volume: f32,
    pub muted: bool,
    pub shuffle: bool,
    pub smart_shuffle: bool,
    pub repeat: RepeatModeWire,
    pub queue_rev: u64,
    pub active_item_id: Option<u64>,
    pub current_track: Option<CompactTrackMeta>,
    pub context: PlaybackContext,
    pub last_user_action_ms: i64,
    pub uncensor: Option<noctune_connect_proto::ConnectUncensorPolicy>,
}

impl Default for ConnectLocalState {
    fn default() -> Self {
        Self {
            is_playing: false,
            is_buffering: false,
            position_ms: 0,
            speed_pitch: 1.0,
            dj_enabled: false,
            dj_mixing: false,
            dj_next_item_id: None,
            dj_mix_progress: 0.0,
            volume: 1.0,
            muted: false,
            shuffle: false,
            smart_shuffle: false,
            repeat: RepeatModeWire::None,
            queue_rev: 0,
            active_item_id: None,
            current_track: None,
            context: PlaybackContext::None,
            last_user_action_ms: 0,
            uncensor: None,
        }
    }
}

impl ConnectLocalState {
    pub fn to_playback_clock(&self, now_server_ms: i64) -> PlaybackClock {
        let state = if self.is_buffering {
            ClockState::Buffering
        } else if self.dj_mixing
            && let Some(next_item_id) = self.dj_next_item_id
        {
            ClockState::DjTransition {
                next_item_id,
                progress: self.dj_mix_progress,
            }
        } else if self.is_playing {
            ClockState::Playing
        } else {
            ClockState::Paused
        };
        let rate = if matches!(state, ClockState::Paused | ClockState::Buffering) {
            0.0
        } else {
            self.speed_pitch
        };
        PlaybackClock::new(self.position_ms, now_server_ms, rate, state)
    }
}

/// Decoded E2E playback state snapshot from the currently active remote device.
#[derive(Debug, Clone)]
pub struct RemoteStateView {
    pub sender_device_id: String,
    pub session_epoch: u64,
    pub clock: PlaybackClock,
    pub queue_rev: u64,
    pub active_item_id: Option<u64>,
    pub current_track: Option<CompactTrackMeta>,
    pub context: PlaybackContext,
    pub shuffle: bool,
    pub smart_shuffle: bool,
    pub repeat: RepeatModeWire,
    pub dj_enabled: bool,
    pub volume: f32,
    pub muted: bool,
    pub speed_pitch: f32,
    pub uncensor: Option<noctune_connect_proto::ConnectUncensorPolicy>,
}

/// Outbound events emitted by [`ConnectEngine`] for consumption by `PlayerCore`.
#[derive(Debug, Clone)]
pub enum ConnectEngineEvent {
    SnapshotChanged(ConnectUiSnapshot),
    /// 2PC Step 2: Target device B must prepare audio pipeline without interrupting A.
    PrepareTransferPlayback {
        transfer_id: u64,
        expected_playback_epoch: u64,
        state: Option<RemoteStateView>,
    },
    /// 2PC Step 4: Active device A verified `TransferProof` and must immediately pause,
    /// switch to `Remote`, and reply via [`ConnectEngine::send_yield_ack`].
    FreezeAndYield {
        transfer_id: u64,
        expected_playback_epoch: u64,
        new_target_device_id: String,
        new_target_device_name: String,
    },
    /// Post-recovery or forced yield with a verified `TransferProof`.
    PauseAndYield {
        new_playback_epoch: u64,
        new_active_device_id: String,
        new_active_device_name: String,
        is_recovery: bool,
    },
    /// 2PC Step 5: Target device B is now the active player and should start playback.
    TransferCommitted {
        transfer_id: u64,
        new_playback_epoch: u64,
        start_pos_ms: Option<u64>,
        projected_pos_ms: Option<u64>,
    },
    /// Pending 2PC transfer aborted without interrupting existing playback.
    TransferAborted {
        transfer_id: u64,
        reason: String,
    },
    /// AP Soft Lease self-fence: local device reconnected and observed a higher epoch or
    /// another active device, so local playback must pause immediately.
    SelfFencePause {
        server_playback_epoch: u64,
        active_device_id: Option<String>,
        active_device_name: Option<String>,
    },
    RemoteStateUpdated(RemoteStateView),
    RemoteClockUpdated {
        clock: PlaybackClock,
        projected_pos_ms: u64,
    },
    RemoteQueueManifestReceived(QueueManifest),
    RemoteQueueWindowReceived(QueueWindow),
    RemoteQueueDeltaReceived(QueueDelta),
    RequestLocalQueueManifest {
        expected_rev: u64,
    },
    ExecuteRemoteCommand {
        sender_device_id: String,
        command: RemotePlaybackCmd,
    },
    DevicePresenceUpdated {
        device_id: String,
        presence: DevicePresence,
    },
    GroupKeyChanged {
        key_epoch: u32,
        group_key: [u8; 32],
    },
    Toast(String),
    Error(String),
}

struct EngineShared {
    snapshot: RwLock<ConnectUiSnapshot>,
    config: RwLock<ConnectConfig>,
    remote_clock: RwLock<Option<PlaybackClock>>,
    server_clock_offset_ms: AtomicI64,
    playback_epoch: AtomicU64,
    self_device_id: String,
    device_kind: DeviceKind,
    local_yt_gateway: RwLock<Option<YtGatewayInfo>>,
    latest_group_key: RwLock<Option<(u32, [u8; 32])>>,
    app_backgrounded: AtomicBool,
}

enum EngineCmd {
    UpdateConfig(ConnectConfig),
    SetEnabled(bool),
    SetRelayMode(ConnectRelayMode),
    SetPrivateRelayUrl(String),
    SetCoordinatorUrl(String),
    SetDeviceName(String),
    DeriveFromCloudSync(CloudSyncConfig),
    RefreshPairingQr,
    PairWithUri(String),
    CreateSpake2Code,
    CancelSpake2Code,
    JoinSpake2Code(String),
    RevokeDevice(String),
    TransferPlayback(String),
    ConfirmTransferReady(u64),
    AbortTransferPrepare { transfer_id: u64, reason: String },
    SendYieldAck { transfer_id: u64, exact_pos_ms: u64 },
    UpdateLocalState(Box<ConnectLocalState>),
    PublishClockSync(PlaybackClock),
    PublishQueueManifest {
        manifest: QueueManifest,
        window: Option<QueueWindow>,
    },
    PublishQueueWindow(QueueWindow),
    PublishQueueDelta(QueueDelta),
    RequestQueueManifest(u64),
    SendRemoteCommand(RemotePlaybackCmd),
    SetLocalYtGateway(Option<YtGatewayInfo>),
    AnnounceLocalPresence,
    SetBackgrounded {
        backgrounded: bool,
        is_local_playing: bool,
    },
    SleepAndShutdown(tokio::sync::oneshot::Sender<()>),
    Shutdown,
}

/// Explicit startup options for [`ConnectEngine::start_with_options`].
#[derive(Debug, Clone, Default)]
pub struct ConnectEngineOptions {
    pub config: ConnectConfig,
    pub secrets: ConnectSecretsBlob,
    pub coordinator_pk_override: Option<PubKey32>,
    pub persist_to_disk: bool,
    pub device_kind: Option<DeviceKind>,
}

enum InternalMsg {
    ConnectFinished {
        generation: u64,
        result: std::result::Result<TransportConnection, TransportConnectError>,
    },
    Spake2HostCreated {
        session_id: u64,
        result: Result<Spake2HostSession>,
    },
    Spake2HostCompleted {
        session_id: u64,
        result: Result<(TrustedDeviceEntry, RoomManifest)>,
    },
    Spake2JoinCompleted {
        result: Result<PairingBundle>,
    },
}

/// Clonable handle to the Noctune Connect v2 engine actor.
#[derive(Clone)]
pub struct ConnectEngine {
    cmd_tx: mpsc::UnboundedSender<EngineCmd>,
    shared: Arc<EngineShared>,
}

impl ConnectEngine {
    /// Start the production `ConnectEngine` backed by `WsRelayTransport`, `ConnectConfig`,
    /// and `ConnectSecretsBlob` (auto-deriving `room_secret` from `CloudSyncConfig` when configured).
    pub fn start() -> (Self, mpsc::UnboundedReceiver<ConnectEngineEvent>) {
        Self::start_with_device_kind(None)
    }

    /// Start the production `ConnectEngine` loading config/secrets from disk while overriding
    /// the local [`DeviceKind`] (for example `Some(DeviceKind::Speaker)`).
    pub fn start_with_device_kind(
        device_kind: Option<DeviceKind>,
    ) -> (Self, mpsc::UnboundedReceiver<ConnectEngineEvent>) {
        let mut config = load_connect_config();
        let mut secrets = match load_or_init_connect_secrets() {
            Ok(blob) => blob,
            Err(err) => {
                tracing::error!(error = %err, "Failed loading ConnectSecretsBlob; using ephemeral identity");
                ConnectSecretsBlob::new_fresh().unwrap_or_default()
            }
        };

        if let Some(id) = secrets.device_id()
            && config.device_id != id
        {
            config.device_id = id;
            let _ = save_connect_config(&config);
        }

        if secrets.room_secret().is_none() {
            let sync = CloudSyncConfig::load();
            if let Some(derived) = derive_room_secret_from_sync(&sync) {
                secrets.set_room_secret(&derived);
                let _ = save_connect_secrets(&secrets);
            }
        }

        let ws_transport = Arc::new(WsRelayTransport::new(config.clone()));
        Self::start_with_transport_internal(
            config,
            secrets,
            ws_transport,
            true,
            device_kind.unwrap_or_else(current_device_kind),
        )
    }

    /// Start a `ConnectEngine` with an explicit transport and storage mode (used in tests
    /// or alternative future transports such as `LanDirectTransport`).
    pub fn start_with_transport(
        config: ConnectConfig,
        secrets: ConnectSecretsBlob,
        transport: Arc<dyn ConnectTransport>,
        persist_to_disk: bool,
    ) -> (Self, mpsc::UnboundedReceiver<ConnectEngineEvent>) {
        Self::start_with_transport_internal(
            config,
            secrets,
            transport,
            persist_to_disk,
            current_device_kind(),
        )
    }

    /// Start a `ConnectEngine` backed by [`WsRelayTransport`] with explicit initial config/secrets
    /// and optional coordinator PK override (ideal for live relay E2E integration tests).
    pub fn start_with_ws_config(
        config: ConnectConfig,
        secrets: ConnectSecretsBlob,
        coordinator_pk_override: Option<PubKey32>,
        persist_to_disk: bool,
    ) -> (Self, mpsc::UnboundedReceiver<ConnectEngineEvent>) {
        Self::start_with_options(ConnectEngineOptions {
            config,
            secrets,
            coordinator_pk_override,
            persist_to_disk,
            device_kind: None,
        })
    }

    /// Start a `ConnectEngine` backed by [`WsRelayTransport`] with explicit [`ConnectEngineOptions`].
    pub fn start_with_options(
        opts: ConnectEngineOptions,
    ) -> (Self, mpsc::UnboundedReceiver<ConnectEngineEvent>) {
        crate::init_tls_crypto_provider();
        let ws = Arc::new(
            WsRelayTransport::new(opts.config.clone())
                .with_coordinator_pk_override(opts.coordinator_pk_override)
                .with_persist_tofu_to_disk(opts.persist_to_disk),
        );
        Self::start_with_transport_internal(
            opts.config,
            opts.secrets,
            ws,
            opts.persist_to_disk,
            opts.device_kind.unwrap_or_else(current_device_kind),
        )
    }

    fn start_with_transport_internal(
        mut config: ConnectConfig,
        mut secrets: ConnectSecretsBlob,
        transport: Arc<dyn ConnectTransport>,
        persist_to_disk: bool,
        device_kind: DeviceKind,
    ) -> (Self, mpsc::UnboundedReceiver<ConnectEngineEvent>) {
        let mut device_identity_regenerated = false;
        let device_identity = match secrets.device_identity() {
            Ok(id) => id,
            Err(_) => match DeviceIdentity::generate() {
                Ok(id) => {
                    secrets.device_identity = StoredDeviceIdentity::from_device_identity(&id);
                    device_identity_regenerated = true;
                    id
                }
                Err(err) => {
                    let msg = format!("Failed generating DeviceIdentity: {err}");
                    tracing::error!(error = %err, "Failed generating DeviceIdentity");
                    return Self::start_degraded(config, msg);
                }
            },
        };

        config.device_id = device_identity.device_id.clone();

        let room = secrets
            .room_secret()
            .and_then(|s| RoomIdentity::from_secret(*s).ok());
        let mut dirty = device_identity_regenerated;
        if let Some(ref room_id_obj) = room {
            let now_ms = Utc::now().timestamp_millis();
            let cert_matches_identity = secrets
                .device_cert
                .as_ref()
                .is_some_and(|c| c.device_pk == device_identity.device_pk);
            if !cert_matches_identity
                && let Ok(cert) = room_id_obj.sign_device_cert(device_identity.device_pk, now_ms)
            {
                secrets.device_cert = Some(cert);
                dirty = true;
            }
            if secrets.group_keys.is_empty()
                && let Ok(gk) = room_id_obj.initial_group_key()
            {
                secrets.upsert_group_key(gk.key_epoch, &gk.key);
                dirty = true;
            }
            if secrets.room_manifest.is_none()
                && let Some(cert) = secrets.device_cert.clone()
                && let Ok(manifest) = RoomManifest::new_signed(
                    room_id_obj,
                    vec![TrustedDeviceEntry {
                        device_pk: device_identity.device_pk,
                        device_name: config.device_name.clone(),
                        device_kind,
                        cert,
                        added_at_ms: now_ms,
                    }],
                    now_ms,
                )
            {
                secrets.room_manifest = Some(manifest);
                dirty = true;
            }
        }
        if dirty && persist_to_disk {
            let _ = save_connect_secrets(&secrets);
        }

        let init_status = if config.enabled {
            "Подключение..."
        } else {
            "Выключено"
        };
        let empty_gateways: HashMap<PubKey32, YtGatewayInfo> = HashMap::new();
        let initial_snapshot = build_snapshot(&SnapshotBuildCtx {
            config: &config,
            self_device_id: &device_identity.device_id,
            room: room.as_ref(),
            manifest: secrets.room_manifest.as_ref(),
            connected: false,
            status_text: init_status,
            active_device_pk: None,
            online_devices: &[],
            local_yt_gateway: None,
            peer_yt_gateways: &empty_gateways,
            pairing_qr_uri: None,
            spake2_code: None,
            spake2_expires_at_ms: None,
            last_error: None,
            local_state: None,
        });

        let initial_group_key = secrets.latest_group_key().map(|(e, k)| (e, *k));
        let shared = Arc::new(EngineShared {
            snapshot: RwLock::new(initial_snapshot),
            config: RwLock::new(config.clone()),
            remote_clock: RwLock::new(None),
            server_clock_offset_ms: AtomicI64::new(0),
            playback_epoch: AtomicU64::new(0),
            self_device_id: device_identity.device_id.clone(),
            device_kind,
            local_yt_gateway: RwLock::new(None),
            latest_group_key: RwLock::new(initial_group_key),
            app_backgrounded: AtomicBool::new(false),
        });

        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (event_tx, event_rx) = mpsc::unbounded_channel();

        let actor = ConnectActor::new(ActorInit {
            config,
            secrets,
            device_identity,
            device_kind,
            room,
            transport,
            persist_to_disk,
            shared: Arc::clone(&shared),
            cmd_rx,
            event_tx,
        });

        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(actor.run());
        } else {
            tracing::warn!("ConnectEngine started outside a Tokio runtime; actor disabled");
        }

        (Self { cmd_tx, shared }, event_rx)
    }

    fn start_degraded(
        config: ConnectConfig,
        error: String,
    ) -> (Self, mpsc::UnboundedReceiver<ConnectEngineEvent>) {
        let (cmd_tx, _cmd_rx) = mpsc::unbounded_channel();
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let snapshot = ConnectUiSnapshot {
            status_text: "Ошибка инициализации криптографии".to_string(),
            last_error: Some(error.clone()),
            ..ConnectUiSnapshot::default()
        };
        let _ = event_tx.send(ConnectEngineEvent::Error(error));
        let shared = Arc::new(EngineShared {
            snapshot: RwLock::new(snapshot),
            config: RwLock::new(config),
            remote_clock: RwLock::new(None),
            server_clock_offset_ms: AtomicI64::new(0),
            playback_epoch: AtomicU64::new(0),
            self_device_id: String::new(),
            device_kind: current_device_kind(),
            local_yt_gateway: RwLock::new(None),
            latest_group_key: RwLock::new(None),
            app_backgrounded: AtomicBool::new(false),
        });
        (Self { cmd_tx, shared }, event_rx)
    }

    pub fn snapshot(&self) -> ConnectUiSnapshot {
        self.shared.snapshot.read().clone()
    }

    pub fn config(&self) -> ConnectConfig {
        self.shared.config.read().clone()
    }

    pub fn playback_target(&self) -> PlaybackTarget {
        self.shared.snapshot.read().target.clone()
    }

    #[cfg(test)]
    pub(crate) fn set_test_playback_target(&self, target: PlaybackTarget) {
        self.shared.snapshot.write().target = target;
    }

    pub fn is_connected(&self) -> bool {
        self.shared.snapshot.read().connected
    }

    pub fn is_enabled(&self) -> bool {
        self.shared.config.read().enabled
    }

    pub fn self_device_id(&self) -> &str {
        &self.shared.self_device_id
    }

    pub fn playback_epoch(&self) -> u64 {
        self.shared.playback_epoch.load(Ordering::Acquire)
    }

    pub fn server_clock_offset_ms(&self) -> i64 {
        self.shared.server_clock_offset_ms.load(Ordering::Acquire)
    }

    pub fn now_server_ms(&self) -> i64 {
        Utc::now()
            .timestamp_millis()
            .saturating_add(self.server_clock_offset_ms())
    }

    pub fn remote_clock(&self) -> Option<PlaybackClock> {
        self.shared.remote_clock.read().clone()
    }

    /// Optimistically update the cached remote playback clock immediately after dispatching a
    /// remote transport command so `PlayerCore::tick()` doesn't snap the controller UI back to
    /// the stale pre-command clock while the speaker's authoritative `StateSnapshot` is in flight.
    pub fn optimistically_update_remote_clock(
        &self,
        f: impl FnOnce(Option<&PlaybackClock>, i64) -> PlaybackClock,
    ) {
        let now_ms = self.now_server_ms();
        let mut slot = self.shared.remote_clock.write();
        let next = f(slot.as_ref(), now_ms);
        *slot = Some(next);
    }

    pub fn project_remote_pos_ms(&self) -> Option<u64> {
        let clock = self.shared.remote_clock.read().clone()?;
        Some(clock.project_pos_ms(self.now_server_ms()))
    }

    pub fn update_config(&self, config: ConnectConfig) {
        let _ = self.cmd_tx.send(EngineCmd::UpdateConfig(config));
    }

    pub fn set_enabled(&self, enabled: bool) {
        let _ = self.cmd_tx.send(EngineCmd::SetEnabled(enabled));
    }

    pub fn set_relay_mode(&self, mode: ConnectRelayMode) {
        let _ = self.cmd_tx.send(EngineCmd::SetRelayMode(mode));
    }

    pub fn set_private_relay_url(&self, url: String) {
        let _ = self.cmd_tx.send(EngineCmd::SetPrivateRelayUrl(url));
    }

    pub fn set_coordinator_url(&self, url: String) {
        let _ = self.cmd_tx.send(EngineCmd::SetCoordinatorUrl(url));
    }

    pub fn set_device_name(&self, name: String) {
        let _ = self.cmd_tx.send(EngineCmd::SetDeviceName(name));
    }

    pub fn derive_room_from_cloud_sync(&self, sync: CloudSyncConfig) {
        let _ = self.cmd_tx.send(EngineCmd::DeriveFromCloudSync(sync));
    }

    pub fn refresh_pairing_qr(&self) {
        let _ = self.cmd_tx.send(EngineCmd::RefreshPairingQr);
    }

    pub fn pair_with_uri(&self, uri: String) {
        let _ = self.cmd_tx.send(EngineCmd::PairWithUri(uri));
    }

    pub fn create_spake2_code(&self) {
        let _ = self.cmd_tx.send(EngineCmd::CreateSpake2Code);
    }

    pub fn cancel_spake2_code(&self) {
        let _ = self.cmd_tx.send(EngineCmd::CancelSpake2Code);
    }

    pub fn join_spake2_code(&self, code: String) {
        let _ = self.cmd_tx.send(EngineCmd::JoinSpake2Code(code));
    }

    pub fn revoke_device(&self, target_device_id: String) {
        let _ = self.cmd_tx.send(EngineCmd::RevokeDevice(target_device_id));
    }

    /// Initiate 5-step 2PC playback transfer to `target_device_id` (supports both pull to self
    /// and 3rd-device `C -> A -> B` handoff).
    pub fn transfer_playback(&self, target_device_id: String) {
        let _ = self.cmd_tx.send(EngineCmd::TransferPlayback(target_device_id));
    }

    /// Pull active playback onto this device.
    pub fn listen_here(&self) {
        self.transfer_playback(self.shared.self_device_id.clone());
    }

    pub fn confirm_transfer_ready(&self, transfer_id: u64) {
        let _ = self.cmd_tx.send(EngineCmd::ConfirmTransferReady(transfer_id));
    }

    pub fn abort_transfer_prepare(&self, transfer_id: u64, reason: String) {
        let _ = self.cmd_tx.send(EngineCmd::AbortTransferPrepare {
            transfer_id,
            reason,
        });
    }

    pub fn send_yield_ack(&self, transfer_id: u64, exact_pos_ms: u64) {
        let _ = self.cmd_tx.send(EngineCmd::SendYieldAck {
            transfer_id,
            exact_pos_ms,
        });
    }

    pub fn update_local_state(&self, state: ConnectLocalState) {
        let _ = self
            .cmd_tx
            .send(EngineCmd::UpdateLocalState(Box::new(state)));
    }

    pub fn publish_clock_sync(&self, clock: PlaybackClock) {
        let _ = self.cmd_tx.send(EngineCmd::PublishClockSync(clock));
    }

    pub fn publish_queue_manifest(&self, manifest: QueueManifest, window: Option<QueueWindow>) {
        let _ = self
            .cmd_tx
            .send(EngineCmd::PublishQueueManifest { manifest, window });
    }

    pub fn publish_queue_window(&self, window: QueueWindow) {
        let _ = self.cmd_tx.send(EngineCmd::PublishQueueWindow(window));
    }

    pub fn publish_queue_delta(&self, delta: QueueDelta) {
        let _ = self.cmd_tx.send(EngineCmd::PublishQueueDelta(delta));
    }

    pub fn request_queue_manifest(&self, expected_rev: u64) {
        let _ = self.cmd_tx.send(EngineCmd::RequestQueueManifest(expected_rev));
    }

    pub fn send_remote_command(&self, command: RemotePlaybackCmd) {
        let _ = self.cmd_tx.send(EngineCmd::SendRemoteCommand(command));
    }

    pub fn device_kind(&self) -> DeviceKind {
        self.shared.device_kind
    }

    pub fn local_yt_gateway(&self) -> Option<YtGatewayInfo> {
        self.shared.local_yt_gateway.read().clone()
    }

    pub fn current_group_key(&self) -> Option<[u8; 32]> {
        self.shared.latest_group_key.read().map(|(_, k)| k)
    }

    pub fn current_group_key_with_epoch(&self) -> Option<(u32, [u8; 32])> {
        *self.shared.latest_group_key.read()
    }

    pub fn set_local_yt_gateway(&self, info: Option<YtGatewayInfo>) {
        {
            let mut slot = self.shared.local_yt_gateway.write();
            if *slot == info {
                return;
            }
            *slot = info.clone();
        }
        let _ = self.cmd_tx.send(EngineCmd::SetLocalYtGateway(info));
    }

    pub fn announce_local_presence(&self) {
        let _ = self.cmd_tx.send(EngineCmd::AnnounceLocalPresence);
    }

    pub fn set_backgrounded(&self, backgrounded: bool, is_local_playing: bool) {
        self.shared
            .app_backgrounded
            .store(backgrounded, Ordering::Release);
        let _ = self.cmd_tx.send(EngineCmd::SetBackgrounded {
            backgrounded,
            is_local_playing,
        });
    }

    /// Announce `DeviceSleep`, checkpoint `persisted_last_seq`, flush and close the active WS
    /// session cleanly (up to 1s), publish a disconnected snapshot, and stop the Connect actor.
    pub async fn sleep_and_shutdown(&self) {
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        if self.cmd_tx.send(EngineCmd::SleepAndShutdown(done_tx)).is_ok() {
            let _ = done_rx.await;
        }
    }

    pub fn shutdown(&self) {
        let _ = self.cmd_tx.send(EngineCmd::Shutdown);
    }
}

struct ActorInit {
    config: ConnectConfig,
    secrets: ConnectSecretsBlob,
    device_identity: DeviceIdentity,
    device_kind: DeviceKind,
    room: Option<RoomIdentity>,
    transport: Arc<dyn ConnectTransport>,
    persist_to_disk: bool,
    shared: Arc<EngineShared>,
    cmd_rx: mpsc::UnboundedReceiver<EngineCmd>,
    event_tx: mpsc::UnboundedSender<ConnectEngineEvent>,
}

#[derive(Debug, Clone)]
struct PendingOutboundTransfer {
    target_pk: PubKey32,
    expected_epoch: u64,
    is_auto_claim: bool,
}

struct ConnectActor {
    config: ConnectConfig,
    secrets: ConnectSecretsBlob,
    device_identity: DeviceIdentity,
    device_kind: DeviceKind,
    room: Option<RoomIdentity>,
    transport: Arc<dyn ConnectTransport>,
    persist_to_disk: bool,
    shared: Arc<EngineShared>,
    cmd_rx: mpsc::UnboundedReceiver<EngineCmd>,
    event_tx: mpsc::UnboundedSender<ConnectEngineEvent>,
    internal_tx: mpsc::UnboundedSender<InternalMsg>,
    internal_rx: mpsc::UnboundedReceiver<InternalMsg>,

    session: Option<TransportSession>,
    session_version: SessionVersion,
    active_device_pk: Option<PubKey32>,
    online_devices: Vec<RoomDeviceInfo>,
    last_server_generation: Option<Uuid>,
    replay_guard: ReplayGuard,
    bulk_assembler: BulkAssembler,
    revoked_pks: HashSet<PubKey32>,
    min_key_epoch: u32,
    next_seq: u64,
    sends_since_checkpoint: u32,
    config_save_gen: u64,
    config_io_written_gen: Arc<std::sync::Mutex<u64>>,
    secrets_save_gen: u64,
    secrets_io_written_gen: Arc<std::sync::Mutex<u64>>,
    next_bulk_transfer_id: u64,

    local_state: ConnectLocalState,
    awaiting_local_fence_pause: bool,
    local_yt_gateway: Option<YtGatewayInfo>,
    peer_yt_gateways: HashMap<PubKey32, YtGatewayInfo>,
    last_sent_status: Option<(bool, f32, bool, String)>,
    pending_outbound_transfer: Option<PendingOutboundTransfer>,
    queued_transfer_target: Option<String>,
    pending_prepare_transfer: Option<u64>,
    pending_freeze_transfer: Option<(u64, u64)>,
    recovery_in_progress: bool,
    awaiting_recovery_commit: bool,

    spake2_code: Option<String>,
    spake2_expires_at_ms: Option<i64>,
    spake2_cancel_tx: Option<watch::Sender<bool>>,
    spake2_session_seq: u64,
    pairing_qr_uri: Option<String>,
    last_error: Option<String>,
    status_text: String,

    app_backgrounded: bool,
    sleeping_disconnected: bool,
    connect_inflight_gen: Option<u64>,
    next_connect_gen: u64,
    reconnect_backoff: ReconnectBackoff,
    reconnect_at: Option<tokio::time::Instant>,
}

impl ConnectActor {
    fn new(init: ActorInit) -> Self {
        let (internal_tx, internal_rx) = mpsc::unbounded_channel();
        let now_ms = Utc::now().timestamp_millis();
        let next_seq = ReplayGuard::seed_outgoing_seq(init.secrets.persisted_last_seq, now_ms);
        let mut revoked_pks = HashSet::new();
        let mut min_key_epoch = 1u32;
        if let Some(ref manifest) = init.secrets.room_manifest {
            min_key_epoch = manifest.min_key_epoch.max(1);
            for pk in &manifest.revoked_pks {
                revoked_pks.insert(*pk);
            }
        }
        let status_text = if !init.config.enabled {
            "Выключено".to_string()
        } else if init.room.is_none() {
            "Не настроена комната".to_string()
        } else {
            "Подключение...".to_string()
        };

        let local_yt_gateway = init.shared.local_yt_gateway.read().clone();

        Self {
            config: init.config,
            secrets: init.secrets,
            device_identity: init.device_identity,
            device_kind: init.device_kind,
            room: init.room,
            transport: init.transport,
            persist_to_disk: init.persist_to_disk,
            shared: init.shared,
            cmd_rx: init.cmd_rx,
            event_tx: init.event_tx,
            internal_tx,
            internal_rx,
            session: None,
            session_version: SessionVersion::default(),
            active_device_pk: None,
            online_devices: Vec::new(),
            last_server_generation: None,
            replay_guard: ReplayGuard::new(),
            bulk_assembler: BulkAssembler::new(),
            revoked_pks,
            min_key_epoch,
            next_seq,
            sends_since_checkpoint: 0,
            config_save_gen: 0,
            config_io_written_gen: Arc::new(std::sync::Mutex::new(0)),
            secrets_save_gen: 0,
            secrets_io_written_gen: Arc::new(std::sync::Mutex::new(0)),
            next_bulk_transfer_id: 1,
            local_state: ConnectLocalState::default(),
            awaiting_local_fence_pause: false,
            local_yt_gateway,
            peer_yt_gateways: HashMap::new(),
            last_sent_status: None,
            pending_outbound_transfer: None,
            queued_transfer_target: None,
            pending_prepare_transfer: None,
            pending_freeze_transfer: None,
            recovery_in_progress: false,
            awaiting_recovery_commit: false,
            spake2_code: None,
            spake2_expires_at_ms: None,
            spake2_cancel_tx: None,
            spake2_session_seq: 0,
            pairing_qr_uri: None,
            last_error: None,
            status_text,
            app_backgrounded: false,
            sleeping_disconnected: false,
            connect_inflight_gen: None,
            next_connect_gen: 1,
            reconnect_backoff: ReconnectBackoff::new(),
            reconnect_at: None,
        }
    }

    async fn run(mut self) {
        if let Some((key_epoch, group_key)) = self.secrets.latest_group_key().map(|(e, k)| (e, *k)) {
            *self.shared.latest_group_key.write() = Some((key_epoch, group_key));
            let _ = self.event_tx.send(ConnectEngineEvent::GroupKeyChanged {
                key_epoch,
                group_key,
            });
        }
        if self.config.enabled && self.room.is_some() {
            self.start_connect();
        }
        self.publish_snapshot();

        loop {
            let reconnect_sleep = self.reconnect_at;
            tokio::select! {
                maybe_cmd = self.cmd_rx.recv() => {
                    let Some(cmd) = maybe_cmd else {
                        self.graceful_shutdown();
                        break;
                    };
                    match cmd {
                        EngineCmd::Shutdown => {
                            self.graceful_shutdown();
                            break;
                        }
                        EngineCmd::SleepAndShutdown(done_tx) => {
                            self.sleep_and_shutdown().await;
                            let _ = done_tx.send(());
                            break;
                        }
                        EngineCmd::PublishQueueManifest { manifest, window } => {
                            if self.session.is_some() {
                                self.send_queue_manifest_and_window(&manifest, window.as_ref())
                                    .await;
                            }
                        }
                        other => self.handle_command(other),
                    }
                }
                maybe_internal = self.internal_rx.recv() => {
                    let Some(msg) = maybe_internal else {
                        break;
                    };
                    self.handle_internal(msg);
                }
                maybe_transport = recv_session_opt(&mut self.session) => {
                    if let Some(ev) = maybe_transport {
                        self.handle_transport_event(ev);
                    }
                }
                () = sleep_until_opt(reconnect_sleep), if reconnect_sleep.is_some() => {
                    self.reconnect_at = None;
                    self.maybe_connect_if_ready();
                }
            }
        }
    }

    fn graceful_shutdown(&mut self) {
        self.cancel_spake2_session();
        self.persist_seq_checkpoint(true);
        if let Some(sess) = self.session.take() {
            sess.close();
        }
        self.status_text = "Отключено".to_string();
        self.publish_snapshot();
    }

    async fn sleep_and_shutdown(&mut self) {
        self.cancel_spake2_session();
        self.sleeping_disconnected = true;
        self.connect_inflight_gen = None;
        self.reconnect_at = None;
        self.abort_all_pending_transfers("shutdown");
        let save_handle = if let Some(sess) = self.session.take() {
            let _ = sess.try_send(WireMessage::DeviceSleep {
                device_pk: self.device_identity.device_pk,
            });
            self.sends_since_checkpoint = 0;
            let handle = self.spawn_save_secrets();
            sess.close_and_wait(Duration::from_millis(1000)).await;
            handle
        } else {
            self.sends_since_checkpoint = 0;
            self.spawn_save_secrets()
        };
        if let Some(handle) = save_handle {
            let _ = handle.await;
        }
        self.reset_session_state("shutdown", true);
        self.status_text = "Отключено".to_string();
        self.publish_snapshot();
    }

    fn handle_command(&mut self, cmd: EngineCmd) {
        match cmd {
            EngineCmd::UpdateConfig(mut next) => {
                next.device_id = self.device_identity.device_id.clone();
                let url_changed = next.effective_base_url() != self.config.effective_base_url()
                    || next.relay_mode != self.config.relay_mode
                    || next.pinned_relay_pk != self.config.pinned_relay_pk;
                let was_enabled = self.config.enabled;
                self.config = next;
                self.sync_config_and_save();

                if !self.config.enabled {
                    self.disconnect_cleanly("Выключено", "disabled");
                } else if !was_enabled || url_changed {
                    self.reconnect_backoff.reset();
                    self.reconnect_at = None;
                    self.connect_inflight_gen = None;
                    if let Some(s) = self.session.take() {
                        s.close();
                    }
                    self.reset_session_state("config_changed", true);
                    if url_changed {
                        self.last_server_generation = None;
                    }
                    self.maybe_connect_if_ready();
                } else if self.session.is_some() {
                    self.send_device_status_if_changed();
                }
                self.publish_snapshot();
            }
            EngineCmd::SetEnabled(enabled) => {
                if self.config.enabled == enabled {
                    return;
                }
                self.config.enabled = enabled;
                self.sync_config_and_save();
                if enabled {
                    self.last_error = None;
                    self.reconnect_backoff.reset();
                    self.reconnect_at = None;
                    if self.room.is_none() {
                        self.ensure_room_initialized();
                    }
                    self.maybe_connect_if_ready();
                } else {
                    self.disconnect_cleanly("Выключено", "disabled");
                }
                self.publish_snapshot();
            }
            EngineCmd::SetRelayMode(mode) => {
                if self.config.relay_mode == mode {
                    return;
                }
                self.config.relay_mode = mode;
                self.last_error = None;
                self.sync_config_and_save();
                self.reconnect_after_config_change();
                self.publish_snapshot();
            }
            EngineCmd::SetPrivateRelayUrl(url) => {
                self.config.set_private_relay_url(&url);
                self.last_error = None;
                self.sync_config_and_save();
                if self.config.relay_mode.is_private() {
                    self.reconnect_after_config_change();
                }
                self.publish_snapshot();
            }
            EngineCmd::SetCoordinatorUrl(url) => {
                self.config.coordinator_url = url;
                self.last_error = None;
                self.sync_config_and_save();
                if !self.config.relay_mode.is_private() {
                    self.reconnect_after_config_change();
                }
                self.publish_snapshot();
            }
            EngineCmd::SetDeviceName(name) => {
                let stripped: String = name.chars().filter(|c| !c.is_control()).collect();
                let cleaned: String = stripped.trim().chars().take(48).collect();
                if !cleaned.is_empty() {
                    self.config.device_name = cleaned;
                    self.sync_config_and_save();
                    self.send_device_status_if_changed();
                    if self.local_yt_gateway.is_some() {
                        self.announce_local_presence_if_connected();
                    }
                    self.publish_snapshot();
                }
            }
            EngineCmd::DeriveFromCloudSync(sync) => {
                if let Some(secret) = derive_room_secret_from_sync(&sync) {
                    if let Err(err) = self.apply_new_room_secret(*secret, None) {
                        self.emit_error(format!("Ошибка привязки по Cloud Sync: {err}"));
                    } else {
                        self.emit_toast("Устройства связаны по ключу синхронизации");
                    }
                } else {
                    self.emit_error("Cloud Sync не настроен — невозможно создать общую комнату");
                }
                self.publish_snapshot();
            }
            EngineCmd::RefreshPairingQr => {
                self.ensure_room_initialized();
                if let Some(ref room) = self.room {
                    let relay_url = self
                        .config
                        .effective_ws_url()
                        .unwrap_or_else(|| self.config.effective_coordinator_url());
                    self.pairing_qr_uri = Some(encode_connect_pairing_uri(
                        room.room_secret(),
                        &relay_url,
                        &self.config.device_name,
                    ));
                }
                self.publish_snapshot();
            }
            EngineCmd::PairWithUri(raw_uri) => {
                let Some(parsed) = parse_connect_pairing_uri(&raw_uri) else {
                    self.emit_error("Некорректный QR / ссылка Noctune Connect v2");
                    self.publish_snapshot();
                    return;
                };
                self.apply_pairing_uri_relay(&parsed.relay_url);
                if let Err(err) = self.apply_new_room_secret(*parsed.room_secret, None) {
                    self.emit_error(format!("Ошибка подключения по QR: {err}"));
                } else {
                    self.config.enabled = true;
                    self.sync_config_and_save();
                    self.reconnect_after_config_change();
                    self.emit_toast(format!("Подключено к «{}»", parsed.host_name));
                }
                self.publish_snapshot();
            }
            EngineCmd::CreateSpake2Code => {
                self.start_spake2_host();
            }
            EngineCmd::CancelSpake2Code => {
                self.cancel_spake2_session();
                self.publish_snapshot();
            }
            EngineCmd::JoinSpake2Code(code) => {
                self.start_spake2_join(code);
            }
            EngineCmd::RevokeDevice(target_device_id) => {
                self.handle_revoke_command(&target_device_id);
            }
            EngineCmd::TransferPlayback(target_device_id) => {
                self.handle_transfer_begin_command(&target_device_id, false);
            }
            EngineCmd::ConfirmTransferReady(transfer_id) => {
                if self.pending_prepare_transfer == Some(transfer_id)
                    && let Some(ref sess) = self.session
                {
                    let _ = sess.try_send(WireMessage::TransferReady {
                        transfer_id,
                        target_device_pk: self.device_identity.device_pk,
                    });
                }
            }
            EngineCmd::AbortTransferPrepare {
                transfer_id,
                reason,
            } => {
                if self.pending_prepare_transfer == Some(transfer_id) {
                    self.pending_prepare_transfer = None;
                }
                if let Some(ref sess) = self.session {
                    let _ = sess.try_send(WireMessage::TransferPrepareError {
                        transfer_id,
                        reason,
                    });
                }
            }
            EngineCmd::SendYieldAck {
                transfer_id,
                exact_pos_ms,
            } => {
                if self
                    .pending_freeze_transfer
                    .is_some_and(|(pending_id, _)| pending_id == transfer_id)
                    && let Some((_pending_id, new_epoch)) = self.pending_freeze_transfer.take()
                {
                    self.playback_epoch_set(new_epoch);
                    if let Some(ref sess) = self.session {
                        let _ = sess.try_send(WireMessage::YieldAck {
                            transfer_id,
                            exact_pos_ms,
                        });
                    }
                }
            }
            EngineCmd::UpdateLocalState(state) => {
                self.local_state = *state;
                if !self.local_state.is_playing {
                    self.awaiting_local_fence_pause = false;
                }
                self.send_device_status_if_changed();
                if self.session.is_some()
                    && !self.recovery_in_progress
                    && !self.awaiting_local_fence_pause
                    && self.active_device_pk.is_none()
                    && self.local_state.is_playing
                    && self.pending_outbound_transfer.is_none()
                {
                    let self_id = self.device_identity.device_id.clone();
                    self.handle_transfer_begin_command(&self_id, true);
                }
                if self.is_local_active_for_publish() {
                    self.publish_state_snapshot();
                }
            }
            EngineCmd::PublishClockSync(clock) => {
                if self.is_local_active_for_publish() {
                    let payload = E2ePayload::ClockSync {
                        cmd_id: *Uuid::new_v4().as_bytes(),
                        clock,
                    };
                    self.send_e2e_realtime(&payload);
                }
            }
            EngineCmd::PublishQueueManifest { .. } => {}
            EngineCmd::PublishQueueWindow(window) => {
                if self.is_local_active_for_publish() {
                    let payload = E2ePayload::QueueWindowMsg {
                        cmd_id: *Uuid::new_v4().as_bytes(),
                        window,
                    };
                    self.send_e2e_bulk(&payload);
                }
            }
            EngineCmd::PublishQueueDelta(delta) => {
                if self.is_local_active_for_publish() {
                    self.local_state.queue_rev = self.local_state.queue_rev.max(delta.new_rev);
                    let payload = E2ePayload::QueueDeltaMsg {
                        cmd_id: *Uuid::new_v4().as_bytes(),
                        delta,
                    };
                    self.send_e2e_critical(&payload);
                    // Keep the relay's cached `latest_state` queue_rev current so sleeping
                    // or reconnecting peers immediately detect missed queue deltas and resync.
                    self.publish_state_snapshot();
                }
            }
            EngineCmd::RequestQueueManifest(expected_rev) => {
                let payload = E2ePayload::RequestQueueManifest {
                    cmd_id: *Uuid::new_v4().as_bytes(),
                    expected_rev,
                };
                self.send_e2e_critical(&payload);
            }
            EngineCmd::SendRemoteCommand(command) => {
                let payload = E2ePayload::RemoteCommand {
                    cmd_id: *Uuid::new_v4().as_bytes(),
                    command,
                };
                self.send_e2e_critical(&payload);
            }
            EngineCmd::SetLocalYtGateway(info) => {
                self.local_yt_gateway = info;
                self.announce_local_presence_if_connected();
                self.publish_snapshot();
            }
            EngineCmd::AnnounceLocalPresence => {
                self.announce_local_presence_if_connected();
            }
            EngineCmd::SetBackgrounded {
                backgrounded,
                is_local_playing,
            } => {
                self.app_backgrounded = backgrounded;
                let should_sleep =
                    backgrounded && (!is_local_playing || self.active_is_remote());
                if should_sleep {
                    self.enter_device_sleep();
                } else if !should_sleep && self.sleeping_disconnected {
                    self.sleeping_disconnected = false;
                    self.reconnect_backoff.reset();
                    self.reconnect_at = None;
                    self.maybe_connect_if_ready();
                }
                self.publish_snapshot();
            }
            EngineCmd::SleepAndShutdown(_) | EngineCmd::Shutdown => {}
        }
    }

    fn handle_internal(&mut self, msg: InternalMsg) {
        match msg {
            InternalMsg::ConnectFinished { generation, result } => {
                if self.connect_inflight_gen != Some(generation) {
                    if let Ok(conn) = result {
                        conn.session.close();
                    }
                    return;
                }
                self.connect_inflight_gen = None;

                if !self.config.enabled || self.sleeping_disconnected {
                    if let Ok(conn) = result {
                        conn.session.close();
                    }
                    return;
                }

                match result {
                    Ok(conn) => {
                        self.on_transport_connected(conn);
                    }
                    Err(err) => {
                        let delay = self.reconnect_backoff.next_delay(&err);
                        let err_msg = match &err {
                            TransportConnectError::OfficialUnavailable(_) => {
                                OFFICIAL_UNAVAILABLE_ERROR_RU.to_string()
                            }
                            other => other.to_string(),
                        };
                        self.last_error = Some(err_msg.clone());
                        self.status_text =
                            if matches!(err, TransportConnectError::OfficialUnavailable(_)) {
                                OFFICIAL_UNAVAILABLE_ERROR_RU.to_string()
                            } else {
                                format!("Ошибка подключения: {err_msg}")
                            };
                        if matches!(
                            err,
                            TransportConnectError::AuthRejected { ref code, .. } if code == "revoked"
                        ) {
                            self.status_text = "Доступ этого устройства отозван".to_string();
                            self.emit_error("Доступ этого устройства отозван");
                            self.config.enabled = false;
                            self.sync_config_and_save();
                        } else {
                            self.reconnect_at = Some(tokio::time::Instant::now() + delay);
                        }
                        self.publish_snapshot();
                    }
                }
            }
            InternalMsg::Spake2HostCreated { session_id, result } => {
                if session_id != self.spake2_session_seq {
                    return;
                }
                match result {
                    Ok(host_session) => {
                        self.spake2_code = Some(host_session.code.clone());
                        self.spake2_expires_at_ms = Some(host_session.expires_at_ms);
                        self.last_error = None;
                        self.spawn_spake2_host_poll(session_id, host_session);
                    }
                    Err(err) => {
                        self.spake2_code = None;
                        self.spake2_expires_at_ms = None;
                        self.emit_error(format!("Не удалось создать код: {err}"));
                    }
                }
                self.publish_snapshot();
            }
            InternalMsg::Spake2HostCompleted { session_id, result } => {
                if session_id != self.spake2_session_seq {
                    return;
                }
                self.spake2_code = None;
                self.spake2_expires_at_ms = None;
                self.spake2_cancel_tx = None;

                match result {
                    Ok((entry, updated_manifest)) => {
                        let name = entry.device_name.clone();
                        self.apply_updated_manifest(updated_manifest);
                        self.save_secrets_if_persisted();
                        self.broadcast_sync_manifest(None, Vec::new(), None);
                        self.emit_toast(format!("Устройство «{name}» подключено"));
                    }
                    Err(err) => {
                        self.emit_error(format!("Ошибка SPAKE2: {err}"));
                    }
                }
                self.publish_snapshot();
            }
            InternalMsg::Spake2JoinCompleted { result } => {
                match result {
                    Ok(bundle) => {
                        self.apply_pairing_uri_relay(&bundle.relay_url);
                        if let Err(err) = self.apply_new_room_secret(
                            *bundle.room_secret,
                            Some((bundle.group_key, bundle.cert, bundle.manifest)),
                        ) {
                            self.emit_error(format!("Ошибка сохранения пары: {err}"));
                        } else {
                            self.config.enabled = true;
                            self.sync_config_and_save();
                            self.reconnect_after_config_change();
                            self.emit_toast("Устройство подключено к комнате");
                        }
                    }
                    Err(err) => {
                        self.emit_error(format!("Не удалось подключиться по коду: {err}"));
                    }
                }
                self.publish_snapshot();
            }
        }
    }

    fn on_transport_connected(&mut self, conn: TransportConnection) {
        self.reconnect_backoff.reset();
        self.reconnect_at = None;
        self.last_error = None;

        if let Some(pinned) = conn.tofu_newly_pinned_pk {
            self.config.pinned_relay_pk = Some(pinned.to_hex());
            self.sync_config_and_save();
        }

        let auth_ok = conn.auth_ok;
        let now_ms = Utc::now().timestamp_millis();
        self.shared
            .server_clock_offset_ms
            .store(auth_ok.server_time_ms.saturating_sub(now_ms), Ordering::Release);

        // 1. Relay restart recovery (`server_generation` changed)
        let relay_restarted = self
            .last_server_generation
            .is_some_and(|prev| prev != auth_ok.server_generation);
        self.last_server_generation = Some(auth_ok.server_generation);

        if relay_restarted {
            self.abort_all_pending_transfers("relay_restarted");
            self.awaiting_recovery_commit = false;
        }

        // 2. Reconcile signed RoomManifest first so min_key_epoch is up-to-date
        self.reconcile_manifest_on_auth(&auth_ok);

        // 3. Unwrap GroupKey if relay held a newer wrapped key for us
        if let Some(ref wrapped) = auth_ok.wrapped_key
            && let Some(ref room) = self.room
        {
            let target_epoch = auth_ok
                .manifest_blob
                .as_ref()
                .and_then(|b| serde_json::from_slice::<RoomManifest>(b).ok())
                .filter(|m| m.room_id == room.room_id() && m.verify().is_ok())
                .map(|m| m.min_key_epoch)
                .unwrap_or(self.min_key_epoch.max(1));
            if let Ok(unwrapped) = unwrap_group_key(
                room.room_id(),
                target_epoch,
                &self.device_identity,
                wrapped,
            ) {
                self.secrets
                    .upsert_group_key(unwrapped.key_epoch, &unwrapped.key);
                self.sync_shared_group_key(true);
                self.save_secrets_if_persisted();
            }
        }

        if self.revoked_pks.contains(&self.device_identity.device_pk) {
            conn.session.close();
            self.config.enabled = false;
            self.sync_config_and_save();
            self.disconnect_cleanly("Доступ этого устройства отозван", "revoked");
            self.emit_error("Доступ этого устройства отозван");
            self.publish_snapshot();
            return;
        }

        // 4. AP Soft Lease & Self-Fence check (preserve prev_local_epoch before updating!)
        let my_pk = self.device_identity.device_pk;
        let was_active_locally =
            self.active_device_pk == Some(my_pk) || self.local_state.is_playing;
        let prev_local_epoch = self.playback_epoch();
        let server_epoch = auth_ok.session_version.playback_epoch;
        let server_active = auth_ok.active_device_pk;

        let should_self_fence = was_active_locally
            && (server_epoch > prev_local_epoch
                || (server_active.is_some() && server_active != Some(my_pk)));

        self.session_version = auth_ok.session_version;
        let effective_epoch = if relay_restarted && server_active.is_none() {
            prev_local_epoch.max(server_epoch)
        } else {
            server_epoch
        };
        self.playback_epoch_set(effective_epoch);
        self.active_device_pk = server_active;
        self.online_devices = auth_ok.devices.clone();
        self.prune_stale_peer_gateways();
        if let Some(prev) = self.session.replace(conn.session) {
            prev.close();
        }
        self.status_text = format!("Подключено ({})", self.online_devices.len());

        if should_self_fence {
            self.recovery_in_progress = false;
            self.fence_local_playback(server_epoch);
        }

        // 5. Relay restart: announce RecoveryClaim when room has no active device yet
        if relay_restarted && server_active.is_none() {
            self.recovery_in_progress = true;
            self.send_recovery_claim(auth_ok.server_generation, prev_local_epoch);
        } else if server_active.is_some() {
            self.recovery_in_progress = false;
        }

        // 6. Announce local device status & register in RoomManifest
        self.last_sent_status = None;
        self.send_device_status_if_changed();
        self.sync_manifest_after_auth(auth_ok.manifest_blob.as_ref());
        self.announce_local_presence_if_connected();

        // 7. Decrypt cached latest_state if playing remotely
        if let Some(ref latest_bytes) = auth_ok.latest_state
            && server_active != Some(my_pk)
            && let Some(view) = self.decrypt_cached_snapshot(latest_bytes)
        {
            *self.shared.remote_clock.write() = Some(view.clock.clone());
            let _ = self.event_tx.send(ConnectEngineEvent::RemoteStateUpdated(view));
        }

        // 8. If we are active locally (or playing in a fresh non-restarted room), publish/claim
        if !relay_restarted
            && !self.recovery_in_progress
            && server_active.is_none()
            && self.local_state.is_playing
            && !should_self_fence
        {
            let self_id = self.device_identity.device_id.clone();
            self.handle_transfer_begin_command(&self_id, true);
        } else if self.is_local_active_for_publish() {
            self.publish_state_snapshot();
            let _ = self
                .event_tx
                .send(ConnectEngineEvent::RequestLocalQueueManifest {
                    expected_rev: self.local_state.queue_rev,
                });
        }

        self.publish_snapshot();
    }

    fn handle_transport_event(&mut self, ev: TransportEvent) {
        match ev {
            TransportEvent::Closed { reason } => {
                self.session = None;
                self.reset_session_state("disconnected", false);
                if self.sleeping_disconnected {
                    self.status_text = "Спящий режим (фон)".to_string();
                } else if self.config.enabled {
                    self.status_text = format!("Переподключение ({reason})");
                    let delay = self
                        .reconnect_backoff
                        .next_delay(&TransportConnectError::Transient(reason));
                    self.reconnect_at = Some(tokio::time::Instant::now() + delay);
                } else {
                    self.status_text = "Выключено".to_string();
                }
                // AP Soft Lease: NEVER pause local audio on disconnect!
                self.publish_snapshot();
            }
            TransportEvent::Message(msg) => {
                self.handle_wire_message(*msg);
            }
        }
    }

    fn abort_all_pending_transfers(&mut self, reason: &str) {
        self.queued_transfer_target = None;
        if self.pending_outbound_transfer.take().is_some() {
            let _ = self.event_tx.send(ConnectEngineEvent::TransferAborted {
                transfer_id: 0,
                reason: reason.to_string(),
            });
        }
        if let Some(tid) = self.pending_prepare_transfer.take() {
            let _ = self.event_tx.send(ConnectEngineEvent::TransferAborted {
                transfer_id: tid,
                reason: reason.to_string(),
            });
        }
        if let Some((tid, _)) = self.pending_freeze_transfer.take() {
            let _ = self.event_tx.send(ConnectEngineEvent::TransferAborted {
                transfer_id: tid,
                reason: reason.to_string(),
            });
        }
    }

    fn handle_wire_message(&mut self, msg: WireMessage) {
        match msg {
            WireMessage::Pong {
                client_ms,
                server_ms,
            } => {
                let now_ms = Utc::now().timestamp_millis();
                let rtt = now_ms.saturating_sub(client_ms).max(0);
                let sample_offset = server_ms.saturating_sub(client_ms.saturating_add(rtt / 2));
                let prev = self.shared.server_clock_offset_ms.load(Ordering::Acquire);
                let next = if prev == 0 {
                    sample_offset
                } else {
                    (prev.saturating_mul(3).saturating_add(sample_offset)) / 4
                };
                self.shared
                    .server_clock_offset_ms
                    .store(next, Ordering::Release);
            }
            WireMessage::RoomPresence {
                session_version,
                active_device_pk,
                devices,
            } => {
                let current_epoch = self.playback_epoch();
                if session_version.playback_epoch < current_epoch {
                    tracing::debug!(
                        incoming_epoch = session_version.playback_epoch,
                        current_epoch,
                        "Ignoring stale RoomPresence with lower playback_epoch"
                    );
                    return;
                }
                let my_pk = self.device_identity.device_pk;
                let prev_active = self.active_device_pk;
                let prev_online_pks: HashSet<PubKey32> = self
                    .online_devices
                    .iter()
                    .filter(|d| d.device_pk != my_pk && !d.is_sleeping)
                    .map(|d| d.device_pk)
                    .collect();
                let has_new_online_peer = devices
                    .iter()
                    .any(|d| d.device_pk != my_pk && !d.is_sleeping && !prev_online_pks.contains(&d.device_pk));
                self.session_version = session_version;
                self.playback_epoch_set(session_version.playback_epoch);
                self.active_device_pk = active_device_pk;
                if active_device_pk.is_some() {
                    self.recovery_in_progress = false;
                }
                self.online_devices = devices;
                self.prune_stale_peer_gateways();
                if has_new_online_peer {
                    self.announce_local_presence_if_connected();
                    if self.is_local_active_for_publish() {
                        self.publish_state_snapshot();
                    }
                }
                self.status_text = format!("Подключено ({})", self.online_devices.len());

                let should_fence = active_device_pk.is_some()
                    && active_device_pk != Some(my_pk)
                    && (prev_active == Some(my_pk) || self.local_state.is_playing);
                if should_fence {
                    self.fence_local_playback(session_version.playback_epoch);
                }
                if active_device_pk == Some(my_pk) && prev_active != Some(my_pk) {
                    self.awaiting_local_fence_pause = false;
                    let _ = self
                        .event_tx
                        .send(ConnectEngineEvent::RequestLocalQueueManifest {
                            expected_rev: self.local_state.queue_rev,
                        });
                }
                self.publish_snapshot();
            }
            WireMessage::TransferPrepare {
                transfer_id,
                target_device_pk,
                expected_playback_epoch,
                proof,
                state_snapshot,
            } => {
                if target_device_pk != self.device_identity.device_pk
                    || proof.target_device_pk != target_device_pk
                    || proof.expected_playback_epoch != expected_playback_epoch
                    || !self.verify_transfer_proof(&proof)
                {
                    if let Some(ref sess) = self.session {
                        let _ = sess.try_send(WireMessage::TransferPrepareError {
                            transfer_id,
                            reason: "invalid_transfer_proof".to_string(),
                        });
                    }
                    return;
                }
                self.pending_prepare_transfer = Some(transfer_id);
                let decoded = state_snapshot
                    .as_ref()
                    .and_then(|bytes| self.decrypt_cached_snapshot(bytes));
                if let Some(ref view) = decoded {
                    *self.shared.remote_clock.write() = Some(view.clock.clone());
                }
                let _ = self
                    .event_tx
                    .send(ConnectEngineEvent::PrepareTransferPlayback {
                        transfer_id,
                        expected_playback_epoch,
                        state: decoded,
                    });
            }
            WireMessage::FreezeAndYield {
                transfer_id,
                from_device_pk,
                expected_playback_epoch,
                proof,
            } => {
                if from_device_pk != self.device_identity.device_pk
                    || proof.expected_playback_epoch != expected_playback_epoch
                    || !self.verify_transfer_proof(&proof)
                {
                    tracing::warn!(
                        transfer_id,
                        "Rejected Byzantine/invalid FreezeAndYield without pausing"
                    );
                    return;
                }
                self.pending_freeze_transfer = Some((transfer_id, expected_playback_epoch));
                let target_id = proof.target_device_pk.to_hex();
                let target_name = self.lookup_device_name(proof.target_device_pk);
                let _ = self.event_tx.send(ConnectEngineEvent::FreezeAndYield {
                    transfer_id,
                    expected_playback_epoch,
                    new_target_device_id: target_id,
                    new_target_device_name: target_name,
                });
            }
            WireMessage::TransferCommit {
                transfer_id,
                new_active_device_pk,
                new_playback_epoch,
                start_pos_ms,
            } => {
                if new_playback_epoch < self.playback_epoch() {
                    return;
                }
                let my_pk = self.device_identity.device_pk;
                let prev_active = self.active_device_pk;
                let was_locally_playing =
                    prev_active == Some(my_pk) || self.local_state.is_playing;
                self.playback_epoch_set(new_playback_epoch);
                self.active_device_pk = Some(new_active_device_pk);
                self.recovery_in_progress = false;

                let was_auto_claim = self
                    .pending_outbound_transfer
                    .as_ref()
                    .is_some_and(|pt| {
                        pt.is_auto_claim
                            && pt.target_pk == new_active_device_pk
                            && pt.expected_epoch == new_playback_epoch
                    });
                let is_recovery_commit = self.awaiting_recovery_commit && transfer_id == 0;
                self.awaiting_recovery_commit = false;

                self.pending_outbound_transfer = None;
                self.pending_prepare_transfer = None;
                self.pending_freeze_transfer = None;

                if new_active_device_pk == my_pk {
                    self.awaiting_local_fence_pause = false;
                    // Compute projected position BEFORE clearing remote_clock!
                    let projected_pos_ms =
                        start_pos_ms.or_else(|| self.project_remote_pos_ms_inner());
                    *self.shared.remote_clock.write() = None;
                    self.publish_snapshot();
                    if was_auto_claim || is_recovery_commit {
                        self.publish_state_snapshot();
                        let _ = self
                            .event_tx
                            .send(ConnectEngineEvent::RequestLocalQueueManifest {
                                expected_rev: self.local_state.queue_rev,
                            });
                        if let Some(next_target) = self.queued_transfer_target.take() {
                            self.handle_transfer_begin_command(&next_target, false);
                        }
                    } else {
                        let _ = self.event_tx.send(ConnectEngineEvent::TransferCommitted {
                            transfer_id,
                            new_playback_epoch,
                            start_pos_ms,
                            projected_pos_ms,
                        });
                    }
                } else {
                    *self.shared.remote_clock.write() = None;
                    if was_locally_playing {
                        self.fence_local_playback(new_playback_epoch);
                    }
                    self.publish_snapshot();
                }
            }
            WireMessage::TransferAbort { transfer_id, reason } => {
                if self.pending_prepare_transfer == Some(transfer_id) {
                    self.pending_prepare_transfer = None;
                }
                if self
                    .pending_freeze_transfer
                    .is_some_and(|(id, _)| id == transfer_id)
                {
                    self.pending_freeze_transfer = None;
                }
                let was_auto = self
                    .pending_outbound_transfer
                    .take()
                    .is_some_and(|pt| pt.is_auto_claim);
                if was_auto {
                    if let Some(next_target) = self.queued_transfer_target.take() {
                        self.handle_transfer_begin_command(&next_target, false);
                    }
                } else {
                    let _ = self.event_tx.send(ConnectEngineEvent::TransferAborted {
                        transfer_id,
                        reason,
                    });
                }
            }
            WireMessage::PauseAndYield {
                from_device_pk,
                new_active_device_pk,
                new_playback_epoch,
                proof,
            } => {
                if (from_device_pk != self.device_identity.device_pk
                    && self.active_device_pk != Some(self.device_identity.device_pk))
                    || proof.target_device_pk != new_active_device_pk
                    || proof.expected_playback_epoch != new_playback_epoch
                    || !self.verify_transfer_proof(&proof)
                {
                    tracing::warn!("Rejected Byzantine/invalid PauseAndYield without pausing");
                    return;
                }
                self.playback_epoch_set(new_playback_epoch);
                self.active_device_pk = Some(new_active_device_pk);
                self.recovery_in_progress = false;
                self.awaiting_recovery_commit = false;
                if self.local_state.is_playing {
                    self.awaiting_local_fence_pause = true;
                    self.local_state.is_playing = false;
                }
                self.publish_snapshot();
                let _ = self.event_tx.send(ConnectEngineEvent::PauseAndYield {
                    new_playback_epoch,
                    new_active_device_id: new_active_device_pk.to_hex(),
                    new_active_device_name: self.lookup_device_name(new_active_device_pk),
                    is_recovery: proof.is_recovery,
                });
            }
            WireMessage::RecoveryWon {
                new_playback_epoch,
                losing_device_pks: _,
            } => {
                let Some(ref room) = self.room else {
                    self.recovery_in_progress = false;
                    return;
                };
                let Some(ref cert) = self.secrets.device_cert else {
                    self.recovery_in_progress = false;
                    return;
                };
                let cmd_id = *Uuid::new_v4().as_bytes();
                let Ok(proof) = self.device_identity.sign_transfer_proof(
                    room.room_id(),
                    cert.clone(),
                    self.device_identity.device_pk,
                    cmd_id,
                    new_playback_epoch,
                    true,
                ) else {
                    self.recovery_in_progress = false;
                    return;
                };
                self.playback_epoch_set(new_playback_epoch);
                self.active_device_pk = Some(self.device_identity.device_pk);
                self.recovery_in_progress = false;
                self.awaiting_recovery_commit = true;
                self.awaiting_local_fence_pause = false;
                if let Some(ref sess) = self.session {
                    let _ = sess.try_send(WireMessage::RecoveryYieldBroadcast {
                        new_playback_epoch,
                        proof,
                    });
                }
                self.publish_snapshot();
            }
            WireMessage::RevokeDeviceMsg {
                revoke,
                wrapped_keys,
                manifest_blob,
            } => {
                self.handle_incoming_revoke(revoke, wrapped_keys, manifest_blob);
            }
            WireMessage::SyncManifest {
                manifest_seq,
                manifest_blob,
                wrapped_keys,
                wrapped_keys_sig,
                register_device,
            } => {
                self.handle_incoming_sync_manifest(
                    manifest_seq,
                    manifest_blob,
                    wrapped_keys,
                    wrapped_keys_sig,
                    register_device,
                );
            }
            WireMessage::StateRealtime(env)
            | WireMessage::CommandCritical(env)
            | WireMessage::BulkTransfer(env) => {
                self.handle_incoming_e2e(env);
            }
            WireMessage::AuthChallenge { .. }
            | WireMessage::AuthResponse { .. }
            | WireMessage::AuthOk { .. }
            | WireMessage::AuthError { .. }
            | WireMessage::DeviceStatusUpdate { .. }
            | WireMessage::DeviceSleep { .. }
            | WireMessage::Ping { .. }
            | WireMessage::TransferBegin { .. }
            | WireMessage::TransferReady { .. }
            | WireMessage::TransferPrepareError { .. }
            | WireMessage::YieldAck { .. }
            | WireMessage::RecoveryClaim { .. }
            | WireMessage::RecoveryYieldBroadcast { .. } => {}
        }
    }

    fn verify_transfer_proof(&mut self, proof: &TransferProof) -> bool {
        let Some(ref room) = self.room else {
            return false;
        };
        if proof
            .verify(room.room_id(), self.playback_epoch(), &self.revoked_pks)
            .is_err()
        {
            return false;
        }
        let now_ms = Utc::now().timestamp_millis();
        self.replay_guard
            .check_and_record_cmd_id(proof.cmd_id, now_ms)
            .is_ok()
    }

    fn handle_incoming_e2e(&mut self, env: E2eEnvelope) {
        if env.sender_device_pk == self.device_identity.device_pk {
            return;
        }
        let Some(ref room) = self.room else {
            return;
        };
        if env.room_id != room.room_id() || self.revoked_pks.contains(&env.sender_device_pk) {
            return;
        }
        if env.key_epoch < self.min_key_epoch {
            tracing::warn!(
                key_epoch = env.key_epoch,
                min = self.min_key_epoch,
                "Rejected E2eEnvelope below min_key_epoch"
            );
            return;
        }
        let Some(key_bytes) = self.secrets.group_key_for_epoch(env.key_epoch) else {
            tracing::warn!(key_epoch = env.key_epoch, "Missing GroupKey for epoch");
            return;
        };
        let group_key = GroupKey::from_bytes(env.key_epoch, *key_bytes);
        let Ok(payload) = env.open(&group_key, self.min_key_epoch) else {
            tracing::warn!("E2eEnvelope AEAD decryption/validation failed");
            return;
        };

        let now_ms = Utc::now().timestamp_millis();
        if let Err(err) = self.replay_guard.check_and_record(
            env.sender_device_pk,
            env.msg_kind.lane(),
            env.sender_seq,
            payload.cmd_id(),
            now_ms,
        ) {
            tracing::debug!(error = %err, "ReplayGuard rejected E2eEnvelope");
            return;
        }

        let is_presence_cmd = matches!(
            payload,
            E2ePayload::RemoteCommand {
                command: RemotePlaybackCmd::UpdateDevicePresence { .. },
                ..
            }
        );
        let current_epoch = self.playback_epoch();
        if !is_presence_cmd && current_epoch > 0 && env.session_epoch < current_epoch {
            tracing::debug!(
                env_epoch = env.session_epoch,
                current_epoch,
                "Dropping stale E2ePayload from previous playback_epoch"
            );
            return;
        }

        self.dispatch_e2e_payload(env.sender_device_pk, env.session_epoch, payload, now_ms);
    }

    fn dispatch_e2e_payload(
        &mut self,
        sender_pk: PubKey32,
        session_epoch: u64,
        payload: E2ePayload,
        now_ms: i64,
    ) {
        let requires_active_sender = matches!(
            payload,
            E2ePayload::StateSnapshot { .. }
                | E2ePayload::ClockSync { .. }
                | E2ePayload::QueueManifestCompressed { .. }
                | E2ePayload::BulkChunkMsg { .. }
                | E2ePayload::QueueWindowMsg { .. }
                | E2ePayload::QueueDeltaMsg { .. }
        );
        if requires_active_sender && !self.is_from_active_remote(sender_pk) {
            tracing::debug!(
                sender = %sender_pk,
                active = ?self.active_device_pk,
                "Ignoring E2E state/clock/queue payload from non-active sender"
            );
            return;
        }
        match payload {
            E2ePayload::StateSnapshot {
                cmd_id: _,
                clock,
                queue_rev,
                active_item_id,
                current_track,
                context,
                shuffle,
                smart_shuffle,
                repeat,
                dj_enabled,
                volume,
                muted,
                speed_pitch,
                uncensor,
            } => {
                *self.shared.remote_clock.write() = Some(clock.clone());
                let view = RemoteStateView {
                    sender_device_id: sender_pk.to_hex(),
                    session_epoch,
                    clock,
                    queue_rev,
                    active_item_id,
                    current_track,
                    context,
                    shuffle,
                    smart_shuffle,
                    repeat,
                    dj_enabled,
                    volume,
                    muted,
                    speed_pitch,
                    uncensor,
                };
                let _ = self.event_tx.send(ConnectEngineEvent::RemoteStateUpdated(view));
            }
            E2ePayload::ClockSync { cmd_id: _, clock } => {
                let projected_pos_ms = clock.project_pos_ms(self.now_server_ms_inner());
                *self.shared.remote_clock.write() = Some(clock.clone());
                let _ = self.event_tx.send(ConnectEngineEvent::RemoteClockUpdated {
                    clock,
                    projected_pos_ms,
                });
            }
            E2ePayload::QueueManifestCompressed {
                cmd_id: _,
                queue_rev: _,
                compressed_manifest,
            } => match decode_manifest_compressed(&compressed_manifest) {
                Ok(manifest) => {
                    let _ = self
                        .event_tx
                        .send(ConnectEngineEvent::RemoteQueueManifestReceived(manifest));
                }
                Err(err) => {
                    tracing::warn!(error = %err, "Failed decoding QueueManifestCompressed");
                }
            },
            E2ePayload::BulkChunkMsg { cmd_id: _, chunk } => {
                match self.bulk_assembler.push(chunk, now_ms) {
                    Ok(Some((_rev, reassembled))) => {
                        match decode_manifest_compressed(&reassembled) {
                            Ok(manifest) => {
                                let _ = self.event_tx.send(
                                    ConnectEngineEvent::RemoteQueueManifestReceived(manifest),
                                );
                            }
                            Err(err) => {
                                tracing::warn!(error = %err, "Failed decoding chunked QueueManifest");
                            }
                        }
                    }
                    Ok(None) => {}
                    Err(err) => {
                        tracing::warn!(error = %err, "BulkAssembler rejected chunk");
                    }
                }
            }
            E2ePayload::QueueWindowMsg { cmd_id: _, window } => {
                let _ = self
                    .event_tx
                    .send(ConnectEngineEvent::RemoteQueueWindowReceived(window));
            }
            E2ePayload::RequestQueueManifest {
                cmd_id: _,
                expected_rev,
            } => {
                if self.is_local_active_for_publish() {
                    let _ = self
                        .event_tx
                        .send(ConnectEngineEvent::RequestLocalQueueManifest { expected_rev });
                }
            }
            E2ePayload::QueueDeltaMsg { cmd_id: _, delta } => {
                let _ = self
                    .event_tx
                    .send(ConnectEngineEvent::RemoteQueueDeltaReceived(delta));
            }
            E2ePayload::RemoteCommand { cmd_id: _, command } => match command {
                RemotePlaybackCmd::UpdateDevicePresence { presence } => {
                    self.handle_incoming_device_presence(sender_pk, presence);
                }
                other => {
                    let _ = self
                        .event_tx
                        .send(ConnectEngineEvent::ExecuteRemoteCommand {
                            sender_device_id: sender_pk.to_hex(),
                            command: other,
                        });
                }
            },
            E2ePayload::TransferProofMsg { .. } => {}
        }
    }

    fn decrypt_cached_snapshot(&self, raw_bytes: &[u8]) -> Option<RemoteStateView> {
        let env: E2eEnvelope = serde_json::from_slice(raw_bytes).ok()?;
        let room = self.room.as_ref()?;
        if env.room_id != room.room_id()
            || self.revoked_pks.contains(&env.sender_device_pk)
            || env.key_epoch < self.min_key_epoch
        {
            return None;
        }
        let key_bytes = self.secrets.group_key_for_epoch(env.key_epoch)?;
        let group_key = GroupKey::from_bytes(env.key_epoch, *key_bytes);
        let payload = env.open(&group_key, self.min_key_epoch).ok()?;
        match payload {
            E2ePayload::StateSnapshot {
                cmd_id: _,
                clock,
                queue_rev,
                active_item_id,
                current_track,
                context,
                shuffle,
                smart_shuffle,
                repeat,
                dj_enabled,
                volume,
                muted,
                speed_pitch,
                uncensor,
            } => Some(RemoteStateView {
                sender_device_id: env.sender_device_pk.to_hex(),
                session_epoch: env.session_epoch,
                clock,
                queue_rev,
                active_item_id,
                current_track,
                context,
                shuffle,
                smart_shuffle,
                repeat,
                dj_enabled,
                volume,
                muted,
                speed_pitch,
                uncensor,
            }),
            _ => None,
        }
    }

    fn handle_transfer_begin_command(&mut self, target_device_id: &str, is_auto_claim: bool) {
        let Ok(target_pk) = PubKey32::from_hex(target_device_id) else {
            if !is_auto_claim {
                self.emit_error("Некорректный ID целевого устройства");
            }
            return;
        };
        if self.revoked_pks.contains(&target_pk) {
            if !is_auto_claim {
                self.emit_error("Целевое устройство отозвано");
            }
            return;
        }
        let expected_playback_epoch = self.playback_epoch().saturating_add(1);
        if !is_auto_claim
            && self
                .pending_outbound_transfer
                .as_ref()
                .is_some_and(|p| p.is_auto_claim)
        {
            // An automatic room-claim TransferBegin is still in flight at the same expected epoch;
            // queue this user transfer so it executes immediately after TransferCommit updates
            // playback_epoch instead of racing with an epoch_mismatch.
            self.queued_transfer_target = Some(target_device_id.to_string());
            return;
        }
        if target_pk == self.device_identity.device_pk
            && (self.active_device_pk == Some(self.device_identity.device_pk)
                || self.pending_outbound_transfer.as_ref().is_some_and(|p| {
                    p.target_pk == target_pk && p.expected_epoch == expected_playback_epoch
                }))
        {
            return;
        }
        if !is_auto_claim
            && target_pk != self.device_identity.device_pk
            && self.is_local_active_for_publish()
        {
            // Flush the freshest local StateSnapshot (track, position, uncensor policy) on the
            // same FIFO WebSocket right before TransferBegin so the relay always hands the target
            // an up-to-date snapshot inside TransferPrepare.
            self.publish_state_snapshot();
        }
        let Some(ref room) = self.room else {
            if !is_auto_claim {
                self.emit_error("Комната не настроена");
            }
            return;
        };
        let Some(ref cert) = self.secrets.device_cert else {
            if !is_auto_claim {
                self.emit_error("Отсутствует сертификат устройства");
            }
            return;
        };
        let Some(ref sess) = self.session else {
            if !is_auto_claim {
                self.emit_error("Нет подключения к relay");
            }
            return;
        };

        let cmd_id = *Uuid::new_v4().as_bytes();
        let proof = match self.device_identity.sign_transfer_proof(
            room.room_id(),
            cert.clone(),
            target_pk,
            cmd_id,
            expected_playback_epoch,
            false,
        ) {
            Ok(p) => p,
            Err(err) => {
                if !is_auto_claim {
                    self.emit_error(format!("Ошибка подписи TransferProof: {err}"));
                }
                return;
            }
        };

        self.pending_outbound_transfer = Some(PendingOutboundTransfer {
            target_pk,
            expected_epoch: expected_playback_epoch,
            is_auto_claim,
        });
        tracing::debug!(
            target = %target_pk,
            expected_playback_epoch,
            is_auto_claim,
            "Connect sending TransferBegin"
        );
        let _ = sess.try_send(WireMessage::TransferBegin {
            target_device_pk: target_pk,
            expected_playback_epoch,
            proof,
        });
    }

    fn handle_revoke_command(&mut self, target_device_id: &str) {
        let Ok(target_pk) = PubKey32::from_hex(target_device_id) else {
            self.emit_error("Некорректный ID устройства для отзыва");
            return;
        };
        if target_pk == self.device_identity.device_pk {
            self.emit_error("Нельзя отозвать текущее устройство");
            return;
        }
        if self.session.as_ref().is_none_or(TransportSession::is_closed) {
            self.emit_error("Нет подключения к relay — отзыв недоступен офлайн");
            self.publish_snapshot();
            return;
        }
        let Some(ref room) = self.room else {
            self.emit_error("Комната не настроена");
            return;
        };
        let Some(mut manifest) = self.secrets.room_manifest.clone() else {
            self.emit_error("Манифест комнаты ещё не инициализирован");
            return;
        };

        let current_epoch = self
            .secrets
            .latest_group_key()
            .map(|(e, _)| e)
            .unwrap_or(self.min_key_epoch);
        let new_key_epoch = current_epoch.max(manifest.min_key_epoch).saturating_add(1);
        let now_ms = Utc::now().timestamp_millis();

        let (revoke, new_group_key, wrapped_keys) = match room.revoke_device_and_rotate(
            &mut manifest,
            target_pk,
            new_key_epoch,
            now_ms,
        ) {
            Ok(res) => res,
            Err(err) => {
                self.emit_error(format!("Не удалось отозвать устройство: {err}"));
                return;
            }
        };

        let manifest_bytes = match serde_json::to_vec(&manifest) {
            Ok(b) => Bytes::from(b),
            Err(err) => {
                self.emit_error(format!("Ошибка сериализации манифеста: {err}"));
                return;
            }
        };

        let Some(ref sess) = self.session else {
            self.emit_error("Нет подключения к relay — отзыв не отправлен");
            self.publish_snapshot();
            return;
        };
        if let Err(err) = sess.try_send(WireMessage::RevokeDeviceMsg {
            revoke,
            wrapped_keys,
            manifest_blob: manifest_bytes,
        }) {
            tracing::warn!(error = %err, "Failed queueing RevokeDeviceMsg");
            self.emit_error("Не удалось отправить отзыв устройства: канал переполнен или закрыт");
            self.publish_snapshot();
            return;
        }

        self.secrets
            .upsert_group_key(new_group_key.key_epoch, &new_group_key.key);
        self.sync_shared_group_key(true);
        self.apply_updated_manifest(manifest);
        self.replay_guard.clear_sender(target_pk);
        self.save_secrets_if_persisted();

        self.announce_local_presence_if_connected();
        self.emit_toast("Доступ устройства отозван, ключ комнаты обновлён");
        self.publish_snapshot();
    }

    fn handle_incoming_revoke(
        &mut self,
        revoke: RevokeDevice,
        wrapped_keys: Vec<WrappedGroupKey>,
        manifest_blob: Bytes,
    ) {
        let Some(ref room) = self.room else {
            return;
        };
        if revoke.room_id != room.room_id() || revoke.verify(&wrapped_keys).is_err() {
            tracing::warn!("Rejected invalid RevokeDeviceMsg");
            return;
        }
        let Ok(manifest) = serde_json::from_slice::<RoomManifest>(&manifest_blob) else {
            return;
        };
        if manifest.room_id != room.room_id()
            || manifest.verify().is_err()
            || !manifest.is_revoked(&revoke.target_device_pk)
        {
            return;
        }

        if revoke.target_device_pk == self.device_identity.device_pk
            || manifest.is_revoked(&self.device_identity.device_pk)
        {
            self.apply_updated_manifest(manifest);
            self.config.enabled = false;
            self.sync_config_and_save();
            self.disconnect_cleanly("Доступ этого устройства отозван", "revoked");
            self.emit_error("Доступ этого устройства отозван");
            self.publish_snapshot();
            return;
        }

        if let Some(my_wrapped) = wrapped_keys
            .iter()
            .find(|wk| wk.recipient_device_pk == self.device_identity.device_pk)
            && let Ok(new_gk) = unwrap_group_key(
                room.room_id(),
                revoke.new_key_epoch,
                &self.device_identity,
                my_wrapped,
            )
        {
            self.secrets.upsert_group_key(new_gk.key_epoch, &new_gk.key);
            self.sync_shared_group_key(true);
        }

        self.apply_updated_manifest(manifest);
        self.replay_guard.clear_sender(revoke.target_device_pk);
        self.save_secrets_if_persisted();
        self.announce_local_presence_if_connected();
        self.publish_snapshot();
    }

    fn handle_incoming_sync_manifest(
        &mut self,
        manifest_seq: u64,
        manifest_blob: Bytes,
        wrapped_keys: Vec<WrappedGroupKey>,
        wrapped_keys_sig: Option<Sig64>,
        register_device: Option<RegisterDevice>,
    ) {
        let room_id = match self.room {
            Some(ref r) => r.room_id(),
            None => return,
        };

        if verify_sync_wrapped_keys(
            room_id,
            manifest_seq,
            &wrapped_keys,
            wrapped_keys_sig.as_ref(),
        )
        .is_err()
        {
            tracing::warn!("Rejected SyncManifest with invalid wrapped_keys_sig");
            return;
        }

        let mut adopted_without_self = false;
        if !manifest_blob.is_empty()
            && let Ok(manifest) = serde_json::from_slice::<RoomManifest>(&manifest_blob)
            && manifest.room_id == room_id
            && manifest.manifest_seq == manifest_seq
            && manifest.verify().is_ok()
        {
            let local_seq = self
                .secrets
                .room_manifest
                .as_ref()
                .map(|m| m.manifest_seq)
                .unwrap_or(0);
            if manifest.manifest_seq >= local_seq {
                if let Some(my_wrapped) = wrapped_keys
                    .iter()
                    .find(|wk| wk.recipient_device_pk == self.device_identity.device_pk)
                {
                    let target_epoch = manifest.min_key_epoch.max(1);
                    if let Ok(gk) = unwrap_group_key(
                        room_id,
                        target_epoch,
                        &self.device_identity,
                        my_wrapped,
                    ) {
                        self.secrets.upsert_group_key(gk.key_epoch, &gk.key);
                        self.sync_shared_group_key(true);
                        self.save_secrets_if_persisted();
                        self.announce_local_presence_if_connected();
                    }
                }
                let adopt = manifest.manifest_seq > local_seq
                    || should_adopt_equal_seq_manifest(
                        self.secrets.room_manifest.as_ref(),
                        &manifest,
                        self.device_identity.device_pk,
                    );
                if adopt {
                    let self_listed = manifest
                        .trusted_devices
                        .iter()
                        .any(|d| d.device_pk == self.device_identity.device_pk);
                    let self_revoked = manifest.is_revoked(&self.device_identity.device_pk);
                    adopted_without_self = !self_listed && !self_revoked;
                    self.apply_updated_manifest(manifest);
                    self.save_secrets_if_persisted();
                }
            }
        }

        if adopted_without_self
            && let Some(ref room_obj) = self.room
            && let Some(ref cert) = self.secrets.device_cert
            && let Ok(reg) = room_obj.sign_register_device(
                self.device_identity.device_pk,
                cert.clone(),
                cert.issued_at_ms,
            )
        {
            self.broadcast_sync_manifest(Some(reg), Vec::new(), None);
        }

        if let Some(reg) = register_device
            && reg.room_id == room_id
            && !self.revoked_pks.contains(&reg.device_pk)
            && reg.verify().is_ok()
            && self.is_manifest_merger_leader()
            && let Some(mut manifest) = self.secrets.room_manifest.clone()
            && let Some(ref room_id_obj) = self.room
        {
            let (name, kind) = self
                .online_devices
                .iter()
                .find(|d| d.device_pk == reg.device_pk)
                .map(|d| (d.device_name.clone(), d.device_kind))
                .unwrap_or_else(|| ("Noctune".to_string(), DeviceKind::Unknown));
            let now_ms = Utc::now().timestamp_millis();
            if let Ok(changed) =
                manifest.fold_register_device(room_id_obj, &reg, name, kind, now_ms)
                && (changed || reg.device_pk != self.device_identity.device_pk)
            {
                let mut out_wrapped = Vec::new();
                let mut out_sig = None;
                if let Some((cur_epoch, cur_key_bytes)) = self.secrets.latest_group_key()
                    && cur_epoch >= manifest.min_key_epoch
                {
                    let cur_gk = GroupKey::from_bytes(cur_epoch, *cur_key_bytes);
                    if let Ok(wk) = wrap_group_key_for_device(room_id, &cur_gk, reg.device_pk) {
                        out_wrapped.push(wk);
                        out_sig = room_id_obj
                            .sign_sync_wrapped_keys(manifest.manifest_seq, &out_wrapped)
                            .ok();
                    }
                }
                if changed || !out_wrapped.is_empty() {
                    let had_wrapped = !out_wrapped.is_empty();
                    self.apply_updated_manifest(manifest);
                    self.save_secrets_if_persisted();
                    self.broadcast_sync_manifest(None, out_wrapped, out_sig);
                    if had_wrapped {
                        self.announce_local_presence_if_connected();
                    }
                }
            }
        }
        self.publish_snapshot();
    }

    fn is_manifest_merger_leader(&self) -> bool {
        let my_pk = self.device_identity.device_pk;
        let Some(ref manifest) = self.secrets.room_manifest else {
            return false;
        };
        let self_is_trusted = manifest
            .trusted_devices
            .iter()
            .any(|td| td.device_pk == my_pk && !self.revoked_pks.contains(&td.device_pk));
        if !self_is_trusted {
            return false;
        }
        let trusted_set: HashSet<PubKey32> = manifest
            .trusted_devices
            .iter()
            .map(|td| td.device_pk)
            .filter(|pk| !self.revoked_pks.contains(pk))
            .collect();
        self.online_devices
            .iter()
            .filter(|d| !d.is_sleeping && trusted_set.contains(&d.device_pk))
            .map(|d| d.device_pk)
            .min()
            .is_none_or(|min_pk| min_pk == my_pk)
    }

    fn reconcile_manifest_on_auth(&mut self, auth_ok: &AuthOkPayload) {
        let Some(ref room) = self.room else {
            return;
        };
        let Some(ref blob) = auth_ok.manifest_blob else {
            return;
        };
        let Ok(manifest) = serde_json::from_slice::<RoomManifest>(blob) else {
            return;
        };
        if manifest.room_id != room.room_id() || manifest.verify().is_err() {
            return;
        }
        let local_seq = self
            .secrets
            .room_manifest
            .as_ref()
            .map(|m| m.manifest_seq)
            .unwrap_or(0);
        let adopt = manifest.manifest_seq > local_seq
            || should_adopt_equal_seq_manifest(
                self.secrets.room_manifest.as_ref(),
                &manifest,
                self.device_identity.device_pk,
            );
        if adopt {
            self.apply_updated_manifest(manifest);
            self.save_secrets_if_persisted();
        }
    }

    fn sync_manifest_after_auth(&mut self, server_blob: Option<&Bytes>) {
        let Some(ref room) = self.room else {
            return;
        };
        let Some(ref cert) = self.secrets.device_cert else {
            return;
        };
        let server_manifest = server_blob
            .and_then(|b| serde_json::from_slice::<RoomManifest>(b).ok())
            .filter(|m| m.room_id == room.room_id() && m.verify().is_ok());
        let server_manifest_present = server_manifest.is_some();
        let server_seq = server_manifest
            .as_ref()
            .map(|m| m.manifest_seq)
            .unwrap_or(0);
        let server_listed = server_manifest.as_ref().is_some_and(|m| {
            m.trusted_devices
                .iter()
                .any(|d| d.device_pk == self.device_identity.device_pk)
        });

        let local_listed = self.secrets.room_manifest.as_ref().is_some_and(|m| {
            m.trusted_devices
                .iter()
                .any(|d| d.device_pk == self.device_identity.device_pk)
        });
        let local_seq = self
            .secrets
            .room_manifest
            .as_ref()
            .map(|m| m.manifest_seq)
            .unwrap_or(0);

        let register = if !local_listed || (server_manifest_present && !server_listed) {
            room.sign_register_device(
                self.device_identity.device_pk,
                cert.clone(),
                cert.issued_at_ms,
            )
            .ok()
        } else {
            None
        };

        if local_seq > server_seq || register.is_some() {
            self.broadcast_sync_manifest(register, Vec::new(), None);
        }
    }

    fn broadcast_sync_manifest(
        &self,
        register_device: Option<RegisterDevice>,
        wrapped_keys: Vec<WrappedGroupKey>,
        wrapped_keys_sig: Option<Sig64>,
    ) {
        let Some(ref sess) = self.session else {
            return;
        };
        let (manifest_seq, manifest_blob) = match self.secrets.room_manifest {
            Some(ref m) => match serde_json::to_vec(m) {
                Ok(v) => (m.manifest_seq, Bytes::from(v)),
                Err(_) => (0, Bytes::new()),
            },
            None => (0, Bytes::new()),
        };
        let _ = sess.try_send(WireMessage::SyncManifest {
            manifest_seq,
            manifest_blob,
            wrapped_keys,
            wrapped_keys_sig,
            register_device,
        });
    }

    fn apply_updated_manifest(&mut self, manifest: RoomManifest) {
        self.min_key_epoch = self.min_key_epoch.max(manifest.min_key_epoch).max(1);
        self.revoked_pks.clear();
        for pk in &manifest.revoked_pks {
            self.revoked_pks.insert(*pk);
        }
        self.secrets.room_manifest = Some(manifest);
    }

    fn send_recovery_claim(&self, server_generation: Uuid, last_epoch: u64) {
        let Some(ref room) = self.room else {
            return;
        };
        let Some(ref cert) = self.secrets.device_cert else {
            return;
        };
        let Some(ref sess) = self.session else {
            return;
        };
        let Ok(sig) = self.device_identity.sign_recovery_claim(
            room.room_id(),
            server_generation,
            last_epoch,
            self.local_state.last_user_action_ms,
            self.local_state.is_playing,
        ) else {
            return;
        };
        let _ = sess.try_send(WireMessage::RecoveryClaim {
            last_epoch,
            is_playing: self.local_state.is_playing,
            last_user_action_ms: self.local_state.last_user_action_ms,
            device_pk: self.device_identity.device_pk,
            cert: cert.clone(),
            sig,
        });
    }

    fn send_device_status_if_changed(&mut self) {
        let Some(ref sess) = self.session else {
            return;
        };
        let next = (
            self.app_backgrounded && !self.local_state.is_playing,
            self.local_state.volume.clamp(0.0, 1.0),
            self.local_state.muted,
            self.config.device_name.clone(),
        );
        if self.last_sent_status.as_ref() == Some(&next) {
            return;
        }
        let _ = sess.try_send(WireMessage::DeviceStatusUpdate {
            is_sleeping: next.0,
            volume: next.1,
            muted: next.2,
            device_name: next.3.clone(),
        });
        self.last_sent_status = Some(next);
    }

    fn publish_state_snapshot(&mut self) {
        let clock = self
            .local_state
            .to_playback_clock(self.now_server_ms_inner());
        let payload = E2ePayload::StateSnapshot {
            cmd_id: *Uuid::new_v4().as_bytes(),
            clock,
            queue_rev: self.local_state.queue_rev,
            active_item_id: self.local_state.active_item_id,
            current_track: self.local_state.current_track.clone(),
            context: self.local_state.context.clone(),
            shuffle: self.local_state.shuffle,
            smart_shuffle: self.local_state.smart_shuffle,
            repeat: self.local_state.repeat,
            dj_enabled: self.local_state.dj_enabled,
            volume: self.local_state.volume.clamp(0.0, 1.0),
            muted: self.local_state.muted,
            speed_pitch: self.local_state.speed_pitch,
            uncensor: self.local_state.uncensor.clone(),
        };
        self.send_e2e_realtime(&payload);
    }

    async fn send_queue_manifest_and_window(
        &mut self,
        manifest: &QueueManifest,
        window: Option<&QueueWindow>,
    ) {
        if self.session.as_ref().is_none_or(TransportSession::is_closed) {
            return;
        }
        let Ok(compressed) = encode_manifest_compressed(manifest) else {
            return;
        };
        if compressed.len() <= BULK_PAYLOAD_CAP_BYTES.min(BULK_COMPRESS_THRESHOLD_BYTES) {
            let payload = E2ePayload::QueueManifestCompressed {
                cmd_id: *Uuid::new_v4().as_bytes(),
                queue_rev: manifest.queue_rev,
                compressed_manifest: compressed,
            };
            if self.send_e2e_bulk_async(&payload).await
                && let Some(w) = window
            {
                let wp = E2ePayload::QueueWindowMsg {
                    cmd_id: *Uuid::new_v4().as_bytes(),
                    window: w.clone(),
                };
                self.send_e2e_bulk_async(&wp).await;
            }
            return;
        }

        let transfer_id = self.next_bulk_transfer_id;
        self.next_bulk_transfer_id = self.next_bulk_transfer_id.saturating_add(1);
        let Ok(chunks) = split_into_bulk_chunks(transfer_id, manifest.queue_rev, &compressed) else {
            return;
        };
        for chunk in chunks {
            let payload = E2ePayload::BulkChunkMsg {
                cmd_id: *Uuid::new_v4().as_bytes(),
                chunk,
            };
            if !self.send_e2e_bulk_async(&payload).await {
                tracing::warn!(
                    transfer_id,
                    queue_rev = manifest.queue_rev,
                    "Aborting chunked QueueManifest transfer after outbound send failure"
                );
                return;
            }
        }
        if let Some(w) = window {
            let wp = E2ePayload::QueueWindowMsg {
                cmd_id: *Uuid::new_v4().as_bytes(),
                window: w.clone(),
            };
            self.send_e2e_bulk_async(&wp).await;
        }
    }

    fn seal_e2e_envelope(&mut self, payload: &E2ePayload) -> Option<E2eEnvelope> {
        let room_id = self.room.as_ref()?.room_id();
        let (epoch, key_bytes) = self.secrets.latest_group_key()?;
        let group_key = GroupKey::from_bytes(epoch, *key_bytes);
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        self.secrets.persisted_last_seq = seq;
        self.sends_since_checkpoint = self.sends_since_checkpoint.saturating_add(1);
        if self.sends_since_checkpoint >= SEQ_CHECKPOINT_INTERVAL {
            self.persist_seq_checkpoint(false);
        }
        E2eEnvelope::seal(
            room_id,
            &group_key,
            self.device_identity.device_pk,
            self.playback_epoch(),
            seq,
            payload,
        )
        .ok()
    }

    fn send_e2e_realtime(&mut self, payload: &E2ePayload) -> bool {
        if self.session.as_ref().is_none_or(TransportSession::is_closed) {
            return false;
        }
        let Some(env) = self.seal_e2e_envelope(payload) else {
            return false;
        };
        let Some(ref sess) = self.session else {
            return false;
        };
        sess.try_send(WireMessage::StateRealtime(env)).is_ok()
    }

    fn send_e2e_critical(&mut self, payload: &E2ePayload) -> bool {
        if self.session.as_ref().is_none_or(TransportSession::is_closed) {
            return false;
        }
        let Some(env) = self.seal_e2e_envelope(payload) else {
            return false;
        };
        let Some(ref sess) = self.session else {
            return false;
        };
        sess.try_send(WireMessage::CommandCritical(env)).is_ok()
    }

    fn send_e2e_bulk(&mut self, payload: &E2ePayload) -> bool {
        if self.session.as_ref().is_none_or(TransportSession::is_closed) {
            return false;
        }
        let Some(env) = self.seal_e2e_envelope(payload) else {
            return false;
        };
        let Some(ref sess) = self.session else {
            return false;
        };
        sess.try_send(WireMessage::BulkTransfer(env)).is_ok()
    }

    async fn send_e2e_bulk_async(&mut self, payload: &E2ePayload) -> bool {
        if self.session.as_ref().is_none_or(TransportSession::is_closed) {
            return false;
        }
        let Some(env) = self.seal_e2e_envelope(payload) else {
            return false;
        };
        let Some(ref sess) = self.session else {
            return false;
        };
        match tokio::time::timeout(
            Duration::from_secs(5),
            sess.send(WireMessage::BulkTransfer(env)),
        )
        .await
        {
            Ok(Ok(())) => true,
            Ok(Err(err)) => {
                tracing::warn!(error = %err, "Failed sending bulk E2E frame");
                false
            }
            Err(_) => {
                tracing::warn!(
                    "Timed out waiting for outbound transport capacity for bulk E2E frame"
                );
                false
            }
        }
    }

    fn reset_session_state(&mut self, abort_reason: &str, clear_peer_state: bool) {
        self.recovery_in_progress = false;
        self.awaiting_recovery_commit = false;
        self.abort_all_pending_transfers(abort_reason);
        if clear_peer_state {
            self.online_devices.clear();
            self.peer_yt_gateways.clear();
            self.active_device_pk = None;
            self.last_sent_status = None;
            *self.shared.remote_clock.write() = None;
        }
    }

    fn fence_local_playback(&mut self, server_playback_epoch: u64) {
        if self.local_state.is_playing {
            self.awaiting_local_fence_pause = true;
            self.local_state.is_playing = false;
        }
        let (active_id, active_name) = self.active_device_id_and_name();
        let _ = self.event_tx.send(ConnectEngineEvent::SelfFencePause {
            server_playback_epoch,
            active_device_id: active_id,
            active_device_name: active_name,
        });
    }

    fn enter_device_sleep(&mut self) {
        self.sleeping_disconnected = true;
        self.connect_inflight_gen = None;
        self.reconnect_at = None;
        self.persist_seq_checkpoint(true);
        if let Some(sess) = self.session.take() {
            let _ = sess.try_send(WireMessage::DeviceSleep {
                device_pk: self.device_identity.device_pk,
            });
            sess.close();
        }
        self.reset_session_state("sleep", false);
        self.status_text = "Спящий режим (фон)".to_string();
    }

    fn disconnect_cleanly(&mut self, status: &str, abort_reason: &str) {
        self.connect_inflight_gen = None;
        self.reconnect_at = None;
        self.persist_seq_checkpoint(true);
        if let Some(sess) = self.session.take() {
            sess.close();
        }
        self.reset_session_state(abort_reason, true);
        self.status_text = status.to_string();
    }

    fn reconnect_after_config_change(&mut self) {
        self.reconnect_backoff.reset();
        self.reconnect_at = None;
        self.connect_inflight_gen = None;
        if let Some(sess) = self.session.take() {
            sess.close();
        }
        self.reset_session_state("config_changed", true);
        self.last_server_generation = None;
        if self.config.enabled && !self.sleeping_disconnected {
            self.maybe_connect_if_ready();
        }
    }

    fn maybe_connect_if_ready(&mut self) {
        if !self.config.enabled || self.sleeping_disconnected || self.session.is_some() {
            return;
        }
        if self.room.is_none() {
            self.status_text = "Не настроена комната".to_string();
            return;
        }
        self.start_connect();
    }

    fn start_connect(&mut self) {
        let Some(ref room) = self.room else {
            return;
        };
        let Some(ref cert) = self.secrets.device_cert else {
            return;
        };
        if self.revoked_pks.contains(&self.device_identity.device_pk) {
            self.status_text = "Доступ этого устройства отозван".to_string();
            return;
        }

        let connect_gen = self.next_connect_gen;
        self.next_connect_gen = self.next_connect_gen.saturating_add(1);
        self.connect_inflight_gen = Some(connect_gen);
        self.status_text = "Подключение...".to_string();

        let transport = Arc::clone(&self.transport);
        let room_id = room.room_id();
        let expected_relay_pk = if self.config.relay_mode.is_private() {
            self.config
                .pinned_relay_pk
                .as_deref()
                .and_then(|h| PubKey32::from_hex(h).ok())
        } else {
            None
        };
        let allow_tofu = self.config.relay_mode.is_private();
        let params = TransportConnectParams {
            room_id,
            device_identity: self.device_identity.clone(),
            device_cert: cert.clone(),
            device_name: self.config.device_name.clone(),
            device_kind: self.device_kind,
            capabilities: DeviceCapabilities::default(),
            last_playback_epoch: self.playback_epoch(),
            expected_relay_pk,
            allow_tofu,
        };
        let internal_tx = self.internal_tx.clone();
        tokio::spawn(async move {
            let res = match transport.resolve_assignment(room_id).await {
                Ok(assignment) => transport.connect(&assignment, params).await,
                Err(err) => Err(err),
            };
            let _ = internal_tx.send(InternalMsg::ConnectFinished {
                generation: connect_gen,
                result: res,
            });
        });
    }

    fn ensure_room_initialized(&mut self) {
        if self.room.is_some() {
            return;
        }
        let sync = CloudSyncConfig::load();
        if let Some(derived) = derive_room_secret_from_sync(&sync) {
            let _ = self.apply_new_room_secret(*derived, None);
            return;
        }
        if let Ok(room) = RoomIdentity::generate() {
            let _ = self.apply_new_room_secret(*room.room_secret(), None);
        }
    }

    fn apply_new_room_secret(
        &mut self,
        room_secret: [u8; 32],
        bundled: Option<(GroupKey, DeviceCert, RoomManifest)>,
    ) -> Result<()> {
        let room = RoomIdentity::from_secret(room_secret)?;
        let now_ms = Utc::now().timestamp_millis();

        self.secrets.clear_room();
        self.secrets.set_room_secret(&room_secret);

        let (group_key, cert, manifest) = match bundled {
            Some((gk, c, m)) => (gk, c, m),
            None => {
                let gk = room.initial_group_key()?;
                let c = room.sign_device_cert(self.device_identity.device_pk, now_ms)?;
                let m = RoomManifest::new_signed(
                    &room,
                    vec![TrustedDeviceEntry {
                        device_pk: self.device_identity.device_pk,
                        device_name: self.config.device_name.clone(),
                        device_kind: self.device_kind,
                        cert: c.clone(),
                        added_at_ms: now_ms,
                    }],
                    now_ms,
                )?;
                (gk, c, m)
            }
        };

        self.secrets.device_cert = Some(cert);
        self.secrets
            .upsert_group_key(group_key.key_epoch, &group_key.key);
        self.sync_shared_group_key(true);
        self.apply_updated_manifest(manifest);
        self.room = Some(room);
        self.replay_guard = ReplayGuard::new();
        self.bulk_assembler = BulkAssembler::new();
        self.playback_epoch_set(0);
        self.active_device_pk = None;
        self.last_server_generation = None;
        self.save_secrets_if_persisted();

        if let Some(ref r) = self.room {
            let relay_url = self
                .config
                .effective_ws_url()
                .unwrap_or_else(|| self.config.effective_coordinator_url());
            self.pairing_qr_uri = Some(encode_connect_pairing_uri(
                r.room_secret(),
                &relay_url,
                &self.config.device_name,
            ));
        }

        if self.config.enabled {
            self.reconnect_after_config_change();
        }
        Ok(())
    }

    fn apply_pairing_uri_relay(&mut self, relay_url: &str) {
        let Ok(incoming_ws) = normalize_relay_ws_url(relay_url) else {
            return;
        };
        let official_ws = normalize_relay_ws_url(&self.config.effective_coordinator_url()).ok();
        if official_ws.as_deref() == Some(incoming_ws.as_str()) {
            if self.config.relay_mode.is_private() {
                self.config.relay_mode = ConnectRelayMode::Official;
                self.sync_config_and_save();
            }
        } else {
            self.config.relay_mode = ConnectRelayMode::Private;
            self.config.set_private_relay_url(&incoming_ws);
            self.sync_config_and_save();
        }
    }

    fn start_spake2_host(&mut self) {
        self.cancel_spake2_session();
        self.ensure_room_initialized();
        let ws_transport = WsRelayTransport::new(self.config.clone())
            .with_persist_tofu_to_disk(self.persist_to_disk);
        let session_id = self.spake2_session_seq;
        let internal_tx = self.internal_tx.clone();
        tokio::spawn(async move {
            let res = ws_transport.pair_create_and_offer().await;
            let _ = internal_tx.send(InternalMsg::Spake2HostCreated {
                session_id,
                result: res,
            });
        });
    }

    fn spawn_spake2_host_poll(&mut self, session_id: u64, host_session: Spake2HostSession) {
        let Some(ref room) = self.room else {
            return;
        };
        let Some((gk_epoch, gk_bytes)) = self.secrets.latest_group_key() else {
            return;
        };
        let Some(ref manifest) = self.secrets.room_manifest else {
            return;
        };

        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        self.spake2_cancel_tx = Some(cancel_tx);

        let ws_transport = WsRelayTransport::new(self.config.clone())
            .with_persist_tofu_to_disk(self.persist_to_disk);
        let room_cloned = room.clone();
        let group_key = GroupKey::from_bytes(gk_epoch, *gk_bytes);
        let manifest_cloned = manifest.clone();
        let relay_ws_url = self
            .config
            .effective_ws_url()
            .unwrap_or_else(|| host_session.base_url.clone());
        let internal_tx = self.internal_tx.clone();

        tokio::spawn(async move {
            let result = loop {
                if *cancel_rx.borrow() {
                    let _ = ws_transport
                        .pair_abort(
                            &host_session.base_url,
                            &host_session.code,
                            &host_session.host_token,
                        )
                        .await;
                    return;
                }
                if Utc::now().timestamp_millis() >= host_session.expires_at_ms {
                    break Err(anyhow::anyhow!("Срок действия кода истёк"));
                }

                let poll_res = tokio::select! {
                    _ = cancel_rx.changed() => {
                        let _ = ws_transport
                            .pair_abort(
                                &host_session.base_url,
                                &host_session.code,
                                &host_session.host_token,
                            )
                            .await;
                        return;
                    }
                    r = ws_transport.pair_poll_once(&host_session) => r,
                };

                match poll_res {
                    Ok(poll) if poll.ready => {
                        break ws_transport
                            .pair_complete(
                                host_session,
                                &poll,
                                &room_cloned,
                                &group_key,
                                &relay_ws_url,
                                &manifest_cloned,
                            )
                            .await;
                    }
                    Ok(_) => {
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    }
                    Err(err) => {
                        break Err(err);
                    }
                }
            };
            let _ = internal_tx.send(InternalMsg::Spake2HostCompleted { session_id, result });
        });
    }

    fn cancel_spake2_session(&mut self) {
        self.spake2_session_seq = self.spake2_session_seq.saturating_add(1);
        if let Some(tx) = self.spake2_cancel_tx.take() {
            let _ = tx.send(true);
        }
        self.spake2_code = None;
        self.spake2_expires_at_ms = None;
    }

    fn start_spake2_join(&mut self, code: String) {
        let ws_transport = WsRelayTransport::new(self.config.clone())
            .with_persist_tofu_to_disk(self.persist_to_disk);
        let device = self.device_identity.clone();
        let name = self.config.device_name.clone();
        let kind = self.device_kind;
        let internal_tx = self.internal_tx.clone();
        tokio::spawn(async move {
            let res = ws_transport
                .pair_join_with_code(&code, &device, &name, kind)
                .await;
            let _ = internal_tx.send(InternalMsg::Spake2JoinCompleted { result: res });
        });
    }

    fn sync_config_and_save(&mut self) {
        let cfg = self.config.clone();
        *self.shared.config.write() = cfg.clone();
        self.transport.on_config_updated(&self.config);
        if self.persist_to_disk {
            self.config_save_gen = self.config_save_gen.saturating_add(1);
            let my_gen = self.config_save_gen;
            let io_lock = Arc::clone(&self.config_io_written_gen);
            tokio::task::spawn_blocking(move || {
                let mut written_gen = io_lock.lock().unwrap_or_else(|e| e.into_inner());
                if my_gen <= *written_gen {
                    return;
                }
                match save_connect_config(&cfg) {
                    Ok(()) => *written_gen = my_gen,
                    Err(err) => {
                        tracing::warn!(error = %err, "Failed saving connect_config.json");
                    }
                }
            });
        }
    }

    fn spawn_save_secrets(&mut self) -> Option<tokio::task::JoinHandle<()>> {
        if !self.persist_to_disk {
            return None;
        }
        self.secrets_save_gen = self.secrets_save_gen.saturating_add(1);
        let my_gen = self.secrets_save_gen;
        let secrets = self.secrets.clone();
        let io_lock = Arc::clone(&self.secrets_io_written_gen);
        Some(tokio::task::spawn_blocking(move || {
            let mut written_gen = io_lock.lock().unwrap_or_else(|e| e.into_inner());
            if my_gen <= *written_gen {
                return;
            }
            match save_connect_secrets(&secrets) {
                Ok(()) => *written_gen = my_gen,
                Err(err) => {
                    tracing::warn!(error = %err, "Failed saving ConnectSecretsBlob");
                }
            }
        }))
    }

    fn save_secrets_if_persisted(&mut self) {
        let _ = self.spawn_save_secrets();
    }

    fn persist_seq_checkpoint(&mut self, force: bool) {
        if !force && self.sends_since_checkpoint < SEQ_CHECKPOINT_INTERVAL {
            return;
        }
        self.sends_since_checkpoint = 0;
        self.save_secrets_if_persisted();
    }

    fn playback_epoch(&self) -> u64 {
        self.shared.playback_epoch.load(Ordering::Acquire)
    }

    fn playback_epoch_set(&mut self, epoch: u64) {
        self.session_version.playback_epoch = epoch;
        self.shared.playback_epoch.store(epoch, Ordering::Release);
    }

    fn now_server_ms_inner(&self) -> i64 {
        let offset = self.shared.server_clock_offset_ms.load(Ordering::Acquire);
        Utc::now().timestamp_millis().saturating_add(offset)
    }

    fn project_remote_pos_ms_inner(&self) -> Option<u64> {
        let clock = self.shared.remote_clock.read().clone()?;
        Some(clock.project_pos_ms(self.now_server_ms_inner()))
    }

    fn active_is_remote(&self) -> bool {
        self.active_device_pk
            .is_some_and(|pk| pk != self.device_identity.device_pk)
    }

    fn is_from_active_remote(&self, sender_pk: PubKey32) -> bool {
        sender_pk != self.device_identity.device_pk && self.active_device_pk == Some(sender_pk)
    }

    fn is_local_active_for_publish(&self) -> bool {
        self.session.is_some()
            && match self.active_device_pk {
                Some(pk) => pk == self.device_identity.device_pk,
                None => self.local_state.is_playing,
            }
    }

    fn lookup_device_name(&self, pk: PubKey32) -> String {
        if pk == self.device_identity.device_pk {
            return self.config.device_name.clone();
        }
        if let Some(d) = self.online_devices.iter().find(|d| d.device_pk == pk) {
            return d.device_name.clone();
        }
        if let Some(ref m) = self.secrets.room_manifest
            && let Some(d) = m.trusted_devices.iter().find(|d| d.device_pk == pk)
        {
            return d.device_name.clone();
        }
        "Устройство".to_string()
    }

    fn active_device_id_and_name(&self) -> (Option<String>, Option<String>) {
        match self.active_device_pk {
            Some(pk) => (Some(pk.to_hex()), Some(self.lookup_device_name(pk))),
            None => (None, None),
        }
    }

    fn emit_toast(&self, msg: impl Into<String>) {
        let _ = self.event_tx.send(ConnectEngineEvent::Toast(msg.into()));
    }

    fn emit_error(&mut self, msg: impl Into<String>) {
        let s = msg.into();
        self.last_error = Some(s.clone());
        let _ = self.event_tx.send(ConnectEngineEvent::Error(s));
    }

    fn sync_shared_group_key(&self, emit_event: bool) {
        let latest = self
            .secrets
            .latest_group_key()
            .map(|(epoch, key)| (epoch, *key));
        let changed = {
            let mut slot = self.shared.latest_group_key.write();
            if *slot != latest {
                *slot = latest;
                true
            } else {
                false
            }
        };
        if changed && emit_event && let Some((key_epoch, group_key)) = latest {
            let _ = self.event_tx.send(ConnectEngineEvent::GroupKeyChanged {
                key_epoch,
                group_key,
            });
        }
    }

    fn build_local_device_presence(&self) -> DevicePresence {
        DevicePresence {
            device_id: self.device_identity.device_id.clone(),
            device_name: self.config.device_name.clone(),
            device_kind: self.shared.device_kind,
            yt_gateway: self.local_yt_gateway.clone(),
        }
    }

    fn announce_local_presence_if_connected(&mut self) {
        if self.session.is_none() || self.sleeping_disconnected {
            return;
        }
        let presence = self.build_local_device_presence();
        let payload = E2ePayload::RemoteCommand {
            cmd_id: *Uuid::new_v4().as_bytes(),
            command: RemotePlaybackCmd::UpdateDevicePresence { presence },
        };
        self.send_e2e_critical(&payload);
    }

    fn prune_stale_peer_gateways(&mut self) {
        self.peer_yt_gateways.retain(|pk, _| {
            self.online_devices
                .iter()
                .any(|d| d.device_pk == *pk && !d.is_sleeping)
        });
    }

    fn handle_incoming_device_presence(&mut self, sender_pk: PubKey32, presence: DevicePresence) {
        if sender_pk == self.device_identity.device_pk {
            return;
        }
        let peer_is_online = self.online_devices.is_empty()
            || self
                .online_devices
                .iter()
                .any(|d| d.device_pk == sender_pk && !d.is_sleeping);
        if !peer_is_online {
            return;
        }
        if let Some(gw) = presence.yt_gateway.clone() {
            self.peer_yt_gateways.insert(sender_pk, gw);
        } else {
            self.peer_yt_gateways.remove(&sender_pk);
        }
        let _ = self
            .event_tx
            .send(ConnectEngineEvent::DevicePresenceUpdated {
                device_id: sender_pk.to_hex(),
                presence,
            });
        self.publish_snapshot();
    }

    fn publish_snapshot(&self) {
        let snap = build_snapshot(&SnapshotBuildCtx {
            config: &self.config,
            self_device_id: &self.device_identity.device_id,
            room: self.room.as_ref(),
            manifest: self.secrets.room_manifest.as_ref(),
            connected: self.session.is_some(),
            status_text: &self.status_text,
            active_device_pk: self.active_device_pk,
            online_devices: &self.online_devices,
            local_yt_gateway: self.local_yt_gateway.as_ref(),
            peer_yt_gateways: &self.peer_yt_gateways,
            pairing_qr_uri: self.pairing_qr_uri.as_deref(),
            spake2_code: self.spake2_code.as_deref(),
            spake2_expires_at_ms: self.spake2_expires_at_ms,
            last_error: self.last_error.as_deref(),
            local_state: Some(&self.local_state),
        });
        *self.shared.snapshot.write() = snap.clone();
        let _ = self
            .event_tx
            .send(ConnectEngineEvent::SnapshotChanged(snap));
    }
}

struct SnapshotBuildCtx<'a> {
    config: &'a ConnectConfig,
    self_device_id: &'a str,
    room: Option<&'a RoomIdentity>,
    manifest: Option<&'a RoomManifest>,
    connected: bool,
    status_text: &'a str,
    active_device_pk: Option<PubKey32>,
    online_devices: &'a [RoomDeviceInfo],
    local_yt_gateway: Option<&'a YtGatewayInfo>,
    peer_yt_gateways: &'a HashMap<PubKey32, YtGatewayInfo>,
    pairing_qr_uri: Option<&'a str>,
    spake2_code: Option<&'a str>,
    spake2_expires_at_ms: Option<i64>,
    last_error: Option<&'a str>,
    local_state: Option<&'a ConnectLocalState>,
}

fn build_snapshot(ctx: &SnapshotBuildCtx<'_>) -> ConnectUiSnapshot {
    let self_pk = PubKey32::from_hex(ctx.self_device_id).ok();
    let online_map: HashMap<PubKey32, &RoomDeviceInfo> =
        ctx.online_devices.iter().map(|d| (d.device_pk, d)).collect();

    let mut devices = Vec::new();
    let mut seen = HashSet::new();

    for d in ctx.online_devices {
        seen.insert(d.device_pk);
        let is_self = Some(d.device_pk) == self_pk;
        let (vol, muted) = if is_self && let Some(ls) = ctx.local_state {
            (ls.volume, ls.muted)
        } else {
            (d.volume, d.muted)
        };
        let yt_gateway = if is_self {
            ctx.local_yt_gateway
                .cloned()
                .or_else(|| d.yt_gateway.clone())
        } else if d.is_sleeping {
            None
        } else {
            ctx.peer_yt_gateways
                .get(&d.device_pk)
                .cloned()
                .or_else(|| d.yt_gateway.clone())
        };
        devices.push(ConnectDeviceUi {
            device_id: d.device_id.clone(),
            device_name: if is_self {
                ctx.config.device_name.clone()
            } else {
                d.device_name.clone()
            },
            device_kind: d.device_kind,
            is_active: ctx.active_device_pk == Some(d.device_pk),
            is_self,
            is_sleeping: d.is_sleeping,
            volume: vol,
            muted,
            online: true,
            yt_gateway,
        });
    }

    let mut trusted_devices = Vec::new();
    if let Some(m) = ctx.manifest {
        for entry in &m.trusted_devices {
            if m.is_revoked(&entry.device_pk) {
                continue;
            }
            let is_self = Some(entry.device_pk) == self_pk;
            trusted_devices.push(TrustedDeviceUi {
                device_id: entry.device_pk.to_hex(),
                device_name: if is_self {
                    ctx.config.device_name.clone()
                } else {
                    entry.device_name.clone()
                },
                device_kind: entry.device_kind,
                key_fingerprint: format_key_fingerprint(&entry.device_pk),
                issued_at_ms: entry.cert.issued_at_ms,
                is_self,
            });
            if !seen.contains(&entry.device_pk) {
                seen.insert(entry.device_pk);
                devices.push(ConnectDeviceUi {
                    device_id: entry.device_pk.to_hex(),
                    device_name: if is_self {
                        ctx.config.device_name.clone()
                    } else {
                        entry.device_name.clone()
                    },
                    device_kind: entry.device_kind,
                    is_active: ctx.active_device_pk == Some(entry.device_pk),
                    is_self,
                    is_sleeping: false,
                    volume: 1.0,
                    muted: false,
                    online: false,
                    yt_gateway: None,
                });
            }
        }
    }

    let target = match ctx.active_device_pk {
        Some(pk) if Some(pk) != self_pk => {
            let name = online_map
                .get(&pk)
                .map(|d| d.device_name.clone())
                .or_else(|| {
                    ctx.manifest.and_then(|m| {
                        m.trusted_devices
                            .iter()
                            .find(|d| d.device_pk == pk)
                            .map(|d| d.device_name.clone())
                    })
                })
                .unwrap_or_else(|| "Устройство".to_string());
            PlaybackTarget::Remote {
                device_id: pk.to_hex(),
                device_name: name,
            }
        }
        _ => PlaybackTarget::Local,
    };

    let (active_device_id, active_device_name, active_device_volume, active_device_muted) =
        match ctx.active_device_pk {
            Some(pk) if Some(pk) != self_pk => {
                let name = match &target {
                    PlaybackTarget::Remote { device_name, .. } => device_name.clone(),
                    PlaybackTarget::Local => ctx.config.device_name.clone(),
                };
                let (vol, muted) = online_map
                    .get(&pk)
                    .map(|d| (d.volume, d.muted))
                    .unwrap_or((1.0, false));
                (Some(pk.to_hex()), Some(name), vol, muted)
            }
            Some(_) | None => {
                let (vol, muted) = ctx
                    .local_state
                    .map(|ls| (ls.volume, ls.muted))
                    .unwrap_or((1.0, false));
                (
                    Some(ctx.self_device_id.to_string()),
                    Some(ctx.config.device_name.clone()),
                    vol,
                    muted,
                )
            }
        };

    ConnectUiSnapshot {
        enabled: ctx.config.enabled,
        connected: ctx.connected,
        relay_mode: ctx.config.relay_mode,
        coordinator_url: ctx.config.effective_coordinator_url(),
        private_relay_url: ctx.config.private_relay_url.clone(),
        status_text: ctx.status_text.to_string(),
        room_id: ctx.room.map(|r| r.room_id().to_hex()),
        self_device_id: ctx.self_device_id.to_string(),
        self_device_name: ctx.config.device_name.clone(),
        target,
        active_device_id,
        active_device_name,
        active_device_volume,
        active_device_muted,
        devices,
        trusted_devices,
        pairing_qr_uri: ctx.pairing_qr_uri.map(str::to_string),
        spake2_code: ctx.spake2_code.map(str::to_string),
        spake2_expires_at_ms: ctx.spake2_expires_at_ms,
        last_error: ctx.last_error.map(str::to_string),
    }
}

fn should_adopt_equal_seq_manifest(
    local: Option<&RoomManifest>,
    incoming: &RoomManifest,
    self_pk: PubKey32,
) -> bool {
    let Some(local_m) = local else {
        return true;
    };
    if incoming.manifest_seq != local_m.manifest_seq {
        return incoming.manifest_seq > local_m.manifest_seq;
    }
    if incoming.is_revoked(&self_pk) && !local_m.is_revoked(&self_pk) {
        return true;
    }
    if local_m.is_revoked(&self_pk) && !incoming.is_revoked(&self_pk) {
        return false;
    }
    match incoming
        .trusted_devices
        .len()
        .cmp(&local_m.trusted_devices.len())
    {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => {
            let inc_min = incoming.trusted_devices.iter().map(|d| d.device_pk).min();
            let loc_min = local_m.trusted_devices.iter().map(|d| d.device_pk).min();
            match (inc_min, loc_min) {
                (Some(a), Some(b)) if a != b => a < b,
                _ => incoming.room_sig.0 < local_m.room_sig.0,
            }
        }
    }
}

fn current_device_kind() -> DeviceKind {
    #[cfg(target_os = "android")]
    {
        DeviceKind::Android
    }
    #[cfg(target_os = "ios")]
    {
        DeviceKind::Ios
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        DeviceKind::Desktop
    }
}

async fn recv_session_opt(session: &mut Option<TransportSession>) -> Option<TransportEvent> {
    match session {
        Some(sess) => sess.recv().await,
        None => std::future::pending().await,
    }
}

async fn sleep_until_opt(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(t) => tokio::time::sleep_until(t).await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connect::transport::BoxFuture;
    use noctune_connect_proto::{RoomAssignment, RoomId, sign_room_assignment_with_key};
    use parking_lot::Mutex;

    struct MockTransport {
        next_conns: Mutex<std::collections::VecDeque<std::result::Result<TransportConnection, TransportConnectError>>>,
        room_id: RoomId,
    }

    impl MockTransport {
        fn new(room_id: RoomId, conn: TransportConnection) -> Self {
            let mut q = std::collections::VecDeque::new();
            q.push_back(Ok(conn));
            Self {
                next_conns: Mutex::new(q),
                room_id,
            }
        }

        fn with_connections(room_id: RoomId, conns: Vec<TransportConnection>) -> Self {
            Self {
                next_conns: Mutex::new(conns.into_iter().map(Ok).collect()),
                room_id,
            }
        }
    }

    impl ConnectTransport for MockTransport {
        fn kind(&self) -> &'static str {
            "mock"
        }

        fn resolve_assignment(
            &self,
            room_id: RoomId,
        ) -> BoxFuture<'_, std::result::Result<RoomAssignment, TransportConnectError>> {
            let expected_room = self.room_id;
            Box::pin(async move {
                let relay_sk = k256::schnorr::SigningKey::from_slice(&[7u8; 32])
                    .map_err(|e| TransportConnectError::Transient(e.to_string()))?;
                let relay_pk = PubKey32(relay_sk.verifying_key().to_bytes().into());
                sign_room_assignment_with_key(
                    &relay_sk,
                    expected_room.max(room_id).min(room_id),
                    "ws://127.0.0.1:8787/v1/ws".to_string(),
                    relay_pk,
                    1,
                    Utc::now().timestamp_millis() + 60_000,
                )
                .map_err(|e| TransportConnectError::Transient(e.to_string()))
            })
        }

        fn connect(
            &self,
            _assignment: &RoomAssignment,
            _params: TransportConnectParams,
        ) -> BoxFuture<'_, std::result::Result<TransportConnection, TransportConnectError>> {
            let res = self.next_conns.lock().pop_front().unwrap_or_else(|| {
                Err(TransportConnectError::Transient("no mock connection".to_string()))
            });
            Box::pin(async move { res })
        }
    }

    #[tokio::test]
    async fn engine_rejects_byzantine_pause_and_yield_and_handles_self_fence() {
        let room = RoomIdentity::generate().expect("room");
        let dev_a = DeviceIdentity::generate().expect("dev_a");
        let dev_b = DeviceIdentity::generate().expect("dev_b");
        let cert_a = room
            .sign_device_cert(dev_a.device_pk, 1_000)
            .expect("cert_a");
        let gk = room.initial_group_key().expect("gk");

        let mut secrets = ConnectSecretsBlob::default();
        secrets.device_identity = StoredDeviceIdentity::from_device_identity(&dev_a);
        secrets.set_room_secret(room.room_secret());
        secrets.device_cert = Some(cert_a);
        secrets.upsert_group_key(gk.key_epoch, &gk.key);

        let cfg = ConnectConfig {
            enabled: true,
            relay_mode: ConnectRelayMode::Private,
            private_relay_url: "ws://127.0.0.1:8787/v1/ws".to_string(),
            device_name: "Device A".to_string(),
            device_id: dev_a.device_id.clone(),
            ..Default::default()
        };

        let (session, in_tx, _out_rx, _close_rx) = TransportSession::in_memory_pair(32);
        let relay_pk = PubKey32([9u8; 32]);
        let conn = TransportConnection {
            auth_ok: AuthOkPayload {
                server_generation: Uuid::new_v4(),
                session_version: SessionVersion {
                    relay_epoch: 1,
                    playback_epoch: 3,
                    state_revision: 1,
                },
                active_device_pk: Some(dev_a.device_pk),
                devices: Vec::new(),
                latest_state: None,
                manifest_blob: None,
                wrapped_key: None,
                server_time_ms: Utc::now().timestamp_millis(),
            },
            relay_pk,
            tofu_newly_pinned_pk: None,
            session,
        };

        let transport = Arc::new(MockTransport::new(room.room_id(), conn));
        let (engine, mut events) = ConnectEngine::start_with_transport(cfg, secrets, transport, false);

        // Wait until connected
        tokio::time::timeout(Duration::from_secs(2), async {
            while let Some(ev) = events.recv().await {
                if let ConnectEngineEvent::SnapshotChanged(s) = ev
                    && s.connected
                {
                    break;
                }
            }
        })
        .await
        .expect("connected");

        // Send forged PauseAndYield with invalid signature -> MUST be ignored!
        let bad_cert = room.sign_device_cert(dev_b.device_pk, 1_000).expect("cert_b");
        let mut forged_proof = dev_b
            .sign_transfer_proof(
                room.room_id(),
                bad_cert,
                dev_b.device_pk,
                *Uuid::new_v4().as_bytes(),
                4,
                false,
            )
            .expect("proof");
        forged_proof.signer_sig.0[0] ^= 0xFF;

        in_tx
            .send(TransportEvent::Message(Box::new(
                WireMessage::PauseAndYield {
                    from_device_pk: dev_a.device_pk,
                    new_active_device_pk: dev_b.device_pk,
                    new_playback_epoch: 4,
                    proof: forged_proof,
                },
            )))
            .await
            .expect("send forged");

        // Now send RoomPresence showing dev_b became active at epoch 4 -> MUST trigger SelfFencePause!
        in_tx
            .send(TransportEvent::Message(Box::new(
                WireMessage::RoomPresence {
                    session_version: SessionVersion {
                        relay_epoch: 1,
                        playback_epoch: 4,
                        state_revision: 2,
                    },
                    active_device_pk: Some(dev_b.device_pk),
                    devices: Vec::new(),
                },
            )))
            .await
            .expect("send presence");

        let mut saw_self_fence = false;
        let _ = tokio::time::timeout(Duration::from_secs(2), async {
            while let Some(ev) = events.recv().await {
                assert!(
                    !matches!(ev, ConnectEngineEvent::PauseAndYield { .. }),
                    "forged PauseAndYield must never emit PauseAndYield"
                );
                if matches!(ev, ConnectEngineEvent::SelfFencePause { .. }) {
                    saw_self_fence = true;
                    break;
                }
            }
        })
        .await;
        assert!(saw_self_fence);
        engine.shutdown();
    }

    #[tokio::test]
    async fn relay_restart_preserves_last_epoch_in_recovery_claim_and_skips_reload_on_commit() {
        let room = RoomIdentity::generate().expect("room");
        let dev_a = DeviceIdentity::generate().expect("dev_a");
        let cert_a = room
            .sign_device_cert(dev_a.device_pk, 1_000)
            .expect("cert_a");
        let gk = room.initial_group_key().expect("gk");

        let mut secrets = ConnectSecretsBlob::default();
        secrets.device_identity = StoredDeviceIdentity::from_device_identity(&dev_a);
        secrets.set_room_secret(room.room_secret());
        secrets.device_cert = Some(cert_a);
        secrets.upsert_group_key(gk.key_epoch, &gk.key);

        let cfg = ConnectConfig {
            enabled: true,
            relay_mode: ConnectRelayMode::Private,
            private_relay_url: "ws://127.0.0.1:8787/v1/ws".to_string(),
            device_name: "Device A".to_string(),
            device_id: dev_a.device_id.clone(),
            ..Default::default()
        };

        let (sess1, in_tx1, _out_rx1, _close_rx1) = TransportSession::in_memory_pair(32);
        let (sess2, in_tx2, mut out_rx2, _close_rx2) = TransportSession::in_memory_pair(32);
        let relay_pk = PubKey32([9u8; 32]);
        let gen1 = Uuid::new_v4();
        let gen2 = Uuid::new_v4();

        let conn1 = TransportConnection {
            auth_ok: AuthOkPayload {
                server_generation: gen1,
                session_version: SessionVersion {
                    relay_epoch: 1,
                    playback_epoch: 5,
                    state_revision: 1,
                },
                active_device_pk: Some(dev_a.device_pk),
                devices: Vec::new(),
                latest_state: None,
                manifest_blob: None,
                wrapped_key: None,
                server_time_ms: Utc::now().timestamp_millis(),
            },
            relay_pk,
            tofu_newly_pinned_pk: None,
            session: sess1,
        };
        let conn2 = TransportConnection {
            auth_ok: AuthOkPayload {
                server_generation: gen2,
                session_version: SessionVersion {
                    relay_epoch: 1,
                    playback_epoch: 0,
                    state_revision: 0,
                },
                active_device_pk: None,
                devices: Vec::new(),
                latest_state: None,
                manifest_blob: None,
                wrapped_key: None,
                server_time_ms: Utc::now().timestamp_millis(),
            },
            relay_pk,
            tofu_newly_pinned_pk: None,
            session: sess2,
        };

        let transport = Arc::new(MockTransport::with_connections(
            room.room_id(),
            vec![conn1, conn2],
        ));
        let (engine, mut events) = ConnectEngine::start_with_transport(cfg, secrets, transport, false);

        tokio::time::timeout(Duration::from_secs(2), async {
            while let Some(ev) = events.recv().await {
                if let ConnectEngineEvent::SnapshotChanged(s) = ev
                    && s.connected
                {
                    break;
                }
            }
        })
        .await
        .expect("connected 1");

        // Mark local playback active, then simulate relay restart drop + reconnect
        let ls = ConnectLocalState {
            is_playing: true,
            position_ms: 12_345,
            ..Default::default()
        };
        engine.update_local_state(ls);
        tokio::time::sleep(Duration::from_millis(50)).await;

        in_tx1
            .send(TransportEvent::Closed {
                reason: "relay_restart".to_string(),
            })
            .await
            .expect("close 1");

        // Wait for RecoveryClaim on conn2 (must carry last_epoch == 5 and NO TransferBegin!)
        let mut saw_recovery_claim = false;
        tokio::time::timeout(Duration::from_secs(3), async {
            while let Some(msg) = out_rx2.recv().await {
                assert!(
                    !matches!(msg, WireMessage::TransferBegin { .. }),
                    "must not send TransferBegin on relay restart before RecoveryWindow"
                );
                if let WireMessage::RecoveryClaim {
                    last_epoch,
                    is_playing,
                    ..
                } = msg
                {
                    assert_eq!(last_epoch, 5);
                    assert!(is_playing);
                    saw_recovery_claim = true;
                    break;
                }
            }
        })
        .await
        .expect("recovery claim timeout");
        assert!(saw_recovery_claim);

        // Simulate Relay awarding RecoveryWon + TransferCommit(transfer_id = 0)
        in_tx2
            .send(TransportEvent::Message(Box::new(WireMessage::RecoveryWon {
                new_playback_epoch: 6,
                losing_device_pks: Vec::new(),
            })))
            .await
            .expect("send RecoveryWon");
        in_tx2
            .send(TransportEvent::Message(Box::new(
                WireMessage::TransferCommit {
                    transfer_id: 0,
                    new_active_device_pk: dev_a.device_pk,
                    new_playback_epoch: 6,
                    start_pos_ms: None,
                },
            )))
            .await
            .expect("send TransferCommit");

        let mut saw_yield_broadcast = false;
        tokio::time::timeout(Duration::from_secs(2), async {
            while let Some(msg) = out_rx2.recv().await {
                if let WireMessage::RecoveryYieldBroadcast {
                    new_playback_epoch, ..
                } = msg
                {
                    assert_eq!(new_playback_epoch, 6);
                    saw_yield_broadcast = true;
                    break;
                }
            }
        })
        .await
        .expect("yield broadcast");
        assert!(saw_yield_broadcast);

        // Verify TransferCommitted is NOT emitted for recovery winner (no audio restart/reload!)
        let mut saw_request_manifest = false;
        let _ = tokio::time::timeout(Duration::from_millis(250), async {
            while let Some(ev) = events.recv().await {
                assert!(
                    !matches!(ev, ConnectEngineEvent::TransferCommitted { .. }),
                    "recovery winner must not emit TransferCommitted"
                );
                if matches!(ev, ConnectEngineEvent::RequestLocalQueueManifest { .. }) {
                    saw_request_manifest = true;
                }
            }
        })
        .await;
        assert!(saw_request_manifest);
        engine.shutdown();
    }

    #[tokio::test]
    async fn transfer_commit_projects_position_before_clearing_remote_clock_and_freeze_abort_keeps_active()
    {
        let room = RoomIdentity::generate().expect("room");
        let dev_a = DeviceIdentity::generate().expect("dev_a");
        let dev_b = DeviceIdentity::generate().expect("dev_b");
        let cert_a = room.sign_device_cert(dev_a.device_pk, 1_000).expect("cert_a");
        let cert_b = room.sign_device_cert(dev_b.device_pk, 1_000).expect("cert_b");
        let gk = room.initial_group_key().expect("gk");

        let mut secrets = ConnectSecretsBlob::default();
        secrets.device_identity = StoredDeviceIdentity::from_device_identity(&dev_a);
        secrets.set_room_secret(room.room_secret());
        secrets.device_cert = Some(cert_a);
        secrets.upsert_group_key(gk.key_epoch, &gk.key);

        let cfg = ConnectConfig {
            enabled: true,
            relay_mode: ConnectRelayMode::Private,
            private_relay_url: "ws://127.0.0.1:8787/v1/ws".to_string(),
            device_name: "Device A".to_string(),
            device_id: dev_a.device_id.clone(),
            ..Default::default()
        };

        let (session, in_tx, _out_rx, _close_rx) = TransportSession::in_memory_pair(32);
        let relay_pk = PubKey32([9u8; 32]);
        let now_ms = Utc::now().timestamp_millis();
        let conn = TransportConnection {
            auth_ok: AuthOkPayload {
                server_generation: Uuid::new_v4(),
                session_version: SessionVersion {
                    relay_epoch: 1,
                    playback_epoch: 2,
                    state_revision: 1,
                },
                active_device_pk: Some(dev_b.device_pk),
                devices: Vec::new(),
                latest_state: None,
                manifest_blob: None,
                wrapped_key: None,
                server_time_ms: now_ms,
            },
            relay_pk,
            tofu_newly_pinned_pk: None,
            session,
        };

        let transport = Arc::new(MockTransport::new(room.room_id(), conn));
        let (engine, mut events) = ConnectEngine::start_with_transport(cfg, secrets, transport, false);

        tokio::time::timeout(Duration::from_secs(2), async {
            while let Some(ev) = events.recv().await {
                if let ConnectEngineEvent::SnapshotChanged(s) = ev
                    && s.connected
                {
                    break;
                }
            }
        })
        .await
        .expect("connected");

        // Remote B sends a playing StateSnapshot anchored 2s ago at 10_000ms
        let state_env = E2eEnvelope::seal(
            room.room_id(),
            &gk,
            dev_b.device_pk,
            2,
            1,
            &E2ePayload::StateSnapshot {
                cmd_id: *Uuid::new_v4().as_bytes(),
                clock: PlaybackClock::new(10_000, now_ms - 2_000, 1.0, ClockState::Playing),
                queue_rev: 1,
                active_item_id: None,
                current_track: None,
                context: PlaybackContext::None,
                shuffle: false,
                smart_shuffle: false,
                repeat: RepeatModeWire::None,
                dj_enabled: false,
                volume: 1.0,
                muted: false,
                speed_pitch: 1.0,
                uncensor: None,
            },
        )
        .expect("seal state");
        in_tx
            .send(TransportEvent::Message(Box::new(WireMessage::StateRealtime(
                state_env,
            ))))
            .await
            .expect("send state");
        tokio::time::sleep(Duration::from_millis(50)).await;

        // TransferCommit with start_pos_ms = None MUST project >= 11_500ms before clearing remote_clock
        in_tx
            .send(TransportEvent::Message(Box::new(
                WireMessage::TransferCommit {
                    transfer_id: 7,
                    new_active_device_pk: dev_a.device_pk,
                    new_playback_epoch: 3,
                    start_pos_ms: None,
                },
            )))
            .await
            .expect("send commit");

        let projected = tokio::time::timeout(Duration::from_secs(2), async {
            while let Some(ev) = events.recv().await {
                if let ConnectEngineEvent::TransferCommitted {
                    projected_pos_ms, ..
                } = ev
                {
                    return projected_pos_ms;
                }
            }
            None
        })
        .await
        .expect("commit event");
        assert!(
            projected.is_some_and(|ms| ms >= 11_500),
            "expected projected_pos_ms >= 11500, got {projected:?}"
        );

        // Now FreezeAndYield followed by TransferAbort MUST keep active_device_pk as dev_a (Local)
        let proof = dev_b
            .sign_transfer_proof(
                room.room_id(),
                cert_b,
                dev_b.device_pk,
                *Uuid::new_v4().as_bytes(),
                4,
                false,
            )
            .expect("proof");
        in_tx
            .send(TransportEvent::Message(Box::new(
                WireMessage::FreezeAndYield {
                    transfer_id: 8,
                    from_device_pk: dev_a.device_pk,
                    expected_playback_epoch: 4,
                    proof,
                },
            )))
            .await
            .expect("freeze");
        in_tx
            .send(TransportEvent::Message(Box::new(
                WireMessage::TransferAbort {
                    transfer_id: 8,
                    reason: "target_disconnected".to_string(),
                },
            )))
            .await
            .expect("abort");
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(engine.playback_target(), PlaybackTarget::Local);
        engine.shutdown();
    }

    #[tokio::test]
    async fn sync_manifest_wraps_rotated_group_key_with_sig_for_newly_joined_device() {
        let room = RoomIdentity::generate().expect("room");
        let dev_a = DeviceIdentity::generate().expect("dev_a");
        let dev_c = DeviceIdentity::generate().expect("dev_c");
        let dev_d = DeviceIdentity::generate().expect("dev_d");
        let cert_a = room.sign_device_cert(dev_a.device_pk, 100).expect("cert_a");
        let cert_c = room.sign_device_cert(dev_c.device_pk, 100).expect("cert_c");
        let cert_d = room.sign_device_cert(dev_d.device_pk, 200).expect("cert_d");

        // Room starts at epoch 1, then revokes dev_c -> epoch 2
        let mut manifest_a = RoomManifest::new_signed(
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
                    device_pk: dev_c.device_pk,
                    device_name: "C".to_string(),
                    device_kind: DeviceKind::Android,
                    cert: cert_c,
                    added_at_ms: 100,
                },
            ],
            100,
        )
        .expect("manifest");
        let (_rev, gk2, _wrapped) = room
            .revoke_device_and_rotate(&mut manifest_a, dev_c.device_pk, 2, 150)
            .expect("rotate");

        // Start Engine A (leader holding gk2)
        let mut secrets_a = ConnectSecretsBlob::default();
        secrets_a.device_identity = StoredDeviceIdentity::from_device_identity(&dev_a);
        secrets_a.set_room_secret(room.room_secret());
        secrets_a.device_cert = Some(cert_a);
        secrets_a.upsert_group_key(gk2.key_epoch, &gk2.key);
        secrets_a.room_manifest = Some(manifest_a.clone());

        let cfg_a = ConnectConfig {
            enabled: true,
            relay_mode: ConnectRelayMode::Private,
            private_relay_url: "ws://127.0.0.1:8787/v1/ws".to_string(),
            device_name: "Device A".to_string(),
            device_id: dev_a.device_id.clone(),
            ..Default::default()
        };
        let (sess_a, in_tx_a, mut out_rx_a, _close_a) = TransportSession::in_memory_pair(32);
        let conn_a = TransportConnection {
            auth_ok: AuthOkPayload {
                server_generation: Uuid::new_v4(),
                session_version: SessionVersion {
                    relay_epoch: 1,
                    playback_epoch: 1,
                    state_revision: 1,
                },
                active_device_pk: Some(dev_a.device_pk),
                devices: Vec::new(),
                latest_state: None,
                manifest_blob: Some(Bytes::from(
                    serde_json::to_vec(&manifest_a).expect("ser manifest"),
                )),
                wrapped_key: None,
                server_time_ms: Utc::now().timestamp_millis(),
            },
            relay_pk: PubKey32([9u8; 32]),
            tofu_newly_pinned_pk: None,
            session: sess_a,
        };
        let (engine_a, mut events_a) = ConnectEngine::start_with_transport(
            cfg_a,
            secrets_a,
            Arc::new(MockTransport::new(room.room_id(), conn_a)),
            false,
        );
        tokio::time::timeout(Duration::from_secs(2), async {
            while let Some(ev) = events_a.recv().await {
                if let ConnectEngineEvent::SnapshotChanged(s) = ev
                    && s.connected
                {
                    break;
                }
            }
        })
        .await
        .expect("A connected");

        // Start Engine D (newly joined via QR/Cloud Sync AFTER revocation, only has gk1 initially)
        let gk1 = room.initial_group_key().expect("gk1");
        let mut secrets_d = ConnectSecretsBlob::default();
        secrets_d.device_identity = StoredDeviceIdentity::from_device_identity(&dev_d);
        secrets_d.set_room_secret(room.room_secret());
        secrets_d.device_cert = Some(cert_d.clone());
        secrets_d.upsert_group_key(gk1.key_epoch, &gk1.key);

        let cfg_d = ConnectConfig {
            enabled: true,
            relay_mode: ConnectRelayMode::Private,
            private_relay_url: "ws://127.0.0.1:8787/v1/ws".to_string(),
            device_name: "Device D".to_string(),
            device_id: dev_d.device_id.clone(),
            ..Default::default()
        };
        let (sess_d, in_tx_d, mut out_rx_d, _close_d) = TransportSession::in_memory_pair(32);
        let conn_d = TransportConnection {
            auth_ok: AuthOkPayload {
                server_generation: Uuid::new_v4(),
                session_version: SessionVersion {
                    relay_epoch: 1,
                    playback_epoch: 1,
                    state_revision: 1,
                },
                active_device_pk: Some(dev_a.device_pk),
                devices: Vec::new(),
                latest_state: None,
                manifest_blob: Some(Bytes::from(
                    serde_json::to_vec(&manifest_a).expect("ser manifest"),
                )),
                wrapped_key: None,
                server_time_ms: Utc::now().timestamp_millis(),
            },
            relay_pk: PubKey32([9u8; 32]),
            tofu_newly_pinned_pk: None,
            session: sess_d,
        };
        let (engine_d, mut events_d) = ConnectEngine::start_with_transport(
            cfg_d,
            secrets_d,
            Arc::new(MockTransport::new(room.room_id(), conn_d)),
            false,
        );

        // D sends SyncManifest with RegisterDevice -> forward to A
        let d_sync = tokio::time::timeout(Duration::from_secs(2), async {
            while let Some(msg) = out_rx_d.recv().await {
                if matches!(msg, WireMessage::SyncManifest { .. }) {
                    return msg;
                }
            }
            panic!("D did not send SyncManifest");
        })
        .await
        .expect("D sync");
        in_tx_a
            .send(TransportEvent::Message(Box::new(d_sync)))
            .await
            .expect("deliver D sync to A");

        // A must emit SyncManifest containing wrapped_keys for D + valid wrapped_keys_sig!
        let a_sync = tokio::time::timeout(Duration::from_secs(2), async {
            while let Some(msg) = out_rx_a.recv().await {
                if let WireMessage::SyncManifest {
                    ref wrapped_keys,
                    ref wrapped_keys_sig,
                    ..
                } = msg
                    && !wrapped_keys.is_empty()
                {
                    assert!(wrapped_keys_sig.is_some());
                    return msg;
                }
            }
            panic!("A did not wrap key for D");
        })
        .await
        .expect("A sync");

        in_tx_d
            .send(TransportEvent::Message(Box::new(a_sync)))
            .await
            .expect("deliver A sync to D");
        tokio::time::sleep(Duration::from_millis(50)).await;

        // Now A sends an epoch=2 E2E ClockSync -> D must decrypt it cleanly!
        let env2 = E2eEnvelope::seal(
            room.room_id(),
            &gk2,
            dev_a.device_pk,
            1,
            10,
            &E2ePayload::ClockSync {
                cmd_id: *Uuid::new_v4().as_bytes(),
                clock: PlaybackClock::new(42_000, Utc::now().timestamp_millis(), 1.0, ClockState::Playing),
            },
        )
        .expect("seal epoch 2");
        in_tx_d
            .send(TransportEvent::Message(Box::new(WireMessage::StateRealtime(
                env2,
            ))))
            .await
            .expect("send epoch 2 to D");

        let mut decrypted_epoch2 = false;
        let _ = tokio::time::timeout(Duration::from_secs(2), async {
            while let Some(ev) = events_d.recv().await {
                if let ConnectEngineEvent::RemoteClockUpdated { clock, .. } = ev
                    && clock.anchor_pos_ms == 42_000
                {
                    decrypted_epoch2 = true;
                    break;
                }
            }
        })
        .await;
        assert!(decrypted_epoch2, "Device D must decrypt epoch=2 after SyncManifest key wrap");

        engine_a.shutdown();
        engine_d.shutdown();
    }

    #[tokio::test]
    async fn sync_manifest_merger_leader_ignores_unregistered_joiner_with_smaller_pubkey() {
        let room = RoomIdentity::generate().expect("room");
        let mut keys = vec![
            DeviceIdentity::generate().expect("k0"),
            DeviceIdentity::generate().expect("k1"),
            DeviceIdentity::generate().expect("k2"),
        ];
        keys.sort_by_key(|d| d.device_pk);
        // Ensure unregistered joiner dev_d has strictly smaller pubkey than trusted dev_a & dev_b
        let dev_d = keys.remove(0);
        let dev_a = keys.remove(0);
        let dev_c = keys.remove(0);
        assert!(dev_d.device_pk < dev_a.device_pk);

        let cert_a = room.sign_device_cert(dev_a.device_pk, 100).expect("cert_a");
        let cert_c = room.sign_device_cert(dev_c.device_pk, 100).expect("cert_c");
        let cert_d = room.sign_device_cert(dev_d.device_pk, 200).expect("cert_d");

        let mut manifest_a = RoomManifest::new_signed(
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
                    device_pk: dev_c.device_pk,
                    device_name: "C".to_string(),
                    device_kind: DeviceKind::Android,
                    cert: cert_c,
                    added_at_ms: 100,
                },
            ],
            100,
        )
        .expect("manifest");
        let (_rev, gk2, _wrapped) = room
            .revoke_device_and_rotate(&mut manifest_a, dev_c.device_pk, 2, 150)
            .expect("rotate");

        let mut secrets_a = ConnectSecretsBlob::default();
        secrets_a.device_identity = StoredDeviceIdentity::from_device_identity(&dev_a);
        secrets_a.set_room_secret(room.room_secret());
        secrets_a.device_cert = Some(cert_a);
        secrets_a.upsert_group_key(gk2.key_epoch, &gk2.key);
        secrets_a.room_manifest = Some(manifest_a.clone());

        let online_both = vec![
            RoomDeviceInfo {
                device_pk: dev_d.device_pk,
                device_id: dev_d.device_id.clone(),
                device_name: "Device D".to_string(),
                device_kind: DeviceKind::Android,
                capabilities: DeviceCapabilities::default(),
                is_sleeping: false,
                volume: 1.0,
                muted: false,
                connected_at_ms: 200,
                yt_gateway: None,
            },
            RoomDeviceInfo {
                device_pk: dev_a.device_pk,
                device_id: dev_a.device_id.clone(),
                device_name: "Device A".to_string(),
                device_kind: DeviceKind::Desktop,
                capabilities: DeviceCapabilities::default(),
                is_sleeping: false,
                volume: 1.0,
                muted: false,
                connected_at_ms: 100,
                yt_gateway: None,
            },
        ];

        let cfg_a = ConnectConfig {
            enabled: true,
            relay_mode: ConnectRelayMode::Private,
            private_relay_url: "ws://127.0.0.1:8787/v1/ws".to_string(),
            device_name: "Device A".to_string(),
            device_id: dev_a.device_id.clone(),
            ..Default::default()
        };
        let (sess_a, in_tx_a, mut out_rx_a, _close_a) = TransportSession::in_memory_pair(32);
        let conn_a = TransportConnection {
            auth_ok: AuthOkPayload {
                server_generation: Uuid::new_v4(),
                session_version: SessionVersion {
                    relay_epoch: 1,
                    playback_epoch: 1,
                    state_revision: 1,
                },
                active_device_pk: Some(dev_a.device_pk),
                devices: online_both.clone(),
                latest_state: None,
                manifest_blob: Some(Bytes::from(
                    serde_json::to_vec(&manifest_a).expect("ser manifest"),
                )),
                wrapped_key: None,
                server_time_ms: Utc::now().timestamp_millis(),
            },
            relay_pk: PubKey32([9u8; 32]),
            tofu_newly_pinned_pk: None,
            session: sess_a,
        };
        let (engine_a, mut events_a) = ConnectEngine::start_with_transport(
            cfg_a,
            secrets_a,
            Arc::new(MockTransport::new(room.room_id(), conn_a)),
            false,
        );
        tokio::time::timeout(Duration::from_secs(2), async {
            while let Some(ev) = events_a.recv().await {
                if let ConnectEngineEvent::SnapshotChanged(s) = ev
                    && s.connected
                {
                    break;
                }
            }
        })
        .await
        .expect("A connected");

        // Unregistered joiner D (with smaller pubkey!) sends RegisterDevice
        let reg_d = room
            .sign_register_device(dev_d.device_pk, cert_d, 200)
            .expect("reg_d");
        in_tx_a
            .send(TransportEvent::Message(Box::new(WireMessage::SyncManifest {
                manifest_seq: manifest_a.manifest_seq,
                manifest_blob: Bytes::from(serde_json::to_vec(&manifest_a).expect("ser")),
                wrapped_keys: Vec::new(),
                wrapped_keys_sig: None,
                register_device: Some(reg_d),
            })))
            .await
            .expect("send reg_d to A");

        // A MUST NOT defer leadership to unregistered dev_d; A must wrap gk2 for dev_d!
        let a_sync = tokio::time::timeout(Duration::from_secs(2), async {
            while let Some(msg) = out_rx_a.recv().await {
                if let WireMessage::SyncManifest {
                    ref wrapped_keys,
                    ref wrapped_keys_sig,
                    ..
                } = msg
                    && !wrapped_keys.is_empty()
                {
                    assert!(wrapped_keys_sig.is_some());
                    return wrapped_keys.clone();
                }
            }
            panic!("A deferred leadership to unregistered dev_d and never wrapped gk2!");
        })
        .await
        .expect("A wrapped gk2");

        let unwrapped = unwrap_group_key(room.room_id(), 2, &dev_d, &a_sync[0]).expect("unwrap gk2");
        assert_eq!(*unwrapped.key, *gk2.key);

        engine_a.shutdown();
    }

    #[tokio::test]
    async fn connect_engine_options_speaker_kind_and_sleep_and_shutdown_delivers_device_sleep() {
        let relay = noctune_relay::spawn_relay(noctune_relay::RelayConfig {
            listen_addr: "127.0.0.1:0".to_string(),
            public_url: "ws://127.0.0.1:0/v1/ws".to_string(),
            max_conns_per_ip: 128,
            handshake_burst: 256,
            handshake_refill_per_sec: 256.0,
            ..noctune_relay::RelayConfig::default()
        })
        .await
        .expect("spawn_relay");

        let room = RoomIdentity::generate().expect("room");
        let peer_id = DeviceIdentity::generate().expect("peer id");
        let spk_id_obj = DeviceIdentity::generate().expect("spk id");
        let now_ms = Utc::now().timestamp_millis();
        let peer_cert = room.sign_device_cert(peer_id.device_pk, now_ms).expect("peer cert");
        let spk_cert = room.sign_device_cert(spk_id_obj.device_pk, now_ms).expect("spk cert");
        let gk = room.initial_group_key().expect("gk");
        let manifest = RoomManifest::new_signed(
            &room,
            vec![
                TrustedDeviceEntry {
                    device_pk: peer_id.device_pk,
                    device_name: "Peer Desktop".to_string(),
                    device_kind: DeviceKind::Desktop,
                    cert: peer_cert.clone(),
                    added_at_ms: now_ms,
                },
                TrustedDeviceEntry {
                    device_pk: spk_id_obj.device_pk,
                    device_name: "Living Room Speaker".to_string(),
                    device_kind: DeviceKind::Speaker,
                    cert: spk_cert.clone(),
                    added_at_ms: now_ms,
                },
            ],
            now_ms,
        )
        .expect("manifest");

        let mut peer_secrets = ConnectSecretsBlob::default();
        peer_secrets.device_identity = StoredDeviceIdentity::from_device_identity(&peer_id);
        peer_secrets.set_room_secret(room.room_secret());
        peer_secrets.device_cert = Some(peer_cert);
        peer_secrets.upsert_group_key(gk.key_epoch, &gk.key);
        peer_secrets.room_manifest = Some(manifest.clone());
        let peer_cfg = ConnectConfig {
            enabled: true,
            relay_mode: ConnectRelayMode::Private,
            private_relay_url: relay.http_url().to_string(),
            device_name: "Peer Desktop".to_string(),
            ..Default::default()
        };
        let (peer_engine, mut peer_events) = ConnectEngine::start_with_options(ConnectEngineOptions {
            config: peer_cfg,
            secrets: peer_secrets,
            coordinator_pk_override: Some(relay.relay_pk()),
            persist_to_disk: false,
            device_kind: Some(DeviceKind::Desktop),
        });

        let mut spk_secrets = ConnectSecretsBlob::default();
        spk_secrets.device_identity = StoredDeviceIdentity::from_device_identity(&spk_id_obj);
        spk_secrets.set_room_secret(room.room_secret());
        spk_secrets.device_cert = Some(spk_cert);
        spk_secrets.upsert_group_key(gk.key_epoch, &gk.key);
        spk_secrets.room_manifest = Some(manifest);
        let spk_cfg = ConnectConfig {
            enabled: true,
            relay_mode: ConnectRelayMode::Private,
            private_relay_url: relay.http_url().to_string(),
            device_name: "Living Room Speaker".to_string(),
            ..Default::default()
        };
        let (spk_engine, mut spk_events) = ConnectEngine::start_with_options(ConnectEngineOptions {
            config: spk_cfg,
            secrets: spk_secrets,
            coordinator_pk_override: Some(relay.relay_pk()),
            persist_to_disk: false,
            device_kind: Some(DeviceKind::Speaker),
        });
        let spk_id = spk_engine.self_device_id().to_string();

        // Wait until peer sees the speaker online with DeviceKind::Speaker
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let snap = peer_engine.snapshot();
                if snap.connected
                    && snap.devices.iter().any(|d| {
                        d.device_id == spk_id
                            && d.online
                            && d.device_kind == DeviceKind::Speaker
                            && !d.is_sleeping
                    })
                {
                    break;
                }
                if peer_events.recv().await.is_none() {
                    panic!("peer_events closed unexpectedly");
                }
            }
        })
        .await
        .expect("peer should see speaker online as DeviceKind::Speaker");

        // Ensure speaker snapshot is connected before graceful sleep shutdown
        tokio::time::timeout(Duration::from_secs(5), async {
            while !spk_engine.is_connected() {
                if spk_events.recv().await.is_none() {
                    break;
                }
            }
        })
        .await
        .expect("speaker connected");

        // sleep_and_shutdown sends DeviceSleep, drains & closes WS, publishes disconnected snapshot
        spk_engine.sleep_and_shutdown().await;
        assert!(!spk_engine.is_connected());

        // Peer must receive RoomPresence showing speaker offline/sleeping promptly!
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let snap = peer_engine.snapshot();
                if let Some(dev) = snap.devices.iter().find(|d| d.device_id == spk_id)
                    && (!dev.online || dev.is_sleeping)
                {
                    break;
                }
                if peer_events.recv().await.is_none() {
                    panic!("peer_events closed before observing speaker sleep");
                }
            }
        })
        .await
        .expect("peer should observe speaker offline/sleeping after sleep_and_shutdown");

        peer_engine.shutdown();
        relay.shutdown().await;
    }

    #[tokio::test]
    async fn independent_seq1_qr_or_synckey_manifests_converge_to_both_trusted_devices() {
        let relay = noctune_relay::spawn_relay(noctune_relay::RelayConfig {
            listen_addr: "127.0.0.1:0".to_string(),
            public_url: "ws://127.0.0.1:0/v1/ws".to_string(),
            max_conns_per_ip: 128,
            handshake_burst: 256,
            handshake_refill_per_sec: 256.0,
            ..noctune_relay::RelayConfig::default()
        })
        .await
        .expect("spawn_relay");

        let room = RoomIdentity::generate().expect("room");

        // Peer A starts with only room_secret -> initializes its own seq=1 manifest containing [A]
        let mut secrets_a = ConnectSecretsBlob::new_fresh().expect("secrets_a");
        secrets_a.set_room_secret(room.room_secret());
        let (engine_a, mut events_a) = ConnectEngine::start_with_options(ConnectEngineOptions {
            config: ConnectConfig {
                enabled: true,
                relay_mode: ConnectRelayMode::Private,
                private_relay_url: relay.http_url().to_string(),
                device_name: "Desktop A".to_string(),
                ..Default::default()
            },
            secrets: secrets_a,
            coordinator_pk_override: Some(relay.relay_pk()),
            persist_to_disk: false,
            device_kind: Some(DeviceKind::Desktop),
        });
        let id_a = engine_a.self_device_id().to_string();

        // Wait until A is connected and has uploaded its seq=1 manifest to the relay
        tokio::time::timeout(Duration::from_secs(5), async {
            while !engine_a.is_connected() {
                if events_a.recv().await.is_none() {
                    panic!("events_a closed");
                }
            }
        })
        .await
        .expect("A connected");
        tokio::time::sleep(Duration::from_millis(80)).await;

        // Speaker B also starts independently with only room_secret -> initializes its own seq=1
        // manifest containing [B] (exact QR/SyncKey bootstrap tie)
        let mut secrets_b = ConnectSecretsBlob::new_fresh().expect("secrets_b");
        secrets_b.set_room_secret(room.room_secret());
        let (engine_b, mut events_b) = ConnectEngine::start_with_options(ConnectEngineOptions {
            config: ConnectConfig {
                enabled: true,
                relay_mode: ConnectRelayMode::Private,
                private_relay_url: relay.http_url().to_string(),
                device_name: "Speaker B".to_string(),
                ..Default::default()
            },
            secrets: secrets_b,
            coordinator_pk_override: Some(relay.relay_pk()),
            persist_to_disk: false,
            device_kind: Some(DeviceKind::Speaker),
        });
        let id_b = engine_b.self_device_id().to_string();

        // Both engines MUST converge so trusted_devices on BOTH contains [A, B]!
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let sa = engine_a.snapshot();
                let sb = engine_b.snapshot();
                let a_has_both = sa.trusted_devices.iter().any(|d| d.device_id == id_a)
                    && sa.trusted_devices.iter().any(|d| d.device_id == id_b);
                let b_has_both = sb.trusted_devices.iter().any(|d| d.device_id == id_a)
                    && sb.trusted_devices.iter().any(|d| d.device_id == id_b);
                if a_has_both && b_has_both {
                    break;
                }
                tokio::select! {
                    ev = events_a.recv() => {
                        if ev.is_none() { panic!("events_a closed"); }
                    }
                    ev = events_b.recv() => {
                        if ev.is_none() { panic!("events_b closed"); }
                    }
                }
            }
        })
        .await
        .expect("both devices must converge into trusted_devices after seq=1 tie");

        // Also verify Speaker B appears with DeviceKind::Speaker in A's trusted_devices
        let sa = engine_a.snapshot();
        let sb = engine_b.snapshot();
        assert_eq!(sa.trusted_devices.len(), 2);
        assert_eq!(sb.trusted_devices.len(), 2);
        let b_in_a = sa
            .trusted_devices
            .iter()
            .find(|d| d.device_id == id_b)
            .expect("B in A trusted_devices");
        assert_eq!(b_in_a.device_kind, DeviceKind::Speaker);

        engine_a.shutdown();
        engine_b.shutdown();
        relay.shutdown().await;
    }

    #[tokio::test]
    async fn set_backgrounded_wakes_sleeping_engine_when_local_playback_resumes() {
        let relay = noctune_relay::spawn_relay(noctune_relay::RelayConfig {
            listen_addr: "127.0.0.1:0".to_string(),
            public_url: "ws://127.0.0.1:0/v1/ws".to_string(),
            max_conns_per_ip: 128,
            handshake_burst: 256,
            handshake_refill_per_sec: 256.0,
            ..noctune_relay::RelayConfig::default()
        })
        .await
        .expect("spawn_relay");

        let room = RoomIdentity::generate().expect("room");
        let mut secrets = ConnectSecretsBlob::new_fresh().expect("secrets");
        secrets.set_room_secret(room.room_secret());
        let (engine, mut _events) = ConnectEngine::start_with_options(ConnectEngineOptions {
            config: ConnectConfig {
                enabled: true,
                relay_mode: ConnectRelayMode::Private,
                private_relay_url: relay.http_url().to_string(),
                device_name: "iPhone".to_string(),
                ..Default::default()
            },
            secrets,
            coordinator_pk_override: Some(relay.relay_pk()),
            persist_to_disk: false,
            device_kind: Some(DeviceKind::Ios),
        });

        let wait_connected = |want: bool, label: &'static str| {
            let eng = &engine;
            async move {
                tokio::time::timeout(Duration::from_secs(4), async {
                    while eng.snapshot().connected != want {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                })
                .await
                .expect(label);
            }
        };

        wait_connected(true, "initial connect").await;

        // Background + idle enters DeviceSleep
        engine.set_backgrounded(true, false);
        wait_connected(false, "sleeps when backgrounded and idle").await;
        assert!(engine.snapshot().status_text.contains("Спящий режим"));

        // Resuming local playback while still backgrounded wakes Connect immediately
        engine.set_backgrounded(true, true);
        wait_connected(true, "wakes on local playback in background").await;

        engine.shutdown();
        relay.shutdown().await;
    }
}
