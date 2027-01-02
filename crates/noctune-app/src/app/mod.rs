mod actions;
mod ai_playlist;
mod auth;
mod connect_ui;
mod debug_hud;
mod detail;
mod eq;
mod fullscreen;
mod home;
mod image_cache;
mod launch_motion;
mod library;
mod liquid_glass;
mod liquid_glass_views;
mod lyrics;
mod mobile_hub;
mod modules;
mod news;
mod overlays;
mod player_bar;
mod power_bar;
mod profile;
mod right_panel;
mod settings;
mod settings_motion;
mod settings_selection_motion;
mod sidebar;
mod stats;
mod tracks;
mod types;
mod wave;

pub use types::{CollectionTab, Page, RightTab, SearchTab};
use types::*;

use crate::icons::{icon, Icon};
use crate::theme::{self};
use crate::widgets::soft_card_shadow;
use gpui::{
    canvas, div, fill, img, linear_color_stop, linear_gradient, point, prelude::*, px, relative,
    rgb, rgba, size, Bounds, Context, FocusHandle, FontWeight, Hsla, MouseButton,
    NavigationDirection, ObjectFit, PathBuilder, Pixels, SharedString, Window,
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use noctune_api::{
    load_saved_auth, AccountStatus, Album, AlbumWithTracks, ArtistBriefInfo, Pager, Playlist,
    PlusInfo, RotorLastWave, RotorStationItem, SearchResponse, Track, TrackCreditItem, TrackLyrics,
    UserAccount, WaveSettingsResponse,
};
use noctune_core::{
    updater, BpmBand, CombineMode, CoreNotification, EnergyArc, GeneratedAiPlaylist,
    HolidayTreeArtist, ListeningStatsReport, PlayerCore, PlayerUiState, UnifiedSearchResponse,
};

/// Snow updates belong to the window, outside the cached player subtree.
/// A player notification still invalidates its own controls and animations.
pub struct PlayerWindow {
    player: gpui::Entity<NoctuneApp>,
    snow_start: Instant,
    glass_launch: Option<launch_motion::LaunchMotion>,
}

impl PlayerWindow {
    pub fn new(player: gpui::Entity<NoctuneApp>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let player_vis = player.clone();
        cx.observe_window_visibility(window, move |this, visibility, _, cx| {
            if !visibility.is_visible() {
                if let Some(motion) = this.glass_launch.as_mut() {
                    motion.pause();
                }
                player_vis.update(cx, |app, cx| {
                    app.core.set_spectrum_ui_active(false);
                    app.frame_pending = false;
                    app.ambient_frame_task = None;
                    if let Some(hud) = app.debug_hud.as_ref() {
                        hud.update(cx, |hud, cx| {
                            hud.on_hidden();
                            cx.notify();
                        });
                    }
                    cx.notify();
                });
            } else {
                player_vis.update(cx, |_, cx| cx.notify());
            }
            cx.notify();
        })
        .detach();
        let player_disp = player.clone();
        cx.observe_window_display(window, move |_, _, cx| {
            player_disp.update(cx, |_, cx| cx.notify());
            cx.notify();
        })
        .detach();
        let player_hud = player.clone();
        let mut last_hud_toggle: Option<Instant> = None;
        cx.intercept_keystrokes(move |ev, window, cx| {
            if debug_hud::is_debug_hud_shortcut(&ev.keystroke) {
                cx.stop_propagation();
                if last_hud_toggle.is_none_or(|t| t.elapsed() >= Duration::from_millis(180)) {
                    last_hud_toggle = Some(Instant::now());
                    player_hud.update(cx, |app, cx| app.toggle_debug_hud_synced(window, cx));
                }
            }
        })
        .detach();
        let glass_launch = player
            .read(cx)
            .is_liquid_glass()
            .then(launch_motion::LaunchMotion::default);
        Self {
            player,
            snow_start: Instant::now(),
            glass_launch,
        }
    }
}

impl Render for PlayerWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (top, snow_visible, rage, scares) = {
            let player = self.player.read(cx);
            (
                player.top_inset(),
                player.snow_visible,
                player.garland.cat_rage(),
                player.garland.cat_scare_count(),
            )
        };
        let enraged = !matches!(rage, crate::garland::CatRage::Calm);
        let root = div().relative().size_full();
        // GPUI replays ordinary hitboxes from a cached view, but it registers
        // native window controls only during paint. Keep them outside the cache.
        // The bulbs and cat occlude the drag area where they are interactive.
        #[cfg(windows)]
        let root = root.child(crate::desktop::drag_area(top));
        let root = if snow_visible {
            let root = if enraged {
                // Skip view caching only during cat rage shatter animation; GPUI's Scene::replay
                // replays GlassBackdrop primitives identically when cached.
                root.child(self.player.clone())
            } else {
                root.child(
                    self.player
                        .clone()
                        .cached(gpui::StyleRefinement::default().size_full()),
                )
            };
            root.when(window.is_visible(), |d| {
                d.child(crate::snow::render_snowfall(self.snow_start, top))
            })
        } else {
            root.child(self.player.clone())
        };
        // Animate above the cached player without waiting for network or blocking input.
        let visible = window.is_visible();
        let launch = match self.glass_launch.as_mut() {
            Some(motion) => motion.sample(Instant::now(), visible, cx.reduce_motion()),
            None => (self.snow_start.elapsed().as_secs_f32() / 0.72).min(1.0),
        };
        let root = root.when(launch < 1.0, |d| {
            if visible {
                window.request_animation_frame();
            }
            let fade = 1.0 - theme::smoothstep(launch);
            d.child(div().absolute().inset_0().flex().flex_col().items_center().justify_center()
                .bg(theme::with_alpha(theme::bg_outer(), fade))
                .child(div().flex().items_center().gap_3().pb(px(14. * fade))
                    .opacity(fade)
                    .child(icon(Icon::Wave, 38., theme::accent_gold()))
                    .child(div().text_3xl().font_weight(FontWeight::BOLD)
                        .text_color(theme::text_primary()).child("Noctune"))))
        });
        // Render cat rage overlay ABOVE snowfall (and below Windows caption controls).
        let root = root.when_some(
            NoctuneApp::render_cat_rage_overlay_for(rage, scares, self.player.clone()),
            |d, overlay| d.child(overlay),
        );
        #[cfg(windows)]
        let root = root.child(crate::desktop::window_buttons(window.is_maximized()));
        let hud = self.player.read(cx).debug_hud.clone();
        root.when_some(hud, |d, hud| d.child(hud))
    }
}

pub struct NoctuneApp {
    debug_hud: Option<gpui::Entity<debug_hud::DebugHud>>,
    debug_hud_open_shadow: bool,
    pending_debug_hud_sync: Option<bool>,
    core: Arc<PlayerCore>,
    rt: Arc<tokio::runtime::Runtime>,
    ui: PlayerUiState,
    focus_handle: FocusHandle,

    // Auth (Native Yandex Magic QR + Device Flow + token fallback + YouTube Music mode)
    auth_required: bool,
    auth_busy: bool,
    auth_provider_mode: noctune_core::MusicProviderMode,
    token_input: String,
    auth_error: Option<String>,
    auth_tab: auth::AuthTab,
    auth_qr: Option<auth::MagicQrUiState>,
    auth_device: Option<auth::DeviceAuthState>,
    auth_flow_loading: bool,
    auth_epoch: u64,

    // Navigation & Layout (Spotify 3-pane Bento)
    page: Page,
    back_stack: Vec<HistoryEntry>,
    forward_stack: Vec<HistoryEntry>,
    trackpad_nav: TrackpadNavGesture,
    right_open: bool,
    right_tab: RightTab,
    right_scroll_offsets: HashMap<RightTab, f32>,
    fullscreen: bool,
    sidebar_collapsed: bool,
    sidebar_collapse: f32,
    last_window_layout_mode: Option<noctune_cache::LayoutMode>,
    last_window_glass_material: Option<noctune_cache::GlassMaterialMode>,
    sidebar_filter: SidebarFilter,
    context_menu: Option<TrackContextMenu>,
    lib_context_menu: Option<LibraryContextMenu>,
    artist_context_menu: Option<ArtistContextMenu>,
    folder_popover: Option<FolderPopover>,
    folder_context_menu: Option<FolderContextMenu>,
    connect_popover: Option<ConnectPopover>,
    input_modal: Option<InputModal>,
    modal_input: String,
    playlist_picker_track: Option<Track>,
    active_field: ActiveField,

    // Data
    landing_blocks: Vec<HomeBlock>,
    landing_loaded: bool,
    landing_fetched_at: Option<Instant>,
    landing_refreshing: bool,
    new_releases_filter: ReleaseFilter,
    new_releases_expanded: bool,
    wave_settings: Option<WaveSettingsResponse>,
    rotor_stations: Vec<RotorStationItem>,
    rotor_dashboard: Vec<RotorStationItem>,
    rotor_last_wave: Option<RotorLastWave>,
    rotor_catalog_loaded: bool,
    yt_wave_sections: Vec<noctune_core::YtMoodGenreSection>,
    yt_wave_mixes: Vec<Playlist>,
    yt_wave_hub_loaded: bool,
    yt_wave_hub_loading: bool,
    yt_wave_active_category: Option<(String, String, String)>,
    yt_wave_category_shelves: Vec<noctune_core::YtHomeShelf>,
    yt_wave_category_loading: bool,
    yt_wave_category_error: Option<String>,
    wave_presets_tab: WavePresetsTab,
    wave_catalog_tab: WaveCatalogTab,
    wave_station_search: String,
    multivibe_join_input: String,
    wave_base_seed: Option<(String, String)>,
    selected_wave_seeds: HashSet<String>,
    // Native AI Playlist Studio
    ai_pl_prompt: String,
    ai_pl_genre_query: String,
    ai_pl_pinned_seeds: Vec<(String, String)>,
    ai_pl_title_input: String,
    ai_pl_count: usize,
    ai_pl_familiarity: u8,
    ai_pl_bpm: BpmBand,
    ai_pl_arc: EnergyArc,
    ai_pl_ai_reduced: bool,
    ai_pl_allow_explicit: bool,
    ai_pl_anchor_current: bool,
    ai_pl_generating: bool,
    ai_pl_saving: bool,
    ai_pl_title_dirty: bool,
    ai_pl_params_dirty: bool,
    ai_pl_saved_playlist: Option<(u64, u64)>,
    ai_pl_pinned_track_ids: HashSet<String>,
    ai_pl_error: Option<String>,
    ai_pl_result: Option<GeneratedAiPlaylist>,
    active_wave_preset_id: Option<String>,
    active_wave_seeds: Vec<String>,
    active_wave_title: String,
    active_wave_subtitle: String,
    active_wave_cover: Option<String>,
    search_query: String,
    search_tab: SearchTab,
    search_result: Option<SearchResponse>,
    search_page: u32,
    search_exhausted: bool,
    search_loading: bool,
    search_loading_more: bool,
    search_error: Option<String>,
    artist_detail: Option<ArtistBriefInfo>,
    artist_fetched_at: Option<Instant>,
    artist_refreshing: bool,
    artist_album_sort: ArtistAlbumSort,
    artist_album_filter: ReleaseFilter,
    artist_albums_loading: bool,
    artist_popular_albums: Vec<Album>,
    artist_popular_pager: Option<Pager>,
    artist_popular_loaded: bool,
    artist_popular_loading: bool,
    album_detail: Option<AlbumWithTracks>,
    playlist_detail: Option<Playlist>,
    playlist_rename_input: String,
    detail_loading: bool,
    detail_error: Option<String>,
    landing_error: Option<String>,

    // Collection
    likes_filter: String,
    playlist_filter: String,
    offline_filter: String,
    playlist_picker_new_name: String,
    creating_playlist: bool,
    new_playlist_name: String,

    // Lyrics
    lyrics: Option<TrackLyrics>,
    lyrics_track_id: Option<String>,
    lyrics_error: Option<String>,

    // Local cover path + ambient color cache (GPUI renders PathBuf natively on GPU!)
    cover_cache: gpui::Entity<image_cache::LruImageCache>,
    cover_paths: HashMap<String, PathBuf>,
    cover_path_order: VecDeque<String>,
    cover_ambients: HashMap<String, Hsla>,
    sampling_ambients: HashSet<String>,
    requested_covers: RefCell<HashSet<String>>,
    requested_cover_at: RefCell<HashMap<String, (Instant, u8)>>,
    pending_covers: RefCell<Vec<String>>,

    // UI Scaling & Resizable Panel Layout
    scale_preview: Option<f32>,
    eq_expanded: bool,
    scroll_drag: Option<(f32, f32)>,
    ui_scale: f32,
    applied_rem_scale: f32,
    sidebar_width: f32,
    right_panel_width: f32,
    viewport_w: f32,
    viewport_h: f32,
    dragging_resize: Option<ResizeDrag>,

    // Animation clock shared by scrolling, karaoke and decorative motion.
    last_frame_at: Instant,
    #[cfg(windows)]
    display_clock: crate::desktop::DisplayClock,
    cached_display_hz: Option<u32>,
    anim_clock: f32,
    frame_pending: bool,
    ambient_frame_task: Option<gpui::Task<()>>,
    cache_usage: Option<(u64, u64)>,
    cache_scan: Option<gpui::Task<()>>,
    garland: crate::garland::Garland,
    fireworks: crate::fireworks::Fireworks,
    lights_visible: bool,
    snow_visible: bool,
    tree_visible: bool,
    holiday_tree_artists: Vec<HolidayTreeArtist>,
    holiday_tree_loaded: bool,
    holiday_tree_synced_after_auth: bool,
    holiday_tree_hover: Option<crate::holiday_tree::TreeHover>,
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
    departing_track: Option<Track>,
    track_direction: f32,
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
    settings_scroll: SmoothScroll,
    settings_overlay_scroll: SmoothScroll,
    home_shelf_scrolls: Vec<SmoothScrollX>,
    eq_faders_scroll: SmoothScrollX,
    lyrics_user_cooldown: f32,
    toast_text: Option<String>,
    toast_undo: Option<ToastUndoAction>,
    toast_ttl_secs: f32,
    toast_anim: f32,

