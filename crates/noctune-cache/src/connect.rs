use crate::settings::{config_dir, write_private_file};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Default official Noctune Connect coordinator / relay endpoint.
pub const DEFAULT_COORDINATOR_URL: &str = "https://noctune.advansednx.ru";

const LEGACY_PLACEHOLDER_COORDINATOR_URL: &str = "https://connect.noctune.app";

/// User-facing fallback status message when the official relay is unreachable or not deployed.
pub const OFFICIAL_UNAVAILABLE_ERROR_RU: &str = "Официальный relay недоступен — укажите свой сервер";

const COORDINATOR_ENV_VAR: &str = "NOCTUNE_CONNECT_COORDINATOR_URL";

/// Relay selection mode for Noctune Connect v2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectRelayMode {
    #[default]
    Official,
    OfficialAndCommunity,
    Private,
}

impl ConnectRelayMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Official => "Официальный сервер",
            Self::OfficialAndCommunity => "Официальный + сообщество",
            Self::Private => "Свой сервер",
        }
    }

    pub fn allows_community(self) -> bool {
        matches!(self, Self::OfficialAndCommunity)
    }

    pub fn is_private(self) -> bool {
        matches!(self, Self::Private)
    }
}

/// Persistent Noctune Connect configuration stored separately in `connect_config.json` (`0600`),
/// strictly isolated from `AppSettings`, `NoctuneBackup`, and Cloud Sync profiles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectConfig {
    pub enabled: bool,
    pub relay_mode: ConnectRelayMode,
    pub coordinator_url: String,
    pub private_relay_url: String,
    pub pinned_relay_pk: Option<String>,
    pub device_name: String,
    pub device_id: String,
}

impl Default for ConnectConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            relay_mode: ConnectRelayMode::Official,
            coordinator_url: env_coordinator_override()
                .unwrap_or_else(|| DEFAULT_COORDINATOR_URL.to_string()),
            private_relay_url: String::new(),
            pinned_relay_pk: None,
            device_name: default_connect_device_name(),
            device_id: String::new(),
        }
    }
}

impl ConnectConfig {
    pub fn load() -> Self {
        Self::load_from_path(&connect_config_path())
    }

    pub fn load_from_path(path: &Path) -> Self {
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        match serde_json::from_str::<Self>(&raw) {
            Ok(mut cfg) => {
                cfg.sanitize();
                cfg
            }
            Err(err) => {
                tracing::warn!(
                    path = %path.display(),
                    error = %err,
                    "Corrupt connect_config.json; falling back to defaults"
                );
                Self::default()
            }
        }
    }

    pub fn save(&self) -> Result<()> {
        self.save_to_path(&connect_config_path())
    }

    pub fn save_to_path(&self, path: &Path) -> Result<()> {
        let mut normalized = self.clone();
        normalized.sanitize();
        let body = serde_json::to_vec_pretty(&normalized)?;
        write_private_file(path, &body)?;
        Ok(())
    }

    /// Resolve the active coordinator HTTP base URL, respecting `NOCTUNE_CONNECT_COORDINATOR_URL`.
    pub fn effective_coordinator_url(&self) -> String {
        env_coordinator_override()
            .or_else(|| normalize_relay_http_base(&self.coordinator_url))
            .unwrap_or_else(|| DEFAULT_COORDINATOR_URL.to_string())
    }

    /// Resolve the active HTTP base URL for `/v1/resolve` & `/v1/pair` based on `relay_mode`.
    pub fn effective_base_url(&self) -> Option<String> {
        match self.relay_mode {
            ConnectRelayMode::Private => normalize_relay_http_base(&self.private_relay_url),
            ConnectRelayMode::Official | ConnectRelayMode::OfficialAndCommunity => {
                Some(self.effective_coordinator_url())
            }
        }
    }

    /// Resolve the active WebSocket `/v1/ws` endpoint URL based on `relay_mode`.
    pub fn effective_ws_url(&self) -> Option<String> {
        self.effective_base_url()
            .and_then(|base| normalize_relay_ws_url(&base))
    }

