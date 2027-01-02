use anyhow::{Context, Result, bail};
use noctune_connect_proto::DeviceIdentity;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::str::FromStr;
use tokio::sync::Semaphore;

pub const DEFAULT_LISTEN_ADDR: &str = "0.0.0.0:8787";
pub const DEFAULT_PUBLIC_URL: &str = "ws://127.0.0.1:8787/v1/ws";
pub const DEFAULT_RELAY_EPOCH: u64 = 1;
pub const DEFAULT_MAX_CONNS_PER_IP: usize = 32;
pub const DEFAULT_MAX_TOTAL_CONNS: usize = 4096;
pub const DEFAULT_MAX_DEVICES_PER_ROOM: usize = 16;
pub const DEFAULT_MAX_ROOMS: usize = 2048;
pub const DEFAULT_MAX_PAIRING_SLOTS_PER_IP: usize = 8;
pub const DEFAULT_GLOBAL_BULK_MEM_BYTES: usize = 134_217_728;
pub const DEFAULT_ROOM_BULK_MEM_BYTES: usize = 262_144;
pub const DEFAULT_HANDSHAKE_BURST: u32 = 10;
pub const DEFAULT_HANDSHAKE_REFILL_PER_SEC: f64 = 2.0;
pub const DEFAULT_RESOLVE_BURST: u32 = 20;
pub const DEFAULT_RESOLVE_REFILL_PER_SEC: f64 = 5.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RelayMode {
    Official,
    #[default]
    Private,
    Community,
}

impl RelayMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Official => "official",
            Self::Private => "private",
            Self::Community => "community",
        }
    }
}