    // Auto-Updater
    news: news::News,
    available_update: Option<updater::UpdateInfo>,
    available_prerelease: Option<updater::UpdateInfo>,
    prerelease_checking: bool,
    prerelease_installing: bool,
    prerelease_status_msg: Option<String>,
    beta_consent_open: bool,
    update_banner_dismissed_ver: Option<String>,
    last_notified_update_ver: Option<String>,
    update_checking: bool,
    update_progress: Option<f32>,
    update_status_msg: Option<String>,
    // Noctune Connect v2
    connect_device_name_input: String,
    connect_relay_url_input: String,
    connect_spake_code_input: String,
    connect_pair_uri_input: String,
    // Zero-cost Cloud Sync (WebDAV / Yandex.Disk + Nostr NIP-78 E2EE)
    sync_backend: noctune_cache::CloudSyncBackend,
    sync_auto: bool,
    sync_profile: bool,
    sync_yt_auth: bool,
    sync_webdav_url: String,
    sync_webdav_user: String,
    sync_webdav_pass: String,
    sync_webdav_dir: String,
    sync_nostr_key: String,
    sync_show_secret: bool,
    sync_show_qr: bool,
    jam_show_qr: bool,
    // Spicetify-inspired Noctune Modules Pack (19 modules)
    power_bar_open: bool,
    power_bar_query: String,
    power_bar_selected: usize,
    stats_days: Option<i64>,
    stats_report: Option<ListeningStatsReport>,
    stats_loading: bool,
    stats_resolved_tracks: HashMap<String, Track>,
    track_credits_id: Option<String>,
    track_credits: Vec<TrackCreditItem>,
    lyrics_translate_enabled: bool,
    lyrics_translations_track_id: Option<String>,
    lyrics_translations: Vec<String>,
    lyrics_translating: bool,
    pip_snapshot: Arc<std::sync::RwLock<crate::lyrics_pip::PipLyricsSnapshot>>,
    pip_window: Option<gpui::WindowHandle<crate::lyrics_pip::PipLyricsView>>,
    track_sort: TrackSortMode,
    track_sort_asc: bool,
    track_tag_filter: Option<String>,
    module_wled_input: String,
    module_ha_url_input: String,
    module_ha_token_input: String,
    module_ha_entity_input: String,
    module_jam_url_input: String,
    module_backup_path_input: String,
    module_uncensor_manifest_input: String,
    combine_pl_a: Option<(u64, u64)>,
    combine_pl_b: Option<(u64, u64)>,
    combine_mode: CombineMode,
    combine_title_input: String,
    modules_tab: ModulesTab,
    expanded_module: Option<&'static str>,
    pending_uncensor_manifest: Option<(String, String)>,
    np_speed_expanded: bool,
    visualizer_state: crate::visualizer::VisualizerState,
    visualizer_dock_open: bool,
    power_bar_scroll: gpui::ScrollHandle,
    confirm_delete_playlist: Option<(u64, u64)>,
    confirm_delete_preset: Option<String>,
    confirm_exit_multivibe: Option<String>,
    confirm_delete_folder: Option<String>,
    confirm_reset_eq: bool,
    confirm_clear_offline: bool,
    confirm_import_backup: bool,
    confirm_logout: bool,
    confirm_yt_logout: bool,
    settings_open: bool,
    settings_motion: settings_motion::SettingsMotion<SettingsOverlay>,
    settings_anchor: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    settings_overlay: Option<SettingsOverlay>,
    settings_search: String,
    connect_sheet_anim: f32,
    connect_pair_anim: f32,
    settings_connect_sheet_tab: ConnectSheetTab,
    settings_connect_pair_tab: ConnectPairTab,
    input_select_all: bool,
    profile_refreshing: bool,
    track_credits_loading: bool,
    stream_widget: Option<crate::stream_widget::StreamWidget>,
    pub(crate) yt_versions_modal: Option<YtVersionsModalState>,
    pub(crate) yt_import_modal_open: bool,
    pub(crate) yt_import_url_buf: String,
    pub(crate) yt_import_busy: bool,
    pub(crate) yt_import_error: Option<String>,
    pub(crate) yt_proxy_buf: String,
    pub(crate) yt_cookie_buf: String,
    pub(crate) yt_gateway_port_buf: String,
    pub(crate) yt_check_busy: bool,
    pub(crate) yt_check_started_at: Option<Instant>,
    pub(crate) yt_last_rtt_ms: Option<u32>,
    pub(crate) yt_status_text: String,
    pub(crate) yt_detected_browsers: Vec<noctune_core::DetectedBrowser>,
    pub(crate) yt_auth_busy: bool,
    pub(crate) yt_auth_status_msg: Option<String>,
    pub(crate) yt_auth_error: Option<String>,
    pub(crate) yt_auth_show_manual: bool,
    pub(crate) yt_auth_show_qr: bool,
    pub(crate) yt_library_sync_busy: bool,
    pub(crate) unified_search: Option<UnifiedSearchResponse>,
}


impl NoctuneApp {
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
        let init_provider_mode = ui.settings.effective_provider_mode();
        let saved_auth = load_saved_auth();
        let start_auth_required =
            !init_provider_mode.is_youtube_only() && ui.account.is_none() && saved_auth.is_none();
        if !init_provider_mode.is_youtube_only()
            && ui.account.is_none()
            && let Some(saved) = saved_auth {
                ui.auth_method = if saved.x_token.is_some() {
                    "QR-код (Яндекс ID)"
                } else if saved.refresh_token.is_some() {
                    "OAuth (автообновление)"
                } else {
                    "OAuth-токен"
                }
                .to_string();
                ui.token_expires_at = saved.expires_at;
                ui.account = Some(AccountStatus {
                    account: UserAccount {
                        uid: saved.uid,
                        login: saved.login,
                        ..Default::default()
                    },
                    // Wait for real API reply before claiming Plus is active.
                    plus: PlusInfo {
                        has_plus: false,
                        ..Default::default()
                    },
                    avatar_id: saved.avatar_id,
                    ..Default::default()
                });
            }

        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        let restored_pos = ui.position_secs;
        let restored_wave_seeds = ui.wave_seeds.clone();
        let restored_wave_title = ui.wave_title.clone();

        let today = chrono::Local::now().date_naive();
        let lights_visible = ui.settings.show_holiday_lights(today);
        let snow_visible = ui.settings.show_holiday_snow(today);
        let tree_visible = ui.settings.show_holiday_tree(today);
        let init_wled = ui.settings.modules.wled_url.clone();
        let init_ha_url = ui.settings.modules.ha_url.clone();
        let init_ha_token = ui.settings.modules.ha_token.clone();
        let init_ha_entity = ui.settings.modules.ha_entity.clone();
        let init_jam_url = ui.settings.modules.jam_last_url.clone();
        let init_viz_dock = ui.settings.modules.visualizer;
        let init_sync = core.cloud_sync_config();
        let init_connect_name = ui.connect.self_device_name.clone();
        let init_connect_url = ui.connect.private_relay_url.clone();
        let init_yt_proxy = ui.settings.yt_music.proxy_url.clone();
        let init_yt_cookie = ui.settings.yt_music.cookie_header.clone();
        let init_yt_port = ui.settings.yt_music.lan_gateway_port.to_string();
        let init_yt_status = if ui.yt_transport_status_text.is_empty() {
            ui.yt_transport_status.ui_label()
        } else {
            ui.yt_transport_status_text.clone()
        };
        let init_unified_search = ui.unified_search.clone();
        let sidebar_collapsed = ui.settings.desktop_sidebar_collapsed;
        let cover_cache = image_cache::LruImageCache::new(cx);
        core.set_spectrum_ui_active(lights_visible || init_viz_dock);
        let mut app = Self {
            debug_hud: None,
            debug_hud_open_shadow: false,
            pending_debug_hud_sync: None,
            core: core.clone(),
            rt: rt.clone(),
            ui,
            focus_handle,
            auth_required: start_auth_required,
            auth_busy: !init_provider_mode.is_youtube_only() && !start_auth_required,
            auth_provider_mode: init_provider_mode,
            token_input: String::new(),
            auth_error: None,
            auth_tab: auth::AuthTab::Qr,
            auth_qr: None,
            auth_device: None,
            auth_flow_loading: false,
            auth_epoch: 0,
            page: Page::Home,
            back_stack: Vec::new(),
            forward_stack: Vec::new(),
            trackpad_nav: TrackpadNavGesture::new(),
            right_open: true,
            right_tab: RightTab::NowPlaying,
            right_scroll_offsets: HashMap::new(),
            fullscreen: false,
            sidebar_collapsed,
            sidebar_collapse: if sidebar_collapsed { 1.0 } else { 0.0 },
            last_window_layout_mode: None,
            last_window_glass_material: None,
            sidebar_filter: SidebarFilter::Playlists,
            context_menu: None,
            lib_context_menu: None,
            artist_context_menu: None,
            folder_popover: None,
            folder_context_menu: None,
            connect_popover: None,
            input_modal: None,
            modal_input: String::new(),
            playlist_picker_track: None,
            active_field: ActiveField::None,
            landing_blocks: Vec::new(),
            landing_loaded: false,
            landing_fetched_at: None,
            landing_refreshing: false,
            new_releases_filter: ReleaseFilter::All,
            new_releases_expanded: false,
            wave_settings: None,
            rotor_stations: Vec::new(),
            rotor_dashboard: Vec::new(),
            rotor_last_wave: None,
            rotor_catalog_loaded: false,
            yt_wave_sections: Vec::new(),
            yt_wave_mixes: Vec::new(),
            yt_wave_hub_loaded: false,
            yt_wave_hub_loading: false,
            yt_wave_active_category: None,
            yt_wave_category_shelves: Vec::new(),
            yt_wave_category_loading: false,
            yt_wave_category_error: None,
            wave_presets_tab: WavePresetsTab::Saved,
            wave_catalog_tab: WaveCatalogTab::Dashboard,
            wave_station_search: String::new(),
            multivibe_join_input: String::new(),
            wave_base_seed: None,
            selected_wave_seeds: HashSet::new(),
            ai_pl_prompt: String::new(),
            ai_pl_genre_query: String::new(),
            ai_pl_pinned_seeds: Vec::new(),
            ai_pl_title_input: String::new(),
            ai_pl_count: 25,
            ai_pl_familiarity: 35,
            ai_pl_bpm: BpmBand::Any,
            ai_pl_arc: EnergyArc::Wave,
            ai_pl_ai_reduced: true,
            ai_pl_allow_explicit: true,
            ai_pl_anchor_current: false,
            ai_pl_generating: false,
            ai_pl_saving: false,
            ai_pl_title_dirty: false,
            ai_pl_params_dirty: false,
            ai_pl_saved_playlist: None,
            ai_pl_pinned_track_ids: HashSet::new(),
            ai_pl_error: None,
            ai_pl_result: None,
            active_wave_preset_id: None,
            active_wave_seeds: restored_wave_seeds,
            active_wave_title: restored_wave_title,
            active_wave_subtitle: String::new(),
            active_wave_cover: None,
            search_query: String::new(),
            search_tab: SearchTab::All,
            search_result: None,
            search_page: 0,
            search_exhausted: false,
            search_loading: false,
            search_loading_more: false,
            search_error: None,
            artist_detail: None,
            artist_fetched_at: None,
            artist_refreshing: false,
            artist_album_sort: ArtistAlbumSort::Newest,
            artist_album_filter: ReleaseFilter::All,
            artist_albums_loading: false,
            artist_popular_albums: Vec::new(),
            artist_popular_pager: None,
            artist_popular_loaded: false,
            artist_popular_loading: false,
            album_detail: None,
            playlist_detail: None,
            playlist_rename_input: String::new(),
            detail_loading: false,
            detail_error: None,
            landing_error: None,
            likes_filter: String::new(),
            playlist_filter: String::new(),
            offline_filter: String::new(),
            playlist_picker_new_name: String::new(),
            creating_playlist: false,
            new_playlist_name: String::new(),
            lyrics: None,
            lyrics_track_id: None,
            lyrics_error: None,
            cover_cache,
            cover_paths: HashMap::new(),
            cover_path_order: VecDeque::new(),
            cover_ambients: HashMap::new(),
            sampling_ambients: HashSet::new(),
            requested_covers: RefCell::new(HashSet::new()),
            requested_cover_at: RefCell::new(HashMap::new()),
            pending_covers: RefCell::new(Vec::new()),
            scale_preview: None,
            eq_expanded: false,
            scroll_drag: None,
            ui_scale: core.state.read().settings.ui_scale.clamp(0.75, 1.50),
            applied_rem_scale: -1.0,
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
            #[cfg(windows)]
            display_clock: Default::default(),
            cached_display_hz: None,
            anim_clock: 0.0,
            frame_pending: false,
            ambient_frame_task: None,
            cache_usage: None,
            cache_scan: None,
            garland: Default::default(),
            fireworks: Default::default(),
            lights_visible,
            snow_visible,
            tree_visible,
            holiday_tree_artists: Vec::new(),
            holiday_tree_loaded: false,
            holiday_tree_synced_after_auth: false,
            holiday_tree_hover: None,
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
            departing_track: None,
            track_direction: 0.0,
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
            settings_scroll: SmoothScroll::new(),
            settings_overlay_scroll: SmoothScroll::new(),
            home_shelf_scrolls: Vec::new(),
            eq_faders_scroll: SmoothScrollX::new(),
            lyrics_user_cooldown: 0.0,
            toast_text: None,
            toast_undo: None,
            toast_ttl_secs: 0.0,
            toast_anim: 0.0,
            news: news::News::default(),
            available_update: None,
            available_prerelease: None,
            prerelease_checking: false,
            prerelease_installing: false,
            prerelease_status_msg: None,
            beta_consent_open: false,
            update_banner_dismissed_ver: None,
            last_notified_update_ver: None,
            update_checking: false,
            update_progress: None,
            update_status_msg: None,
            connect_device_name_input: init_connect_name,
            connect_relay_url_input: init_connect_url,
            connect_spake_code_input: String::new(),
            connect_pair_uri_input: String::new(),
            sync_backend: init_sync.backend,
            sync_auto: init_sync.auto_sync,
            sync_profile: init_sync.sync_profile,
            sync_yt_auth: init_sync.sync_yt_auth,
            sync_webdav_url: init_sync.webdav_url,
            sync_webdav_user: init_sync.webdav_username,
            sync_webdav_pass: init_sync.webdav_password,
            sync_webdav_dir: init_sync.webdav_remote_dir,
            sync_nostr_key: init_sync.nostr_sync_key,
            sync_show_secret: false,
            sync_show_qr: false,
            jam_show_qr: false,
            power_bar_open: false,
            power_bar_query: String::new(),
            power_bar_selected: 0,
            stats_days: Some(30),
            stats_report: None,
            stats_loading: false,
            stats_resolved_tracks: HashMap::new(),
            track_credits_id: None,
            track_credits: Vec::new(),
            lyrics_translate_enabled: false,
            lyrics_translations_track_id: None,
            lyrics_translations: Vec::new(),
            lyrics_translating: false,
            pip_snapshot: Arc::new(std::sync::RwLock::new(
                crate::lyrics_pip::PipLyricsSnapshot::default(),
            )),
            pip_window: None,
            track_sort: TrackSortMode::Default,
            track_sort_asc: true,
            track_tag_filter: None,
            module_wled_input: init_wled,
            module_ha_url_input: init_ha_url,
            module_ha_token_input: init_ha_token,
            module_ha_entity_input: init_ha_entity,
            module_jam_url_input: init_jam_url,
            module_backup_path_input: String::new(),
            module_uncensor_manifest_input: String::new(),
            combine_pl_a: None,
            combine_pl_b: None,
            combine_mode: CombineMode::Union,
            combine_title_input: String::new(),
            modules_tab: ModulesTab::All,
            expanded_module: None,
            pending_uncensor_manifest: None,
            np_speed_expanded: false,
            visualizer_state: crate::visualizer::VisualizerState::default(),
            visualizer_dock_open: init_viz_dock,
            power_bar_scroll: gpui::ScrollHandle::new(),
            confirm_delete_playlist: None,
            confirm_delete_preset: None,
            confirm_exit_multivibe: None,
            confirm_delete_folder: None,
            confirm_reset_eq: false,
            confirm_clear_offline: false,
            confirm_import_backup: false,
            confirm_logout: false,
            confirm_yt_logout: false,
            settings_open: false,
            settings_motion: Default::default(),
            settings_anchor: Default::default(),
            settings_overlay: None,
            settings_search: String::new(),
            connect_sheet_anim: 1.0,
            connect_pair_anim: 1.0,
            settings_connect_sheet_tab: ConnectSheetTab::Pair,
            settings_connect_pair_tab: ConnectPairTab::Qr,
            input_select_all: false,
            profile_refreshing: false,
            track_credits_loading: false,
            stream_widget: None,
            yt_versions_modal: None,
            yt_import_modal_open: false,
            yt_import_url_buf: String::new(),
            yt_import_busy: false,
            yt_import_error: None,
            yt_proxy_buf: init_yt_proxy,
            yt_cookie_buf: init_yt_cookie,
            yt_gateway_port_buf: init_yt_port,
            yt_check_busy: false,
            yt_check_started_at: None,
            yt_last_rtt_ms: None,
            yt_status_text: init_yt_status,
            yt_detected_browsers: noctune_core::detect_installed_browsers(),
            yt_auth_busy: false,
            yt_auth_status_msg: None,
            yt_auth_error: None,
            yt_auth_show_manual: false,
            yt_auth_show_qr: false,
            yt_library_sync_busy: false,
            unified_search: init_unified_search,
        };

