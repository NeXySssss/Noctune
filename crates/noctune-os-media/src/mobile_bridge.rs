//! Lock-free/RwLock bridge between `PlayerCore` and mobile OS media controllers
//! (Android Auto `MediaBrowserService` + `MediaSession` JNI, iOS `MPNowPlayingInfoCenter` / CarPlay).

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::OnceLock;
use tokio::sync::mpsc;

/// A single browsable or playable entry in Android Auto / CarPlay media trees.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileMediaItem {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub art_url: String,
    pub browsable: bool,
    pub playable: bool,
}

/// Complete playback snapshot serialized to JSON for Android Auto `MediaSession` / notification.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MobilePlaybackSnapshot {
    pub state: String, // "playing" | "paused" | "buffering" | "stopped"
    pub track_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub art_url: String,
    pub position_ms: i64,
    pub duration_ms: i64,
    pub speed: f32,
    pub is_liked: bool,
    #[serde(default)]
    pub is_disliked: bool,
    pub can_next: bool,
    pub can_prev: bool,
    pub dj_active: bool,
    pub wave_active: bool,
}

/// Commands dispatched from Android Auto / lock-screen notification / Bluetooth head-unit / CarPlay.
#[derive(Debug, Clone)]
pub enum MobileCommand {
    Play,
    Pause,
    PlayPause,
    Stop,
    Next,
    Previous,
    SeekMs(i64),
    ToggleLike,
    ToggleDislike,
    PlayMediaId(String),
    SearchAndPlay(String),
}

#[derive(Default)]
struct BridgeState {
    playback: MobilePlaybackSnapshot,
    /// Map of `parent_id` -> children items (e.g. `"root"`, `"wave"`, `"likes"`, `"playlists"`, `"queue"`, `"offline"`, `"pl:<owner>:<kind>"`).
    browse_tree: HashMap<String, Vec<MobileMediaItem>>,
    cmd_tx: Option<mpsc::UnboundedSender<MobileCommand>>,
}

static BRIDGE: OnceLock<RwLock<BridgeState>> = OnceLock::new();
static SERVICE_START_HOOK: OnceLock<fn()> = OnceLock::new();
static SERVICE_NOTIFY_HOOK: OnceLock<fn()> = OnceLock::new();

pub fn set_service_start_hook(hook: fn()) {
    let _ = SERVICE_START_HOOK.set(hook);
}

pub fn set_service_notify_hook(hook: fn()) {
    let _ = SERVICE_NOTIFY_HOOK.set(hook);
}

pub fn request_playback_service_start() {
    if let Some(hook) = SERVICE_START_HOOK.get() {
        hook();
    }
}

pub fn notify_playback_service_if_alive() {
    if let Some(hook) = SERVICE_NOTIFY_HOOK.get() {
        hook();
    }
}

fn state() -> &'static RwLock<BridgeState> {
    BRIDGE.get_or_init(|| {
        let mut st = BridgeState::default();
        st.playback.state = "stopped".into();
        st.browse_tree.insert("root".into(), default_root_items());
        RwLock::new(st)
    })
}

fn default_root_items() -> Vec<MobileMediaItem> {
    vec![
        MobileMediaItem {
            id: "wave".into(),
            title: "Моя волна".into(),
            subtitle: "Персональный бесконечный поток".into(),
            art_url: String::new(),
            browsable: true,
            playable: false,
        },
        MobileMediaItem {
            id: "likes".into(),
            title: "Мне нравится".into(),
            subtitle: "Любимые треки".into(),
            art_url: String::new(),
            browsable: true,
            playable: false,
        },
        MobileMediaItem {
            id: "playlists".into(),
            title: "Плейлисты".into(),
            subtitle: "Ваши плейлисты".into(),
            art_url: String::new(),
            browsable: true,
            playable: false,
        },
        MobileMediaItem {
            id: "queue".into(),
            title: "Очередь".into(),
            subtitle: "Текущая очередь воспроизведения".into(),
            art_url: String::new(),
            browsable: true,
            playable: false,
        },
        MobileMediaItem {
            id: "offline".into(),
            title: "Офлайн".into(),
            subtitle: "Скачанные треки без интернета".into(),
            art_url: String::new(),
            browsable: true,
            playable: false,
        },
    ]
}

/// Register the `PlayerCore` command receiver so mobile OS / Android Auto actions reach it.
pub fn register_command_channel() -> mpsc::UnboundedReceiver<MobileCommand> {
    let (tx, rx) = mpsc::unbounded_channel();
    state().write().cmd_tx = Some(tx);
    rx
}

/// Update current playback state snapshot from `PlayerCore`.
pub fn update_playback(snap: MobilePlaybackSnapshot) {
    state().write().playback = snap;
}

/// Replace browse tree contents for a given `parent_id`.
pub fn set_browse_children(parent_id: impl Into<String>, items: Vec<MobileMediaItem>) {
    state().write().browse_tree.insert(parent_id.into(), items);
}

/// Read current playback snapshot (e.g. from Android Auto JNI or iOS NowPlaying).
pub fn playback_snapshot() -> MobilePlaybackSnapshot {
    state().read().playback.clone()
}

/// Read current playback snapshot serialized as compact JSON.
pub fn playback_snapshot_json() -> String {
    serde_json::to_string(&playback_snapshot()).unwrap_or_else(|_| "{}".into())
}

/// Read children for `parent_id` serialized as compact JSON array.
pub fn browse_children_json(parent_id: &str) -> String {
    let guard = state().read();
    let items = guard
        .browse_tree
        .get(parent_id)
        .cloned()
        .unwrap_or_else(|| {
            if parent_id == "root" {
                default_root_items()
            } else {
                Vec::new()
            }
        });
    serde_json::to_string(&items).unwrap_or_else(|_| "[]".into())
}

/// Dispatch a command from Android Auto / MediaSession / Bluetooth / CarPlay into `PlayerCore`.
pub fn send_command(cmd: MobileCommand) -> bool {
    if let Some(tx) = state().read().cmd_tx.as_ref() {
        tx.send(cmd).is_ok()
    } else {
        false
    }
}
