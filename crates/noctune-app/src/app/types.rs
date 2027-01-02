use crate::icons::{icon, Icon};
use crate::theme;
use crate::widgets::soft_card_shadow;
use gpui::{div, point, prelude::*, px, Context, FontWeight, ScrollHandle, Window};
use noctune_api::{Album, Playlist, Track};
use noctune_core::{PlaybackOrigin, YtTrack};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Page {
    Home,
    Wave,
    AiPlaylist,
    Search,
    Collection(CollectionTab),
    Artist(String),
    Album(String),
    Playlist { owner_uid: u64, kind: u64 },
    Modules,
    Stats,
    Eq,
    Profile,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum ModulesTab {
    #[default]
    All,
    Audio,
    Visual,
    Library,
    Sync,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsOverlay {
    YouTube,
    YouTubeTransport,
    Connect,
    CloudSync,
    Integrations,
    Seasonal,
    Storage,
    System,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ConnectSheetTab {
    #[default]
    Pair,
    Devices,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ConnectPairTab {
    #[default]
    Qr,
    Code,
    Link,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum TrackSortMode {
    #[default]
    Default,
    Title,
    Artist,
    Duration,
    Bpm,
    Rating,
}

impl TrackSortMode {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Default => "По порядку",
            Self::Title => "Название",
            Self::Artist => "Артист",
            Self::Duration => "Длительность",
            Self::Bpm => "BPM",
            Self::Rating => "Рейтинг ★",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollectionTab {
    Likes,
    Playlists,
    Albums,
    Artists,
    History,
    Offline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RightTab {
    Menu,
    Library,
    NowPlaying,
    Queue,
    Lyrics,
    Eq,
}

#[derive(Debug, Clone)]
pub(super) struct HistoryEntry {
    pub(super) page: Page,
    pub(super) scroll_y: f32,
    pub(super) search_tab: SearchTab,
    pub(super) track_tag_filter: Option<String>,
}

#[derive(Debug, Clone)]
pub(super) enum ToastUndoAction {
    Dislike {
        track: Track,
        was_liked: bool,
    },
    Unlike {
        track: Track,
    },
    ClearQueue {
        upcoming: Vec<Track>,
    },
    RemoveQueueTrack {
        track: Track,
    },
    AiPlaylistRemove {
        track: noctune_core::AiPlaylistTrack,
        index: usize,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchTab {
    All,
    Tracks,
    Artists,
    Albums,
    Playlists,
}

impl SearchTab {
    pub(super) fn api_type(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Tracks => "track",
            Self::Artists => "artist",
            Self::Albums => "album",
            Self::Playlists => "playlist",
        }
    }
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::All => "Всё",
            Self::Tracks => "Треки",
            Self::Artists => "Артисты",
            Self::Albums => "Альбомы",
            Self::Playlists => "Плейлисты",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TrackSource {
    LikedAll,
    LikedFiltered,
    History,
    Offline,
    Search,
    ArtistPopular,
    Album,
    Playlist,
    HomeChart(usize),
}

pub(super) enum HomeBlock {
    Playlists { title: String, items: Vec<Playlist> },
    Albums { title: String, items: Vec<Album> },
    Chart { title: String, tracks: Vec<Track> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum ReleaseFilter {
    #[default]
    All,
    Albums,
    Singles,
}

impl ReleaseFilter {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::All => "Все",
            Self::Albums => "Альбомы",
            Self::Singles => "Синглы",
        }
    }

    pub(super) fn matches(self, album: &Album) -> bool {
        match self {
            Self::All => true,
            Self::Albums => album.is_full_album(),
            Self::Singles => album.is_single(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum ArtistAlbumSort {
    #[default]
    Newest,
    Popular,
}

impl ArtistAlbumSort {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Newest => "Новые",
            Self::Popular => "Популярные",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ResizeEdge {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct ResizeDrag {
    pub(super) edge: ResizeEdge,
    pub(super) start_x: f32,
    pub(super) start_width: f32,
}

#[derive(Debug, Clone)]
pub(super) struct TrackContextMenu {
    pub(super) track: Track,
    pub(super) index: usize,
    pub(super) removable_playlist_kind: Option<u64>,
    pub(super) queue_index: Option<usize>,
    pub(super) queue_revision: Option<u64>,
    pub(super) x: f32,
    pub(super) y: f32,
}

pub(super) fn album_key(id: &str) -> String {
    format!("alb:{id}")
}

pub(super) fn playlist_key(owner_uid: u64, kind: u64) -> String {
    format!("pl:{owner_uid}:{kind}")
}

#[derive(Debug, Clone)]
pub(super) struct DragLibraryItem {
    pub(super) key: String,
    pub(super) title: String,
    pub(super) subtitle: String,
}

pub(super) struct DragPreview {
    pub(super) title: String,
    pub(super) subtitle: String,
}

impl Render for DragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_2()
            .max_w(px(240.))
            .rounded(px(9.))
            .bg(theme::with_alpha(theme::bg_popover(), 0.93))
            .border_1()
            .border_color(theme::accent_gold())
            .shadow(soft_card_shadow())
            .flex()
            .items_center()
            .gap_2()
            .child(icon(Icon::Folder, 15.0, theme::accent_gold()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::white())
                            .child(self.title.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child(self.subtitle.clone()),
                    ),
            )
    }
}

#[derive(Debug, Clone)]
pub(super) struct LibraryContextMenu {
    pub(super) key: String,
    pub(super) original_title: String,
    pub(super) cover_url: Option<String>,
    pub(super) is_album: bool,
    pub(super) wave_seed: String,
    pub(super) x: f32,
    pub(super) y: f32,
}

#[derive(Debug, Clone)]
pub(super) struct FolderPopover {
    pub(super) folder_id: String,
    pub(super) x: f32,
    pub(super) y: f32,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct ConnectPopover {
    pub(super) x: f32,
    pub(super) y: f32,
}

#[derive(Debug, Clone)]
pub(super) struct FolderContextMenu {
    pub(super) folder_id: String,
    pub(super) x: f32,
    pub(super) y: f32,
}

#[derive(Debug, Clone)]
pub(super) struct ArtistContextMenu {
    pub(super) artist_id: String,
    pub(super) artist_name: String,
    pub(super) cover_url: Option<String>,
    pub(super) x: f32,
    pub(super) y: f32,
}

#[derive(Debug, Clone)]
pub(super) enum InputModal {
    RenameLibraryItem {
        key: String,
        original_title: String,
    },
    CreateFolder {
        initial_item: Option<String>,
    },
    RenameFolder {
        folder_id: String,
    },
    SaveWavePreset {
        seeds: Vec<String>,
        subtitle: String,
        cover_url: Option<String>,
        capture_live_session: bool,
    },
    RenameWavePreset {
        preset_id: String,
    },
    RenameMultivibeRoom {
        room_id: String,
    },
    SaveQueueAsPlaylist,
    AddTrackTag {
        track_id: String,
        track_title: String,
    },
    SetLocalAudioOverride {
        track_id: String,
        track_title: String,
    },
    AddBookmark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WavePresetsTab {
    Saved,
    Recent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WaveCatalogTab {
    Dashboard,
    Generative,
    MicroGenres,
    Genres,
    Moods,
    Activities,
    Epochs,
    Languages,
    Personal,
    Mixes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ActiveField {
    None,
    Search,
    LikesFilter,
    PlaylistFilter,
    OfflineFilter,
    PlaylistPickerNew,
    WaveStationSearch,
    MultivibeJoin,
    AiPlaylistPrompt,
    AiPlaylistGenreSearch,
    AiPlaylistTitle,
    NewPlaylist,
    RenamePlaylist,
    AuthToken,
    ModalInput,
    PowerBar,
    ModuleWledUrl,
    ModuleHaUrl,
    ModuleHaToken,
    ModuleHaEntity,
    ModuleJamUrl,
    ModuleBackupPath,
    ModuleCombineTitle,
    ModuleUncensorManifest,
    SyncWebDavUrl,
    SyncWebDavUser,
    SyncWebDavPass,
    SyncWebDavDir,
    SyncNostrKey,
    ConnectDeviceName,
    ConnectRelayUrl,
    ConnectSpakeCode,
    ConnectPairUri,
    YtProxyUrl,
    YtGatewayPort,
    YtCookieImport,
    YtPlaylistImport,
    SettingsSearch,
}

#[derive(Debug, Clone)]
pub(crate) struct YtVersionsModalState {
    pub(crate) track: Track,
    pub(crate) loading: bool,
    pub(crate) versions: Vec<YtTrack>,
    pub(crate) error: Option<String>,
}

/// Extracts a truthful compact codec pill from the active stream's `quality_badge`
/// (e.g. `"FLAC · 16-bit 44.1 kHz"` -> `"FLAC"`, `"AAC 256"` -> `"AAC"`, `"MP3 320"` -> `"MP3"`).
/// Returns `None` when the badge is empty or carries no codec name so the UI never fabricates `"FLAC"`.
pub(crate) fn compact_quality_pill_from_badge(quality_badge: &str) -> Option<&'static str> {
    let trimmed = quality_badge.trim();
    if trimmed.is_empty() {
        return None;
    }
    let upper = trimmed.to_ascii_uppercase();
    if upper.contains("FLAC") {
        Some("FLAC")
    } else if upper.contains("ALAC") {
        Some("ALAC")
    } else if upper.contains("WAV") {
        Some("WAV")
    } else if upper.contains("AAC") {
        Some("AAC")
    } else if upper.contains("OPUS") {
        Some("OPUS")
    } else if upper.contains("OGG") {
        Some("OGG")
    } else if upper.contains("M4A") {
        Some("M4A")
    } else if upper.contains("MP3") {
        Some("MP3")
    } else {
        None
    }
}

/// Compact source/origin pill for track rows, right-panel queue, and player bar.
/// Returns `(label, is_youtube)`.
///
/// For Yandex streams (`PlaybackOrigin::YmFlac`), the pill reflects the actual active
/// `quality_badge` codec (`"FLAC"`, `"AAC"`, `"MP3"`, etc.) instead of unconditionally
/// claiming `"FLAC"` when the user selected a non-lossless quality tier.
pub(crate) fn origin_badge_for_track(
    track: &Track,
    active_id: Option<&str>,
    active_origin: PlaybackOrigin,
    active_quality_badge: &str,
) -> Option<(&'static str, bool /* is_yt */)> {
    if active_id == Some(track.id.as_str()) {
        return match active_origin {
            PlaybackOrigin::YmFlac => {
                if track.is_youtube() {
                    Some(("ТОЛЬКО YT", true))
                } else {
                    compact_quality_pill_from_badge(active_quality_badge).map(|lbl| (lbl, false))
                }
            }
            PlaybackOrigin::Yt => Some(("ТОЛЬКО YT", true)),
            PlaybackOrigin::YtFallback => Some(("ЯМ → YT", true)),
            PlaybackOrigin::YtUncut => Some(("ЯМ · UNCUT", true)),
        };
    }
    if track.is_youtube() {
        Some(("ТОЛЬКО YT", true))
    } else {
        None
    }
}

/// Mode-aware wrapper around [`origin_badge_for_track`] that suppresses redundant `"ТОЛЬКО YT"` badges
/// when the app is running in pure YouTube Music mode (every track is already from YT).
pub(crate) fn origin_badge_for_track_in_mode(
    track: &Track,
    active_id: Option<&str>,
    active_origin: PlaybackOrigin,
    active_quality_badge: &str,
    youtube_only: bool,
) -> Option<(&'static str, bool /* is_yt */)> {
    let badge = origin_badge_for_track(track, active_id, active_origin, active_quality_badge)?;
    if youtube_only && badge.0 == "ТОЛЬКО YT" {
        None
    } else {
        Some(badge)
    }
}

/// Inertial monitor-VSync smooth vertical scroll wrapper around GPUI's `ScrollHandle`.
/// Intercepts mouse-wheel / trackpad `ScrollEvent` ticks and exponentially damps `offset().y`
/// toward a strictly clamped target, settling cleanly to 0% CPU once velocity < 0.35px.
pub(super) struct SmoothScroll {
    pub(super) handle: ScrollHandle,
    pub(super) target_y: f32,
    pub(super) active_y: bool,
}

/// Pure vertical wheel math shared by `SmoothScroll` and unit tests.
/// Returns `Some(new_target_y)` when the scroll view should consume the wheel event,
/// or `None` when deltas are non-finite/horizontal or the view cannot scroll further in that direction.
pub(super) fn compute_vertical_wheel_target(
    cur_y: f32,
    prev_target_y: f32,
    active_y: bool,
    max_y: f32,
    dx: f32,
    dy: f32,
    precise: bool,
) -> Option<f32> {
    if !dx.is_finite()
        || !dy.is_finite()
        || !cur_y.is_finite()
        || !max_y.is_finite()
        || max_y <= 0.5
    {
        return None;
    }
    if dy.abs() < 0.05 || (precise && dx.abs() > dy.abs() * 1.25) {
        return None;
    }
    let base = if active_y && prev_target_y.is_finite() {
        prev_target_y
    } else {
        cur_y
    };
    let next = (base + dy).clamp(-max_y, 0.0);
    if (next - cur_y).abs() <= 0.35 && (next - base).abs() <= 0.35 {
        return None;
    }
    Some(next)
}

impl SmoothScroll {
    pub(super) fn new() -> Self {
        Self {
            handle: ScrollHandle::new(),
            target_y: 0.0,
            active_y: false,
        }
    }

    pub(super) fn on_wheel(&mut self, ev: &gpui::ScrollEvent) -> bool {
        let (dx, dy) = match ev.delta {
            gpui::ScrollDelta::Lines(d) => (d.x * 68.0, d.y * 68.0),
            gpui::ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y)),
        };
        let max_y = f32::from(self.handle.max_offset().y).max(0.0);
        let cur_y = f32::from(self.handle.offset().y);
        let Some(next) = compute_vertical_wheel_target(
            cur_y,
            self.target_y,
            self.active_y,
            max_y,
            dx,
            dy,
            ev.delta.precise(),
        ) else {
            return false;
        };
        self.target_y = next;
        self.active_y = (self.target_y - cur_y).abs() > 0.35;
        true
    }

    pub(super) fn tick(&mut self, dt: f32) -> bool {
        if !self.active_y {
            return false;
        }
        let cur = self.handle.offset();
        let cur_y = f32::from(cur.y);
        let max_y = f32::from(self.handle.max_offset().y).max(0.0);
        self.target_y = self.target_y.clamp(-max_y, 0.0);
        let next_y = theme::damp(cur_y, self.target_y, 13.5, dt);
        if (next_y - self.target_y).abs() <= 0.35 {
            self.handle.set_offset(point(cur.x, px(self.target_y)));
            self.active_y = false;
            return true;
        }
        self.handle.set_offset(point(cur.x, px(next_y)));
        true
    }

    pub(super) fn reset(&mut self) {
        self.target_y = 0.0;
        self.active_y = false;
        self.handle.set_offset(point(px(0.), px(0.)));
    }

    pub(super) fn set_y(&mut self, y: f32) {
        let clamped = y.min(0.0);
        self.target_y = clamped;
        self.active_y = false;
        self.handle.set_offset(point(px(0.), px(clamped)));
    }

    pub(super) fn scroll_to_smooth(&mut self, y: f32) {
        let cur_y = f32::from(self.handle.offset().y);
        self.target_y = y.min(0.0);
        self.active_y = (self.target_y - cur_y).abs() > 0.5;
    }
}

impl std::ops::Deref for SmoothScroll {
    type Target = ScrollHandle;
    fn deref(&self) -> &Self::Target {
        &self.handle
    }
}

/// Pure horizontal wheel math shared by `SmoothScrollX` and unit tests.
/// Returns `Some(new_target_x)` when the horizontal shelf should consume the wheel event,
/// or `None` when the shelf cannot scroll further in that direction (allowing parent vertical scroll).
pub(super) fn compute_horizontal_wheel_target(
    cur_x: f32,
    prev_target_x: f32,
    active_x: bool,
    max_x: f32,
    dx: f32,
    dy: f32,
) -> Option<f32> {
    if !dx.is_finite()
        || !dy.is_finite()
        || !cur_x.is_finite()
        || !max_x.is_finite()
        || max_x <= 0.5
    {
        return None;
    }
    let delta = if dx.abs() >= dy.abs() { dx } else { dy };
    if delta.abs() < 0.05 {
        return None;
    }
    let base = if active_x && prev_target_x.is_finite() {
        prev_target_x
    } else {
        cur_x
    };
    let next = (base + delta).clamp(-max_x, 0.0);
    if (next - cur_x).abs() <= 0.35 && (next - base).abs() <= 0.35 {
        return None;
    }
    Some(next)
}

/// Initial batch size and per-click increment for expanded release grids on `Page::Home`.
pub(super) const DEFAULT_EXPANDED_GRID_LIMIT: usize = 24;

/// Inertial monitor-VSync smooth horizontal scroll wrapper around GPUI's `ScrollHandle`.
/// Converts vertical mouse-wheel ticks over horizontal shelves into smooth horizontal scrolling.
pub(super) struct SmoothScrollX {
    pub(super) handle: ScrollHandle,
    pub(super) target_x: f32,
    pub(super) active_x: bool,
    pub(super) visible_limit: usize,
}

impl SmoothScrollX {
    pub(super) fn new() -> Self {
        Self {
            handle: ScrollHandle::new(),
            target_x: 0.0,
            active_x: false,
            visible_limit: DEFAULT_EXPANDED_GRID_LIMIT,
        }
    }

    pub(super) fn on_wheel(&mut self, ev: &gpui::ScrollEvent) -> bool {
        let (dx, dy) = match ev.delta {
            gpui::ScrollDelta::Lines(d) => (d.x * 92.0, d.y * 92.0),
            gpui::ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y)),
        };
        let max_x = f32::from(self.handle.max_offset().x).max(0.0);
        let cur_x = f32::from(self.handle.offset().x);
        let Some(next) =
            compute_horizontal_wheel_target(cur_x, self.target_x, self.active_x, max_x, dx, dy)
        else {
            return false;
        };
        self.target_x = next;
        self.active_x = (self.target_x - cur_x).abs() > 0.35;
        true
    }

    pub(super) fn tick(&mut self, dt: f32) -> bool {
        if !self.active_x {
            return false;
        }
        let cur = self.handle.offset();
        let cur_x = f32::from(cur.x);
        let max_x = f32::from(self.handle.max_offset().x).max(0.0);
        self.target_x = self.target_x.clamp(-max_x, 0.0);
        let next_x = theme::damp(cur_x, self.target_x, 14.0, dt);
        if (next_x - self.target_x).abs() <= 0.35 {
            self.handle.set_offset(point(px(self.target_x), cur.y));
            self.active_x = false;
            return true;
        }
        self.handle.set_offset(point(px(next_x), cur.y));
        true
    }

    pub(super) fn show_more(&mut self, batch: usize, total: usize) {
        let cur = self.visible_limit.max(DEFAULT_EXPANDED_GRID_LIMIT);
        let cap = total.max(DEFAULT_EXPANDED_GRID_LIMIT);
        self.visible_limit = cur.saturating_add(batch).min(cap);
    }

    pub(super) fn reset(&mut self) {
        self.target_x = 0.0;
        self.active_x = false;
        self.visible_limit = DEFAULT_EXPANDED_GRID_LIMIT;
        self.handle.set_offset(point(px(0.), px(0.)));
    }
}

impl std::ops::Deref for SmoothScrollX {
    type Target = ScrollHandle;
    fn deref(&self) -> &Self::Target {
        &self.handle
    }
}

const TRACKPAD_NAV_COMMIT_PX: f32 = 76.0;
const TRACKPAD_NAV_FLICK_PX: f32 = 48.0;
const TRACKPAD_NAV_INDICATOR_START_PX: f32 = 14.0;
const TRACKPAD_NAV_RATIO: f32 = 1.6;
const TRACKPAD_NAV_MOMENTUM_MS: u64 = 350;
const TRACKPAD_NAV_COOLDOWN_MS: u64 = 380;
const TRACKPAD_NAV_HORIZ_SUPPRESS_MS: u64 = 350;
const TRACKPAD_NAV_IMPLICIT_GAP_MS: u64 = 180;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TrackpadNavAction {
    None,
    Back,
    Forward,
}

/// Two-finger horizontal trackpad swipe recognizer for browser-style Back/Forward navigation.
/// Filters out macOS post-lift momentum coasting, vertical scrolling wobble, and horizontal
/// carousel / EQ fader scrolls.
pub(super) struct TrackpadNavGesture {
    accum_x: f32,
    accum_y: f32,
    in_gesture: bool,
    triggered_in_gesture: bool,
    last_event_at: Option<std::time::Instant>,
    momentum_lock_until: Option<std::time::Instant>,
    cooldown_until: Option<std::time::Instant>,
    last_horiz_scroll_at: Option<std::time::Instant>,
}

impl TrackpadNavGesture {
    pub(super) fn new() -> Self {
        Self {
            accum_x: 0.0,
            accum_y: 0.0,
            in_gesture: false,
            triggered_in_gesture: false,
            last_event_at: None,
            momentum_lock_until: None,
            cooldown_until: None,
            last_horiz_scroll_at: None,
        }
    }

    pub(super) fn note_horizontal_scroll(&mut self) {
        self.last_horiz_scroll_at = Some(std::time::Instant::now());
        self.reset();
    }

    pub(super) fn reset(&mut self) {
        self.accum_x = 0.0;
        self.accum_y = 0.0;
        self.in_gesture = false;
        self.triggered_in_gesture = false;
    }

    pub(super) fn on_scroll(
        &mut self,
        ev: &gpui::ScrollEvent,
        can_back: bool,
        can_forward: bool,
    ) -> TrackpadNavAction {
        let (dx, dy) = match ev.delta {
            gpui::ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y)),
            gpui::ScrollDelta::Lines(d) => (d.x * 68.0, d.y * 68.0),
        };
        self.on_scroll_at(
            dx,
            dy,
            ev.delta.precise(),
            ev.touch_phase,
            can_back,
            can_forward,
            std::time::Instant::now(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn on_scroll_at(
        &mut self,
        dx: f32,
        dy: f32,
        precise: bool,
        phase: gpui::TouchPhase,
        can_back: bool,
        can_forward: bool,
        now: std::time::Instant,
    ) -> TrackpadNavAction {
        use std::time::Duration;
        if !precise {
            return TrackpadNavAction::None;
        }
        if self
            .last_horiz_scroll_at
            .is_some_and(|t| now.saturating_duration_since(t) < Duration::from_millis(TRACKPAD_NAV_HORIZ_SUPPRESS_MS))
        {
            self.reset();
            return TrackpadNavAction::None;
        }
        match phase {
            gpui::TouchPhase::Started => {
                self.momentum_lock_until = None;
                self.accum_x = 0.0;
                self.accum_y = 0.0;
                self.in_gesture = true;
                self.triggered_in_gesture = false;
                self.last_event_at = Some(now);
                TrackpadNavAction::None
            }
            gpui::TouchPhase::Cancelled => {
                self.reset();
                self.momentum_lock_until = Some(now + Duration::from_millis(TRACKPAD_NAV_MOMENTUM_MS));
                TrackpadNavAction::None
            }
            gpui::TouchPhase::Ended => {
                let cooldown_ok = self.cooldown_until.is_none_or(|t| now >= t);
                let action = if !self.triggered_in_gesture
                    && cooldown_ok
                    && self.accum_x.abs() >= TRACKPAD_NAV_FLICK_PX
                    && self.accum_x.abs() >= self.accum_y.abs() * TRACKPAD_NAV_RATIO
                {
                    if self.accum_x > 0.0 && can_back {
                        TrackpadNavAction::Back
                    } else if self.accum_x < 0.0 && can_forward {
                        TrackpadNavAction::Forward
                    } else {
                        TrackpadNavAction::None
                    }
                } else {
                    TrackpadNavAction::None
                };
                if action != TrackpadNavAction::None {
                    self.cooldown_until = Some(now + Duration::from_millis(TRACKPAD_NAV_COOLDOWN_MS));
                }
                self.reset();
                self.momentum_lock_until = Some(now + Duration::from_millis(TRACKPAD_NAV_MOMENTUM_MS));
                action
            }
            gpui::TouchPhase::Moved => {
                if self.momentum_lock_until.is_some_and(|t| now < t) {
                    return TrackpadNavAction::None;
                }
                if !self.in_gesture {
                    if self
                        .last_event_at
                        .is_none_or(|t| now.saturating_duration_since(t) > Duration::from_millis(TRACKPAD_NAV_IMPLICIT_GAP_MS))
                    {
                        self.accum_x = 0.0;
                        self.accum_y = 0.0;
                        self.triggered_in_gesture = false;
                    }
                    self.in_gesture = true;
                }
                self.last_event_at = Some(now);
                if self.triggered_in_gesture || self.cooldown_until.is_some_and(|t| now < t) {
                    return TrackpadNavAction::None;
                }
                if !dx.is_finite() || !dy.is_finite() {
                    return TrackpadNavAction::None;
                }
                let next_x = self.accum_x + dx;
                self.accum_x = if (next_x > 0.0 && !can_back) || (next_x < 0.0 && !can_forward) {
                    0.0
                } else {
                    next_x
                };
                self.accum_y += dy;
                if self.accum_x.abs() >= TRACKPAD_NAV_COMMIT_PX
                    && self.accum_x.abs() >= self.accum_y.abs() * TRACKPAD_NAV_RATIO
                {
                    if self.accum_x > 0.0 && can_back {
                        self.triggered_in_gesture = true;
                        self.cooldown_until =
                            Some(now + Duration::from_millis(TRACKPAD_NAV_COOLDOWN_MS));
                        self.accum_x = 0.0;
                        self.accum_y = 0.0;
                        return TrackpadNavAction::Back;
                    }
                    if self.accum_x < 0.0 && can_forward {
                        self.triggered_in_gesture = true;
                        self.cooldown_until =
                            Some(now + Duration::from_millis(TRACKPAD_NAV_COOLDOWN_MS));
                        self.accum_x = 0.0;
                        self.accum_y = 0.0;
                        return TrackpadNavAction::Forward;
                    }
                }
                TrackpadNavAction::None
            }
        }
    }

    pub(super) fn indicator(&self, can_back: bool, can_forward: bool) -> Option<(bool, f32)> {
        self.indicator_at(can_back, can_forward, std::time::Instant::now())
    }

    pub(super) fn indicator_at(
        &self,
        can_back: bool,
        can_forward: bool,
        now: std::time::Instant,
    ) -> Option<(bool, f32)> {
        if !self.in_gesture || self.triggered_in_gesture {
            return None;
        }
        if self
            .last_event_at
            .is_some_and(|t| now.saturating_duration_since(t) > std::time::Duration::from_millis(220))
        {
            return None;
        }
        if self.accum_x.abs() < TRACKPAD_NAV_INDICATOR_START_PX
            || self.accum_x.abs() < self.accum_y.abs() * 1.5
        {
            return None;
        }
        if self.accum_x > 0.0 && can_back {
            Some((true, (self.accum_x / TRACKPAD_NAV_COMMIT_PX).clamp(0.0, 1.0)))
        } else if self.accum_x < 0.0 && can_forward {
            Some((false, (-self.accum_x / TRACKPAD_NAV_COMMIT_PX).clamp(0.0, 1.0)))
        } else {
            None
        }
    }

    pub(super) fn expire_stale(&mut self, now: std::time::Instant) -> bool {
        if self.in_gesture
            && self
                .last_event_at
                .is_some_and(|t| now.saturating_duration_since(t) > std::time::Duration::from_millis(240))
        {
            self.reset();
            return true;
        }
        false
    }
}

#[cfg(test)]
mod smooth_scroll_x_tests {
    use super::{
        compute_horizontal_wheel_target, SmoothScrollX, DEFAULT_EXPANDED_GRID_LIMIT,
    };
    use gpui::{point, px};

    #[test]
    fn wheel_down_scrolls_right_and_clamps_to_shelf_bounds() {
        // Wheel down (negative dy) over a 600px overflowing shelf moves offset.x negative (right)
        let t1 = compute_horizontal_wheel_target(0.0, 0.0, false, 600.0, 0.0, -92.0);
        assert_eq!(t1, Some(-92.0));
        // Further wheel down accumulates toward -600.0 and clamps
        let t2 = compute_horizontal_wheel_target(-550.0, -550.0, false, 600.0, 0.0, -120.0);
        assert_eq!(t2, Some(-600.0));
        // Already at right edge -> passthrough (None) so parent page can scroll vertically
        assert_eq!(
            compute_horizontal_wheel_target(-600.0, -600.0, false, 600.0, 0.0, -92.0),
            None
        );
        // Wheel up from right edge scrolls left back toward 0.0
        assert_eq!(
            compute_horizontal_wheel_target(-600.0, -600.0, false, 600.0, 0.0, 92.0),
            Some(-508.0)
        );
        // Already at left edge -> wheel up passes through
        assert_eq!(
            compute_horizontal_wheel_target(0.0, 0.0, false, 600.0, 0.0, 92.0),
            None
        );
    }

    #[test]
    fn non_overflowing_shelf_passes_through_and_native_dx_takes_precedence() {
        assert_eq!(
            compute_horizontal_wheel_target(0.0, 0.0, false, 0.0, 0.0, -92.0),
            None
        );
        // Trackpad horizontal swipe (dx) wins over smaller dy
        assert_eq!(
            compute_horizontal_wheel_target(-100.0, -100.0, false, 500.0, -60.0, 10.0),
            Some(-160.0)
        );
    }

    #[test]
    fn show_more_batches_and_reset_restores_scroll_and_limit() {
        let mut s = SmoothScrollX::new();
        assert_eq!(s.visible_limit, DEFAULT_EXPANDED_GRID_LIMIT);

        s.target_x = -420.0;
        s.active_x = true;
        s.handle.set_offset(point(px(-300.0), px(0.0)));

        s.show_more(DEFAULT_EXPANDED_GRID_LIMIT, 60);
        assert_eq!(s.visible_limit, 48);
        s.show_more(DEFAULT_EXPANDED_GRID_LIMIT, 60);
        assert_eq!(s.visible_limit, 60);
        s.show_more(DEFAULT_EXPANDED_GRID_LIMIT, 60);
        assert_eq!(s.visible_limit, 60);

        s.reset();
        assert_eq!(s.target_x, 0.0);
        assert!(!s.active_x);
        assert_eq!(f32::from(s.handle.offset().x), 0.0);
        assert_eq!(s.visible_limit, DEFAULT_EXPANDED_GRID_LIMIT);
    }

    #[test]
    fn trackpad_nav_triggers_back_and_forward_and_ignores_macos_momentum() {
        use std::time::{Duration, Instant};
        let mut g = super::TrackpadNavGesture::new();
        let t0 = Instant::now();

        assert_eq!(
            g.on_scroll_at(0.0, 0.0, true, gpui::TouchPhase::Started, true, true, t0),
            super::TrackpadNavAction::None
        );
        assert_eq!(
            g.on_scroll_at(30.0, 2.0, true, gpui::TouchPhase::Moved, true, true, t0 + Duration::from_millis(16)),
            super::TrackpadNavAction::None
        );
        assert!(g.indicator_at(true, true, t0 + Duration::from_millis(20)).is_some_and(|(back, p)| back && p > 0.3));
        assert_eq!(
            g.on_scroll_at(50.0, 2.0, true, gpui::TouchPhase::Moved, true, true, t0 + Duration::from_millis(32)),
            super::TrackpadNavAction::Back
        );
        // Further movement in same gesture + lift + post-lift momentum must NOT double-trigger
        assert_eq!(
            g.on_scroll_at(90.0, 0.0, true, gpui::TouchPhase::Moved, true, true, t0 + Duration::from_millis(48)),
            super::TrackpadNavAction::None
        );
        assert_eq!(
            g.on_scroll_at(0.0, 0.0, true, gpui::TouchPhase::Ended, true, true, t0 + Duration::from_millis(60)),
            super::TrackpadNavAction::None
        );
        assert_eq!(
            g.on_scroll_at(100.0, 0.0, true, gpui::TouchPhase::Moved, true, true, t0 + Duration::from_millis(120)),
            super::TrackpadNavAction::None
        );

        // Fresh gesture after cooldown triggers Forward
        let t1 = t0 + Duration::from_millis(500);
        assert_eq!(
            g.on_scroll_at(0.0, 0.0, true, gpui::TouchPhase::Started, true, true, t1),
            super::TrackpadNavAction::None
        );
        assert_eq!(
            g.on_scroll_at(-82.0, 4.0, true, gpui::TouchPhase::Moved, true, true, t1 + Duration::from_millis(20)),
            super::TrackpadNavAction::Forward
        );
    }

    #[test]
    fn trackpad_nav_commits_short_flick_on_ended_and_ignores_vertical_wobble() {
        use std::time::{Duration, Instant};
        let mut g = super::TrackpadNavGesture::new();
        let t0 = Instant::now();

        // Non-precise mouse wheel never triggers trackpad navigation
        assert_eq!(
            g.on_scroll_at(120.0, 0.0, false, gpui::TouchPhase::Moved, true, true, t0),
            super::TrackpadNavAction::None
        );

        // Diagonal / vertical scroll never triggers
        g.on_scroll_at(0.0, 0.0, true, gpui::TouchPhase::Started, true, true, t0);
        g.on_scroll_at(55.0, 50.0, true, gpui::TouchPhase::Moved, true, true, t0 + Duration::from_millis(16));
        assert_eq!(
            g.on_scroll_at(0.0, 0.0, true, gpui::TouchPhase::Ended, true, true, t0 + Duration::from_millis(32)),
            super::TrackpadNavAction::None
        );

        // Short horizontal flick (52px) commits cleanly on Ended
        let t1 = t0 + Duration::from_millis(450);
        g.on_scroll_at(0.0, 0.0, true, gpui::TouchPhase::Started, true, true, t1);
        assert_eq!(
            g.on_scroll_at(52.0, 3.0, true, gpui::TouchPhase::Moved, true, true, t1 + Duration::from_millis(16)),
            super::TrackpadNavAction::None
        );
        assert_eq!(
            g.on_scroll_at(0.0, 0.0, true, gpui::TouchPhase::Ended, true, true, t1 + Duration::from_millis(32)),
            super::TrackpadNavAction::Back
        );
    }

    #[test]
    fn vertical_wheel_passes_through_at_bounds_and_rejects_nan() {
        use super::compute_vertical_wheel_target;
        assert_eq!(
            compute_vertical_wheel_target(0.0, 0.0, false, 0.0, 0.0, -68.0, false),
            None
        );
        assert_eq!(
            compute_vertical_wheel_target(0.0, 0.0, false, 400.0, 0.0, 68.0, false),
            None
        );
        assert_eq!(
            compute_vertical_wheel_target(-400.0, -400.0, false, 400.0, 0.0, -68.0, false),
            None
        );
        assert_eq!(
            compute_vertical_wheel_target(0.0, 0.0, false, 400.0, 0.0, f32::NAN, false),
            None
        );
        assert_eq!(
            compute_vertical_wheel_target(0.0, 0.0, false, 400.0, f32::NAN, -68.0, false),
            None
        );
        assert_eq!(
            compute_vertical_wheel_target(0.0, 0.0, false, 400.0, 0.0, -68.0, false),
            Some(-68.0)
        );
        assert_eq!(
            super::compute_horizontal_wheel_target(0.0, 0.0, false, 400.0, f32::NAN, -92.0),
            None
        );
    }

    #[test]
    fn trackpad_nav_expire_stale_resets_triggered_and_disabled_dir_does_not_accumulate() {
        use std::time::{Duration, Instant};
        let mut g = super::TrackpadNavGesture::new();
        let t0 = Instant::now();

        // Trigger Back, then expire stale gesture: triggered_in_gesture must reset
        g.on_scroll_at(0.0, 0.0, true, gpui::TouchPhase::Started, true, true, t0);
        assert_eq!(
            g.on_scroll_at(80.0, 0.0, true, gpui::TouchPhase::Moved, true, true, t0 + Duration::from_millis(16)),
            super::TrackpadNavAction::Back
        );
        assert!(g.expire_stale(t0 + Duration::from_millis(300)));
        assert!(!g.triggered_in_gesture);

        // Disabled Back direction must not accumulate opposite delta before reversing Forward
        let t1 = t0 + Duration::from_millis(700);
        g.on_scroll_at(0.0, 0.0, true, gpui::TouchPhase::Started, false, true, t1);
        assert_eq!(
            g.on_scroll_at(200.0, 1.0, true, gpui::TouchPhase::Moved, false, true, t1 + Duration::from_millis(16)),
            super::TrackpadNavAction::None
        );
        assert_eq!(g.accum_x, 0.0);
        assert_eq!(
            g.on_scroll_at(-80.0, 1.0, true, gpui::TouchPhase::Moved, false, true, t1 + Duration::from_millis(32)),
            super::TrackpadNavAction::Forward
        );
    }

    #[test]
    fn trackpad_nav_suppressed_after_horizontal_shelf_scroll() {
        use std::time::{Duration, Instant};
        let mut g = super::TrackpadNavGesture::new();
        g.note_horizontal_scroll();
        let now = Instant::now();
        assert_eq!(
            g.on_scroll_at(120.0, 0.0, true, gpui::TouchPhase::Moved, true, true, now + Duration::from_millis(100)),
            super::TrackpadNavAction::None
        );
        assert_eq!(
            g.on_scroll_at(120.0, 0.0, true, gpui::TouchPhase::Moved, true, true, now + Duration::from_millis(500)),
            super::TrackpadNavAction::Back
        );
    }
}


#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SidebarFilter {
    Playlists,
    Albums,
    Artists,
}


pub(super) fn truncate(s: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let mut iter = s.char_indices();
    let Some((cut_idx, _)) = iter.nth(max_chars - 1) else {
        return s.to_string();
    };
    if iter.next().is_some() {
        let mut out = String::with_capacity(cut_idx + '…'.len_utf8());
        out.push_str(&s[..cut_idx]);
        out.push('…');
        out
    } else {
        s.to_string()
    }
}

#[cfg(test)]
mod truncate_tests {
    use super::truncate;

    #[test]
    fn truncate_handles_zero_and_utf8_boundaries() {
        assert_eq!(truncate("hello", 0), "");
        assert_eq!(truncate("", 0), "");
        assert_eq!(truncate("hello", 1), "…");
        assert_eq!(truncate("a", 1), "a");
        assert_eq!(truncate("привет", 4), "при…");
        assert_eq!(truncate("привет", 6), "привет");
        assert_eq!(truncate("привет", 10), "привет");
    }
}

#[cfg(test)]
mod yt_badge_tests {
    use super::*;

    fn mk_track(id: &str) -> Track {
        Track {
            id: id.to_string(),
            title: "Test".to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn origin_badge_prefers_active_origin_over_id() {
        let ym = mk_track("12345");
        assert_eq!(
            origin_badge_for_track(
                &ym,
                Some("12345"),
                PlaybackOrigin::YmFlac,
                "FLAC · 16-bit 44.1 kHz"
            ),
            Some(("FLAC", false))
        );
        assert_eq!(
            origin_badge_for_track(&ym, Some("12345"), PlaybackOrigin::YmFlac, "AAC 256"),
            Some(("AAC", false))
        );
        assert_eq!(
            origin_badge_for_track(&ym, Some("12345"), PlaybackOrigin::YmFlac, "MP3 320"),
            Some(("MP3", false))
        );
        assert_eq!(
            origin_badge_for_track(&ym, Some("12345"), PlaybackOrigin::YmFlac, ""),
            None
        );
        assert_eq!(
            origin_badge_for_track(&ym, Some("12345"), PlaybackOrigin::YmFlac, "MANIFEST"),
            None
        );
        assert_eq!(
            origin_badge_for_track(&ym, Some("12345"), PlaybackOrigin::YtFallback, "OPUS 160"),
            Some(("ЯМ → YT", true))
        );
        assert_eq!(
            origin_badge_for_track(&ym, Some("12345"), PlaybackOrigin::YtUncut, "OPUS 160"),
            Some(("ЯМ · UNCUT", true))
        );
        assert_eq!(
            origin_badge_for_track(&ym, Some("12345"), PlaybackOrigin::Yt, "OPUS 160"),
            Some(("ТОЛЬКО YT", true))
        );
    }

    #[test]
    fn origin_badge_marks_inactive_yt_tracks() {
        let yt = mk_track("yt:dQw4w9WgXcQ");
        let ym = mk_track("12345");
        assert_eq!(
            origin_badge_for_track(&yt, Some("999"), PlaybackOrigin::YmFlac, "FLAC"),
            Some(("ТОЛЬКО YT", true))
        );
        assert_eq!(
            origin_badge_for_track(&ym, Some("999"), PlaybackOrigin::Yt, "OPUS 160"),
            None
        );
    }

    #[test]
    fn origin_badge_in_mode_hides_redundant_yt_pill_in_youtube_only() {
        let yt = mk_track("yt:dQw4w9WgXcQ");
        assert_eq!(
            origin_badge_for_track_in_mode(
                &yt,
                Some("yt:dQw4w9WgXcQ"),
                PlaybackOrigin::Yt,
                "OPUS 160",
                true
            ),
            None
        );
        assert_eq!(
            origin_badge_for_track_in_mode(&yt, Some("999"), PlaybackOrigin::Yt, "OPUS 160", true),
            None
        );
        assert_eq!(
            origin_badge_for_track_in_mode(
                &yt,
                Some("yt:dQw4w9WgXcQ"),
                PlaybackOrigin::Yt,
                "OPUS 160",
                false
            ),
            Some(("ТОЛЬКО YT", true))
        );
        assert_eq!(
            origin_badge_for_track_in_mode(
                &yt,
                Some("yt:dQw4w9WgXcQ"),
                PlaybackOrigin::YtUncut,
                "OPUS 160",
                true
            ),
            Some(("ЯМ · UNCUT", true))
        );
    }
}