        let init_layout_mode = app.ui.settings.layout_mode;
        app.sync_window_background_appearance(init_layout_mode, window);

        if app.ui.settings.modules.debug_hud {
            app.toggle_debug_hud_synced(window, cx);
        }
        if app.ui.settings.stream_widget_enabled {
            app.set_stream_widget_enabled(true, cx);
        }
        if app.ui.settings.beta_updates_enabled {
            app.check_prereleases(cx);
        }
        if app.tree_visible && !app.auth_required && app.page == Page::Home {
            app.core
                .load_holiday_tree_artists(crate::holiday_tree::MAX_ORNAMENTS);
        }

        if app.auth_required && !app.auth_provider_mode.is_youtube_only() {
            app.start_active_auth_flow(false, cx);
        }

        // Covers are fetched lazily on demand by `cover_img()` for only what is actually visible.
        // Unified session bootstrap (handles YoutubeOnly mode without Yandex auth, or restores Yandex session).
        {
            let c = core.clone();
            rt.spawn(async move {
                c.bootstrap_session().await;
            });
        }

        // Silent background GitHub Releases update loop: checks 4s after launch, retries up to
        // 3 times after 90s on transient network/403/pending-build states, then checks every 3h.
        {
            let c_upd = core.clone();
            rt.spawn(async move {
                tokio::time::sleep(Duration::from_secs(4)).await;
                let mut quick_retries = 0u8;
                loop {
                    let retry_soon = c_upd.check_for_updates(true).await;
                    let delay = if retry_soon && quick_retries < 3 {
                        quick_retries += 1;
                        Duration::from_secs(90)
                    } else {
                        quick_retries = 0;
                        Duration::from_secs(3 * 60 * 60)
                    };
                    tokio::time::sleep(delay).await;
                }
            });
        }

        // Background Cloud Sync loop (WebDAV / Yandex.Disk + Nostr NIP-78 E2EE):
        // initial sync 10s after launch, then incremental sync every 60s when dirty or every 10m.
        {
            let c_sync = core.clone();
            rt.spawn(async move {
                tokio::time::sleep(Duration::from_secs(10)).await;
                let mut idle_ticks = 0u32;
                let cfg0 = c_sync.cloud_sync_config();
                if cfg0.auto_sync && cfg0.is_configured() {
                    c_sync.run_cloud_sync(true).await;
                }
                loop {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    idle_ticks += 1;
                    let cfg = c_sync.cloud_sync_config();
                    if cfg.auto_sync
                        && cfg.is_configured()
                        && (c_sync.is_sync_dirty() || idle_ticks >= 10)
                    {
                        idle_ticks = 0;
                        c_sync.run_cloud_sync(true).await;
                    }
                }
            });
        }

        // Lightweight background Core Sync Loop (80ms) — strictly for notifications & audio telemetry.
        // All animations & smooth scrolling run at NATIVE MONITOR VSYNC HZ via `window.request_animation_frame()`!
        let mut last_playing = app.ui.is_playing;
        let mut last_track_id: Option<String> = app.ui.current_track.as_ref().map(|t| t.id.clone());
        let mut last_vol_pct = volume_to_pct(app.ui.volume);
        let mut last_queue_len = app.ui.queue.len();
        let mut last_queue_rev = app.ui.queue_revision;
        cx.spawn(async move |this, cx| {
            #[cfg(all(target_os = "linux", target_env = "gnu"))]
            let mut last_tick = Instant::now();
            let mut last_calendar_check = Instant::now();
            let mut passive_tick_count: u32 = 0;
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
                    let library_notif = notifs.iter().any(|n| {
                        matches!(
                            n,
                            CoreNotification::LibraryUpdated
                                | CoreNotification::AuthReady(_)
                                | CoreNotification::AccountUpdated(_)
                                | CoreNotification::YnisonUpdated(_)
                        )
                    });
                    let has_cloud_sync_notif = notifs
                        .iter()
                        .any(|n| matches!(n, CoreNotification::CloudSyncUpdated(_)));
                    let prev_cloud_syncing = this.ui.cloud_sync.syncing;

                    // 1. Sync authoritative core state BEFORE processing notifications so
                    // CoverReady / TrackCreditsLoaded always observe the new `current_track` & `account`.
                    let snap = this.core.state.read();
                    let cur_id = snap.current_track.as_ref().map(|t| t.id.clone());
                    let vol_pct = volume_to_pct(snap.volume);
                    let qlen = snap.queue.len();
                    let qrev = snap.queue_revision;
                    let playing = snap.is_playing;

                    let track_changed = cur_id != last_track_id;
                    let current_track_updated = snap.current_track != this.ui.current_track;
                    if track_changed {
                        this.departing_track = this.ui.current_track.clone()
                            .filter(|old| cur_id.as_ref().is_some_and(|id| id != &old.id));
                        this.track_direction = match snap.queue_index as i64 - this.ui.queue_index as i64 {
                            -1 => -1.0,
                            1 => 1.0,
                            _ => 0.0,
                        };
                    }
                    let wave_params_changed =
                        snap.wave_track_params.len() != this.ui.wave_track_params.len()
                            || (track_changed
                                && cur_id.as_deref().is_some_and(|id| {
                                    snap.wave_track_params.get(id).and_then(|p| p.bpm)
                                        != this.ui.wave_track_params.get(id).and_then(|p| p.bpm)
                                }));
                    let library_changed = library_notif
                        || snap.liked_ids.len() != this.ui.liked_ids.len()
                        || snap.disliked_ids.len() != this.ui.disliked_ids.len()
                        || snap.liked_tracks.len() != this.ui.liked_tracks.len()
                        || snap.liked_albums.len() != this.ui.liked_albums.len()
                        || snap.liked_artists.len() != this.ui.liked_artists.len()
                        || snap.playlists.len() != this.ui.playlists.len()
                        || snap.offline_ids.len() != this.ui.offline_ids.len()
                        || snap.unavailable_track_ids.len() != this.ui.unavailable_track_ids.len()
                        || snap.history_tracks.len() != this.ui.history_tracks.len();
                    let queue_changed = qlen != last_queue_len
                        || qrev != last_queue_rev
                        || snap.queue_index != this.ui.queue_index
                        || track_changed;

                    let mut connect_changed = false;
                    if library_changed {
                        let prev_unified = this.unified_search.clone();
                        let debug_hud_changed =
                            snap.settings.modules.debug_hud != this.ui.settings.modules.debug_hud;
                        this.ui = snap.clone();
                        if debug_hud_changed {
                            this.pending_debug_hud_sync = Some(this.ui.settings.modules.debug_hud);
                        }
                        if !this.ui.yt_transport_status_text.is_empty() {
                            this.yt_status_text = this.ui.yt_transport_status_text.clone();
                        }
                        if !this.search_loading
                            || snap
                                .unified_search
                                .as_ref()
                                .is_some_and(|u| u.query == this.search_query.trim())
                        {
                            this.unified_search = this.ui.unified_search.clone();
                        } else {
                            this.unified_search = prev_unified;
                        }
                        connect_changed = true;
                        last_playing = playing;
                        last_track_id = cur_id.clone();
                        last_vol_pct = vol_pct;
                        last_queue_len = qlen;
                        last_queue_rev = qrev;
                        dirty = true;
                    } else if playing != last_playing
                        || track_changed
                        || current_track_updated
                        || wave_params_changed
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
                        || snap.wave_generative_active != this.ui.wave_generative_active
                        || snap.wave_feedback_count != this.ui.wave_feedback_count
                        || snap.wave_incognito != this.ui.wave_incognito
                        || snap.wave_ai_reduced != this.ui.wave_ai_reduced
                        || snap.wave_title != this.ui.wave_title
                        || snap.wave_seeds != this.ui.wave_seeds
                        || snap.wave_session_id != this.ui.wave_session_id
                        || snap.multivibe_rooms != this.ui.multivibe_rooms
                        || snap.quality_badge != this.ui.quality_badge
                        || (snap.duration_secs - this.ui.duration_secs).abs() > 0.05
                        || (snap.playback_speed - this.ui.playback_speed).abs() > 0.005
                        || (snap.pitch_semitones - this.ui.pitch_semitones).abs() > 0.05
                        || snap.ab_loop_a != this.ui.ab_loop_a
                        || snap.ab_loop_b != this.ui.ab_loop_b
                        || snap.sleep_timer_end_ts != this.ui.sleep_timer_end_ts
                        || snap.sleep_after_current != this.ui.sleep_after_current
                        || snap.jam != this.ui.jam
                        || snap.connect != this.ui.connect
                        || snap.track_tags != this.ui.track_tags
                        || snap.track_ratings != this.ui.track_ratings
                        || snap.offline_tracks != this.ui.offline_tracks
                        || snap.current_track_uncensor_badge != this.ui.current_track_uncensor_badge
                        || snap.uncensor_manifest_count != this.ui.uncensor_manifest_count
                        || snap.uncensor_manifest_albums_count != this.ui.uncensor_manifest_albums_count
                        || snap.uncensor_manifest_lyrics_count != this.ui.uncensor_manifest_lyrics_count
                        || snap.uncensor_manifest_statuses != this.ui.uncensor_manifest_statuses
                        || snap.cloud_sync != this.ui.cloud_sync
                        || snap.current_playback_origin != this.ui.current_playback_origin
                        || snap.yt_transport_status != this.ui.yt_transport_status
                        || snap.yt_transport_status_text != this.ui.yt_transport_status_text
                        || snap.settings.modules != this.ui.settings.modules
                        || snap.settings.provider_mode != this.ui.settings.provider_mode
                        || snap.settings.yt_music != this.ui.settings.yt_music
                        || snap.unified_search.as_ref().map(|u| {
                            (&u.query, &u.tracks, u.albums.len(), u.artists.len(), u.playlists.len())
                        }) != this.ui.unified_search.as_ref().map(|u| {
                            (&u.query, &u.tracks, u.albums.len(), u.artists.len(), u.playlists.len())
                        })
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
                        if wave_params_changed {
                            this.ui.wave_track_params = snap.wave_track_params.clone();
                        }
                        if snap.ai_injected_ids.len() != this.ui.ai_injected_ids.len() {
                            this.ui.ai_injected_ids = snap.ai_injected_ids.clone();
                        }
                        this.ui.repeat = snap.repeat;
                        this.ui.wave_active = snap.wave_active;
                        this.ui.wave_generative_active = snap.wave_generative_active;
                        this.ui.wave_feedback_count = snap.wave_feedback_count;
                        this.ui.wave_incognito = snap.wave_incognito;
                        this.ui.wave_ai_reduced = snap.wave_ai_reduced;
                        if snap.wave_title != this.ui.wave_title {
                            this.ui.wave_title = snap.wave_title.clone();
                        }
                        if snap.wave_seeds != this.ui.wave_seeds {
                            this.ui.wave_seeds = snap.wave_seeds.clone();
                        }
                        if snap.wave_session_id != this.ui.wave_session_id {
                            this.ui.wave_session_id = snap.wave_session_id.clone();
                        }
                        if snap.multivibe_rooms != this.ui.multivibe_rooms {
                            this.ui.multivibe_rooms = snap.multivibe_rooms.clone();
                        }
                        this.ui.queue_index = snap.queue_index;
                        if snap.quality_badge != this.ui.quality_badge {
                            this.ui.quality_badge = snap.quality_badge.clone();
                        }
                        this.ui.playback_speed = snap.playback_speed;
                        this.ui.pitch_semitones = snap.pitch_semitones;
                        this.ui.ab_loop_a = snap.ab_loop_a;
                        this.ui.ab_loop_b = snap.ab_loop_b;
                        this.ui.sleep_timer_end_ts = snap.sleep_timer_end_ts;
                        this.ui.sleep_after_current = snap.sleep_after_current;
                        if snap.jam != this.ui.jam {
                            this.ui.jam = snap.jam.clone();
                        }
                        if snap.connect != this.ui.connect {
                            this.ui.connect = snap.connect.clone();
                            connect_changed = true;
                        }
                        if snap.track_tags != this.ui.track_tags {
                            this.ui.track_tags = snap.track_tags.clone();
                        }
                        if snap.track_ratings != this.ui.track_ratings {
                            this.ui.track_ratings = snap.track_ratings.clone();
                        }
                        if snap.offline_tracks != this.ui.offline_tracks {
                            this.ui.offline_tracks = snap.offline_tracks.clone();
                        }
                        if snap.current_track_uncensor_badge != this.ui.current_track_uncensor_badge {
                            this.ui.current_track_uncensor_badge =
                                snap.current_track_uncensor_badge.clone();
                        }
                        this.ui.uncensor_manifest_count = snap.uncensor_manifest_count;
                        this.ui.uncensor_manifest_albums_count = snap.uncensor_manifest_albums_count;
                        this.ui.uncensor_manifest_lyrics_count = snap.uncensor_manifest_lyrics_count;
                        if snap.uncensor_manifest_statuses != this.ui.uncensor_manifest_statuses {
                            this.ui.uncensor_manifest_statuses =
                                snap.uncensor_manifest_statuses.clone();
                        }
                        if snap.cloud_sync != this.ui.cloud_sync {
                            this.ui.cloud_sync = snap.cloud_sync.clone();
                        }
                        this.ui.current_playback_origin = snap.current_playback_origin;
                        this.ui.yt_transport_status = snap.yt_transport_status.clone();
                        if snap.yt_transport_status_text != this.ui.yt_transport_status_text {
                            this.ui.yt_transport_status_text = snap.yt_transport_status_text.clone();
                            if !snap.yt_transport_status_text.is_empty() {
                                this.yt_status_text = snap.yt_transport_status_text.clone();
                            }
                        }
                        if snap.settings.modules != this.ui.settings.modules {
                            if snap.settings.modules.debug_hud != this.ui.settings.modules.debug_hud {
                                this.pending_debug_hud_sync = Some(snap.settings.modules.debug_hud);
                            }
                            this.ui.settings.modules = snap.settings.modules.clone();
                        }
                        if snap.settings.provider_mode != this.ui.settings.provider_mode {
                            this.ui.settings.provider_mode = snap.settings.provider_mode;
                        }
                        if snap.settings.yt_music != this.ui.settings.yt_music {
                            this.ui.settings.yt_music = snap.settings.yt_music.clone();
                        }
                        if snap.unified_search.as_ref().map(|u| {
                            (&u.query, &u.tracks, u.albums.len(), u.artists.len(), u.playlists.len())
                        }) != this.ui.unified_search.as_ref().map(|u| {
                            (&u.query, &u.tracks, u.albums.len(), u.artists.len(), u.playlists.len())
                        }) {
                            this.ui.unified_search = snap.unified_search.clone();
                            if !this.search_loading
                                || snap
                                    .unified_search
                                    .as_ref()
                                    .is_some_and(|u| u.query == this.search_query.trim())
                            {
                                this.unified_search = snap.unified_search.clone();
                            }
                        }
                        if current_track_updated {
                            this.ui.current_track = snap.current_track.clone();
                        }
                        if queue_changed {
                            this.ui.queue = snap.queue.clone();
                            this.ui.queue_revision = qrev;
                        }
                        last_playing = playing;
                        last_track_id = cur_id.clone();
                        last_vol_pct = vol_pct;
                        last_queue_len = qlen;
                        last_queue_rev = qrev;
                        dirty = true;
                    }
                    drop(snap);

                    if connect_changed {
                        this.sync_connect_inputs_from_snapshot();
                    }

                    if has_cloud_sync_notif {
                        // Preserve pre-sync flag so CloudSyncUpdated detects `syncing: true -> false`.
                        this.ui.cloud_sync.syncing = prev_cloud_syncing;
                    }

                    if track_changed {
                        this.playback_clock = Default::default();
                        this.track_swap_anim = if this.departing_track.is_some() { 0.0 } else { 1.0 };
                        this.lyrics_user_cooldown = 0.0;
                        this.lyrics_scroll.reset();
                        this.fs_lyrics_scroll.reset();
                        this.lyrics_translations.clear();
                        this.lyrics_translations_track_id = None;
                        this.lyrics_translating = false;
                        this.track_credits.clear();
                        this.track_credits_id = None;
                        this.ensure_ambient_for_current_track(cx);
                    }

                    if now.duration_since(last_calendar_check) >= Duration::from_secs(1) {
                        last_calendar_check = now;
                        dirty |= this.refresh_holiday_event();
                        if this.settings_open && this.ui.connect.spake2_code.is_some() {
                            dirty = true;
                        }
                        if this.ui.sleep_timer_end_ts.is_some() && !this.ui.sleep_after_current {
                            dirty = true;
                        }
                        let mut req = this.requested_covers.borrow_mut();
                        let mut times = this.requested_cover_at.borrow_mut();
                        if req.is_empty() {
                            times.clear();
                        } else {
                            times.retain(|u, _| !this.cover_paths.contains_key(u));
                            req.retain(|u| {
                                if this.cover_paths.contains_key(u) {
                                    return true;
                                }
                                match times.get(u) {
                                    Some(&(at, attempts)) => {
                                        now.duration_since(at) < cover_retry_cooldown(attempts)
                                    }
                                    None => {
                                        times.insert(u.clone(), (now, 0));
                                        true
                                    }
                                }
                            });
                            if times.len() > 512 {
                                times.retain(|u, _| req.contains(u));
                            }
                        }
                    }

                    for n in notifs {
                        this.handle_notification(n, cx);
                    }

                    // Active animations already update progress. Only wake an idle UI here.
                    if !this.frame_pending {
                        passive_tick_count = passive_tick_count.wrapping_add(1);
                        if (this.ui.is_playing && passive_tick_count.is_multiple_of(3))
                            || (this.tree_visible
                                && this.page == Page::Home
                                && passive_tick_count.is_multiple_of(4))
                        {
                            dirty = true;
                        }
                    }

                    // Prefetch high-res cover only when track/state actually changed (avoid allocating URLs every 80ms!)
                    this.flush_pending_covers();
                    if track_changed || dirty {
                        if let Some(ref cur) = this.ui.current_track {
                            if this.fullscreen {
                                this.request_cover(cur.cover_url(400));
                            } else if this.right_open && this.right_tab == RightTab::NowPlaying {
                                this.request_cover(cur.cover_url(300));
                            } else {
                                this.request_cover(cur.cover_url(100));
                            }
                        }
                        if (this.right_open && this.right_tab == RightTab::Lyrics)
                            || this.fullscreen
                            || this.pip_window.is_some()
                        {
                            this.ensure_lyrics_for_current();
                        }
                        if this.right_open && this.right_tab == RightTab::NowPlaying {
                            this.ensure_credits_for_current();
                        }
                    }
                    if this.pip_window.is_some() {
                        let (pip_closed, req_tr, req_fs) = {
                            if let Ok(mut s) = this.pip_snapshot.write() {
                                let closed = s.closed;
                                let tr = std::mem::take(&mut s.request_toggle_translate);
                                let fs = std::mem::take(&mut s.request_open_fullscreen);
                                (closed, tr, fs)
                            } else {
                                (false, false, false)
                            }
                        };
                        if pip_closed {
                            this.pip_window = None;
                            dirty = true;
                        } else {
                            if req_tr && this.ui.settings.modules.lyrics_plus {
                                this.request_lyrics_translation(cx);
                                dirty = true;
                            }
                            if req_fs {
                                this.fullscreen = true;
                                this.karaoke_focus = true;
                                this.ensure_lyrics_for_current();
                                cx.activate(true);
                                dirty = true;
                            }
                            if track_changed || dirty {
                                this.sync_pip_snapshot();
                            }
                        }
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

        if !app.auth_required && (app.ui.settings.last_seen_release != updater::CURRENT_VERSION
            || std::env::args().any(|arg| arg == "--whats-new"))
        {
            app.core.acknowledge_release(updater::CURRENT_VERSION);
            app.ui.settings.last_seen_release = updater::CURRENT_VERSION.into();
            app.load_news(format!("v{}", updater::CURRENT_VERSION), cx);
        }
        app
    }

    pub(super) fn toggle_debug_hud_synced(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_debug_hud(window, cx);
        let enabled = self.debug_hud.is_some();
        self.debug_hud_open_shadow = enabled;
        if self.ui.settings.modules.debug_hud != enabled {
            self.ui.settings.modules.debug_hud = enabled;
            self.core.mutate_modules(move |c| c.debug_hud = enabled);
        }
    }

    fn reconcile_debug_hud_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(want) = self.pending_debug_hud_sync.take() {
            if self.debug_hud.is_some() != want {
                self.toggle_debug_hud(window, cx);
            }
            self.debug_hud_open_shadow = self.debug_hud.is_some();
            return;
        }
        let actual = self.debug_hud.is_some();
        if actual != self.debug_hud_open_shadow {
            self.debug_hud_open_shadow = actual;
            if self.ui.settings.modules.debug_hud != actual {
                self.ui.settings.modules.debug_hud = actual;
                self.core.mutate_modules(move |c| c.debug_hud = actual);
            }
        }
    }

