use std::collections::{BTreeMap, HashSet};
use std::net::IpAddr;

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use k256::elliptic_curve::rand_core::Rng;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::clock::PlaybackClock;
use crate::crypto::{
    DeviceCert, GroupKey, PubKey32, RoomId, Sig64, schnorr_verify_digest, transfer_proof_digest,
};
use crate::queue::{
    BulkChunk, CompactTrackMeta, PlaybackContext, QueueDelta, QueueWindow, RepeatModeWire,
};
use crate::wire::DevicePresence;
use crate::{PROTO_VERSION, ProtoError, Result, serde_util};

/// Three transport/replay priority lanes on a room WebSocket connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lane {
    Critical,
    Realtime,
    Bulk,
}

/// Wire message discriminator included inside the 88-byte E2E AAD.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u16)]
#[serde(rename_all = "snake_case")]
pub enum E2eMsgKind {
    StateSnapshot = 1,
    ClockSync = 2,
    QueueManifestCompressed = 3,
    BulkChunk = 4,
    QueueWindow = 5,
    RequestQueueManifest = 6,
    QueueDelta = 7,
    RemoteCommand = 8,
    TransferProof = 9,
}

impl E2eMsgKind {
    pub fn lane(self) -> Lane {
        match self {
            Self::StateSnapshot | Self::ClockSync => Lane::Realtime,
            Self::QueueManifestCompressed
            | Self::BulkChunk
            | Self::QueueWindow
            | Self::RequestQueueManifest => Lane::Bulk,
            Self::QueueDelta | Self::RemoteCommand | Self::TransferProof => Lane::Critical,
        }
    }

    pub fn as_u16(self) -> u16 {
        self as u16
    }
}

/// Cryptographic proof authorizing a playback transfer (`PauseAndYield` / `FreezeAndYield`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferProof {
    #[serde(with = "serde_util::hex16")]
    pub cmd_id: [u8; 16],
    pub room_id: RoomId,
    pub signer_device_pk: PubKey32,
    pub signer_cert: DeviceCert,
    pub target_device_pk: PubKey32,
    pub expected_playback_epoch: u64,
    pub issued_at_ms: i64,
    pub is_recovery: bool,
    pub signer_sig: Sig64,
}

impl TransferProof {
    /// Verify room membership, certificate authenticity, non-revocation of signer & target,
    /// playback epoch monotonicity, and signer Schnorr signature.
    /// Callers must additionally check `self.cmd_id` via `ReplayGuard::check_and_record_cmd_id`.
    pub fn verify(
        &self,
        my_room_id: RoomId,
        my_playback_epoch: u64,
        revoked_pks: &HashSet<PubKey32>,
    ) -> Result<()> {
        if self.room_id != my_room_id {
            return Err(ProtoError::Validation(
                "TransferProof room_id mismatch".to_string(),
            ));
        }
        if self.signer_cert.room_id != my_room_id || self.signer_cert.device_pk != self.signer_device_pk
        {
            return Err(ProtoError::Validation(
                "TransferProof signer_cert does not match room or signer".to_string(),
            ));
        }
        self.signer_cert.verify()?;

        if revoked_pks.contains(&self.signer_device_pk) {
            return Err(ProtoError::RevokedDevice(self.signer_device_pk.to_hex()));
        }
        if revoked_pks.contains(&self.target_device_pk) {
            return Err(ProtoError::RevokedDevice(self.target_device_pk.to_hex()));
        }

        let epoch_ok = if self.is_recovery {
            self.expected_playback_epoch >= my_playback_epoch
        } else {
            self.expected_playback_epoch > my_playback_epoch
        };
        if !epoch_ok {
            return Err(ProtoError::Validation(format!(
                "stale TransferProof expected_playback_epoch {} (local {}, is_recovery={})",
                self.expected_playback_epoch, my_playback_epoch, self.is_recovery
            )));
        }

        let digest = transfer_proof_digest(
            self.room_id,
            self.signer_device_pk,
            self.target_device_pk,
            self.expected_playback_epoch,
            self.issued_at_ms,
            &self.cmd_id,
            self.is_recovery,
        );
        schnorr_verify_digest(self.signer_device_pk, &digest, &self.signer_sig)
    }
}

