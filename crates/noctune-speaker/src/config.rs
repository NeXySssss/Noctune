use anyhow::{Context, Result, bail};
use clap::ValueEnum;
use noctune_api::AudioQuality;
use noctune_cache::{
    ConnectRelayMode, MusicProviderMode, cache_dir as default_cache_dir, connect_config_path,
    connect_secrets_path, normalize_relay_http_base, settings::sync_config_path,
};
use noctune_connect_proto::is_valid_remote_uncensor_url;
use noctune_core::UncensorInheritanceMode;
use noctune_ytmusic::{YT_GATEWAY_DEFAULT_PORT, normalize_yt_proxy_url};
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

pub const DEFAULT_SPEAKER_NAME: &str = "Noctune Speaker";
pub const DEFAULT_VOLUME_PCT: u8 = 70;
pub const DEFAULT_MAX_VOLUME_PCT: u8 = 100;
#[cfg(feature = "lite")]
pub const DEFAULT_IDLE_RELEASE_SECS: u64 = 10;
#[cfg(not(feature = "lite"))]
pub const DEFAULT_IDLE_RELEASE_SECS: u64 = 30;
#[cfg(feature = "lite")]
pub const DEFAULT_CACHE_MB: u64 = 12;
#[cfg(not(feature = "lite"))]
pub const DEFAULT_CACHE_MB: u64 = 300;
pub const DEFAULT_YT_LAN_GATEWAY_PORT: u16 = YT_GATEWAY_DEFAULT_PORT;

fn default_yt_lan_gateway_port() -> u16 {
    DEFAULT_YT_LAN_GATEWAY_PORT
}

pub fn normalize_optional_yt_proxy(raw: Option<&str>) -> Result<Option<String>> {
    let Some(raw_str) = raw else {
        return Ok(None);
    };
    let trimmed = raw_str.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let normalized = normalize_yt_proxy_url(trimmed)
        .with_context(|| format!("invalid yt_proxy '{trimmed}'"))?;
    Ok(Some(normalized))
}

#[cfg(feature = "lite")]
pub const DEFAULT_SPEAKER_QUALITY: SpeakerQuality = SpeakerQuality::High;
#[cfg(not(feature = "lite"))]
pub const DEFAULT_SPEAKER_QUALITY: SpeakerQuality = SpeakerQuality::Lossless;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SpeakerQuality {
    Lossless,
    High,
    Standard,
    Low,
}

impl Default for SpeakerQuality {
    fn default() -> Self {
        DEFAULT_SPEAKER_QUALITY
    }
}

impl SpeakerQuality {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lossless => "lossless",
            Self::High => "high",
            Self::Standard => "standard",
            Self::Low => "low",
        }
    }

    pub fn to_audio_quality(self) -> AudioQuality {
        match self {
            Self::Lossless => AudioQuality::Lossless,
            Self::High => AudioQuality::High,
            Self::Standard | Self::Low => AudioQuality::Standard,
        }
    }
}

impl fmt::Display for SpeakerQuality {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SpeakerQuality {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "lossless" => Ok(Self::Lossless),
            "high" => Ok(Self::High),
            "standard" => Ok(Self::Standard),
            "low" => Ok(Self::Low),
            other => bail!("unsupported quality '{other}' (expected lossless|high|standard|low)"),
        }
    }
}

impl<'de> Deserialize<'de> for SpeakerQuality {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        <Self as FromStr>::from_str(&raw).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SpeakerRelayMode {
    #[default]
    Official,
    Community,
    Private,
}

impl SpeakerRelayMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Official => "official",
            Self::Community => "community",
            Self::Private => "private",
        }
    }

    pub fn to_connect_relay_mode(self) -> ConnectRelayMode {
        match self {
            Self::Official => ConnectRelayMode::Official,
            Self::Community => ConnectRelayMode::OfficialAndCommunity,
            Self::Private => ConnectRelayMode::Private,
        }
    }

    pub fn from_connect_relay_mode(mode: ConnectRelayMode) -> Self {
        match mode {
            ConnectRelayMode::Official => Self::Official,
            ConnectRelayMode::OfficialAndCommunity => Self::Community,
            ConnectRelayMode::Private => Self::Private,
        }
    }
}