    fn set_stream_widget_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if enabled && self.stream_widget.is_none() {
            match crate::stream_widget::StreamWidget::start(&self.rt, self.core.clone()) {
                Ok(widget) => self.stream_widget = Some(widget),
                Err(err) => self.show_toast(format!("Не удалось запустить виджет OBS. {err}")),
            }
        } else if !enabled {
            self.stream_widget = None;
        }
        let running = self.stream_widget.is_some();
        if self.ui.settings.stream_widget_enabled != running {
            self.ui.settings.stream_widget_enabled = running;
            self.core.mutate_settings(|settings| settings.stream_widget_enabled = running);
        }
        cx.notify();
    }

    #[inline]
    fn s(&self, v: f32) -> f32 {
        v * self.ui_scale
    }

    #[inline]
    fn spx(&self, v: f32) -> Pixels {
        px(v * self.ui_scale)
    }

    /// Compute responsive sidebar & right-panel widths so all visible panes ALWAYS fit inside
    /// `self.viewport_w` and the center island never gets crushed below 360px.
    fn effective_pane_widths(&self) -> (f32, f32, f32) {
        if self.layout_mode() == noctune_cache::LayoutMode::LiquidGlass {
            let geom = self.liquid_glass_geometry();
            let center = (self.viewport_w.max(640.0) - geom.content_left_pad - geom.content_right_pad)
                .max(260.0);
            return (geom.sidebar_w, center, geom.right_w);
        }
        let vw = self.viewport_w.max(640.0);
        let right_slide = theme::smoothstep(self.right_width_anim);
        let show_left = self.layout_mode() != noctune_cache::LayoutMode::MobileHub;
        let mut sb = if show_left {
            self.s(self.sidebar_width)
        } else {
            0.0
        };
        let min_rp_unscaled = if self.layout_mode() == noctune_cache::LayoutMode::Classic {
            240.0
        } else {
            290.0
        };
        let mut rp = self.s(self.right_panel_width.max(min_rp_unscaled)) * right_slide;
        let gutters = if show_left { 24.0 } else { 16.0 } + 8.0 * right_slide;
        let min_center = 360.0;
        let budget = (vw - min_center - gutters).max(160.0);

        if sb + rp > budget {
            let ratio = budget / (sb + rp).max(1.0);
            if show_left {
                sb = (sb * ratio).max(150.0);
            }
            rp = (rp * ratio).max(if right_slide > 0.01 { 180.0 * right_slide } else { 0.0 });
            if show_left && sb + rp > budget && right_slide > 0.01 {
                sb = (budget - rp).max(130.0);
            }
        }
        if show_left {
            sb += (self.s(64.0) - sb) * theme::smoothstep(self.sidebar_collapse);
        }
        let center = (vw - sb - rp - gutters).max(260.0);
        (sb, center, rp)
    }

    fn resize_panel_to(&mut self, drag: ResizeDrag, mouse_x: f32, cx: &mut Context<Self>) {
        let dx = (mouse_x - drag.start_x) / self.ui_scale;
        let (width, next_width) = match drag.edge {
            ResizeEdge::Left => {
                let max_sb = if self.is_liquid_glass() { 400.0 } else { 440.0 };
                (
                    &mut self.sidebar_width,
                    (drag.start_width + dx).clamp(190.0, max_sb),
                )
            }
            ResizeEdge::Right => {
                let (min_rp, max_rp) = match self.layout_mode() {
                    noctune_cache::LayoutMode::Classic => (240.0, 540.0),
                    noctune_cache::LayoutMode::LiquidGlass => (280.0, 520.0),
                    noctune_cache::LayoutMode::RightPlayer
                    | noctune_cache::LayoutMode::MobileHub => (290.0, 540.0),
                };
                (
                    &mut self.right_panel_width,
                    (drag.start_width - dx).clamp(min_rp, max_rp),
                )
            }
        };
        if *width != next_width {
            *width = next_width;
            cx.notify();
        }
    }

    fn finish_panel_resize(&mut self, cx: &mut Context<Self>) {
        if self.dragging_resize.take().is_some() {
            self.core
                .set_ui_layout(self.ui_scale, self.sidebar_width, self.right_panel_width);
            cx.notify();
        }
    }

    // Expanding moves the pointer over the center, but shrinking moves it over the
    // inspector. Its occluding hitbox blocks the root div's bubble-phase handlers.
    // Capture move/up at window level for panel resize, scrollbar drag, and scale preview.
    fn panel_resize_capture(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let on_move = cx.listener(|this, ev: &gpui::MouseMoveEvent, _, cx| {
            let left_down = ev.pressed_button == Some(MouseButton::Left);
            if let Some(drag) = this.dragging_resize {
                if left_down {
                    this.resize_panel_to(drag, f32::from(ev.position.x), cx);
                } else {
                    this.finish_panel_resize(cx);
                }
            }
            if let Some((start, travel)) = this.scroll_drag {
                if left_down && travel.is_finite() && travel > 0.0 {
                    let ratio = ((f32::from(ev.position.y) - start) / travel).clamp(0., 1.);
                    let max = f32::from(this.center_scroll.max_offset().y).max(0.0);
                    this.center_scroll.set_y(-ratio * max);
                    cx.notify();
                } else {
                    this.scroll_drag = None;
                    cx.notify();
                }
            }
            if !left_down
                && let Some(scale) = this.scale_preview.take()
            {
                this.set_ui_scale(scale, cx);
                cx.notify();
            }
        });
        let on_up = cx.listener(|this, ev: &gpui::MouseUpEvent, _, cx| {
            if ev.button == MouseButton::Left {
                if let Some(drag) = this.dragging_resize {
                    this.resize_panel_to(drag, f32::from(ev.position.x), cx);
                    this.finish_panel_resize(cx);
                }
                if this.scroll_drag.take().is_some() {
                    cx.notify();
                }
                if let Some(scale) = this.scale_preview.take() {
                    this.set_ui_scale(scale, cx);
                    cx.notify();
                }
            }
        });
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                window.on_mouse_event(move |ev: &gpui::MouseMoveEvent, phase, window, cx| {
                    if phase == gpui::DispatchPhase::Capture {
                        on_move(ev, window, cx);
                    }
                });
                window.on_mouse_event(move |ev: &gpui::MouseUpEvent, phase, window, cx| {
                    if phase == gpui::DispatchPhase::Capture {
                        on_up(ev, window, cx);
                    }
                });
            },
        )
        .absolute()
        .size_full()
    }

    fn center_w(&self) -> f32 {
        self.effective_pane_widths().1
    }

    fn side_scrollbar(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if !self.ui.settings.show_scrollbar || self.fullscreen || self.auth_required {
            return None;
        }
        let bounds = self.center_scroll.bounds();
        let max = f32::from(self.center_scroll.max_offset().y);
        let height = f32::from(bounds.size.height);
        let (top, bottom, right) = if self.is_liquid_glass() {
            let g = self.liquid_glass_geometry();
            (g.content_top_pad.max(80.), g.content_bottom_pad, g.content_right_pad)
        } else {
            (0., 0., 0.)
        };
        let track = height - top - bottom - 16.;
        if max < 1. || track < 48. { return None; }
        let thumb = (track * height / (height + max)).max(32.);
        let travel = track - thumb;
        let offset = (-f32::from(self.center_scroll.offset().y) / max).clamp(0., 1.);
        let alpha = if self.is_liquid_glass() { 0.09 } else { 0.15 };
        Some(div().absolute().left(bounds.right() - px(right + 10.))
            .top(bounds.top() + px(top + 8.)).h(px(track)).w(px(6.)).rounded_full()
            .bg(theme::with_alpha(theme::text_primary(), alpha))
            .child(div().id("scroll_grip").absolute().top(px(travel * offset))
                .w_full().h(px(thumb)).cursor_pointer().rounded_full()
                .bg(theme::with_alpha(theme::accent_gold(), 0.68))
                .hover(|s| s.bg(theme::accent_gold()))
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                    this.center_scroll.active_y = false;
                    this.scroll_drag = Some((f32::from(ev.position.y) - travel * offset, travel));
                    cx.stop_propagation();
                }))).into_any_element())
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


    fn show_toast(&mut self, msg: impl Into<String>) {
        self.toast_text = Some(msg.into());
        self.toast_undo = None;
        self.toast_ttl_secs = 2.8;
    }

    fn show_toast_with_undo(&mut self, msg: impl Into<String>, undo: ToastUndoAction) {
        self.toast_text = Some(msg.into());
        self.toast_undo = Some(undo);
        self.toast_ttl_secs = 5.0;
    }

    pub(super) fn switch_right_tab(&mut self, tab: RightTab, cx: &mut Context<Self>) {
        if self.right_tab == tab {
            // Re-clicking active tab smoothly scrolls back to top (or current track in Queue).
            if tab == RightTab::Queue {
                let row_h = self.s(54.0);
                let target = -((self.ui.queue_index.saturating_sub(1)) as f32 * row_h);
                self.right_scroll.scroll_to_smooth(target);
            } else {
                self.right_scroll.scroll_to_smooth(0.0);
            }
            cx.notify();
            return;
        }
        let cur_y = f32::from(self.right_scroll.offset().y);
        self.right_scroll_offsets.insert(self.right_tab, cur_y);
        self.right_tab = tab;
        self.right_tab_anim = 0.0;
        if tab == RightTab::Queue {
            let row_h = self.s(54.0);
            let target = -((self.ui.queue_index.saturating_sub(1)) as f32 * row_h);
            self.right_scroll.set_y(target);
        } else {
            let saved_y = self.right_scroll_offsets.get(&tab).copied().unwrap_or(0.0);
            self.right_scroll.set_y(saved_y);
        }
        if tab == RightTab::Lyrics {
            self.ensure_lyrics_for_current();
        } else if tab == RightTab::NowPlaying {
            self.ensure_credits_for_current();
        }
        cx.notify();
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
            &mut self.fs_lyrics_scroll
        } else {
            &mut self.lyrics_scroll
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
            handle.set_y(next_y);
            true
        } else {
            if handle.active_y {
                handle.target_y = cur_y.min(0.0);
                handle.active_y = false;
            }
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
        for size in [600, 400, 300, 200, 100] {
            if let Some(u) = cur.cover_url(size)
                && let Some(&c) = self.cover_ambients.get(&u) {
                    return Some(c);
                }
        }
        None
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


    // ─────────────────────────── Artwork Helper ───────────────────────────

    fn queue_cover_if_needed(&self, url: &str) {
        let now = Instant::now();
        let should_queue = {
            let mut req = self.requested_covers.borrow_mut();
            let mut times = self.requested_cover_at.borrow_mut();
            if req.insert(url.to_string()) {
                let entry = times.entry(url.to_string()).or_insert((now, 0));
                entry.0 = now;
                entry.1 = entry.1.saturating_add(1);
                true
            } else if let Some((at, attempts)) = times.get_mut(url) {
                if now.duration_since(*at) >= cover_retry_cooldown(*attempts) {
                    *at = now;
                    *attempts = attempts.saturating_add(1);
                    true
                } else {
                    false
                }
            } else {
                times.insert(url.to_string(), (now, 1));
                false
            }
        };
        if should_queue {
            self.pending_covers.borrow_mut().push(url.to_string());
        }
    }

    fn cover_path_or_queue(&self, url: Option<&str>) -> Option<PathBuf> {
        let u = url?;
        if let Some(path) = self.cover_paths.get(u) {
            return Some(path.clone());
        }
        self.queue_cover_if_needed(u);
        None
    }

    fn cover_img_with_corners(
        &self,
        url: Option<String>,
        size_px: f32,
        radius_px: f32,
        left_only: bool,
    ) -> gpui::Div {
        let sz = self.s(size_px);
        let rad = self.s(radius_px);
        let round = |d: gpui::Div| if left_only { d.rounded_l(px(rad)) } else { d.rounded(px(rad)) };
        let box_div = round(div().size(px(sz)).flex_shrink_0())
            .overflow_hidden()
            .bg(theme::bg_card_hover())
            .flex()
            .items_center()
            .justify_center();

        if let Some(path) = self.cover_path_or_queue(url.as_deref()) {
            let image = img(path).size(px(sz)).object_fit(ObjectFit::Cover);
            let image = if left_only {
                image.rounded_l(px(rad))
            } else {
                image.rounded(px(rad))
            };
            return box_div.child(image);
        }
        box_div.child(icon(
            Icon::Note,
            (sz * 0.36).max(14.0),
            theme::text_muted(),
        ))
    }

    fn cover_img(&self, url: Option<String>, size_px: f32, radius_px: f32) -> gpui::Div {
        self.cover_img_with_corners(url, size_px, radius_px, false)
    }

    fn user_avatar_el(&self, size_px: f32) -> gpui::Div {
        let sz = self.s(size_px);
        let rad = sz * 0.5;
        let is_yt_only = self.is_youtube_only();
        let url = self.active_profile_avatar_url();
        let initial = if is_yt_only {
            self.active_profile_display_label()
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_else(|| "Y".into())
        } else {
            self.ui
                .account
                .as_ref()
                .map(|a| a.best_display_name())
                .and_then(|s| s.chars().next())
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_else(|| "Я".into())
        };

        let base = div()
            .size(px(sz))
            .flex_shrink_0()
            .rounded_full()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center();

        if let Some(path) = self.cover_path_or_queue(url.as_deref()) {
            return base.bg(theme::bg_card_hover()).child(
                img(path)
                    .size(px(sz))
                    .rounded(px(rad))
                    .object_fit(ObjectFit::Cover),
            );
        }

        let (bg, fg) = if is_yt_only {
            (theme::danger_red(), theme::white())
        } else {
            (theme::accent_gold(), theme::text_on_accent())
        };

        base.bg(bg)
            .text_size(px((sz * 0.44).clamp(10.0, 38.0)))
            .font_weight(FontWeight::BOLD)
            .text_color(fg)
            .child(initial)
    }

    fn cover_img_left_rounded(&self, url: Option<String>, size_px: f32, radius_px: f32) -> gpui::Div {
        self.cover_img_with_corners(url, size_px, radius_px, true)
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

    fn liked_gradient_cover_left_rounded(&self, size_px: f32, radius_px: f32) -> gpui::Div {
        let sz = self.s(size_px);
        let rad = self.s(radius_px);
        div()
            .size(px(sz))
            .flex_shrink_0()
            .rounded_l(px(rad))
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
        let selected_all = focused && self.input_select_all && !value.is_empty();
        let is_empty = value.is_empty();
        let is_secret = field == ActiveField::AuthToken
            || (!self.sync_show_secret
                && matches!(field, ActiveField::SyncWebDavPass | ActiveField::SyncNostrKey));
        let shown_text: String = if is_secret && !is_empty {
            mask_secret_value(value, !focused)
        } else {
            value.to_string()
        };
        let display: SharedString = if is_empty {
            if focused {
                format!("| {placeholder}").into()
            } else {
                placeholder.into()
            }
        } else if focused {
            format!("{shown_text}|").into()
        } else {
            shown_text.into()
        };
        let lead_icon = match field {
            ActiveField::Search
            | ActiveField::LikesFilter
            | ActiveField::WaveStationSearch
            | ActiveField::SettingsSearch => Some(Icon::Search),
            ActiveField::AuthToken
            | ActiveField::YtProxyUrl
            | ActiveField::YtPlaylistImport => Some(Icon::Link),
            _ => None,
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
                    cx.stop_propagation();
                    this.focus_handle.focus(window, cx);
                    this.active_field = field;
                    this.input_select_all = false;
                    cx.notify();
                }),
            )
            .when_some(lead_icon, |d, ic| {
                d.child(icon(ic, self.s(15.0), theme::text_secondary()))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .when(focused && !is_empty, |d| d.justify_end())
                    .child(
                        div()
                            .when(!focused, |d| d.w_full().truncate())
                            .when(focused, |d| {
                                // Short inputs stay left-aligned next to the icon; overflowing ones still show the caret.
                                d.flex_shrink_0().mr_auto()
                            })
                            .whitespace_nowrap()
                            .text_sm()
                            .when(selected_all, |d| {
                                d.px_1()
                                    .rounded(px(3.))
                                    .bg(theme::with_alpha(theme::accent_gold(), 0.28))
                            })
                            .text_color(if is_empty {
                                theme::text_muted()
                            } else {
                                theme::text_primary()
                            })
                            .child(display),
                    ),
            )
            .when(!is_empty, |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!("{id}_clear")))
                        .p_1()
                        .rounded_full()
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_row_hover()))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if field == ActiveField::Search {
                                this.clear_search(cx);
                                return;
                            }
                            this.active_field = field;
                            this.input_select_all = false;
                            this.active_text_mut().clear();
                            if field == ActiveField::LikesFilter {
                                this.center_scroll.reset();
                            } else if field == ActiveField::SettingsSearch {
                                this.settings_scroll.reset();
                            }
                            cx.notify();
                        }))
                        .child(icon(Icon::Close, self.s(13.0), theme::text_secondary())),
                )
            })
    }


    // ─────────────────────────── Settings View ───────────────────────────

    fn refresh_holiday_event(&mut self) -> bool {
        let today = chrono::Local::now().date_naive();
        let lights = self.ui.settings.show_holiday_lights(today);
        let snow = self.ui.settings.show_holiday_snow(today);
        let tree = self.ui.settings.show_holiday_tree(today);
        if let Some(year) = self
            .fireworks
            .check(today, lights, self.ui.settings.last_fireworks_year)
        {
            self.ui.settings.last_fireworks_year = Some(year);
            self.core
                .mutate_settings(|settings| settings.last_fireworks_year = Some(year));
        }
        let mut changed = self.fireworks.elapsed().is_some();
        if self.lights_visible != lights {
            self.lights_visible = lights;
            self.garland = Default::default();
            changed = true;
        }
        if self.snow_visible != snow {
            self.snow_visible = snow;
            changed = true;
        }
        if self.tree_visible != tree {
            self.tree_visible = tree;
            if !tree {
                self.holiday_tree_hover = None;
            } else if !self.holiday_tree_loaded && !self.auth_required && self.page == Page::Home {
                self.core
                    .load_holiday_tree_artists(crate::holiday_tree::MAX_ORNAMENTS);
            }
            changed = true;
        }
        changed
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
        // Span the full window width so garland light falls behind transparent window controls.
        self.viewport_w.max(0.0)
    }

    fn lights_right_reserved(&self) -> f32 {
        #[cfg(windows)]
        {
            crate::desktop::CONTROLS_WIDTH
        }
        #[cfg(not(windows))]
        {
            0.0
        }
    }

    pub(super) fn is_ambient_cover_url(&self, url: &str) -> bool {
        if self
            .ui
            .current_track
            .as_ref()
            .is_some_and(|tr| is_track_ambient_cover_url(tr, url))
        {
            return true;
        }
        if self
            .album_detail
            .as_ref()
            .and_then(|a| a.cover_url(300))
            .as_deref()
            == Some(url)
        {
            return true;
        }
        if self
            .playlist_detail
            .as_ref()
            .and_then(|p| p.cover_url(300))
            .as_deref()
            == Some(url)
        {
            return true;
        }
        if self
            .artist_detail
            .as_ref()
            .and_then(|a| a.artist.cover_url(300))
            .as_deref()
            == Some(url)
        {
            return true;
        }
        self.active_profile_avatar_url().as_deref() == Some(url)
    }

    fn render_toast_banner(
        &self,
        bottom_px: f32,
        toast_ease: f32,
        msg: String,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let is_lg = self.is_liquid_glass();
        let has_toast_undo = self.toast_undo.is_some();
        let card = div()
            .when(!is_lg, |d| {
                d.rounded(px(10.))
                    .bg(theme::bg_popover())
                    .border_1()
                    .border_color(rgba(0xffffff1a))
                    .shadow(soft_card_shadow())
            })
            .px_4()
            .py_2p5()
            .flex()
            .items_center()
            .gap_2p5()
            .child(
                div()
                    .size(px(6.))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(theme::accent_gold()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::white())
                    .child(msg),
            )
            .when(has_toast_undo, |d| {
                d.child(
                    div()
                        .id("toast_undo_btn")
                        .flex_shrink_0()
                        .px_2p5()
                        .py_1()
                        .rounded(px(6.))
                        .bg(theme::with_alpha(theme::accent_gold(), 0.20))
                        .hover(|s| s.bg(theme::with_alpha(theme::accent_gold(), 0.34)))
                        .cursor_pointer()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::accent_gold())
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.perform_toast_undo(cx);
                        }))
                        .child("Отменить"),
                )
            });
        div()
            .absolute()
            .bottom(px(bottom_px))
            .right(px(24.))
            .max_w(px(460.))
            .opacity(toast_ease)
            .child(self.wrap_glass_overlay("lg_toast_glass", 14.0, card))
    }

    fn render_cat_rage_overlay_for(
        rage: crate::garland::CatRage,
        scares: u32,
        player: gpui::Entity<NoctuneApp>,
    ) -> Option<gpui::AnyElement> {
        let (slashing_t, shattered_t, shattered_elapsed, seed) = match rage {
            crate::garland::CatRage::Calm => return None,
            crate::garland::CatRage::Slashing { elapsed, seed } => {
                ((elapsed / 1.35).clamp(0.0, 1.0), 0.0f32, 0.0f32, seed)
            }
            crate::garland::CatRage::Shattered { elapsed, seed } => {
                (1.0f32, (elapsed / 0.85).clamp(0.15, 1.0), elapsed, seed)
            }
        };
        let show_recovery = crate::garland::cat_rage_shows_recovery(rage);

        Some(
            div()
                .id("cat_rage_overlay")
                .absolute()
                .inset_0()
                .occlude()
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds: Bounds<Pixels>, _, window, _| {
                            let w = f32::from(bounds.size.width).max(1.0);
                            let h = f32::from(bounds.size.height).max(1.0);
                            let at = |x: f32, y: f32| bounds.origin + point(px(x), px(y));
                            let rect = |x: f32, y: f32, rw: f32, rh: f32| {
                                Bounds::new(at(x, y), size(px(rw), px(rh)))
                            };

                            // 1. Chaotic shredded UI "каша" glitch stripes & displaced glass shards once shattered
                            if shattered_t > 0.0 {
                                window.paint_quad(fill(
                                    bounds,
                                    rgba(0x0b070a00 | (((shattered_t * 168.0) as u32) & 0xff)),
                                ));
                                let mut rng = seed ^ 0x9e37_79b9_7f4a_7c15;
                                let mut next_f = || -> f32 {
                                    rng ^= rng << 13;
                                    rng ^= rng >> 7;
                                    rng ^= rng << 17;
                                    ((rng >> 40) as f32) / ((1u32 << 24) as f32)
                                };
                                let palette = [
                                    rgba(0xff335552),
                                    rgba(0x18151fd0),
                                    rgba(0xffcc0048),
                                    rgba(0x38d9a944),
                                    rgba(0x09080de2),
                                    rgba(0xff6b2c52),
                                    rgba(0xffffff2c),
                                ];
                                let strip_count = (28.0 + shattered_t * 28.0) as usize;
                                let jitter_tick = (shattered_elapsed * 18.0).floor() as u64;
                                for i in 0..strip_count {
                                    let sy = next_f() * h;
                                    let sh = 6.0 + next_f() * 34.0;
                                    let base_sx = (next_f() - 0.15) * w * 0.9;
                                    let sw = w * (0.18 + next_f() * 0.65);
                                    let col = palette[i % palette.len()];
                                    let phase =
                                        shattered_elapsed * (3.2 + (i % 5) as f32 * 0.85) + i as f32 * 1.7;
                                    let micro_wave = phase.sin() * (1.8 + (i % 3) as f32 * 0.9);
                                    let twitch_hash = (seed
                                        ^ jitter_tick.wrapping_mul(0x9e37_79b9)
                                        ^ (i as u64).wrapping_mul(0x517c_c1b7))
                                    .rotate_left(13);
                                    let twitch = if (twitch_hash & 0x1f) == 0 {
                                        (((twitch_hash >> 8) & 0xff) as f32 / 255.0 - 0.5) * 18.0
                                    } else {
                                        0.0
                                    };
                                    let sx = base_sx + (micro_wave + twitch) * shattered_t;
                                    window.paint_quad(
                                        fill(rect(sx, sy, sw, sh), col).corner_radii(px(2.0)),
                                    );
                                    // Offset chromatic tear edge
                                    if i % 3 == 0 {
                                        let tear_dx = 8.0 + phase.cos() * 3.0;
                                        window.paint_quad(fill(
                                            rect(sx + tear_dx, sy + sh * 0.4, sw * 0.85, 2.0),
                                            rgba(0xff2a4a99),
                                        ));
                                    }
                                }

                                // Spiderweb fracture cracks from two impact points
                                for (cx_f, cy_f, rays) in [(0.30f32, 0.36f32, 11usize), (0.72f32, 0.62f32, 9usize)] {
                                    let ox = w * cx_f;
                                    let oy = h * cy_f;
                                    for r in 0..rays {
                                        let ang = (r as f32 / rays as f32) * std::f32::consts::TAU
                                            + next_f() * 0.25;
                                        let len = (w.min(h) * (0.28 + next_f() * 0.45)) * shattered_t;
                                        let mut crack = PathBuilder::stroke(px(1.6));
                                        crack.move_to(at(ox, oy));
                                        for seg in 1..=4 {
                                            let frac = seg as f32 / 4.0;
                                            let jitter = (next_f() - 0.5) * 34.0;
                                            let px_c = ox + ang.cos() * len * frac - ang.sin() * jitter;
                                            let py_c = oy + ang.sin() * len * frac + ang.cos() * jitter;
                                            crack.line_to(at(px_c, py_c));
                                        }
                                        if let Ok(path) = crack.build() {
                                            window.paint_path(path, rgba(0xffffffb8));
                                        }
                                    }
                                }

                                // Furious glowing yellow cat eyes peeking from the top wreckage
                                let ex = w * 0.5;
                                let ey = h * 0.24;
                                for side in [-1.0f32, 1.0] {
                                    let eye_x = ex + side * 34.0;
                                    window.paint_quad(
                                        fill(rect(eye_x - 16.0, ey - 9.0, 32.0, 18.0), rgb(0xffd43b))
                                            .corner_radii(px(9.0)),
                                    );
                                    window.paint_quad(
                                        fill(rect(eye_x - 3.0, ey - 8.0, 6.0, 16.0), rgb(0x16090e))
                                            .corner_radii(px(3.0)),
                                    );
                                }
                            }

                            // 2. Three progressive sets of 4 diagonal crimson/white claw slashes
                            let slash_sets = [
                                (0.00f32, 0.35f32, (0.12f32, 0.08f32), (0.64f32, 0.72f32)),
                                (0.30f32, 0.68f32, (0.86f32, 0.14f32), (0.24f32, 0.82f32)),
                                (0.62f32, 1.00f32, (0.20f32, 0.30f32), (0.88f32, 0.88f32)),
                            ];
                            for (t0, t1, (x0, y0), (x1, y1)) in slash_sets {
                                let p = ((slashing_t - t0) / (t1 - t0)).clamp(0.0, 1.0);
                                if p <= 0.01 {
                                    continue;
                                }
                                for claw in 0..4 {
                                    let off = (claw as f32 - 1.5) * 24.0;
                                    let sx = w * x0 + off;
                                    let sy = h * y0 - off * 0.35;
                                    let ex = sx + (w * (x1 - x0)) * p;
                                    let ey = sy + (h * (y1 - y0)) * p;
                                    let mx = (sx + ex) * 0.5 + off * 0.4;
                                    let my = (sy + ey) * 0.5 - 18.0;

                                    let mut glow = PathBuilder::stroke(px(12.0));
                                    glow.move_to(at(sx, sy));
                                    glow.curve_to(at(ex, ey), at(mx, my));
                                    if let Ok(path) = glow.build() {
                                        window.paint_path(path, rgba(0xe8112388));
                                    }

                                    let mut core = PathBuilder::stroke(px(4.2));
                                    core.move_to(at(sx, sy));
                                    core.curve_to(at(ex, ey), at(mx, my));
                                    if let Ok(path) = core.build() {
                                        window.paint_path(path, rgba(0xfff5f0ee));
                                    }
                                }
                            }
                        },
                    )
                    .size_full(),
                )
                .when(show_recovery, |d| {
                    d.child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .w(px(390.))
                                    .p_6()
                                    .rounded(px(16.))
                                    .bg(theme::with_alpha(theme::bg_popover(), 0.96))
                                    .border_1()
                                    .border_color(rgba(0xe81123aa))
                                    .shadow(soft_card_shadow())
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        div()
                                            .text_lg()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::white())
                                            .child("Кот разнёс Noctune"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_secondary())
                                            .child(format!(
                                                "Ты прогнал его {scares} раз подряд — он расцарапал интерфейс в кашу."
                                            )),
                                    )
                                    .child(
                                        div()
                                            .id("cat_rage_appease_btn")
                                            .mt_2()
                                            .px_5()
                                            .py_2p5()
                                            .rounded_full()
                                            .cursor_pointer()
                                            .bg(theme::accent_gold())
                                            .text_color(theme::text_on_accent())
                                            .text_sm()
                                            .font_weight(FontWeight::BOLD)
                                            .hover(|s| s.bg(theme::accent_gold_hover()))
                                            .on_click(move |_, _, cx| {
                                                player.update(cx, |this, cx| {
                                                    this.garland.appease_cat();
                                                    this.show_toast(
                                                        "Кот принял рыбку и починил интерфейс",
                                                    );
                                                    cx.notify();
                                                });
                                            })
                                            .child("Извиниться и дать рыбку"),
                                    ),
                            ),
                    )
                })
                .into_any_element(),
        )
    }

    fn with_garland(&self, root: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        root.when(self.lights_visible, |d| {
            d.child(self.garland.render(
                self.lights_width(),
                self.lights_right_reserved(),
                |app| &mut app.garland,
                cx,
            ))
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


    // ─────────────────────────── Overlays & Layout ───────────────────────────

    fn center_header_tint(&self) -> Hsla {
        let soft_accent = theme::lerp_hsla(theme::bg_island(), theme::accent_gold(), 0.14);
        match &self.page {
            Page::Home => self.current_ambient().unwrap_or(soft_accent),
            Page::Collection(CollectionTab::Likes) => {
                theme::lerp_hsla(theme::bg_island(), theme::liked_purple(), 0.48)
            }
            Page::Album(_) => self
                .album_detail
                .as_ref()
                .and_then(|a| a.cover_url(300))
                .and_then(|u| self.cover_ambients.get(&u).copied())
                .unwrap_or_else(theme::bg_card),
            Page::Playlist { .. } => self
                .playlist_detail
                .as_ref()
                .and_then(|p| {
                    p.cover_url(300).or_else(|| {
                        p.tracks
                            .iter()
                            .filter_map(|e| e.track.as_ref())
                            .find_map(|t| t.cover_url(300))
                    })
                })
                .and_then(|u| self.cover_ambients.get(&u).copied())
                .unwrap_or_else(theme::bg_card),
            Page::Artist(_) => self
                .artist_detail
                .as_ref()
                .and_then(|a| a.artist.cover_url(300))
                .and_then(|u| self.cover_ambients.get(&u).copied())
                .unwrap_or_else(theme::bg_card),
            Page::Eq => soft_accent,
            Page::Profile => self
                .active_profile_avatar_url()
                .and_then(|u| self.cover_ambients.get(&u).copied())
                .unwrap_or(soft_accent),
            _ => theme::bg_card(),
        }
    }
    /// Advance motion by elapsed time at the window's selected frame rate.
    fn step_vsync_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sync = self.ui.settings.desktop_vsync;
        window.set_display_sync(sync);
        #[cfg(windows)]
        let display_hz = {
            self.display_clock.update(window);
            self.display_clock
                .hz
                .or_else(|| window.refresh_interval(cx).and_then(hz_from_refresh_interval))
        };
        #[cfg(not(windows))]
        let display_hz = window.refresh_interval(cx).and_then(hz_from_refresh_interval);
        self.cached_display_hz = display_hz;
        let monitor_hz = sync.then_some(display_hz).flatten();
        window.set_user_frame_interval(frame_interval_for_display(
            self.ui.settings.desktop_fps,
            monitor_hz,
        ));
        let now = Instant::now();
        // Advance on native VSync frames and passive playback ticks.
        let dt = if self.frame_pending
            || self.ui.is_playing
            || self.lights_visible
            || (self.tree_visible && self.page == Page::Home)
            || self.visualizer_state.is_settling()
        {
            (now - self.last_frame_at).as_secs_f32().clamp(0.0, 0.25)
        } else {
            0.0
        };
        self.last_frame_at = now;

        // Only engage full monitor VSync when smooth motion is actually visible.
        // When the news modal owns the foreground, suppress background spectrum/lyrics/garland/cat-jam
        // without clobbering active scroll or UI transition flags.
        let news_suppresses_bg = self.news.open && !self.fullscreen;
        let high_fps_playback = !news_suppresses_bg
            && self.ui.is_playing
            && (self.fullscreen || (self.right_open && self.right_tab == RightTab::Lyrics));
        let mut animating = high_fps_playback || self.ui.is_buffering || self.ui.dj_mixing;
        let reduce_motion = cx.reduce_motion();
        let news_moving = self.news.animate(now);
        animating |= news_moving;
        animating |= self.settings_motion.step(
            self.settings_open,
            self.settings_overlay,
            dt,
            reduce_motion,
        );
        if reduce_motion {
            self.connect_sheet_anim = 1.0;
            self.connect_pair_anim = 1.0;
        } else {
            animating |= theme::advance(&mut self.connect_sheet_anim, true, dt, 0.24);
            animating |= theme::advance(&mut self.connect_pair_anim, true, dt, 0.24);
        }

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
            live_pos,
            dt,
            self.ui.is_playing && !self.ui.is_buffering,
            self.ui.playback_speed,
        );

        if self.ui.is_playing || animating || (self.tree_visible && self.page == Page::Home) {
            self.anim_clock = (self.anim_clock + dt) % 628.3185;
        }

        // 2. Smooth inertial VSync scrolling across ALL scrollable panels, shelves & popovers
        let mut scrolled = self.center_scroll.tick(dt)
            | self.sidebar_scroll.tick(dt)
            | self.right_scroll.tick(dt)
            | self.lyrics_scroll.tick(dt)
            | self.fs_lyrics_scroll.tick(dt)
            | self.folder_scroll.tick(dt)
            | self.modal_scroll.tick(dt)
            | self.settings_scroll.tick(dt)
            | self.settings_overlay_scroll.tick(dt)
            | self.eq_faders_scroll.tick(dt);
        for shelf in &mut self.home_shelf_scrolls {
            scrolled |= shelf.tick(dt);
        }
        if scrolled || self.trackpad_nav.expire_stale(Instant::now()) {
            animating = true;
        }

        // 3. Page & tab smooth opacity transitions
        if reduce_motion {
            self.page_anim = 1.0;
        } else {
            let page_duration = if self.page == Page::Profile { 0.36 } else { 0.20 };
            animating |= theme::advance(&mut self.page_anim, true, dt, page_duration);
        }
        animating |= theme::advance(&mut self.right_tab_anim, true, dt, 0.17);

        // 4. Overlay / popover / context menu / modal fade-in
        let has_overlay = self.context_menu.is_some()
            || self.lib_context_menu.is_some()
            || self.artist_context_menu.is_some()
            || self.folder_context_menu.is_some()
            || self.folder_popover.is_some()
            || self.connect_popover.is_some()
            || self.playlist_picker_track.is_some()
            || self.input_modal.is_some()
            || self.yt_versions_modal.is_some()
            || self.yt_import_modal_open;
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
        if reduce_motion {
            self.track_swap_anim = 1.0;
            self.sidebar_collapse = if self.sidebar_collapsed { 1.0 } else { 0.0 };
        }
        animating |= theme::advance(&mut self.track_swap_anim, true, dt, 0.20);
        if self.track_swap_anim >= 1.0 {
            self.departing_track = None;
        }
        animating |= theme::advance(&mut self.sidebar_collapse, self.sidebar_collapsed, dt, 0.22);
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

        let mut ambient_animating = false;
        if self.lights_visible {
            let playing_lights = window.is_visible()
                && self.ui.current_track.is_some()
                && self.ui.is_playing
                && !self.ui.is_buffering;
            let rms = playing_lights.then(|| self.core.signal_level());
            let spec = playing_lights.then(|| self.core.spectrum());
            let beat = playing_lights.then(|| self.core.audio_beat());
            let dj_analysis = self
                .ui
                .current_track
                .as_ref()
                .and_then(|track| self.ui.dj_analyses.get(&track.id))
                .filter(|a| a.bpm > 0.0);
            let beat_phase =
                dj_analysis.map(|a| (self.live_pos_secs - a.beat_offset_secs) * f64::from(a.bpm) / 60.0);
            let wave_bpm = self.ui.current_track.as_ref().and_then(|track| {
                self.ui
                    .wave_track_params
                    .get(&track.id)
                    .and_then(|p| p.bpm)
            });
            let bpm = resolve_garland_bpm(dj_analysis.map(|a| a.bpm), wave_bpm);
            self.garland.set_cat_coat(self.ui.settings.holiday_cat_coat);
            let _ = self.garland.step_audio(crate::garland::GarlandInput {
                width: self.lights_width(),
                right_reserved: self.lights_right_reserved(),
                dt,
                ambient: self.current_ambient(),
                rms,
                spectrum: spec.as_ref(),
                beat,
                beat_phase,
                bpm,
                cat_enabled: self.ui.settings.holiday_cat_repairs,
            });
            if let Some(scares) = self.garland.take_scare_event() {
                if scares == crate::garland::CAT_RAGE_SCARES.saturating_sub(2) {
                    self.show_toast(format!(
                        "Кот шипит и выпускает когти… ({scares}/{})",
                        crate::garland::CAT_RAGE_SCARES
                    ));
                } else if scares == crate::garland::CAT_RAGE_SCARES.saturating_sub(1) {
                    self.show_toast(format!(
                        "Кот в ярости! Ещё раз — и он сломает Noctune ({scares}/{})",
                        crate::garland::CAT_RAGE_SCARES
                    ));
                } else if scares >= crate::garland::CAT_RAGE_SCARES {
                    self.show_toast("Кот не выдержал и расцарапал приложение!");
                }
            }
            if self.garland.has_interactive_motion() {
                animating = true;
            } else if !news_suppresses_bg && (playing_lights || self.garland.has_audio_motion()) {
                ambient_animating = true;
            }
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
                self.toast_undo = None;
            }
        }

        // 10. Karaoke auto-scroll
        if self.lyrics_user_cooldown > 0.0 {
            self.lyrics_user_cooldown = (self.lyrics_user_cooldown - dt).max(0.0);
            animating = true;
        } else if !news_suppresses_bg && self.step_karaoke_autoscroll(dt) {
            animating = true;
        }

        // 11. GPU Visualizer ballistics — strictly VSync-gated to visible surfaces!
        let playing_audio = self.ui.is_playing && !self.ui.is_buffering;
        let viz_visible = self.ui.settings.modules.visualizer
            && (self.fullscreen
                || (self.visualizer_dock_open
                    && matches!(
                        self.layout_mode(),
                        noctune_cache::LayoutMode::Classic | noctune_cache::LayoutMode::LiquidGlass
                    ))
                || (!self.fullscreen
                    && self.right_open
                    && (self.right_tab == RightTab::Eq
                        || (self.visualizer_dock_open
                            && self.right_tab == RightTab::NowPlaying
                            && matches!(
                                self.layout_mode(),
                                noctune_cache::LayoutMode::RightPlayer
                                    | noctune_cache::LayoutMode::MobileHub
                            ))))
                || self.page == Page::Eq
                || (self.page == Page::Modules
                    && self.expanded_module == Some("visualizer")));
        self.core.set_spectrum_ui_active(
            window.is_visible() && !news_suppresses_bg && (self.lights_visible || viz_visible),
        );
        if viz_visible && !news_suppresses_bg {
            let raw_spec = if playing_audio {
                self.core.spectrum()
            } else {
                [0.0; 32]
            };
            self.visualizer_state.step(raw_spec, dt, playing_audio);
            ambient_animating |= playing_audio || self.visualizer_state.is_settling();
        } else if self.visualizer_state.is_settling() {
            self.visualizer_state.step([0.0; 32], dt, false);
        }

        // Request next compositor VSync frame ONLY while something is actively moving!
        animating |= self.fireworks.elapsed().is_some();
        animating |= !news_suppresses_bg && self.page == Page::Wave && self.ui.wave_active && playing_audio;
        let cat_jam_visible = !news_suppresses_bg
            && playing_audio
            && self.ui.settings.modules.cat_jam
            && (self.fullscreen
                || (matches!(
                    self.layout_mode(),
                    noctune_cache::LayoutMode::Classic | noctune_cache::LayoutMode::LiquidGlass
                ) && ((self.viewport_w - 460.0) * 0.5) >= self.s(310.0))
                || (matches!(
                    self.layout_mode(),
                    noctune_cache::LayoutMode::RightPlayer | noctune_cache::LayoutMode::MobileHub
                ) && self.right_open
                    && self.right_tab == RightTab::NowPlaying));
        ambient_animating |= cat_jam_visible;
        let visible = window.is_visible();
        self.frame_pending = animating && visible;
        if self.frame_pending {
            self.ambient_frame_task = None;
            window.request_animation_frame();
        } else if ambient_animating && visible {
            if self.ambient_frame_task.is_none() {
                let interval = ambient_frame_interval(
                    self.is_liquid_glass(),
                    self.ui.settings.desktop_fps,
                    monitor_hz,
                );
                self.ambient_frame_task = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(interval).await;
                    let _ = this.update(cx, |this, cx| {
                        this.ambient_frame_task = None;
                        cx.notify();
                    });
                }));
            }
        } else {
            self.ambient_frame_task = None;
        }
    }
}