pub const MAX_CONNECT_UNCENSOR_MANIFEST_URLS: usize = 16;
pub const MAX_CONNECT_UNCENSOR_URL_BYTES: usize = 2048;
pub const MAX_CONNECT_UNCENSOR_OVERRIDES: usize = 64;
pub const MAX_CONNECT_UNCENSOR_ID_BYTES: usize = 128;

fn deserialize_finite_f32<'de, D>(deserializer: D) -> std::result::Result<f32, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let val = f32::deserialize(deserializer)?;
    if !val.is_finite() {
        return Err(serde::de::Error::custom("expected finite f32 value"));
    }
    Ok(val)
}

fn is_disallowed_remote_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
                || v4.octets()[0] == 0
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_disallowed_remote_ip(IpAddr::V4(v4));
            }
            v6.is_unspecified()
                || v6.is_multicast()
                || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

/// Returns `true` if `raw` is a syntactically safe remote `http://` or `https://` URL
/// suitable for syncing over Noctune Connect (strictly rejects `file://`, local paths,
/// malformed hosts, and link-local/metadata/unspecified/multicast/broadcast IP literals).
pub fn is_valid_remote_uncensor_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_CONNECT_UNCENSOR_URL_BYTES {
        return false;
    }
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let Some(scheme_end) = trimmed.find("://") else {
        return false;
    };
    let scheme = &trimmed[..scheme_end];
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
        return false;
    }
    let rest = &trimmed[scheme_end + 3..];
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('\\') || authority.starts_with(':') {
        return false;
    }
    let host_port = authority.rsplit('@').next().unwrap_or("");
    if host_port.is_empty() || host_port.starts_with(':') {
        return false;
    }
    let host = if let Some(rest_v6) = host_port.strip_prefix('[') {
        let Some(end) = rest_v6.find(']') else {
            return false;
        };
        let after = &rest_v6[end + 1..];
        if !after.is_empty() && !after.starts_with(':') {
            return false;
        }
        &rest_v6[..end]
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    if host.is_empty() {
        return false;
    }
    if let Ok(ip) = host.parse::<IpAddr>()
        && is_disallowed_remote_ip(ip)
    {
        return false;
    }
    true
}

/// Returns `true` if `raw` is a bounded catalog track identifier (never a filesystem path).
pub fn is_valid_catalog_track_id(raw: &str) -> bool {
    let trimmed = raw.trim();
    !trimmed.is_empty()
        && trimmed.len() <= MAX_CONNECT_UNCENSOR_ID_BYTES
        && !trimmed
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '/' || c == '\\')
}

/// Sanitized controller Uncensor ("Original & Explicit versions") policy exchanged inside
/// E2E Connect payloads so target players (e.g. `noctune-speaker`) inherit the controller's
/// uncensor toggle, remote HTTP(S) replacement manifests, and Yandex catalog overrides
/// without ever sending or accepting local filesystem paths.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectUncensorPolicy {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub manifest_urls: Vec<String>,
    #[serde(default)]
    pub track_overrides: BTreeMap<String, String>,
}