impl fmt::Display for RelayMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for RelayMode {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "official" => Ok(Self::Official),
            "private" => Ok(Self::Private),
            "community" => Ok(Self::Community),
            other => bail!("unsupported relay mode '{other}' (expected official|private|community)"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RelayConfig {
    pub mode: RelayMode,
    pub listen_addr: String,
    pub public_url: String,
    pub relay_epoch: u64,
    pub relay_signing_key_hex: Option<String>,
    pub max_conns_per_ip: usize,
    pub max_total_conns: usize,
    pub max_devices_per_room: usize,
    pub max_rooms: usize,
    pub max_pairing_slots_per_ip: usize,
    pub global_bulk_mem_bytes: usize,
    pub room_bulk_mem_bytes: usize,
    pub handshake_burst: u32,
    pub handshake_refill_per_sec: f64,
    pub resolve_burst: u32,
    pub resolve_refill_per_sec: f64,
    /// Reverse-proxy peer IPs allowed to supply `X-Real-IP` (e.g. `["127.0.0.1", "::1"]`).
    /// Empty by default so direct clients can never spoof `X-Real-IP`.
    pub trusted_proxies: Vec<String>,
    /// Whether `GET /healthz` includes live room/connection/memory counters.
    pub expose_healthz_metrics: bool,
}

impl Default for RelayConfig {
    fn default() -> Self {
        Self {
            mode: RelayMode::Private,
            listen_addr: DEFAULT_LISTEN_ADDR.to_string(),
            public_url: DEFAULT_PUBLIC_URL.to_string(),
            relay_epoch: DEFAULT_RELAY_EPOCH,
            relay_signing_key_hex: None,
            max_conns_per_ip: DEFAULT_MAX_CONNS_PER_IP,
            max_total_conns: DEFAULT_MAX_TOTAL_CONNS,
            max_devices_per_room: DEFAULT_MAX_DEVICES_PER_ROOM,
            max_rooms: DEFAULT_MAX_ROOMS,
            max_pairing_slots_per_ip: DEFAULT_MAX_PAIRING_SLOTS_PER_IP,
            global_bulk_mem_bytes: DEFAULT_GLOBAL_BULK_MEM_BYTES,
            room_bulk_mem_bytes: DEFAULT_ROOM_BULK_MEM_BYTES,
            handshake_burst: DEFAULT_HANDSHAKE_BURST,
            handshake_refill_per_sec: DEFAULT_HANDSHAKE_REFILL_PER_SEC,
            resolve_burst: DEFAULT_RESOLVE_BURST,
            resolve_refill_per_sec: DEFAULT_RESOLVE_REFILL_PER_SEC,
            trusted_proxies: Vec::new(),
            expose_healthz_metrics: true,
        }
    }
}

impl RelayConfig {
    pub fn load(config_path: Option<&Path>) -> Result<Self> {
        let env_path = std::env::var_os("NOCTUNE_RELAY_CONFIG");
        let chosen_path = config_path
            .map(|p| p.to_path_buf())
            .or_else(|| env_path.filter(|v| !v.is_empty()).map(std::path::PathBuf::from));

        let mut cfg = if let Some(path) = chosen_path {
            let raw = std::fs::read_to_string(&path)
                .with_context(|| format!("failed to read relay config file {}", path.display()))?;
            toml::from_str::<RelayConfig>(&raw)
                .with_context(|| format!("failed to parse TOML config {}", path.display()))?
        } else {
            Self::default()
        };

        cfg.apply_env_overrides()?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn apply_env_overrides(&mut self) -> Result<()> {
        if let Some(val) = non_empty_env("NOCTUNE_RELAY_MODE") {
            self.mode = val.parse()?;
        }
        if let Some(val) = non_empty_env("NOCTUNE_RELAY_LISTEN_ADDR")
            .or_else(|| non_empty_env("NOCTUNE_RELAY_LISTEN"))
        {
            self.listen_addr = val;
        }
        if let Some(val) = non_empty_env("NOCTUNE_RELAY_PUBLIC_URL") {
            self.public_url = val;
        }
        if let Some(val) = non_empty_env("NOCTUNE_RELAY_EPOCH") {
            self.relay_epoch = val
                .parse()
                .context("invalid NOCTUNE_RELAY_EPOCH integer")?;
        }
        if let Some(val) = non_empty_env("NOCTUNE_RELAY_SIGNING_KEY_HEX") {
            self.relay_signing_key_hex = Some(val);
        }
        if let Some(val) = non_empty_env("NOCTUNE_RELAY_MAX_CONNS_PER_IP") {
            self.max_conns_per_ip = val
                .parse()
                .context("invalid NOCTUNE_RELAY_MAX_CONNS_PER_IP integer")?;
        }
        if let Some(val) = non_empty_env("NOCTUNE_RELAY_MAX_TOTAL_CONNS") {
            self.max_total_conns = val
                .parse()
                .context("invalid NOCTUNE_RELAY_MAX_TOTAL_CONNS integer")?;
        }
        if let Some(val) = non_empty_env("NOCTUNE_RELAY_MAX_DEVICES_PER_ROOM") {
            self.max_devices_per_room = val
                .parse()
                .context("invalid NOCTUNE_RELAY_MAX_DEVICES_PER_ROOM integer")?;
        }
        if let Some(val) = non_empty_env("NOCTUNE_RELAY_MAX_ROOMS") {
            self.max_rooms = val
                .parse()
                .context("invalid NOCTUNE_RELAY_MAX_ROOMS integer")?;
        }
        if let Some(val) = non_empty_env("NOCTUNE_RELAY_MAX_PAIRING_SLOTS_PER_IP") {
            self.max_pairing_slots_per_ip = val
                .parse()
                .context("invalid NOCTUNE_RELAY_MAX_PAIRING_SLOTS_PER_IP integer")?;
        }
        if let Some(val) = non_empty_env("NOCTUNE_RELAY_GLOBAL_BULK_MEM_BYTES") {
            self.global_bulk_mem_bytes = val
                .parse()
                .context("invalid NOCTUNE_RELAY_GLOBAL_BULK_MEM_BYTES integer")?;
        }
        if let Some(val) = non_empty_env("NOCTUNE_RELAY_ROOM_BULK_MEM_BYTES") {
            self.room_bulk_mem_bytes = val
                .parse()
                .context("invalid NOCTUNE_RELAY_ROOM_BULK_MEM_BYTES integer")?;
        }
        if let Some(val) = non_empty_env("NOCTUNE_RELAY_HANDSHAKE_BURST") {
            self.handshake_burst = val
                .parse()
                .context("invalid NOCTUNE_RELAY_HANDSHAKE_BURST integer")?;
        }
        if let Some(val) = non_empty_env("NOCTUNE_RELAY_HANDSHAKE_REFILL_PER_SEC") {
            self.handshake_refill_per_sec = val
                .parse()
                .context("invalid NOCTUNE_RELAY_HANDSHAKE_REFILL_PER_SEC float")?;
        }
        if let Some(val) = non_empty_env("NOCTUNE_RELAY_RESOLVE_BURST") {
            self.resolve_burst = val
                .parse()
                .context("invalid NOCTUNE_RELAY_RESOLVE_BURST integer")?;
        }
        if let Some(val) = non_empty_env("NOCTUNE_RELAY_RESOLVE_REFILL_PER_SEC") {
            self.resolve_refill_per_sec = val
                .parse()
                .context("invalid NOCTUNE_RELAY_RESOLVE_REFILL_PER_SEC float")?;
        }
        if let Ok(val) = std::env::var("NOCTUNE_RELAY_TRUSTED_PROXIES") {
            self.trusted_proxies = parse_trusted_proxies_csv(&val);
        }
        if let Some(val) = non_empty_env("NOCTUNE_RELAY_EXPOSE_HEALTHZ_METRICS") {
            self.expose_healthz_metrics = match val.trim().to_ascii_lowercase().as_str() {
                "1" | "true" | "yes" | "on" => true,
                "0" | "false" | "no" | "off" => false,
                other => bail!("invalid NOCTUNE_RELAY_EXPOSE_HEALTHZ_METRICS boolean '{other}'"),
            };
        }
        Ok(())
    }

    pub fn parsed_trusted_proxies(&self) -> Result<HashSet<IpAddr>> {
        let mut out = HashSet::with_capacity(self.trusted_proxies.len());
        for raw in &self.trusted_proxies {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let ip: IpAddr = trimmed
                .parse()
                .with_context(|| format!("invalid trusted_proxies IP '{trimmed}'"))?;
            out.insert(ip.to_canonical());
        }
        Ok(out)
    }

    pub fn validate(&self) -> Result<()> {
        if self.listen_addr.trim().is_empty() {
            bail!("listen_addr must not be empty");
        }
        if self.public_url.trim().is_empty() {
            bail!("public_url must not be empty");
        }
        if self.max_conns_per_ip == 0 {
            bail!("max_conns_per_ip must be >= 1");
        }
        if self.max_total_conns == 0 {
            bail!("max_total_conns must be >= 1");
        }
        if self.max_devices_per_room == 0 {
            bail!("max_devices_per_room must be >= 1");
        }
        if self.max_rooms == 0 {
            bail!("max_rooms must be >= 1");
        }
        if self.max_pairing_slots_per_ip == 0 {
            bail!("max_pairing_slots_per_ip must be >= 1");
        }
        if self.global_bulk_mem_bytes == 0 || self.room_bulk_mem_bytes == 0 {
            bail!("bulk memory limits must be >= 1 byte");
        }
        if self.global_bulk_mem_bytes > Semaphore::MAX_PERMITS {
            bail!(
                "global_bulk_mem_bytes ({}) exceeds Semaphore::MAX_PERMITS ({})",
                self.global_bulk_mem_bytes,
                Semaphore::MAX_PERMITS
            );
        }
        if self.handshake_burst == 0 || !self.handshake_refill_per_sec.is_finite() || self.handshake_refill_per_sec <= 0.0 {
            bail!("handshake rate limit parameters must be positive and finite");
        }
        if self.resolve_burst == 0 || !self.resolve_refill_per_sec.is_finite() || self.resolve_refill_per_sec <= 0.0 {
            bail!("resolve rate limit parameters must be positive and finite");
        }
        self.parsed_trusted_proxies()?;
        if let Some(hex_key) = &self.relay_signing_key_hex {
            let trimmed = hex_key.trim();
            if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
                bail!("relay_signing_key_hex must be exactly 64 hex characters");
            }
            DeviceIdentity::from_secret_hex(trimmed)
                .context("invalid relay_signing_key_hex secp256k1 scalar")?;
        }
        Ok(())
    }

    pub fn effective_ws_url(&self, bound_addr: SocketAddr) -> String {
        let trimmed = self.public_url.trim().trim_end_matches('/');
        let use_bound = trimmed.is_empty()
            || (self.listen_addr.ends_with(":0") && trimmed == DEFAULT_PUBLIC_URL)
            || trimmed.ends_with(":0")
            || trimmed.ends_with(":0/v1/ws");

        if use_bound {
            format!("ws://{bound_addr}/v1/ws")
        } else {
            let http_or_ws = if let Some(rest) = trimmed.strip_prefix("https://") {
                format!("wss://{rest}")
            } else if let Some(rest) = trimmed.strip_prefix("http://") {
                format!("ws://{rest}")
            } else {
                trimmed.to_string()
            };
            if http_or_ws.ends_with("/v1/ws") {
                http_or_ws
            } else {
                format!("{http_or_ws}/v1/ws")
            }
        }
    }

    pub fn effective_http_url(&self, bound_addr: SocketAddr) -> String {
        let ws = self.effective_ws_url(bound_addr);
        let stripped = ws.strip_suffix("/v1/ws").unwrap_or(&ws);
        if let Some(rest) = stripped.strip_prefix("wss://") {
            format!("https://{rest}")
        } else if let Some(rest) = stripped.strip_prefix("ws://") {
            format!("http://{rest}")
        } else {
            stripped.to_string()
        }
    }
}

fn parse_trusted_proxies_csv(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_is_valid() {
        let cfg = RelayConfig::default();
        assert!(cfg.validate().is_ok());
        assert_eq!(cfg.max_conns_per_ip, 32);
        assert_eq!(cfg.max_devices_per_room, 16);
        assert_eq!(cfg.global_bulk_mem_bytes, 134_217_728);
        assert_eq!(cfg.room_bulk_mem_bytes, 262_144);
    }

    #[test]
    fn toml_roundtrip_and_urls() {
        let raw = r#"
mode = "official"
listen_addr = "127.0.0.1:0"
public_url = "https://connect.example.com"
relay_epoch = 7
"#;
        let cfg: RelayConfig = toml::from_str(raw).unwrap();
        assert_eq!(cfg.mode, RelayMode::Official);
        assert_eq!(cfg.relay_epoch, 7);
        let bound: SocketAddr = "127.0.0.1:45123".parse().unwrap();
        assert_eq!(cfg.effective_ws_url(bound), "wss://connect.example.com/v1/ws");
        assert_eq!(cfg.effective_http_url(bound), "https://connect.example.com");
    }

    #[test]
    fn validate_rejects_invalid_signing_key_scalar() {
        let zero_cfg = RelayConfig {
            relay_signing_key_hex: Some("0".repeat(64)),
            ..RelayConfig::default()
        };
        assert!(zero_cfg.validate().is_err());

        let overflow_cfg = RelayConfig {
            relay_signing_key_hex: Some("f".repeat(64)),
            ..RelayConfig::default()
        };
        assert!(overflow_cfg.validate().is_err());

        let valid_cfg = RelayConfig {
            relay_signing_key_hex: Some(format!("{}1", "0".repeat(63))),
            ..RelayConfig::default()
        };
        assert!(valid_cfg.validate().is_ok());
    }

    #[test]
    fn validate_rejects_global_bulk_mem_above_semaphore_max_permits() {
        let cfg = RelayConfig {
            global_bulk_mem_bytes: Semaphore::MAX_PERMITS.saturating_add(1),
            ..RelayConfig::default()
        };
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn trusted_proxies_csv_clears_on_empty() {
        assert!(parse_trusted_proxies_csv("").is_empty());
        assert!(parse_trusted_proxies_csv("  ,  , ").is_empty());
        assert_eq!(
            parse_trusted_proxies_csv("127.0.0.1, ::1"),
            vec!["127.0.0.1".to_string(), "::1".to_string()]
        );
    }
}