fn hz_from_refresh_interval(interval: Duration) -> Option<u32> {
    let secs = interval.as_secs_f64();
    if !secs.is_finite() || secs <= 0.0 {
        return None;
    }
    let hz = (1.0 / secs).round() as u32;
    (hz > 1).then_some(hz)
}

fn frame_interval_for_display(fps: u16, hz: Option<u32>) -> Option<Duration> {
    let display = hz.filter(|&h| h > 1).map(|h| Duration::from_secs_f64(1.0 / f64::from(h)));
    desktop_frame_interval(fps).max(display)
}

#[test]
fn display_sync_respects_lower_manual_caps_and_monitor_changes() {
    assert_eq!(frame_interval_for_display(0, Some(60)), desktop_frame_interval(60));
    assert_eq!(frame_interval_for_display(240, Some(120)), desktop_frame_interval(120));
    assert_eq!(frame_interval_for_display(30, Some(144)), desktop_frame_interval(30));
    assert_eq!(frame_interval_for_display(0, Some(144)), Some(Duration::from_secs_f64(1. / 144.)));
    assert_eq!(frame_interval_for_display(0, None), None);
    assert_eq!(frame_interval_for_display(0, Some(1)), None);
}

fn ambient_frame_interval(liquid_glass: bool, fps: u16, hz: Option<u32>) -> Duration {
    let base = if liquid_glass {
        Duration::from_millis(33)
    } else {
        Duration::from_millis(16)
    };
    frame_interval_for_display(fps, hz).map_or(base, |cap| base.max(cap))
}