impl ConnectUncensorPolicy {
    /// Produce a strictly validated copy: only `http(s)://` manifest URLs (deduplicated,
    /// max 16, max 2048 bytes each) and valid catalog track IDs (max 64, max 128 bytes each).
    pub fn sanitized(&self) -> Self {
        let mut manifest_urls = Vec::new();
        let mut seen_urls = HashSet::new();
        for raw in &self.manifest_urls {
            let trimmed = raw.trim();
            if is_valid_remote_uncensor_url(trimmed) && seen_urls.insert(trimmed.to_string()) {
                manifest_urls.push(trimmed.to_string());
                if manifest_urls.len() >= MAX_CONNECT_UNCENSOR_MANIFEST_URLS {
                    break;
                }
            }
        }
        let mut track_overrides = BTreeMap::new();
        for (src, dst) in &self.track_overrides {
            let k = src.trim();
            let v = dst.trim();
            if is_valid_catalog_track_id(k) && is_valid_catalog_track_id(v) {
                track_overrides.insert(k.to_string(), v.to_string());
                if track_overrides.len() >= MAX_CONNECT_UNCENSOR_OVERRIDES {
                    break;
                }
            }
        }
        Self {
            enabled: self.enabled,
            manifest_urls,
            track_overrides,
        }
    }
}

/// Remote playback facade commands forwarded encrypted over `CommandCritical`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum RemotePlaybackCmd {
    TogglePause,
    Play,
    Pause,
    Stop,
    Seek {
        position_ms: u64,
    },
    NextTrack,
    PrevTrack,
    SetVolume {
        #[serde(deserialize_with = "deserialize_finite_f32")]
        volume: f32,
    },
    SetMuted {
        muted: bool,
    },
    SetShuffle {
        shuffle: bool,
    },
    CycleShuffle {
        seed_hint: Option<u64>,
    },
    SetRepeat {
        repeat: RepeatModeWire,
    },
    PlayTrackList {
        /// Windowed track metadata (`[-10..+30]` around `start_index` for large lists,
        /// or full metadata for small lists).
        tracks: Vec<CompactTrackMeta>,
        /// Full ordered canonical track IDs when `tracks` is windowed to `[-10..+30]`.
        #[serde(default)]
        track_ids: Vec<String>,
        /// True when the full `QueueManifest` follows separately via `BulkTransfer`.
        #[serde(default)]
        manifest_pending: bool,
        start_index: usize,
        shuffle: bool,
        smart_shuffle: bool,
        dj_mix: bool,
        context: PlaybackContext,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        uncensor: Option<ConnectUncensorPolicy>,
    },
    JumpToQueueItem {
        queue_item_id: u64,
    },
    AddToQueue {
        track: CompactTrackMeta,
        next: bool,
    },
    RemoveFromQueue {
        queue_item_id: u64,
    },
    ClearUpcoming,
    RestoreUpcoming,
    MoveQueueItem {
        item_id: u64,
        after_item_id: Option<u64>,
    },
    SetDj {
        enabled: bool,
        style: String,
        set_mode: String,
        #[serde(deserialize_with = "deserialize_finite_f32")]
        transition_secs: f32,
        beatmatch: bool,
    },
    SetSpeedPitch {
        #[serde(deserialize_with = "deserialize_finite_f32")]
        speed_pitch: f32,
    },
    TriggerDjMix,
    StartWave {
        seeds: Vec<String>,
        title: String,
        session_id: Option<String>,
        continue_from_current: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        uncensor: Option<ConnectUncensorPolicy>,
    },
    LikeTrack {
        track: CompactTrackMeta,
        liked: Option<bool>,
    },
    SetUncensor {
        policy: ConnectUncensorPolicy,
    },
    UpdateDevicePresence {
        #[serde(default)]
        presence: DevicePresence,
    },
}

