use anyhow::Result;
use bytes::Bytes;
use noctune_cache::ConnectConfig;
use noctune_connect_proto::{
    DeviceCapabilities, DeviceCert, DeviceIdentity, DeviceKind, PubKey32, RoomAssignment,
    RoomDeviceInfo, RoomId, SessionVersion, WireMessage, WrappedGroupKey,
};
use std::future::Future;
use std::pin::Pin;
use tokio::sync::{mpsc, watch};
use uuid::Uuid;

/// Boxed future alias so `ConnectTransport` stays object-safe without `async-trait`.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Parameters passed to `ConnectTransport::connect` for WS/direct room authentication.
#[derive(Debug, Clone)]
pub struct TransportConnectParams {
    pub room_id: RoomId,
    pub device_identity: DeviceIdentity,
    pub device_cert: DeviceCert,
    pub device_name: String,
    pub device_kind: DeviceKind,
    pub capabilities: DeviceCapabilities,
    pub last_playback_epoch: u64,
    /// Expected relay public key when already known or TOFU-pinned.
    pub expected_relay_pk: Option<PubKey32>,
    /// Whether this connection is using Private/TOFU mode (allows pinning first-seen relay key).
    pub allow_tofu: bool,
}

/// Decoded initial room state returned by the relay/peer upon successful authentication.
#[derive(Debug, Clone)]
pub struct AuthOkPayload {
    pub server_generation: Uuid,
    pub session_version: SessionVersion,
    pub active_device_pk: Option<PubKey32>,
    pub devices: Vec<RoomDeviceInfo>,
    pub latest_state: Option<Bytes>,
    pub manifest_blob: Option<Bytes>,
    pub wrapped_key: Option<WrappedGroupKey>,
    pub server_time_ms: i64,
}

/// Inbound event delivered by an active `TransportSession`.
#[derive(Debug, Clone)]
pub enum TransportEvent {
    Message(Box<WireMessage>),
    Closed { reason: String },
}

/// Bidirectional handle to an active authenticated transport connection.
pub struct TransportSession {
    outbound_tx: mpsc::Sender<WireMessage>,
    inbound_rx: mpsc::Receiver<TransportEvent>,
    close_tx: watch::Sender<bool>,
    closed_rx: watch::Receiver<bool>,
}

impl TransportSession {
    /// Construct a `TransportSession` from bounded outbound/inbound channels and a close watch.
    pub fn from_channels(
        outbound_tx: mpsc::Sender<WireMessage>,
        inbound_rx: mpsc::Receiver<TransportEvent>,
        close_tx: watch::Sender<bool>,
    ) -> Self {
        let (_closed_tx, closed_rx) = watch::channel(true);
        Self {
            outbound_tx,
            inbound_rx,
            close_tx,
            closed_rx,
        }
    }

    /// Construct a `TransportSession` with an explicit completion watch (`closed_rx`) signaled
    /// when the underlying transport loop has drained outbound frames, closed, and flushed.
    pub fn from_channels_with_closed(
        outbound_tx: mpsc::Sender<WireMessage>,
        inbound_rx: mpsc::Receiver<TransportEvent>,
        close_tx: watch::Sender<bool>,
        closed_rx: watch::Receiver<bool>,
    ) -> Self {
        Self {
            outbound_tx,
            inbound_rx,
            close_tx,
            closed_rx,
        }
    }

    /// Create an in-memory bidirectional `(TransportSession, peer_tx, peer_rx, close_rx)` tuple
    /// for unit/integration tests and local transports.
    pub fn in_memory_pair(
        buffer: usize,
    ) -> (
        Self,
        mpsc::Sender<TransportEvent>,
        mpsc::Receiver<WireMessage>,
        watch::Receiver<bool>,
    ) {
        let (out_tx, out_rx) = mpsc::channel(buffer.max(8));
        let (in_tx, in_rx) = mpsc::channel(buffer.max(8));
        let (close_tx, close_rx) = watch::channel(false);
        (
            Self::from_channels(out_tx, in_rx, close_tx),
            in_tx,
            out_rx,
            close_rx,
        )
    }

    pub async fn send(&self, msg: WireMessage) -> Result<()> {
        self.outbound_tx
            .send(msg)
            .await
            .map_err(|_| anyhow::anyhow!("transport outbound channel closed"))
    }

    pub fn try_send(&self, msg: WireMessage) -> Result<()> {
        self.outbound_tx
            .try_send(msg)
            .map_err(|err| anyhow::anyhow!("transport outbound try_send failed: {err}"))
    }

    pub async fn recv(&mut self) -> Option<TransportEvent> {
        self.inbound_rx.recv().await
    }

    pub fn close(&self) {
        let _ = self.close_tx.send(true);
    }

    /// Close the transport session and wait up to `timeout` for the transport loop to drain
    /// pending outbound messages, send the close frame, and flush. Returns immediately for
    /// in-memory test sessions or already-closed transports.
    pub async fn close_and_wait(&self, timeout: std::time::Duration) {
        self.close();
        if *self.closed_rx.borrow() {
            return;
        }
        let mut rx = self.closed_rx.clone();
        let _ = tokio::time::timeout(timeout, async move {
            loop {
                if *rx.borrow_and_update() {
                    break;
                }
                if rx.changed().await.is_err() {
                    break;
                }
            }
        })
        .await;
    }

    pub fn is_closed(&self) -> bool {
        *self.close_tx.borrow() || self.outbound_tx.is_closed()
    }
}

/// Authenticated transport connection returned by `ConnectTransport::connect`.
pub struct TransportConnection {
    pub auth_ok: AuthOkPayload,
    pub relay_pk: PubKey32,
    pub tofu_newly_pinned_pk: Option<PubKey32>,
    pub session: TransportSession,
}

/// Typed error produced during transport resolution or connection setup.
#[derive(Debug, Clone)]
pub enum TransportConnectError {
    /// Relay rejected authentication (e.g. `"revoked"`, `"room_full"`, `"invalid_cert"`).
    AuthRejected { code: String, message: String },
    /// Relay public key did not match pinned key or coordinator assignment.
    KeyMismatch(String),
    /// Configured official relay is unreachable or returned an error.
    OfficialUnavailable(String),
    /// Generic transient network/protocol failure.
    Transient(String),
}

impl std::fmt::Display for TransportConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AuthRejected { code, message } => write!(f, "auth rejected ({code}): {message}"),
            Self::KeyMismatch(msg)
            | Self::OfficialUnavailable(msg)
            | Self::Transient(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for TransportConnectError {}

/// Pluggable transport abstraction for Noctune Connect v2 (`WsRelayTransport`, future
/// `LanDirectTransport`, and future `YnisonBridge`).
pub trait ConnectTransport: Send + Sync {
    fn kind(&self) -> &'static str;

    fn on_config_updated(&self, _config: &ConnectConfig) {}

    fn resolve_assignment(
        &self,
        room_id: RoomId,
    ) -> BoxFuture<'_, std::result::Result<RoomAssignment, TransportConnectError>>;

    fn connect(
        &self,
        assignment: &RoomAssignment,
        params: TransportConnectParams,
    ) -> BoxFuture<'_, std::result::Result<TransportConnection, TransportConnectError>>;
}
