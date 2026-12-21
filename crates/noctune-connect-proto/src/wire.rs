use bytes::Bytes;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::crypto::{
    DeviceCert, PubKey32, RegisterDevice, RevokeDevice, RoomId, Sig64, WrappedGroupKey,
};
use crate::envelope::{E2eEnvelope, TransferProof};
use crate::state::SessionVersion;
use crate::{MAX_FRAME_BYTES, ProtoError, Result, serde_util};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Desktop,
    Android,
    Ios,
    Web,
    Speaker,
    #[default]
    #[serde(other)]
    Unknown,
}

impl DeviceKind {
    pub fn as_tag_byte(self) -> u8 {
        match self {
            Self::Desktop => 1,
            Self::Android => 2,
            Self::Ios => 3,
            Self::Web => 4,
            Self::Speaker => 5,
            Self::Unknown => 0,
        }
    }

    pub fn label_ru(self) -> &'static str {
        match self {
            Self::Desktop => "ПК",
            Self::Android => "Android",
            Self::Ios => "iPhone / iPad",
            Self::Web => "Веб",
            Self::Speaker => "Колонка",
            Self::Unknown => "Устройство",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceCapabilities {
    pub can_play_audio: bool,
    pub supports_dj: bool,
    pub supports_lossless: bool,
    pub max_queue_items: u32,
}

impl Default for DeviceCapabilities {
    fn default() -> Self {
        Self {
            can_play_audio: true,
            supports_dj: true,
            supports_lossless: true,
            max_queue_items: 4096,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct YtGatewayInfo {
    #[serde(default)]
    pub lan_addrs: Vec<String>,
    #[serde(default)]
    pub healthy: bool,
    #[serde(default)]
    pub egress: String,
    #[serde(default)]
    pub device_kind: DeviceKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct DevicePresence {
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub device_name: String,
    #[serde(default)]
    pub device_kind: DeviceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yt_gateway: Option<YtGatewayInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoomDeviceInfo {
    pub device_pk: PubKey32,
    pub device_id: String,
    pub device_name: String,
    pub device_kind: DeviceKind,
    pub capabilities: DeviceCapabilities,
    pub is_sleeping: bool,
    pub volume: f32,
    pub muted: bool,
    pub connected_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yt_gateway: Option<YtGatewayInfo>,
}

/// Top-level WebSocket wire message bounded by `MAX_FRAME_BYTES` (64 KiB).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "msg", rename_all = "snake_case")]
pub enum WireMessage {
    AuthChallenge {
        #[serde(with = "serde_util::hex32")]
        nonce: [u8; 32],
        server_generation: Uuid,
        server_time_ms: i64,
        relay_pk: PubKey32,
    },
    AuthResponse {
        room_id: RoomId,
        device_pk: PubKey32,
        device_name: String,
        device_kind: DeviceKind,
        cert: DeviceCert,
        capabilities: DeviceCapabilities,
        last_playback_epoch: u64,
        sig: Sig64,
    },
    AuthOk {
        server_generation: Uuid,
        session_version: SessionVersion,
        active_device_pk: Option<PubKey32>,
        devices: Vec<RoomDeviceInfo>,
        #[serde(with = "serde_util::opt_b64_bytes")]
        latest_state: Option<Bytes>,
        #[serde(with = "serde_util::opt_b64_bytes")]
        manifest_blob: Option<Bytes>,
        wrapped_key: Option<WrappedGroupKey>,
        server_time_ms: i64,
    },
    AuthError {
        code: String,
        message: String,
    },

    DeviceStatusUpdate {
        is_sleeping: bool,
        volume: f32,
        muted: bool,
        device_name: String,
    },
    DeviceSleep {
        device_pk: PubKey32,
    },
    RoomPresence {
        session_version: SessionVersion,
        active_device_pk: Option<PubKey32>,
        devices: Vec<RoomDeviceInfo>,
    },
    Ping {
        client_ms: i64,
    },
    Pong {
        client_ms: i64,
        server_ms: i64,
    },

    TransferBegin {
        target_device_pk: PubKey32,
        expected_playback_epoch: u64,
        proof: TransferProof,
    },
    TransferPrepare {
        transfer_id: u64,
        target_device_pk: PubKey32,
        expected_playback_epoch: u64,
        proof: TransferProof,
        #[serde(with = "serde_util::opt_b64_bytes")]
        state_snapshot: Option<Bytes>,
    },
    TransferReady {
        transfer_id: u64,
        target_device_pk: PubKey32,
    },
    TransferPrepareError {
        transfer_id: u64,
        reason: String,
    },
    FreezeAndYield {
        transfer_id: u64,
        from_device_pk: PubKey32,
        expected_playback_epoch: u64,
        proof: TransferProof,
    },
    YieldAck {
        transfer_id: u64,
        exact_pos_ms: u64,
    },
    TransferAbort {
        transfer_id: u64,
        reason: String,
    },
    TransferCommit {
        transfer_id: u64,
        new_active_device_pk: PubKey32,
        new_playback_epoch: u64,
        start_pos_ms: Option<u64>,
    },
    PauseAndYield {
        from_device_pk: PubKey32,
        new_active_device_pk: PubKey32,
        new_playback_epoch: u64,
        proof: TransferProof,
    },
    RecoveryClaim {
        last_epoch: u64,
        is_playing: bool,
        last_user_action_ms: i64,
        device_pk: PubKey32,
        cert: DeviceCert,
        sig: Sig64,
    },
    RecoveryWon {
        new_playback_epoch: u64,
        losing_device_pks: Vec<PubKey32>,
    },
    RecoveryYieldBroadcast {
        new_playback_epoch: u64,
        proof: TransferProof,
    },

    RevokeDeviceMsg {
        revoke: RevokeDevice,
        wrapped_keys: Vec<WrappedGroupKey>,
        #[serde(with = "serde_util::b64_bytes")]
        manifest_blob: Bytes,
    },
    SyncManifest {
        manifest_seq: u64,
        #[serde(with = "serde_util::b64_bytes")]
        manifest_blob: Bytes,
        wrapped_keys: Vec<WrappedGroupKey>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wrapped_keys_sig: Option<Sig64>,
        register_device: Option<RegisterDevice>,
    },

    StateRealtime(E2eEnvelope),
    CommandCritical(E2eEnvelope),
    BulkTransfer(E2eEnvelope),
}

impl WireMessage {
    pub fn to_frame_bytes(&self) -> Result<Vec<u8>> {
        let bytes = serde_json::to_vec(self)?;
        if bytes.len() > MAX_FRAME_BYTES {
            return Err(ProtoError::PayloadTooLarge {
                actual: bytes.len(),
                max: MAX_FRAME_BYTES,
            });
        }
        Ok(bytes)
    }

    pub fn from_frame_bytes(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_FRAME_BYTES {
            return Err(ProtoError::PayloadTooLarge {
                actual: bytes.len(),
                max: MAX_FRAME_BYTES,
            });
        }
        Ok(serde_json::from_slice(bytes)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_message_roundtrip_and_frame_ceiling() {
        let ping = WireMessage::Ping {
            client_ms: 1_700_000_000_123,
        };
        let bytes = ping.to_frame_bytes().unwrap();
        let decoded = WireMessage::from_frame_bytes(&bytes).unwrap();
        assert_eq!(decoded, ping);

        let oversized = WireMessage::AuthError {
            code: "too_big".to_string(),
            message: "x".repeat(MAX_FRAME_BYTES + 128),
        };
        assert!(matches!(
            oversized.to_frame_bytes(),
            Err(ProtoError::PayloadTooLarge { .. })
        ));

        // Legacy JSON without wrapped_keys_sig still deserializes cleanly with None
        let legacy_json = r#"{"msg":"sync_manifest","manifest_seq":1,"manifest_blob":"","wrapped_keys":[],"register_device":null}"#;
        let parsed = WireMessage::from_frame_bytes(legacy_json.as_bytes()).unwrap();
        assert!(matches!(
            parsed,
            WireMessage::SyncManifest {
                wrapped_keys_sig: None,
                ..
            }
        ));
    }

    #[test]
    fn device_kind_speaker_and_serde_other_compat() {
        assert_eq!(
            serde_json::to_string(&DeviceKind::Speaker).unwrap(),
            r#""speaker""#
        );
        assert_eq!(
            serde_json::from_str::<DeviceKind>(r#""speaker""#).unwrap(),
            DeviceKind::Speaker
        );
        assert_eq!(DeviceKind::Speaker.as_tag_byte(), 5);
        assert_eq!(DeviceKind::Speaker.label_ru(), "Колонка");

        let v087_cases = [
            (DeviceKind::Desktop, r#""desktop""#, 1u8, "ПК"),
            (DeviceKind::Android, r#""android""#, 2u8, "Android"),
            (DeviceKind::Ios, r#""ios""#, 3u8, "iPhone / iPad"),
            (DeviceKind::Web, r#""web""#, 4u8, "Веб"),
            (DeviceKind::Unknown, r#""unknown""#, 0u8, "Устройство"),
        ];
        for (kind, json, tag, label) in v087_cases {
            assert_eq!(serde_json::to_string(&kind).unwrap(), json);
            assert_eq!(serde_json::from_str::<DeviceKind>(json).unwrap(), kind);
            assert_eq!(kind.as_tag_byte(), tag);
            assert_eq!(kind.label_ru(), label);
        }

        // Unknown future device_kind values fall back to DeviceKind::Unknown via #[serde(other)]
        for future in [r#""tv""#, r#""car_audio""#, r#""smart_watch_v9""#] {
            assert_eq!(
                serde_json::from_str::<DeviceKind>(future).unwrap(),
                DeviceKind::Unknown
            );
        }
    }
}