/// Decrypted E2E payload carrying `cmd_id` inside AEAD ciphertext (never in outer envelope).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum E2ePayload {
    StateSnapshot {
        #[serde(with = "serde_util::hex16")]
        cmd_id: [u8; 16],
        clock: PlaybackClock,
        queue_rev: u64,
        active_item_id: Option<u64>,
        current_track: Option<CompactTrackMeta>,
        context: PlaybackContext,
        shuffle: bool,
        smart_shuffle: bool,
        repeat: RepeatModeWire,
        dj_enabled: bool,
        #[serde(deserialize_with = "deserialize_finite_f32")]
        volume: f32,
        muted: bool,
        #[serde(deserialize_with = "deserialize_finite_f32")]
        speed_pitch: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        uncensor: Option<ConnectUncensorPolicy>,
    },
    ClockSync {
        #[serde(with = "serde_util::hex16")]
        cmd_id: [u8; 16],
        clock: PlaybackClock,
    },
    QueueManifestCompressed {
        #[serde(with = "serde_util::hex16")]
        cmd_id: [u8; 16],
        queue_rev: u64,
        #[serde(with = "serde_util::b64_vec")]
        compressed_manifest: Vec<u8>,
    },
    BulkChunkMsg {
        #[serde(with = "serde_util::hex16")]
        cmd_id: [u8; 16],
        chunk: BulkChunk,
    },
    QueueWindowMsg {
        #[serde(with = "serde_util::hex16")]
        cmd_id: [u8; 16],
        window: QueueWindow,
    },
    RequestQueueManifest {
        #[serde(with = "serde_util::hex16")]
        cmd_id: [u8; 16],
        expected_rev: u64,
    },
    QueueDeltaMsg {
        #[serde(with = "serde_util::hex16")]
        cmd_id: [u8; 16],
        delta: QueueDelta,
    },
    RemoteCommand {
        #[serde(with = "serde_util::hex16")]
        cmd_id: [u8; 16],
        command: RemotePlaybackCmd,
    },
    TransferProofMsg {
        #[serde(with = "serde_util::hex16")]
        cmd_id: [u8; 16],
        proof: TransferProof,
    },
}

impl E2ePayload {
    pub fn msg_kind(&self) -> E2eMsgKind {
        match self {
            Self::StateSnapshot { .. } => E2eMsgKind::StateSnapshot,
            Self::ClockSync { .. } => E2eMsgKind::ClockSync,
            Self::QueueManifestCompressed { .. } => E2eMsgKind::QueueManifestCompressed,
            Self::BulkChunkMsg { .. } => E2eMsgKind::BulkChunk,
            Self::QueueWindowMsg { .. } => E2eMsgKind::QueueWindow,
            Self::RequestQueueManifest { .. } => E2eMsgKind::RequestQueueManifest,
            Self::QueueDeltaMsg { .. } => E2eMsgKind::QueueDelta,
            Self::RemoteCommand { .. } => E2eMsgKind::RemoteCommand,
            Self::TransferProofMsg { .. } => E2eMsgKind::TransferProof,
        }
    }

    pub fn cmd_id(&self) -> [u8; 16] {
        match self {
            Self::StateSnapshot { cmd_id, .. }
            | Self::ClockSync { cmd_id, .. }
            | Self::QueueManifestCompressed { cmd_id, .. }
            | Self::BulkChunkMsg { cmd_id, .. }
            | Self::QueueWindowMsg { cmd_id, .. }
            | Self::RequestQueueManifest { cmd_id, .. }
            | Self::QueueDeltaMsg { cmd_id, .. }
            | Self::RemoteCommand { cmd_id, .. }
            | Self::TransferProofMsg { cmd_id, .. } => *cmd_id,
        }
    }
}

/// Wire E2E encrypted envelope authenticated by a fixed 88-byte AAD.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct E2eEnvelope {
    pub proto_ver: u16,
    pub room_id: RoomId,
    pub key_epoch: u32,
    pub msg_kind: E2eMsgKind,
    pub sender_device_pk: PubKey32,
    pub session_epoch: u64,
    pub sender_seq: u64,
    #[serde(with = "serde_util::hex24")]
    pub nonce: [u8; 24],
    #[serde(with = "serde_util::b64_vec")]
    pub ciphertext: Vec<u8>,
}

