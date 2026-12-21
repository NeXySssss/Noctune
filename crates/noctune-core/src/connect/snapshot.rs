use noctune_cache::{ConnectRelayMode, DEFAULT_COORDINATOR_URL};
use noctune_connect_proto::{DeviceKind, PubKey32, YtGatewayInfo};
use serde::{Deserialize, Serialize};

/// Active playback target for the Unified Playback Facade in `PlayerCore`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PlaybackTarget {
    #[default]
    Local,
    Remote {
        device_id: String,
        device_name: String,
    },
}

impl PlaybackTarget {
    pub fn is_local(&self) -> bool {
        matches!(self, Self::Local)
    }

    pub fn is_remote(&self) -> bool {
        matches!(self, Self::Remote { .. })
    }

    pub fn remote_device_id(&self) -> Option<&str> {
        match self {
            Self::Local => None,
            Self::Remote { device_id, .. } => Some(device_id.as_str()),
        }
    }

    pub fn remote_device_name(&self) -> Option<&str> {
        match self {
            Self::Local => None,
            Self::Remote { device_name, .. } => Some(device_name.as_str()),
        }
    }
}

/// Live room device entry exposed to Desktop & Mobile Connect UIs.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ConnectDeviceUi {
    pub device_id: String,
    pub device_name: String,
    pub device_kind: DeviceKind,
    pub is_active: bool,
    pub is_self: bool,
    pub is_sleeping: bool,
    pub volume: f32,
    pub muted: bool,
    pub online: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yt_gateway: Option<YtGatewayInfo>,
}

/// Trusted room member entry from the signed `RoomManifest`, exposed in Settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustedDeviceUi {
    pub device_id: String,
    pub device_name: String,
    pub device_kind: DeviceKind,
    pub key_fingerprint: String,
    pub issued_at_ms: i64,
    pub is_self: bool,
}

/// Format a deterministic short human-readable fingerprint for a 32-byte device public key.
pub fn format_key_fingerprint(pk: &PubKey32) -> String {
    let hex_str = pk.to_hex().to_ascii_uppercase();
    if hex_str.len() < 16 {
        return hex_str;
    }
    format!(
        "{}-{}-{}-{}",
        &hex_str[0..4],
        &hex_str[4..8],
        &hex_str[8..12],
        &hex_str[12..16]
    )
}

/// Full Noctune Connect v2 UI snapshot exposed via `PlayerUiState.connect`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectUiSnapshot {
    pub enabled: bool,
    pub connected: bool,
    pub relay_mode: ConnectRelayMode,
    pub coordinator_url: String,
    pub private_relay_url: String,
    pub status_text: String,
    pub room_id: Option<String>,
    pub self_device_id: String,
    pub self_device_name: String,
    pub target: PlaybackTarget,
    pub active_device_id: Option<String>,
    pub active_device_name: Option<String>,
    pub active_device_volume: f32,
    pub active_device_muted: bool,
    pub devices: Vec<ConnectDeviceUi>,
    pub trusted_devices: Vec<TrustedDeviceUi>,
    pub pairing_qr_uri: Option<String>,
    pub spake2_code: Option<String>,
    pub spake2_expires_at_ms: Option<i64>,
    pub last_error: Option<String>,
}

impl Default for ConnectUiSnapshot {
    fn default() -> Self {
        Self {
            enabled: false,
            connected: false,
            relay_mode: ConnectRelayMode::Official,
            coordinator_url: DEFAULT_COORDINATOR_URL.to_string(),
            private_relay_url: String::new(),
            status_text: "Выключено".to_string(),
            room_id: None,
            self_device_id: String::new(),
            self_device_name: String::new(),
            target: PlaybackTarget::Local,
            active_device_id: None,
            active_device_name: None,
            active_device_volume: 1.0,
            active_device_muted: false,
            devices: Vec::new(),
            trusted_devices: Vec::new(),
            pairing_qr_uri: None,
            spake2_code: None,
            spake2_expires_at_ms: None,
            last_error: None,
        }
    }
}
