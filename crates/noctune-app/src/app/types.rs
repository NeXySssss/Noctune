use crate::icons::{icon, Icon};
use crate::theme;
use crate::widgets::soft_card_shadow;
use gpui::{div, point, prelude::*, px, Context, FontWeight, ScrollHandle, Window};
use noctune_api::{Album, Playlist, Track};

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
}

/// Inertial monitor-VSync smooth vertical scroll wrapper around GPUI's `ScrollHandle`.
/// Intercepts mouse-wheel / trackpad `ScrollEvent` ticks and exponentially damps `offset().y`
/// toward a strictly clamped target, settling cleanly to 0% CPU once velocity < 0.35px.
pub(super) struct SmoothScroll {
    pub(super) handle: ScrollHandle,
    pub(super) target_y: f32,
    pub(super) active_y: bool,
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
        let dy = match ev.delta {
            gpui::ScrollDelta::Lines(d) => d.y * 68.0,
            gpui::ScrollDelta::Pixels(p) => f32::from(p.y),
        };
        if dy.abs() < 0.05 {
            return false;
        }
        let max_y = f32::from(self.handle.max_offset().y).max(0.0);
        let cur_y = f32::from(self.handle.offset().y);
        if !self.active_y {
            self.target_y = cur_y;
        }
        self.target_y = (self.target_y + dy).clamp(-max_y, 0.0);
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
    if max_x <= 0.5 {
        return None;
    }
    let delta = if dx.abs() >= dy.abs() { dx } else { dy };
    if delta.abs() < 0.05 {
        return None;
    }
    let base = if active_x { prev_target_x } else { cur_x };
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
}


#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SidebarFilter {
    Playlists,
    Albums,
    Artists,
}


pub(super) fn truncate(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}