impl fmt::Display for SpeakerRelayMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SpeakerRelayMode {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "official" => Ok(Self::Official),
            "community" | "official_and_community" => Ok(Self::Community),
            "private" => Ok(Self::Private),
            other => bail!("unsupported relay_mode '{other}' (expected official|community|private)"),
        }
    }
}

impl<'de> Deserialize<'de> for SpeakerRelayMode {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        <Self as FromStr>::from_str(&raw).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SpeakerUncensorMode {
    /// Inherit controller's Uncensor toggle, remote manifests, and catalog overrides (default)
    #[default]
    Inherit,
    /// Force Uncensor always enabled locally using speaker's configured manifests
    On,
    /// Force Uncensor always disabled locally; ignore remote Uncensor policies
    Off,
}

impl SpeakerUncensorMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Inherit => "inherit",
            Self::On => "on",
            Self::Off => "off",
        }
    }

    pub fn to_core_mode(self) -> UncensorInheritanceMode {
        match self {
            Self::Inherit => UncensorInheritanceMode::Inherit,
            Self::On => UncensorInheritanceMode::ForceOn,
            Self::Off => UncensorInheritanceMode::ForceOff,
        }
    }
}

impl fmt::Display for SpeakerUncensorMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SpeakerUncensorMode {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "inherit" | "auto" => Ok(Self::Inherit),
            "on" | "true" | "force_on" => Ok(Self::On),
            "off" | "false" | "force_off" => Ok(Self::Off),
            other => bail!("unsupported uncensor mode '{other}' (expected inherit|on|off)"),
        }
    }
}

impl<'de> Deserialize<'de> for SpeakerUncensorMode {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        <Self as FromStr>::from_str(&raw).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SpeakerProviderMode {
    /// Yandex Music + YouTube Music combined (default)
    #[default]
    Hybrid,
    /// Strict Yandex Music only (YouTube Music completely disabled)
    YandexOnly,
    /// Strict YouTube Music only (Yandex Music completely disabled; no YM login required)
    YoutubeOnly,
}

impl SpeakerProviderMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hybrid => "hybrid",
            Self::YandexOnly => "yandex-only",
            Self::YoutubeOnly => "youtube-only",
        }
    }

    pub fn to_core_mode(self) -> MusicProviderMode {
        match self {
            Self::Hybrid => MusicProviderMode::Hybrid,
            Self::YandexOnly => MusicProviderMode::YandexOnly,
            Self::YoutubeOnly => MusicProviderMode::YoutubeOnly,
        }
    }
}

impl fmt::Display for SpeakerProviderMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SpeakerProviderMode {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "hybrid" => Ok(Self::Hybrid),
            "yandex-only" | "yandex_only" | "yandex" => Ok(Self::YandexOnly),
            "youtube-only" | "youtube_only" | "youtube" => Ok(Self::YoutubeOnly),
            other => bail!(
                "unsupported provider_mode '{other}' (expected hybrid|yandex-only|youtube-only)"
            ),
        }
    }
}

impl<'de> Deserialize<'de> for SpeakerProviderMode {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        <Self as FromStr>::from_str(&raw).map_err(serde::de::Error::custom)
    }
}