fn desktop_frame_interval(fps: u16) -> Option<Duration> {
    match fps {
        30 | 60 | 120 | 240 => Some(Duration::from_secs_f64(1.0 / f64::from(fps))),
        _ => None,
    }
}

#[test]
fn ambient_frame_pacing_respects_theme_and_cap() {
    assert_eq!(ambient_frame_interval(true, 0, None), Duration::from_millis(33));
    assert_eq!(ambient_frame_interval(true, 240, None), Duration::from_millis(33));
    assert_eq!(ambient_frame_interval(true, 120, None), Duration::from_millis(33));
    assert_eq!(ambient_frame_interval(true, 60, None), Duration::from_millis(33));
    assert_eq!(
        ambient_frame_interval(true, 30, None),
        Duration::from_secs_f64(1.0 / 30.0)
    );
    assert_eq!(ambient_frame_interval(true, 0, Some(60)), Duration::from_millis(33));
    assert_eq!(ambient_frame_interval(true, 0, Some(144)), Duration::from_millis(33));
    assert_eq!(ambient_frame_interval(false, 0, None), Duration::from_millis(16));
    assert_eq!(ambient_frame_interval(false, 240, None), Duration::from_millis(16));
    assert_eq!(ambient_frame_interval(false, 120, None), Duration::from_millis(16));
    assert_eq!(
        ambient_frame_interval(false, 60, None),
        Duration::from_secs_f64(1.0 / 60.0)
    );
    assert_eq!(
        ambient_frame_interval(false, 30, None),
        Duration::from_secs_f64(1.0 / 30.0)
    );
    assert_eq!(
        ambient_frame_interval(false, 0, Some(60)),
        Duration::from_secs_f64(1.0 / 60.0)
    );
    assert_eq!(ambient_frame_interval(false, 0, Some(144)), Duration::from_millis(16));
}