impl E2eEnvelope {
    /// Exact 88-byte AAD layout:
    /// `proto_ver [2] || room_id [32] || key_epoch [4] || msg_kind_u16 [2] || sender_device_pk [32] || session_epoch [8] || sender_seq [8]`
    pub fn compute_aad(&self) -> [u8; 88] {
        let mut aad = [0u8; 88];
        aad[0..2].copy_from_slice(&self.proto_ver.to_be_bytes());
        aad[2..34].copy_from_slice(&self.room_id.0);
        aad[34..38].copy_from_slice(&self.key_epoch.to_be_bytes());
        aad[38..40].copy_from_slice(&self.msg_kind.as_u16().to_be_bytes());
        aad[40..72].copy_from_slice(&self.sender_device_pk.0);
        aad[72..80].copy_from_slice(&self.session_epoch.to_be_bytes());
        aad[80..88].copy_from_slice(&self.sender_seq.to_be_bytes());
        aad
    }

    pub fn seal(
        room_id: RoomId,
        group_key: &GroupKey,
        sender_device_pk: PubKey32,
        session_epoch: u64,
        sender_seq: u64,
        payload: &E2ePayload,
    ) -> Result<Self> {
        if sender_seq == 0 {
            return Err(ProtoError::Validation(
                "E2eEnvelope sender_seq must be >= 1".to_string(),
            ));
        }
        let msg_kind = payload.msg_kind();
        let mut nonce = [0u8; 24];
        crate::crypto::os_rng().fill_bytes(&mut nonce);

        let mut env = Self {
            proto_ver: PROTO_VERSION,
            room_id,
            key_epoch: group_key.key_epoch,
            msg_kind,
            sender_device_pk,
            session_epoch,
            sender_seq,
            nonce,
            ciphertext: Vec::new(),
        };
        let aad = env.compute_aad();
        let plaintext = Zeroizing::new(serde_json::to_vec(payload)?);
        let cipher = XChaCha20Poly1305::new((&*group_key.key).into());
        env.ciphertext = cipher
            .encrypt(
                &XNonce::from(env.nonce),
                Payload {
                    msg: &plaintext,
                    aad: &aad,
                },
            )
            .map_err(|_| ProtoError::Crypto("E2eEnvelope AEAD encryption failed"))?;
        Ok(env)
    }