fn validate_uncensor_manifests(urls: &[String]) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for raw in urls {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !is_valid_remote_uncensor_url(trimmed) {
            bail!(
                "invalid uncensor manifest URL '{trimmed}' (expected valid http:// or https:// URL)"
            );
        }
        if !out.iter().any(|u| u == trimmed) {
            out.push(trimmed.to_string());
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SpeakerTomlConfig {
    pub name: Option<String>,
    pub audio_device: Option<String>,
    pub quality: Option<SpeakerQuality>,
    pub volume: Option<u8>,
    pub max_volume: Option<u8>,
    pub idle_release_secs: Option<u64>,
    pub cache_mb: Option<u64>,
    pub cache_dir: Option<PathBuf>,
    pub data_dir: Option<PathBuf>,
    pub relay_mode: Option<SpeakerRelayMode>,
    pub relay_url: Option<String>,
    pub uncensor: Option<SpeakerUncensorMode>,
    pub uncensor_manifests: Vec<String>,
    pub local_audio_dir: Option<PathBuf>,
    pub yt_proxy: Option<String>,
    #[serde(default)]
    pub yt_lan_gateway: bool,
    #[serde(default = "default_yt_lan_gateway_port")]
    pub yt_lan_gateway_port: u16,
    pub provider_mode: Option<SpeakerProviderMode>,
}

impl Default for SpeakerTomlConfig {
    fn default() -> Self {
        Self {
            name: None,
            audio_device: None,
            quality: None,
            volume: None,
            max_volume: None,
            idle_release_secs: None,
            cache_mb: None,
            cache_dir: None,
            data_dir: None,
            relay_mode: None,
            relay_url: None,
            uncensor: None,
            uncensor_manifests: Vec::new(),
            local_audio_dir: None,
            yt_proxy: None,
            yt_lan_gateway: false,
            yt_lan_gateway_port: DEFAULT_YT_LAN_GATEWAY_PORT,
            provider_mode: None,
        }
    }
}

impl SpeakerTomlConfig {
    pub fn load_from_path(path: &Path) -> Result<Self> {
        let raw = std::fs::read_to_string(path)
            .with_context(|| format!("failed to read config file {}", path.display()))?;
        let cfg: Self = toml::from_str(&raw)
            .with_context(|| format!("failed to parse TOML config {}", path.display()))?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn validate(&self) -> Result<()> {
        if let Some(max_v) = self.max_volume
            && !(1..=100).contains(&max_v)
        {
            bail!("max_volume must be in 1..=100 (got {max_v})");
        }
        if let Some(vol) = self.volume
            && vol > 100
        {
            bail!("volume must be in 0..=100 (got {vol})");
        }
        if let Some(ref url) = self.relay_url
            && !url.trim().is_empty()
            && normalize_relay_http_base(url).is_none()
        {
            bail!("invalid relay_url '{url}' (expected valid http(s):// or ws(s):// URL)");
        }
        if self.relay_mode == Some(SpeakerRelayMode::Private) {
            let valid_url = self
                .relay_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .and_then(normalize_relay_http_base)
                .is_some();
            if !valid_url {
                bail!("relay_mode = \"private\" requires a valid non-empty HTTP/WS relay_url");
            }
        }
        validate_uncensor_manifests(&self.uncensor_manifests)?;
        normalize_optional_yt_proxy(self.yt_proxy.as_deref())?;
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct RunCliOverrides {
    pub name: Option<String>,
    pub audio_device: Option<String>,
    pub quality: Option<SpeakerQuality>,
    pub volume: Option<u8>,
    pub max_volume: Option<u8>,
    pub idle_release_secs: Option<u64>,
    pub cache_mb: Option<u64>,
    pub cache_dir: Option<PathBuf>,
    pub data_dir: Option<PathBuf>,
    pub relay_mode: Option<SpeakerRelayMode>,
    pub relay_url: Option<String>,
    pub uncensor: Option<SpeakerUncensorMode>,
    pub uncensor_manifests: Vec<String>,
    pub local_audio_dir: Option<PathBuf>,
    pub headless_audio: bool,
    pub yt_proxy: Option<String>,
    pub yt_lan_gateway: Option<bool>,
    pub yt_lan_gateway_port: Option<u16>,
    pub provider_mode: Option<SpeakerProviderMode>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedRunConfig {
    pub name: Option<String>,
    pub audio_device: Option<String>,
    pub quality: SpeakerQuality,
    pub volume: u8,
    pub max_volume: u8,
    pub idle_release_secs: u64,
    pub cache_mb: u64,
    pub cache_dir: Option<PathBuf>,
    pub data_dir: Option<PathBuf>,
    pub relay_mode: Option<SpeakerRelayMode>,
    pub relay_url: Option<String>,
    pub uncensor: SpeakerUncensorMode,
    pub uncensor_manifests: Vec<String>,
    pub local_audio_dir: Option<PathBuf>,
    pub headless_audio: bool,
    pub yt_proxy: Option<String>,
    pub yt_lan_gateway: bool,
    pub yt_lan_gateway_port: u16,
    pub provider_mode: Option<SpeakerProviderMode>,
}

impl Default for ResolvedRunConfig {
    fn default() -> Self {
        Self {
            name: None,
            audio_device: None,
            quality: DEFAULT_SPEAKER_QUALITY,
            volume: DEFAULT_VOLUME_PCT,
            max_volume: DEFAULT_MAX_VOLUME_PCT,
            idle_release_secs: DEFAULT_IDLE_RELEASE_SECS,
            cache_mb: DEFAULT_CACHE_MB,
            cache_dir: None,
            data_dir: None,
            relay_mode: None,
            relay_url: None,
            uncensor: SpeakerUncensorMode::Inherit,
            uncensor_manifests: Vec::new(),
            local_audio_dir: None,
            headless_audio: false,
            yt_proxy: None,
            yt_lan_gateway: false,
            yt_lan_gateway_port: DEFAULT_YT_LAN_GATEWAY_PORT,
            provider_mode: None,
        }
    }
}

impl ResolvedRunConfig {
    pub fn resolve(toml_cfg: &SpeakerTomlConfig, cli: &RunCliOverrides) -> Result<Self> {
        let name = cli
            .name
            .as_deref()
            .or(toml_cfg.name.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        let audio_device = cli
            .audio_device
            .as_deref()
            .or(toml_cfg.audio_device.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        let quality = cli.quality.or(toml_cfg.quality).unwrap_or_default();

        let max_volume = cli
            .max_volume
            .or(toml_cfg.max_volume)
            .unwrap_or(DEFAULT_MAX_VOLUME_PCT);
        if !(1..=100).contains(&max_volume) {
            bail!("max_volume must be in 1..=100 (got {max_volume})");
        }

        let raw_volume = cli.volume.or(toml_cfg.volume).unwrap_or(DEFAULT_VOLUME_PCT);
        if raw_volume > 100 {
            bail!("volume must be in 0..=100 (got {raw_volume})");
        }
        let volume = raw_volume.min(max_volume);

        let idle_release_secs = cli
            .idle_release_secs
            .or(toml_cfg.idle_release_secs)
            .unwrap_or(DEFAULT_IDLE_RELEASE_SECS);

        let cache_mb = cli
            .cache_mb
            .or(toml_cfg.cache_mb)
            .unwrap_or(DEFAULT_CACHE_MB);

        let cache_dir = cli.cache_dir.clone().or_else(|| toml_cfg.cache_dir.clone());
        let data_dir = cli.data_dir.clone().or_else(|| toml_cfg.data_dir.clone());

        let relay_mode = cli.relay_mode.or(toml_cfg.relay_mode);
        let relay_url = cli
            .relay_url
            .as_deref()
            .or(toml_cfg.relay_url.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        if let Some(ref url) = relay_url
            && normalize_relay_http_base(url).is_none()
        {
            bail!("invalid relay_url '{url}' (expected valid http(s):// or ws(s):// URL)");
        }
        if relay_mode == Some(SpeakerRelayMode::Private) && relay_url.is_none() {
            bail!("relay_mode = \"private\" requires a valid non-empty HTTP/WS relay_url");
        }

        let uncensor = cli.uncensor.or(toml_cfg.uncensor).unwrap_or_default();
        let raw_manifests = if !cli.uncensor_manifests.is_empty() {
            &cli.uncensor_manifests
        } else {
            &toml_cfg.uncensor_manifests
        };
        let uncensor_manifests = validate_uncensor_manifests(raw_manifests)?;
        let local_audio_dir = cli
            .local_audio_dir
            .clone()
            .or_else(|| toml_cfg.local_audio_dir.clone());

        let yt_proxy = match cli.yt_proxy.as_deref() {
            Some(raw) => normalize_optional_yt_proxy(Some(raw))?,
            None => normalize_optional_yt_proxy(toml_cfg.yt_proxy.as_deref())?,
        };
        let yt_lan_gateway = cli.yt_lan_gateway.unwrap_or(toml_cfg.yt_lan_gateway);
        let yt_lan_gateway_port = cli
            .yt_lan_gateway_port
            .unwrap_or(toml_cfg.yt_lan_gateway_port);
        let provider_mode = cli.provider_mode.or(toml_cfg.provider_mode);

        Ok(Self {
            name,
            audio_device,
            quality,
            volume,
            max_volume,
            idle_release_secs,
            cache_mb,
            cache_dir,
            data_dir,
            relay_mode,
            relay_url,
            uncensor,
            uncensor_manifests,
            local_audio_dir,
            headless_audio: cli.headless_audio,
            yt_proxy,
            yt_lan_gateway,
            yt_lan_gateway_port,
            provider_mode,
        })
    }

    pub fn initial_volume_f32(&self) -> f32 {
        f32::from(self.volume) / 100.0
    }

    pub fn max_volume_f32(&self) -> f32 {
        f32::from(self.max_volume) / 100.0
    }

    pub fn stream_cache_max_bytes(&self) -> u64 {
        self.cache_mb.saturating_mul(1024 * 1024)
    }
}

#[derive(Debug, Clone)]
pub struct SpeakerPaths {
    pub auth_json: PathBuf,
    pub device_id_file: PathBuf,
    pub connect_config_json: PathBuf,
    pub connect_secrets_json: PathBuf,
    pub sync_config_json: PathBuf,
    pub stream_cache_dir: PathBuf,
}

impl SpeakerPaths {
    /// Resolve storage paths. When `data_dir` is `Some(root)`, resolves all paths under `root`
    /// without reading or mutating any process-global `OnceLock`s.
    pub fn resolve(data_dir: Option<&Path>) -> Self {
        if let Some(root) = data_dir {
            let cfg = root.join("config");
            let cache = root.join("cache");
            Self {
                auth_json: cfg.join("auth.json"),
                device_id_file: cfg.join("device_id"),
                connect_config_json: cfg.join("connect_config.json"),
                connect_secrets_json: cfg.join("connect_secrets.json"),
                sync_config_json: cfg.join("sync_config.json"),
                stream_cache_dir: cache.join("stream_cache"),
            }
        } else {
            let auth_json = noctune_api::auth::auth_config_path();
            let device_id_file = auth_json
                .parent()
                .map(|p| p.join("device_id"))
                .unwrap_or_else(|| PathBuf::from("device_id"));
            Self {
                auth_json,
                device_id_file,
                connect_config_json: connect_config_path(),
                connect_secrets_json: connect_secrets_path(),
                sync_config_json: sync_config_path(),
                stream_cache_dir: default_cache_dir().join("stream_cache"),
            }
        }
    }
}

pub fn write_private_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let tmp_name = format!(
        ".{}.tmp.{}",
        path.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("private"),
        uuid::Uuid::new_v4().simple()
    );
    let tmp_path = path.with_file_name(tmp_name);
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp_path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    #[cfg(not(unix))]
    {
        std::fs::write(&tmp_path, bytes)?;
    }
    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quality_case_insensitive_and_maps_correctly() {
        assert_eq!(
            "LoSsLeSs".parse::<SpeakerQuality>().unwrap().to_audio_quality(),
            AudioQuality::Lossless
        );
        assert_eq!(
            "HIGH".parse::<SpeakerQuality>().unwrap().to_audio_quality(),
            AudioQuality::High
        );
        assert_eq!(
            "Standard".parse::<SpeakerQuality>().unwrap().to_audio_quality(),
            AudioQuality::Standard
        );
        assert_eq!(
            "low".parse::<SpeakerQuality>().unwrap().to_audio_quality(),
            AudioQuality::Standard
        );
        assert!("ultra".parse::<SpeakerQuality>().is_err());

        let parsed: SpeakerTomlConfig = toml::from_str(r#"quality = "LoW""#).unwrap();
        assert_eq!(parsed.quality, Some(SpeakerQuality::Low));
    }

    #[test]
    fn precedence_cli_over_toml_over_default_and_volume_clamping() {
        let toml_cfg: SpeakerTomlConfig = toml::from_str(
            r#"
name = "TOML Speaker"
audio_device = "ALSA DAC"
quality = "high"
volume = 90
max_volume = 80
idle_release_secs = 45
cache_mb = 512
data_dir = "/tmp/toml-data"
relay_mode = "private"
relay_url = "https://relay.example.com"
"#,
        )
        .unwrap();
        toml_cfg.validate().unwrap();

        // No CLI overrides -> TOML wins, volume clamped to max_volume=80
        let resolved_toml = ResolvedRunConfig::resolve(&toml_cfg, &RunCliOverrides::default()).unwrap();
        assert_eq!(resolved_toml.name.as_deref(), Some("TOML Speaker"));
        assert_eq!(resolved_toml.audio_device.as_deref(), Some("ALSA DAC"));
        assert_eq!(resolved_toml.quality, SpeakerQuality::High);
        assert_eq!(resolved_toml.max_volume, 80);
        assert_eq!(resolved_toml.volume, 80);
        assert_eq!(resolved_toml.idle_release_secs, 45);
        assert_eq!(resolved_toml.cache_mb, 512);
        assert_eq!(resolved_toml.data_dir, Some(PathBuf::from("/tmp/toml-data")));
        assert_eq!(resolved_toml.relay_mode, Some(SpeakerRelayMode::Private));
        assert_eq!(
            resolved_toml.relay_url.as_deref(),
            Some("https://relay.example.com")
        );

        // CLI overrides win over TOML
        let cli = RunCliOverrides {
            name: Some("CLI Speaker".into()),
            quality: Some(SpeakerQuality::Low),
            volume: Some(75),
            max_volume: Some(60),
            idle_release_secs: Some(0),
            data_dir: Some(PathBuf::from("/tmp/cli-data")),
            relay_mode: Some(SpeakerRelayMode::Official),
            ..Default::default()
        };
        let resolved_cli = ResolvedRunConfig::resolve(&toml_cfg, &cli).unwrap();
        assert_eq!(resolved_cli.name.as_deref(), Some("CLI Speaker"));
        assert_eq!(resolved_cli.quality, SpeakerQuality::Low);
        assert_eq!(resolved_cli.max_volume, 60);
        assert_eq!(resolved_cli.volume, 60);
        assert_eq!(resolved_cli.idle_release_secs, 0);
        assert_eq!(resolved_cli.data_dir, Some(PathBuf::from("/tmp/cli-data")));
        assert_eq!(resolved_cli.relay_mode, Some(SpeakerRelayMode::Official));

        // Defaults when neither TOML nor CLI sets volume: defaults to 70, clamped to max_volume
        let empty = SpeakerTomlConfig::default();
        let def_cfg = ResolvedRunConfig::resolve(&empty, &RunCliOverrides::default()).unwrap();
        assert_eq!(def_cfg.volume, 70);
        assert_eq!(def_cfg.max_volume, 100);
        assert_eq!(def_cfg.idle_release_secs, DEFAULT_IDLE_RELEASE_SECS);
        assert_eq!(def_cfg.cache_mb, DEFAULT_CACHE_MB);
        assert_eq!(def_cfg.quality, DEFAULT_SPEAKER_QUALITY);

        let low_ceil = ResolvedRunConfig::resolve(
            &empty,
            &RunCliOverrides {
                max_volume: Some(50),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(low_ceil.volume, 50);
    }

    #[test]
    fn validation_rejects_bad_volume_and_private_without_url() {
        let bad_max: SpeakerTomlConfig = toml::from_str("max_volume = 0").unwrap();
        assert!(bad_max.validate().is_err());

        let bad_max_hi: SpeakerTomlConfig = toml::from_str("max_volume = 101").unwrap();
        assert!(bad_max_hi.validate().is_err());

        let bad_vol: SpeakerTomlConfig = toml::from_str("volume = 101").unwrap();
        assert!(bad_vol.validate().is_err());

        let priv_missing: SpeakerTomlConfig = toml::from_str(r#"relay_mode = "private""#).unwrap();
        assert!(priv_missing.validate().is_err());

        let priv_bad_url: SpeakerTomlConfig =
            toml::from_str("relay_mode = \"private\"\nrelay_url = \"ftp://bad\"").unwrap();
        assert!(priv_bad_url.validate().is_err());

        let priv_ok: SpeakerTomlConfig =
            toml::from_str("relay_mode = \"private\"\nrelay_url = \"ws://127.0.0.1:8787/v1/ws\"")
                .unwrap();
        assert!(priv_ok.validate().is_ok());

        let bad_manifest: SpeakerTomlConfig =
            toml::from_str(r#"uncensor_manifests = ["file:///etc/passwd"]"#).unwrap();
        assert!(bad_manifest.validate().is_err());

        let bad_mode = toml::from_str::<SpeakerTomlConfig>(r#"uncensor = "maybe""#);
        assert!(bad_mode.is_err());

        let unc_toml: SpeakerTomlConfig = toml::from_str(
            r#"
uncensor = "on"
uncensor_manifests = ["https://example.com/list_v2.json", "http://127.0.0.1:8080/m.json"]
local_audio_dir = "/srv/music/uncensor"
"#,
        )
        .unwrap();
        unc_toml.validate().unwrap();
        let resolved = ResolvedRunConfig::resolve(&unc_toml, &RunCliOverrides::default()).unwrap();
        assert_eq!(resolved.uncensor, SpeakerUncensorMode::On);
        assert_eq!(
            resolved.uncensor_manifests,
            vec![
                "https://example.com/list_v2.json",
                "http://127.0.0.1:8080/m.json"
            ]
        );
        assert_eq!(
            resolved.local_audio_dir,
            Some(PathBuf::from("/srv/music/uncensor"))
        );

        let cli_override = ResolvedRunConfig::resolve(
            &unc_toml,
            &RunCliOverrides {
                uncensor: Some(SpeakerUncensorMode::Off),
                uncensor_manifests: vec!["https://override.example/list.json".into()],
                local_audio_dir: Some(PathBuf::from("/tmp/local-audio")),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(cli_override.uncensor, SpeakerUncensorMode::Off);
        assert_eq!(
            cli_override.uncensor_manifests,
            vec!["https://override.example/list.json"]
        );
        assert_eq!(
            cli_override.local_audio_dir,
            Some(PathBuf::from("/tmp/local-audio"))
        );
    }

    #[test]
    fn yt_proxy_and_lan_gateway_toml_and_cli_validation_and_upgrade() {
        let empty = SpeakerTomlConfig::default();
        assert_eq!(empty.yt_proxy, None);
        assert!(!empty.yt_lan_gateway);
        assert_eq!(empty.yt_lan_gateway_port, 47480);

        let def_resolved = ResolvedRunConfig::resolve(&empty, &RunCliOverrides::default()).unwrap();
        assert_eq!(def_resolved.yt_proxy, None);
        assert!(!def_resolved.yt_lan_gateway);
        assert_eq!(def_resolved.yt_lan_gateway_port, 47480);

        // socks5:// auto-upgrades to socks5h:// on resolve(), and TOML LAN gateway fields apply
        let yt_toml: SpeakerTomlConfig = toml::from_str(
            r#"
yt_proxy = "socks5://user:pass@127.0.0.1:1080"
yt_lan_gateway = true
yt_lan_gateway_port = 48123
"#,
        )
        .unwrap();
        yt_toml.validate().unwrap();
        let resolved_toml =
            ResolvedRunConfig::resolve(&yt_toml, &RunCliOverrides::default()).unwrap();
        assert_eq!(
            resolved_toml.yt_proxy.as_deref(),
            Some("socks5h://user:pass@127.0.0.1:1080")
        );
        assert!(resolved_toml.yt_lan_gateway);
        assert_eq!(resolved_toml.yt_lan_gateway_port, 48123);

        // CLI overrides TOML proxy, gateway toggle, and port
        let resolved_cli = ResolvedRunConfig::resolve(
            &yt_toml,
            &RunCliOverrides {
                yt_proxy: Some("http://10.0.0.2:3128".into()),
                yt_lan_gateway: Some(false),
                yt_lan_gateway_port: Some(49000),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            resolved_cli.yt_proxy.as_deref(),
            Some("http://10.0.0.2:3128")
        );
        assert!(!resolved_cli.yt_lan_gateway);
        assert_eq!(resolved_cli.yt_lan_gateway_port, 49000);

        // CLI --yt-proxy "" clears TOML proxy
        let cleared = ResolvedRunConfig::resolve(
            &yt_toml,
            &RunCliOverrides {
                yt_proxy: Some("   ".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(cleared.yt_proxy, None);

        // Port 0 is allowed as ephemeral OS-assigned port (used by LAN gateway tests)
        let eph_toml = SpeakerTomlConfig {
            yt_lan_gateway_port: 0,
            ..Default::default()
        };
        assert!(eph_toml.validate().is_ok());
        assert_eq!(
            ResolvedRunConfig::resolve(&eph_toml, &RunCliOverrides::default())
                .unwrap()
                .yt_lan_gateway_port,
            0
        );
        assert_eq!(
            ResolvedRunConfig::resolve(
                &SpeakerTomlConfig::default(),
                &RunCliOverrides {
                    yt_lan_gateway_port: Some(0),
                    ..Default::default()
                },
            )
            .unwrap()
            .yt_lan_gateway_port,
            0
        );

        // Invalid proxy schemes / whitespace / missing port fail validation & resolution
        for bad in [
            "ftp://127.0.0.1:21",
            "socks5://127.0.0.1: 1080",
            "socks5://127.0.0.1",
            "http://bad host:8080",
        ] {
            let bad_toml = SpeakerTomlConfig {
                yt_proxy: Some(bad.into()),
                ..Default::default()
            };
            assert!(
                bad_toml.validate().is_err(),
                "validate() must reject '{bad}'"
            );
            assert!(
                ResolvedRunConfig::resolve(&bad_toml, &RunCliOverrides::default()).is_err(),
                "resolve() must reject TOML '{bad}'"
            );
            assert!(
                ResolvedRunConfig::resolve(
                    &SpeakerTomlConfig::default(),
                    &RunCliOverrides {
                        yt_proxy: Some(bad.into()),
                        ..Default::default()
                    },
                )
                .is_err(),
                "resolve() must reject CLI '{bad}'"
            );
        }
    }

    #[test]
    fn provider_mode_toml_and_cli_resolution() {
        assert_eq!(
            "youtube-only"
                .parse::<SpeakerProviderMode>()
                .unwrap()
                .to_core_mode(),
            MusicProviderMode::YoutubeOnly
        );
        assert_eq!(
            "yandex_only"
                .parse::<SpeakerProviderMode>()
                .unwrap()
                .to_core_mode(),
            MusicProviderMode::YandexOnly
        );
        assert_eq!(
            "HYBRID"
                .parse::<SpeakerProviderMode>()
                .unwrap()
                .to_core_mode(),
            MusicProviderMode::Hybrid
        );
        assert!("spotify".parse::<SpeakerProviderMode>().is_err());

        let toml_cfg: SpeakerTomlConfig =
            toml::from_str(r#"provider_mode = "youtube-only""#).unwrap();
        toml_cfg.validate().unwrap();
        let resolved_toml =
            ResolvedRunConfig::resolve(&toml_cfg, &RunCliOverrides::default()).unwrap();
        assert_eq!(
            resolved_toml.provider_mode,
            Some(SpeakerProviderMode::YoutubeOnly)
        );

        let resolved_cli = ResolvedRunConfig::resolve(
            &toml_cfg,
            &RunCliOverrides {
                provider_mode: Some(SpeakerProviderMode::YandexOnly),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            resolved_cli.provider_mode,
            Some(SpeakerProviderMode::YandexOnly)
        );
    }
}