#[test]
fn desktop_frame_presets() {
    assert_eq!(desktop_frame_interval(0), None);
    assert_eq!(desktop_frame_interval(1), None);
    for fps in [30, 60, 120, 240] {
        let period = desktop_frame_interval(fps).unwrap();
        assert!((period.as_secs_f64() * f64::from(fps) - 1.0).abs() < 1e-6);
    }
}


impl Render for NoctuneApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Track live viewport size for responsive breakpoints & apply global UI scale
        let vp = window.viewport_size();
        self.viewport_w = f32::from(vp.width).max(320.0);
        self.viewport_h = f32::from(vp.height).max(320.0);
        self.step_vsync_frame(window, cx);
        self.reconcile_debug_hud_state(window, cx);
        if (self.ui_scale - self.applied_rem_scale).abs() > 0.001 {
            window.set_rem_size(px(16.0 * self.ui_scale));
            self.applied_rem_scale = self.ui_scale;
        }

        let cur_mode = self.layout_mode();
        let cur_effective_mat = if window.increased_contrast() || !window.supports_gpu_liquid_glass() {
            noctune_cache::GlassMaterialMode::Solid
        } else {
            self.ui.settings.desktop_glass_material
        };
        if self.last_window_layout_mode != Some(cur_mode)
            || self.last_window_glass_material != Some(cur_effective_mat)
        {
            self.sync_window_background_appearance(cur_mode, window);
        }
        let is_lg = cur_mode == noctune_cache::LayoutMode::LiquidGlass;
        theme::set_liquid_glass_active(is_lg);

        let dragging_edge = self.dragging_resize.map(|d| d.edge);

        let failed_cover_paths = self.cover_cache.update(cx, |cache, cx| {
            cache.begin_frame();
            cache.sweep_stale(window, cx);
            let paths = cache.take_failed_local_paths();
            for p in &paths {
                cache.clear_failed_for_path(p);
            }
            paths
        });
        if !failed_cover_paths.is_empty() {
            let mut retry_pairs: Vec<(Option<String>, PathBuf)> = Vec::new();
            let mut removed_urls: HashSet<String> = HashSet::new();
            for bad_path in failed_cover_paths {
                let matched_urls: Vec<String> = self
                    .cover_paths
                    .iter()
                    .filter(|(_, p)| *p == &bad_path)
                    .map(|(u, _)| u.clone())
                    .collect();
                if matched_urls.is_empty() {
                    retry_pairs.push((None, bad_path));
                } else {
                    for u in matched_urls {
                        self.cover_paths.remove(&u);
                        self.cover_ambients.remove(&u);
                        self.sampling_ambients.remove(&u);
                        self.requested_covers.borrow_mut().remove(&u);
                        self.requested_cover_at.borrow_mut().remove(&u);
                        removed_urls.insert(u.clone());
                        retry_pairs.push((Some(u), bad_path.clone()));
                    }
                }
            }
            if !removed_urls.is_empty() {
                self.cover_path_order.retain(|u| !removed_urls.contains(u));
            }
            let core = self.core.clone();
            self.rt.spawn(async move {
                for (url, bad_path) in retry_pairs {
                    core.invalidate_cover(url.as_deref(), &bad_path);
                    if let Some(u) = url {
                        core.request_cover(u);
                    }
                }
            });
        }

        let root_div = div()
            .image_cache(self.cover_cache.clone())
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.active_field != ActiveField::None
                        && this.active_field != ActiveField::ModalInput
                        && this.active_field != ActiveField::PowerBar
                    {
                        this.active_field = ActiveField::None;
                        this.input_select_all = false;
                        cx.notify();
                    }
                }),
            )
            // Mouse Back / Forward side buttons (browser & Spotify style!)
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|this, _, _, cx| this.go_back(cx)),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|this, _, _, cx| this.go_forward(cx)),
            )
            // Two-finger horizontal trackpad swipe Back / Forward (macOS & precision touchpads)
            .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                if this.auth_required
                    || this.input_modal.is_some()
                    || this.yt_versions_modal.is_some()
                    || this.yt_import_modal_open
                    || this.playlist_picker_track.is_some()
                    || this.power_bar_open
                    || this.context_menu.is_some()
                    || this.lib_context_menu.is_some()
                    || this.artist_context_menu.is_some()
                    || this.folder_context_menu.is_some()
                    || this.folder_popover.is_some()
                    || this.connect_popover.is_some()
                    || this.settings_open
                {
                    this.trackpad_nav.reset();
                    return;
                }
                let can_back = this.fullscreen || !this.back_stack.is_empty();
                let can_forward = !this.fullscreen && !this.forward_stack.is_empty();
                let prev_ind = this.trackpad_nav.indicator(can_back, can_forward);
                match this.trackpad_nav.on_scroll(ev, can_back, can_forward) {
                    TrackpadNavAction::Back => {
                        if this.fullscreen {
                            this.fullscreen = false;
                            cx.notify();
                        } else {
                            this.go_back(cx);
                        }
                        cx.stop_propagation();
                    }
                    TrackpadNavAction::Forward => {
                        this.go_forward(cx);
                        cx.stop_propagation();
                    }
                    TrackpadNavAction::None => {
                        let new_ind = this.trackpad_nav.indicator(can_back, can_forward);
                        if prev_ind != new_ind {
                            cx.notify();
                        }
                    }
                }
            }))
            .size_full()
            .font_family(if cfg!(target_os = "windows") {
                "Segoe UI"
            } else if cfg!(target_os = "macos") {
                ".AppleSystemUIFont"
            } else {
                "Adwaita Sans"
            })
            .text_color(theme::text_primary())
            .when(!is_lg, |d| d.bg(theme::bg_outer()).pt(px(self.top_inset())))
            .relative()
            .child(self.panel_resize_capture(cx));

        let toast_ease = theme::smoothstep(self.toast_anim);

        if self.auth_required {
            let auth_root = if is_lg {
                let alpha = self.liquid_glass_canvas_alpha(self.glass_profile(window));
                root_div
                    .bg(theme::with_alpha(theme::bg_outer(), alpha))
                    .pt(px(self.top_inset()))
            } else {
                root_div
            };
            let auth = self
                .with_garland(
                    auth_root
                        .child(self.render_auth(cx))
                        .when_some(self.fireworks.elapsed(), |d, t| {
                            d.child(crate::fireworks::render(t))
                        }),
                    cx,
                )
                .when_some(self.render_update_banner(cx), |d, banner| d.child(banner))
                .when_some(self.toast_text.clone(), |d, msg| {
                    let b = 24.0 - (1.0 - toast_ease) * 16.0;
                    d.child(self.render_toast_banner(b, toast_ease, msg, cx))
                });
            return auth;
        }

        let fully_fullscreen = self.fullscreen && self.fs_anim >= 1.0;

        let layout_mode = self.layout_mode();
        // In MobileHub the right dock holds all primary navigation & playback — never allow stranding.
        if layout_mode == noctune_cache::LayoutMode::MobileHub && !self.right_open {
            self.right_open = true;
            self.right_width_anim = 1.0;
        }
        let show_left_sidebar = layout_mode != noctune_cache::LayoutMode::MobileHub;
        // In RightPlayer, if the user collapses the right dock, automatically restore the bottom player bar
        // so seek/volume/prev/next/shuffle/repeat are never lost.
        let show_bottom_player = layout_mode == noctune_cache::LayoutMode::Classic
            || (layout_mode == noctune_cache::LayoutMode::RightPlayer && !self.right_open);
        let has_bottom_dock =
            show_bottom_player || layout_mode == noctune_cache::LayoutMode::LiquidGlass;
        let viz_dock_h = if has_bottom_dock
            && self.ui.settings.modules.visualizer
            && self.visualizer_dock_open
            && !self.fullscreen
        {
            if layout_mode == noctune_cache::LayoutMode::LiquidGlass {
                self.s(56.0) + 10.0
            } else {
                self.s(68.0)
            }
        } else {
            0.0
        };
        let remote_banner_h = if (self.fullscreen || has_bottom_dock)
            && self.ui.connect.target.is_remote()
        {
            self.s(28.0)
        } else {
            0.0
        };
        let base_toast_bottom = if self.fullscreen {
            self.s(80.0) + remote_banner_h + 14.0
        } else if layout_mode == noctune_cache::LayoutMode::LiquidGlass {
            16.0 + self.s(74.0) + viz_dock_h + remote_banner_h + 12.0
        } else if show_bottom_player {
            self.s(80.0) + viz_dock_h + remote_banner_h + 12.0
        } else if layout_mode == noctune_cache::LayoutMode::MobileHub && self.right_open {
            self.s(64.0) + 12.0
        } else {
            20.0
        };
        let toast_bottom = base_toast_bottom - (1.0 - toast_ease) * 16.0;

        let out = if fully_fullscreen {
            root_div.flex().flex_col()
        } else {
            let center_body: gpui::AnyElement = match self.page.clone() {
                Page::Home => self.render_home(cx).into_any_element(),
                Page::Wave => self.render_wave(cx).into_any_element(),
                Page::AiPlaylist => self.render_ai_playlist(cx).into_any_element(),
                Page::Search => self.render_search(cx).into_any_element(),
                Page::Collection(t) => self.render_collection(t, cx).into_any_element(),
                Page::Artist(_) => self.render_artist_detail(cx).into_any_element(),
                Page::Album(_) => self.render_album_detail(cx).into_any_element(),
                Page::Playlist { .. } => self.render_playlist_detail(cx).into_any_element(),
                Page::Modules => self.render_modules_page(cx).into_any_element(),
                Page::Stats => self.render_stats_page(cx).into_any_element(),
                Page::Eq => self.render_eq_studio(cx).into_any_element(),
                Page::Profile => self.render_profile(cx).into_any_element(),
                Page::Settings => self.render_home(cx).into_any_element(),
            };

            if layout_mode == noctune_cache::LayoutMode::LiquidGlass {
                self.render_liquid_glass_shell(root_div, center_body, window, cx)
            } else {
                // Smooth ambient tint morph + pure GPU opacity page fade (zero pixel jumping!)
                let tint = self.cur_header_tint;
                let page_ease = self.page_opacity();

                let center_island = div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(
                        div()
                            .size_full()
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
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .child(
                                        div()
                                            .w_full()
                                            .min_h_full()
                                            .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                                                if this.center_scroll.on_wheel(ev) {
                                                    cx.stop_propagation();
                                                    cx.notify();
                                                }
                                            }))
                                            .opacity(page_ease)
                                            .relative()
                                            .top(px(self.profile_enter_offset(cx.reduce_motion())))
                                            .child(center_body),
                                    ),
                            ),
                    )
                    .when(self.snow_visible, |d| {
                        d.child(crate::snow::render_snow_cap(11, 8.5, 10.0))
                    });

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
                    .when(!show_bottom_player, |d| d.pb_2());
                if show_left_sidebar {
                    workspace = workspace
                        .child(self.render_sidebar(cx))
                        .when(self.sidebar_collapse == 0.0, |d| d.child(left_handle))
                        .when(self.sidebar_collapse > 0.0, |d| d.child(div().w(px(8.)).flex_shrink_0()));
                }
                workspace = workspace.child(center_island);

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

                let mut main_col = root_div.flex().flex_col().child(workspace);
                if show_bottom_player
                    && self.ui.settings.modules.visualizer
                    && self.visualizer_dock_open
                    && !self.fullscreen
                {
                    let cur_style = self.ui.settings.modules.visualizer_style.clone();
                    let mode_pill = |id: &'static str, key: &'static str, label: &'static str| {
                        let active = cur_style == key;
                        div()
                            .id(id)
                            .px_2()
                            .py_0p5()
                            .rounded_full()
                            .cursor_pointer()
                            .text_size(px(10.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .bg(if active {
                                theme::accent_gold()
                            } else {
                                rgba(0x00000055).into()
                            })
                            .text_color(if active {
                                theme::text_on_accent()
                            } else {
                                theme::text_secondary()
                            })
                            .hover(|s| {
                                if active {
                                    s.bg(theme::accent_gold_hover())
                                } else {
                                    s.bg(theme::bg_chip_hover()).text_color(theme::white())
                                }
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.ui.settings.modules.visualizer_style = key.into();
                                this.core.mutate_settings(|s| {
                                    s.modules.visualizer_style = key.into();
                                });
                                cx.notify();
                            }))
                            .child(label)
                    };
                    main_col = main_col.child(
                        div()
                            .relative()
                            .w_full()
                            .h(self.spx(68.))
                            .flex_shrink_0()
                            .px_4()
                            .bg(theme::bg_recessed())
                            .border_t_1()
                            .border_color(theme::hairline())
                            .flex()
                            .items_center()
                            .child(crate::visualizer::render_visualizer(
                                &self.visualizer_state,
                                &cur_style,
                                theme::accent_gold(),
                                theme::accent_secondary(),
                                self.s(62.0),
                                true,
                            ))
                            .child(
                                div()
                                    .absolute()
                                    .top_1p5()
                                    .right_3()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_full()
                                    .bg(rgba(0x00000072))
                                    .border_1()
                                    .border_color(theme::hairline())
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(mode_pill("dock_viz_bars", "bars", "Спектр"))
                                    .child(mode_pill("dock_viz_wave", "wave", "Волна"))
                                    .child(mode_pill("dock_viz_radial", "radial", "Кольцо"))
                                    .child(
                                        div()
                                            .id("dock_viz_close")
                                            .p_0p5()
                                            .rounded_full()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(theme::bg_chip()))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.visualizer_dock_open = false;
                                                cx.notify();
                                            }))
                                            .child(icon(Icon::Close, 11.0, theme::text_muted())),
                                    ),
                            ),
                    );
                }
                if show_bottom_player {
                    main_col.child(self.render_player_bar("main", false, cx))
                } else {
                    main_col
                }
            }
        };

        let overlay_fade = 0.20 + 0.80 * theme::smoothstep(self.overlay_anim);
        let elem = self.with_garland(
            out.when(self.fullscreen || self.fs_anim > 0.01, |d| {
                d.child(self.render_fullscreen(cx))
            })
            .when_some(self.fireworks.elapsed(), |d, t| {
                d.child(crate::fireworks::render(t))
            }),
            cx,
        )
            .when(!self.settings_open && self.settings_motion.main <= 0.0, |d| {
                d.when_some(self.side_scrollbar(cx), |d, bar| d.child(bar))
            })
            // Layer-1 + Layer-2 Settings modal BELOW input/import modals, context menus, and news/update overlays.
            .when(self.settings_open || self.settings_motion.main > 0.0, |d| {
                d.child(self.render_settings_modal(window, cx))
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
            .when_some(self.connect_popover, |d, pop| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .opacity(overlay_fade)
                        .child(self.render_connect_popover(&pop, cx)),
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
            .when_some(self.artist_context_menu.clone(), |d, menu| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .opacity(overlay_fade)
                        .child(self.render_artist_context_menu(&menu, cx)),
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
            })
            .when_some(self.yt_versions_modal.clone(), |d, modal| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .opacity(overlay_fade)
                        .child(self.render_yt_versions_modal(&modal, cx)),
                )
            })
            .when(self.yt_import_modal_open, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .opacity(overlay_fade)
                        .child(self.render_yt_import_modal(cx)),
                )
            })
            .when(self.power_bar_open, |d| {
                d.child(self.render_power_bar(cx))
            })
            .when_some(self.render_update_banner(cx), |d, banner| d.child(banner))
            .when_some(
                self.trackpad_nav
                    .indicator(
                        self.fullscreen || !self.back_stack.is_empty(),
                        !self.fullscreen && !self.forward_stack.is_empty(),
                    ),
                |d, (is_back, progress)| {
                    let ready = progress >= 0.85;
                    let slide_px = -18.0 + 36.0 * progress;
                    let badge = div()
                        .w(px(44.0))
                        .h(px(44.0))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .border_1()
                        .border_color(if ready {
                            theme::accent_gold()
                        } else {
                            theme::hairline()
                        })
                        .bg(if ready {
                            theme::accent_gold()
                        } else {
                            rgba(0x141418e6).into()
                        })
                        .text_color(if ready {
                            theme::text_on_accent()
                        } else {
                            theme::white()
                        })
                        .text_2xl()
                        .font_weight(FontWeight::BOLD)
                        .opacity((0.35 + 0.65 * progress).clamp(0.0, 1.0))
                        .child(if is_back { "‹" } else { "›" });
                    let anchor = div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .flex()
                        .items_center()
                        .child(badge);
                    let positioned = if is_back {
                        anchor.left(px(slide_px))
                    } else {
                        anchor.right(px(slide_px))
                    };
                    d.child(positioned)
                },
            )
            .when_some(self.toast_text.clone(), |d, msg| {
                d.child(self.render_toast_banner(toast_bottom, toast_ease, msg, cx))
            });

        // Kick off fetching for any newly rendered uncached covers immediately!
        self.flush_pending_covers();
        elem
    }
}

