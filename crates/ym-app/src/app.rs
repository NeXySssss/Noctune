use crate::icons::{icon, Icon};
use crate::theme::{self, format_mmss};
use crate::widgets::{
    bar_slider, cover_glow_shadow, eq_bars, karaoke_dots, macos_toggle, soft_card_shadow,
    vertical_eq_slider,
};
use gpui::{
    div, img, linear_color_stop, linear_gradient, point, prelude::*, px, relative, rgb, rgba,
    Context, FocusHandle, FontWeight, Hsla, KeyDownEvent, MouseButton, NavigationDirection,
    ObjectFit, Pixels, Point, ScrollHandle, SharedString, Window,
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use ym_api::{
    auto_discover_token, load_saved_auth, oauth_authorize_url, parse_token_input, AccountStatus,
    Album, AlbumWithTracks, ArtistBriefInfo, AudioQuality, Playlist, PlusInfo, SearchResponse,
    Track, TrackLyrics, UserAccount, WaveSettingsResponse,
};
use ym_audio::{DjSetMode, DjTransitionStyle, EqSettings, EQ_BANDS_HZ, EQ_BAND_LABELS};
use ym_cache::RepeatMode;
use ym_core::{updater, CoreNotification, PlayerCore, PlayerUiState};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Page {
    Home,
    Wave,
    Search,
    Collection(CollectionTab),
    Artist(String),
    Album(String),
    Playlist { owner_uid: u64, kind: u64 },
    Eq,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum CollectionTab {
    Likes,
    Playlists,
    Albums,
    Artists,
    History,
    Offline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RightTab {
    NowPlaying,
    Queue,
    Lyrics,
    Eq,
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
    fn api_type(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Tracks => "track",
            Self::Artists => "artist",
            Self::Albums => "album",
            Self::Playlists => "playlist",
        }
    }
    fn label(self) -> &'static str {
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
enum TrackSource {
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

enum HomeBlock {
    Playlists { title: String, items: Vec<Playlist> },
    Albums { title: String, items: Vec<Album> },
    Chart { title: String, tracks: Vec<Track> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResizeEdge {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy)]
struct ResizeDrag {
    edge: ResizeEdge,
    start_x: f32,
    start_width: f32,
}

#[derive(Debug, Clone)]
struct TrackContextMenu {
    track: Track,
    index: usize,
    removable_playlist_kind: Option<u64>,
    x: f32,
    y: f32,
}

fn album_key(id: &str) -> String {
    format!("alb:{id}")
}

fn playlist_key(owner_uid: u64, kind: u64) -> String {
    format!("pl:{owner_uid}:{kind}")
}

#[derive(Debug, Clone)]
struct DragLibraryItem {
    key: String,
    title: String,
    subtitle: String,
}

struct DragPreview {
    title: String,
    subtitle: String,
}

impl Render for DragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_2()
            .max_w(px(240.))
            .rounded(px(9.))
            .bg(rgba(0x282828ee))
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
struct LibraryContextMenu {
    key: String,
    original_title: String,
    cover_url: Option<String>,
    is_album: bool,
    wave_seed: String,
    x: f32,
    y: f32,
}

#[derive(Debug, Clone)]
struct FolderPopover {
    folder_id: String,
    x: f32,
    y: f32,
}

#[derive(Debug, Clone)]
struct FolderContextMenu {
    folder_id: String,
    x: f32,
    y: f32,
}

#[derive(Debug, Clone)]
enum InputModal {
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
    },
    RenameWavePreset {
        preset_id: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveField {
    None,
    Search,
    LikesFilter,
    NewPlaylist,
    RenamePlaylist,
    AuthToken,
    ModalInput,
}

/// Inertial 120 FPS smooth vertical scroll wrapper around GPUI's `ScrollHandle`.
/// Intercepts mouse-wheel / trackpad `ScrollEvent` ticks and exponentially damps `offset().y`
/// toward a strictly clamped target, settling cleanly to 0% CPU once velocity < 0.35px.
struct SmoothScroll {
    handle: ScrollHandle,
    target_y: f32,
    active_y: bool,
}

impl SmoothScroll {
    fn new() -> Self {
        Self {
            handle: ScrollHandle::new(),
            target_y: 0.0,
            active_y: false,
        }
    }

    fn on_wheel(&mut self, ev: &gpui::ScrollEvent) -> bool {
        let dy = match ev.delta {
            gpui::ScrollDelta::Lines(d) => d.y * 68.0,
            gpui::ScrollDelta::Pixels(p) => f32::from(p.y) * 1.15,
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

    fn tick(&mut self, dt: f32) -> bool {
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

    fn reset(&mut self) {
        self.target_y = 0.0;
        self.active_y = false;
        self.handle.set_offset(point(px(0.), px(0.)));
    }
}

impl std::ops::Deref for SmoothScroll {
    type Target = ScrollHandle;
    fn deref(&self) -> &Self::Target {
        &self.handle
    }
}

pub struct YmApp {
    core: Arc<PlayerCore>,
    rt: Arc<tokio::runtime::Runtime>,
    ui: PlayerUiState,
    focus_handle: FocusHandle,

    // Auth
    auth_required: bool,
    auth_busy: bool,
    token_input: String,
    auth_error: Option<String>,

    // Navigation & Layout (Spotify 3-pane Bento)
    page: Page,
    back_stack: Vec<Page>,
    forward_stack: Vec<Page>,
    right_open: bool,
    right_tab: RightTab,
    fullscreen: bool,
    sidebar_filter: SidebarFilter,
    context_menu: Option<TrackContextMenu>,
    lib_context_menu: Option<LibraryContextMenu>,
    folder_popover: Option<FolderPopover>,
    folder_context_menu: Option<FolderContextMenu>,
    input_modal: Option<InputModal>,
    modal_input: String,
    playlist_picker_track: Option<Track>,
    active_field: ActiveField,

    // Data
    landing_blocks: Vec<HomeBlock>,
    landing_loaded: bool,
    wave_settings: Option<WaveSettingsResponse>,
    selected_wave_seeds: HashSet<String>,
    active_wave_seeds: Vec<String>,
    active_wave_title: String,
    active_wave_subtitle: String,
    active_wave_cover: Option<String>,
    search_query: String,
    search_tab: SearchTab,
    search_result: Option<SearchResponse>,
    search_loading: bool,
    artist_detail: Option<ArtistBriefInfo>,
    album_detail: Option<AlbumWithTracks>,
    playlist_detail: Option<Playlist>,
    playlist_rename_input: String,
    detail_loading: bool,

    // Collection
    likes_filter: String,
    creating_playlist: bool,
    new_playlist_name: String,

    // Lyrics
    lyrics: Option<TrackLyrics>,
    lyrics_track_id: Option<String>,
    lyrics_error: Option<String>,

    // Local cover path + ambient color cache (GPUI renders PathBuf natively on GPU!)
    cover_paths: HashMap<String, PathBuf>,
    cover_ambients: HashMap<String, Hsla>,
    requested_covers: RefCell<HashSet<String>>,
    pending_covers: RefCell<Vec<String>>,

    // UI Scaling & Resizable Panel Layout
    ui_scale: f32,
    sidebar_width: f32,
    right_panel_width: f32,
    viewport_w: f32,
    viewport_h: f32,
    dragging_resize: Option<ResizeDrag>,

    // Native Monitor-Refresh-Rate VSync Animation & Karaoke Engine (ZERO FPS cap!)
    last_frame_at: Instant,
    anim_clock: f32,
    frame_pending: bool,
    cache_usage: Option<(u64, u64)>,
    cache_scan: Option<gpui::Task<()>>,
    garland: crate::garland::Garland,
    fireworks: crate::fireworks::Fireworks,
    lights_visible: bool,
    live_pos_secs: f64,
    playback_clock: crate::karaoke::PlaybackClock,
    lyrics_layouts: [crate::karaoke::Layout; 2],
    cur_header_tint: Hsla,
    cur_fs_ambient: Hsla,
    page_anim: f32,
    right_width_anim: f32,
    right_tab_anim: f32,
    fs_anim: f32,
    cover_play_scale: f32,
    track_swap_anim: f32,
    dj_mix_visual_prog: f32,
    vol_visual: f32,
    overlay_anim: f32,
    had_overlay: bool,
    karaoke_focus: bool,
    karaoke_anim: f32,
    lyrics_scroll: SmoothScroll,
    fs_lyrics_scroll: SmoothScroll,
    center_scroll: SmoothScroll,
    right_scroll: SmoothScroll,
    sidebar_scroll: SmoothScroll,
    folder_scroll: SmoothScroll,
    modal_scroll: SmoothScroll,
    lyrics_user_cooldown: f32,
    toast_text: Option<String>,
    toast_ttl_secs: f32,
    toast_anim: f32,

    // Auto-Updater
    available_update: Option<updater::UpdateInfo>,
    update_checking: bool,
    update_progress: Option<f32>,
    update_status_msg: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SidebarFilter {
    Playlists,
    Albums,
    Artists,
}

impl YmApp {
    pub fn new(
        core: Arc<PlayerCore>,
        rt: Arc<tokio::runtime::Runtime>,
        mut notify_rx: mpsc::UnboundedReceiver<CoreNotification>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut ui = core.state.read().clone();
        theme::apply_theme(&ui.settings.theme_accent, &ui.settings.theme_bg);
        let init_vol = if ui.muted { 0.0 } else { ui.volume };
        if ui.account.is_none() {
            if let Some(saved) = load_saved_auth() {
                ui.account = Some(AccountStatus {
                    account: UserAccount {
                        uid: saved.uid,
                        login: saved.login,
                        display_name: None,
                        full_name: None,
                    },
                    plus: PlusInfo { has_plus: true },
                });
            }
        }

        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        let restored_pos = ui.position_secs;
        let restored_wave_seeds = ui.wave_seeds.clone();
        let restored_wave_title = ui.wave_title.clone();

        let lights_visible = ui.settings.show_holiday_lights(chrono::Local::now().date_naive());
        let mut app = Self {
            core: core.clone(),
            rt: rt.clone(),
            ui,
            focus_handle,
            auth_required: false,
            auth_busy: true,
            token_input: String::new(),
            auth_error: None,
            page: Page::Home,
            back_stack: Vec::new(),
            forward_stack: Vec::new(),
            right_open: true,
            right_tab: RightTab::NowPlaying,
            fullscreen: false,
            sidebar_filter: SidebarFilter::Playlists,
            context_menu: None,
            lib_context_menu: None,
            folder_popover: None,
            folder_context_menu: None,
            input_modal: None,
            modal_input: String::new(),
            playlist_picker_track: None,
            active_field: ActiveField::None,
            landing_blocks: Vec::new(),
            landing_loaded: false,
            wave_settings: None,
            selected_wave_seeds: HashSet::new(),
            active_wave_seeds: restored_wave_seeds,
            active_wave_title: restored_wave_title,
            active_wave_subtitle: String::new(),
            active_wave_cover: None,
            search_query: String::new(),
            search_tab: SearchTab::All,
            search_result: None,
            search_loading: false,
            artist_detail: None,
            album_detail: None,
            playlist_detail: None,
            playlist_rename_input: String::new(),
            detail_loading: false,
            likes_filter: String::new(),
            creating_playlist: false,
            new_playlist_name: String::new(),
            lyrics: None,
            lyrics_track_id: None,
            lyrics_error: None,
            cover_paths: HashMap::new(),
            cover_ambients: HashMap::new(),
            requested_covers: RefCell::new(HashSet::new()),
            pending_covers: RefCell::new(Vec::new()),
            ui_scale: core.state.read().settings.ui_scale.clamp(0.75, 1.50),
            sidebar_width: core.state.read().settings.sidebar_width.clamp(190.0, 440.0),
            right_panel_width: core
                .state
                .read()
                .settings
                .right_panel_width
                .clamp(240.0, 540.0),
            viewport_w: 1280.0,
            viewport_h: 900.0,
            dragging_resize: None,
            last_frame_at: Instant::now(),
            anim_clock: 0.0,
            frame_pending: false,
            cache_usage: None,
            cache_scan: None,
            garland: Default::default(),
            fireworks: Default::default(),
            lights_visible,
            live_pos_secs: restored_pos,
            playback_clock: Default::default(),
            lyrics_layouts: Default::default(),
            cur_header_tint: rgb(0x2a2314).into(),
            cur_fs_ambient: rgb(0x2d2418).into(),
            page_anim: 1.0,
            right_width_anim: 1.0,
            right_tab_anim: 1.0,
            fs_anim: 0.0,
            cover_play_scale: 0.0,
            track_swap_anim: 1.0,
            dj_mix_visual_prog: 0.0,
            vol_visual: init_vol,
            overlay_anim: 0.0,
            had_overlay: false,
            karaoke_focus: false,
            karaoke_anim: 0.0,
            lyrics_scroll: SmoothScroll::new(),
            fs_lyrics_scroll: SmoothScroll::new(),
            center_scroll: SmoothScroll::new(),
            right_scroll: SmoothScroll::new(),
            sidebar_scroll: SmoothScroll::new(),
            folder_scroll: SmoothScroll::new(),
            modal_scroll: SmoothScroll::new(),
            lyrics_user_cooldown: 0.0,
            toast_text: None,
            toast_ttl_secs: 0.0,
            toast_anim: 0.0,
            available_update: None,
            update_checking: false,
            update_progress: None,
            update_status_msg: None,
        };

        // Covers are fetched lazily on demand by `cover_img()` for only what is actually visible.
        // Kick off auto-login on our dedicated Tokio runtime (NEVER blocks GPUI!)
        if let Some(tok) = auto_discover_token() {
            let c = core.clone();
            rt.spawn(async move {
                if let Err(e) = c.login_with_token(tok).await {
                    c.emit(CoreNotification::AuthRequired(Some(e.to_string())));
                }
            });
        } else {
            app.auth_busy = false;
            app.auth_required = true;
            app.active_field = ActiveField::AuthToken;
        }

        // Silent background check for GitHub Releases updates 4s after launch
        {
            let c_upd = core.clone();
            rt.spawn(async move {
                tokio::time::sleep(Duration::from_secs(4)).await;
                c_upd.check_for_updates(true).await;
            });
        }

        // Lightweight background Core Sync Loop (80ms) — strictly for notifications & audio telemetry.
        // All animations & smooth scrolling run at NATIVE MONITOR VSYNC HZ via `window.request_animation_frame()`!
        cx.spawn(async move |this, cx| {
            #[cfg(all(target_os = "linux", target_env = "gnu"))]
            let mut last_tick = Instant::now();
            let mut last_calendar_check = Instant::now();
            let mut last_playing = false;
            let mut last_track_id: Option<String> = None;
            let mut last_vol_pct = 0u32;
            let mut last_queue_len = 0usize;
            #[cfg(all(target_os = "linux", target_env = "gnu"))]
            let mut trim_accum = 0.0f32;

            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;

                let now = Instant::now();

                let mut notifs = Vec::new();
                while let Ok(n) = notify_rx.try_recv() {
                    notifs.push(n);
                }

                let ok = this.update(cx, |this, cx| {
                    let mut dirty = !notifs.is_empty();
                    if now.duration_since(last_calendar_check) >= Duration::from_secs(1) {
                        last_calendar_check = now;
                        dirty |= this.refresh_holiday_lights();
                    }
                    let mut library_notif = false;
                    for n in notifs {
                        if matches!(
                            n,
                            CoreNotification::LibraryUpdated
                                | CoreNotification::AuthReady(_)
                                | CoreNotification::YnisonUpdated(_)
                        ) {
                            library_notif = true;
                        }
                        this.handle_notification(n, cx);
                    }

                    // 1. Sync authoritative core state without deep-cloning 700+ library tracks on every tick!
                    let snap = this.core.state.read();
                    let cur_id = snap.current_track.as_ref().map(|t| t.id.clone());
                    let vol_pct = (snap.volume * 100.0).round() as u32;
                    let qlen = snap.queue.len();
                    let playing = snap.is_playing;

                    let track_changed = cur_id != last_track_id;
                    let library_changed = library_notif
                        || snap.liked_ids.len() != this.ui.liked_ids.len()
                        || snap.liked_tracks.len() != this.ui.liked_tracks.len()
                        || snap.playlists.len() != this.ui.playlists.len()
                        || snap.offline_ids.len() != this.ui.offline_ids.len()
                        || snap.history_tracks.len() != this.ui.history_tracks.len();
                    let queue_changed = qlen != last_queue_len
                        || snap.queue_index != this.ui.queue_index
                        || track_changed;

                    if library_changed {
                        this.ui = snap.clone();
                        last_playing = playing;
                        last_track_id = cur_id.clone();
                        last_vol_pct = vol_pct;
                        last_queue_len = qlen;
                        dirty = true;
                    } else if playing != last_playing
                        || track_changed
                        || vol_pct != last_vol_pct
                        || queue_changed
                        || snap.muted != this.ui.muted
                        || snap.shuffle != this.ui.shuffle
                        || snap.smart_shuffle != this.ui.smart_shuffle
                        || snap.ai_injected_ids.len() != this.ui.ai_injected_ids.len()
                        || snap.dj_enabled != this.ui.dj_enabled
                        || snap.dj_style != this.ui.dj_style
                        || snap.dj_set_mode != this.ui.dj_set_mode
                        || (snap.dj_transition_secs - this.ui.dj_transition_secs).abs() > 0.1
                        || snap.dj_beatmatch != this.ui.dj_beatmatch
                        || snap.dj_mixing != this.ui.dj_mixing
                        || (snap.dj_mix_progress - this.ui.dj_mix_progress).abs() > 0.015
                        || snap.dj_active_fx != this.ui.dj_active_fx
                        || snap.dj_next_track.as_ref().map(|t| t.id.as_str())
                            != this.ui.dj_next_track.as_ref().map(|t| t.id.as_str())
                        || snap.dj_neural_status != this.ui.dj_neural_status
                        || snap.dj_sorting != this.ui.dj_sorting
                        || snap.dj_analyses.len() != this.ui.dj_analyses.len()
                        || snap.repeat != this.ui.repeat
                        || snap.is_buffering != this.ui.is_buffering
                        || snap.wave_active != this.ui.wave_active
                        || snap.quality_badge != this.ui.quality_badge
                        || (snap.position_secs - this.ui.position_secs).abs() > 0.35
                    {
                        this.ui.is_playing = snap.is_playing;
                        this.ui.is_buffering = snap.is_buffering;
                        this.ui.position_secs = snap.position_secs;
                        this.ui.duration_secs = snap.duration_secs;
                        this.ui.volume = snap.volume;
                        this.ui.muted = snap.muted;
                        this.ui.shuffle = snap.shuffle;
                        this.ui.smart_shuffle = snap.smart_shuffle;
                        this.ui.dj_enabled = snap.dj_enabled;
                        this.ui.dj_style = snap.dj_style;
                        this.ui.dj_set_mode = snap.dj_set_mode;
                        this.ui.dj_transition_secs = snap.dj_transition_secs;
                        this.ui.dj_beatmatch = snap.dj_beatmatch;
                        this.ui.dj_mixing = snap.dj_mixing;
                        this.ui.dj_mix_progress = snap.dj_mix_progress;
                        if snap.dj_active_fx != this.ui.dj_active_fx {
                            this.ui.dj_active_fx = snap.dj_active_fx.clone();
                        }
                        if snap.dj_next_track.as_ref().map(|t| t.id.as_str())
                            != this.ui.dj_next_track.as_ref().map(|t| t.id.as_str())
                        {
                            this.ui.dj_next_track = snap.dj_next_track.clone();
                        }
                        if snap.dj_neural_status != this.ui.dj_neural_status {
                            this.ui.dj_neural_status = snap.dj_neural_status.clone();
                        }
                        this.ui.dj_sorting = snap.dj_sorting;
                        if snap.dj_analyses.len() != this.ui.dj_analyses.len() {
                            this.ui.dj_analyses = snap.dj_analyses.clone();
                        }
                        if snap.ai_injected_ids.len() != this.ui.ai_injected_ids.len() {
                            this.ui.ai_injected_ids = snap.ai_injected_ids.clone();
                        }
                        this.ui.repeat = snap.repeat;
                        this.ui.wave_active = snap.wave_active;
                        this.ui.queue_index = snap.queue_index;
                        if snap.quality_badge != this.ui.quality_badge {
                            this.ui.quality_badge = snap.quality_badge.clone();
                        }
                        if track_changed {
                            this.ui.current_track = snap.current_track.clone();
                        }
                        if queue_changed {
                            this.ui.queue = snap.queue.clone();
                        }
                        last_playing = playing;
                        last_track_id = cur_id.clone();
                        last_vol_pct = vol_pct;
                        last_queue_len = qlen;
                        dirty = true;
                    }
                    drop(snap);

                    if track_changed {
                        this.playback_clock = Default::default();
                        this.track_swap_anim = 0.0;
                        this.lyrics_user_cooldown = 0.0;
                        this.lyrics_scroll.reset();
                        this.fs_lyrics_scroll.reset();
                    }

                    // Prefetch high-res cover only when NowPlaying or Fullscreen needs it,
                    // otherwise small 200px cover suffices for bottom bar + ambient tint!
                    this.flush_pending_covers();
                    if let Some(ref cur) = this.ui.current_track {
                        if this.fullscreen || (this.right_open && this.right_tab == RightTab::NowPlaying) {
                            this.request_cover(cur.cover_url(600));
                        } else {
                            this.request_cover(cur.cover_url(200));
                        }
                    }
                    if (this.right_open && this.right_tab == RightTab::Lyrics) || this.fullscreen {
                        this.ensure_lyrics_for_current();
                    }

                    if dirty {
                        cx.notify();
                    }

                    // Periodically return freed glibc heap arenas back to the Linux kernel
                    #[cfg(all(target_os = "linux", target_env = "gnu"))]
                    {
                        trim_accum += (now - last_tick).as_secs_f32().min(0.25);
                        last_tick = now;
                        if trim_accum >= 5.0 {
                            trim_accum = 0.0;
                            unsafe extern "C" {
                                fn malloc_trim(pad: usize) -> i32;
                            }
                            unsafe {
                                malloc_trim(0);
                            }
                        }
                    }
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();

        app
    }

    #[inline]
    fn s(&self, v: f32) -> f32 {
        v * self.ui_scale
    }

    #[inline]
    fn spx(&self, v: f32) -> Pixels {
        px(v * self.ui_scale)
    }

    /// Compute responsive sidebar & right-panel widths so all 3 panes ALWAYS fit inside
    /// `self.viewport_w` and the center island never gets crushed below 360px.
    fn effective_pane_widths(&self) -> (f32, f32, f32) {
        let vw = self.viewport_w.max(640.0);
        let right_slide = theme::smoothstep(self.right_width_anim);
        let mut sb = self.s(self.sidebar_width);
        let mut rp = self.s(self.right_panel_width) * right_slide;
        let gutters = 24.0 + 8.0 * right_slide;
        let min_center = 360.0;
        let budget = (vw - min_center - gutters).max(160.0);

        if sb + rp > budget {
            let ratio = budget / (sb + rp).max(1.0);
            sb = (sb * ratio).max(150.0);
            rp = (rp * ratio).max(if right_slide > 0.01 { 180.0 * right_slide } else { 0.0 });
            if sb + rp > budget && right_slide > 0.01 {
                sb = (budget - rp).max(130.0);
            }
        }
        let center = (vw - sb - rp - gutters).max(260.0);
        (sb, center, rp)
    }

    fn center_w(&self) -> f32 {
        self.effective_pane_widths().1
    }

    fn set_ui_scale(&mut self, next: f32, cx: &mut Context<Self>) {
        let clamped = (next.clamp(0.75, 1.50) * 20.0).round() / 20.0;
        if (clamped - self.ui_scale).abs() > 0.001 {
            self.ui_scale = clamped;
            self.ui.settings.ui_scale = clamped;
            self.core
                .set_ui_layout(self.ui_scale, self.sidebar_width, self.right_panel_width);
            self.show_toast(format!("Масштаб: {}%", (clamped * 100.0).round() as u32));
            cx.notify();
        }
    }

    fn flush_pending_covers(&mut self) {
        let batch: Vec<String> = {
            let mut q = self.pending_covers.borrow_mut();
            if q.is_empty() {
                return;
            }
            let take = q.len().min(32);
            q.drain(..take).collect()
        };
        for u in batch {
            self.request_cover(Some(u));
        }
    }

    fn track_at_source(&self, source: TrackSource, idx: usize) -> Option<Track> {
        match source {
            TrackSource::LikedAll => self.ui.liked_tracks.get(idx).cloned(),
            TrackSource::LikedFiltered => {
                let q = self.likes_filter.to_lowercase();
                if q.is_empty() {
                    self.ui.liked_tracks.get(idx).cloned()
                } else {
                    self.ui
                        .liked_tracks
                        .iter()
                        .filter(|t| {
                            t.title.to_lowercase().contains(&q)
                                || t.artist_names().to_lowercase().contains(&q)
                                || t.album_title().to_lowercase().contains(&q)
                        })
                        .nth(idx)
                        .cloned()
                }
            }
            TrackSource::History => self.ui.history_tracks.get(idx).cloned(),
            TrackSource::Offline => self.ui.offline_tracks.get(idx).map(|(t, _)| t.clone()),
            TrackSource::Search => self
                .search_result
                .as_ref()
                .and_then(|sr| sr.tracks.as_ref())
                .and_then(|tb| tb.results.get(idx))
                .cloned(),
            TrackSource::ArtistPopular => self
                .artist_detail
                .as_ref()
                .and_then(|a| a.popular_tracks.get(idx))
                .cloned(),
            TrackSource::Album => self
                .album_detail
                .as_ref()
                .and_then(|a| a.all_tracks().into_iter().nth(idx)),
            TrackSource::Playlist => self
                .playlist_detail
                .as_ref()
                .and_then(|p| p.tracks.iter().filter_map(|e| e.track.as_ref()).nth(idx))
                .cloned(),
            TrackSource::HomeChart(bi) => match self.landing_blocks.get(bi) {
                Some(HomeBlock::Chart { tracks, .. }) => tracks.get(idx).cloned(),
                _ => None,
            },
        }
    }

    fn open_track_menu_from_source(
        &mut self,
        source: TrackSource,
        idx: usize,
        removable_playlist_kind: Option<u64>,
        pos: gpui::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if let Some(track) = self.track_at_source(source, idx) {
            self.context_menu = Some(TrackContextMenu {
                track,
                index: idx,
                removable_playlist_kind,
                x: f32::from(pos.x),
                y: f32::from(pos.y),
            });
            cx.notify();
        }
    }

    fn toggle_like_from_source(&self, source: TrackSource, idx: usize) {
        if let Some(t) = self.track_at_source(source, idx) {
            let c = self.core.clone();
            self.rt.spawn(async move { c.toggle_like_track(t).await });
        }
    }

    fn show_toast(&mut self, msg: impl Into<String>) {
        self.toast_text = Some(msg.into());
        self.toast_ttl_secs = 2.8;
    }

    /// Computes active line index and smoothly damp-scrolls the visible Karaoke ScrollHandle
    /// so the currently sung line glides cleanly into the 36% optical focal zone.
    fn step_karaoke_autoscroll(&mut self, dt: f32) -> bool {
        let Some(ref lyr) = self.lyrics else {
            return false;
        };
        if !lyr.synced || lyr.lines.is_empty() {
            return false;
        }
        let fs_visible = self.fullscreen || self.fs_anim > 0.1;
        let rp_visible = !fs_visible && self.right_open && self.right_tab == RightTab::Lyrics;
        if !fs_visible && !rp_visible {
            return false;
        }

        let focus = crate::karaoke::Focus::at(lyr, self.live_pos_secs);

        // Child 0 in lyrics scroll container is the top spacer/intro block, so line `i` is child `i + 1`!
        let target_child = focus.index.map(|i| i + 1).unwrap_or(0);
        let handle = if fs_visible {
            &self.fs_lyrics_scroll
        } else {
            &self.lyrics_scroll
        };

        let Some(item_bounds) = handle.bounds_for_item(target_child) else {
            return false;
        };
        let vp = handle.bounds();
        let vp_h = f32::from(vp.size.height);
        if vp_h < 20.0 {
            return false;
        }
        let max_y = f32::from(handle.max_offset().y).max(0.0);
        if max_y <= 0.5 {
            return false;
        }

        let vp_top = f32::from(vp.top());
        let midpoint = |b: gpui::Bounds<Pixels>| f32::from(b.top()) + f32::from(b.size.height) * 0.5;
        let current = midpoint(item_bounds);
        let previous = handle.bounds_for_item(target_child.saturating_sub(1))
            .map_or(current, midpoint);
        let item_center = previous + (current - previous) * focus.blend;
        let focus_ratio = if fs_visible { 0.38 } else { 0.35 };
        let target_y = ((vp_top + vp_h * focus_ratio) - item_center).clamp(-max_y, 0.0);
        let cur_y = f32::from(handle.offset().y);
        if (target_y - cur_y).abs() > 0.15 {
            // Focus already eases the handoff. Limit only the catch-up after a seek or scroll.
            let delta = target_y - cur_y;
            let limit = (800.0 + 6.0 * delta.abs()) * dt;
            let next_y = cur_y + delta.clamp(-limit, limit);
            handle.set_offset(point(px(0.), px(next_y)));
            true
        } else {
            false
        }
    }

    fn request_cover(&mut self, url: Option<String>) {
        let Some(u) = url else { return };
        if self.cover_paths.contains_key(&u) {
            return;
        }
        // The core handles cache hits too. Keep filesystem access off the render thread.
        let c = self.core.clone();
        self.rt.spawn(async move {
            c.request_cover(u);
        });
    }

    fn prefetch_tracks(&mut self, tracks: &[Track], max: usize) {
        for t in tracks.iter().take(max) {
            self.request_cover(t.cover_url(100));
        }
    }

    fn current_ambient(&self) -> Option<Hsla> {
        let cur = self.ui.current_track.as_ref()?;
        if let Some(u600) = cur.cover_url(600) {
            if let Some(&c) = self.cover_ambients.get(&u600) {
                return Some(c);
            }
        }
        let u200 = cur.cover_url(200)?;
        self.cover_ambients.get(&u200).copied()
    }

    fn ensure_lyrics_for_current(&mut self) {
        let cur_id = self.ui.current_track.as_ref().map(|t| t.id.clone());
        if cur_id.is_none() || cur_id == self.lyrics_track_id {
            return;
        }
        if let Some(tid) = cur_id {
            self.lyrics_track_id = Some(tid.clone());
            self.lyrics = None;
            self.lyrics_error = None;
            let c = self.core.clone();
            self.rt.spawn(async move { c.load_lyrics(tid).await });
        }
    }

    fn handle_notification(&mut self, n: CoreNotification, cx: &mut Context<Self>) {
        match n {
            CoreNotification::AuthReady(_) => {
                self.auth_required = false;
                self.auth_busy = false;
                self.auth_error = None;
                self.active_field = ActiveField::None;
            }
            CoreNotification::AuthRequired(err) => {
                self.auth_required = true;
                self.auth_busy = false;
                self.auth_error = err;
                self.active_field = ActiveField::AuthToken;
            }
            CoreNotification::LibraryUpdated => {
                // Covers load lazily on demand via `cover_img()` to keep RAM lean.
            }
            CoreNotification::LandingLoaded(l) => {
                let mut parsed = Vec::new();
                for b in &l.blocks {
                    if b.entities.is_empty() {
                        continue;
                    }
                    let title = if b.title.is_empty() {
                        b.block_type.clone()
                    } else {
                        b.title.clone()
                    };
                    match b.block_type.as_str() {
                        "personal-playlists" | "new-playlists" => {
                            let mut items = Vec::new();
                            for e in b.entities.iter().take(10) {
                                let pl_val = e.data.get("data").unwrap_or(&e.data);
                                if let Ok(pl) = serde_json::from_value::<Playlist>(pl_val.clone()) {
                                    self.request_cover(pl.cover_url(300));
                                    items.push(pl);
                                }
                            }
                            if !items.is_empty() {
                                parsed.push(HomeBlock::Playlists { title, items });
                            }
                        }
                        "new-releases" => {
                            let mut items = Vec::new();
                            for e in b.entities.iter().take(10) {
                                if let Ok(alb) = serde_json::from_value::<Album>(e.data.clone()) {
                                    self.request_cover(alb.cover_url(300));
                                    items.push(alb);
                                }
                            }
                            if !items.is_empty() {
                                parsed.push(HomeBlock::Albums { title, items });
                            }
                        }
                        "chart" => {
                            let tracks: Vec<Track> = b
                                .entities
                                .iter()
                                .take(12)
                                .filter_map(|e| {
                                    e.data
                                        .get("track")
                                        .cloned()
                                        .and_then(|v| serde_json::from_value::<Track>(v).ok())
                                })
                                .collect();
                            self.prefetch_tracks(&tracks, 12);
                            if !tracks.is_empty() {
                                parsed.push(HomeBlock::Chart { title, tracks });
                            }
                        }
                        _ => {}
                    }
                }
                self.landing_blocks = parsed;
                self.landing_loaded = true;
            }
            CoreNotification::WaveSettingsLoaded(ws) => self.wave_settings = Some(ws),
            CoreNotification::SearchLoaded(sr) => {
                self.search_loading = false;
                if let Some(ref tb) = sr.tracks {
                    self.prefetch_tracks(&tb.results, 20);
                }
                if let Some(ref ab) = sr.artists {
                    for a in ab.results.iter().take(8) {
                        self.request_cover(a.cover_url(300));
                    }
                }
                if let Some(ref albs) = sr.albums {
                    for a in albs.results.iter().take(10) {
                        self.request_cover(a.cover_url(300));
                    }
                }
                self.search_result = Some(sr);
            }
            CoreNotification::ArtistLoaded(a) => {
                self.detail_loading = false;
                self.request_cover(a.artist.cover_url(400));
                self.prefetch_tracks(&a.popular_tracks, 15);
                for alb in a.albums.iter().take(12) {
                    self.request_cover(alb.cover_url(300));
                }
                for sim in a.similar_artists.iter().take(8) {
                    self.request_cover(sim.cover_url(300));
                }
                self.artist_detail = Some(a);
            }
            CoreNotification::AlbumLoaded(alb) => {
                self.detail_loading = false;
                self.request_cover(alb.cover_url(400));
                let trs = alb.all_tracks();
                self.prefetch_tracks(&trs, 24);
                self.album_detail = Some(alb);
            }
            CoreNotification::PlaylistLoaded(pl) => {
                self.detail_loading = false;
                self.request_cover(pl.cover_url(400));
                let trs: Vec<Track> = pl.tracks.iter().filter_map(|e| e.track.clone()).collect();
                self.prefetch_tracks(&trs, 24);
                self.playlist_rename_input = pl.title.clone();
                self.playlist_detail = Some(pl);
            }
            CoreNotification::LyricsLoaded(lyr) => {
                if self.lyrics_track_id.as_deref() == Some(lyr.track_id.as_str()) {
                    self.lyrics_layouts = Default::default();
                    self.lyrics = Some(lyr);
                    self.lyrics_error = None;
                }
            }
            CoreNotification::LyricsFailed(e) => {
                self.lyrics = None;
                self.lyrics_error = Some(e);
            }
            CoreNotification::CoverReady { url, path } => {
                if self.cover_paths.get(&url) == Some(&path) {
                    return;
                }
                self.cover_paths.insert(url.clone(), path.clone());
                if ["/600x600", "/400x400", "/300x300", "/200x200"]
                    .iter()
                    .any(|size| url.contains(size))
                {
                    let sample = cx.background_executor().spawn(async move {
                        (theme::sample_ambient_color(&path), path)
                    });
                    cx.spawn(async move |this, cx| {
                        let (Some(color), path) = sample.await else { return };
                        let _ = this.update(cx, |this, cx| {
                            if this.cover_paths.get(&url) == Some(&path) {
                                this.cover_ambients.insert(url, color);
                                cx.notify();
                            }
                        });
                    }).detach();
                }
            }
            CoreNotification::DownloadProgress { .. } => {}
            CoreNotification::YnisonUpdated(snap) => {
                if let Some(ref dev) = snap.active_device_name {
                    self.show_toast(format!("Ynison: активно «{dev}»"));
                }
            }
            CoreNotification::UpdateAvailable(info) => {
                self.update_checking = false;
                self.update_status_msg = Some(format!("Доступна версия v{}", info.version));
                self.show_toast(format!("Доступно обновление v{}", info.version));
                self.available_update = Some(info);
            }
            CoreNotification::UpdateUpToDate => {
                self.update_checking = false;
                self.update_status_msg = Some(format!(
                    "Установлена актуальная версия v{}",
                    updater::CURRENT_VERSION
                ));
                self.show_toast("У вас последняя версия");
            }
            CoreNotification::UpdateProgress(frac) => {
                self.update_progress = Some(frac);
            }
            CoreNotification::UpdateFailed(err) => {
                self.update_checking = false;
                self.update_progress = None;
                self.update_status_msg = Some(format!("Ошибка: {err}"));
                self.show_toast(format!("Обновление не удалось: {err}"));
            }
            CoreNotification::Toast(msg) => self.show_toast(msg),
            CoreNotification::RaiseWindow | CoreNotification::ToggleWindow => {
                cx.activate(true);
            }
            CoreNotification::QuitApp => {
                self.core.save_session_now();
                cx.quit();
            }
        }
    }

    fn navigate(&mut self, target: Page, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.fullscreen = false;
        if self.page != target {
            self.back_stack.push(self.page.clone());
            if self.back_stack.len() > 30 {
                self.back_stack.remove(0);
            }
            self.forward_stack.clear();
            self.page = target.clone();
            self.page_anim = 0.0;
            self.center_scroll.reset();
        }
        let c = self.core.clone();
        match target {
            Page::Artist(id) => {
                self.detail_loading = true;
                self.artist_detail = None;
                self.rt.spawn(async move { c.load_artist(id).await });
            }
            Page::Album(id) => {
                self.detail_loading = true;
                self.album_detail = None;
                self.rt.spawn(async move { c.load_album(id).await });
            }
            Page::Playlist { owner_uid, kind } => {
                self.detail_loading = true;
                self.playlist_detail = None;
                self.rt
                    .spawn(async move { c.load_playlist(owner_uid, kind).await });
            }
            Page::Home => {
                if !self.landing_loaded {
                    self.rt.spawn(async move { c.load_landing().await });
                }
            }
            Page::Wave => {
                if self.wave_settings.is_none() {
                    self.rt.spawn(async move { c.load_wave_settings().await });
                }
            }
            Page::Collection(CollectionTab::Likes) => {}
            Page::Collection(CollectionTab::Albums) => {
                let albs = self.ui.liked_albums.clone();
                for a in albs.iter().take(30) {
                    self.request_cover(a.cover_url(300));
                }
            }
            Page::Collection(CollectionTab::Artists) => {
                let arts = self.ui.liked_artists.clone();
                for a in arts.iter().take(36) {
                    self.request_cover(a.cover_url(300));
                }
            }
            Page::Collection(CollectionTab::History) => {
                let hist = self.ui.history_tracks.clone();
                self.prefetch_tracks(&hist, 24);
            }
            _ => {}
        }
        cx.notify();
    }

    fn go_back(&mut self, cx: &mut Context<Self>) {
        if let Some(prev) = self.back_stack.pop() {
            self.forward_stack.push(self.page.clone());
            self.page = prev;
            self.page_anim = 0.0;
            self.center_scroll.reset();
            cx.notify();
        }
    }

    fn go_forward(&mut self, cx: &mut Context<Self>) {
        if let Some(next) = self.forward_stack.pop() {
            self.back_stack.push(self.page.clone());
            self.page = next;
            self.page_anim = 0.0;
            self.center_scroll.reset();
            cx.notify();
        }
    }

    fn submit_search(&mut self, cx: &mut Context<Self>) {
        let q = self.search_query.trim().to_string();
        if q.is_empty() {
            return;
        }
        if self.page != Page::Search {
            self.back_stack.push(self.page.clone());
            self.page = Page::Search;
            self.page_anim = 0.0;
            self.center_scroll.reset();
        }
        self.search_loading = true;
        let kind = self.search_tab.api_type().to_string();
        let c = self.core.clone();
        self.rt.spawn(async move { c.search(q, kind).await });
        cx.notify();
    }

    fn item_display_name(&self, key: &str, original: &str) -> String {
        self.ui.settings.display_name(key, original).to_string()
    }

    fn close_all_popovers(&mut self) {
        self.context_menu = None;
        self.lib_context_menu = None;
        self.folder_popover = None;
        self.folder_context_menu = None;
    }

    fn open_input_modal(
        &mut self,
        modal: InputModal,
        initial_text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_all_popovers();
        self.modal_input = initial_text;
        self.input_modal = Some(modal);
        self.active_field = ActiveField::ModalInput;
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn submit_input_modal(&mut self, cx: &mut Context<Self>) {
        let Some(modal) = self.input_modal.take() else {
            self.active_field = ActiveField::None;
            return;
        };
        let value = self.modal_input.trim().to_string();
        self.modal_input.clear();
        self.active_field = ActiveField::None;

        match modal {
            InputModal::RenameLibraryItem {
                key,
                original_title,
            } => {
                if value.is_empty() || value == original_title {
                    self.core.mutate_settings(|s| {
                        s.custom_names.remove(&key);
                    });
                    self.show_toast("Название сброшено");
                } else {
                    let v = value.clone();
                    self.core.mutate_settings(|s| {
                        s.set_custom_name(&key, &v);
                    });
                    self.show_toast(format!("Переименовано в «{value}»"));
                }
            }
            InputModal::CreateFolder { initial_item } => {
                let name = if value.is_empty() {
                    "Новая папка".to_string()
                } else {
                    value
                };
                let n = name.clone();
                self.core.mutate_settings(|s| {
                    s.create_folder(&n, initial_item);
                });
                self.show_toast(format!("Папка «{name}» создана"));
            }
            InputModal::RenameFolder { folder_id } => {
                if !value.is_empty() {
                    let v = value.clone();
                    self.core.mutate_settings(|s| {
                        if let Some(f) = s.folders.iter_mut().find(|f| f.id == folder_id) {
                            f.name = v;
                        }
                    });
                    self.show_toast(format!("Папка переименована в «{value}»"));
                }
            }
            InputModal::SaveWavePreset {
                seeds,
                subtitle,
                cover_url,
            } => {
                let name = if value.is_empty() {
                    "Мой пресет волны".to_string()
                } else {
                    value
                };
                let n = name.clone();
                self.core.mutate_settings(|s| {
                    s.save_wave_preset(n, seeds, subtitle, cover_url);
                });
                self.show_toast(format!("Пресет «{name}» сохранён"));
            }
            InputModal::RenameWavePreset { preset_id } => {
                if !value.is_empty() {
                    let v = value.clone();
                    self.core.mutate_settings(|s| {
                        if let Some(p) = s.wave_presets.iter_mut().find(|p| p.id == preset_id) {
                            p.name = v;
                        }
                    });
                    self.show_toast(format!("Пресет переименован в «{value}»"));
                }
            }
        }
        cx.notify();
    }

    fn describe_wave_seeds(&self, seeds: &[String]) -> String {
        let mut labels = Vec::new();
        for s in seeds {
            if s == "user:onyourwave" {
                continue;
            }
            if s.starts_with("track:") {
                labels.push("По треку".to_string());
            } else if s.starts_with("artist:") {
                labels.push("По артисту".to_string());
            } else if s.starts_with("album:") {
                labels.push("По альбому".to_string());
            } else if s.starts_with("playlist:") {
                labels.push("По плейлисту".to_string());
            } else {
                let known = match s.as_str() {
                    "moodEnergy:active" => Some("Бодрое"),
                    "moodEnergy:fun" => Some("Весёлое"),
                    "moodEnergy:calm" => Some("Спокойное"),
                    "moodEnergy:sad" => Some("Грустное"),
                    "diversity:favorite" => Some("Любимое"),
                    "diversity:discover" => Some("Незнакомое"),
                    "diversity:popular" => Some("Популярное"),
                    "language:russian" => Some("Русский"),
                    "language:not-russian" => Some("Иностранный"),
                    "language:without-words" => Some("Без слов"),
                    _ => None,
                };
                if let Some(k) = known {
                    labels.push(k.to_string());
                } else if let Some(ref ws) = self.wave_settings {
                    if let Some(found) = ws
                        .blocks
                        .iter()
                        .flat_map(|b| b.items.iter())
                        .find(|it| it.id.seed_str() == *s)
                    {
                        labels.push(found.name.clone());
                    } else if let Some((_, rhs)) = s.split_once(':') {
                        labels.push(rhs.to_string());
                    }
                } else if let Some((_, rhs)) = s.split_once(':') {
                    labels.push(rhs.to_string());
                }
            }
        }
        if labels.is_empty() {
            "Персональная волна".to_string()
        } else {
            labels.join(" • ")
        }
    }

    fn start_wave_full(
        &mut self,
        seeds: Vec<String>,
        title: String,
        subtitle: Option<String>,
        cover_url: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.close_all_popovers();
        let sub = subtitle.unwrap_or_else(|| self.describe_wave_seeds(&seeds));
        self.active_wave_seeds = seeds.clone();
        self.active_wave_title = title.clone();
        self.active_wave_subtitle = sub.clone();
        self.active_wave_cover = cover_url.clone();

        let rec_title = title.clone();
        let rec_seeds = seeds.clone();
        self.core.mutate_settings(|s| {
            s.record_recent_wave(rec_title, rec_seeds, sub, cover_url);
        });

        self.show_toast(format!("Запускаю «{title}»..."));
        let c = self.core.clone();
        self.rt.spawn(async move { c.start_wave(seeds, title).await });
        cx.notify();
    }

    fn start_wave(&mut self, seeds: Vec<String>, title: String, cx: &mut Context<Self>) {
        self.start_wave_full(seeds, title, None, None, cx);
    }

    fn start_default_wave(&mut self, cx: &mut Context<Self>) {
        if self.ui.wave_active && self.ui.current_track.is_some() {
            self.core.toggle_play_pause();
            cx.notify();
        } else {
            self.start_wave_full(
                vec!["user:onyourwave".into()],
                "Моя волна".into(),
                Some("Персональный поток".into()),
                None,
                cx,
            );
        }
    }

    fn tracks_for_source(&self, source: TrackSource) -> Vec<Track> {
        match source {
            TrackSource::LikedAll => self.ui.liked_tracks.clone(),
            TrackSource::LikedFiltered => {
                let q = self.likes_filter.to_lowercase();
                if q.is_empty() {
                    self.ui.liked_tracks.clone()
                } else {
                    self.ui
                        .liked_tracks
                        .iter()
                        .filter(|t| {
                            t.title.to_lowercase().contains(&q)
                                || t.artist_names().to_lowercase().contains(&q)
                                || t.album_title().to_lowercase().contains(&q)
                        })
                        .cloned()
                        .collect()
                }
            }
            TrackSource::History => self.ui.history_tracks.clone(),
            TrackSource::Offline => self
                .ui
                .offline_tracks
                .iter()
                .map(|(t, _)| t.clone())
                .collect(),
            TrackSource::Search => self
                .search_result
                .as_ref()
                .and_then(|sr| sr.tracks.as_ref())
                .map(|tb| tb.results.clone())
                .unwrap_or_default(),
            TrackSource::ArtistPopular => self
                .artist_detail
                .as_ref()
                .map(|a| a.popular_tracks.clone())
                .unwrap_or_default(),
            TrackSource::Album => self
                .album_detail
                .as_ref()
                .map(|a| a.all_tracks())
                .unwrap_or_default(),
            TrackSource::Playlist => self
                .playlist_detail
                .as_ref()
                .map(|p| p.tracks.iter().filter_map(|e| e.track.clone()).collect())
                .unwrap_or_default(),
            TrackSource::HomeChart(bi) => match self.landing_blocks.get(bi) {
                Some(HomeBlock::Chart { tracks, .. }) => tracks.clone(),
                _ => Vec::new(),
            },
        }
    }

    fn play_source(
        &mut self,
        source: TrackSource,
        start_index: usize,
        shuffle: bool,
        cx: &mut Context<Self>,
    ) {
        let tracks = self.tracks_for_source(source);
        if tracks.is_empty() {
            return;
        }
        if shuffle {
            self.play_shuffled(tracks, cx);
        } else {
            self.play_list(tracks, start_index, cx);
        }
    }

    fn play_source_smart_shuffle(
        &mut self,
        source: TrackSource,
        seed_hint: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let tracks = self.tracks_for_source(source);
        if tracks.is_empty() {
            return;
        }
        self.right_open = true;
        self.right_tab = RightTab::Queue;
        let c = self.core.clone();
        self.rt
            .spawn(async move { c.play_queue_smart_shuffle(tracks, seed_hint).await });
        cx.notify();
    }

    fn play_source_dj_mix(&mut self, source: TrackSource, cx: &mut Context<Self>) {
        let tracks = self.tracks_for_source(source);
        if tracks.is_empty() {
            return;
        }
        self.right_open = true;
        self.right_tab = RightTab::Queue;
        self.show_toast("AI DJ-микс запущен — подбираю переходы...");
        let c = self.core.clone();
        self.rt
            .spawn(async move { c.play_queue_dj_mix(tracks, 0).await });
        cx.notify();
    }

    fn play_list(&mut self, tracks: Vec<Track>, start_index: usize, cx: &mut Context<Self>) {
        let c = self.core.clone();
        self.rt
            .spawn(async move { c.play_queue(tracks, start_index, false).await });
        cx.notify();
    }

    fn play_shuffled(&mut self, mut tracks: Vec<Track>, cx: &mut Context<Self>) {
        if tracks.len() > 1 {
            let mut x = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(1);
            for i in (1..tracks.len()).rev() {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                let j = (x as usize) % (i + 1);
                tracks.swap(i, j);
            }
        }
        self.play_list(tracks, 0, cx);
    }

    fn submit_token(&mut self, cx: &mut Context<Self>) {
        if let Some(tok) = parse_token_input(&self.token_input) {
            self.auth_busy = true;
            self.auth_error = None;
            let c = self.core.clone();
            self.rt.spawn(async move {
                if let Err(e) = c.login_with_token(tok).await {
                    c.emit(CoreNotification::AuthRequired(Some(e.to_string())));
                }
            });
        } else {
            self.auth_error = Some("Вставь токен y0_... или URL после редиректа".into());
        }
        cx.notify();
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let key = ks.key.as_str();

        // Ctrl+F -> focus search bar
        if (ks.modifiers.control || ks.modifiers.platform) && (key == "f" || key == "а") {
            self.active_field = ActiveField::Search;
            self.fullscreen = false;
            cx.notify();
            return;
        }
        // UI Scaling hotkeys: Ctrl + / Ctrl - / Ctrl 0
        if ks.modifiers.control || ks.modifiers.platform {
            match key {
                "=" | "+" => {
                    self.set_ui_scale(self.ui_scale + 0.05, cx);
                    return;
                }
                "-" | "_" => {
                    self.set_ui_scale(self.ui_scale - 0.05, cx);
                    return;
                }
                "0" => {
                    self.set_ui_scale(1.0, cx);
                    return;
                }
                _ => {}
            }
        }
        // Alt+Left / Alt+Right browser-style history navigation
        if ks.modifiers.alt && key == "left" {
            self.go_back(cx);
            return;
        }
        if ks.modifiers.alt && key == "right" {
            self.go_forward(cx);
            return;
        }
        if key == "escape" {
            self.fullscreen = false;
            self.playlist_picker_track = None;
            self.close_all_popovers();
            self.input_modal = None;
            self.active_field = ActiveField::None;
            cx.notify();
            return;
        }
        if key == "f11" {
            self.fullscreen = !self.fullscreen;
            if self.fullscreen {
                self.ensure_lyrics_for_current();
            }
            cx.notify();
            return;
        }

        // If typing in an active text input, handle UTF-8 text editing + Ctrl+V paste!
        if self.active_field != ActiveField::None {
            if (ks.modifiers.control || ks.modifiers.platform) && (key == "v" || key == "м") {
                if let Some(item) = cx.read_from_clipboard() {
                    if let Some(txt) = item.text() {
                        self.active_text_mut().push_str(&txt);
                        cx.notify();
                    }
                }
                return;
            }
            match key {
                "backspace" => {
                    self.active_text_mut().pop();
                    if self.active_field == ActiveField::LikesFilter {
                        self.center_scroll.reset();
                    }
                    cx.notify();
                }
                "enter" => match self.active_field {
                    ActiveField::Search => self.submit_search(cx),
                    ActiveField::AuthToken => self.submit_token(cx),
                    ActiveField::NewPlaylist => {
                        let name = self.new_playlist_name.trim().to_string();
                        if !name.is_empty() {
                            self.creating_playlist = false;
                            self.new_playlist_name.clear();
                            self.active_field = ActiveField::None;
                            let c = self.core.clone();
                            self.rt.spawn(async move { c.create_playlist(name).await });
                            cx.notify();
                        }
                    }
                    ActiveField::RenamePlaylist => {
                        if let Some(kind) = self.playlist_detail.as_ref().map(|p| p.kind) {
                            let new_title = self.playlist_rename_input.trim().to_string();
                            if !new_title.is_empty() {
                                self.active_field = ActiveField::None;
                                let c = self.core.clone();
                                self.rt
                                    .spawn(async move { c.rename_playlist(kind, new_title).await });
                                cx.notify();
                            }
                        }
                    }
                    ActiveField::ModalInput => self.submit_input_modal(cx),
                    _ => {
                        self.active_field = ActiveField::None;
                        cx.notify();
                    }
                },
                _ => {
                    if !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform {
                        if let Some(ref ch) = ks.key_char {
                            if !ch.chars().any(|c| c.is_control()) {
                                self.active_text_mut().push_str(ch);
                                if self.active_field == ActiveField::LikesFilter {
                                    self.center_scroll.reset();
                                }
                                cx.notify();
                            }
                        }
                    }
                }
            }
            return;
        }

        // Global playback shortcuts when no text input is focused
        if !self.auth_required {
            match key {
                "space" => {
                    self.core.toggle_play_pause();
                    cx.notify();
                }
                "k" | "л" => {
                    if self.fullscreen {
                        self.karaoke_focus = !self.karaoke_focus;
                        self.lyrics_user_cooldown = 0.0;
                        cx.notify();
                    }
                }
                "right" => {
                    let target = self.live_pos_secs + 5.0;
                    self.live_pos_secs = target;
                    let c = self.core.clone();
                    self.rt.spawn(async move { c.seek_secs(target).await });
                }
                "left" => {
                    let target = (self.live_pos_secs - 5.0).max(0.0);
                    self.live_pos_secs = target;
                    let c = self.core.clone();
                    self.rt.spawn(async move { c.seek_secs(target).await });
                }
                "m" | "ь" => {
                    self.core.toggle_mute();
                    cx.notify();
                }
                "l" | "д" => {
                    if let Some(cur) = self.ui.current_track.clone() {
                        let c = self.core.clone();
                        self.rt.spawn(async move { c.toggle_like_track(cur).await });
                    }
                }
                _ => {}
            }
        }
    }

    fn active_text_mut(&mut self) -> &mut String {
        match self.active_field {
            ActiveField::Search => &mut self.search_query,
            ActiveField::LikesFilter => &mut self.likes_filter,
            ActiveField::NewPlaylist => &mut self.new_playlist_name,
            ActiveField::RenamePlaylist => &mut self.playlist_rename_input,
            ActiveField::AuthToken => &mut self.token_input,
            ActiveField::ModalInput => &mut self.modal_input,
            ActiveField::None => &mut self.search_query,
        }
    }

    // ─────────────────────────── Artwork Helper ───────────────────────────

    fn cover_img(&self, url: Option<String>, size_px: f32, radius_px: f32) -> gpui::Div {
        let sz = self.s(size_px);
        let rad = self.s(radius_px);
        let box_div = div()
            .size(px(sz))
            .flex_shrink_0()
            .rounded(px(rad))
            .overflow_hidden()
            .bg(theme::bg_card_hover())
            .flex()
            .items_center()
            .justify_center();

        if let Some(ref u) = url {
            if let Some(path) = self.cover_paths.get(u) {
                return box_div.child(img(path.clone()).size(px(sz)).object_fit(ObjectFit::Cover));
            }
            // Auto-fetch any rendered cover that isn't cached yet (fixes missing covers >30!)
            if self.requested_covers.borrow_mut().insert(u.clone()) {
                self.pending_covers.borrow_mut().push(u.clone());
            }
        }
        box_div.child(icon(
            Icon::Note,
            (sz * 0.36).max(14.0),
            theme::text_muted(),
        ))
    }

    fn liked_gradient_cover(&self, size_px: f32, radius_px: f32) -> gpui::Div {
        let sz = self.s(size_px);
        let rad = self.s(radius_px);
        div()
            .size(px(sz))
            .flex_shrink_0()
            .rounded(px(rad))
            .bg(linear_gradient(
                135.0,
                linear_color_stop(theme::liked_purple(), 0.0),
                linear_color_stop(theme::liked_pink(), 1.0),
            ))
            .flex()
            .items_center()
            .justify_center()
            .child(icon(Icon::HeartFilled, sz * 0.44, theme::white()))
    }

    fn render_input_box(
        &self,
        id: &'static str,
        field: ActiveField,
        value: &str,
        placeholder: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let focused = self.active_field == field;
        let is_empty = value.is_empty();
        let display: SharedString = if is_empty {
            placeholder.into()
        } else if focused {
            format!("{value}|").into()
        } else {
            value.to_string().into()
        };

        div()
            .id(id)
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .h(self.spx(36.))
            .rounded_full()
            .bg(theme::bg_input())
            .border_1()
            .border_color(if focused {
                theme::white()
            } else {
                rgba(0xffffff10).into()
            })
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.focus_handle.focus(window, cx);
                    this.active_field = field;
                    cx.notify();
                }),
            )
            .child(icon(Icon::Search, 15.0, theme::text_secondary()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .text_color(if is_empty {
                        theme::text_muted()
                    } else {
                        theme::text_primary()
                    })
                    .child(display),
            )
            .when(!is_empty, |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!("{id}_clear")))
                        .p_1()
                        .rounded_full()
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_row_hover()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.active_field = field;
                            this.active_text_mut().clear();
                            cx.notify();
                        }))
                        .child(icon(Icon::Close, 13.0, theme::text_secondary())),
                )
            })
    }

    // ─────────────────────────── Left Sidebar (Spotify 2-Island) ───────────────────────────

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let nav_item = |id: &'static str,
                        ic: Icon,
                        label: &'static str,
                        target: Page,
                        active: bool,
                        cx: &mut Context<Self>| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .h(px(40.))
                .rounded(px(8.))
                .cursor_pointer()
                .when(active, |d| d.bg(theme::bg_row_active()))
                .hover(|s| s.bg(theme::bg_row_hover()))
                .on_click(cx.listener(move |this, _, _, cx| this.navigate(target.clone(), cx)))
                .child(icon(
                    ic,
                    19.0,
                    if active {
                        theme::white()
                    } else {
                        theme::text_secondary()
                    },
                ))
                .child(
                    div()
                        .text_sm()
                        .font_weight(if active {
                            FontWeight::BOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if active {
                            theme::white()
                        } else {
                            theme::text_secondary()
                        })
                        .child(label),
                )
        };

        let wave_playing = self.ui.wave_active && self.ui.is_playing;
        let top_island = div()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .rounded(px(10.))
            .bg(theme::bg_island())
            .child(nav_item(
                "nav_home",
                Icon::Home,
                "Главная",
                Page::Home,
                self.page == Page::Home,
                cx,
            ))
            .child(nav_item(
                "nav_search",
                Icon::Search,
                "Поиск",
                Page::Search,
                self.page == Page::Search,
                cx,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id("nav_wave")
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap_3()
                            .px_3()
                            .h(px(40.))
                            .rounded(px(8.))
                            .cursor_pointer()
                            .when(self.page == Page::Wave, |d| d.bg(theme::bg_row_active()))
                            .hover(|s| s.bg(theme::bg_row_hover()))
                            .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Wave, cx)))
                            .child(if wave_playing {
                                div()
                                    .w(px(19.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(eq_bars(self.anim_clock, true, theme::accent_gold(), 15.0))
                            } else {
                                div().child(icon(
                                    Icon::Wave,
                                    19.0,
                                    if self.ui.wave_active || self.page == Page::Wave {
                                        theme::accent_gold()
                                    } else {
                                        theme::text_secondary()
                                    },
                                ))
                            })
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(if self.ui.wave_active || self.page == Page::Wave {
                                        theme::white()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .child("Моя волна"),
                            ),
                    )
                    .child(
                        div()
                            .id("nav_wave_play")
                            .size(px(30.))
                            .rounded_full()
                            .bg(theme::accent_gold())
                            .hover(|s| s.bg(theme::accent_gold_hover()))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_click(cx.listener(|this, _, _, cx| this.start_default_wave(cx)))
                            .child(icon(
                                if wave_playing {
                                    Icon::Pause
                                } else {
                                    Icon::Play
                                },
                                13.0,
                                theme::text_dark(),
                            )),
                    ),
            );

        // Library island (Spotify style: pinned Liked Songs + real 48x48 covers!)
        let filter_pill = |id: &'static str, label: &'static str, f: SidebarFilter, cx: &mut Context<Self>| {
            let active = self.sidebar_filter == f;
            div()
                .id(id)
                .px_3()
                .py_1()
                .rounded_full()
                .cursor_pointer()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .bg(if active {
                    theme::white()
                } else {
                    theme::bg_chip()
                })
                .text_color(if active {
                    theme::text_dark()
                } else {
                    theme::text_primary()
                })
                .hover(|s| {
                    s.bg(if active {
                        theme::white()
                    } else {
                        theme::bg_chip_hover()
                    })
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.sidebar_filter = f;
                    match f {
                        SidebarFilter::Albums => {
                            let albs = this.ui.liked_albums.clone();
                            for a in albs.iter().take(24) {
                                this.request_cover(a.cover_url(100));
                            }
                        }
                        SidebarFilter::Artists => {
                            let arts = this.ui.liked_artists.clone();
                            for a in arts.iter().take(24) {
                                this.request_cover(a.cover_url(100));
                            }
                        }
                        SidebarFilter::Playlists => {}
                    }
                    cx.notify();
                }))
                .child(label)
        };

        let mut lib_list = div()
            .id("sidebar_lib_scroll")
            .track_scroll(&self.sidebar_scroll)
            .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                if this.sidebar_scroll.on_wheel(ev) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .flex_1()
            .flex()
            .flex_col()
            .gap_1()
            .overflow_y_scroll()
            .pr_1();

        // Pinned "Мне нравится" card with gradient cover (just like Spotify!)
        let likes_active = self.page == Page::Collection(CollectionTab::Likes);
        lib_list = lib_list.child(
            div()
                .id("lib_likes_row")
                .flex()
                .items_center()
                .gap_3()
                .p_2()
                .rounded(px(8.))
                .cursor_pointer()
                .when(likes_active, |d| d.bg(theme::bg_row_active()))
                .hover(|s| s.bg(theme::bg_row_hover()))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.navigate(Page::Collection(CollectionTab::Likes), cx);
                }))
                .child(self.liked_gradient_cover(46.0, 7.0))
                .child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if likes_active {
                                    theme::accent_gold()
                                } else {
                                    theme::text_primary()
                                })
                                .child("Мне нравится"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::text_secondary())
                                .child(format!("Плейлист • {} треков", self.ui.liked_tracks.len())),
                        ),
                ),
        );

        // Pinned "Офлайн" quick entry if user has offline tracks (or always accessible)
        let off_active = self.page == Page::Collection(CollectionTab::Offline);
        lib_list = lib_list.child(
            div()
                .id("lib_offline_row")
                .flex()
                .items_center()
                .gap_3()
                .p_2()
                .rounded(px(8.))
                .cursor_pointer()
                .when(off_active, |d| d.bg(theme::bg_row_active()))
                .hover(|s| s.bg(theme::bg_row_hover()))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.navigate(Page::Collection(CollectionTab::Offline), cx);
                }))
                .child(
                    div()
                        .size(px(46.))
                        .flex_shrink_0()
                        .rounded(px(7.))
                        .bg(rgb(0x163826))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(Icon::Offline, 20.0, theme::badge_green())),
                )
                .child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .child("Офлайн"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::text_secondary())
                                .child(format!("Скачано • {}", self.ui.offline_tracks.len())),
                        ),
                ),
        );

        let (sb_w, _, _) = self.effective_pane_widths();

        // Folders (visible in Playlists & Albums views; click opens floating popover, drop moves item in!)
        if matches!(
            self.sidebar_filter,
            SidebarFilter::Playlists | SidebarFilter::Albums
        ) && !self.ui.settings.folders.is_empty()
        {
            for (fi, folder) in self.ui.settings.folders.iter().enumerate() {
                let fid = folder.id.clone();
                let fid_click = fid.clone();
                let fid_rmb = fid.clone();
                let fid_drop = fid.clone();
                let fname = folder.name.clone();
                let fname_drop = fname.clone();
                let item_count = folder.items.len();
                let is_open = self
                    .folder_popover
                    .as_ref()
                    .map(|p| p.folder_id == fid)
                    .unwrap_or(false);

                lib_list = lib_list.child(
                    div()
                        .id(SharedString::from(format!("sb_folder_{fi}")))
                        .flex()
                        .items_center()
                        .gap_3()
                        .p_2()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(if is_open {
                            theme::accent_gold()
                        } else {
                            rgba(0x00000000).into()
                        })
                        .bg(if is_open {
                            rgba(0xffcc0016)
                        } else {
                            rgba(0x00000000)
                        })
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_row_hover()))
                        .drag_over::<DragLibraryItem>(|style, _, _, _| {
                            style
                                .bg(rgba(0xffcc0028))
                                .border_1()
                                .border_color(theme::accent_gold())
                        })
                        .on_drop(cx.listener(move |this, dragged: &DragLibraryItem, _, cx| {
                            let key = dragged.key.clone();
                            let fid_m = fid_drop.clone();
                            this.core.mutate_settings(|s| {
                                s.move_item_to_folder(&key, &fid_m);
                            });
                            this.show_toast(format!(
                                "«{}» → папка «{}»",
                                dragged.title, fname_drop
                            ));
                            cx.notify();
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                let already = this
                                    .folder_popover
                                    .as_ref()
                                    .map(|p| p.folder_id == fid_click)
                                    .unwrap_or(false);
                                this.close_all_popovers();
                                if !already {
                                    this.folder_popover = Some(FolderPopover {
                                        folder_id: fid_click.clone(),
                                        x: sb_w + 16.0,
                                        y: f32::from(ev.position.y) - 24.0,
                                    });
                                }
                                cx.notify();
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.close_all_popovers();
                                this.folder_context_menu = Some(FolderContextMenu {
                                    folder_id: fid_rmb.clone(),
                                    x: f32::from(ev.position.x),
                                    y: f32::from(ev.position.y),
                                });
                                cx.notify();
                            }),
                        )
                        .child(
                            div()
                                .size(self.spx(46.))
                                .flex_shrink_0()
                                .rounded(px(7.))
                                .bg(rgba(0xffcc001e))
                                .border_1()
                                .border_color(rgba(0xffcc0038))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(Icon::Folder, self.s(20.0), theme::accent_gold())),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if is_open {
                                            theme::accent_gold()
                                        } else {
                                            theme::white()
                                        })
                                        .child(fname),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .child(format!("Папка • {item_count}")),
                                ),
                        )
                        .child(icon(Icon::Forward, self.s(13.0), theme::text_muted())),
                );
            }
        }

        match self.sidebar_filter {
            SidebarFilter::Playlists => {
                // Sort pinned playlists first (in pin order), skipping items tucked inside a folder
                let mut indices: Vec<usize> = self
                    .ui
                    .playlists
                    .iter()
                    .enumerate()
                    .filter(|(_, pl)| {
                        let k = playlist_key(pl.owner_uid(), pl.kind);
                        self.ui.settings.item_folder_id(&k).is_none()
                    })
                    .map(|(i, _)| i)
                    .collect();
                indices.sort_by_key(|&i| {
                    let pl = &self.ui.playlists[i];
                    let k = playlist_key(pl.owner_uid(), pl.kind);
                    self.ui
                        .settings
                        .pinned_items
                        .iter()
                        .position(|p| p == &k)
                        .map(|pos| (0usize, pos))
                        .unwrap_or((1usize, i))
                });

                for i in indices {
                    let pl = &self.ui.playlists[i];
                    let owner = pl.owner_uid();
                    let kind = pl.kind;
                    let key = playlist_key(owner, kind);
                    let pinned = self.ui.settings.is_pinned(&key);
                    let display_title = self.item_display_name(&key, &pl.title);
                    let subtitle = format!("Плейлист • {}", pl.track_count);
                    let active = matches!(
                        self.page,
                        Page::Playlist { owner_uid, kind: k } if owner_uid == owner && k == kind
                    );
                    let drag_item = DragLibraryItem {
                        key: key.clone(),
                        title: display_title.clone(),
                        subtitle: subtitle.clone(),
                    };
                    let rmb_key = key.clone();
                    let rmb_orig = pl.title.clone();
                    let rmb_cover = pl.cover_url(300);
                    let wave_seed = format!("playlist:{owner}_{kind}");

                    lib_list = lib_list.child(
                        div()
                            .id(SharedString::from(format!("sb_pl_{i}")))
                            .flex()
                            .items_center()
                            .gap_3()
                            .p_2()
                            .rounded(px(8.))
                            .cursor_pointer()
                            .when(active, |d| d.bg(theme::bg_row_active()))
                            .hover(|s| s.bg(theme::bg_row_hover()))
                            .on_drag(drag_item, |d: &DragLibraryItem, _: Point<Pixels>, _, cx| {
                                cx.new(|_| DragPreview {
                                    title: d.title.clone(),
                                    subtitle: d.subtitle.clone(),
                                })
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.close_all_popovers();
                                this.navigate(
                                    Page::Playlist {
                                        owner_uid: owner,
                                        kind,
                                    },
                                    cx,
                                );
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.close_all_popovers();
                                    this.lib_context_menu = Some(LibraryContextMenu {
                                        key: rmb_key.clone(),
                                        original_title: rmb_orig.clone(),
                                        cover_url: rmb_cover.clone(),
                                        is_album: false,
                                        wave_seed: wave_seed.clone(),
                                        x: f32::from(ev.position.x),
                                        y: f32::from(ev.position.y),
                                    });
                                    cx.notify();
                                }),
                            )
                            .child(self.cover_img(pl.cover_url(100), 46.0, 7.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if active {
                                                theme::accent_gold()
                                            } else {
                                                theme::text_primary()
                                            })
                                            .child(display_title),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_xs()
                                            .text_color(theme::text_secondary())
                                            .child(subtitle),
                                    ),
                            )
                            .when(pinned, |d| {
                                d.child(icon(Icon::Pin, self.s(13.0), theme::accent_gold()))
                            }),
                    );
                }
            }
            SidebarFilter::Albums => {
                let mut indices: Vec<usize> = self
                    .ui
                    .liked_albums
                    .iter()
                    .enumerate()
                    .filter(|(_, alb)| {
                        let k = album_key(&alb.id);
                        self.ui.settings.item_folder_id(&k).is_none()
                    })
                    .map(|(i, _)| i)
                    .collect();
                indices.sort_by_key(|&i| {
                    let alb = &self.ui.liked_albums[i];
                    let k = album_key(&alb.id);
                    self.ui
                        .settings
                        .pinned_items
                        .iter()
                        .position(|p| p == &k)
                        .map(|pos| (0usize, pos))
                        .unwrap_or((1usize, i))
                });

                for i in indices {
                    let alb = &self.ui.liked_albums[i];
                    let aid = alb.id.clone();
                    let key = album_key(&aid);
                    let pinned = self.ui.settings.is_pinned(&key);
                    let display_title = self.item_display_name(&key, &alb.title);
                    let subtitle = alb.artist_names();
                    let active = matches!(&self.page, Page::Album(id) if id == &aid);
                    let drag_item = DragLibraryItem {
                        key: key.clone(),
                        title: display_title.clone(),
                        subtitle: subtitle.clone(),
                    };
                    let rmb_key = key.clone();
                    let rmb_orig = alb.title.clone();
                    let rmb_cover = alb.cover_url(300);
                    let wave_seed = format!("album:{aid}");

                    lib_list = lib_list.child(
                        div()
                            .id(SharedString::from(format!("sb_alb_{i}")))
                            .flex()
                            .items_center()
                            .gap_3()
                            .p_2()
                            .rounded(px(8.))
                            .cursor_pointer()
                            .when(active, |d| d.bg(theme::bg_row_active()))
                            .hover(|s| s.bg(theme::bg_row_hover()))
                            .on_drag(drag_item, |d: &DragLibraryItem, _: Point<Pixels>, _, cx| {
                                cx.new(|_| DragPreview {
                                    title: d.title.clone(),
                                    subtitle: d.subtitle.clone(),
                                })
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.close_all_popovers();
                                this.navigate(Page::Album(aid.clone()), cx);
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.close_all_popovers();
                                    this.lib_context_menu = Some(LibraryContextMenu {
                                        key: rmb_key.clone(),
                                        original_title: rmb_orig.clone(),
                                        cover_url: rmb_cover.clone(),
                                        is_album: true,
                                        wave_seed: wave_seed.clone(),
                                        x: f32::from(ev.position.x),
                                        y: f32::from(ev.position.y),
                                    });
                                    cx.notify();
                                }),
                            )
                            .child(self.cover_img(alb.cover_url(100), 46.0, 7.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if active {
                                                theme::accent_gold()
                                            } else {
                                                theme::text_primary()
                                            })
                                            .child(display_title),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_xs()
                                            .text_color(theme::text_secondary())
                                            .child(subtitle),
                                    ),
                            )
                            .when(pinned, |d| {
                                d.child(icon(Icon::Pin, self.s(13.0), theme::accent_gold()))
                            }),
                    );
                }
            }
            SidebarFilter::Artists => {
                for (i, a) in self.ui.liked_artists.iter().enumerate() {
                    let aid = a.id.clone();
                    lib_list = lib_list.child(
                        div()
                            .id(SharedString::from(format!("sb_art_{i}")))
                            .flex()
                            .items_center()
                            .gap_3()
                            .p_2()
                            .rounded(px(8.))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::bg_row_hover()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.navigate(Page::Artist(aid.clone()), cx);
                            }))
                            .child(self.cover_img(a.cover_url(100), 46.0, 23.0))
                            .child(
                                div()
                                    .flex_1()
                                    .overflow_hidden()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme::text_primary())
                                            .child(truncate(&a.name, 22)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_secondary())
                                            .child("Исполнитель"),
                                    ),
                            ),
                    );
                }
            }
        }

        let mut lib_island = div()
            .flex_1()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .rounded(px(10.))
            .bg(theme::bg_island())
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_2()
                    .pt_1()
                    .child(
                        div()
                            .id("lib_header_btn")
                            .flex()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.navigate(Page::Collection(CollectionTab::Artists), cx);
                            }))
                            .child(icon(Icon::Library, 18.0, theme::text_secondary()))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::text_secondary())
                                    .child("Медиатека"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .id("btn_history_sb")
                                    .p_1p5()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_row_hover()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.navigate(Page::Collection(CollectionTab::History), cx);
                                    }))
                                    .child(icon(Icon::History, 15.0, theme::text_secondary())),
                            )
                            .child(
                                div()
                                    .id("btn_new_folder")
                                    .p_1p5()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_row_hover()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_input_modal(
                                            InputModal::CreateFolder { initial_item: None },
                                            String::new(),
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(icon(Icon::FolderPlus, 15.0, theme::text_secondary())),
                            )
                            .child(
                                div()
                                    .id("btn_new_pl")
                                    .p_1p5()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_row_hover()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.creating_playlist = !this.creating_playlist;
                                        if this.creating_playlist {
                                            this.focus_handle.focus(window, cx);
                                            this.active_field = ActiveField::NewPlaylist;
                                        } else {
                                            this.active_field = ActiveField::None;
                                        }
                                        cx.notify();
                                    }))
                                    .child(icon(Icon::Plus, 16.0, theme::text_secondary())),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1p5()
                    .px_2()
                    .child(filter_pill("sf_pl", "Плейлисты", SidebarFilter::Playlists, cx))
                    .child(filter_pill("sf_alb", "Альбомы", SidebarFilter::Albums, cx))
                    .child(filter_pill("sf_art", "Артисты", SidebarFilter::Artists, cx)),
            );

        if self.creating_playlist {
            lib_island = lib_island.child(
                div().px_2().child(self.render_input_box(
                    "new_pl_input",
                    ActiveField::NewPlaylist,
                    &self.new_playlist_name,
                    "Название плейлиста (Enter)...",
                    cx,
                )),
            );
        }

        lib_island = lib_island.child(lib_list);

        div()
            .w(px(sb_w))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(top_island)
            .child(lib_island)
    }

    // ─────────────────────────── Top Bar inside Center Island ───────────────────────────

    fn render_center_topbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let login = self
            .ui
            .account
            .as_ref()
            .map(|a| a.account.login.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Яндекс".into());

        let narrow_top = self.center_w() < 480.0;
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .px_5()
            .h(self.spx(60.))
            .flex_shrink_0()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("nav_back")
                            .flex_shrink_0()
                            .size(self.spx(32.))
                            .rounded_full()
                            .bg(rgba(0x00000080))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(!self.back_stack.is_empty(), |d| {
                                d.cursor_pointer()
                                    .hover(|s| s.bg(rgba(0x000000cc)))
                                    .active(|s| s.opacity(0.72))
                                    .on_click(cx.listener(|this, _, _, cx| this.go_back(cx)))
                            })
                            .child(icon(
                                Icon::Back,
                                self.s(16.0),
                                if self.back_stack.is_empty() {
                                    theme::text_muted()
                                } else {
                                    theme::white()
                                },
                            )),
                    )
                    .child(
                        div()
                            .id("nav_forward")
                            .flex_shrink_0()
                            .size(self.spx(32.))
                            .rounded_full()
                            .bg(rgba(0x00000080))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(!self.forward_stack.is_empty(), |d| {
                                d.cursor_pointer()
                                    .hover(|s| s.bg(rgba(0x000000cc)))
                                    .active(|s| s.opacity(0.72))
                                    .on_click(cx.listener(|this, _, _, cx| this.go_forward(cx)))
                            })
                            .child(icon(
                                Icon::Forward,
                                self.s(16.0),
                                if self.forward_stack.is_empty() {
                                    theme::text_muted()
                                } else {
                                    theme::white()
                                },
                            )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .max_w(self.spx(340.))
                            .child(self.render_input_box(
                                "top_search",
                                ActiveField::Search,
                                &self.search_query,
                                "Поиск треков, артистов...",
                                cx,
                            )),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when_some(self.available_update.clone(), |d, upd| {
                        let label = if let Some(p) = self.update_progress {
                            format!("Обновление {:.0}%", p * 100.0)
                        } else {
                            format!("Обновить v{} ↑", upd.version)
                        };
                        d.child(
                            div()
                                .id("top_update_pill")
                                .px_3()
                                .h(self.spx(32.))
                                .rounded_full()
                                .bg(theme::accent_gold())
                                .hover(|s| s.bg(theme::accent_gold_hover()))
                                .active(|s| s.opacity(0.78))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::text_dark())
                                .whitespace_nowrap()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.navigate(Page::Settings, cx);
                                }))
                                .child(label),
                        )
                    })
                    .child(
                        div()
                            .id("top_settings_btn")
                            .flex()
                            .items_center()
                            .gap_2()
                            .px(px(if narrow_top { 8.0 } else { 12.0 }))
                            .h(self.spx(34.))
                            .rounded_full()
                            .bg(rgba(0x00000075))
                            .hover(|s| s.bg(rgba(0x000000b8)))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.navigate(Page::Settings, cx);
                            }))
                            .when(!narrow_top, |d| {
                                d.child(
                                    div()
                                        .size(self.spx(22.))
                                        .rounded_full()
                                        .bg(theme::accent_gold())
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(icon(Icon::Note, self.s(12.0), theme::text_dark())),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::white())
                                        .whitespace_nowrap()
                                        .child(login),
                                )
                            })
                            .child(icon(Icon::Settings, self.s(15.0), theme::text_secondary())),
                    ),
            )
    }

    // ─────────────────────────── Home View (Spotify + YT Music) ───────────────────────────

    fn render_home(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let wave_playing = self.ui.wave_active && self.ui.is_playing;

        // 1. YT Music-style mood chips row + unmistakable 1-click "▶ Моя волна" button!
        let moods: &[(&str, &[&str])] = &[
            ("Заряд энергии", &["user:onyourwave", "moodEnergy:active"]),
            ("Спокойное", &["user:onyourwave", "moodEnergy:calm"]),
            ("Весёлое", &["user:onyourwave", "moodEnergy:fun"]),
            ("Грустное", &["user:onyourwave", "moodEnergy:sad"]),
            ("Незнакомое", &["user:onyourwave", "diversity:discover"]),
            ("Любимое", &["user:onyourwave", "diversity:favorite"]),
            ("Без слов", &["user:onyourwave", "language:without-words"]),
        ];

        let mut mood_bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                div()
                    .id("home_wave_go")
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_4()
                    .h(px(36.))
                    .rounded_full()
                    .bg(theme::accent_gold())
                    .hover(|s| s.bg(theme::accent_gold_hover()))
                    .active(|s| s.opacity(0.78))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| this.start_default_wave(cx)))
                    .child(if wave_playing {
                        div()
                            .flex()
                            .items_center()
                            .child(eq_bars(self.anim_clock, true, theme::text_dark(), 14.0))
                    } else {
                        div().child(icon(Icon::Play, 15.0, theme::text_dark()))
                    })
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text_dark())
                            .child(if wave_playing {
                                "Моя волна • Пауза"
                            } else {
                                "Моя волна"
                            }),
                    ),
            );

        for (i, (label, seeds)) in moods.iter().enumerate() {
            let svec: Vec<String> = seeds.iter().map(|s| s.to_string()).collect();
            let title = (*label).to_string();
            mood_bar = mood_bar.child(
                div()
                    .id(SharedString::from(format!("mood_chip_{i}")))
                    .px_3p5()
                    .h(px(34.))
                    .rounded(px(8.))
                    .bg(theme::bg_chip())
                    .hover(|s| s.bg(theme::bg_chip_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text_primary())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.start_wave(svec.clone(), title.clone(), cx);
                    }))
                    .child(*label),
            );
        }

        mood_bar = mood_bar.child(
            div()
                .id("mood_tune_btn")
                .px_3()
                .h(px(34.))
                .rounded(px(8.))
                .bg(theme::bg_chip())
                .hover(|s| s.bg(theme::bg_chip_hover()))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap_1p5()
                .text_xs()
                .text_color(theme::text_secondary())
                .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Wave, cx)))
                .child(icon(Icon::Sliders, 13.0, theme::text_secondary()))
                .child("Настроить"),
        );

        // 2. Responsive Spotify Quick-Access Grid (3 cols when wide, 2 cols when narrow!)
        let cols_per_row = if self.center_w() < 560.0 { 2 } else { 3 };
        let mut quick_tiles: Vec<gpui::AnyElement> = Vec::with_capacity(6);

        // Tile 0: Моя волна
        quick_tiles.push(
            div()
                .id("qtile_wave")
                .group("qt_wave")
                .flex_1()
                .min_w_0()
                .h(self.spx(58.))
                .rounded(px(6.))
                .overflow_hidden()
                .bg(rgba(0xffffff12))
                .hover(|s| s.bg(rgba(0xffffff22)))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap_3()
                .pr_3()
                .on_click(cx.listener(|this, _, _, cx| this.start_default_wave(cx)))
                .child(
                    div()
                        .size(self.spx(58.))
                        .flex_shrink_0()
                        .bg(linear_gradient(
                            135.0,
                            linear_color_stop(rgb(0xffcc00), 0.0),
                            linear_color_stop(rgb(0xff6b00), 1.0),
                        ))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(Icon::Wave, self.s(24.0), theme::text_dark())),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::white())
                        .child("Моя волна"),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .size(self.spx(34.))
                        .rounded_full()
                        .bg(theme::accent_gold())
                        .shadow(soft_card_shadow())
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(
                            if wave_playing {
                                Icon::Pause
                            } else {
                                Icon::Play
                            },
                            self.s(14.0),
                            theme::text_dark(),
                        )),
                )
                .into_any_element(),
        );

        // Tile 1: Мне нравится
        quick_tiles.push(
            div()
                .id("qtile_likes")
                .group("qt_likes")
                .flex_1()
                .min_w_0()
                .h(self.spx(58.))
                .rounded(px(6.))
                .overflow_hidden()
                .bg(rgba(0xffffff12))
                .hover(|s| s.bg(rgba(0xffffff22)))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap_3()
                .pr_3()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.navigate(Page::Collection(CollectionTab::Likes), cx);
                }))
                .child(self.liked_gradient_cover(58.0, 0.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::white())
                        .child("Мне нравится"),
                )
                .child(
                    div()
                        .id("qtile_likes_play")
                        .flex_shrink_0()
                        .size(self.spx(34.))
                        .rounded_full()
                        .bg(theme::accent_gold())
                        .opacity(0.0)
                        .group_hover("qt_likes", |s| s.opacity(1.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.play_source(TrackSource::LikedAll, 0, false, cx);
                        }))
                        .child(icon(Icon::Play, self.s(14.0), theme::text_dark())),
                )
                .into_any_element(),
        );

        // Tiles 2..6: Top 4 user playlists
        for (idx, pl) in self.ui.playlists.iter().take(4).enumerate() {
            let owner = pl.owner_uid();
            let kind = pl.kind;
            let grp = SharedString::from(format!("qt_pl_{idx}"));
            quick_tiles.push(
                div()
                    .id(SharedString::from(format!("qtile_pl_{idx}")))
                    .group(grp)
                    .flex_1()
                    .min_w_0()
                    .h(self.spx(58.))
                    .rounded(px(6.))
                    .overflow_hidden()
                    .bg(rgba(0xffffff12))
                    .hover(|s| s.bg(rgba(0xffffff22)))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_3()
                    .pr_3()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.navigate(
                            Page::Playlist {
                                owner_uid: owner,
                                kind,
                            },
                            cx,
                        );
                    }))
                    .child(self.cover_img(pl.cover_url(100), 58.0, 0.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::white())
                            .child(pl.title.clone()),
                    )
                    .into_any_element(),
            );
        }

        let mut quick_grid = div().flex().flex_col().gap_2p5();
        let mut iter = quick_tiles.into_iter();
        while let Some(first) = iter.next() {
            let mut row = div().flex().gap_2p5().child(first);
            for _ in 1..cols_per_row {
                if let Some(el) = iter.next() {
                    row = row.child(el);
                }
            }
            quick_grid = quick_grid.child(row);
        }

        let mut body = div()
            .flex()
            .flex_col()
            .gap_6()
            .px_6()
            .pb_8()
            .child(mood_bar);

        // Saved user Wave Presets strip right on Home for 1-click launch!
        if !self.ui.settings.wave_presets.is_empty() {
            let mut preset_row = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::text_muted())
                        .pr_1()
                        .child("МОИ ПРЕСЕТЫ:"),
                );
            for (pi, pr) in self.ui.settings.wave_presets.iter().enumerate() {
                let seeds = pr.seeds.clone();
                let name = pr.name.clone();
                let sub = pr.subtitle.clone();
                let cov = pr.cover_url.clone();
                let active_now = self.ui.wave_active && self.active_wave_seeds == pr.seeds;
                preset_row = preset_row.child(
                    div()
                        .id(SharedString::from(format!("home_wp_{pi}")))
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .px_3()
                        .h(px(32.))
                        .rounded_full()
                        .bg(if active_now {
                            rgba(0xffcc0028)
                        } else {
                            rgba(0xffcc0014)
                        })
                        .border_1()
                        .border_color(if active_now {
                            theme::accent_gold()
                        } else {
                            rgba(0xffcc0038).into()
                        })
                        .hover(|s| s.bg(rgba(0xffcc002a)))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.start_wave_full(
                                seeds.clone(),
                                name.clone(),
                                Some(sub.clone()),
                                cov.clone(),
                                cx,
                            );
                        }))
                        .child(icon(Icon::StarFilled, self.s(12.0), theme::accent_gold()))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::white())
                                .child(pr.name.clone()),
                        ),
                );
            }
            body = body.child(preset_row);
        }

        body = body.child(quick_grid);

        // 3. Pre-parsed Landing blocks from Yandex Music API (ZERO JSON parsing per frame!)
        if self.landing_loaded {
            for (bi, block) in self.landing_blocks.iter().enumerate() {
                match block {
                    HomeBlock::Playlists { title, items } => {
                        let mut shelf = div()
                            .id(SharedString::from(format!("shelf_pl_{bi}")))
                            .flex()
                            .gap_4()
                            .overflow_x_scroll()
                            .pb_2();
                        for (ei, pl) in items.iter().take(8).enumerate() {
                            let owner = pl.owner_uid();
                            let kind = pl.kind;
                            let grp = SharedString::from(format!("card_pl_{bi}_{ei}"));
                            shelf = shelf.child(
                                div()
                                    .id(SharedString::from(format!("c_pl_{bi}_{ei}")))
                                    .group(grp.clone())
                                    .w(self.spx(178.))
                                    .flex_shrink_0()
                                    .p_2p5()
                                    .rounded(px(8.))
                                    .bg(theme::bg_card())
                                    .hover(|s| s.bg(theme::bg_card_hover()))
                                    .cursor_pointer()
                                    .flex()
                                    .flex_col()
                                    .gap_2p5()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.navigate(
                                            Page::Playlist {
                                                owner_uid: owner,
                                                kind,
                                            },
                                            cx,
                                        );
                                    }))
                                    .child(
                                        div()
                                            .relative()
                                            .size(self.spx(158.))
                                            .shadow(soft_card_shadow())
                                            .child(self.cover_img(pl.cover_url(300), 158.0, 7.0))
                                            .child(
                                                div()
                                                    .absolute()
                                                    .right_2()
                                                    .bottom_2()
                                                    .size(self.spx(42.))
                                                    .rounded_full()
                                                    .bg(theme::accent_gold())
                                                    .shadow(soft_card_shadow())
                                                    .opacity(0.0)
                                                    .group_hover(grp, |s| s.opacity(1.0))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(icon(
                                                        Icon::Play,
                                                        self.s(18.0),
                                                        theme::text_dark(),
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap_0p5()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(theme::white())
                                                    .child(truncate(&pl.title, 20)),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme::text_secondary())
                                                    .child(format!("{} треков", pl.track_count)),
                                            ),
                                    ),
                            );
                        }
                        body = body.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_3()
                                .child(
                                    div()
                                        .text_xl()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::white())
                                        .child(title.clone()),
                                )
                                .child(shelf),
                        );
                    }
                    HomeBlock::Albums { title, items } => {
                        let mut shelf = div()
                            .id(SharedString::from(format!("shelf_nr_{bi}")))
                            .flex()
                            .gap_4()
                            .overflow_x_scroll()
                            .pb_2();
                        for (ei, alb) in items.iter().take(10).enumerate() {
                            let aid = alb.id.clone();
                            let grp = SharedString::from(format!("card_nr_{bi}_{ei}"));
                            shelf = shelf.child(
                                div()
                                    .id(SharedString::from(format!("c_nr_{bi}_{ei}")))
                                    .group(grp.clone())
                                    .w(self.spx(178.))
                                    .flex_shrink_0()
                                    .p_2p5()
                                    .rounded(px(8.))
                                    .bg(theme::bg_card())
                                    .hover(|s| s.bg(theme::bg_card_hover()))
                                    .cursor_pointer()
                                    .flex()
                                    .flex_col()
                                    .gap_2p5()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.navigate(Page::Album(aid.clone()), cx);
                                    }))
                                    .child(
                                        div()
                                            .relative()
                                            .size(self.spx(158.))
                                            .shadow(soft_card_shadow())
                                            .child(self.cover_img(alb.cover_url(300), 158.0, 7.0))
                                            .child(
                                                div()
                                                    .absolute()
                                                    .right_2()
                                                    .bottom_2()
                                                    .size(self.spx(42.))
                                                    .rounded_full()
                                                    .bg(theme::accent_gold())
                                                    .shadow(soft_card_shadow())
                                                    .opacity(0.0)
                                                    .group_hover(grp, |s| s.opacity(1.0))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(icon(
                                                        Icon::Play,
                                                        self.s(18.0),
                                                        theme::text_dark(),
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap_0p5()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(theme::white())
                                                    .child(truncate(&alb.title, 20)),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme::text_secondary())
                                                    .child(truncate(&alb.artist_names(), 22)),
                                            ),
                                    ),
                            );
                        }
                        body = body.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_3()
                                .child(
                                    div()
                                        .text_xl()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::white())
                                        .child(title.clone()),
                                )
                                .child(shelf),
                        );
                    }
                    HomeBlock::Chart { title, tracks } => {
                        let mut left_col = div().flex_1().flex().flex_col().gap_1();
                        let mut right_col = div().flex_1().flex().flex_col().gap_1();
                        let src = TrackSource::HomeChart(bi);
                        for (i, tr) in tracks.iter().enumerate() {
                            let row_el = self.render_compact_home_track(tr, i, src, cx);
                            if i < 6 {
                                left_col = left_col.child(row_el);
                            } else {
                                right_col = right_col.child(row_el);
                            }
                        }
                        body = body.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_3()
                                .child(
                                    div()
                                        .text_xl()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::white())
                                        .child(title.clone()),
                                )
                                .child(div().flex().gap_4().child(left_col).child(right_col)),
                        );
                    }
                }
            }
        } else {
            body = body.child(
                div()
                    .text_sm()
                    .text_color(theme::text_muted())
                    .child("Загружаю рекомендации Яндекс Музыки..."),
            );
        }

        body
    }

    fn render_compact_home_track(
        &self,
        track: &Track,
        idx: usize,
        source: TrackSource,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_cur = self
            .ui
            .current_track
            .as_ref()
            .map(|t| t.id == track.id)
            .unwrap_or(false);
        let liked = self.ui.liked_ids.contains(&track.id);

        let chart_alb_id = track
            .albums
            .first()
            .map(|a| a.id.clone())
            .filter(|s| !s.is_empty());
        let mut chart_artists = div()
            .flex()
            .items_center()
            .overflow_hidden()
            .text_xs()
            .text_color(theme::text_secondary());
        if track.artists.is_empty() {
            chart_artists = chart_artists.child(track.artist_names());
        } else {
            for (ai, art) in track.artists.iter().enumerate() {
                if ai > 0 {
                    chart_artists = chart_artists.child(div().mr_1().child(","));
                }
                let aid = art.id.clone();
                chart_artists = chart_artists.child(
                    div()
                        .id(SharedString::from(format!("hc_art_{idx}_{ai}")))
                        .truncate()
                        .when(!aid.is_empty(), |d| {
                            d.cursor_pointer()
                                .hover(|s| s.text_color(theme::white()).underline())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.navigate(Page::Artist(aid.clone()), cx);
                                }))
                        })
                        .child(art.name.clone()),
                );
            }
        }

        div()
            .id(SharedString::from(format!("hchart_{idx}")))
            .flex()
            .items_center()
            .gap_3()
            .px_2()
            .py_1p5()
            .rounded(px(6.))
            .when(is_cur, |d| d.bg(theme::bg_row_active()))
            .hover(|s| s.bg(theme::bg_row_hover()))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_track_menu_from_source(source, idx, None, ev.position, cx);
                }),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.play_source(source, idx, false, cx);
            }))
            .child(
                div()
                    .w(self.spx(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(if is_cur && self.ui.is_playing {
                        eq_bars(self.anim_clock, true, theme::accent_gold(), self.s(14.0))
                    } else {
                        div()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(if is_cur {
                                theme::accent_gold()
                            } else {
                                theme::text_muted()
                            })
                            .child(format!("{}", idx + 1))
                    }),
            )
            .child(self.cover_img(track.cover_url(100), 44.0, 5.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .items_start()
                    .child(
                        div()
                            .id(SharedString::from(format!("hc_tit_{idx}")))
                            .max_w_full()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if is_cur {
                                theme::accent_gold()
                            } else {
                                theme::white()
                            })
                            .when_some(chart_alb_id, |d, aid| {
                                d.cursor_pointer()
                                    .hover(|s| s.underline())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.navigate(Page::Album(aid.clone()), cx);
                                    }))
                            })
                            .child(track.display_title()),
                    )
                    .child(chart_artists),
            )
            .child(
                div()
                    .id(SharedString::from(format!("hchart_like_{idx}")))
                    .p_1p5()
                    .rounded_full()
                    .hover(|s| s.bg(theme::bg_row_hover()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_like_from_source(source, idx);
                    }))
                    .child(icon(
                        if liked {
                            Icon::HeartFilled
                        } else {
                            Icon::HeartOutline
                        },
                        self.s(15.0),
                        if liked {
                            theme::heart_red()
                        } else {
                            theme::text_muted()
                        },
                    )),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child(format_mmss(track.duration_secs())),
            )
    }

    // ─────────────────────────── Spotify Track Table Row ───────────────────────────

    fn render_table_header(&self) -> impl IntoElement {
        let cw = self.center_w();
        let show_album = cw >= 620.0;
        let album_w = if cw >= 820.0 {
            self.s(200.0)
        } else {
            self.s(130.0)
        };
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .pb_2()
            .mb_2()
            .border_b_1()
            .border_color(theme::hairline())
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme::text_muted())
            .child(div().w(self.spx(28.)).flex_shrink_0().child("#"))
            .child(div().flex_1().min_w_0().truncate().child("Название"))
            .when(show_album, |d| {
                d.child(div().w(px(album_w)).flex_shrink_0().truncate().child("Альбом"))
            })
            .child(
                div()
                    .w(self.spx(96.))
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .child("Время"),
            )
    }

    fn render_track_row(
        &self,
        track: &Track,
        idx: usize,
        source: TrackSource,
        removable_playlist_kind: Option<u64>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cw = self.center_w();
        let show_album = cw >= 620.0;
        let album_w = if cw >= 820.0 {
            self.s(200.0)
        } else {
            self.s(130.0)
        };
        let is_cur = self
            .ui
            .current_track
            .as_ref()
            .map(|t| t.id == track.id)
            .unwrap_or(false);
        let liked = self.ui.liked_ids.contains(&track.id);
        let menu_open = self
            .context_menu
            .as_ref()
            .map(|m| m.track.id == track.id && m.index == idx)
            .unwrap_or(false);

        let row_alb_id = track
            .albums
            .first()
            .map(|a| a.id.clone())
            .filter(|s| !s.is_empty());
        let row_alb_id2 = row_alb_id.clone();

        let mut row_artists = div()
            .max_w_full()
            .flex()
            .items_center()
            .overflow_hidden()
            .text_xs()
            .text_color(theme::text_secondary());
        if track.artists.is_empty() {
            row_artists = row_artists.child(track.artist_names());
        } else {
            for (ai, art) in track.artists.iter().enumerate() {
                if ai > 0 {
                    row_artists = row_artists.child(div().flex_shrink_0().mr_1().child(","));
                }
                let aid = art.id.clone();
                row_artists = row_artists.child(
                    div()
                        .id(SharedString::from(format!("tr_art_{}_{}_{}", track.id, idx, ai)))
                        .truncate()
                        .when(!aid.is_empty(), |d| {
                            d.cursor_pointer()
                                .hover(|s| s.text_color(theme::white()).underline())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.navigate(Page::Artist(aid.clone()), cx);
                                }))
                        })
                        .child(art.name.clone()),
                );
            }
        }

        div()
            .id(SharedString::from(format!("tr_{}_{}", track.id, idx)))
            .w_full()
            .min_w_0()
            .h(self.spx(56.0))
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .rounded(px(6.))
            .when(is_cur || menu_open, |d| d.bg(theme::bg_row_active()))
            .hover(|s| s.bg(theme::bg_row_hover()))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_track_menu_from_source(
                        source,
                        idx,
                        removable_playlist_kind,
                        ev.position,
                        cx,
                    );
                }),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.play_source(source, idx, false, cx);
            }))
            .child(
                div()
                    .w(self.spx(28.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .child(if is_cur && self.ui.is_playing {
                        eq_bars(self.anim_clock, true, theme::accent_gold(), self.s(15.0))
                    } else {
                        div()
                            .text_sm()
                            .whitespace_nowrap()
                            .text_color(if is_cur {
                                theme::accent_gold()
                            } else {
                                theme::text_muted()
                            })
                            .child(format!("{}", idx + 1))
                    }),
            )
            .child(self.cover_img(track.cover_url(100), 40.0, 5.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .items_start()
                    .child(
                        div()
                            .id(SharedString::from(format!("tr_tit_{}_{}", track.id, idx)))
                            .max_w_full()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if is_cur {
                                theme::accent_gold()
                            } else {
                                theme::white()
                            })
                            .when_some(row_alb_id, |d, aid| {
                                d.cursor_pointer()
                                    .hover(|s| s.underline())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.navigate(Page::Album(aid.clone()), cx);
                                    }))
                            })
                            .child(track.display_title()),
                    )
                    .child(row_artists),
            )
            .when(show_album, |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!("tr_alb_{}_{}", track.id, idx)))
                        .w(px(album_w))
                        .flex_shrink_0()
                        .truncate()
                        .text_xs()
                        .text_color(theme::text_secondary())
                        .when_some(row_alb_id2, |d, aid| {
                            d.cursor_pointer()
                                .hover(|s| s.text_color(theme::white()).underline())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.navigate(Page::Album(aid.clone()), cx);
                                }))
                        })
                        .child(track.album_title()),
                )
            })
            .child(
                div()
                    .w(self.spx(96.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(
                        div()
                            .id(SharedString::from(format!("tr_lk_{}_{}", track.id, idx)))
                            .p_1()
                            .rounded_full()
                            .hover(|s| s.bg(theme::bg_chip()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.toggle_like_from_source(source, idx);
                            }))
                            .child(icon(
                                if liked {
                                    Icon::HeartFilled
                                } else {
                                    Icon::HeartOutline
                                },
                                self.s(15.0),
                                if liked {
                                    theme::heart_red()
                                } else {
                                    theme::text_muted()
                                },
                            )),
                    )
                    .child(
                        div()
                            .w(self.spx(36.))
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child(format_mmss(track.duration_secs())),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("tr_mn_{}_{}", track.id, idx)))
                            .p_1()
                            .rounded_full()
                            .hover(|s| s.bg(theme::bg_chip()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.open_track_menu_from_source(
                                        source,
                                        idx,
                                        removable_playlist_kind,
                                        ev.position,
                                        cx,
                                    );
                                }),
                            )
                            .child(icon(
                                Icon::More,
                                self.s(15.0),
                                if menu_open {
                                    theme::white()
                                } else {
                                    theme::text_muted()
                                },
                            )),
                    ),
            )
    }

    /// True O(1) virtualized track list driven by `self.center_scroll`:
    /// renders ONLY the ~25-35 visible rows + overscan, even for 1,700+ track playlists,
    /// with zero "Show more" buttons and instant lazy cover loading on scroll!
    fn render_virtual_tracks(
        &self,
        tracks: &[&Track],
        source: TrackSource,
        removable_playlist_kind: Option<u64>,
        header_offset_px: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let total = tracks.len();
        let row_h = self.s(56.0).max(24.0);
        let scroll_y = (-f32::from(self.center_scroll.offset().y)).max(0.0);
        let vp_h = f32::from(self.center_scroll.bounds().size.height).max(900.0);
        let list_scroll = (scroll_y - self.s(header_offset_px)).max(0.0);
        let overscan = 8usize;

        let start = ((list_scroll / row_h).floor() as usize)
            .saturating_sub(overscan)
            .min(total);
        let visible_count = ((vp_h / row_h).ceil() as usize) + overscan * 2 + 4;
        let end = (start + visible_count).min(total);

        let top_pad = start as f32 * row_h;
        let bot_pad = (total - end) as f32 * row_h;

        let mut list = div()
            .flex()
            .flex_col()
            .px_4()
            .pb_8()
            .child(self.render_table_header());

        if top_pad > 0.5 {
            list = list.child(div().h(px(top_pad)).flex_shrink_0());
        }
        for i in start..end {
            list = list.child(self.render_track_row(
                tracks[i],
                i,
                source,
                removable_playlist_kind,
                cx,
            ));
        }
        if bot_pad > 0.5 {
            list = list.child(div().h(px(bot_pad)).flex_shrink_0());
        }
        list
    }

    fn action_chip(
        &self,
        id: &'static str,
        label: &'static str,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> impl IntoElement {
        div()
            .id(id)
            .px_3()
            .py_1()
            .rounded_full()
            .bg(theme::bg_chip())
            .hover(|s| s.bg(theme::bg_chip_hover()))
            .active(|s| s.opacity(0.72))
            .cursor_pointer()
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme::white())
            .on_click(on_click)
            .child(label)
    }

    // ─────────────────────────── Wave View ───────────────────────────

    fn render_wave(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let wave_playing = self.ui.wave_active && self.ui.is_playing;
        let has_filters = !self.selected_wave_seeds.is_empty();
        let has_saveable_active = self.ui.wave_active
            && !self.active_wave_seeds.is_empty()
            && !(self.active_wave_seeds.len() == 1
                && self.active_wave_seeds[0] == "user:onyourwave");
        let can_save_preset = has_filters || has_saveable_active;

        let active_label = if self.ui.wave_active && !self.active_wave_title.is_empty() {
            format!("Сейчас играет: {} • {}", self.active_wave_title, self.active_wave_subtitle)
        } else {
            "Бесконечный поток — включай сразу, сохраняй пресеты или комбинируй фильтры ниже"
                .to_string()
        };

        let mut col = div()
            .flex()
            .flex_col()
            .gap_6()
            .px_6()
            .pb_8()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_6()
                    .rounded(px(12.))
                    .bg(linear_gradient(
                        135.0,
                        linear_color_stop(rgb(0x4a3408), 0.0),
                        linear_color_stop(rgb(0x181818), 1.0),
                    ))
                    .child(
                        div()
                            .text_3xl()
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(theme::white())
                            .child("Моя волна"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme::text_secondary())
                            .child(active_label),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_3()
                            .pt_2()
                            .child(
                                div()
                                    .id("wave_big_go")
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px_6()
                                    .h(px(44.))
                                    .rounded_full()
                                    .bg(theme::accent_gold())
                                    .hover(|s| s.bg(theme::accent_gold_hover()))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.selected_wave_seeds.is_empty() {
                                            let mut seeds = vec!["user:onyourwave".to_string()];
                                            let mut sorted: Vec<String> =
                                                this.selected_wave_seeds.iter().cloned().collect();
                                            sorted.sort();
                                            seeds.extend(sorted);
                                            let sub = this.describe_wave_seeds(&seeds);
                                            let title = format!("Волна: {sub}");
                                            this.start_wave_full(seeds, title, Some(sub), None, cx);
                                        } else {
                                            this.start_default_wave(cx);
                                        }
                                    }))
                                    .child(icon(
                                        if wave_playing && !has_filters {
                                            Icon::Pause
                                        } else {
                                            Icon::Play
                                        },
                                        17.0,
                                        theme::text_dark(),
                                    ))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::text_dark())
                                            .child(if has_filters {
                                                format!("Запустить ({})", self.selected_wave_seeds.len())
                                            } else if wave_playing {
                                                "Пауза".into()
                                            } else {
                                                "Включить Мою волну".into()
                                            }),
                                    ),
                            )
                            .when(can_save_preset, |d| {
                                d.child(
                                    div()
                                        .id("wave_save_preset_btn")
                                        .px_4()
                                        .h(px(44.))
                                        .rounded_full()
                                        .bg(rgba(0xffcc0022))
                                        .border_1()
                                        .border_color(rgba(0xffcc0066))
                                        .hover(|s| s.bg(rgba(0xffcc0036)))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::accent_gold())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let (seeds, sub, default_name, cover) =
                                                if !this.selected_wave_seeds.is_empty() {
                                                    let mut seeds =
                                                        vec!["user:onyourwave".to_string()];
                                                    let mut sorted: Vec<String> = this
                                                        .selected_wave_seeds
                                                        .iter()
                                                        .cloned()
                                                        .collect();
                                                    sorted.sort();
                                                    seeds.extend(sorted);
                                                    let sub = this.describe_wave_seeds(&seeds);
                                                    (seeds, sub.clone(), sub, None)
                                                } else {
                                                    (
                                                        this.active_wave_seeds.clone(),
                                                        this.active_wave_subtitle.clone(),
                                                        this.active_wave_title.clone(),
                                                        this.active_wave_cover.clone(),
                                                    )
                                                };
                                            this.open_input_modal(
                                                InputModal::SaveWavePreset {
                                                    seeds,
                                                    subtitle: sub,
                                                    cover_url: cover,
                                                },
                                                default_name,
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child(icon(Icon::StarFilled, 15.0, theme::accent_gold()))
                                        .child("Сохранить пресет"),
                                )
                            })
                            .when(has_filters, |d| {
                                d.child(
                                    div()
                                        .id("wave_clear_btn")
                                        .px_4()
                                        .h(px(44.))
                                        .rounded_full()
                                        .bg(theme::bg_chip())
                                        .hover(|s| s.bg(theme::bg_chip_hover()))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .text_sm()
                                        .text_color(theme::white())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.selected_wave_seeds.clear();
                                            cx.notify();
                                        }))
                                        .child("Сбросить"),
                                )
                            }),
                    ),
            );

        // 1. User's saved Wave Presets
        {
            let mut grid = div().flex().flex_wrap().gap_3();
            for (pi, pr) in self.ui.settings.wave_presets.iter().enumerate() {
                let seeds = pr.seeds.clone();
                let name = pr.name.clone();
                let sub = pr.subtitle.clone();
                let cov = pr.cover_url.clone();
                let pid_ren = pr.id.clone();
                let name_ren = pr.name.clone();
                let pid_del = pr.id.clone();
                let name_del = pr.name.clone();
                let active_now = self.ui.wave_active && self.active_wave_seeds == pr.seeds;

                grid = grid.child(
                    div()
                        .id(SharedString::from(format!("wp_card_{pi}")))
                        .w(self.spx(248.))
                        .flex_shrink_0()
                        .p_3()
                        .rounded(px(10.))
                        .bg(if active_now {
                            rgba(0xffcc001e)
                        } else {
                            theme::bg_card().into()
                        })
                        .border_1()
                        .border_color(if active_now {
                            theme::accent_gold()
                        } else {
                            rgba(0xffffff12).into()
                        })
                        .hover(|s| s.bg(theme::bg_card_hover()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_3()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.start_wave_full(
                                seeds.clone(),
                                name.clone(),
                                Some(sub.clone()),
                                cov.clone(),
                                cx,
                            );
                        }))
                        .child(if let Some(ref url) = pr.cover_url {
                            self.cover_img(Some(url.clone()), 46.0, 8.0)
                        } else {
                            div()
                                .size(self.spx(46.))
                                .flex_shrink_0()
                                .rounded(px(8.))
                                .bg(rgba(0xffcc0022))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(Icon::StarFilled, self.s(20.0), theme::accent_gold()))
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    div()
                                        .truncate()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(if active_now {
                                            theme::accent_gold()
                                        } else {
                                            theme::white()
                                        })
                                        .child(pr.name.clone()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .child(pr.subtitle.clone()),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_0p5()
                                .child(
                                    div()
                                        .id(SharedString::from(format!("wp_ren_{pi}")))
                                        .p_1p5()
                                        .rounded_full()
                                        .hover(|s| s.bg(rgba(0xffffff1e)))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.open_input_modal(
                                                InputModal::RenameWavePreset {
                                                    preset_id: pid_ren.clone(),
                                                },
                                                name_ren.clone(),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child(icon(Icon::Edit, self.s(13.0), theme::text_muted())),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("wp_del_{pi}")))
                                        .p_1p5()
                                        .rounded_full()
                                        .hover(|s| s.bg(rgba(0xffffff1e)))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            let id = pid_del.clone();
                                            this.core.mutate_settings(|s| {
                                                s.wave_presets.retain(|p| p.id != id);
                                            });
                                            this.show_toast(format!("Пресет «{name_del}» удалён"));
                                            cx.notify();
                                        }))
                                        .child(icon(Icon::Trash, self.s(13.0), theme::text_muted())),
                                ),
                        ),
                );
            }

            if !self.ui.settings.wave_presets.is_empty() {
                col = col.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .child(
                            div()
                                .text_base()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::white())
                                .child("Мои пресеты волны"),
                        )
                        .child(grid),
                );
            }
        }

        // 2. Auto-remembered recent waves (from tracks, artists, albums, playlists, or filters!)
        if !self.ui.settings.recent_waves.is_empty() {
            let mut rec_grid = div().flex().flex_wrap().gap_2p5();
            for (ri, rw) in self.ui.settings.recent_waves.iter().enumerate() {
                let already_saved = self
                    .ui
                    .settings
                    .wave_presets
                    .iter()
                    .any(|p| p.seeds == rw.seeds);
                let seeds = rw.seeds.clone();
                let name = rw.name.clone();
                let sub = rw.subtitle.clone();
                let cov = rw.cover_url.clone();

                let save_seeds = rw.seeds.clone();
                let save_name = rw.name.clone();
                let save_sub = rw.subtitle.clone();
                let save_cov = rw.cover_url.clone();

                rec_grid = rec_grid.child(
                    div()
                        .id(SharedString::from(format!("rw_card_{ri}")))
                        .w(self.spx(248.))
                        .flex_shrink_0()
                        .p_2p5()
                        .rounded(px(9.))
                        .bg(theme::bg_card())
                        .hover(|s| s.bg(theme::bg_card_hover()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_2p5()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.start_wave_full(
                                seeds.clone(),
                                name.clone(),
                                Some(sub.clone()),
                                cov.clone(),
                                cx,
                            );
                        }))
                        .child(if let Some(ref url) = rw.cover_url {
                            self.cover_img(Some(url.clone()), 40.0, 6.0)
                        } else {
                            div()
                                .size(self.spx(40.))
                                .flex_shrink_0()
                                .rounded(px(6.))
                                .bg(theme::bg_chip())
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(Icon::Wave, self.s(17.0), theme::accent_gold()))
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::white())
                                        .child(rw.name.clone()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .child(rw.subtitle.clone()),
                                ),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("rw_save_{ri}")))
                                .p_1p5()
                                .rounded_full()
                                .hover(|s| s.bg(rgba(0xffcc0026)))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.open_input_modal(
                                        InputModal::SaveWavePreset {
                                            seeds: save_seeds.clone(),
                                            subtitle: save_sub.clone(),
                                            cover_url: save_cov.clone(),
                                        },
                                        save_name.clone(),
                                        window,
                                        cx,
                                    );
                                }))
                                .child(icon(
                                    if already_saved {
                                        Icon::StarFilled
                                    } else {
                                        Icon::Star
                                    },
                                    self.s(14.0),
                                    if already_saved {
                                        theme::accent_gold()
                                    } else {
                                        theme::text_secondary()
                                    },
                                )),
                        ),
                );
            }

            col = col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::white())
                                    .child("Недавние волны"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_muted())
                                    .child("Нажми ★ чтобы сохранить как постоянный пресет"),
                            ),
                    )
                    .child(rec_grid),
            );
        }

        // 3. Curated quick presets
        {
            let quick_presets: &[(&str, &str, &[&str])] = &[
                (
                    "Энергия и драйв",
                    "Бодрое • Популярное",
                    &["user:onyourwave", "moodEnergy:active", "diversity:popular"],
                ),
                (
                    "Ночной чилл",
                    "Спокойное • Незнакомое",
                    &["user:onyourwave", "moodEnergy:calm", "diversity:discover"],
                ),
                (
                    "Свежие открытия",
                    "Незнакомое",
                    &["user:onyourwave", "diversity:discover"],
                ),
                (
                    "Только любимое",
                    "Любимое",
                    &["user:onyourwave", "diversity:favorite"],
                ),
                (
                    "Фокус без слов",
                    "Спокойное • Без слов",
                    &[
                        "user:onyourwave",
                        "moodEnergy:calm",
                        "language:without-words",
                    ],
                ),
            ];
            let mut qp_row = div().flex().flex_wrap().gap_2();
            for (qi, (title, sub, seeds)) in quick_presets.iter().enumerate() {
                let svec: Vec<String> = seeds.iter().map(|s| s.to_string()).collect();
                let t = (*title).to_string();
                let su = (*sub).to_string();
                qp_row = qp_row.child(
                    div()
                        .id(SharedString::from(format!("wqp_{qi}")))
                        .px_3p5()
                        .py_2()
                        .rounded(px(9.))
                        .bg(theme::bg_chip())
                        .hover(|s| s.bg(theme::bg_chip_hover()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_2()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.start_wave_full(
                                svec.clone(),
                                t.clone(),
                                Some(su.clone()),
                                None,
                                cx,
                            );
                        }))
                        .child(icon(Icon::Wave, self.s(13.0), theme::accent_gold()))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::white())
                                .child(*title),
                        ),
                );
            }
            col = col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::white())
                            .child("Готовые пресеты"),
                    )
                    .child(qp_row),
            );
        }

        let builtin: &[(&str, &[(&str, &str)])] = &[
            (
                "Настроение",
                &[
                    ("Бодрое", "moodEnergy:active"),
                    ("Весёлое", "moodEnergy:fun"),
                    ("Спокойное", "moodEnergy:calm"),
                    ("Грустное", "moodEnergy:sad"),
                ],
            ),
            (
                "Характер",
                &[
                    ("Любимое", "diversity:favorite"),
                    ("Незнакомое", "diversity:discover"),
                    ("Популярное", "diversity:popular"),
                ],
            ),
            (
                "Язык",
                &[
                    ("Русский", "language:russian"),
                    ("Иностранный", "language:not-russian"),
                    ("Без слов", "language:without-words"),
                ],
            ),
        ];

        for (gi, (title, items)) in builtin.iter().enumerate() {
            let mut chips = div().flex().flex_wrap().gap_2();
            for (ii, (label, seed)) in items.iter().enumerate() {
                let active = self.selected_wave_seeds.contains(*seed);
                let s = (*seed).to_string();
                chips = chips.child(
                    div()
                        .id(SharedString::from(format!("wb_{gi}_{ii}")))
                        .px_4()
                        .py_2()
                        .rounded_full()
                        .cursor_pointer()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .bg(if active {
                            theme::white()
                        } else {
                            theme::bg_chip()
                        })
                        .text_color(if active {
                            theme::text_dark()
                        } else {
                            theme::white()
                        })
                        .hover(|st| {
                            st.bg(if active {
                                theme::white()
                            } else {
                                theme::bg_chip_hover()
                            })
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.selected_wave_seeds.remove(&s) {
                                this.selected_wave_seeds.insert(s.clone());
                            }
                            cx.notify();
                        }))
                        .child(*label),
                );
            }
            col = col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::white())
                            .child(*title),
                    )
                    .child(chips),
            );
        }

        if let Some(ref ws) = self.wave_settings {
            for (bi, block) in ws.blocks.iter().enumerate() {
                if block.items.is_empty() {
                    continue;
                }
                let bname = match block.block_type.as_str() {
                    "contexts" => "Под занятие",
                    "moods" => "Оттенки настроения",
                    "genres" => "Жанры",
                    other => other,
                };
                let mut chips = div().flex().flex_wrap().gap_2();
                for (ii, item) in block.items.iter().enumerate() {
                    let seed = item.id.seed_str();
                    let active = self.selected_wave_seeds.contains(&seed);
                    chips = chips.child(
                        div()
                            .id(SharedString::from(format!("ws_{bi}_{ii}")))
                            .px_4()
                            .py_2()
                            .rounded_full()
                            .cursor_pointer()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .bg(if active {
                                theme::white()
                            } else {
                                theme::bg_chip()
                            })
                            .text_color(if active {
                                theme::text_dark()
                            } else {
                                theme::white()
                            })
                            .hover(|st| {
                                st.bg(if active {
                                    theme::white()
                                } else {
                                    theme::bg_chip_hover()
                                })
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.selected_wave_seeds.remove(&seed) {
                                    this.selected_wave_seeds.insert(seed.clone());
                                }
                                cx.notify();
                            }))
                            .child(item.name.clone()),
                    );
                }
                col = col.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_base()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::white())
                                .child(bname.to_string()),
                        )
                        .child(chips),
                );
            }
        }

        col
    }

    // ─────────────────────────── Search View ───────────────────────────

    fn render_search(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut tabs = div().flex().items_center().gap_2();
        for t in [
            SearchTab::All,
            SearchTab::Tracks,
            SearchTab::Artists,
            SearchTab::Albums,
            SearchTab::Playlists,
        ] {
            let active = self.search_tab == t;
            tabs = tabs.child(
                div()
                    .id(SharedString::from(format!("stab_{}", t.api_type())))
                    .px_4()
                    .py_1p5()
                    .rounded_full()
                    .cursor_pointer()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .bg(if active {
                        theme::white()
                    } else {
                        theme::bg_chip()
                    })
                    .text_color(if active {
                        theme::text_dark()
                    } else {
                        theme::white()
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.search_tab != t {
                            this.page_anim = 0.0;
                            this.center_scroll.reset();
                            this.search_tab = t;
                        }
                        this.submit_search(cx);
                    }))
                    .child(t.label()),
            );
        }

        let mut col = div().flex().flex_col().gap_5().px_6().pb_8().child(tabs);

        if self.search_loading {
            col = col.child(div().text_sm().text_color(theme::text_secondary()).child("Ищу..."));
        } else if let Some(ref sr) = self.search_result {
            if let Some(ref ab) = sr.artists {
                if !ab.results.is_empty() {
                    let mut grid = div().flex().flex_wrap().gap_4();
                    for (i, a) in ab.results.iter().take(6).enumerate() {
                        let aid = a.id.clone();
                        grid = grid.child(
                            div()
                                .id(SharedString::from(format!("sart_{i}")))
                                .w(self.spx(148.))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .p_2p5()
                                .rounded(px(8.))
                                .bg(theme::bg_card())
                                .hover(|s| s.bg(theme::bg_card_hover()))
                                .cursor_pointer()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_2()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.navigate(Page::Artist(aid.clone()), cx);
                                }))
                                .child(self.cover_img(a.cover_url(300), 124.0, 62.0))
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_center()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::white())
                                        .child(a.name.clone()),
                                ),
                        );
                    }
                    col = col.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(div().text_lg().font_weight(FontWeight::BOLD).child("Исполнители"))
                            .child(grid),
                    );
                }
            }
            if let Some(ref tb) = sr.tracks {
                if !tb.results.is_empty() {
                    let mut list = div().flex().flex_col().child(self.render_table_header());
                    for (i, tr) in tb.results.iter().take(25).enumerate() {
                        list = list.child(self.render_track_row(tr, i, TrackSource::Search, None, cx));
                    }
                    col = col.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(div().text_lg().font_weight(FontWeight::BOLD).child("Треки"))
                            .child(list),
                    );
                }
            }
            if let Some(ref albs) = sr.albums {
                if !albs.results.is_empty() {
                    let mut grid = div().flex().flex_wrap().gap_4();
                    for (i, alb) in albs.results.iter().take(8).enumerate() {
                        let aid = alb.id.clone();
                        grid = grid.child(
                            div()
                                .id(SharedString::from(format!("salb_{i}")))
                                .w(self.spx(164.))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .p_2p5()
                                .rounded(px(8.))
                                .bg(theme::bg_card())
                                .hover(|s| s.bg(theme::bg_card_hover()))
                                .cursor_pointer()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.navigate(Page::Album(aid.clone()), cx);
                                }))
                                .child(self.cover_img(alb.cover_url(300), 144.0, 6.0))
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .child(alb.title.clone()),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .child(alb.artist_names()),
                                ),
                        );
                    }
                    col = col.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(div().text_lg().font_weight(FontWeight::BOLD).child("Альбомы"))
                            .child(grid),
                    );
                }
            }
            if let Some(ref pls) = sr.playlists {
                if !pls.results.is_empty() {
                    let mut grid = div().flex().flex_wrap().gap_4();
                    for (i, pl) in pls.results.iter().take(8).enumerate() {
                        let owner = pl.owner_uid();
                        let kind = pl.kind;
                        grid = grid.child(
                            div()
                                .id(SharedString::from(format!("spl_{i}")))
                                .w(self.spx(164.))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .p_2p5()
                                .rounded(px(8.))
                                .bg(theme::bg_card())
                                .hover(|s| s.bg(theme::bg_card_hover()))
                                .cursor_pointer()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.navigate(
                                        Page::Playlist {
                                            owner_uid: owner,
                                            kind,
                                        },
                                        cx,
                                    );
                                }))
                                .child(self.cover_img(pl.cover_url(300), 144.0, 6.0))
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .child(pl.title.clone()),
                                ),
                        );
                    }
                    col = col.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(div().text_lg().font_weight(FontWeight::BOLD).child("Плейлисты"))
                            .child(grid),
                    );
                }
            }
        } else {
            col = col.child(
                div()
                    .text_sm()
                    .text_color(theme::text_muted())
                    .child("Введи запрос в поле поиска сверху и нажми Enter."),
            );
        }

        col
    }

    // ─────────────────────────── Collection Views (Spotify + YT Music Grid) ───────────────────────────

    fn render_collection(&self, tab: CollectionTab, cx: &mut Context<Self>) -> impl IntoElement {
        match tab {
            CollectionTab::Likes => {
                // ZERO Vec<Track> clones on render! Filter by reference only.
                let q = self.likes_filter.to_lowercase();
                let filtered_refs: Vec<&Track> = if q.is_empty() {
                    self.ui.liked_tracks.iter().collect()
                } else {
                    self.ui
                        .liked_tracks
                        .iter()
                        .filter(|t| {
                            t.title.to_lowercase().contains(&q)
                                || t.artist_names().to_lowercase().contains(&q)
                                || t.album_title().to_lowercase().contains(&q)
                        })
                        .collect()
                };

                // Spotify-style Big Gradient Hero Header for Liked Songs!
                let header = div()
                    .flex()
                    .items_end()
                    .gap_6()
                    .px_6()
                    .pt_4()
                    .pb_6()
                    .child(
                        div()
                            .shadow(soft_card_shadow())
                            .child(self.liked_gradient_cover(192.0, 8.0)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::white())
                                    .child("Плейлист"),
                            )
                            .child(
                                div()
                                    .text_size(self.spx(44.))
                                    .font_weight(FontWeight::EXTRA_BOLD)
                                    .text_color(theme::white())
                                    .child("Мне нравится"),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme::text_secondary())
                                    .child(format!("{} треков", self.ui.liked_tracks.len())),
                            ),
                    );

                let action_bar = div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_6()
                    .py_4()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_4()
                            .child(
                                div()
                                    .id("likes_big_play")
                                    .size(self.spx(52.))
                                    .rounded_full()
                                    .bg(theme::accent_gold())
                                    .hover(|s| s.bg(theme::accent_gold_hover()))
                                    .active(|s| s.opacity(0.75))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.play_source(TrackSource::LikedFiltered, 0, false, cx);
                                    }))
                                    .child(icon(Icon::Play, self.s(22.0), theme::text_dark())),
                            )
                            .child(
                                div()
                                    .id("likes_shuf_btn")
                                    .p_2()
                                    .rounded_full()
                                    .hover(|s| s.bg(theme::bg_row_hover()))
                                    .active(|s| s.opacity(0.75))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.play_source(TrackSource::LikedFiltered, 0, true, cx);
                                    }))
                                    .child(icon(Icon::Shuffle, self.s(20.0), theme::text_secondary())),
                            )
                            .child(
                                div()
                                    .id("likes_smart_shuf")
                                    .px_3p5()
                                    .h(self.spx(34.))
                                    .rounded_full()
                                    .bg(rgba(0xb794f41e))
                                    .border_1()
                                    .border_color(rgba(0xb794f455))
                                    .hover(|s| s.bg(rgba(0xb794f433)))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(0xd6bcfa))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.play_source_smart_shuffle(
                                            TrackSource::LikedFiltered,
                                            Some("user:onyourwave".into()),
                                            cx,
                                        );
                                    }))
                                    .child(icon(Icon::StarFilled, self.s(12.0), rgb(0xd6bcfa).into()))
                                    .child("Умный шафл"),
                            )
                            .child(
                                div()
                                    .id("likes_dj_mix")
                                    .px_3p5()
                                    .h(self.spx(34.))
                                    .rounded_full()
                                    .bg(rgba(0xffcc001c))
                                    .border_1()
                                    .border_color(rgba(0xffcc0050))
                                    .hover(|s| s.bg(rgba(0xffcc0030)))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::accent_gold())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.play_source_dj_mix(TrackSource::LikedFiltered, cx);
                                    }))
                                    .child(icon(Icon::Eq, self.s(13.0), theme::accent_gold()))
                                    .child("DJ-микс"),
                            ),
                    )
                    .child(div().w(self.spx(260.)).child(self.render_input_box(
                        "likes_filter_in",
                        ActiveField::LikesFilter,
                        &self.likes_filter,
                        "Фильтр в «Мне нравится»...",
                        cx,
                    )));

                let list = self.render_virtual_tracks(
                    &filtered_refs,
                    TrackSource::LikedFiltered,
                    None,
                    310.0,
                    cx,
                );

                div()
                    .flex()
                    .flex_col()
                    .child(header)
                    .child(action_bar)
                    .child(list)
            }
            CollectionTab::Artists => {
                // YT Music / Spotify Circular Artist Grid!
                let mut grid = div().flex().flex_wrap().gap_5();
                for (i, a) in self.ui.liked_artists.iter().enumerate() {
                    let aid = a.id.clone();
                    grid = grid.child(
                        div()
                            .id(SharedString::from(format!("coll_art_{i}")))
                            .w(self.spx(164.))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .p_3()
                            .rounded(px(10.))
                            .hover(|s| s.bg(theme::bg_card_hover()))
                            .cursor_pointer()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_2p5()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.navigate(Page::Artist(aid.clone()), cx);
                            }))
                            .child(
                                div()
                                    .shadow(soft_card_shadow())
                                    .child(self.cover_img(a.cover_url(300), 140.0, 70.0)),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_center()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::white())
                                    .child(a.name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child("Исполнитель"),
                            ),
                    );
                }
                div()
                    .flex()
                    .flex_col()
                    .gap_5()
                    .px_6()
                    .pb_8()
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::BOLD)
                            .child("Исполнители"),
                    )
                    .child(grid)
            }
            CollectionTab::Albums => {
                // Folders row (clickable -> floating popover, droppable -> move album into folder!)
                let mut folders_row = div().flex().flex_wrap().items_center().gap_2p5();
                for (fi, folder) in self.ui.settings.folders.iter().enumerate() {
                    let fid = folder.id.clone();
                    let fid_click = fid.clone();
                    let fid_rmb = fid.clone();
                    let fid_drop = fid.clone();
                    let fname = folder.name.clone();
                    let fname_drop = fname.clone();
                    let cnt = folder.items.len();
                    folders_row = folders_row.child(
                        div()
                            .id(SharedString::from(format!("coll_alb_fld_{fi}")))
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3p5()
                            .py_2()
                            .rounded(px(10.))
                            .bg(rgba(0xffcc0016))
                            .border_1()
                            .border_color(rgba(0xffcc0038))
                            .hover(|s| s.bg(rgba(0xffcc0028)))
                            .cursor_pointer()
                            .drag_over::<DragLibraryItem>(|s, _, _, _| {
                                s.bg(rgba(0xffcc003a)).border_color(theme::accent_gold())
                            })
                            .on_drop(cx.listener(move |this, dragged: &DragLibraryItem, _, cx| {
                                let k = dragged.key.clone();
                                let f = fid_drop.clone();
                                this.core.mutate_settings(|s| s.move_item_to_folder(&k, &f));
                                this.show_toast(format!(
                                    "«{}» → папка «{}»",
                                    dragged.title, fname_drop
                                ));
                                cx.notify();
                            }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    this.close_all_popovers();
                                    this.folder_popover = Some(FolderPopover {
                                        folder_id: fid_click.clone(),
                                        x: f32::from(ev.position.x),
                                        y: f32::from(ev.position.y) + 12.0,
                                    });
                                    cx.notify();
                                }),
                            )
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.close_all_popovers();
                                    this.folder_context_menu = Some(FolderContextMenu {
                                        folder_id: fid_rmb.clone(),
                                        x: f32::from(ev.position.x),
                                        y: f32::from(ev.position.y),
                                    });
                                    cx.notify();
                                }),
                            )
                            .child(icon(Icon::Folder, self.s(16.0), theme::accent_gold()))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::white())
                                    .child(fname),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child(format!("{cnt}")),
                            ),
                    );
                }
                folders_row = folders_row.child(
                    div()
                        .id("coll_alb_add_fld")
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .px_3()
                        .py_2()
                        .rounded(px(10.))
                        .bg(theme::bg_chip())
                        .hover(|s| s.bg(theme::bg_chip_hover()))
                        .cursor_pointer()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_secondary())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_input_modal(
                                InputModal::CreateFolder { initial_item: None },
                                String::new(),
                                window,
                                cx,
                            );
                        }))
                        .child(icon(Icon::FolderPlus, self.s(15.0), theme::text_secondary()))
                        .child("Новая папка"),
                );

                let mut indices: Vec<usize> = (0..self.ui.liked_albums.len()).collect();
                indices.sort_by_key(|&i| {
                    let k = album_key(&self.ui.liked_albums[i].id);
                    self.ui
                        .settings
                        .pinned_items
                        .iter()
                        .position(|p| p == &k)
                        .map(|pos| (0usize, pos))
                        .unwrap_or((1usize, i))
                });

                let mut grid = div().flex().flex_wrap().gap_5();
                for i in indices {
                    let alb = &self.ui.liked_albums[i];
                    let aid = alb.id.clone();
                    let key = album_key(&aid);
                    let pinned = self.ui.settings.is_pinned(&key);
                    let display_title = self.item_display_name(&key, &alb.title);
                    let subtitle = alb.artist_names();
                    let drag_item = DragLibraryItem {
                        key: key.clone(),
                        title: display_title.clone(),
                        subtitle: subtitle.clone(),
                    };
                    let rmb_key = key.clone();
                    let rmb_orig = alb.title.clone();
                    let rmb_cover = alb.cover_url(300);
                    let wave_seed = format!("album:{aid}");

                    grid = grid.child(
                        div()
                            .id(SharedString::from(format!("coll_alb_{i}")))
                            .relative()
                            .w(self.spx(176.))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .p_2p5()
                            .rounded(px(8.))
                            .bg(theme::bg_card())
                            .hover(|s| s.bg(theme::bg_card_hover()))
                            .cursor_pointer()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .on_drag(drag_item, |d: &DragLibraryItem, _: Point<Pixels>, _, cx| {
                                cx.new(|_| DragPreview {
                                    title: d.title.clone(),
                                    subtitle: d.subtitle.clone(),
                                })
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.navigate(Page::Album(aid.clone()), cx);
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.close_all_popovers();
                                    this.lib_context_menu = Some(LibraryContextMenu {
                                        key: rmb_key.clone(),
                                        original_title: rmb_orig.clone(),
                                        cover_url: rmb_cover.clone(),
                                        is_album: true,
                                        wave_seed: wave_seed.clone(),
                                        x: f32::from(ev.position.x),
                                        y: f32::from(ev.position.y),
                                    });
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .relative()
                                    .child(self.cover_img(alb.cover_url(300), 156.0, 6.0))
                                    .when(pinned, |d| {
                                        d.child(
                                            div()
                                                .absolute()
                                                .top_1p5()
                                                .right_1p5()
                                                .size(self.spx(24.))
                                                .rounded_full()
                                                .bg(rgba(0x000000aa))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(icon(
                                                    Icon::Pin,
                                                    self.s(12.0),
                                                    theme::accent_gold(),
                                                )),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .child(display_title),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child(subtitle),
                            ),
                    );
                }
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .px_6()
                    .pb_8()
                    .child(div().text_2xl().font_weight(FontWeight::BOLD).child("Альбомы"))
                    .child(folders_row)
                    .child(grid)
            }
            CollectionTab::Playlists => {
                let mut folders_row = div().flex().flex_wrap().items_center().gap_2p5();
                for (fi, folder) in self.ui.settings.folders.iter().enumerate() {
                    let fid = folder.id.clone();
                    let fid_click = fid.clone();
                    let fid_rmb = fid.clone();
                    let fid_drop = fid.clone();
                    let fname = folder.name.clone();
                    let fname_drop = fname.clone();
                    let cnt = folder.items.len();
                    folders_row = folders_row.child(
                        div()
                            .id(SharedString::from(format!("coll_pl_fld_{fi}")))
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3p5()
                            .py_2()
                            .rounded(px(10.))
                            .bg(rgba(0xffcc0016))
                            .border_1()
                            .border_color(rgba(0xffcc0038))
                            .hover(|s| s.bg(rgba(0xffcc0028)))
                            .cursor_pointer()
                            .drag_over::<DragLibraryItem>(|s, _, _, _| {
                                s.bg(rgba(0xffcc003a)).border_color(theme::accent_gold())
                            })
                            .on_drop(cx.listener(move |this, dragged: &DragLibraryItem, _, cx| {
                                let k = dragged.key.clone();
                                let f = fid_drop.clone();
                                this.core.mutate_settings(|s| s.move_item_to_folder(&k, &f));
                                this.show_toast(format!(
                                    "«{}» → папка «{}»",
                                    dragged.title, fname_drop
                                ));
                                cx.notify();
                            }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    this.close_all_popovers();
                                    this.folder_popover = Some(FolderPopover {
                                        folder_id: fid_click.clone(),
                                        x: f32::from(ev.position.x),
                                        y: f32::from(ev.position.y) + 12.0,
                                    });
                                    cx.notify();
                                }),
                            )
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.close_all_popovers();
                                    this.folder_context_menu = Some(FolderContextMenu {
                                        folder_id: fid_rmb.clone(),
                                        x: f32::from(ev.position.x),
                                        y: f32::from(ev.position.y),
                                    });
                                    cx.notify();
                                }),
                            )
                            .child(icon(Icon::Folder, self.s(16.0), theme::accent_gold()))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::white())
                                    .child(fname),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child(format!("{cnt}")),
                            ),
                    );
                }
                folders_row = folders_row.child(
                    div()
                        .id("coll_pl_add_fld")
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .px_3()
                        .py_2()
                        .rounded(px(10.))
                        .bg(theme::bg_chip())
                        .hover(|s| s.bg(theme::bg_chip_hover()))
                        .cursor_pointer()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_secondary())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_input_modal(
                                InputModal::CreateFolder { initial_item: None },
                                String::new(),
                                window,
                                cx,
                            );
                        }))
                        .child(icon(Icon::FolderPlus, self.s(15.0), theme::text_secondary()))
                        .child("Новая папка"),
                );

                let mut indices: Vec<usize> = (0..self.ui.playlists.len()).collect();
                indices.sort_by_key(|&i| {
                    let pl = &self.ui.playlists[i];
                    let k = playlist_key(pl.owner_uid(), pl.kind);
                    self.ui
                        .settings
                        .pinned_items
                        .iter()
                        .position(|p| p == &k)
                        .map(|pos| (0usize, pos))
                        .unwrap_or((1usize, i))
                });

                let mut grid = div().flex().flex_wrap().gap_5();
                for i in indices {
                    let pl = &self.ui.playlists[i];
                    let owner = pl.owner_uid();
                    let kind = pl.kind;
                    let key = playlist_key(owner, kind);
                    let pinned = self.ui.settings.is_pinned(&key);
                    let display_title = self.item_display_name(&key, &pl.title);
                    let subtitle = format!("{} треков", pl.track_count);
                    let drag_item = DragLibraryItem {
                        key: key.clone(),
                        title: display_title.clone(),
                        subtitle: subtitle.clone(),
                    };
                    let rmb_key = key.clone();
                    let rmb_orig = pl.title.clone();
                    let rmb_cover = pl.cover_url(300);
                    let wave_seed = format!("playlist:{owner}_{kind}");

                    grid = grid.child(
                        div()
                            .id(SharedString::from(format!("coll_pl_{i}")))
                            .relative()
                            .w(self.spx(176.))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .p_2p5()
                            .rounded(px(8.))
                            .bg(theme::bg_card())
                            .hover(|s| s.bg(theme::bg_card_hover()))
                            .cursor_pointer()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .on_drag(drag_item, |d: &DragLibraryItem, _: Point<Pixels>, _, cx| {
                                cx.new(|_| DragPreview {
                                    title: d.title.clone(),
                                    subtitle: d.subtitle.clone(),
                                })
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.navigate(
                                    Page::Playlist {
                                        owner_uid: owner,
                                        kind,
                                    },
                                    cx,
                                );
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.close_all_popovers();
                                    this.lib_context_menu = Some(LibraryContextMenu {
                                        key: rmb_key.clone(),
                                        original_title: rmb_orig.clone(),
                                        cover_url: rmb_cover.clone(),
                                        is_album: false,
                                        wave_seed: wave_seed.clone(),
                                        x: f32::from(ev.position.x),
                                        y: f32::from(ev.position.y),
                                    });
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .relative()
                                    .child(self.cover_img(pl.cover_url(300), 156.0, 6.0))
                                    .when(pinned, |d| {
                                        d.child(
                                            div()
                                                .absolute()
                                                .top_1p5()
                                                .right_1p5()
                                                .size(self.spx(24.))
                                                .rounded_full()
                                                .bg(rgba(0x000000aa))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(icon(
                                                    Icon::Pin,
                                                    self.s(12.0),
                                                    theme::accent_gold(),
                                                )),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .child(display_title),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child(subtitle),
                            ),
                    );
                }
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .px_6()
                    .pb_8()
                    .child(div().text_2xl().font_weight(FontWeight::BOLD).child("Плейлисты"))
                    .child(folders_row)
                    .child(grid)
            }
            CollectionTab::History => {
                let mut list = div().flex().flex_col().child(self.render_table_header());
                for (i, tr) in self.ui.history_tracks.iter().enumerate() {
                    list = list.child(self.render_track_row(tr, i, TrackSource::History, None, cx));
                }
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .px_6()
                    .pb_8()
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::BOLD)
                            .child("Недавно прослушано"),
                    )
                    .child(list)
            }
            CollectionTab::Offline => {
                let mut list = div().flex().flex_col().gap_1();
                if self.ui.offline_tracks.is_empty() {
                    list = list.child(
                        div()
                            .text_sm()
                            .text_color(theme::text_muted())
                            .child("Пока нет скачанных треков. Открой меню ⋯ у любого трека или нажми ↓ в альбоме."),
                    );
                } else {
                    for (i, (tr, sz)) in self.ui.offline_tracks.iter().enumerate() {
                        let mb = *sz as f64 / (1024.0 * 1024.0);
                        let tid = tr.id.clone();
                        list = list.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .child(self.render_track_row(tr, i, TrackSource::Offline, None, cx)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::text_muted())
                                        .child(format!("{mb:.1} МБ")),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("off_del_{i}")))
                                        .p_2()
                                        .rounded_full()
                                        .hover(|s| s.bg(theme::bg_row_hover()))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.core.remove_offline_track(&tid);
                                            cx.notify();
                                        }))
                                        .child(icon(Icon::Close, 14.0, theme::danger_red())),
                                ),
                        );
                    }
                }
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .px_6()
                    .pb_8()
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::BOLD)
                            .child("Офлайн-треки"),
                    )
                    .child(list)
            }
        }
    }

    // ─────────────────────────── Detail Views (Artist / Album / Playlist) ───────────────────────────

    fn render_artist_detail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if self.detail_loading {
            return div()
                .px_6()
                .text_sm()
                .text_color(theme::text_secondary())
                .child("Загружаю артиста...");
        }
        let Some(ref info) = self.artist_detail else {
            return div().px_6().text_sm().text_color(theme::text_muted()).child("Артист не найден");
        };

        let art_id = info.artist.id.clone();
        let art_name = info.artist.name.clone();

        let header = div()
            .flex()
            .items_end()
            .gap_6()
            .px_6()
            .pt_4()
            .pb_6()
            .child(
                div()
                    .shadow(soft_card_shadow())
                    .child(self.cover_img(info.artist.cover_url(400), 176.0, 88.0)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_xs().text_color(theme::white()).child("Исполнитель"))
                    .child(
                        div()
                            .text_size(px(46.))
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(theme::white())
                            .child(info.artist.name.clone()),
                    ),
            );

        let actions = div()
            .flex()
            .items_center()
            .gap_4()
            .px_6()
            .pb_5()
            .child(
                div()
                    .id("art_play")
                    .size(px(52.))
                    .rounded_full()
                    .bg(theme::accent_gold())
                    .hover(|s| s.bg(theme::accent_gold_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.play_source(TrackSource::ArtistPopular, 0, false, cx);
                    }))
                    .child(icon(Icon::Play, 22.0, theme::text_dark())),
            )
            .child(
                div()
                    .id("art_wave")
                    .px_4()
                    .h(px(36.))
                    .rounded_full()
                    .bg(theme::bg_chip())
                    .hover(|s| s.bg(theme::bg_chip_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let cov = this
                            .artist_detail
                            .as_ref()
                            .and_then(|d| d.artist.cover_url(300));
                        this.start_wave_full(
                            vec![format!("artist:{art_id}")],
                            format!("Похоже на {art_name}"),
                            Some(format!("По артисту • {art_name}")),
                            cov,
                            cx,
                        );
                    }))
                    .child(icon(Icon::Wave, 15.0, theme::white()))
                    .child("Волна по артисту"),
            );

        let mut pop_list = div().flex().flex_col().px_4();
        for (i, tr) in info.popular_tracks.iter().take(15).enumerate() {
            pop_list = pop_list.child(self.render_track_row(tr, i, TrackSource::ArtistPopular, None, cx));
        }

        let mut albs = div().flex().flex_wrap().gap_4().px_6();
        for (i, alb) in info.albums.iter().take(12).enumerate() {
            let aid = alb.id.clone();
            albs = albs.child(
                div()
                    .id(SharedString::from(format!("art_alb_{i}")))
                    .w(self.spx(164.))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .p_2p5()
                    .rounded(px(8.))
                    .bg(theme::bg_card())
                    .hover(|s| s.bg(theme::bg_card_hover()))
                    .cursor_pointer()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.navigate(Page::Album(aid.clone()), cx);
                    }))
                    .child(self.cover_img(alb.cover_url(300), 144.0, 6.0))
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .child(alb.title.clone()),
                    )
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child(alb.year.map(|y| y.to_string()).unwrap_or_default()),
                    ),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap_4()
            .pb_8()
            .child(header)
            .child(actions)
            .child(
                div()
                    .px_6()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .child("Популярные треки"),
            )
            .child(pop_list)
            .child(
                div()
                    .px_6()
                    .pt_4()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .child("Альбомы"),
            )
            .child(albs)
    }

    fn render_album_detail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if self.detail_loading {
            return div().px_6().text_sm().text_color(theme::text_secondary()).child("Загружаю альбом...");
        }
        let Some(ref alb) = self.album_detail else {
            return div().px_6().text_sm().text_color(theme::text_muted()).child("Альбом не найден");
        };
        let tracks = alb.all_tracks();
        let alb_key = album_key(&alb.id);
        let alb_display = self.item_display_name(&alb_key, &alb.title);
        let alb_pinned = self.ui.settings.is_pinned(&alb_key);
        let alb_id_wave = alb.id.clone();
        let alb_title_wave = alb_display.clone();
        let alb_cover_wave = alb.cover_url(300);
        let alb_key_pin = alb_key.clone();
        let alb_key_ren = alb_key.clone();
        let alb_orig_ren = alb.title.clone();
        let alb_cur_ren = alb_display.clone();
        let artists_str = alb
            .artists
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");

        let header = div()
            .flex()
            .items_end()
            .gap_6()
            .px_6()
            .pt_4()
            .pb_6()
            .child(
                div()
                    .shadow(soft_card_shadow())
                    .child(self.cover_img(alb.cover_url(400), 192.0, 8.0)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_xs().text_color(theme::white()).child("Альбом"))
                    .child(
                        div()
                            .text_size(px(40.))
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(theme::white())
                            .child(alb_display),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme::text_secondary())
                            .child(format!(
                                "{}{} • {} треков",
                                artists_str,
                                alb.year.map(|y| format!(" • {y}")).unwrap_or_default(),
                                tracks.len()
                            )),
                    ),
            );

        let actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .px_6()
            .pb_5()
            .child(
                div()
                    .id("alb_play")
                    .size(self.spx(52.))
                    .rounded_full()
                    .bg(theme::accent_gold())
                    .hover(|s| s.bg(theme::accent_gold_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.play_source(TrackSource::Album, 0, false, cx);
                    }))
                    .child(icon(Icon::Play, self.s(22.0), theme::text_dark())),
            )
            .child(
                div()
                    .id("alb_smart_shuf")
                    .px_3p5()
                    .h(self.spx(36.))
                    .rounded_full()
                    .bg(rgba(0xb794f41e))
                    .border_1()
                    .border_color(rgba(0xb794f455))
                    .hover(|s| s.bg(rgba(0xb794f433)))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(0xd6bcfa))
                    .on_click(cx.listener({
                        let aid_s = alb.id.clone();
                        move |this, _, _, cx| {
                            this.play_source_smart_shuffle(
                                TrackSource::Album,
                                Some(format!("album:{aid_s}")),
                                cx,
                            );
                        }
                    }))
                    .child(icon(Icon::StarFilled, self.s(12.0), rgb(0xd6bcfa).into()))
                    .child("Умный шафл"),
            )
            .child(
                div()
                    .id("alb_dj_mix")
                    .px_3p5()
                    .h(self.spx(36.))
                    .rounded_full()
                    .bg(rgba(0xffcc001c))
                    .border_1()
                    .border_color(rgba(0xffcc0050))
                    .hover(|s| s.bg(rgba(0xffcc0030)))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::accent_gold())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.play_source_dj_mix(TrackSource::Album, cx);
                    }))
                    .child(icon(Icon::Eq, self.s(13.0), theme::accent_gold()))
                    .child("DJ-микс"),
            )
            .child(
                div()
                    .id("alb_wave")
                    .px_4()
                    .h(self.spx(36.))
                    .rounded_full()
                    .bg(theme::bg_chip())
                    .hover(|s| s.bg(theme::bg_chip_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.start_wave_full(
                            vec![format!("album:{alb_id_wave}")],
                            format!("Волна: {alb_title_wave}"),
                            Some(format!("По альбому • {alb_title_wave}")),
                            alb_cover_wave.clone(),
                            cx,
                        );
                    }))
                    .child(icon(Icon::Wave, self.s(14.0), theme::white()))
                    .child("Волна"),
            )
            .child(
                div()
                    .id("alb_pin_btn")
                    .px_3p5()
                    .h(self.spx(36.))
                    .rounded_full()
                    .bg(if alb_pinned {
                        rgba(0xffcc0022).into()
                    } else {
                        theme::bg_chip()
                    })
                    .hover(|s| s.bg(theme::bg_chip_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if alb_pinned {
                        theme::accent_gold()
                    } else {
                        theme::white()
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let k = alb_key_pin.clone();
                        let mut now_pinned = false;
                        this.core.mutate_settings(|s| {
                            now_pinned = s.toggle_pin(&k);
                        });
                        this.show_toast(if now_pinned {
                            "Альбом закреплён"
                        } else {
                            "Альбом откреплён"
                        });
                        cx.notify();
                    }))
                    .child(icon(
                        Icon::Pin,
                        self.s(13.0),
                        if alb_pinned {
                            theme::accent_gold()
                        } else {
                            theme::text_secondary()
                        },
                    ))
                    .child(if alb_pinned { "Закреплён" } else { "Закрепить" }),
            )
            .child(
                div()
                    .id("alb_ren_btn")
                    .px_3p5()
                    .h(self.spx(36.))
                    .rounded_full()
                    .bg(theme::bg_chip())
                    .hover(|s| s.bg(theme::bg_chip_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_input_modal(
                            InputModal::RenameLibraryItem {
                                key: alb_key_ren.clone(),
                                original_title: alb_orig_ren.clone(),
                            },
                            alb_cur_ren.clone(),
                            window,
                            cx,
                        );
                    }))
                    .child(icon(Icon::Edit, self.s(13.0), theme::text_secondary()))
                    .child("Переименовать"),
            )
            .child(
                div()
                    .id("alb_dl")
                    .p_2p5()
                    .rounded_full()
                    .bg(theme::bg_chip())
                    .hover(|s| s.bg(theme::bg_chip_hover()))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let list = this
                            .album_detail
                            .as_ref()
                            .map(|a| a.all_tracks())
                            .unwrap_or_default();
                        this.show_toast(format!("Скачиваю {} треков офлайн...", list.len()));
                        let c = this.core.clone();
                        this.rt.spawn(async move {
                            for t in list {
                                if !c.state.read().offline_ids.contains(&t.id) {
                                    c.download_offline_track(t).await;
                                }
                            }
                        });
                        cx.notify();
                    }))
                    .child(icon(Icon::Offline, self.s(18.0), theme::white())),
            );

        let mut list = div().flex().flex_col().px_4().pb_8().child(self.render_table_header());
        for (i, tr) in tracks.iter().enumerate() {
            list = list.child(self.render_track_row(tr, i, TrackSource::Album, None, cx));
        }

        div()
            .flex()
            .flex_col()
            .child(header)
            .child(actions)
            .child(list)
    }

    fn render_playlist_detail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if self.detail_loading {
            return div().px_6().text_sm().text_color(theme::text_secondary()).child("Загружаю плейлист...");
        }
        let Some(ref pl) = self.playlist_detail else {
            return div().px_6().text_sm().text_color(theme::text_muted()).child("Плейлист не найден");
        };
        let track_refs: Vec<&Track> = pl.tracks.iter().filter_map(|e| e.track.as_ref()).collect();
        let is_mine = self
            .ui
            .account
            .as_ref()
            .map(|a| a.account.uid == pl.owner_uid())
            .unwrap_or(false);
        let owner_uid = pl.owner_uid();
        let kind = pl.kind;
        let pl_key = playlist_key(owner_uid, kind);
        let pl_display = self.item_display_name(&pl_key, &pl.title);
        let pl_pinned = self.ui.settings.is_pinned(&pl_key);
        let pl_title = pl_display.clone();
        let pl_cover = pl.cover_url(300);
        let pl_key_pin = pl_key.clone();
        let pl_key_ren = pl_key.clone();
        let pl_orig_ren = pl.title.clone();
        let pl_cur_ren = pl_display.clone();

        let header = div()
            .flex()
            .items_end()
            .gap_6()
            .px_6()
            .pt_4()
            .pb_6()
            .child(
                div()
                    .shadow(soft_card_shadow())
                    .child(self.cover_img(pl.cover_url(400), 192.0, 8.0)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_xs().text_color(theme::white()).child("Плейлист"))
                    .child(
                        div()
                            .text_size(px(40.))
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(theme::white())
                            .child(pl_display),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme::text_secondary())
                            .child(format!("{} треков", track_refs.len())),
                    ),
            );

        let mut actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .px_6()
            .pb_5()
            .child(
                div()
                    .id("pl_play")
                    .size(self.spx(52.))
                    .rounded_full()
                    .bg(theme::accent_gold())
                    .hover(|s| s.bg(theme::accent_gold_hover()))
                    .active(|s| s.opacity(0.75))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.play_source(TrackSource::Playlist, 0, false, cx);
                    }))
                    .child(icon(Icon::Play, self.s(22.0), theme::text_dark())),
            )
            .child(
                div()
                    .id("pl_shuf")
                    .p_2p5()
                    .rounded_full()
                    .hover(|s| s.bg(theme::bg_row_hover()))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.play_source(TrackSource::Playlist, 0, true, cx);
                    }))
                    .child(icon(Icon::Shuffle, self.s(20.0), theme::text_secondary())),
            )
            .child(
                div()
                    .id("pl_smart_shuf")
                    .px_3p5()
                    .h(self.spx(36.))
                    .rounded_full()
                    .bg(rgba(0xb794f41e))
                    .border_1()
                    .border_color(rgba(0xb794f455))
                    .hover(|s| s.bg(rgba(0xb794f433)))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(0xd6bcfa))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.play_source_smart_shuffle(
                            TrackSource::Playlist,
                            Some(format!("playlist:{owner_uid}_{kind}")),
                            cx,
                        );
                    }))
                    .child(icon(Icon::StarFilled, self.s(12.0), rgb(0xd6bcfa).into()))
                    .child("Умный шафл"),
            )
            .child(
                div()
                    .id("pl_dj_mix")
                    .px_3p5()
                    .h(self.spx(36.))
                    .rounded_full()
                    .bg(rgba(0xffcc001c))
                    .border_1()
                    .border_color(rgba(0xffcc0050))
                    .hover(|s| s.bg(rgba(0xffcc0030)))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::accent_gold())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.play_source_dj_mix(TrackSource::Playlist, cx);
                    }))
                    .child(icon(Icon::Eq, self.s(13.0), theme::accent_gold()))
                    .child("DJ-микс"),
            )
            .child(
                div()
                    .id("pl_wave")
                    .px_4()
                    .h(self.spx(36.))
                    .rounded_full()
                    .bg(theme::bg_chip())
                    .hover(|s| s.bg(theme::bg_chip_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.start_wave_full(
                            vec![format!("playlist:{owner_uid}_{kind}")],
                            format!("Волна: {pl_title}"),
                            Some(format!("По плейлисту • {pl_title}")),
                            pl_cover.clone(),
                            cx,
                        );
                    }))
                    .child(icon(Icon::Wave, self.s(14.0), theme::white()))
                    .child("Волна"),
            )
            .child(
                div()
                    .id("pl_pin_btn")
                    .px_3p5()
                    .h(self.spx(36.))
                    .rounded_full()
                    .bg(if pl_pinned {
                        rgba(0xffcc0022).into()
                    } else {
                        theme::bg_chip()
                    })
                    .hover(|s| s.bg(theme::bg_chip_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if pl_pinned {
                        theme::accent_gold()
                    } else {
                        theme::white()
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let k = pl_key_pin.clone();
                        let mut now_pinned = false;
                        this.core.mutate_settings(|s| {
                            now_pinned = s.toggle_pin(&k);
                        });
                        this.show_toast(if now_pinned {
                            "Плейлист закреплён"
                        } else {
                            "Плейлист откреплён"
                        });
                        cx.notify();
                    }))
                    .child(icon(
                        Icon::Pin,
                        self.s(13.0),
                        if pl_pinned {
                            theme::accent_gold()
                        } else {
                            theme::text_secondary()
                        },
                    ))
                    .child(if pl_pinned { "Закреплён" } else { "Закрепить" }),
            )
            .when(!is_mine, |d| {
                d.child(
                    div()
                        .id("pl_local_ren_btn")
                        .px_3p5()
                        .h(self.spx(36.))
                        .rounded_full()
                        .bg(theme::bg_chip())
                        .hover(|s| s.bg(theme::bg_chip_hover()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_input_modal(
                                InputModal::RenameLibraryItem {
                                    key: pl_key_ren.clone(),
                                    original_title: pl_orig_ren.clone(),
                                },
                                pl_cur_ren.clone(),
                                window,
                                cx,
                            );
                        }))
                        .child(icon(Icon::Edit, self.s(13.0), theme::text_secondary()))
                        .child("Переименовать"),
                )
            })
            .child(
                div()
                    .id("pl_dl")
                    .p_2p5()
                    .rounded_full()
                    .hover(|s| s.bg(theme::bg_row_hover()))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let list: Vec<Track> = this
                            .playlist_detail
                            .as_ref()
                            .map(|p| p.tracks.iter().filter_map(|e| e.track.clone()).collect())
                            .unwrap_or_default();
                        this.show_toast(format!("Скачиваю {} треков офлайн...", list.len()));
                        let c = this.core.clone();
                        this.rt.spawn(async move {
                            for t in list {
                                if !c.state.read().offline_ids.contains(&t.id) {
                                    c.download_offline_track(t).await;
                                }
                            }
                        });
                        cx.notify();
                    }))
                    .child(icon(Icon::Offline, self.s(18.0), theme::text_secondary())),
            );

        if is_mine && kind != 3 {
            actions = actions
                .child(div().w(px(210.)).child(self.render_input_box(
                    "pl_ren_in",
                    ActiveField::RenamePlaylist,
                    &self.playlist_rename_input,
                    "Переименовать (Enter)...",
                    cx,
                )))
                .child(
                    div()
                        .id("pl_del")
                        .px_3()
                        .h(px(34.))
                        .rounded_full()
                        .bg(theme::bg_chip())
                        .hover(|s| s.bg(theme::bg_chip_hover()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .text_xs()
                        .text_color(theme::danger_red())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let c = this.core.clone();
                            this.navigate(Page::Collection(CollectionTab::Playlists), cx);
                            this.rt.spawn(async move { c.delete_playlist(kind).await });
                        }))
                        .child("Удалить"),
                );
        }

        let rem_kind = if is_mine && kind != 3 { Some(kind) } else { None };
        let list = self.render_virtual_tracks(
            &track_refs,
            TrackSource::Playlist,
            rem_kind,
            310.0,
            cx,
        );

        div()
            .flex()
            .flex_col()
            .child(header)
            .child(actions)
            .child(list)
    }

    // ─────────────────────────── Full-Width 32-Band Studio EQ Console ───────────────────────────

    fn render_eq_studio(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let eq = &self.ui.settings.eq;
        let gains_norm = eq.normalized_gains();

        let mut presets = div().flex().flex_wrap().items_center().gap_2();
        for (pi, (name, preamp, gains)) in EqSettings::presets().into_iter().enumerate() {
            let active = eq.preset_name == name;
            let nm = name.to_string();
            presets = presets.child(
                div()
                    .id(SharedString::from(format!("seqp_{pi}")))
                    .px_3p5()
                    .py_1p5()
                    .rounded_full()
                    .cursor_pointer()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .bg(if active {
                        theme::white()
                    } else {
                        theme::bg_chip()
                    })
                    .text_color(if active {
                        theme::text_dark()
                    } else {
                        theme::white()
                    })
                    .hover(|s| {
                        if active {
                            s.bg(theme::white())
                        } else {
                            s.bg(theme::bg_chip_hover())
                        }
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let next = EqSettings {
                            enabled: nm != "Плоский",
                            preamp_db: preamp,
                            gains_db: gains.to_vec(),
                            preset_name: nm.clone(),
                        };
                        this.core.set_eq(next.clone());
                        this.ui.settings.eq = next;
                        cx.notify();
                    }))
                    .child(name),
            );
        }

        let fader_h = self.s(250.0);
        let scale_col = div()
            .h(px(fader_h))
            .pr_2()
            .flex()
            .flex_col()
            .justify_between()
            .items_end()
            .text_xs()
            .text_color(theme::text_muted())
            .child("+12")
            .child("+6")
            .child("0 dB")
            .child("−6")
            .child("−12");

        let mut faders_row = div()
            .id("eq_studio_faders_scroll")
            .flex_1()
            .overflow_x_scroll()
            .flex()
            .items_start()
            .gap(px(4.0))
            .pb_2();

        for i in 0..EQ_BANDS_HZ.len() {
            let label = EQ_BAND_LABELS[i];
            let db = gains_norm[i];
            let norm = ((db + 12.0) / 24.0).clamp(0.0, 1.0);
            let active_band = db.abs() > 0.1;

            faders_row = faders_row.child(
                div()
                    .flex_shrink_0()
                    .w(self.spx(30.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id(SharedString::from(format!("seq_db_{i}")))
                            .text_size(self.spx(10.0))
                            .font_weight(if active_band {
                                FontWeight::BOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if db > 0.1 {
                                theme::accent_gold()
                            } else if db < -0.1 {
                                rgb(0x4ea8ff).into()
                            } else {
                                theme::text_muted()
                            })
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let mut next = this.ui.settings.eq.clone();
                                next.set_gain(i, 0.0);
                                next.preset_name = "Свой".into();
                                this.core.set_eq(next.clone());
                                this.ui.settings.eq = next;
                                cx.notify();
                            }))
                            .child(format!("{:+.0}", db)),
                    )
                    .child(vertical_eq_slider(
                        SharedString::from(format!("seq_f_{i}")),
                        norm,
                        fader_h,
                        active_band,
                        cx.listener(move |this, &ratio: &f32, _, cx| {
                            let mut next = this.ui.settings.eq.clone();
                            let v = ((ratio * 24.0 - 12.0) * 2.0).round() / 2.0;
                            next.set_gain(i, v);
                            next.enabled = true;
                            next.preset_name = "Свой".into();
                            this.core.set_eq(next.clone());
                            this.ui.settings.eq = next;
                            cx.notify();
                        }),
                    ))
                    .child(
                        div()
                            .text_size(self.spx(10.0))
                            .text_color(theme::text_secondary())
                            .child(label),
                    ),
            );
        }

        let preamp_norm = ((eq.preamp_db + 12.0) / 18.0).clamp(0.0, 1.0);

        div()
            .flex()
            .flex_col()
            .gap_5()
            .px_6()
            .pb_8()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_2xl()
                                    .font_weight(FontWeight::EXTRA_BOLD)
                                    .text_color(theme::white())
                                    .child("32-полосный эквалайзер"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child("ISO 1/3 октавы (16 Гц — 20 кГц, Q=4.32) • Зажми ЛКМ и веди по фейдерам, чтобы рисовать АЧХ • Клик по числу dB сбрасывает полосу в 0"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(self.action_chip(
                                "seq_reset_all",
                                "Сбросить в 0",
                                cx.listener(|this, _, _, cx| {
                                    let mut next = EqSettings::flat();
                                    next.enabled = this.ui.settings.eq.enabled;
                                    this.core.set_eq(next.clone());
                                    this.ui.settings.eq = next;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .id("seq_toggle")
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let mut next = this.ui.settings.eq.clone();
                                        next.ensure_32();
                                        next.enabled = !next.enabled;
                                        this.core.set_eq(next.clone());
                                        this.ui.settings.eq = next;
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(if eq.enabled {
                                                theme::accent_gold()
                                            } else {
                                                theme::text_muted()
                                            })
                                            .child(if eq.enabled { "ВКЛ" } else { "ВЫКЛ" }),
                                    )
                                    .child(macos_toggle(eq.enabled)),
                            ),
                    ),
            )
            .child(
                div()
                    .p_4()
                    .rounded(px(12.))
                    .bg(theme::bg_card())
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(presets)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .w(px(64.))
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::text_secondary())
                                    .child("Preamp"),
                            )
                            .child(bar_slider(
                                "seq_preamp_sl",
                                preamp_norm,
                                18.0,
                                theme::white(),
                                theme::bg_chip(),
                                Some(240.0),
                                cx.listener(|this, &ratio: &f32, _, cx| {
                                    let mut next = this.ui.settings.eq.clone();
                                    next.ensure_32();
                                    next.preamp_db = ((ratio * 18.0 - 12.0) * 2.0).round() / 2.0;
                                    this.core.set_eq(next.clone());
                                    this.ui.settings.eq = next;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .id("seq_preamp_rst")
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .cursor_pointer()
                                    .text_color(theme::white())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let mut next = this.ui.settings.eq.clone();
                                        next.preamp_db = 0.0;
                                        this.core.set_eq(next.clone());
                                        this.ui.settings.eq = next;
                                        cx.notify();
                                    }))
                                    .child(format!("{:+.1} dB", eq.preamp_db)),
                            ),
                    ),
            )
            .child(
                div()
                    .p_5()
                    .rounded(px(12.))
                    .bg(theme::bg_card())
                    .flex()
                    .items_start()
                    .gap_2()
                    .child(div().pt(px(22.)).child(scale_col))
                    .child(faders_row),
            )
    }

    // ─────────────────────────── Settings View ───────────────────────────

    fn refresh_holiday_lights(&mut self) -> bool {
        let today = chrono::Local::now().date_naive();
        let visible = self.ui.settings.show_holiday_lights(today);
        if let Some(year) = self.fireworks.check(today, visible, self.ui.settings.last_fireworks_year) {
            self.ui.settings.last_fireworks_year = Some(year);
            self.core.mutate_settings(|settings| settings.last_fireworks_year = Some(year));
        }
        if self.lights_visible == visible {
            return self.fireworks.elapsed().is_some();
        }
        self.lights_visible = visible;
        self.garland = Default::default();
        true
    }

    fn top_inset(&self) -> f32 {
        if self.lights_visible {
            crate::garland::HEIGHT
        } else if cfg!(windows) {
            32.0
        } else {
            0.0
        }
    }

    fn lights_width(&self) -> f32 {
        #[cfg(windows)]
        let controls = crate::desktop::CONTROLS_WIDTH;
        #[cfg(not(windows))]
        let controls = 0.0;
        (self.viewport_w - controls).max(0.0)
    }

    fn with_titlebar(&self, root: gpui::Div, _window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        #[cfg(windows)]
        let root = root.child(crate::desktop::titlebar(_window.is_maximized(), self.top_inset()));

        root.when(self.lights_visible, |d| {
            d.child(self.garland.render(self.lights_width(), |app| &mut app.garland, cx))
        })
    }

    fn scan_cache_usage(&mut self, cx: &mut Context<Self>) {
        let cache = self.core.cache().clone();
        let scan = cx.background_executor().spawn(async move { cache.cache_usage_bytes() });
        self.cache_scan = Some(cx.spawn(async move |this, cx| {
            let usage = scan.await;
            let _ = this.update(cx, |this, cx| {
                this.cache_usage = Some(usage);
                cx.notify();
            });
        }));
    }

    fn discord_option(
        &self,
        id: &'static str,
        label: &'static str,
        option: fn(&mut ym_cache::AppSettings) -> &mut bool,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(id)
            .flex()
            .items_center()
            .justify_between()
            .pl_4()
            .gap_3()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                let next = !*option(&mut this.ui.settings);
                *option(&mut this.ui.settings) = next;
                this.core.mutate_settings(|settings| *option(settings) = next);
                cx.notify();
            }))
            .child(div().text_sm().text_color(theme::text_secondary()).child(label))
            .child(macos_toggle(enabled))
    }

    fn render_settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = &self.ui.settings;
        let usage = self.cache_usage.map_or_else(
            || "Подсчёт размера кеша…".to_string(),
            |(covers, offline)| format!("Обложки: {:.1} МБ • Офлайн: {:.1} МБ",
                covers as f64 / 1048576.0, offline as f64 / 1048576.0),
        );

        let q_btn = |q: AudioQuality, active: AudioQuality, cx: &mut Context<Self>| {
            let is_a = q == active;
            div()
                .id(SharedString::from(format!("q_{}", q.api_str())))
                .px_4()
                .py_2()
                .rounded_full()
                .cursor_pointer()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .bg(if is_a {
                    theme::white()
                } else {
                    theme::bg_chip()
                })
                .text_color(if is_a {
                    theme::text_dark()
                } else {
                    theme::white()
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.core.set_quality(q);
                    this.ui.settings.quality = q;
                    this.show_toast(format!("Качество: {}", q.label()));
                    cx.notify();
                }))
                .child(q.label())
        };

        let ynison_info = match &self.ui.ynison {
            Some(y) => format!(
                "Устройств: {} • Активное: {} • Трек: {}",
                y.device_count,
                y.active_device_name.as_deref().unwrap_or("нет"),
                y.current_track_id.as_deref().unwrap_or("—")
            ),
            None => "Нажми «Синхронизировать», чтобы проверить устройства".into(),
        };

        div()
            .flex()
            .flex_col()
            .gap_4()
            .px_6()
            .pb_8()
            .child(div().text_2xl().font_weight(FontWeight::BOLD).child("Настройки"))
            .child(
                div()
                    .p_5()
                    .rounded(px(10.))
                    .bg(theme::bg_card())
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(div().text_base().font_weight(FontWeight::BOLD).child("Качество звука"))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(q_btn(AudioQuality::Lossless, s.quality, cx))
                            .child(q_btn(AudioQuality::High, s.quality, cx))
                            .child(q_btn(AudioQuality::Standard, s.quality, cx)),
                    )
                    .child(
                        div()
                            .id("set_norm")
                            .flex()
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let next = !this.ui.settings.normalization;
                                this.core.set_normalization(next);
                                this.ui.settings.normalization = next;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme::text_primary())
                                    .child("Нормализация громкости (R128 / ReplayGain -14 LUFS)"),
                            )
                            .child(macos_toggle(s.normalization)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_4()
                            .child(
                                div()
                                    .w(px(150.))
                                    .text_sm()
                                    .text_color(theme::text_secondary())
                                    .child(format!("Кроссфейд: {:.0} сек", s.crossfade_secs)),
                            )
                            .child(bar_slider(
                                "xfade_sl",
                                s.crossfade_secs / 10.0,
                                18.0,
                                theme::accent_gold(),
                                theme::bg_chip(),
                                Some(220.0),
                                cx.listener(|this, &ratio: &f32, _, cx| {
                                    let secs = (ratio * 10.0).round();
                                    this.core.set_crossfade(secs);
                                    this.ui.settings.crossfade_secs = secs;
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .child(
                div()
                    .p_5()
                    .rounded(px(10.))
                    .bg(theme::bg_card())
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(div().text_base().font_weight(FontWeight::BOLD).child("Интерфейс и масштаб"))
                    .child(
                        div()
                            .id("set_holiday_lights")
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_4()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let enabled = !this.ui.settings.holiday_lights;
                                this.ui.settings.holiday_lights = enabled;
                                this.core.mutate_settings(|settings| settings.holiday_lights = enabled);
                                this.refresh_holiday_lights();
                                cx.notify();
                            }))
                            .child(
                                div().flex_1().min_w_0().flex().flex_col().gap_1()
                                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD)
                                        .child("Новогодняя гирлянда"))
                                    .child(div().text_xs().text_color(theme::text_muted())
                                        .child("С 15 декабря по 15 января. Лампочки переливаются в такт музыке и лопаются по нажатию. 31 декабря и в новогоднюю полночь появится салют.")),
                            )
                            .child(macos_toggle(s.holiday_lights)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_4()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(theme::text_primary())
                                            .child(format!(
                                                "Масштаб интерфейса: {}%",
                                                (self.ui_scale * 100.0).round() as u32
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_muted())
                                            .child("Горячие клавиши: Ctrl + / Ctrl − / Ctrl 0"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(self.action_chip(
                                        "ui_scale_down",
                                        "−5%",
                                        cx.listener(|this, _, _, cx| {
                                            this.set_ui_scale(this.ui_scale - 0.05, cx);
                                        }),
                                    ))
                                    .child(bar_slider(
                                        "ui_scale_sl",
                                        ((self.ui_scale - 0.75) / 0.75).clamp(0.0, 1.0),
                                        18.0,
                                        theme::accent_gold(),
                                        theme::bg_chip(),
                                        Some(160.0),
                                        cx.listener(|this, &ratio: &f32, _, cx| {
                                            this.set_ui_scale(0.75 + ratio * 0.75, cx);
                                        }),
                                    ))
                                    .child(self.action_chip(
                                        "ui_scale_up",
                                        "+5%",
                                        cx.listener(|this, _, _, cx| {
                                            this.set_ui_scale(this.ui_scale + 0.05, cx);
                                        }),
                                    ))
                                    .child(self.action_chip(
                                        "ui_scale_reset",
                                        "100%",
                                        cx.listener(|this, _, _, cx| {
                                            this.set_ui_scale(1.0, cx);
                                        }),
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .pt_2()
                            .border_t_1()
                            .border_color(theme::hairline())
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::text_primary())
                                            .child("Цветовая гамма"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_muted())
                                            .child("Акцентный цвет и фон интерфейса применяются мгновенно"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .children(theme::ACCENT_PRESETS.iter().enumerate().map(|(ai, p)| {
                                        let active = self.ui.settings.theme_accent == p.id
                                            || (self.ui.settings.theme_accent.is_empty() && ai == 0);
                                        let pid = p.id.to_string();
                                        let bg_now = self.ui.settings.theme_bg.clone();
                                        div()
                                            .id(SharedString::from(format!("accent_sw_{ai}")))
                                            .px_2p5()
                                            .py_1()
                                            .rounded_full()
                                            .bg(if active {
                                                theme::bg_chip_hover()
                                            } else {
                                                theme::bg_chip()
                                            })
                                            .border_1()
                                            .border_color(if active {
                                                rgb(p.primary_hex)
                                            } else {
                                                rgba(0xffffff14)
                                            })
                                            .hover(|s| s.bg(theme::bg_chip_hover()))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                theme::apply_theme(&pid, &bg_now);
                                                this.ui.settings.theme_accent = pid.clone();
                                                this.core.set_theme(pid.clone(), bg_now.clone());
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .size(px(12.))
                                                    .rounded_full()
                                                    .bg(rgb(p.primary_hex)),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(if active {
                                                        FontWeight::BOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .text_color(if active {
                                                        theme::white()
                                                    } else {
                                                        theme::text_secondary()
                                                    })
                                                    .child(p.label),
                                            )
                                    })),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .children(theme::BG_PRESETS.iter().enumerate().map(|(bi, b)| {
                                        let active = self.ui.settings.theme_bg == b.id
                                            || (self.ui.settings.theme_bg.is_empty() && bi == 0);
                                        let bid = b.id.to_string();
                                        let acc_now = self.ui.settings.theme_accent.clone();
                                        div()
                                            .id(SharedString::from(format!("bg_sw_{bi}")))
                                            .px_2p5()
                                            .py_1()
                                            .rounded(px(8.))
                                            .bg(rgb(b.island_hex))
                                            .border_1()
                                            .border_color(if active {
                                                theme::accent_gold()
                                            } else {
                                                rgba(0xffffff1a).into()
                                            })
                                            .hover(|s| s.border_color(theme::white()))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                theme::apply_theme(&acc_now, &bid);
                                                this.ui.settings.theme_bg = bid.clone();
                                                this.core.set_theme(acc_now.clone(), bid.clone());
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .size(px(12.))
                                                    .rounded(px(3.))
                                                    .bg(rgb(b.outer_hex))
                                                    .border_1()
                                                    .border_color(rgba(0xffffff33)),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(if active {
                                                        FontWeight::BOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .text_color(if active {
                                                        theme::white()
                                                    } else {
                                                        theme::text_secondary()
                                                    })
                                                    .child(b.label),
                                            )
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child(format!(
                                        "Ширина панелей: левая {:.0} px • правая {:.0} px (тяни границу мышкой)",
                                        self.sidebar_width, self.right_panel_width
                                    )),
                            )
                            .child(self.action_chip(
                                "reset_panels",
                                "Сбросить панели",
                                cx.listener(|this, _, _, cx| {
                                    this.sidebar_width = 274.0;
                                    this.right_panel_width = 302.0;
                                    this.core.set_ui_layout(
                                        this.ui_scale,
                                        this.sidebar_width,
                                        this.right_panel_width,
                                    );
                                    this.show_toast("Ширина панелей сброшена");
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .child(
                div()
                    .p_5()
                    .rounded(px(10.))
                    .bg(theme::bg_card())
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(div().text_base().font_weight(FontWeight::BOLD).child("Система и Ynison"))
                    .child(
                        div()
                            .id("set_tray")
                            .flex()
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let next = !this.ui.settings.minimize_to_tray;
                                this.core.set_minimize_to_tray(next);
                                this.ui.settings.minimize_to_tray = next;
                                cx.notify();
                            }))
                            .child(div().text_sm().child("Скрывать в трей при закрытии окна"))
                            .child(macos_toggle(s.minimize_to_tray)),
                    )
                    .child(
                        div()
                            .id("set_discord")
                            .flex()
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let next = !this.ui.settings.discord_rpc_enabled;
                                this.core.set_discord_rpc_enabled(next);
                                this.ui.settings.discord_rpc_enabled = next;
                                cx.notify();
                            }))
                            .gap_3()
                            .child(div().flex_1().min_w_0().flex().flex_col().gap_1()
                                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD)
                                    .child("Discord Rich Presence"))
                                .child(div().text_xs().text_color(theme::text_muted())
                                    .child("Показывать трек и исполнителя в профиле Discord. Для этого откройте Discord на компьютере.")))
                            .child(macos_toggle(s.discord_rpc_enabled)),
                    )
                    .when(s.discord_rpc_enabled, |d| {
                        d.child(self.discord_option("rpc_cover", "Показывать обложку",
                            |s| &mut s.discord_show_cover, s.discord_show_cover, cx))
                            .child(self.discord_option("rpc_time", "Показывать время и длительность",
                                |s| &mut s.discord_show_time, s.discord_show_time, cx))
                            .child(self.discord_option("rpc_pause", "Оставлять статус на паузе",
                                |s| &mut s.discord_show_paused, s.discord_show_paused, cx))
                    })
                    .child(
                        div()
                            .id("set_yn")
                            .flex()
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let next = !this.ui.settings.ynison_enabled;
                                this.core.set_ynison_enabled(next);
                                this.ui.settings.ynison_enabled = next;
                                cx.notify();
                            }))
                            .child(div().text_sm().child("Синхронизация устройств (Ynison WebSocket)"))
                            .child(macos_toggle(s.ynison_enabled)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_xs().text_color(theme::text_secondary()).child(ynison_info))
                            .child(self.action_chip(
                                "yn_sync_now",
                                "Синхронизировать",
                                cx.listener(|this, _, _, cx| {
                                    this.show_toast("Синхронизация Ynison...");
                                    let c = this.core.clone();
                                    this.rt.spawn(async move { c.refresh_ynison().await });
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .child(
                div()
                    .p_5()
                    .rounded(px(10.))
                    .bg(theme::bg_card())
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(FontWeight::BOLD)
                                            .child(format!(
                                                "Обновления (текущая v{})",
                                                updater::CURRENT_VERSION
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_secondary())
                                            .child(
                                                self.update_status_msg.clone().unwrap_or_else(|| {
                                                    format!(
                                                        "Источник: github.com/{}/releases",
                                                        updater::GITHUB_REPO
                                                    )
                                                }),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .when_some(self.available_update.clone(), |d, upd| {
                                        let busy = self.update_progress.is_some();
                                        let ver_label = upd.version.clone();
                                        d.child(
                                            div()
                                                .id("set_install_upd")
                                                .px_3p5()
                                                .py_1p5()
                                                .rounded_full()
                                                .bg(theme::accent_gold())
                                                .hover(|s| s.bg(theme::accent_gold_hover()))
                                                .active(|s| s.opacity(0.75))
                                                .cursor_pointer()
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(theme::text_dark())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if this.update_progress.is_some() {
                                                        return;
                                                    }
                                                    this.update_progress = Some(0.0);
                                                    this.update_status_msg = Some(format!(
                                                        "Скачиваю {}...",
                                                        upd.asset_name
                                                    ));
                                                    let c = this.core.clone();
                                                    let info = upd.clone();
                                                    this.rt.spawn(async move {
                                                        c.install_update(info).await;
                                                    });
                                                    cx.notify();
                                                }))
                                                .child(if busy {
                                                    format!(
                                                        "Установка {:.0}%...",
                                                        self.update_progress.unwrap_or(0.0) * 100.0
                                                    )
                                                } else {
                                                    format!("Установить v{ver_label}")
                                                }),
                                        )
                                    })
                                    .child(self.action_chip(
                                        "set_check_upd",
                                        if self.update_checking {
                                            "Проверяю..."
                                        } else {
                                            "Проверить обновления"
                                        },
                                        cx.listener(|this, _, _, cx| {
                                            if this.update_checking {
                                                return;
                                            }
                                            this.update_checking = true;
                                            this.update_status_msg =
                                                Some("Проверяю GitHub Releases...".into());
                                            let c = this.core.clone();
                                            this.rt.spawn(async move {
                                                c.check_for_updates(false).await;
                                            });
                                            cx.notify();
                                        }),
                                    )),
                            ),
                    )
                    .when_some(self.update_progress, |d, frac| {
                        d.child(
                            div()
                                .w_full()
                                .h(px(6.))
                                .rounded_full()
                                .bg(theme::bg_chip())
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(frac.clamp(0.0, 1.0)))
                                        .rounded_full()
                                        .bg(theme::accent_gold()),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .p_5()
                    .rounded(px(10.))
                    .bg(theme::bg_card())
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_base().font_weight(FontWeight::BOLD).child("Кеш и аккаунт"))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child(format!(
                                        "{usage} • {}",
                                        self.ui
                                            .account
                                            .as_ref()
                                            .map(|a| format!("{} (UID {})", a.account.login, a.account.uid))
                                            .unwrap_or_default()
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(self.action_chip(
                                "clear_cov",
                                "Очистить обложки",
                                cx.listener(|this, _, _, cx| {
                                    let _ = this.core.cache().clear_cover_cache();
                                    this.scan_cache_usage(cx);
                                    this.cover_paths.clear();
                                    this.cover_ambients.clear();
                                    this.requested_covers.borrow_mut().clear();
                                    this.pending_covers.borrow_mut().clear();
                                    this.show_toast("Кеш обложек очищен");
                                    cx.notify();
                                }),
                            ))
                            .child(self.action_chip(
                                "btn_logout",
                                "Выйти",
                                cx.listener(|this, _, _, cx| {
                                    this.core.logout();
                                    this.auth_required = true;
                                    this.active_field = ActiveField::AuthToken;
                                    cx.notify();
                                }),
                            )),
                    ),
            )
    }

    // ─────────────────────────── Right Island (Spotify Now Playing / Queue / Lyrics / EQ) ───────────────────────────

    fn render_right_island(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab_btn = |id: &'static str, label: &'static str, t: RightTab, cx: &mut Context<Self>| {
            let active = self.right_tab == t;
            div()
                .id(id)
                .px_2p5()
                .py_1()
                .rounded_full()
                .cursor_pointer()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .bg(if active {
                    theme::white()
                } else {
                    theme::bg_chip()
                })
                .text_color(if active {
                    theme::text_dark()
                } else {
                    theme::text_secondary()
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.right_tab != t {
                        this.right_tab = t;
                        this.right_tab_anim = 0.0;
                        this.right_scroll.reset();
                    }
                    if t == RightTab::Lyrics {
                        this.ensure_lyrics_for_current();
                    }
                    cx.notify();
                }))
                .child(label)
        };

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .px_4()
            .pt_4()
            .pb_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(tab_btn("rt_np", "Трек", RightTab::NowPlaying, cx))
                    .child(tab_btn("rt_q", "Очередь", RightTab::Queue, cx))
                    .child(tab_btn("rt_l", "Текст", RightTab::Lyrics, cx))
                    .child(tab_btn("rt_eq", "EQ", RightTab::Eq, cx)),
            )
            .child(
                div()
                    .id("rt_close")
                    .p_1()
                    .rounded_full()
                    .hover(|s| s.bg(theme::bg_row_hover()))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.right_open = false;
                        cx.notify();
                    }))
                    .child(icon(Icon::Close, 14.0, theme::text_secondary())),
            );

        let content: gpui::Div = match self.right_tab {
            RightTab::NowPlaying => {
                let mut col = div().flex().flex_col().gap_4().px_4().pb_4();
                if let Some(ref cur) = self.ui.current_track {
                    let liked = self.ui.liked_ids.contains(&cur.id);
                    let tr_like = cur.clone();
                    let (_, _, eff_rp_w) = self.effective_pane_widths();
                    let np_cover = ((eff_rp_w / self.ui_scale) - 34.0).clamp(140.0, 480.0);
                    let np_album_id = cur
                        .albums
                        .first()
                        .map(|a| a.id.clone())
                        .filter(|s| !s.is_empty());
                    let mut np_artists_row = div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .text_sm()
                        .text_color(theme::text_secondary());
                    if cur.artists.is_empty() {
                        np_artists_row = np_artists_row.child(cur.artist_names());
                    } else {
                        for (ai, art) in cur.artists.iter().enumerate() {
                            if ai > 0 {
                                np_artists_row = np_artists_row.child(div().mr_1().child(","));
                            }
                            let aid = art.id.clone();
                            np_artists_row = np_artists_row.child(
                                div()
                                    .id(SharedString::from(format!("np_art_{ai}")))
                                    .when(!aid.is_empty(), |d| {
                                        d.cursor_pointer()
                                            .hover(|s| s.text_color(theme::white()).underline())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.navigate(Page::Artist(aid.clone()), cx);
                                            }))
                                    })
                                    .child(art.name.clone()),
                            );
                        }
                    }
                    col = col
                        .child(
                            div()
                                .id("np_cover_fs")
                                .cursor_pointer()
                                .shadow(soft_card_shadow())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.fullscreen = true;
                                    this.ensure_lyrics_for_current();
                                    cx.notify();
                                }))
                                .child(self.cover_img(cur.cover_url(600), np_cover, 10.0)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .id("np_track_title")
                                                .truncate()
                                                .text_lg()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(theme::white())
                                                .when_some(np_album_id, |d, aid| {
                                                    d.cursor_pointer()
                                                        .hover(|s| s.underline())
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.navigate(
                                                                Page::Album(aid.clone()),
                                                                cx,
                                                            );
                                                        }))
                                                })
                                                .child(cur.display_title()),
                                        )
                                        .child(np_artists_row),
                                )
                                .child(
                                    div()
                                        .id("np_like")
                                        .p_2()
                                        .rounded_full()
                                        .hover(|s| s.bg(theme::bg_row_hover()))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, _| {
                                            let c = this.core.clone();
                                            let t = tr_like.clone();
                                            this.rt.spawn(async move { c.toggle_like_track(t).await });
                                        }))
                                        .child(icon(
                                            if liked {
                                                Icon::HeartFilled
                                            } else {
                                                Icon::HeartOutline
                                            },
                                            18.0,
                                            if liked {
                                                theme::heart_red()
                                            } else {
                                                theme::text_secondary()
                                            },
                                        )),
                                ),
                        );

                    // "Далее в очереди" card (just like Spotify right sidebar!)
                    if let Some(next_tr) = self.ui.queue.get(self.ui.queue_index + 1) {
                        let next_idx = self.ui.queue_index + 1;
                        col = col.child(
                            div()
                                .p_3()
                                .rounded(px(10.))
                                .bg(theme::bg_card())
                                .flex()
                                .flex_col()
                                .gap_2p5()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(theme::white())
                                                .child("Далее в очереди"),
                                        )
                                        .child(
                                            div()
                                                .id("np_open_q")
                                                .text_xs()
                                                .text_color(theme::text_secondary())
                                                .cursor_pointer()
                                                .hover(|s| s.text_color(theme::white()))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.right_tab = RightTab::Queue;
                                                    cx.notify();
                                                }))
                                                .child("Открыть"),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("np_next_item")
                                        .flex()
                                        .items_center()
                                        .gap_2p5()
                                        .p_1p5()
                                        .rounded(px(6.))
                                        .hover(|s| s.bg(theme::bg_row_hover()))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, _| {
                                            let c = this.core.clone();
                                            this.rt
                                                .spawn(async move { c.jump_to_queue_index(next_idx).await });
                                        }))
                                        .child(self.cover_img(next_tr.cover_url(100), 42.0, 5.0))
                                        .child(
                                            div()
                                                .flex_1()
                                                .overflow_hidden()
                                                .flex()
                                                .flex_col()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(theme::white())
                                                        .child(truncate(&next_tr.display_title(), 24)),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(theme::text_secondary())
                                                        .child(truncate(&next_tr.artist_names(), 26)),
                                                ),
                                        ),
                                ),
                        );
                    }
                } else {
                    col = col.child(
                        div()
                            .py_12()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_3()
                            .child(self.cover_img(None, 160.0, 12.0))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme::text_secondary())
                                    .child("Ничего не играет"),
                            )
                            .child(self.action_chip(
                                "np_wave_go",
                                "Включить Мою волну",
                                cx.listener(|this, _, _, cx| this.start_default_wave(cx)),
                            )),
                    );
                }
                col
            }
            RightTab::Queue => {
                let dj_on = self.ui.dj_enabled;
                let dj_style = self.ui.dj_style;
                let dj_set_mode = self.ui.dj_set_mode;
                let dj_secs = self.ui.dj_transition_secs;
                let dj_bm = self.ui.dj_beatmatch;

                let cur_dj = self
                    .ui
                    .current_track
                    .as_ref()
                    .and_then(|t| self.ui.dj_analyses.get(&t.id));
                let next_dj = self
                    .ui
                    .queue
                    .get(self.ui.queue_index + 1)
                    .and_then(|t| self.ui.dj_analyses.get(&t.id));

                let deck_summary = match (cur_dj, next_dj) {
                    (Some(a), Some(b)) => format!(
                        "{:.0} BPM {}  →  {:.0} BPM {}",
                        a.bpm, a.camelot, b.bpm, b.camelot
                    ),
                    (Some(a), None) if a.bpm > 0.0 => {
                        format!("Сейчас: {:.0} BPM {}", a.bpm, a.camelot)
                    }
                    _ => "AI 4-Stem HTDemucs + Pitch-Free Beatmatch".to_string(),
                };

                let mut dj_card = div()
                    .mb_2()
                    .p_3()
                    .rounded(px(10.))
                    .bg(if dj_on {
                        rgba(0xffcc0014)
                    } else {
                        theme::bg_card().into()
                    })
                    .border_1()
                    .border_color(if self.ui.dj_mixing {
                        theme::accent_gold()
                    } else if dj_on {
                        rgba(0xffcc0044).into()
                    } else {
                        rgba(0xffffff12).into()
                    })
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(icon(
                                        Icon::Eq,
                                        self.s(14.0),
                                        if dj_on {
                                            theme::accent_gold()
                                        } else {
                                            theme::text_secondary()
                                        },
                                    ))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(if dj_on {
                                                theme::accent_gold()
                                            } else {
                                                theme::white()
                                            })
                                            .child(if self.ui.dj_mixing {
                                                let fx = if self.ui.dj_active_fx.is_empty() {
                                                    "СВЕДЕНИЕ"
                                                } else {
                                                    self.ui.dj_active_fx.as_str()
                                                };
                                                format!(
                                                    "⚡ {fx} {}%",
                                                    (self.ui.dj_mix_progress * 100.0).round() as u32
                                                )
                                            } else {
                                                "Club AI DJ".to_string()
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .id("dj_hud_toggle")
                                    .px_2p5()
                                    .py_0p5()
                                    .rounded_full()
                                    .bg(if dj_on {
                                        theme::accent_gold()
                                    } else {
                                        theme::bg_chip()
                                    })
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(if dj_on {
                                        theme::text_dark()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let next = !this.ui.dj_enabled;
                                        this.ui.dj_enabled = next;
                                        let c = this.core.clone();
                                        let st = this.ui.dj_style;
                                        let sm = this.ui.dj_set_mode;
                                        let sc = this.ui.dj_transition_secs;
                                        let bm = this.ui.dj_beatmatch;
                                        this.rt.spawn(async move {
                                            c.set_dj_config(next, st, sm, sc, bm).await;
                                        });
                                        this.show_toast(if next {
                                            format!(
                                                "Club AI DJ включён ({} • {})",
                                                sm.label(),
                                                st.label()
                                            )
                                        } else {
                                            "Club AI DJ выключен".to_string()
                                        });
                                        cx.notify();
                                    }))
                                    .child(if dj_on { "ВКЛ" } else { "ВЫКЛ" }),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child(deck_summary),
                    );

                if dj_on && !self.ui.dj_neural_status.is_empty() && !self.ui.dj_mixing {
                    let is_ready = self.ui.dj_neural_status.starts_with('✓');
                    dj_card = dj_card.child(
                        div()
                            .px_2()
                            .py_0p5()
                            .rounded(px(6.))
                            .bg(if is_ready {
                                rgba(0x1ed76022)
                            } else {
                                rgba(0xb794f422)
                            })
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if is_ready {
                                rgb(0x4ade80)
                            } else {
                                rgb(0xd6bcfa)
                            })
                            .child(self.ui.dj_neural_status.clone()),
                    );
                }

                if self.ui.dj_mixing {
                    dj_card = dj_card.child(
                        div()
                            .w_full()
                            .h(px(4.))
                            .rounded_full()
                            .bg(rgba(0xffffff1a))
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(self.ui.dj_mix_progress.clamp(0.02, 1.0)))
                                    .rounded_full()
                                    .bg(theme::accent_gold()),
                            ),
                    );
                }

                if dj_on {
                    // Instant Pioneer CDJ "Drop / Mix Now!" button
                    dj_card = dj_card.child(
                        div()
                            .id("dj_mix_now_btn")
                            .w_full()
                            .py_1p5()
                            .rounded(px(8.))
                            .bg(theme::accent_gold())
                            .hover(|s| s.bg(theme::accent_gold_hover()))
                            .active(|s| s.opacity(0.8))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_1p5()
                            .text_xs()
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(theme::text_dark())
                            .on_click(cx.listener(|this, _, _, cx| {
                                let c = this.core.clone();
                                this.rt.spawn(async move { c.trigger_dj_mix_now().await });
                                cx.notify();
                            }))
                            .child("⚡ Свести сейчас в следующий трек"),
                    );

                    // Set pacing mode: Party (mid-track!) vs Full Track
                    let mode_row = div().flex().items_center().gap_1().children(
                        [DjSetMode::Party, DjSetMode::FullTrack]
                            .into_iter()
                            .enumerate()
                            .map(|(mi, mode)| {
                                let sel = dj_set_mode == mode;
                                div()
                                    .id(SharedString::from(format!("dj_mode_{mi}")))
                                    .flex_1()
                                    .py_1()
                                    .rounded(px(6.))
                                    .bg(if sel {
                                        rgba(0xffcc002e).into()
                                    } else {
                                        theme::bg_chip()
                                    })
                                    .border_1()
                                    .border_color(if sel {
                                        theme::accent_gold()
                                    } else {
                                        rgba(0x00000000).into()
                                    })
                                    .cursor_pointer()
                                    .text_center()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if sel {
                                        theme::accent_gold()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.ui.dj_enabled = true;
                                        this.ui.dj_set_mode = mode;
                                        let c = this.core.clone();
                                        let st = this.ui.dj_style;
                                        let sc = this.ui.dj_transition_secs;
                                        let bm = this.ui.dj_beatmatch;
                                        this.rt.spawn(async move {
                                            c.set_dj_config(true, st, mode, sc, bm).await;
                                        });
                                        cx.notify();
                                    }))
                                    .child(mode.label())
                            }),
                    );

                    let styles = [
                        DjTransitionStyle::Auto,
                        DjTransitionStyle::RollDrop,
                        DjTransitionStyle::EchoDrop,
                        DjTransitionStyle::ClubPhrase,
                        DjTransitionStyle::FilterSweep,
                    ];
                    let mut st_row = div().flex().flex_wrap().gap_1();
                    for (si, s_opt) in styles.into_iter().enumerate() {
                        let sel = dj_style == s_opt;
                        st_row = st_row.child(
                            div()
                                .id(SharedString::from(format!("dj_st_{si}")))
                                .px_2()
                                .py_0p5()
                                .rounded(px(6.))
                                .bg(if sel { theme::white() } else { theme::bg_chip() })
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if sel {
                                    theme::text_dark()
                                } else {
                                    theme::text_secondary()
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.ui.dj_enabled = true;
                                    this.ui.dj_style = s_opt;
                                    let c = this.core.clone();
                                    let sm = this.ui.dj_set_mode;
                                    let sc = this.ui.dj_transition_secs;
                                    let bm = this.ui.dj_beatmatch;
                                    this.rt.spawn(async move {
                                        c.set_dj_config(true, s_opt, sm, sc, bm).await;
                                    });
                                    cx.notify();
                                }))
                                .child(s_opt.label()),
                        );
                    }

                    let mut len_row = div().flex().items_center().justify_between().gap_1().child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .children([6.0f32, 8.0, 12.0].into_iter().enumerate().map(
                                |(li, sec)| {
                                    let sel = (dj_secs - sec).abs() < 1.5;
                                    div()
                                        .id(SharedString::from(format!("dj_len_{li}")))
                                        .px_2()
                                        .py_0p5()
                                        .rounded(px(6.))
                                        .bg(if sel {
                                            rgba(0xffcc0030).into()
                                        } else {
                                            theme::bg_chip()
                                        })
                                        .cursor_pointer()
                                        .text_xs()
                                        .text_color(if sel {
                                            theme::accent_gold()
                                        } else {
                                            theme::text_secondary()
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.ui.dj_enabled = true;
                                            this.ui.dj_transition_secs = sec;
                                            let c = this.core.clone();
                                            let st = this.ui.dj_style;
                                            let sm = this.ui.dj_set_mode;
                                            let bm = this.ui.dj_beatmatch;
                                            this.rt.spawn(async move {
                                                c.set_dj_config(true, st, sm, sec, bm).await;
                                            });
                                            cx.notify();
                                        }))
                                        .child(format!("{}с", sec as u32))
                                },
                            )),
                    );

                    len_row = len_row.child(
                        div()
                            .id("dj_bm_btn")
                            .px_2()
                            .py_0p5()
                            .rounded(px(6.))
                            .bg(if dj_bm {
                                rgba(0xffcc0028).into()
                            } else {
                                theme::bg_chip()
                            })
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if dj_bm {
                                theme::accent_gold()
                            } else {
                                theme::text_muted()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next_bm = !this.ui.dj_beatmatch;
                                this.ui.dj_enabled = true;
                                this.ui.dj_beatmatch = next_bm;
                                let c = this.core.clone();
                                let st = this.ui.dj_style;
                                let sm = this.ui.dj_set_mode;
                                let sc = this.ui.dj_transition_secs;
                                this.rt.spawn(async move {
                                    c.set_dj_config(true, st, sm, sc, next_bm).await;
                                });
                                cx.notify();
                            }))
                            .child(if dj_bm { "BPM Sync ✓" } else { "BPM Sync" }),
                    );

                    dj_card = dj_card
                        .child(mode_row)
                        .child(st_row)
                        .child(len_row)
                        .child(
                            div()
                                .id("dj_sort_btn")
                                .w_full()
                                .py_1p5()
                                .rounded(px(7.))
                                .bg(rgba(0xffffff12))
                                .hover(|s| s.bg(rgba(0xffffff20)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap_1p5()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::white())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let c = this.core.clone();
                                    this.rt.spawn(async move { c.sort_queue_for_dj_mix().await });
                                    cx.notify();
                                }))
                                .child(if self.ui.dj_sorting {
                                    "Анализирую треки..."
                                } else {
                                    "Упорядочить сет (BPM + Camelot)"
                                }),
                        );
                }

                let mut col = div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px_3()
                    .pb_4()
                    .child(dj_card)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_1()
                            .pb_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::text_secondary())
                                    .child(format!("В очереди: {}", self.ui.queue.len())),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(self.action_chip(
                                        "q_smart_add",
                                        "✦ +AI",
                                        cx.listener(|this, _, _, cx| {
                                            let c = this.core.clone();
                                            this.rt.spawn(async move {
                                                c.inject_smart_shuffle_tracks(None).await;
                                            });
                                            cx.notify();
                                        }),
                                    ))
                                    .child(self.action_chip(
                                        "q_clear",
                                        "Очистить",
                                        cx.listener(|this, _, _, cx| {
                                            this.core.clear_upcoming_queue();
                                            cx.notify();
                                        }),
                                    )),
                            ),
                    );
                // Dynamically virtualize Queue list so even 1,000+ tracks only render ~22 visible rows
                // (prevents decoding hundreds of off-screen cover textures into RAM!)
                let q_total = self.ui.queue.len();
                let q_row_h: f32 = 50.0;
                let header_est: f32 = if dj_on { 330.0 } else { 145.0 };
                let scroll_y = (-f32::from(self.right_scroll.offset().y)).max(0.0);
                let vp_h = f32::from(self.right_scroll.bounds().size.height).max(700.0);
                let list_scroll = (scroll_y - header_est).max(0.0);
                let overscan = 6usize;
                let q_start = ((list_scroll / q_row_h).floor() as usize)
                    .saturating_sub(overscan)
                    .min(q_total);
                let q_vis = ((vp_h / q_row_h).ceil() as usize) + overscan * 2 + 4;
                let q_end = (q_start + q_vis).min(q_total);
                let q_top_pad = q_start as f32 * q_row_h;
                let q_bot_pad = (q_total - q_end) as f32 * q_row_h;

                if q_top_pad > 0.5 {
                    col = col.child(div().h(px(q_top_pad)).flex_shrink_0());
                }
                for i in q_start..q_end {
                    let tr = &self.ui.queue[i];
                    let cur = i == self.ui.queue_index;
                    let is_ai = self.ui.ai_injected_ids.contains(&tr.id);
                    let dj_tag = self.ui.dj_analyses.get(&tr.id).and_then(|a| {
                        if a.bpm > 0.0 {
                            Some(format!("{:.0} {}", a.bpm, a.camelot))
                        } else {
                            None
                        }
                    });
                    col = col.child(
                        div()
                            .id(SharedString::from(format!("qrow_{i}")))
                            .h(px(q_row_h))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .px_1p5()
                            .rounded(px(6.))
                            .when(cur, |d| d.bg(theme::bg_row_active()))
                            .hover(|s| s.bg(theme::bg_row_hover()))
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    if let Some(t) = this.ui.queue.get(i).cloned() {
                                        this.context_menu = Some(TrackContextMenu {
                                            track: t,
                                            index: i,
                                            removable_playlist_kind: None,
                                            x: f32::from(ev.position.x),
                                            y: f32::from(ev.position.y),
                                        });
                                        cx.notify();
                                    }
                                }),
                            )
                            .on_click(cx.listener(move |this, _, _, _| {
                                let c = this.core.clone();
                                this.rt.spawn(async move { c.jump_to_queue_index(i).await });
                            }))
                            .child(self.cover_img(tr.cover_url(100), 38.0, 5.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(if cur {
                                                        theme::accent_gold()
                                                    } else {
                                                        theme::white()
                                                    })
                                                    .child(tr.display_title()),
                                            )
                                            .when(is_ai, |d| {
                                                d.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .px_1()
                                                        .rounded(px(4.))
                                                        .bg(rgba(0xb794f428))
                                                        .text_size(px(9.5))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(rgb(0xd6bcfa))
                                                        .child("✦ AI"),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_xs()
                                                    .text_color(theme::text_secondary())
                                                    .child(tr.artist_names()),
                                            )
                                            .when_some(dj_tag, |d, tag| {
                                                d.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .text_size(px(9.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(theme::accent_gold())
                                                        .child(tag),
                                                )
                                            }),
                                    ),
                            )
                            .when(cur && self.ui.is_playing, |d| {
                                d.child(
                                    div()
                                        .pr_1()
                                        .child(eq_bars(
                                            self.anim_clock,
                                            true,
                                            theme::accent_gold(),
                                            14.0,
                                        )),
                                )
                            })
                            .when(!cur, |d| {
                                d.child(
                                    div()
                                        .id(SharedString::from(format!("qrm_{i}")))
                                        .p_1()
                                        .rounded_full()
                                        .hover(|s| s.bg(theme::bg_chip()))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.core.remove_from_queue(i);
                                            cx.notify();
                                        }))
                                        .child(icon(Icon::Close, 12.0, theme::text_muted())),
                                )
                            }),
                    );
                }
                if q_bot_pad > 0.5 {
                    col = col.child(div().h(px(q_bot_pad)).flex_shrink_0());
                }
                col
            }
            RightTab::Lyrics => div(),
            RightTab::Eq => {
                let eq = &self.ui.settings.eq;
                let gains_norm = eq.normalized_gains();

                // 9 Studio 32-band presets
                let mut presets = div().flex().flex_wrap().gap_1p5();
                for (pi, (name, preamp, gains)) in EqSettings::presets().into_iter().enumerate() {
                    let active = eq.preset_name == name;
                    let nm = name.to_string();
                    presets = presets.child(
                        div()
                            .id(SharedString::from(format!("eqp_{pi}")))
                            .px_2p5()
                            .py_1()
                            .rounded_full()
                            .cursor_pointer()
                            .text_xs()
                            .bg(if active {
                                theme::white()
                            } else {
                                theme::bg_chip()
                            })
                            .text_color(if active {
                                theme::text_dark()
                            } else {
                                theme::white()
                            })
                            .hover(|s| {
                                if active {
                                    s.bg(theme::white())
                                } else {
                                    s.bg(theme::bg_chip_hover())
                                }
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next = EqSettings {
                                    enabled: nm != "Плоский",
                                    preamp_db: preamp,
                                    gains_db: gains.to_vec(),
                                    preset_name: nm.clone(),
                                };
                                this.core.set_eq(next.clone());
                                this.ui.settings.eq = next;
                                cx.notify();
                            }))
                            .child(name),
                    );
                }

                // Mini 32-band frequency curve visualizer right inside the side panel
                let mut curve_bars = div()
                    .h(px(46.))
                    .px_2()
                    .py_1p5()
                    .rounded(px(8.))
                    .bg(theme::bg_card())
                    .flex()
                    .items_center()
                    .gap(px(2.0));
                for &db in &gains_norm {
                    let n = ((db + 12.0) / 24.0).clamp(0.0, 1.0);
                    let (top_f, h_f, col) = if n >= 0.5 {
                        let h = (n - 0.5).max(0.05);
                        (0.5 - h, h, theme::accent_gold())
                    } else {
                        let h = (0.5 - n).max(0.05);
                        (0.5, h, rgb(0x4ea8ff).into())
                    };
                    curve_bars = curve_bars.child(
                        div()
                            .flex_1()
                            .h_full()
                            .relative()
                            .child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .right_0()
                                    .top(relative(top_f))
                                    .h(relative(h_f))
                                    .rounded_full()
                                    .bg(if eq.enabled {
                                        col
                                    } else {
                                        theme::text_muted()
                                    }),
                            ),
                    );
                }

                // Preamp control (-12 .. +6 dB)
                let preamp_norm = ((eq.preamp_db + 12.0) / 18.0).clamp(0.0, 1.0);
                let preamp_row = div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(44.))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_secondary())
                            .child("Preamp"),
                    )
                    .child(bar_slider(
                        "eq_preamp_sl",
                        preamp_norm,
                        16.0,
                        theme::white(),
                        theme::bg_chip(),
                        None,
                        cx.listener(|this, &ratio: &f32, _, cx| {
                            let mut next = this.ui.settings.eq.clone();
                            next.ensure_32();
                            next.preamp_db = ((ratio * 18.0 - 12.0) * 2.0).round() / 2.0;
                            this.core.set_eq(next.clone());
                            this.ui.settings.eq = next;
                            cx.notify();
                        }),
                    ))
                    .child(
                        div()
                            .id("eq_preamp_rst")
                            .w(px(38.))
                            .text_xs()
                            .cursor_pointer()
                            .text_color(if eq.preamp_db.abs() > 0.1 {
                                theme::white()
                            } else {
                                theme::text_muted()
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                let mut next = this.ui.settings.eq.clone();
                                next.preamp_db = 0.0;
                                this.core.set_eq(next.clone());
                                this.ui.settings.eq = next;
                                cx.notify();
                            }))
                            .child(format!("{:+.1}", eq.preamp_db)),
                    );

                // All 32 ISO 1/3-octave bands (16 Hz .. 20 kHz)
                let mut bands = div().flex().flex_col().gap_1p5();
                for i in 0..EQ_BANDS_HZ.len() {
                    let label = EQ_BAND_LABELS[i];
                    let db = gains_norm[i];
                    let norm = ((db + 12.0) / 24.0).clamp(0.0, 1.0);
                    bands = bands.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(36.))
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child(label),
                            )
                            .child(bar_slider(
                                SharedString::from(format!("eq_b_{i}")),
                                norm,
                                16.0,
                                if db < -0.05 {
                                    rgb(0x4ea8ff).into()
                                } else {
                                    theme::accent_gold()
                                },
                                theme::bg_chip(),
                                None,
                                cx.listener(move |this, &ratio: &f32, _, cx| {
                                    let mut next = this.ui.settings.eq.clone();
                                    let v = ((ratio * 24.0 - 12.0) * 2.0).round() / 2.0;
                                    next.set_gain(i, v);
                                    next.enabled = true;
                                    next.preset_name = "Свой".into();
                                    this.core.set_eq(next.clone());
                                    this.ui.settings.eq = next;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .id(SharedString::from(format!("eq_rst_{i}")))
                                    .w(px(36.))
                                    .text_xs()
                                    .cursor_pointer()
                                    .text_color(if db > 0.1 {
                                        theme::accent_gold()
                                    } else if db < -0.1 {
                                        rgb(0x4ea8ff).into()
                                    } else {
                                        theme::text_muted()
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let mut next = this.ui.settings.eq.clone();
                                        next.set_gain(i, 0.0);
                                        next.preset_name = "Свой".into();
                                        this.core.set_eq(next.clone());
                                        this.ui.settings.eq = next;
                                        cx.notify();
                                    }))
                                    .child(format!("{:+.1}", db)),
                            ),
                    );
                }

                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .px_4()
                    .pb_6()
                    .child(
                        div()
                            .id("eq_toggle_row")
                            .flex()
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let mut next = this.ui.settings.eq.clone();
                                next.ensure_32();
                                next.enabled = !next.enabled;
                                this.core.set_eq(next.clone());
                                this.ui.settings.eq = next;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .child("32-полосный EQ"),
                            )
                            .child(macos_toggle(eq.enabled)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(self.action_chip(
                                "eq_open_studio",
                                "Консоль 32 полос ↗",
                                cx.listener(|this, _, _, cx| {
                                    this.navigate(Page::Eq, cx);
                                }),
                            ))
                            .child(self.action_chip(
                                "eq_reset_all",
                                "Сброс в 0",
                                cx.listener(|this, _, _, cx| {
                                    let mut next = EqSettings::flat();
                                    next.enabled = this.ui.settings.eq.enabled;
                                    this.core.set_eq(next.clone());
                                    this.ui.settings.eq = next;
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(curve_bars)
                    .child(preamp_row)
                    .child(presets)
                    .child(bands)
            }
        };

        let slide = theme::smoothstep(self.right_width_anim);
        let tab_fade = 0.45 + 0.55 * theme::smoothstep(self.right_tab_anim);
        let (_, _, width) = self.effective_pane_widths();

        let body: gpui::AnyElement = if self.right_tab == RightTab::Lyrics {
            self.render_lyrics_scroll(
                "right_lyrics_scroll",
                &self.lyrics_scroll,
                false,
                false,
                cx,
            )
            .into_any_element()
        } else {
            div()
                .id("right_panel_scroll")
                .track_scroll(&self.right_scroll)
                .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                    if this.right_scroll.on_wheel(ev) {
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .flex_1()
                .overflow_y_scroll()
                .child(div().opacity(tab_fade).child(content))
                .into_any_element()
        };

        div()
            .w(px(width))
            .flex_shrink_0()
            .h_full()
            .rounded(px(10.))
            .bg(theme::bg_island())
            .opacity(slide)
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(header)
            .child(body)
    }

    /// Full Karaoke synchronized lyrics scroller:
    /// - Direct children indexed by `ScrollHandle::bounds_for_item(i + 1)` for smooth spring auto-scroll
    /// - Real-time 60 FPS word-by-word Karaoke sweep on the active line + hairline progress underline
    /// - Animated pulsing 3-dot instrumental indicator (`• • •`) during intros and long pauses
    /// - Apple Music depth-of-field opacity falloff + click any line to seek immediately
    fn render_lyrics_scroll(
        &self,
        id: &'static str,
        scroll_handle: &ScrollHandle,
        large: bool,
        centered: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_fs_lyrics = id != "right_lyrics_scroll";
        let mut scroller = div()
            .id(id)
            .track_scroll(scroll_handle)
            .when(!is_fs_lyrics, |d| d.opacity(0.45 + 0.55 * theme::smoothstep(self.right_tab_anim)))
            .flex_1()
            .h_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(if large { 14.0 } else { 8.0 }))
            .px(px(if centered { 36.0 } else if large { 24.0 } else { 14.0 }))
            .on_scroll(cx.listener(move |this, ev: &gpui::ScrollEvent, _, cx| {
                // Pause auto-scroll briefly and glide smoothly with mouse wheel!
                this.lyrics_user_cooldown = 3.5;
                let handled = if is_fs_lyrics {
                    this.fs_lyrics_scroll.on_wheel(ev)
                } else {
                    this.lyrics_scroll.on_wheel(ev)
                };
                if handled {
                    cx.stop_propagation();
                    cx.notify();
                }
            }));

        if let Some(ref err) = self.lyrics_error {
            return scroller.child(
                div()
                    .py_10()
                    .flex()
                    .flex_col()
                    .when(centered, |d| d.items_center())
                    .gap_2()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_muted())
                            .child(err.clone()),
                    ),
            );
        }

        let Some(ref lyr) = self.lyrics else {
            return scroller.child(
                div()
                    .py_10()
                    .flex()
                    .items_center()
                    .when(centered, |d| d.justify_center())
                    .gap_3()
                    .child(karaoke_dots(self.anim_clock, 0.5, large))
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme::text_muted())
                            .child("Загружаю текст песни..."),
                    ),
            );
        };

        let pos = self.live_pos_secs;
        let focus = crate::karaoke::Focus::at(lyr, pos);

        // Child 0: top breathing room + live instrumental intro dots before first line
        let first_ts = lyr.lines.iter().find(|l| !l.text.is_empty()).map(|l| l.time_secs);
        let in_intro = lyr.synced && first_ts.map(|t| t > 1.2 && pos + 0.12 < t).unwrap_or(false);
        let intro_prog = first_ts
            .map(|t| (pos / t.max(0.5)).clamp(0.0, 1.0) as f32)
            .unwrap_or(0.0);
        scroller = scroller.child(
            div()
                .h(px(if large { 84.0 } else { 48.0 }))
                .flex_shrink_0()
                .items_center()
                .flex()
                .when(centered, |d| d.justify_center())
                .when(in_intro, |d| {
                    d.child(karaoke_dots(self.anim_clock, intro_prog, large))
                }),
        );

        // Keep measured heights for distant lines, so scrolling and seeking retain
        // accurate offsets without shaping every word of the song on every frame.
        let (width, transition) = if is_fs_lyrics {
            (self.viewport_w, self.fs_anim)
        } else {
            (self.effective_pane_widths().2, self.right_width_anim)
        };
        let measured = self.lyrics_layouts[is_fs_lyrics as usize]
            .unchanged(width, self.ui_scale, centered, transition)
            && scroll_handle.children_count() == lyr.lines.len() + 2;
        let near = scroll_handle.top_item().saturating_sub(6)..=scroll_handle.bottom_item() + 6;

        // Children 1..=N: lyric lines (index `i` is child `i + 1`)
        for (i, line) in lyr.lines.iter().enumerate() {
            if measured && !near.contains(&(i + 1))
                && let Some(bounds) = scroll_handle.bounds_for_item(i + 1)
            {
                scroller = scroller.child(div().h(bounds.size.height).flex_shrink_0());
                continue;
            }
            let strength = focus.strength(i);
            let ts = line.time_secs;
            let synced = lyr.synced;

            // Compute next timestamp for real-time vocal pacing & instrumental gap detection
            let next_ts = lyr.lines.get(i + 1).map(|l| l.time_secs);

            if line.text.is_empty() {
                // Empty line in LRC marks an instrumental interlude
                let show_dots = strength > 0.0 && synced;
                let gap_prog = if let Some(nt) = next_ts {
                    ((pos - ts) / (nt - ts).max(0.5)).clamp(0.0, 1.0) as f32
                } else {
                    0.5
                };
                scroller = scroller.child(
                    div()
                        .h(px(if large { 34.0 } else { 28.0 }))
                        .flex_shrink_0()
                        .opacity(strength)
                        .flex()
                        .items_center()
                        .when(centered, |d| d.justify_center())
                        .when(show_dots, |d| {
                            d.child(karaoke_dots(self.anim_clock, gap_prog, large))
                        }),
                );
                continue;
            }

            let size = self.s(if centered { 30.0 } else if large { 23.0 } else { 15.0 });
            let duration = next_ts.map_or(4.5, |end| (end - ts).max(0.1));
            let vocal = if strength > 0.0 {
                let estimate = (line.text.chars().count() as f64 * 0.082).clamp(1.4, 7.2);
                duration.min(estimate.max(duration * 0.70))
            } else {
                duration
            };
            let progress = ((pos - ts) / vocal).clamp(0.0, 1.0) as f32;
            let pause = duration - vocal;
            let gap = pause > 2.4 && pos > ts + vocal;
            let idle = theme::with_alpha(theme::white(), focus.opacity(i));
            let text = crate::karaoke::line_text(&line.text, progress, idle, strength);
            let inset = if centered { 20.0 } else { 14.0 };

            // All rows retain the same metrics through the handoff, even for wrapped lines.
            let row = div()
                .id(SharedString::from(format!("{id}_lyr_{i}")))
                .relative()
                .flex_shrink_0()
                .px(px(inset))
                .py(px(if large { 12.0 } else { 9.0 }))
                .rounded(px(12.))
                .bg(theme::with_alpha(theme::white(), 0.065 * strength))
                .border_l(px(if centered { 0.0 } else { 3.0 }))
                .border_color(theme::with_alpha(theme::accent_gold(), strength))
                .text_size(px(size))
                .font_weight(FontWeight::BOLD)
                .text_color(idle)
                .when(centered, |d| d.text_center())
                .when(synced, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(rgba(0xffffff16)).text_color(theme::white()))
                        .active(|s| s.opacity(0.8))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.live_pos_secs = ts;
                            this.lyrics_user_cooldown = 0.0;
                            let c = this.core.clone();
                            this.rt.spawn(async move { c.seek_secs(ts).await });
                            cx.notify();
                        }))
                })
                .child(text)
                .when(strength > 0.0, |d| {
                    let bar = div()
                        .absolute()
                        .bottom(px(3.0))
                        .left(px(inset))
                        .right(px(inset))
                        .h(px(2.5))
                        .rounded_full()
                        .opacity(strength)
                        .bg(rgba(0xffffff1a))
                        .child(div().h_full().w(relative(progress)).rounded_full()
                            .bg(linear_gradient(
                                90.0,
                                linear_color_stop(theme::accent_gold(), 0.0),
                                linear_color_stop(theme::white(), 1.0),
                            )));
                    d.child(bar)
                })
                .when(duration > 8.0, |d| {
                    // Reserve space for instrumental dots before they become visible.
                    d.child(div().h(px(32.)).flex().items_center()
                        .when(centered, |d| d.justify_center())
                        .when(gap && strength > 0., |d| {
                            let elapsed = (pos - ts - vocal) as f32;
                            d.opacity(strength * theme::smoothstep(elapsed / 0.24))
                                .child(karaoke_dots(self.anim_clock, elapsed / pause as f32, large))
                        }))
                });
            scroller = scroller.child(row);
        }

        // Songwriters credit + generous bottom breathing space so final lines center cleanly
        let writers_text = if lyr.writers.is_empty() {
            None
        } else {
            Some(format!("Авторы: {}", lyr.writers.join(", ")))
        };
        scroller = scroller.child(
            div()
                .pt_6()
                .pb(px(if large { 240.0 } else { 140.0 }))
                .px_3()
                .flex()
                .when(centered, |d| d.justify_center())
                .when_some(writers_text, |d, w| {
                    d.child(div().text_xs().text_color(theme::text_muted()).child(w))
                }),
        );

        scroller
    }

    // ─────────────────────────── Bottom Player Bar (Spotify Pure Black) ───────────────────────────

    fn render_player_bar(
        &self,
        id_prefix: &'static str,
        translucent: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cur = self.ui.current_track.as_ref();
        let eid = |name: &str| SharedString::from(format!("{id_prefix}_{name}"));
        let compact = self.viewport_w < 960.0;
        let left_w = (self.viewport_w * 0.25).clamp(160.0, self.s(300.0));

        let dj_next = if self.ui.dj_mixing {
            self.ui
                .dj_next_track
                .as_ref()
                .or_else(|| self.ui.queue.get(self.ui.queue_index + 1))
        } else {
            None
        };
        let swap_ease = theme::smoothstep(self.track_swap_anim);
        let swap_opacity = 0.42 + 0.58 * swap_ease;

        let left = if let (Some(tr_a), Some(tr_b)) = (cur, dj_next) {
            // ── Smooth Zero-Jitter Live AI DJ Morph: [Трек A] ››› [Трек B] ──
            // Strictly FIXED geometry (covers 36px, fixed height 54px, fixed width) — ZERO pixel jumping!
            // Only pure GPU-composited opacity, color glow, and relative progress fill animate.
            let p = self.dj_mix_visual_prog.clamp(0.0, 1.0);
            let pe = theme::ease_in_out_cubic(p);
            let op_a = (1.0 - 0.55 * pe).clamp(0.42, 1.0);
            let op_b = (0.45 + 0.55 * pe).clamp(0.45, 1.0);
            let cover_sz = if compact { 32.0 } else { 36.0 };
            // Smooth continuous sinusoidal pulse across 3 chevrons (no wrap-around snap!)
            let wave = self.anim_clock * 3.8;
            let chev_op = |idx: f32| -> f32 {
                let v = 0.5 + 0.5 * (wave - idx * 1.15).cos();
                0.28 + 0.72 * v
            };
            let accent = theme::accent_gold();
            let accent2 = theme::accent_secondary();

            div()
                .w(px(left_w))
                .h(self.spx(54.))
                .flex_shrink_0()
                .min_w_0()
                .px_2()
                .rounded(px(10.))
                .bg(linear_gradient(
                    90.0,
                    linear_color_stop(theme::with_alpha(accent, 0.11), 0.0),
                    linear_color_stop(theme::with_alpha(accent2, 0.14), 1.0),
                ))
                .border_1()
                .border_color(theme::with_alpha(accent, 0.35))
                .flex()
                .items_center()
                .gap_2()
                // Outgoing Track A (cover_img handles ui_scale cleanly — zero overlap!)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .opacity(op_a)
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_shrink_0()
                                .child(self.cover_img(tr_a.cover_url(100), cover_sz, 5.0)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::white())
                                        .child(tr_a.display_title()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(10.0))
                                        .text_color(theme::text_secondary())
                                        .child(tr_a.artist_names()),
                                ),
                        ),
                )
                // Smooth glowing ››› connector + fixed-width progress capsule
                .child(
                    div()
                        .w(px(30.))
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_0p5()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(1.))
                                .text_xs()
                                .font_weight(FontWeight::EXTRA_BOLD)
                                .child(
                                    div()
                                        .text_color(accent)
                                        .opacity(chev_op(0.0))
                                        .child("›"),
                                )
                                .child(
                                    div()
                                        .text_color(theme::lerp_hsla(accent, accent2, 0.5))
                                        .opacity(chev_op(1.0))
                                        .child("›"),
                                )
                                .child(
                                    div()
                                        .text_color(accent2)
                                        .opacity(chev_op(2.0))
                                        .child("›"),
                                ),
                        )
                        .child(
                            div()
                                .w(px(26.))
                                .h(px(3.))
                                .rounded_full()
                                .bg(rgba(0xffffff22))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(p.clamp(0.04, 1.0)))
                                        .rounded_full()
                                        .bg(linear_gradient(
                                            90.0,
                                            linear_color_stop(accent, 0.0),
                                            linear_color_stop(accent2, 1.0),
                                        )),
                                ),
                        ),
                )
                // Incoming Track B (border wraps scaled cover_img cleanly — zero overlap!)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .opacity(op_b)
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_shrink_0()
                                .p(px(1.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(theme::with_alpha(accent, 0.70))
                                .child(self.cover_img(tr_b.cover_url(100), cover_sz, 5.0)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(accent)
                                        .child(tr_b.display_title()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(10.0))
                                        .text_color(theme::white())
                                        .child(tr_b.artist_names()),
                                ),
                        ),
                )
        } else if let Some(tr) = cur {
            let liked = self.ui.liked_ids.contains(&tr.id);
            let tr_like = tr.clone();
            let tr_dis = tr.clone();
            let first_art = tr.artists.first().map(|a| a.id.clone()).filter(|s| !s.is_empty());
            let first_alb = tr.albums.first().map(|a| a.id.clone()).filter(|s| !s.is_empty());

            div()
                .w(px(left_w))
                .h(self.spx(54.))
                .flex_shrink_0()
                .min_w_0()
                .opacity(swap_opacity)
                .flex()
                .items_center()
                .gap_2p5()
                .child(
                    div()
                        .id(eid("pb_cover_fs"))
                        .flex_shrink_0()
                        .cursor_pointer()
                        .hover(|s| s.opacity(0.88))
                        .active(|s| s.opacity(0.75))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.fullscreen = !this.fullscreen;
                            if this.fullscreen {
                                this.ensure_lyrics_for_current();
                            }
                            cx.notify();
                        }))
                        .child(self.cover_img(
                            tr.cover_url(200),
                            if compact { 44.0 } else { 54.0 },
                            6.0,
                        )),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .id(eid("pb_title"))
                                .truncate()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::white())
                                .when_some(first_alb, |d, aid| {
                                    d.cursor_pointer()
                                        .hover(|s| s.underline())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.fullscreen = false;
                                            this.navigate(Page::Album(aid.clone()), cx);
                                        }))
                                })
                                .child(tr.display_title()),
                        )
                        .child(
                            div()
                                .id(eid("pb_artist"))
                                .truncate()
                                .text_xs()
                                .text_color(theme::text_secondary())
                                .when_some(first_art, |d, aid| {
                                    d.cursor_pointer()
                                        .hover(|s| s.text_color(theme::white()).underline())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.fullscreen = false;
                                            this.navigate(Page::Artist(aid.clone()), cx);
                                        }))
                                })
                                .child(tr.artist_names()),
                        ),
                )
                .child(
                    div()
                        .id(eid("pb_like"))
                        .flex_shrink_0()
                        .p_1p5()
                        .rounded_full()
                        .hover(|s| s.bg(theme::bg_row_hover()))
                        .active(|s| s.opacity(0.7))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, _| {
                            let c = this.core.clone();
                            let t = tr_like.clone();
                            this.rt.spawn(async move { c.toggle_like_track(t).await });
                        }))
                        .child(icon(
                            if liked {
                                Icon::HeartFilled
                            } else {
                                Icon::HeartOutline
                            },
                            16.0,
                            if liked {
                                theme::heart_red()
                            } else {
                                theme::text_secondary()
                            },
                        )),
                )
                .when(!compact, |d| {
                    d.child(
                        div()
                            .id(eid("pb_dislike"))
                            .flex_shrink_0()
                            .p_1p5()
                            .rounded_full()
                            .hover(|s| s.bg(theme::bg_row_hover()))
                            .active(|s| s.opacity(0.7))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, _| {
                                let c = this.core.clone();
                                let t = tr_dis.clone();
                                this.rt.spawn(async move { c.dislike_track(t).await });
                            }))
                            .child(icon(Icon::Dislike, 15.0, theme::text_muted())),
                    )
                })
        } else {
            div()
                .w(px(left_w))
                .flex_shrink_0()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2p5()
                .child(self.cover_img(None, if compact { 44.0 } else { 54.0 }, 6.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .truncate()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_secondary())
                                .child("Ничего не играет"),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_xs()
                                .text_color(theme::text_muted())
                                .child("Нажми Play для Моей волны"),
                        ),
                )
        };

        let repeat_ic = match self.ui.repeat {
            RepeatMode::Track => Icon::RepeatOne,
            _ => Icon::Repeat,
        };
        let dur = self.ui.duration_secs.max(0.001);
        let prog = (self.live_pos_secs / dur) as f32;
        let has_track = cur.is_some();

        let center = div()
            .flex_1()
            .max_w(px(620.))
            .flex()
            .flex_col()
            .items_center()
            .gap_1p5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(
                        div()
                            .id(eid("pb_shuf"))
                            .relative()
                            .p_1p5()
                            .rounded_full()
                            .when(self.ui.smart_shuffle, |d| d.bg(rgba(0xb794f422)))
                            .hover(|s| s.bg(theme::bg_row_hover()))
                            .active(|s| s.opacity(0.7))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_0p5()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let c = this.core.clone();
                                this.rt.spawn(async move { c.cycle_shuffle_mode(None).await });
                                cx.notify();
                            }))
                            .child(icon(
                                Icon::Shuffle,
                                16.0,
                                if self.ui.smart_shuffle {
                                    rgb(0xd6bcfa).into()
                                } else if self.ui.shuffle {
                                    theme::accent_gold()
                                } else {
                                    theme::text_secondary()
                                },
                            ))
                            .when(self.ui.smart_shuffle, |d| {
                                d.child(icon(Icon::StarFilled, 9.0, rgb(0xd6bcfa).into()))
                            }),
                    )
                    .child(
                        div()
                            .id(eid("pb_prev"))
                            .p_1p5()
                            .rounded_full()
                            .hover(|s| s.bg(theme::bg_row_hover()))
                            .active(|s| s.opacity(0.7))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, _| {
                                let c = this.core.clone();
                                this.rt.spawn(async move { c.prev_track().await });
                            }))
                            .child(icon(Icon::Prev, 18.0, theme::white())),
                    )
                    .child(
                        div()
                            .id(eid("pb_play"))
                            .size(px(36.))
                            .rounded_full()
                            .bg(theme::white())
                            .hover(|s| s.bg(rgb(0xe8e8e8)))
                            .active(|s| s.opacity(0.78))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if has_track {
                                    this.core.toggle_play_pause();
                                    cx.notify();
                                } else {
                                    this.start_default_wave(cx);
                                }
                            }))
                            .child(icon(
                                if self.ui.is_playing {
                                    Icon::Pause
                                } else {
                                    Icon::Play
                                },
                                16.0,
                                theme::text_dark(),
                            )),
                    )
                    .child(
                        div()
                            .id(eid("pb_next"))
                            .p_1p5()
                            .rounded_full()
                            .hover(|s| s.bg(theme::bg_row_hover()))
                            .active(|s| s.opacity(0.7))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, _| {
                                let c = this.core.clone();
                                this.rt.spawn(async move { c.next_track().await });
                            }))
                            .child(icon(Icon::Next, 18.0, theme::white())),
                    )
                    .child(
                        div()
                            .id(eid("pb_rep"))
                            .p_1p5()
                            .rounded_full()
                            .hover(|s| s.bg(theme::bg_row_hover()))
                            .active(|s| s.opacity(0.7))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let next = this.ui.repeat.cycle();
                                this.core.set_repeat(next);
                                this.ui.repeat = next;
                                cx.notify();
                            }))
                            .child(icon(
                                repeat_ic,
                                16.0,
                                if self.ui.repeat != RepeatMode::None {
                                    theme::accent_gold()
                                } else {
                                    theme::text_secondary()
                                },
                            )),
                    ),
            )
            .child(if self.ui.dj_mixing {
                let p = self.dj_mix_visual_prog.clamp(0.0, 1.0);
                let pct = (p * 100.0).round() as u32;
                let mix_caption = match (cur, dj_next) {
                    (Some(a), Some(b)) => format!("{}  →  {}", a.display_title(), b.display_title()),
                    _ => self.ui.dj_active_fx.clone(),
                };
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .child(
                        div()
                            .flex_shrink_0()
                            .px_1p5()
                            .py(px(1.))
                            .rounded_full()
                            .bg(rgba(0xffcc0028))
                            .text_size(px(10.0))
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(theme::accent_gold())
                            .whitespace_nowrap()
                            .child("⚡ AI DJ"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(
                                div()
                                    .w_full()
                                    .h(px(6.))
                                    .rounded_full()
                                    .bg(rgba(0xffffff1e))
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(relative(p.clamp(0.02, 1.0)))
                                            .rounded_full()
                                            .bg(linear_gradient(
                                                90.0,
                                                linear_color_stop(theme::accent_gold(), 0.0),
                                                linear_color_stop(theme::accent_secondary(), 1.0),
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text_secondary())
                                    .child(mix_caption),
                            ),
                    )
                    .child(
                        div()
                            .w(self.spx(38.))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::accent_gold())
                            .child(format!("{pct}%")),
                    )
            } else {
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .child(
                        div()
                            .w(self.spx(38.))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child(format_mmss(self.live_pos_secs)),
                    )
                    .child(bar_slider(
                        eid("seek_bar"),
                        prog,
                        16.0,
                        theme::white(),
                        rgba(0xffffff28).into(),
                        None,
                        cx.listener(move |this, &ratio: &f32, _, cx| {
                            let target = ratio as f64 * this.ui.duration_secs;
                            this.ui.position_secs = target;
                            this.live_pos_secs = target;
                            this.lyrics_user_cooldown = 0.0;
                            let c = this.core.clone();
                            this.rt.spawn(async move { c.seek_secs(target).await });
                            cx.notify();
                        }),
                    ))
                    .child(
                        div()
                            .w(self.spx(38.))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child(format_mmss(self.ui.duration_secs)),
                    )
            });

        let vol_val = if self.ui.muted { 0.0 } else { self.ui.volume };
        let vol_pct = (vol_val * 100.0).round() as u32;
        let vol_ic = if self.ui.muted || vol_pct == 0 {
            Icon::VolMute
        } else if vol_pct < 40 {
            Icon::VolLow
        } else {
            Icon::VolHigh
        };

        let toggle_rt = |tab: RightTab, this: &mut Self, cx: &mut Context<Self>| {
            if this.right_tab != tab && !(this.fullscreen && tab == RightTab::Lyrics) {
                this.right_tab_anim = 0.0;
                this.right_scroll.reset();
            }
            if this.fullscreen {
                if tab == RightTab::Lyrics {
                    this.karaoke_focus = !this.karaoke_focus;
                    this.lyrics_user_cooldown = 0.0;
                } else {
                    this.fullscreen = false;
                    this.right_open = true;
                    this.right_tab = tab;
                }
            } else if this.right_open && this.right_tab == tab {
                this.right_open = false;
            } else {
                this.right_open = true;
                this.right_tab = tab;
                if tab == RightTab::Lyrics {
                    this.ensure_lyrics_for_current();
                }
            }
            cx.notify();
        };

        let right = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(if compact { 4.0 } else { 8.0 }))
            .when(self.ui.is_playing && !compact, |d| {
                d.child(
                    div()
                        .pr_0p5()
                        .child(eq_bars(self.anim_clock, true, theme::accent_gold(), 13.0)),
                )
            })
            .when(!compact, |d| {
                let dj_on = self.ui.dj_enabled;
                let dj_mixing = self.ui.dj_mixing;
                let dj_label = if dj_mixing {
                    let fx = if self.ui.dj_active_fx.is_empty() {
                        "MIX"
                    } else {
                        self.ui.dj_active_fx.as_str()
                    };
                    format!("⚡ {fx} {}%", (self.ui.dj_mix_progress * 100.0).round() as u32)
                } else if dj_on {
                    if let Some(a) = self
                        .ui
                        .current_track
                        .as_ref()
                        .and_then(|t| self.ui.dj_analyses.get(&t.id))
                        .filter(|a| a.bpm > 0.0)
                    {
                        format!("DJ {:.0} {}", a.bpm, a.camelot)
                    } else {
                        "DJ".to_string()
                    }
                } else {
                    "DJ".to_string()
                };
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .id(eid("pb_dj_btn"))
                                .px_2()
                                .py_0p5()
                                .rounded(px(5.))
                                .bg(if dj_mixing {
                                    theme::accent_gold()
                                } else if dj_on {
                                    rgba(0xffcc0028).into()
                                } else {
                                    theme::bg_chip()
                                })
                                .hover(|s| s.bg(theme::bg_chip_hover()))
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(if dj_mixing {
                                    theme::text_dark()
                                } else if dj_on {
                                    theme::accent_gold()
                                } else {
                                    theme::text_muted()
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let next = !this.ui.dj_enabled;
                                    this.ui.dj_enabled = next;
                                    let c = this.core.clone();
                                    let st = this.ui.dj_style;
                                    let sm = this.ui.dj_set_mode;
                                    let sc = this.ui.dj_transition_secs;
                                    let bm = this.ui.dj_beatmatch;
                                    if next {
                                        this.right_open = true;
                                        this.right_tab = RightTab::Queue;
                                    }
                                    this.rt.spawn(async move {
                                        c.set_dj_config(next, st, sm, sc, bm).await;
                                    });
                                    this.show_toast(if next {
                                        format!(
                                            "Club AI DJ включён ({} • {})",
                                            sm.label(),
                                            st.label()
                                        )
                                    } else {
                                        "Club AI DJ выключен".to_string()
                                    });
                                    cx.notify();
                                }))
                                .child(dj_label),
                        )
                        .when(dj_on && !dj_mixing, |row| {
                            row.child(
                                div()
                                    .id(eid("pb_dj_now"))
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(5.))
                                    .bg(rgba(0xffcc0026))
                                    .hover(|s| s.bg(theme::accent_gold()))
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::EXTRA_BOLD)
                                    .text_color(theme::accent_gold())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let c = this.core.clone();
                                        this.rt.spawn(async move { c.trigger_dj_mix_now().await });
                                        cx.notify();
                                    }))
                                    .child("⚡"),
                            )
                        }),
                )
            })
            .when(!self.ui.quality_badge.is_empty() && !compact, |d| {
                d.child(
                    div()
                        .px_2()
                        .py_0p5()
                        .rounded(px(4.))
                        .bg(theme::bg_chip())
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::accent_gold())
                        .child(self.ui.quality_badge.clone()),
                )
            })
            .child(
                div()
                    .id(eid("pb_lyr"))
                    .p_1p5()
                    .rounded_full()
                    .hover(|s| s.bg(theme::bg_row_hover()))
                    .active(|s| s.opacity(0.7))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| toggle_rt(RightTab::Lyrics, this, cx)))
                    .child(icon(
                        Icon::Lyrics,
                        16.0,
                        if (self.fullscreen && self.karaoke_focus)
                            || (!self.fullscreen && self.right_open && self.right_tab == RightTab::Lyrics)
                        {
                            theme::accent_gold()
                        } else {
                            theme::text_secondary()
                        },
                    )),
            )
            .child(
                div()
                    .id(eid("pb_q"))
                    .p_1p5()
                    .rounded_full()
                    .hover(|s| s.bg(theme::bg_row_hover()))
                    .active(|s| s.opacity(0.7))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| toggle_rt(RightTab::Queue, this, cx)))
                    .child(icon(
                        Icon::Queue,
                        16.0,
                        if !self.fullscreen && self.right_open && self.right_tab == RightTab::Queue {
                            theme::accent_gold()
                        } else {
                            theme::text_secondary()
                        },
                    )),
            )
            .child(
                div()
                    .id(eid("pb_eq"))
                    .p_1p5()
                    .rounded_full()
                    .hover(|s| s.bg(theme::bg_row_hover()))
                    .active(|s| s.opacity(0.7))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| toggle_rt(RightTab::Eq, this, cx)))
                    .child(icon(
                        Icon::Eq,
                        16.0,
                        if (!self.fullscreen && self.right_open && self.right_tab == RightTab::Eq)
                            || self.ui.settings.eq.enabled
                        {
                            theme::accent_gold()
                        } else {
                            theme::text_secondary()
                        },
                    )),
            )
            .child(
                div()
                    .id(eid("pb_fs"))
                    .p_1p5()
                    .rounded_full()
                    .hover(|s| s.bg(theme::bg_row_hover()))
                    .active(|s| s.opacity(0.7))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.fullscreen = !this.fullscreen;
                        if this.fullscreen {
                            this.ensure_lyrics_for_current();
                        }
                        cx.notify();
                    }))
                    .child(icon(
                        Icon::Fullscreen,
                        15.0,
                        if self.fullscreen {
                            theme::accent_gold()
                        } else {
                            theme::text_secondary()
                        },
                    )),
            )
            .child(
                div()
                    .id(eid("pb_mute"))
                    .p_1p5()
                    .rounded_full()
                    .hover(|s| s.bg(theme::bg_row_hover()))
                    .active(|s| s.opacity(0.7))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.core.toggle_mute();
                        cx.notify();
                    }))
                    .child(icon(vol_ic, 16.0, theme::white())),
            )
            .child(
                div()
                    .id(eid("vol_wheel_wrap"))
                    .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                        let dy = match ev.delta {
                            gpui::ScrollDelta::Lines(d) => d.y,
                            gpui::ScrollDelta::Pixels(p) => f32::from(p.y) / 36.0,
                        };
                        if dy.abs() > 0.01 {
                            cx.stop_propagation();
                            let step = if this.ui.volume <= 0.12 { 0.01 } else { 0.03 };
                            let next = (this.ui.volume + dy.signum() * step).clamp(0.0, 1.0);
                            this.core.set_volume(next);
                            this.ui.volume = next;
                            this.ui.muted = false;
                            cx.notify();
                        }
                    }))
                    .child(bar_slider(
                        eid("vol_bar"),
                        self.vol_visual.clamp(0.0, 1.0),
                        16.0,
                        theme::white(),
                        rgba(0xffffff28).into(),
                        Some(if compact { self.s(64.0) } else { self.s(88.0) }),
                        cx.listener(|this, &ratio: &f32, _, cx| {
                            this.core.set_volume(ratio);
                            this.ui.volume = ratio;
                            this.vol_visual = ratio;
                            cx.notify();
                        }),
                    )),
            )
            .when(!compact, |d| {
                d.child(
                    div()
                        .w(self.spx(40.))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .flex()
                        .justify_end()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child(format!("{vol_pct}%")),
                )
            });

        div()
            .h(self.spx(76.))
            .w_full()
            .flex_shrink_0()
            .px_4()
            .bg(if translucent {
                rgba(0x0000005c).into()
            } else {
                theme::bg_outer()
            })
            .when(translucent, |d| d.border_t_1().border_color(rgba(0xffffff10)))
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .child(left)
            .child(center)
            .child(right)
    }

    // ─────────────────────────── Auth & Overlays ───────────────────────────

    fn render_auth(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(theme::bg_outer())
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(440.))
                    .p_8()
                    .rounded(px(14.))
                    .bg(theme::bg_island())
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::white())
                            .child("Яндекс Музыка"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme::text_secondary())
                            .child("Войди через Яндекс OAuth или вставь токен y0_..."),
                    )
                    .child(
                        div()
                            .id("auth_open_br")
                            .h(px(42.))
                            .rounded_full()
                            .bg(theme::accent_gold())
                            .hover(|s| s.bg(theme::accent_gold_hover()))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text_dark())
                            .on_click(cx.listener(|this, _, _, cx| {
                                let _ = open::that(oauth_authorize_url());
                                this.show_toast("Открыл Яндекс OAuth в браузере");
                                cx.notify();
                            }))
                            .child("Войти через Яндекс в браузере"),
                    )
                    .child(self.render_input_box(
                        "auth_tok_in",
                        ActiveField::AuthToken,
                        &self.token_input,
                        "Вставь URL после входа или токен (Ctrl+V, Enter)...",
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(self.action_chip(
                                "auth_submit",
                                if self.auth_busy { "Вход..." } else { "Войти" },
                                cx.listener(|this, _, _, cx| this.submit_token(cx)),
                            ))
                            .child(self.action_chip(
                                "auth_auto",
                                "Автоимпорт с ПК",
                                cx.listener(|this, _, _, cx| {
                                    if let Some(tok) = auto_discover_token() {
                                        this.token_input = tok;
                                        this.submit_token(cx);
                                    } else {
                                        this.auth_error = Some("Токен на ПК не найден".into());
                                        cx.notify();
                                    }
                                }),
                            )),
                    )
                    .when_some(self.auth_error.clone(), |d, e| {
                        d.child(div().text_xs().text_color(theme::danger_red()).child(e))
                    }),
            )
    }

    fn render_fullscreen(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ease = theme::smoothstep(self.fs_anim);
        let inset_pad = (1.0 - ease) * 16.0;

        // Living breathing ambient backdrop derived from track artwork
        let top_col = theme::breathe_color(self.cur_fs_ambient, self.anim_clock * 0.55, 0.14);
        let mid_col = theme::lerp_hsla(top_col, rgb(0x0b0b0e).into(), 0.52);
        let angle = 175.0 + (self.anim_clock * 0.35).sin() * 14.0;

        // Animated Apple Music-style cover size (grows smoothly on Play, settles down on Pause)
        let cover_scale = theme::smoothstep(self.cover_play_scale);
        let cover_px = 296.0 + 56.0 * cover_scale;

        let mode_pill = |id: &'static str, label: &'static str, karaoke: bool, cx: &mut Context<Self>| {
            let active = self.karaoke_focus == karaoke;
            div()
                .id(id)
                .px_3p5()
                .py_1p5()
                .rounded_full()
                .cursor_pointer()
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .bg(if active {
                    theme::white()
                } else {
                    rgba(0xffffff00).into()
                })
                .text_color(if active {
                    theme::text_dark()
                } else {
                    theme::text_secondary()
                })
                .hover(|s| {
                    if active {
                        s.bg(theme::white())
                    } else {
                        s.bg(rgba(0xffffff18)).text_color(theme::white())
                    }
                })
                .active(|s| s.opacity(0.75))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.karaoke_focus = karaoke;
                    this.lyrics_user_cooldown = 0.0;
                    this.ensure_lyrics_for_current();
                    cx.notify();
                }))
                .child(label)
        };

        let topbar = div()
            .flex()
            .items_center()
            .justify_between()
            .px_7()
            .pt_5()
            .pb_3()
            .flex_shrink_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_1p5()
                    .rounded_full()
                    .bg(rgba(0x00000045))
                    .child(eq_bars(
                        self.anim_clock,
                        self.ui.is_playing,
                        theme::accent_gold(),
                        14.0,
                    ))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text_secondary())
                            .child(if self.karaoke_focus {
                                "РЕЖИМ КАРАОКЕ"
                            } else {
                                "СЕЙЧАС ИГРАЕТ"
                            }),
                    )
                    .when(!self.ui.quality_badge.is_empty(), |d| {
                        d.child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(4.))
                                .bg(rgba(0xffcc0022))
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::accent_gold())
                                .child(self.ui.quality_badge.clone()),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .p_1()
                            .rounded_full()
                            .bg(rgba(0x00000055))
                            .child(mode_pill("fs_mode_split", "Разделённый", false, cx))
                            .child(mode_pill("fs_mode_karaoke", "Караоке (K)", true, cx)),
                    )
                    .child(self.action_chip(
                        "fs_close",
                        "Свернуть (Esc)",
                        cx.listener(|this, _, _, cx| {
                            this.fullscreen = false;
                            cx.notify();
                        }),
                    )),
            );

        let stage_opacity = theme::smoothstep((self.karaoke_anim * 2.0 - 1.0).abs());
        let main_stage: gpui::AnyElement = if self.karaoke_anim >= 0.5 {
            // Pure Center-Stage Karaoke Mode!
            let header_pill = if let Some(ref tr) = self.ui.current_track {
                let liked = self.ui.liked_ids.contains(&tr.id);
                let tr_like = tr.clone();
                let fs_k_alb = tr.albums.first().map(|a| a.id.clone()).filter(|s| !s.is_empty());
                let fs_k_art = tr.artists.first().map(|a| a.id.clone()).filter(|s| !s.is_empty());
                div()
                    .flex()
                    .items_center()
                    .gap_3p5()
                    .px_4()
                    .py_2()
                    .rounded_full()
                    .bg(rgba(0x00000052))
                    .border_1()
                    .border_color(rgba(0xffffff16))
                    .child(self.cover_img(tr.cover_url(300), 42.0, 8.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .id("fs_k_title")
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::white())
                                    .when_some(fs_k_alb, |d, aid| {
                                        d.cursor_pointer()
                                            .hover(|s| s.underline())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.fullscreen = false;
                                                this.navigate(Page::Album(aid.clone()), cx);
                                            }))
                                    })
                                    .child(truncate(&tr.display_title(), 42)),
                            )
                            .child(
                                div()
                                    .id("fs_k_artist")
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .when_some(fs_k_art, |d, aid| {
                                        d.cursor_pointer()
                                            .hover(|s| s.text_color(theme::white()).underline())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.fullscreen = false;
                                                this.navigate(Page::Artist(aid.clone()), cx);
                                            }))
                                    })
                                    .child(truncate(&tr.artist_names(), 44)),
                            ),
                    )
                    .child(
                        div()
                            .id("fs_k_like")
                            .p_1p5()
                            .rounded_full()
                            .hover(|s| s.bg(theme::bg_row_hover()))
                            .active(|s| s.opacity(0.7))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, _| {
                                let c = this.core.clone();
                                let t = tr_like.clone();
                                this.rt.spawn(async move { c.toggle_like_track(t).await });
                            }))
                            .child(icon(
                                if liked {
                                    Icon::HeartFilled
                                } else {
                                    Icon::HeartOutline
                                },
                                17.0,
                                if liked {
                                    theme::heart_red()
                                } else {
                                    theme::text_secondary()
                                },
                            )),
                    )
            } else {
                div()
            };

            div()
                .flex_1()
                .opacity(stage_opacity)
                .w_full()
                .overflow_hidden()
                .flex()
                .flex_col()
                .items_center()
                .gap_2()
                .px_8()
                .child(header_pill)
                .child(
                    div()
                        .flex_1()
                        .w_full()
                        .max_w(px(920.))
                        .overflow_hidden()
                        .flex()
                        .child(self.render_lyrics_scroll(
                            "fs_lyr_scroll",
                            &self.fs_lyrics_scroll,
                            true,
                            true,
                            cx,
                        )),
                )
                .into_any_element()
        } else {
            // Split Fullscreen Mode: Animated Cover & Quick Actions + Live Karaoke Lyrics
            let left = if let Some(ref tr) = self.ui.current_track {
                let liked = self.ui.liked_ids.contains(&tr.id);
                let offline = self.ui.offline_ids.contains(&tr.id);
                let tr_like = tr.clone();
                let tr_dis = tr.clone();
                let tr_dl = tr.clone();
                let tr_url = tr.track_url();
                let album_str = tr.album_title();
                let fs_alb_id = tr.albums.first().map(|a| a.id.clone()).filter(|s| !s.is_empty());
                let fs_alb_id2 = fs_alb_id.clone();
                let fs_art_id = tr.artists.first().map(|a| a.id.clone()).filter(|s| !s.is_empty());

                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .px_6()
                    .child(
                        // Fixed-height frame so cover grows/shrinks smoothly without shifting text below
                        div()
                            .size(self.spx(364.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .rounded(px(16.))
                                    .shadow(cover_glow_shadow(self.cur_fs_ambient, cover_scale))
                                    .child(self.cover_img(tr.cover_url(600), cover_px, 16.0)),
                            ),
                    )
                    .child(
                        div()
                            .id("fs_split_title")
                            .pt_1()
                            .max_w(px(460.))
                            .text_2xl()
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(theme::white())
                            .when_some(fs_alb_id, |d, aid| {
                                d.cursor_pointer()
                                    .hover(|s| s.underline())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.fullscreen = false;
                                        this.navigate(Page::Album(aid.clone()), cx);
                                    }))
                            })
                            .child(truncate(&tr.display_title(), 38)),
                    )
                    .child(
                        div()
                            .id("fs_split_artist")
                            .max_w(px(460.))
                            .text_base()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_secondary())
                            .when_some(fs_art_id, |d, aid| {
                                d.cursor_pointer()
                                    .hover(|s| s.text_color(theme::white()).underline())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.fullscreen = false;
                                        this.navigate(Page::Artist(aid.clone()), cx);
                                    }))
                            })
                            .child(truncate(&tr.artist_names(), 44)),
                    )
                    .when(!album_str.is_empty(), |d| {
                        d.child(
                            div()
                                .id("fs_split_album")
                                .text_xs()
                                .text_color(theme::text_muted())
                                .when_some(fs_alb_id2, |d, aid| {
                                    d.cursor_pointer()
                                        .hover(|s| s.text_color(theme::white()).underline())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.fullscreen = false;
                                            this.navigate(Page::Album(aid.clone()), cx);
                                        }))
                                })
                                .child(truncate(&album_str, 46)),
                        )
                    })
                    .child(
                        div()
                            .pt_3()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .child(
                                div()
                                    .id("fs_like_btn")
                                    .size(px(40.))
                                    .rounded_full()
                                    .bg(rgba(0xffffff14))
                                    .hover(|s| s.bg(rgba(0xffffff24)))
                                    .active(|s| s.opacity(0.72))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_click(cx.listener(move |this, _, _, _| {
                                        let c = this.core.clone();
                                        let t = tr_like.clone();
                                        this.rt.spawn(async move { c.toggle_like_track(t).await });
                                    }))
                                    .child(icon(
                                        if liked {
                                            Icon::HeartFilled
                                        } else {
                                            Icon::HeartOutline
                                        },
                                        18.0,
                                        if liked {
                                            theme::heart_red()
                                        } else {
                                            theme::white()
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .id("fs_dis_btn")
                                    .size(px(40.))
                                    .rounded_full()
                                    .bg(rgba(0xffffff14))
                                    .hover(|s| s.bg(rgba(0xffffff24)))
                                    .active(|s| s.opacity(0.72))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_click(cx.listener(move |this, _, _, _| {
                                        let c = this.core.clone();
                                        let t = tr_dis.clone();
                                        this.rt.spawn(async move { c.dislike_track(t).await });
                                    }))
                                    .child(icon(Icon::Dislike, 17.0, theme::text_secondary())),
                            )
                            .child(
                                div()
                                    .id("fs_link_btn")
                                    .size(px(40.))
                                    .rounded_full()
                                    .bg(rgba(0xffffff14))
                                    .hover(|s| s.bg(rgba(0xffffff24)))
                                    .active(|s| s.opacity(0.72))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                            tr_url.clone(),
                                        ));
                                        this.show_toast("Ссылка на трек скопирована");
                                        cx.notify();
                                    }))
                                    .child(icon(Icon::Link, 17.0, theme::text_secondary())),
                            )
                            .child(
                                div()
                                    .id("fs_dl_btn")
                                    .size(px(40.))
                                    .rounded_full()
                                    .bg(rgba(0xffffff14))
                                    .hover(|s| s.bg(rgba(0xffffff24)))
                                    .active(|s| s.opacity(0.72))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.show_toast(format!("Скачиваю «{}»...", tr_dl.title));
                                        let c = this.core.clone();
                                        let t = tr_dl.clone();
                                        this.rt.spawn(async move { c.download_offline_track(t).await });
                                        cx.notify();
                                    }))
                                    .child(icon(
                                        Icon::Offline,
                                        17.0,
                                        if offline {
                                            theme::badge_green()
                                        } else {
                                            theme::text_secondary()
                                        },
                                    )),
                            ),
                    )
            } else {
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_4()
                    .child(self.cover_img(None, 240.0, 16.0))
                    .child(
                        div()
                            .text_lg()
                            .text_color(theme::text_muted())
                            .child("Ничего не играет"),
                    )
                    .child(self.action_chip(
                        "fs_wave_go",
                        "Включить Мою волну",
                        cx.listener(|this, _, _, cx| this.start_default_wave(cx)),
                    ))
            };

            div()
                .flex_1()
                .opacity(stage_opacity)
                .flex()
                .overflow_hidden()
                .px_8()
                .gap_6()
                .child(left)
                .child(self.render_lyrics_scroll(
                    "fs_lyr_scroll",
                    &self.fs_lyrics_scroll,
                    true,
                    false,
                    cx,
                ))
                .into_any_element()
        };

        div()
            .absolute()
            .inset_0()
            .top(px(self.top_inset()))
            .opacity(ease)
            .p(px(inset_pad))
            .bg(theme::bg_outer())
            .child(
                div()
                    .size_full()
                    .rounded(px(inset_pad * 0.8))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .bg(linear_gradient(
                        angle,
                        linear_color_stop(top_col, 0.0),
                        linear_color_stop(mid_col, 0.45),
                    ))
                    .child(topbar)
                    .child(main_stage)
                    .child(self.render_player_bar("fs", true, cx)),
            )
    }

    fn render_context_menu(
        &self,
        menu: &TrackContextMenu,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let track = &menu.track;
        let idx = menu.index;
        let removable_playlist_kind = menu.removable_playlist_kind;
        let offline = self.ui.offline_ids.contains(&track.id);
        let first_artist_id = track
            .artists
            .first()
            .map(|a| a.id.clone())
            .filter(|s| !s.is_empty());

        let menu_w = self.s(236.0);
        let est_h = self.s(if first_artist_id.is_some() { 292.0 } else { 256.0 });
        let left_x = menu
            .x
            .min((self.viewport_w - menu_w - 12.0).max(8.0))
            .max(8.0);
        let top_y = menu
            .y
            .min((self.viewport_h - est_h - 12.0).max(8.0))
            .max(8.0);

        let item_row = |id: &'static str,
                        ic: Icon,
                        label: &'static str,
                        danger: bool,
                        on_click: Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static>| {
            let fg = if danger {
                theme::danger_red()
            } else {
                theme::white()
            };
            let ic_col = if danger {
                theme::danger_red()
            } else {
                theme::text_secondary()
            };
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .py_2()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(rgba(0xffffff16)))
                .active(|s| s.opacity(0.75))
                .on_click(move |ev, win, app| on_click(ev, win, app))
                .child(icon(ic, self.s(15.0), ic_col))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(fg)
                        .child(label),
                )
        };

        let tr1 = track.clone();
        let tr2 = track.clone();
        let tr3 = track.clone();
        let tr4 = track.clone();
        let tr5 = track.clone();
        let tr6 = track.clone();

        let mut card = div()
            .id("ctx_menu_card")
            .absolute()
            .left(px(left_x))
            .top(px(top_y))
            .w(px(menu_w))
            .p_1p5()
            .rounded(px(10.))
            .bg(rgb(0x282828))
            .border_1()
            .border_color(rgba(0xffffff1c))
            .shadow(soft_card_shadow())
            .flex()
            .flex_col()
            .gap_0p5()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_mouse_down(MouseButton::Right, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(item_row(
                "ctx_next",
                Icon::Queue,
                "Играть следующим",
                false,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    this.core.enqueue_next(tr1.clone());
                    this.show_toast("Добавлено следующим в очередь");
                    cx.notify();
                })),
            ))
            .child(item_row(
                "ctx_wave",
                Icon::Wave,
                "Волна по треку",
                false,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.start_wave_full(
                        vec![format!("track:{}", tr2.id)],
                        format!("Похоже на {}", tr2.title),
                        Some(format!("По треку • {}", tr2.artist_names())),
                        tr2.cover_url(300),
                        cx,
                    );
                })),
            ))
            .child(item_row(
                "ctx_pl",
                Icon::Plus,
                "Добавить в плейлист…",
                false,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    this.playlist_picker_track = Some(tr3.clone());
                    cx.notify();
                })),
            ))
            .child(item_row(
                "ctx_off",
                Icon::Offline,
                if offline { "Скачано ✓" } else { "Скачать офлайн" },
                false,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    this.show_toast(format!("Скачиваю «{}»...", tr4.title));
                    let c = this.core.clone();
                    let t = tr4.clone();
                    this.rt.spawn(async move { c.download_offline_track(t).await });
                    cx.notify();
                })),
            ))
            .child(item_row(
                "ctx_link",
                Icon::Link,
                "Скопировать ссылку",
                false,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(tr5.track_url()));
                    this.show_toast("Ссылка скопирована");
                    cx.notify();
                })),
            ));

        if let Some(aid) = first_artist_id {
            card = card.child(item_row(
                "ctx_art",
                Icon::Artist,
                "Перейти к артисту",
                false,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    this.navigate(Page::Artist(aid.clone()), cx);
                })),
            ));
        }

        card = card.child(div().my_1().h(px(1.)).bg(theme::hairline()));

        if let Some(kind) = removable_playlist_kind {
            card = card.child(item_row(
                "ctx_rem",
                Icon::Close,
                "Удалить из плейлиста",
                true,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    let c = this.core.clone();
                    this.rt
                        .spawn(async move { c.remove_track_from_playlist(kind, idx).await });
                    cx.notify();
                })),
            ));
        } else {
            card = card.child(item_row(
                "ctx_dis",
                Icon::Dislike,
                "Не нравится",
                true,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    let c = this.core.clone();
                    let t = tr6.clone();
                    this.rt.spawn(async move { c.dislike_track(t).await });
                    cx.notify();
                })),
            ));
        }

        div()
            .id("ctx_menu_backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.context_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.context_menu = None;
                    cx.notify();
                }),
            )
            .child(card)
    }

    fn render_lib_context_menu(
        &self,
        menu: &LibraryContextMenu,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pinned = self.ui.settings.is_pinned(&menu.key);
        let has_custom = self.ui.settings.custom_names.contains_key(&menu.key);
        let cur_folder_id = self.ui.settings.item_folder_id(&menu.key).map(|s| s.to_string());
        let display_name = self.item_display_name(&menu.key, &menu.original_title);

        let menu_w = self.s(252.0);
        let est_h = self.s(260.0 + (self.ui.settings.folders.len() as f32) * 34.0);
        let left_x = menu
            .x
            .min((self.viewport_w - menu_w - 12.0).max(8.0))
            .max(8.0);
        let top_y = menu
            .y
            .min((self.viewport_h - est_h - 12.0).max(8.0))
            .max(8.0);

        let key_pin = menu.key.clone();
        let key_ren = menu.key.clone();
        let orig_ren = menu.original_title.clone();
        let disp_ren = display_name.clone();
        let key_rst = menu.key.clone();
        let key_rm_fld = menu.key.clone();
        let key_new_fld = menu.key.clone();
        let wave_seed = menu.wave_seed.clone();
        let wave_title = format!("Волна: {display_name}");
        let wave_sub = format!(
            "{} • {}",
            if menu.is_album { "По альбому" } else { "По плейлисту" },
            display_name
        );
        let wave_cover = menu.cover_url.clone();

        let mut card = div()
            .id("lib_ctx_card")
            .absolute()
            .left(px(left_x))
            .top(px(top_y))
            .w(px(menu_w))
            .p_1p5()
            .rounded(px(10.))
            .bg(rgb(0x282828))
            .border_1()
            .border_color(rgba(0xffffff1c))
            .shadow(soft_card_shadow())
            .flex()
            .flex_col()
            .gap_0p5()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("lctx_pin")
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.lib_context_menu = None;
                        let k = key_pin.clone();
                        let mut now_pinned = false;
                        this.core.mutate_settings(|s| {
                            now_pinned = s.toggle_pin(&k);
                        });
                        this.show_toast(if now_pinned { "Закреплено" } else { "Откреплено" });
                        cx.notify();
                    }))
                    .child(icon(
                        Icon::Pin,
                        self.s(15.0),
                        if pinned { theme::accent_gold() } else { theme::text_secondary() },
                    ))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::white())
                            .child(if pinned { "Открепить" } else { "Закрепить" }),
                    ),
            )
            .child(
                div()
                    .id("lctx_rename")
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_input_modal(
                            InputModal::RenameLibraryItem {
                                key: key_ren.clone(),
                                original_title: orig_ren.clone(),
                            },
                            disp_ren.clone(),
                            window,
                            cx,
                        );
                    }))
                    .child(icon(Icon::Edit, self.s(15.0), theme::text_secondary()))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::white())
                            .child("Переименовать"),
                    ),
            )
            .when(has_custom, |d| {
                d.child(
                    div()
                        .id("lctx_reset_name")
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_3()
                        .py_2()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(0xffffff16)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.lib_context_menu = None;
                            let k = key_rst.clone();
                            this.core.mutate_settings(|s| {
                                s.custom_names.remove(&k);
                            });
                            this.show_toast("Оригинальное название восстановлено");
                            cx.notify();
                        }))
                        .child(icon(Icon::Close, self.s(14.0), theme::text_secondary()))
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme::text_secondary())
                                .child("Сбросить название"),
                        ),
                )
            })
            .child(
                div()
                    .id("lctx_wave")
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.start_wave_full(
                            vec![wave_seed.clone()],
                            wave_title.clone(),
                            Some(wave_sub.clone()),
                            wave_cover.clone(),
                            cx,
                        );
                    }))
                    .child(icon(Icon::Wave, self.s(15.0), theme::accent_gold()))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::white())
                            .child(if menu.is_album {
                                "Волна по альбому"
                            } else {
                                "Волна по плейлисту"
                            }),
                    ),
            )
            .child(div().h(px(1.)).my_1().bg(rgba(0xffffff14)))
            .child(
                div()
                    .px_3()
                    .py_1()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::text_muted())
                    .child("В ПАПКУ"),
            );

        for (fi, folder) in self.ui.settings.folders.iter().enumerate() {
            let in_this = cur_folder_id.as_deref() == Some(folder.id.as_str());
            let fid = folder.id.clone();
            let fname = folder.name.clone();
            let k = menu.key.clone();
            card = card.child(
                div()
                    .id(SharedString::from(format!("lctx_fld_{fi}")))
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_1p5()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.lib_context_menu = None;
                        let key_m = k.clone();
                        let fid_m = fid.clone();
                        if in_this {
                            this.core.mutate_settings(|s| {
                                s.remove_item_from_folders(&key_m);
                            });
                            this.show_toast(format!("Убрано из папки «{fname}»"));
                        } else {
                            this.core.mutate_settings(|s| {
                                s.move_item_to_folder(&key_m, &fid_m);
                            });
                            this.show_toast(format!("Перенесено в папку «{fname}»"));
                        }
                        cx.notify();
                    }))
                    .child(icon(
                        if in_this { Icon::Check } else { Icon::Folder },
                        self.s(14.0),
                        if in_this {
                            theme::accent_gold()
                        } else {
                            theme::text_secondary()
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .text_color(if in_this {
                                theme::accent_gold()
                            } else {
                                theme::white()
                            })
                            .child(folder.name.clone()),
                    ),
            );
        }

        if cur_folder_id.is_some() {
            card = card.child(
                div()
                    .id("lctx_rm_fld")
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_1p5()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.lib_context_menu = None;
                        let k = key_rm_fld.clone();
                        this.core.mutate_settings(|s| {
                            s.remove_item_from_folders(&k);
                        });
                        this.show_toast("Убрано из папки");
                        cx.notify();
                    }))
                    .child(icon(Icon::Close, self.s(14.0), theme::danger_red()))
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme::danger_red())
                            .child("Убрать из папки"),
                    ),
            );
        }

        card = card.child(
            div()
                .id("lctx_new_fld")
                .flex()
                .items_center()
                .gap_2p5()
                .px_3()
                .py_1p5()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(rgba(0xffffff16)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_input_modal(
                        InputModal::CreateFolder {
                            initial_item: Some(key_new_fld.clone()),
                        },
                        String::new(),
                        window,
                        cx,
                    );
                }))
                .child(icon(Icon::FolderPlus, self.s(14.0), theme::accent_gold()))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::accent_gold())
                        .child("Создать новую папку…"),
                ),
        );

        div()
            .id("lib_ctx_backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.lib_context_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.lib_context_menu = None;
                    cx.notify();
                }),
            )
            .child(card)
    }

    fn render_folder_popover(
        &self,
        pop: &FolderPopover,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let Some(folder) = self
            .ui
            .settings
            .folders
            .iter()
            .find(|f| f.id == pop.folder_id)
        else {
            return div().id("fld_pop_empty");
        };

        let fid_ren = folder.id.clone();
        let fname_ren = folder.name.clone();
        let fid_del = folder.id.clone();
        let fname_del = folder.name.clone();
        let fid_drop = folder.id.clone();
        let fname_drop = folder.name.clone();

        let pop_w = self.s(300.0);
        let max_h = self.s(420.0);
        let left_x = pop
            .x
            .min((self.viewport_w - pop_w - 14.0).max(10.0))
            .max(10.0);
        let top_y = pop
            .y
            .min((self.viewport_h - max_h - 90.0).max(12.0))
            .max(12.0);

        let mut rows = div()
            .id("fld_pop_scroll")
            .track_scroll(&self.folder_scroll)
            .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                cx.stop_propagation();
                if this.folder_scroll.on_wheel(ev) {
                    cx.notify();
                }
            }))
            .max_h(px(self.s(340.0)))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1();

        let mut shown = 0usize;
        for (idx, item_key) in folder.items.iter().enumerate() {
            if let Some(alb_id) = item_key.strip_prefix("alb:") {
                if let Some(alb) = self.ui.liked_albums.iter().find(|a| a.id == alb_id) {
                    shown += 1;
                    let aid = alb.id.clone();
                    let k = item_key.clone();
                    let k_rm = k.clone();
                    let disp = self.item_display_name(&k, &alb.title);
                    let sub = alb.artist_names();
                    let orig = alb.title.clone();
                    let cov = alb.cover_url(300);
                    let wave_seed = format!("album:{aid}");

                    rows = rows.child(
                        div()
                            .id(SharedString::from(format!("fpop_item_{idx}")))
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .p_1p5()
                            .rounded(px(7.))
                            .hover(|s| s.bg(rgba(0xffffff14)))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.folder_popover = None;
                                this.navigate(Page::Album(aid.clone()), cx);
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.lib_context_menu = Some(LibraryContextMenu {
                                        key: k.clone(),
                                        original_title: orig.clone(),
                                        cover_url: cov.clone(),
                                        is_album: true,
                                        wave_seed: wave_seed.clone(),
                                        x: f32::from(ev.position.x),
                                        y: f32::from(ev.position.y),
                                    });
                                    cx.notify();
                                }),
                            )
                            .child(self.cover_img(alb.cover_url(100), 40.0, 6.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme::white())
                                            .child(disp),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_xs()
                                            .text_color(theme::text_secondary())
                                            .child(format!("Альбом • {sub}")),
                                    ),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("fpop_rm_{idx}")))
                                    .p_1()
                                    .rounded_full()
                                    .hover(|s| s.bg(rgba(0xffffff22)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        let key_m = k_rm.clone();
                                        this.core.mutate_settings(|s| {
                                            s.remove_item_from_folders(&key_m);
                                        });
                                        this.show_toast("Убрано из папки");
                                        cx.notify();
                                    }))
                                    .child(icon(Icon::Close, self.s(12.0), theme::text_muted())),
                            ),
                    );
                }
            } else if let Some(rest) = item_key.strip_prefix("pl:") {
                if let Some((o_str, k_str)) = rest.split_once(':') {
                    if let (Ok(owner), Ok(kind)) = (o_str.parse::<u64>(), k_str.parse::<u64>()) {
                        if let Some(pl) = self
                            .ui
                            .playlists
                            .iter()
                            .find(|p| p.owner_uid() == owner && p.kind == kind)
                        {
                            shown += 1;
                            let k = item_key.clone();
                            let k_rm = k.clone();
                            let disp = self.item_display_name(&k, &pl.title);
                            let sub = format!("Плейлист • {}", pl.track_count);
                            let orig = pl.title.clone();
                            let cov = pl.cover_url(300);
                            let wave_seed = format!("playlist:{owner}_{kind}");

                            rows = rows.child(
                                div()
                                    .id(SharedString::from(format!("fpop_item_{idx}")))
                                    .flex()
                                    .items_center()
                                    .gap_2p5()
                                    .p_1p5()
                                    .rounded(px(7.))
                                    .hover(|s| s.bg(rgba(0xffffff14)))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.folder_popover = None;
                                        this.navigate(
                                            Page::Playlist {
                                                owner_uid: owner,
                                                kind,
                                            },
                                            cx,
                                        );
                                    }))
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            this.lib_context_menu = Some(LibraryContextMenu {
                                                key: k.clone(),
                                                original_title: orig.clone(),
                                                cover_url: cov.clone(),
                                                is_album: false,
                                                wave_seed: wave_seed.clone(),
                                                x: f32::from(ev.position.x),
                                                y: f32::from(ev.position.y),
                                            });
                                            cx.notify();
                                        }),
                                    )
                                    .child(self.cover_img(pl.cover_url(100), 40.0, 6.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_sm()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(theme::white())
                                                    .child(disp),
                                            )
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_xs()
                                                    .text_color(theme::text_secondary())
                                                    .child(sub),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("fpop_rm_{idx}")))
                                            .p_1()
                                            .rounded_full()
                                            .hover(|s| s.bg(rgba(0xffffff22)))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                let key_m = k_rm.clone();
                                                this.core.mutate_settings(|s| {
                                                    s.remove_item_from_folders(&key_m);
                                                });
                                                this.show_toast("Убрано из папки");
                                                cx.notify();
                                            }))
                                            .child(icon(
                                                Icon::Close,
                                                self.s(12.0),
                                                theme::text_muted(),
                                            )),
                                    ),
                            );
                        }
                    }
                }
            }
        }

        if shown == 0 {
            rows = rows.child(
                div()
                    .py_6()
                    .px_3()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .text_center()
                    .child("Папка пуста — перетащи сюда альбом/плейлист или добавь через ПКМ"),
            );
        }

        let card = div()
            .id("fld_pop_card")
            .absolute()
            .left(px(left_x))
            .top(px(top_y))
            .w(px(pop_w))
            .p_3()
            .rounded(px(12.))
            .bg(rgb(0x242424))
            .border_1()
            .border_color(rgba(0xffffff20))
            .shadow(soft_card_shadow())
            .flex()
            .flex_col()
            .gap_2p5()
            .drag_over::<DragLibraryItem>(|s, _, _, _| s.border_color(theme::accent_gold()))
            .on_drop(cx.listener(move |this, dragged: &DragLibraryItem, _, cx| {
                let k = dragged.key.clone();
                let f = fid_drop.clone();
                this.core.mutate_settings(|s| s.move_item_to_folder(&k, &f));
                this.show_toast(format!("«{}» → папка «{}»", dragged.title, fname_drop));
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .pb_1()
                    .border_b_1()
                    .border_color(rgba(0xffffff14))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icon(Icon::Folder, self.s(16.0), theme::accent_gold()))
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::white())
                                    .child(folder.name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .id("fpop_ren")
                                    .p_1p5()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgba(0xffffff18)))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_input_modal(
                                            InputModal::RenameFolder {
                                                folder_id: fid_ren.clone(),
                                            },
                                            fname_ren.clone(),
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(icon(Icon::Edit, self.s(13.0), theme::text_secondary())),
                            )
                            .child(
                                div()
                                    .id("fpop_del")
                                    .p_1p5()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgba(0xffffff18)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.folder_popover = None;
                                        let f = fid_del.clone();
                                        this.core.mutate_settings(|s| {
                                            s.folders.retain(|x| x.id != f);
                                        });
                                        this.show_toast(format!("Папка «{fname_del}» удалена"));
                                        cx.notify();
                                    }))
                                    .child(icon(Icon::Trash, self.s(13.0), theme::danger_red())),
                            ),
                    ),
            )
            .child(rows);

        div()
            .id("fld_pop_backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.folder_popover = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.folder_popover = None;
                    cx.notify();
                }),
            )
            .child(card)
    }

    fn render_folder_context_menu(
        &self,
        menu: &FolderContextMenu,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let Some(folder) = self
            .ui
            .settings
            .folders
            .iter()
            .find(|f| f.id == menu.folder_id)
        else {
            return div().id("fctx_empty");
        };
        let fid_ren = folder.id.clone();
        let fname_ren = folder.name.clone();
        let fid_del = folder.id.clone();
        let fname_del = folder.name.clone();

        let menu_w = self.s(210.0);
        let left_x = menu
            .x
            .min((self.viewport_w - menu_w - 12.0).max(8.0))
            .max(8.0);
        let top_y = menu
            .y
            .min((self.viewport_h - self.s(110.0) - 12.0).max(8.0))
            .max(8.0);

        let card = div()
            .id("fctx_card")
            .absolute()
            .left(px(left_x))
            .top(px(top_y))
            .w(px(menu_w))
            .p_1p5()
            .rounded(px(10.))
            .bg(rgb(0x282828))
            .border_1()
            .border_color(rgba(0xffffff1c))
            .shadow(soft_card_shadow())
            .flex()
            .flex_col()
            .gap_0p5()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("fctx_ren")
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_input_modal(
                            InputModal::RenameFolder {
                                folder_id: fid_ren.clone(),
                            },
                            fname_ren.clone(),
                            window,
                            cx,
                        );
                    }))
                    .child(icon(Icon::Edit, self.s(14.0), theme::text_secondary()))
                    .child(div().text_sm().text_color(theme::white()).child("Переименовать папку")),
            )
            .child(
                div()
                    .id("fctx_del")
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.folder_context_menu = None;
                        let f = fid_del.clone();
                        this.core.mutate_settings(|s| {
                            s.folders.retain(|x| x.id != f);
                        });
                        this.show_toast(format!("Папка «{fname_del}» удалена"));
                        cx.notify();
                    }))
                    .child(icon(Icon::Trash, self.s(14.0), theme::danger_red()))
                    .child(div().text_sm().text_color(theme::danger_red()).child("Удалить папку")),
            );

        div()
            .id("fctx_backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.folder_context_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.folder_context_menu = None;
                    cx.notify();
                }),
            )
            .child(card)
    }

    fn render_input_modal(&self, modal: &InputModal, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, placeholder, action_label) = match modal {
            InputModal::RenameLibraryItem { .. } => (
                "Переименовать",
                "Новое название (пустое — сброс)...",
                "Сохранить",
            ),
            InputModal::CreateFolder { .. } => {
                ("Новая папка", "Например: Качалка, Ночное, 2026...", "Создать")
            }
            InputModal::RenameFolder { .. } => {
                ("Переименовать папку", "Название папки...", "Сохранить")
            }
            InputModal::SaveWavePreset { .. } => (
                "Сохранить пресет волны",
                "Название пресета...",
                "Сохранить",
            ),
            InputModal::RenameWavePreset { .. } => {
                ("Переименовать пресет", "Название пресета...", "Сохранить")
            }
        };

        div()
            .id("input_modal_backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .bg(rgba(0x000000aa))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.input_modal = None;
                    this.active_field = ActiveField::None;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .w(self.spx(400.))
                    .p_5()
                    .rounded(px(14.))
                    .bg(rgb(0x242424))
                    .border_1()
                    .border_color(rgba(0xffffff1e))
                    .shadow(soft_card_shadow())
                    .flex()
                    .flex_col()
                    .gap_4()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::white())
                                    .child(title),
                            )
                            .child(
                                div()
                                    .id("modal_close_x")
                                    .p_1()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgba(0xffffff16)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.input_modal = None;
                                        this.active_field = ActiveField::None;
                                        cx.notify();
                                    }))
                                    .child(icon(Icon::Close, self.s(14.0), theme::text_secondary())),
                            ),
                    )
                    .child(self.render_input_box(
                        "modal_text_input",
                        ActiveField::ModalInput,
                        &self.modal_input,
                        placeholder,
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(
                                div()
                                    .id("modal_cancel_btn")
                                    .px_4()
                                    .py_2()
                                    .rounded_full()
                                    .bg(theme::bg_chip())
                                    .hover(|s| s.bg(theme::bg_chip_hover()))
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::white())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.input_modal = None;
                                        this.active_field = ActiveField::None;
                                        cx.notify();
                                    }))
                                    .child("Отмена"),
                            )
                            .child(
                                div()
                                    .id("modal_submit_btn")
                                    .px_5()
                                    .py_2()
                                    .rounded_full()
                                    .bg(theme::accent_gold())
                                    .hover(|s| s.bg(theme::accent_gold_hover()))
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::text_dark())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.submit_input_modal(cx);
                                    }))
                                    .child(action_label),
                            ),
                    ),
            )
    }

    fn render_playlist_picker(&self, track: &Track, cx: &mut Context<Self>) -> impl IntoElement {
        let my_uid = self.ui.account.as_ref().map(|a| a.account.uid).unwrap_or(0);
        let mut list = div()
            .id("picker_scroll")
            .track_scroll(&self.modal_scroll)
            .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                cx.stop_propagation();
                if this.modal_scroll.on_wheel(ev) {
                    cx.notify();
                }
            }))
            .h(px(340.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1();
        for (i, pl) in self.ui.playlists.iter().enumerate() {
            if pl.owner_uid() != my_uid || pl.kind == 3 {
                continue;
            }
            let kind = pl.kind;
            let tr = track.clone();
            list = list.child(
                div()
                    .id(SharedString::from(format!("pick_pl_{i}")))
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_2()
                    .rounded(px(6.))
                    .hover(|s| s.bg(theme::bg_row_hover()))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.playlist_picker_track = None;
                        let c = this.core.clone();
                        let t = tr.clone();
                        this.rt
                            .spawn(async move { c.add_track_to_playlist(kind, t).await });
                        cx.notify();
                    }))
                    .child(self.cover_img(pl.cover_url(100), 38.0, 5.0))
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(pl.title.clone())),
            );
        }

        div()
            .absolute()
            .inset_0()
            .bg(rgba(0x000000aa))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(400.))
                    .p_5()
                    .rounded(px(12.))
                    .bg(theme::bg_island())
                    .shadow(soft_card_shadow())
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .child(format!("Добавить «{}»", truncate(&track.title, 24))),
                            )
                            .child(
                                div()
                                    .id("pick_close")
                                    .p_1()
                                    .rounded_full()
                                    .hover(|s| s.bg(theme::bg_row_hover()))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.playlist_picker_track = None;
                                        cx.notify();
                                    }))
                                    .child(icon(Icon::Close, 15.0, theme::text_secondary())),
                            ),
                    )
                    .child(list),
            )
    }

    fn center_header_tint(&self) -> Hsla {
        match &self.page {
            Page::Home => self
                .current_ambient()
                .unwrap_or_else(|| rgb(0x2a2314).into()),
            Page::Collection(CollectionTab::Likes) => rgb(0x3a2678).into(),
            Page::Album(_) => self
                .album_detail
                .as_ref()
                .and_then(|a| a.cover_url(400))
                .and_then(|u| self.cover_ambients.get(&u).copied())
                .unwrap_or_else(|| rgb(0x27272e).into()),
            Page::Playlist { .. } => self
                .playlist_detail
                .as_ref()
                .and_then(|p| p.cover_url(400))
                .and_then(|u| self.cover_ambients.get(&u).copied())
                .unwrap_or_else(|| rgb(0x243342).into()),
            Page::Artist(_) => self
                .artist_detail
                .as_ref()
                .and_then(|a| a.artist.cover_url(400))
                .and_then(|u| self.cover_ambients.get(&u).copied())
                .unwrap_or_else(|| rgb(0x2a2520).into()),
            Page::Eq => rgb(0x2a2414).into(),
            _ => rgb(0x1b1b20).into(),
        }
    }
    /// Advance all smooth scrolls & UI animations locked 1:1 to the monitor's native VSync refresh rate
    /// (60 / 120 / 144 / 165 / 240 / 360 Hz — zero artificial FPS cap, 0% CPU when idle!).
    fn step_vsync_frame(&mut self, window: &mut Window) {
        let now = Instant::now();
        // The first redraw after idle starts the transition at its actual starting point.
        let dt = if self.frame_pending {
            (now - self.last_frame_at).as_secs_f32().min(0.05)
        } else {
            0.0
        };
        self.last_frame_at = now;

        let mut animating = self.ui.is_playing || self.ui.is_buffering || self.ui.dj_mixing;

        // 1. Live lock-free audio clock for monitor-Hz seekbar & Karaoke sweep
        let live_pos = if self.ui.is_playing && !self.ui.is_buffering {
            let p = self.core.live_position_secs();
            if p > 0.0 || self.ui.position_secs < 0.5 {
                p
            } else {
                self.ui.position_secs
            }
        } else {
            self.ui.position_secs
        };
        self.live_pos_secs = self.playback_clock.sample(
            live_pos, dt, self.ui.is_playing && !self.ui.is_buffering,
        );

        if animating {
            self.anim_clock = (self.anim_clock + dt) % 628.3185;
        }

        // 2. Smooth inertial VSync scrolling across ALL 7 scrollable panels & popovers
        let scrolled = self.center_scroll.tick(dt)
            | self.sidebar_scroll.tick(dt)
            | self.right_scroll.tick(dt)
            | self.lyrics_scroll.tick(dt)
            | self.fs_lyrics_scroll.tick(dt)
            | self.folder_scroll.tick(dt)
            | self.modal_scroll.tick(dt);
        if scrolled {
            animating = true;
        }

        // 3. Page & tab smooth opacity transitions
        animating |= theme::advance(&mut self.page_anim, true, dt, 0.20);
        animating |= theme::advance(&mut self.right_tab_anim, true, dt, 0.17);

        // 4. Overlay / popover / context menu / modal fade-in
        let has_overlay = self.context_menu.is_some()
            || self.lib_context_menu.is_some()
            || self.folder_context_menu.is_some()
            || self.folder_popover.is_some()
            || self.playlist_picker_track.is_some()
            || self.input_modal.is_some();
        if has_overlay && !self.had_overlay {
            self.overlay_anim = 0.0;
        }
        self.had_overlay = has_overlay;
        if has_overlay {
            animating |= theme::advance(&mut self.overlay_anim, true, dt, 0.15);
        }

        // 5. Smooth damped volume slider
        let target_vol = if self.ui.muted { 0.0 } else { self.ui.volume };
        if (self.vol_visual - target_vol).abs() > 0.002 {
            self.vol_visual = theme::damp(self.vol_visual, target_vol, 18.0, dt);
            if (self.vol_visual - target_vol).abs() <= 0.002 {
                self.vol_visual = target_vol;
            }
            animating = true;
        }

        // 6. Track swap fade & DJ mix progress interpolation
        animating |= theme::advance(&mut self.track_swap_anim, true, dt, 0.25);
        if self.ui.dj_mixing {
            let target_p = self.ui.dj_mix_progress.clamp(0.0, 1.0);
            if self.dj_mix_visual_prog > target_p + 0.20 {
                self.dj_mix_visual_prog = target_p;
            } else {
                self.dj_mix_visual_prog =
                    theme::damp(self.dj_mix_visual_prog, target_p, 8.5, dt).clamp(0.0, 1.0);
            }
            animating = true;
        } else if self.dj_mix_visual_prog > 0.001 {
            self.dj_mix_visual_prog = 0.0;
        }

        // 7. Right panel slide, Fullscreen zoom, Karaoke focus, Cover scale
        animating |= theme::advance(&mut self.right_width_anim, self.right_open, dt, 0.24);
        animating |= theme::advance(&mut self.fs_anim, self.fullscreen, dt, 0.29);
        animating |= theme::advance(&mut self.karaoke_anim, self.karaoke_focus, dt, 0.28);
        animating |= theme::advance(&mut self.cover_play_scale, self.ui.is_playing, dt, 0.36);

        // 8. Ambient gradient morphing
        let target_tint = self.center_header_tint();
        if theme::color_dist(self.cur_header_tint, target_tint) > 0.003 {
            let k = 1.0 - (-5.0 * dt).exp();
            self.cur_header_tint = theme::lerp_hsla(self.cur_header_tint, target_tint, k);
            animating = true;
        }
        let target_fs_amb = self
            .current_ambient()
            .unwrap_or_else(|| rgb(0x2d2418).into());
        if theme::color_dist(self.cur_fs_ambient, target_fs_amb) > 0.003 {
            let k = 1.0 - (-4.0 * dt).exp();
            self.cur_fs_ambient = theme::lerp_hsla(self.cur_fs_ambient, target_fs_amb, k);
            animating = true;
        }

        if self.lights_visible {
            let rms = (self.ui.current_track.is_some() && self.ui.is_playing && !self.ui.is_buffering)
                .then(|| self.core.signal_level());
            let beat_phase = self.ui.current_track.as_ref()
                .and_then(|track| self.ui.dj_analyses.get(&track.id))
                .filter(|a| a.bpm > 0.0)
                .map(|a| (self.live_pos_secs - a.beat_offset_secs) * f64::from(a.bpm) / 60.0);
            animating |= self.garland.step(
                self.lights_width(), dt, self.current_ambient(), rms, beat_phase,
            );
        }

        // 9. Toast fade-in / fade-out
        if self.toast_text.is_some() {
            if self.toast_ttl_secs > 0.0 {
                self.toast_ttl_secs = (self.toast_ttl_secs - dt).max(0.0);
                theme::advance(&mut self.toast_anim, true, dt, 0.18);
                animating = true;
            } else if theme::advance(&mut self.toast_anim, false, dt, 0.22) {
                animating = true;
            } else {
                self.toast_text = None;
            }
        }

        // 10. Karaoke auto-scroll
        if self.lyrics_user_cooldown > 0.0 {
            self.lyrics_user_cooldown = (self.lyrics_user_cooldown - dt).max(0.0);
            animating = true;
        } else if self.step_karaoke_autoscroll(dt) {
            animating = true;
        }

        // Request next compositor VSync frame ONLY while something is actively moving!
        animating |= self.fireworks.elapsed().is_some();
        self.frame_pending = animating && window.is_visible();
        if self.frame_pending {
            window.request_animation_frame();
        }
    }
}

