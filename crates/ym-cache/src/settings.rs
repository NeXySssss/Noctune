use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use ym_api::AudioQuality;
use ym_audio::EqSettings;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RepeatMode {
    #[default]
    None,
    Playlist,
    Track,
}

impl RepeatMode {
    pub fn cycle(self) -> Self {
        match self {
            Self::None => Self::Playlist,
            Self::Playlist => Self::Track,
            Self::Track => Self::None,
        }
    }

    pub fn mpris_str(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Playlist => "Playlist",
            Self::Track => "Track",
        }
    }

    pub fn from_mpris(s: &str) -> Self {
        match s {
            "Playlist" => Self::Playlist,
            "Track" => Self::Track,
            _ => Self::None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub quality: AudioQuality,
    pub volume: f32,
    pub muted: bool,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub normalization: bool,
    pub crossfade_secs: f32,
    pub eq: EqSettings,
    pub max_cache_mb: u64,
    pub minimize_to_tray: bool,
    pub ynison_enabled: bool,
    pub discord_rpc_enabled: bool,
    pub ui_scale: f32,
    pub sidebar_width: f32,
    pub right_panel_width: f32,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            quality: AudioQuality::Lossless,
            volume: 0.15,
            muted: false,
            shuffle: false,
            repeat: RepeatMode::None,
            normalization: true,
            crossfade_secs: 0.0,
            eq: EqSettings::flat(),
            max_cache_mb: 1024,
            minimize_to_tray: true,
            ynison_enabled: true,
            discord_rpc_enabled: true,
            ui_scale: 1.0,
            sidebar_width: 274.0,
            right_panel_width: 302.0,
        }
    }
}

/// Detect portable mode:
/// Active if `YM_PORTABLE_DIR` is set, `--portable` was passed, or a `portable` / `portable.txt`
/// marker file (or `data/` folder) exists right next to the executable.
pub fn portable_root() -> Option<PathBuf> {
    if let Some(env_dir) = std::env::var_os("YM_PORTABLE_DIR") {
        if !env_dir.is_empty() {
            return Some(PathBuf::from(env_dir));
        }
    }
    let exe_dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let has_flag = std::env::args().any(|a| a == "--portable");
    if has_flag
        || exe_dir.join("portable").exists()
        || exe_dir.join("portable.txt").exists()
        || exe_dir.join("data").is_dir()
    {
        return Some(exe_dir.join("data"));
    }
    None
}

pub fn config_dir() -> PathBuf {
    if let Some(root) = portable_root() {
        return root.join("config");
    }
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("ym-native")
}

pub fn data_dir() -> PathBuf {
    if let Some(root) = portable_root() {
        return root.join("library");
    }
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("ym-native")
}

pub fn cache_dir() -> PathBuf {
    if let Some(root) = portable_root() {
        return root.join("cache");
    }
    dirs::cache_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("ym-native")
}

pub fn settings_path() -> PathBuf {
    config_dir().join("settings.json")
}

impl AppSettings {
    pub fn load() -> Self {
        std::fs::read_to_string(settings_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<()> {
        let p = settings_path();
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&p, serde_json::to_string_pretty(self)?)?;
        Ok(())
    }
}