pub(super) fn mask_secret_value(value: &str, reveal_tail: bool) -> String {
    let count = value.chars().count();
    if reveal_tail && count > 10 {
        let tail: String = value.chars().skip(count - 4).collect();
        format!("{}{}", "•".repeat((count - 4).min(24)), tail)
    } else {
        "•".repeat(count.min(28))
    }
}

fn volume_to_pct(volume: f32) -> u32 {
    if volume.is_finite() {
        (volume.clamp(0.0, 2.0) * 100.0).round() as u32
    } else {
        0
    }
}

fn cover_retry_cooldown(attempts: u8) -> Duration {
    let shift = attempts.saturating_sub(1).min(3);
    Duration::from_secs(30u64 << shift)
}

fn is_track_ambient_cover_url(track: &Track, url: &str) -> bool {
    [600, 400, 300, 200, 100]
        .iter()
        .any(|&sz| track.cover_url(sz).as_deref() == Some(url))
}

fn resolve_garland_bpm(dj_bpm: Option<f32>, wave_bpm: Option<f32>) -> Option<f32> {
    dj_bpm
        .filter(|b| b.is_finite() && *b > 0.0)
        .or_else(|| wave_bpm.filter(|b| b.is_finite() && *b > 0.0))
}

fn update_release_url(tag: &str) -> String {
    format!("https://github.com/{}/releases/tag/{tag}", updater::GITHUB_REPO)
}

#[cfg(test)]
fn compute_scroll_target_for_anchor(
    cur_y: f32,
    vp_top: f32,
    anchor_screen_y: f32,
    max_y: f32,
    top_padding: f32,
) -> f32 {
    (cur_y - (anchor_screen_y - vp_top) + top_padding).clamp(-max_y.max(0.0), 0.0)
}

#[cfg(test)]
mod tests {
    use super::{
        compute_scroll_target_for_anchor, hz_from_refresh_interval, is_track_ambient_cover_url,
        resolve_garland_bpm, update_release_url,
    };
    use noctune_api::Track;
    use std::time::Duration;

    #[test]
    fn hz_from_refresh_interval_parses_standard_rates() {
        for hz in [60u32, 120, 144, 240] {
            let interval = Duration::from_secs_f64(1.0 / f64::from(hz));
            assert_eq!(hz_from_refresh_interval(interval), Some(hz));
        }
        assert_eq!(hz_from_refresh_interval(Duration::ZERO), None);
        assert_eq!(hz_from_refresh_interval(Duration::from_secs(1)), None);
    }

    #[test]
    fn ambient_cover_url_matches_all_supported_sizes_including_100() {
        let track = Track {
            id: "42".into(),
            cover_uri: Some("avatars.yandex.net/get-music-content/1/2/%%".into()),
            ..Default::default()
        };
        for sz in [600, 400, 300, 200, 100] {
            let url = track.cover_url(sz).expect("cover url");
            assert!(
                is_track_ambient_cover_url(&track, &url),
                "expected size {sz} to match ambient cover URL"
            );
        }
        assert!(!is_track_ambient_cover_url(
            &track,
            "https://avatars.yandex.net/get-music-content/other/300x300"
        ));
    }

    #[test]
    fn garland_bpm_falls_back_to_wave_track_params_when_dj_analysis_missing() {
        assert_eq!(resolve_garland_bpm(Some(142.0), Some(128.0)), Some(142.0));
        assert_eq!(resolve_garland_bpm(None, Some(165.0)), Some(165.0));
        assert_eq!(resolve_garland_bpm(Some(0.0), Some(150.0)), Some(150.0));
        assert_eq!(resolve_garland_bpm(None, Some(f32::NAN)), None);
        assert_eq!(resolve_garland_bpm(None, None), None);
    }

    #[test]
    fn update_release_url_uses_github_repo_and_tag() {
        assert_eq!(
            update_release_url("v1.9.0"),
            format!(
                "https://github.com/{}/releases/tag/v1.9.0",
                noctune_core::updater::GITHUB_REPO
            )
        );
    }

    #[test]
    fn scroll_target_for_anchor_is_invariant_to_current_scroll_offset() {
        // Viewport top at 100, updates card at content_y = 950, max_y = 1200, pad = 24
        let from_top = compute_scroll_target_for_anchor(0.0, 100.0, 1050.0, 1200.0, 24.0);
        let from_mid = compute_scroll_target_for_anchor(-400.0, 100.0, 650.0, 1200.0, 24.0);
        assert!((from_top - (-926.0)).abs() < 0.01);
        assert!((from_mid - (-926.0)).abs() < 0.01);
        // Clamps to [-max_y, 0.0]
        assert_eq!(
            compute_scroll_target_for_anchor(0.0, 100.0, 2000.0, 1200.0, 24.0),
            -1200.0
        );
        assert_eq!(
            compute_scroll_target_for_anchor(0.0, 100.0, 110.0, 1200.0, 24.0),
            0.0
        );
    }
}

