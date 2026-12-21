use thiserror::Error;

pub mod clock;
pub mod crypto;
pub mod envelope;
pub mod pairing;
pub mod queue;
pub mod replay;
mod serde_util;
pub mod spake2;
pub mod state;
pub mod url;
pub mod wire;

pub const PROTO_VERSION: u16 = 2;
pub const MAX_FRAME_BYTES: usize = 64 * 1024;
pub const BULK_COMPRESS_THRESHOLD_BYTES: usize = 40 * 1024;
pub const CHUNK_DATA_MAX: usize = 32 * 1024;
pub const MAX_DECOMPRESSED_BYTES: usize = 4 * 1024 * 1024;
pub const SEEN_CMD_TTL_MS: i64 = 120_000;
pub const SEEN_CMD_MAX_ENTRIES: usize = 4096;
pub const QUEUE_WINDOW_BEFORE: usize = 10;
pub const QUEUE_WINDOW_AFTER: usize = 30;
pub const PAIRING_TTL_SECS: u64 = 180;
pub const MAX_DEVICES_PER_ROOM: usize = 16;

pub const DOMAIN_ROOM_ASSIGNMENT: &[u8] = b"noctune-connect:v2:room-assignment";
pub const DOMAIN_DEVICE_CERT: &[u8] = b"noctune-connect:v2:device-cert";
pub const DOMAIN_AUTH_CHALLENGE: &[u8] = b"noctune-connect:v2:auth-challenge";
pub const DOMAIN_TRANSFER_PROOF: &[u8] = b"noctune-connect:v2:transfer-proof";
pub const DOMAIN_REVOKE_DEVICE: &[u8] = b"noctune-connect:v2:revoke-device";
pub const DOMAIN_ROOM_MANIFEST: &[u8] = b"noctune-connect:v2:room-manifest";
pub const DOMAIN_RECOVERY_PROOF: &[u8] = b"noctune-connect:v2:recovery-proof";
pub const DOMAIN_RECOVERY_CLAIM: &[u8] = b"noctune-connect:v2:recovery-claim";
pub const DOMAIN_REGISTER_DEVICE: &[u8] = b"noctune-connect:v2:register-device";

pub const HKDF_ROOM_SK_INFO: &[u8] = b"noctune-connect:v2:room-sk";
pub const HKDF_GROUP_KEY_INIT_INFO: &[u8] = b"noctune-connect:v2:group-key-init";
pub const HKDF_SYNC_DERIVE_SALT: &[u8] = b"noctune-connect:v2:derive-from-sync:v1";
pub const HKDF_KEY_WRAP_INFO: &[u8] = b"noctune-connect:v2:group-key-wrap";
pub const HKDF_SPAKE2_KEY_INFO: &[u8] = b"noctune-connect:v2:spake2-session-key";

#[derive(Debug, Error)]
pub enum ProtoError {
    #[error("crypto error: {0}")]
    Crypto(&'static str),
    #[error("invalid signature: {0}")]
    InvalidSignature(&'static str),
    #[error("invalid key length: expected {expected}, got {actual}")]
    InvalidKeyLength { expected: usize, actual: usize },
    #[error("hex decode error: {0}")]
    Hex(String),
    #[error("validation error: {0}")]
    Validation(String),
    #[error("replay rejected: {0}")]
    Replay(String),
    #[error("revoked device: {0}")]
    RevokedDevice(String),
    #[error("payload exceeds max size ({actual} > {max} bytes)")]
    PayloadTooLarge { actual: usize, max: usize },
    #[error("compression error: {0}")]
    Compression(String),
    #[error("queue revision mismatch: local {expected}, delta base {actual}")]
    QueueRevisionMismatch { expected: u64, actual: u64 },
    #[error("invalid relay URL: {0}")]
    InvalidUrl(String),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, ProtoError>;

pub use clock::{
    CLOCK_NOOP_DRIFT_MS, CLOCK_SNAP_DRIFT_MS, ClockState, ClockSyncAction, PlaybackClock,
};
pub use crypto::{
    DeviceCert, DeviceIdentity, GroupKey, OFFICIAL_COORDINATOR_PK, PubKey32, RegisterDevice,
    RevokeDevice, RoomId, RoomIdentity, RoomManifest, Sig64, TrustedDeviceEntry, WrappedGroupKey,
    derive_room_secret_from_sync, hash_wrapped_keys, hkdf_sha256, hkdf_sha256_array,
    official_coordinator_pk, sign_room_assignment_with_key, sync_wrapped_keys_digest,
    unwrap_group_key, verify_auth_challenge, verify_recovery_claim, verify_sync_wrapped_keys,
    wrap_group_key_for_device, wrap_group_key_for_devices,
};
pub use envelope::{
    ConnectUncensorPolicy, E2eEnvelope, E2eMsgKind, E2ePayload, Lane,
    MAX_CONNECT_UNCENSOR_ID_BYTES, MAX_CONNECT_UNCENSOR_MANIFEST_URLS,
    MAX_CONNECT_UNCENSOR_OVERRIDES, MAX_CONNECT_UNCENSOR_URL_BYTES, RemotePlaybackCmd,
    TransferProof, is_valid_catalog_track_id, is_valid_remote_uncensor_url,
};
pub use pairing::{
    ConnectPairingUri, PairingBundle, encode_connect_pairing_uri, parse_connect_pairing_uri,
};
pub use queue::{
    BULK_ASSEMBLER_MAX_INFLIGHT, BULK_ASSEMBLER_TTL_MS, BulkAssembler, BulkChunk,
    CompactAlbumMeta, CompactArtistMeta, CompactR128, CompactTrackMeta, PlaybackContext,
    PlaybackOriginWire, QueueDelta, QueueDeltaOp, QueueItemRef, QueueManifest, QueueWindow,
    QueueWindowTrack, RepeatModeWire, TrackSourceWire, WaveFiltersSnapshot,
    decode_manifest_compressed, encode_manifest_compressed, split_into_bulk_chunks,
};
pub use replay::ReplayGuard;
pub use spake2::{
    PairCreateResponse, PairJoinResponse, PairOkResponse, PairPollResponse, PairRequest,
    PairResultResponse, SPAKE2_ALPHABET, SPAKE2_M_COMPRESSED, SPAKE2_N_COMPRESSED, Spake2Initiator,
    Spake2Joiner, Spake2Keys, compute_confirm_a, compute_confirm_b, derive_spake2_generator,
    derive_spake2_w, format_spake2_code, generate_spake2_code, normalize_spake2_code,
    validate_sec1_compressed_point, verify_confirm_a, verify_confirm_b,
};
pub use state::{RoomAssignment, SessionVersion};
pub use url::{normalize_relay_http_url, normalize_relay_ws_url};
pub use wire::{
    DeviceCapabilities, DeviceKind, DevicePresence, RoomDeviceInfo, WireMessage, YtGatewayInfo,
};
