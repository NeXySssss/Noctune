use crate::{MediaEventReceiver, MediaStateSnapshot};
use anyhow::Result;
use tokio::sync::mpsc;

/// Cross-platform fallback controller for Windows (SMTC) / macOS (NowPlaying) / Android (MediaSession).
pub struct OsMediaController;

impl OsMediaController {
    pub async fn start(_bus_suffix: Option<&str>, _enable_tray: bool) -> Result<(Self, MediaEventReceiver)> {
        let (_tx, rx) = mpsc::unbounded_channel();
        Ok((Self, rx))
    }

    pub fn bus_name(&self) -> &str {
        "native"
    }

    pub fn set_menubar_widget_enabled(&self, _enabled: bool) {}

    pub async fn update(&self, _next: MediaStateSnapshot) {}

    pub async fn emit_seeked(&self, _position_us: i64) {}
}