    pub fn open(&self, group_key: &GroupKey, min_key_epoch: u32) -> Result<E2ePayload> {
        if self.proto_ver != PROTO_VERSION {
            return Err(ProtoError::Validation(format!(
                "unsupported proto_ver {} (expected {PROTO_VERSION})",
                self.proto_ver
            )));
        }
        if self.key_epoch < min_key_epoch {
            return Err(ProtoError::Validation(format!(
                "rejected key_epoch {} < min_key_epoch {min_key_epoch}",
                self.key_epoch
            )));
        }
        if self.key_epoch != group_key.key_epoch {
            return Err(ProtoError::Validation(format!(
                "envelope key_epoch {} != supplied GroupKey epoch {}",
                self.key_epoch, group_key.key_epoch
            )));
        }
        let aad = self.compute_aad();
        let cipher = XChaCha20Poly1305::new((&*group_key.key).into());
        let plaintext = Zeroizing::new(
            cipher
                .decrypt(
                    &XNonce::from(self.nonce),
                    Payload {
                        msg: &self.ciphertext,
                        aad: &aad,
                    },
                )
                .map_err(|_| ProtoError::Crypto("E2eEnvelope AEAD authentication failed"))?,
        );
        let payload: E2ePayload = serde_json::from_slice(&plaintext)?;
        if payload.msg_kind() != self.msg_kind {
            return Err(ProtoError::Validation(
                "decrypted E2ePayload msg_kind does not match outer envelope".to_string(),
            ));
        }
        Ok(payload)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::ClockState;
    use crate::crypto::{DeviceIdentity, RoomIdentity};

    #[test]
    fn envelope_aad_covers_all_88_bytes_and_rejects_any_mutation() {
        let room = RoomIdentity::generate().unwrap();
        let dev = DeviceIdentity::generate().unwrap();
        let key = room.initial_group_key().unwrap();
        let payload = E2ePayload::ClockSync {
            cmd_id: [7u8; 16],
            clock: PlaybackClock::new(1000, 2000, 1.0, ClockState::Playing),
        };
        let env = E2eEnvelope::seal(room.room_id(), &key, dev.device_pk, 5, 11, &payload).unwrap();
        assert_eq!(env.compute_aad().len(), 88);
        assert_eq!(env.open(&key, 1).unwrap(), payload);

        // Mutating any AAD field fails AEAD authentication
        let mut t1 = env.clone();
        t1.proto_ver = 3;
        assert!(t1.open(&key, 1).is_err());

        let mut t2 = env.clone();
        t2.room_id.0[0] ^= 1;
        assert!(t2.open(&key, 1).is_err());

        let mut t3 = env.clone();
        t3.key_epoch = 2;
        assert!(t3.open(&GroupKey::from_bytes(2, *key.key), 1).is_err());

        let mut t4 = env.clone();
        t4.msg_kind = E2eMsgKind::RemoteCommand;
        assert!(t4.open(&key, 1).is_err());

        let mut t5 = env.clone();
        t5.sender_device_pk.0[0] ^= 1;
        assert!(t5.open(&key, 1).is_err());

        let mut t6 = env.clone();
        t6.session_epoch = 6;
        assert!(t6.open(&key, 1).is_err());

        let mut t7 = env.clone();
        t7.sender_seq = 12;
        assert!(t7.open(&key, 1).is_err());

        // Min key epoch enforcement
        assert!(env.open(&key, 2).is_err());
    }

    #[test]
    fn byzantine_transfer_proof_verification_and_3rd_device_skew_resilience() {
        let room = RoomIdentity::generate().unwrap();
        let other_room = RoomIdentity::generate().unwrap();
        let dev_a = DeviceIdentity::generate().unwrap();
        let dev_b = DeviceIdentity::generate().unwrap();
        let dev_c = DeviceIdentity::generate().unwrap();

        let cert_c = room.sign_device_cert(dev_c.device_pk, 1000).unwrap();
        // 3rd-device C requests transfer A -> B even with >5 min wall-clock skew on issued_at_ms
        let proof = dev_c
            .sign_transfer_proof_with_ts(
                cert_c,
                dev_b.device_pk,
                [9u8; 16],
                4,
                1_700_000_000_000 + 999_999_000,
                false,
            )
            .unwrap();

        let revoked = HashSet::new();
        assert!(proof.verify(room.room_id(), 3, &revoked).is_ok());

        // Reject wrong room
        assert!(proof.verify(other_room.room_id(), 3, &revoked).is_err());

        // Reject stale epoch
        assert!(proof.verify(room.room_id(), 4, &revoked).is_err());

        // Recovery allows equal epoch
        let cert_b = room.sign_device_cert(dev_b.device_pk, 1000).unwrap();
        let rec_proof = dev_b
            .sign_transfer_proof(
                room.room_id(),
                cert_b,
                dev_b.device_pk,
                [10u8; 16],
                4,
                true,
            )
            .unwrap();
        assert!(rec_proof.verify(room.room_id(), 4, &revoked).is_ok());

        // Reject revoked signer or target
        let mut revoked_c = HashSet::new();
        revoked_c.insert(dev_c.device_pk);
        assert!(proof.verify(room.room_id(), 3, &revoked_c).is_err());

        let mut revoked_b = HashSet::new();
        revoked_b.insert(dev_b.device_pk);
        assert!(proof.verify(room.room_id(), 3, &revoked_b).is_err());

        // Reject forged signature (evil relay mutating target_device_pk)
        let mut forged = proof;
        forged.target_device_pk = dev_a.device_pk;
        assert!(forged.verify(room.room_id(), 3, &revoked).is_err());
    }

    #[test]
    fn large_play_track_list_window_and_track_ids_fit_under_max_frame_bytes() {
        use crate::MAX_FRAME_BYTES;
        use crate::queue::{CompactAlbumMeta, CompactArtistMeta};
        use crate::wire::WireMessage;

        let room = RoomIdentity::generate().unwrap();
        let dev = DeviceIdentity::generate().unwrap();
        let key = room.initial_group_key().unwrap();

        let window_tracks: Vec<CompactTrackMeta> = (0..41)
            .map(|i| CompactTrackMeta {
                id: format!("1000{i:04}"),
                title: format!("Track Title #{i}"),
                version: None,
                artists: vec![CompactArtistMeta {
                    id: format!("art_{i}"),
                    name: format!("Artist {i}"),
                }],
                albums: vec![CompactAlbumMeta {
                    id: format!("alb_{i}"),
                    title: format!("Album {i}"),
                    cover_uri: Some("avatars.yandex.net/get-music-content/1/cover/%%".to_string()),
                }],
                duration_ms: 210_000,
                cover_uri: None,
                explicit: false,
                available: true,
                r128: None,
                canonical_track_id: format!("1000{i:04}"),
                ..Default::default()
            })
            .collect();
        let track_ids: Vec<String> = (0..500).map(|i| format!("1000{i:04}")).collect();

        let payload = E2ePayload::RemoteCommand {
            cmd_id: [0x33u8; 16],
            command: RemotePlaybackCmd::PlayTrackList {
                tracks: window_tracks,
                track_ids,
                manifest_pending: false,
                start_index: 20,
                shuffle: false,
                smart_shuffle: false,
                dj_mix: false,
                context: PlaybackContext::Playlist {
                    owner_uid: 12345,
                    kind: 3,
                    title: "Large Playlist".to_string(),
                },
                uncensor: None,
            },
        };
        let env = E2eEnvelope::seal(room.room_id(), &key, dev.device_pk, 1, 1, &payload).unwrap();
        let frame = WireMessage::CommandCritical(env).to_frame_bytes().unwrap();
        assert!(
            frame.len() < MAX_FRAME_BYTES,
            "500-track windowed PlayTrackList frame {} bytes must fit under MAX_FRAME_BYTES",
            frame.len()
        );
    }

    #[test]
    fn remote_uncensor_url_rejects_metadata_and_malformed_ips() {
        assert!(is_valid_remote_uncensor_url("https://example.com/list.json"));
        assert!(is_valid_remote_uncensor_url("http://127.0.0.1:8080/local.json"));
        assert!(!is_valid_remote_uncensor_url("http://169.254.169.254/latest/meta-data"));
        assert!(!is_valid_remote_uncensor_url("http://[::ffff:169.254.169.254]/meta"));
        assert!(!is_valid_remote_uncensor_url("http://0.0.0.0/list.json"));
        assert!(!is_valid_remote_uncensor_url("http://[::]/list.json"));
        assert!(!is_valid_remote_uncensor_url("http://[fe80::1]/list.json"));
        assert!(!is_valid_remote_uncensor_url("http://[::1/list.json"));
        assert!(!is_valid_remote_uncensor_url("http://[]/list.json"));
    }

    #[test]
    fn e2e_f32_fields_reject_non_finite_json_numbers() {
        assert!(serde_json::from_str::<RemotePlaybackCmd>(r#"{"cmd":"set_volume","volume":1e40}"#).is_err());
        assert!(
            serde_json::from_str::<RemotePlaybackCmd>(
                r#"{"cmd":"set_speed_pitch","speed_pitch":-1e40}"#
            )
            .is_err()
        );
        assert!(
            serde_json::from_str::<RemotePlaybackCmd>(
                r#"{"cmd":"set_dj","enabled":true,"style":"smooth","set_mode":"auto","transition_secs":1e40,"beatmatch":true}"#
            )
            .is_err()
        );
        assert!(
            serde_json::from_str::<RemotePlaybackCmd>(r#"{"cmd":"set_volume","volume":0.5}"#).is_ok()
        );
    }
}