    /// Update the user's private relay URL, clearing `pinned_relay_pk` whenever the normalized
    /// relay endpoint changes so TOFU pinning re-initializes cleanly on the new server.
    pub fn set_private_relay_url(&mut self, raw: &str) {
        let trimmed = raw.trim().to_string();
        let prev_norm = normalize_relay_http_base(&self.private_relay_url);
        let next_norm = normalize_relay_http_base(&trimmed);
        if prev_norm != next_norm || next_norm.is_none() {
            self.pinned_relay_pk = None;
        }
        self.private_relay_url = trimmed;
    }

    pub fn is_valid_device_id(id: &str) -> bool {
        is_hex64(id)
    }

    pub fn is_valid_relay_pk(pk: &str) -> bool {
        is_hex64(pk)
    }

    fn sanitize(&mut self) {
        let normalized_coord = normalize_relay_http_base(&self.coordinator_url);
        self.coordinator_url = match normalized_coord {
            Some(url) if url != LEGACY_PLACEHOLDER_COORDINATOR_URL => url,
            _ => DEFAULT_COORDINATOR_URL.to_string(),
        };
        self.private_relay_url = self.private_relay_url.trim().to_string();
        self.pinned_relay_pk = self
            .pinned_relay_pk
            .as_deref()
            .map(str::trim)
            .filter(|pk| is_hex64(pk))
            .map(str::to_ascii_lowercase);
        let trimmed_name = self.device_name.trim();
        if trimmed_name.is_empty() {
            self.device_name = default_connect_device_name();
        } else {
            self.device_name = trimmed_name
                .chars()
                .filter(|c| !c.is_control())
                .take(48)
                .collect();
            if self.device_name.is_empty() {
                self.device_name = default_connect_device_name();
            }
        }
        let trimmed_id = self.device_id.trim();
        if is_hex64(trimmed_id) {
            self.device_id = trimmed_id.to_ascii_lowercase();
        } else {
            self.device_id.clear();
        }
    }
}

pub fn connect_config_path() -> PathBuf {
    config_dir().join("connect_config.json")
}

pub fn load_connect_config() -> ConnectConfig {
    ConnectConfig::load()
}

pub fn save_connect_config(cfg: &ConnectConfig) -> Result<()> {
    cfg.save()
}

pub fn default_connect_device_name() -> String {
    noctune_api::auth::default_device_name()
}

fn env_coordinator_override() -> Option<String> {
    let raw = std::env::var(COORDINATOR_ENV_VAR).ok()?;
    normalize_relay_http_base(&raw)
}

fn is_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_valid_port(s: &str) -> bool {
    !s.is_empty()
        && s.bytes().all(|b| b.is_ascii_digit())
        && s.parse::<u16>().is_ok_and(|p| p > 0)
}

fn is_loopback_authority(authority: &str) -> bool {
    if let Some(rest) = authority.strip_prefix("[::1]") {
        return rest.is_empty() || rest.strip_prefix(':').is_some_and(is_valid_port);
    }
    let host = authority.split_once(':').map_or(authority, |(h, _)| h);
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1"
}

