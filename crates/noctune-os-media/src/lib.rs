use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use noctune_cache::RepeatMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaPlaybackOrigin {
    #[default]
    YmFlac,
    Yt,
    YtFallback,
    YtUncut,
}

impl MediaPlaybackOrigin {
    pub fn badge_str(self) -> &'static str {
        match self {
            Self::YmFlac => "YM FLAC",
            Self::Yt => "YT",
            Self::YtFallback => "YT FALLBACK",
            Self::YtUncut => "YT UNCUT",
        }
    }

    pub fn is_youtube(self) -> bool {
        !matches!(self, Self::YmFlac)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PlaybackStatus {
    Playing,
    Paused,
    #[default]
    Stopped,
}

impl PlaybackStatus {
    pub fn as_mpris(self) -> &'static str {
        match self {
            Self::Playing => "Playing",
            Self::Paused => "Paused",
            Self::Stopped => "Stopped",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MediaStateSnapshot {
    pub status: PlaybackStatus,
    pub track_id: String,
    pub title: String,
    pub artists: Vec<String>,
    pub album: String,
    /// Exact track URL (`https://music.yandex.ru/album/<aid>/track/<tid>` or `https://music.youtube.com/watch?v=<vid>`).
    pub track_url: String,
    /// Local `file:///...` URL to cached cover image (or HTTPS fallback).
    pub art_url: String,
    pub duration_us: i64,
    pub position_us: i64,
    pub playback_speed: f64,
    pub volume: f64,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub can_go_next: bool,
    pub can_go_previous: bool,
    pub is_liked: bool,
    #[serde(default)]
    pub origin: MediaPlaybackOrigin,
}

#[derive(Debug, Clone)]
pub enum MediaEvent {
    Play,
    Pause,
    PlayPause,
    Stop,
    Next,
    Previous,
    SeekOffsetUs(i64),
    SetPositionUs(i64),
    SetVolume(f64),
    SetShuffle(bool),
    SetRepeat(RepeatMode),
    Raise,
    ToggleWindow,
    ToggleLike,
    Quit,
}

pub mod discord;
pub mod mobile_bridge;
pub use discord::{DiscordPresence, DiscordRpcClient};
pub use mobile_bridge::{
    LiveActivitySnapshot, MobileCommand, MobileMediaItem, MobilePlaybackSnapshot,
};

#[cfg(all(target_os = "linux", feature = "linux-dbus"))]
mod linux;

#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "ios")]
mod ios;

#[cfg(target_os = "windows")]
mod windows;

#[cfg(not(any(
    all(target_os = "linux", feature = "linux-dbus"),
    target_os = "macos",
    target_os = "ios",
    target_os = "windows"
)))]
mod fallback;

#[cfg(all(target_os = "linux", feature = "linux-dbus"))]
pub use linux::OsMediaController;

#[cfg(target_os = "macos")]
pub use macos::OsMediaController;

#[cfg(target_os = "ios")]
pub use ios::OsMediaController;

#[cfg(target_os = "windows")]
pub use windows::OsMediaController;

#[cfg(not(any(
    all(target_os = "linux", feature = "linux-dbus"),
    target_os = "macos",
    target_os = "ios",
    target_os = "windows"
)))]
pub use fallback::OsMediaController;

pub type MediaEventReceiver = mpsc::UnboundedReceiver<MediaEvent>;
pub type MediaEventSender = mpsc::UnboundedSender<MediaEvent>;