impl Render for YmApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Track live viewport size for responsive breakpoints & apply global UI scale
        let vp = window.viewport_size();
        self.viewport_w = f32::from(vp.width).max(320.0);
        self.viewport_h = f32::from(vp.height).max(320.0);
        self.step_vsync_frame(window);
        window.set_rem_size(px(16.0 * self.ui_scale));

        let dragging_edge = self.dragging_resize.map(|d| d.edge);

        let root_div = div()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            // Mouse Back / Forward side buttons (browser & Spotify style!)
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|this, _, _, cx| this.go_back(cx)),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|this, _, _, cx| this.go_forward(cx)),
            )
            // Global mouse move & mouse up for smooth panel resizing
            .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, _, cx| {
                if let Some(drag) = this.dragging_resize {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        let dx = (f32::from(ev.position.x) - drag.start_x) / this.ui_scale;
                        match drag.edge {
                            ResizeEdge::Left => {
                                this.sidebar_width = (drag.start_width + dx).clamp(190.0, 440.0);
                            }
                            ResizeEdge::Right => {
                                this.right_panel_width =
                                    (drag.start_width - dx).clamp(240.0, 540.0);
                            }
                        }
                        cx.notify();
                    } else {
                        this.dragging_resize = None;
                        this.core.set_ui_layout(
                            this.ui_scale,
                            this.sidebar_width,
                            this.right_panel_width,
                        );
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.dragging_resize.take().is_some() {
                        this.core.set_ui_layout(
                            this.ui_scale,
                            this.sidebar_width,
                            this.right_panel_width,
                        );
                        cx.notify();
                    }
                }),
            )
            .size_full()
            .font_family(if cfg!(target_os = "windows") {
                "Segoe UI"
            } else if cfg!(target_os = "macos") {
                ".AppleSystemUIFont"
            } else {
                "Adwaita Sans"
            })
            .text_color(theme::text_primary())
            .bg(theme::bg_outer())
            .pt(px(self.top_inset()))
            .relative();

        if self.auth_required {
            let auth = root_div
                .child(self.render_auth(cx))
                .when_some(self.fireworks.elapsed(), |d, t| d.child(crate::fireworks::render(t)));
            return self.with_titlebar(auth, window, cx);
        }

        if self.page == Page::Settings {
            if self.cache_scan.is_none() {
                self.scan_cache_usage(cx);
            }
        } else {
            self.cache_scan = None;
        }
        let fully_fullscreen = self.fullscreen && self.fs_anim >= 1.0;

        let toast_ease = theme::smoothstep(self.toast_anim);
        let toast_bottom = 90.0 - (1.0 - toast_ease) * 16.0;

        let mut out = root_div.flex().flex_col();
        if !fully_fullscreen {
            let center_body: gpui::AnyElement = match self.page.clone() {
                Page::Home => self.render_home(cx).into_any_element(),
                Page::Wave => self.render_wave(cx).into_any_element(),
                Page::Search => self.render_search(cx).into_any_element(),
                Page::Collection(t) => self.render_collection(t, cx).into_any_element(),
                Page::Artist(_) => self.render_artist_detail(cx).into_any_element(),
                Page::Album(_) => self.render_album_detail(cx).into_any_element(),
                Page::Playlist { .. } => self.render_playlist_detail(cx).into_any_element(),
                Page::Eq => self.render_eq_studio(cx).into_any_element(),
                Page::Settings => self.render_settings(cx).into_any_element(),
            };

            // Smooth ambient tint morph + pure GPU opacity page fade (zero pixel jumping!)
            let tint = self.cur_header_tint;
            let page_ease = 0.5 + 0.5 * theme::smoothstep(self.page_anim);

            let center_island = div()
                .flex_1()
                .min_w_0()
                .h_full()
                .rounded(px(10.))
                .overflow_hidden()
                .bg(linear_gradient(
                    180.0,
                    linear_color_stop(tint, 0.0),
                    linear_color_stop(theme::bg_island(), 0.36),
                ))
                .flex()
                .flex_col()
                .child(self.render_center_topbar(cx))
                .child(
                    div()
                        .id("center_main_scroll")
                        .track_scroll(&self.center_scroll)
                        .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                            if this.center_scroll.on_wheel(ev) {
                                cx.stop_propagation();
                                cx.notify();
                            }
                        }))
                        .flex_1()
                        .overflow_y_scroll()
                        .child(div().opacity(page_ease).child(center_body)),
                );

            let left_handle = div()
                .id("resize_left_handle")
                .w(px(8.))
                .h_full()
                .flex_shrink_0()
                .cursor_col_resize()
                .flex()
                .items_center()
                .justify_center()
                .group("rsz_l")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                        this.dragging_resize = Some(ResizeDrag {
                            edge: ResizeEdge::Left,
                            start_x: f32::from(ev.position.x),
                            start_width: this.sidebar_width,
                        });
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .w(px(2.))
                        .h(if dragging_edge == Some(ResizeEdge::Left) {
                            px(120.)
                        } else {
                            px(48.)
                        })
                        .rounded_full()
                        .bg(if dragging_edge == Some(ResizeEdge::Left) {
                            theme::accent_gold()
                        } else {
                            rgba(0xffffff00).into()
                        })
                        .group_hover("rsz_l", |s| s.bg(rgba(0xffffff44)).h(px(96.))),
                );

            let mut workspace = div()
                .flex_1()
                .w_full()
                .overflow_hidden()
                .flex()
                .px_2()
                .pt_2()
                .child(self.render_sidebar(cx))
                .child(left_handle)
                .child(center_island);

            if self.right_open || self.right_width_anim > 0.01 {
                let right_handle = div()
                    .id("resize_right_handle")
                    .w(px(8. * theme::smoothstep(self.right_width_anim)))
                    .h_full()
                    .flex_shrink_0()
                    .cursor_col_resize()
                    .flex()
                    .items_center()
                    .justify_center()
                    .group("rsz_r")
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                            this.dragging_resize = Some(ResizeDrag {
                                edge: ResizeEdge::Right,
                                start_x: f32::from(ev.position.x),
                                start_width: this.right_panel_width,
                            });
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .w(px(2.))
                            .h(if dragging_edge == Some(ResizeEdge::Right) {
                                px(120.)
                            } else {
                                px(48.)
                            })
                            .rounded_full()
                            .bg(if dragging_edge == Some(ResizeEdge::Right) {
                                theme::accent_gold()
                            } else {
                                rgba(0xffffff00).into()
                            })
                            .group_hover("rsz_r", |s| s.bg(rgba(0xffffff44)).h(px(96.))),
                    );

                workspace = workspace
                    .child(right_handle)
                    .child(self.render_right_island(cx));
            }

            out = out
                .child(workspace)
                .child(self.render_player_bar("main", false, cx));
        }

        let overlay_fade = 0.20 + 0.80 * theme::smoothstep(self.overlay_anim);
        let elem = out
            .when(self.fullscreen || self.fs_anim > 0.01, |d| {
                d.child(self.render_fullscreen(cx))
            })
            .when_some(self.fireworks.elapsed(), |d, t| d.child(crate::fireworks::render(t)))
            .when_some(self.toast_text.clone(), |d, msg| {
                d.child(
                    div()
                        .absolute()
                        .bottom(px(toast_bottom))
                        .right(px(24.))
                        .opacity(toast_ease)
                        .px_4()
                        .py_2p5()
                        .rounded(px(8.))
                        .bg(theme::accent_gold())
                        .text_sm()
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::text_dark())
                        .shadow(soft_card_shadow())
                        .child(msg),
                )
            })
            .when_some(self.folder_popover.clone(), |d, pop| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .opacity(overlay_fade)
                        .child(self.render_folder_popover(&pop, cx)),
                )
            })
            .when_some(self.folder_context_menu.clone(), |d, menu| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .opacity(overlay_fade)
                        .child(self.render_folder_context_menu(&menu, cx)),
                )
            })
            .when_some(self.lib_context_menu.clone(), |d, menu| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .opacity(overlay_fade)
                        .child(self.render_lib_context_menu(&menu, cx)),
                )
            })
            .when_some(self.context_menu.clone(), |d, menu| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .opacity(overlay_fade)
                        .child(self.render_context_menu(&menu, cx)),
                )
            })
            .when_some(self.playlist_picker_track.clone(), |d, tr| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .opacity(overlay_fade)
                        .child(self.render_playlist_picker(&tr, cx)),
                )
            })
            .when_some(self.input_modal.clone(), |d, modal| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .opacity(overlay_fade)
                        .child(self.render_input_modal(&modal, cx)),
                )
            });

        // Kick off fetching for any newly rendered uncached covers immediately!
        self.flush_pending_covers();
        self.with_titlebar(elem, window, cx)
    }
}

fn truncate(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}