/// Normalize a relay/coordinator URL into an `http://` or `https://` base URL without trailing `/`
/// or `/v1/ws` suffix. Accepts `https://`, `http://`, `wss://`, `ws://`, or bare `host[:port]`.
pub fn normalize_relay_http_base(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }

    let candidate = if let Some(idx) = trimmed.find("://") {
        let scheme = trimmed[..idx].to_ascii_lowercase();
        let rest = &trimmed[idx + 3..];
        match scheme.as_str() {
            "http" | "https" => format!("{scheme}://{rest}"),
            "ws" => format!("http://{rest}"),
            "wss" => format!("https://{rest}"),
            _ => return None,
        }
    } else {
        let authority = trimmed.split(['/', '?', '#']).next().unwrap_or(trimmed);
        if !authority.starts_with('[')
            && let Some((host, port_or_rest)) = authority.split_once(':')
            && !host.contains('.')
            && !is_valid_port(port_or_rest)
        {
            // Reject non-HTTP schemes like `mailto:...` or `javascript:...` while keeping
            // bare `host:port` (including single-label hosts like `nas:8787`).
            return None;
        }
        if is_loopback_authority(authority) {
            format!("http://{trimmed}")
        } else {
            format!("https://{trimmed}")
        }
    };

    let mut url = reqwest::Url::parse(&candidate).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    if url.host_str().is_none_or(str::is_empty) {
        return None;
    }
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }

    url.set_query(None);
    url.set_fragment(None);

    let mut path = url.path().trim_end_matches('/').to_string();
    if let Some(stripped) = path.strip_suffix("/v1/ws") {
        path = stripped.trim_end_matches('/').to_string();
    }
    url.set_path(&path);

    Some(url.as_str().trim_end_matches('/').to_string())
}

/// Normalize a relay/coordinator URL into a WebSocket `ws://` or `wss://` endpoint ending in `/v1/ws`.
pub fn normalize_relay_ws_url(raw: &str) -> Option<String> {
    let base = normalize_relay_http_base(raw)?;
    let ws_base = if let Some(rest) = base.strip_prefix("https://") {
        format!("wss://{rest}")
    } else {
        let rest = base.strip_prefix("http://")?;
        format!("ws://{rest}")
    };
    Some(format!("{ws_base}/v1/ws"))
}

/// Build the relay `/v1/resolve?room_id=<hex>` URL from any supported base/WS URL.
pub fn relay_resolve_url(base_or_ws: &str, room_id_hex: &str) -> Option<String> {
    let room_hex = room_id_hex.trim();
    if !is_hex64(room_hex) {
        return None;
    }
    let base = normalize_relay_http_base(base_or_ws)?;
    Some(format!(
        "{base}/v1/resolve?room_id={}",
        room_hex.to_ascii_lowercase()
    ))
}

/// Build the relay `/v1/pair` URL from any supported base/WS URL.
pub fn relay_pair_url(base_or_ws: &str) -> Option<String> {
    let base = normalize_relay_http_base(base_or_ws)?;
    Some(format!("{base}/v1/pair"))
}

/// Build the relay `/healthz` URL from any supported base/WS URL.
pub fn relay_health_url(base_or_ws: &str) -> Option<String> {
    let base = normalize_relay_http_base(base_or_ws)?;
    Some(format!("{base}/healthz"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{AppSettings, NoctuneBackup};
    use std::collections::HashMap;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(prefix: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn url_normalization_handles_http_ws_subpaths_and_rejects_invalid() {
        assert_eq!(
            normalize_relay_http_base("https://connect.noctune.app/").as_deref(),
            Some("https://connect.noctune.app")
        );
        assert_eq!(
            normalize_relay_http_base("wss://connect.noctune.app/v1/ws").as_deref(),
            Some("https://connect.noctune.app")
        );
        assert_eq!(
            normalize_relay_http_base("WSS://Relay.Example.COM:8443/v1/ws/").as_deref(),
            Some("https://relay.example.com:8443")
        );
        assert_eq!(
            normalize_relay_http_base("ws://127.0.0.1:8787/v1/ws").as_deref(),
            Some("http://127.0.0.1:8787")
        );
        assert_eq!(
            normalize_relay_http_base("https://example.com/proxy/v1/ws").as_deref(),
            Some("https://example.com/proxy")
        );
        assert_eq!(
            normalize_relay_http_base("127.0.0.1:8787").as_deref(),
            Some("http://127.0.0.1:8787")
        );
        assert_eq!(
            normalize_relay_http_base("localhost").as_deref(),
            Some("http://localhost")
        );
        assert_eq!(
            normalize_relay_http_base("localhost:8787/v1/ws").as_deref(),
            Some("http://localhost:8787")
        );
        assert_eq!(
            normalize_relay_http_base("localhost/v1/ws").as_deref(),
            Some("http://localhost")
        );
        assert_eq!(
            normalize_relay_http_base("[::1]").as_deref(),
            Some("http://[::1]")
        );
        assert_eq!(
            normalize_relay_http_base("[::1]:8787/v1/ws").as_deref(),
            Some("http://[::1]:8787")
        );
        assert_eq!(
            normalize_relay_http_base("localhost.example.com").as_deref(),
            Some("https://localhost.example.com")
        );
        assert_eq!(
            normalize_relay_http_base("localhost.example.com:8443/v1/ws").as_deref(),
            Some("https://localhost.example.com:8443")
        );
        assert_eq!(
            normalize_relay_http_base("127.0.0.1.sslip.io").as_deref(),
            Some("https://127.0.0.1.sslip.io")
        );
        assert_eq!(
            normalize_relay_http_base("127.0.0.1.sslip.io:8443").as_deref(),
            Some("https://127.0.0.1.sslip.io:8443")
        );
        assert_eq!(
            normalize_relay_http_base("nas:8787").as_deref(),
            Some("https://nas:8787")
        );
        assert_eq!(
            normalize_relay_http_base("relay:8080/v1/ws").as_deref(),
            Some("https://relay:8080")
        );
        assert_eq!(
            normalize_relay_http_base("relay.example.org").as_deref(),
            Some("https://relay.example.org")
        );

        assert_eq!(
            normalize_relay_ws_url("https://connect.noctune.app/").as_deref(),
            Some("wss://connect.noctune.app/v1/ws")
        );
        assert_eq!(
            normalize_relay_ws_url("http://127.0.0.1:8787/v1/ws").as_deref(),
            Some("ws://127.0.0.1:8787/v1/ws")
        );
        assert_eq!(
            normalize_relay_ws_url("wss://example.com/sub/v1/ws").as_deref(),
            Some("wss://example.com/sub/v1/ws")
        );

        let room_hex = "A".repeat(64);
        let expected_resolve = format!(
            "https://connect.noctune.app/v1/resolve?room_id={}",
            "a".repeat(64)
        );
        assert_eq!(
            relay_resolve_url("wss://connect.noctune.app/v1/ws", &room_hex).as_deref(),
            Some(expected_resolve.as_str())
        );
        assert!(relay_resolve_url("https://connect.noctune.app", "not-hex").is_none());
        assert_eq!(
            relay_pair_url("ws://127.0.0.1:8787/v1/ws").as_deref(),
            Some("http://127.0.0.1:8787/v1/pair")
        );
        assert_eq!(
            relay_health_url("https://connect.noctune.app").as_deref(),
            Some("https://connect.noctune.app/healthz")
        );

        assert!(normalize_relay_http_base("").is_none());
        assert!(normalize_relay_http_base("   ").is_none());
        assert!(normalize_relay_http_base("ftp://example.com").is_none());
        assert!(normalize_relay_http_base("https://user:pass@example.com").is_none());
        assert!(normalize_relay_http_base("https://example.com/with space").is_none());
        assert!(normalize_relay_http_base("mailto:user@example.com").is_none());
        assert!(normalize_relay_http_base("javascript:alert(1)").is_none());
        assert!(normalize_relay_http_base("tel:+15551234567").is_none());
        assert!(normalize_relay_http_base("nas:notaport").is_none());
        assert!(normalize_relay_http_base("nas:99999").is_none());
        assert!(normalize_relay_http_base("nas:0").is_none());
        assert!(normalize_relay_http_base("nas:8080abc").is_none());
        assert!(normalize_relay_http_base("localhost:0").is_none());
    }

    #[test]
    fn connect_config_save_load_roundtrip_permissions_and_corrupt_recovery() {
        let dir = TempDirGuard::new("noctune-connect-cfg-test");
        let path = dir.path().join("connect_config.json");

        let device_id = "0123456789abcdef".repeat(4);
        let relay_pk = "fedcba9876543210".repeat(4);
        let cfg = ConnectConfig {
            enabled: true,
            relay_mode: ConnectRelayMode::Private,
            coordinator_url: "https://connect.noctune.app".to_string(),
            private_relay_url: "wss://my-relay.example.com/v1/ws".to_string(),
            pinned_relay_pk: Some(relay_pk.to_ascii_uppercase()),
            device_name: "Studio PC".to_string(),
            device_id: device_id.to_ascii_uppercase(),
        };

        cfg.save_to_path(&path).expect("save connect_config.json");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path)
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        let loaded = ConnectConfig::load_from_path(&path);
        assert!(loaded.enabled);
        assert_eq!(loaded.relay_mode, ConnectRelayMode::Private);
        assert_eq!(
            loaded.effective_base_url().as_deref(),
            Some("https://my-relay.example.com")
        );
        assert_eq!(
            loaded.effective_ws_url().as_deref(),
            Some("wss://my-relay.example.com/v1/ws")
        );
        assert_eq!(loaded.pinned_relay_pk.as_deref(), Some(relay_pk.as_str()));
        assert_eq!(loaded.device_id, device_id);
        assert_eq!(loaded.device_name, "Studio PC");

        // Equivalent URL preserves TOFU pin; different URL clears TOFU pin.
        let mut updated = loaded.clone();
        updated.set_private_relay_url("https://my-relay.example.com/");
        assert_eq!(updated.pinned_relay_pk.as_deref(), Some(relay_pk.as_str()));
        updated.set_private_relay_url("https://other-relay.example.com");
        assert!(updated.pinned_relay_pk.is_none());

        // Corrupt JSON recovers to defaults without panicking.
        std::fs::write(&path, b"{not valid json").expect("write corrupt json");
        let recovered = ConnectConfig::load_from_path(&path);
        assert!(!recovered.enabled);
        assert_eq!(recovered.relay_mode, ConnectRelayMode::Official);
    }

    #[test]
    fn coordinator_env_override_applies_and_restores() {
        let _guard = ENV_LOCK.lock().expect("env lock");
        let prev = std::env::var_os(COORDINATOR_ENV_VAR);
        unsafe {
            std::env::set_var(COORDINATOR_ENV_VAR, "wss://staging.connect.example/v1/ws");
        }
        let cfg = ConnectConfig::default();
        assert_eq!(cfg.coordinator_url, "https://staging.connect.example");
        assert_eq!(
            cfg.effective_coordinator_url(),
            "https://staging.connect.example"
        );
        unsafe {
            match prev {
                Some(v) => std::env::set_var(COORDINATOR_ENV_VAR, v),
                None => std::env::remove_var(COORDINATOR_ENV_VAR),
            }
        }
    }

    #[test]
    fn connect_config_is_strictly_isolated_from_app_settings_and_backup() {
        let settings = AppSettings::default();
        let settings_json = serde_json::to_string(&settings).expect("serialize AppSettings");
        for forbidden in [
            "connect_config",
            "relay_mode",
            "coordinator_url",
            "private_relay_url",
            "pinned_relay_pk",
            "room_secret",
            "device_sk",
        ] {
            assert!(
                !settings_json.contains(forbidden),
                "AppSettings must never contain `{forbidden}`"
            );
        }

        let backup = NoctuneBackup {
            version: 1,
            exported_at: 1_700_000_000,
            settings,
            track_tags: HashMap::new(),
            track_ratings: HashMap::new(),
        };
        let backup_json = serde_json::to_string(&backup).expect("serialize NoctuneBackup");
        for forbidden in [
            "connect_config",
            "relay_mode",
            "coordinator_url",
            "private_relay_url",
            "pinned_relay_pk",
            "room_secret",
            "device_sk",
        ] {
            assert!(
                !backup_json.contains(forbidden),
                "NoctuneBackup must never contain `{forbidden}`"
            );
        }
    }
}
