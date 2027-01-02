//! Slim GPUI-disciplined application coordinator for Noctune mobile.

use crate::runtime;
use crate::screens;
use crate::state::{
    active_cover_paths, active_cover_urls, eq_preset, render_snapshot, ChoiceEntry, ChoiceValue,
    ConnectSheetMode, EntryAction, LibrarySubTab, MobileState, NavRoute, OpenedCollection,
    PendingDetailLoad, PlaybackStamp, PlayerRailTarget, StorageReport, UiAction, YtInputModalKind,
    YtVersionsSheetState, MAX_IMAGE_CACHE_COVERS,
};
use crate::widgets::lists::visible_cover;
use crate::widgets::route_stage::{RouteStageAction, RouteStageWidgetRefExt};
use makepad_widgets::event::{DigitDevice, FingerCancelEvent, VirtualKeyboardEvent};
use makepad_widgets::makepad_draw::image_cache::{
    evict_image_from_cache, AsyncImageLoad, ImageCache,
};
use makepad_widgets::*;
use noctune_api::{
    load_saved_auth, Album, AlbumWithTracks, ArtistBriefInfo, Pager, Playlist, SearchResponse,
    Track,
};
use noctune_audio::EqSettings;
use noctune_cache::MusicProviderMode;
use noctune_core::{CoreNotification, JamRole, UnifiedSearchResponse};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{mpsc, Arc};

app_main!(App, font_set: System);

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    let app = startup() do #(App::script_component(vm)){
        ui: Root{
            main_window := Window{
                pass.clear_color: #x000000
                window.inner_size: vec2(412, 860)
                window.title: "Noctune"
                body +: {
                    width: Fill height: Fill
                    flow: Overlay
                    interface_host := mod.widgets.InterfaceHost{
                        width: Fill height: Fill
                        classic_layout := mod.widgets.ClassicAppShellRoot{}
                        monolith_layout := mod.widgets.AppShellRoot{}
                        liquid_glass_layout := mod.widgets.LiquidGlassAppShellRoot{}
                    }
                    launch_layer := SolidView{
                        visible: false width: Fill height: Fill align: Center
                        draw_bg.color: #x08080a
                        launch_mark := View{
                            width: Fit height: Fit flow: Right spacing: 12 align: Center
                            View{
                                width: Fit height: 38 flow: Right spacing: 3 align: Center
                                launch_bar_0 := RoundedView{ width: 4 height: 12 draw_bg.border_radius: 2.0 }
                                launch_bar_1 := RoundedView{ width: 4 height: 25 draw_bg.border_radius: 2.0 }
                                launch_bar_2 := RoundedView{ width: 4 height: 36 draw_bg.border_radius: 2.0 }
                                launch_bar_3 := RoundedView{ width: 4 height: 21 draw_bg.border_radius: 2.0 }
                                launch_bar_4 := RoundedView{ width: 4 height: 14 draw_bg.border_radius: 2.0 }
                            }
                            launch_title := Label{
                                text: "Noctune" padding: 0
                                draw_text.text_style: theme.font_bold{font_size: 22.0}
                            }
                        }
                    }
                }
            }
        }
    }
    app
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum TickCadence {
    #[default]
    Stopped,
    IdleForeground,
    Active,
}

fn image_cache_limit() -> usize {
    MAX_IMAGE_CACHE_COVERS
}

fn apply_first_run_monolith_defaults(settings: &mut noctune_cache::AppSettings) {
    if settings.mobile_interface == crate::state::MobileInterface::Classic
        && settings.mobile_alternate_theme.is_none()
    {
        settings.switch_mobile_interface(crate::state::MobileInterface::Monolith);
        if settings.theme_accent == "gold" {
            settings.theme_accent = "amber".to_owned();
        }
    }
}

fn is_rail_route(route: NavRoute) -> bool {
    matches!(route, NavRoute::Queue | NavRoute::DjMix | NavRoute::Equalizer)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NavTransition {
    Auto,
    Instant,
    Push,
    Pop,
    IntraPush,
}

fn classify_nav_transition(
    from: NavRoute,
    to: NavRoute,
    state: &MobileState,
) -> NavTransition {
    if from == to {
        if to == NavRoute::Library
            && (state.opened_playlist.is_some()
                || state.opened_artist.is_some()
                || state.folder.is_some())
        {
            return NavTransition::IntraPush;
        }
        return NavTransition::Instant;
    }

    if is_rail_route(from) && is_rail_route(to) {
        return match (from, to) {
            (NavRoute::Queue, NavRoute::DjMix) => NavTransition::Push,
            (NavRoute::DjMix, NavRoute::Queue) => NavTransition::Pop,
            _ => NavTransition::Instant,
        };
    }

    let entering_child = matches!(
        to,
        NavRoute::Studio
            | NavRoute::Stats
            | NavRoute::Tree
            | NavRoute::Profile
            | NavRoute::Equalizer
            | NavRoute::Queue
            | NavRoute::DjMix
            | NavRoute::Search
    )
        || (to == NavRoute::Library && state.return_route == Some(from));
    if entering_child {
        return NavTransition::Push;
    }

    let leaving_child = matches!(
        from,
        NavRoute::Studio
            | NavRoute::Stats
            | NavRoute::Tree
            | NavRoute::Profile
            | NavRoute::Equalizer
            | NavRoute::Queue
            | NavRoute::DjMix
    ) || (from == NavRoute::Search && to == NavRoute::Home);
    if leaving_child {
        return NavTransition::Pop;
    }

    NavTransition::Instant
}

struct UncensorSearchOutcome {
    track: Track,
    result: Result<Vec<noctune_core::uncensor::UncensorCandidate>, String>,
}

struct LocalScanOutcome {
    target_track: Option<Track>,
    dir: PathBuf,
    files: Vec<noctune_core::uncensor::LocalAudioFile>,
    error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ProviderCapabilities {
    has_ym: bool,
    has_yt: bool,
}

impl ProviderCapabilities {
    fn can_load_id(self, id: &str) -> bool {
        if id.starts_with(noctune_api::YT_ID_PREFIX) {
            self.has_yt
        } else {
            self.has_ym
        }
    }

    fn can_search(self) -> bool {
        self.has_ym || self.has_yt
    }
}

#[derive(Script)]
pub struct App {
    #[live]
    ui: WidgetRef,
    #[rust]
    state: MobileState,
    #[rust]
    player_driver: screens::player::PlayerDriver,
    #[rust]
    sheet_driver: screens::overlays::SheetDriver,
    #[rust]
    tick_timer: Timer,
    #[rust]
    launch_frame: Option<NextFrame>,
    #[rust]
    launch_pending: bool,
    #[rust]
    launch_start: Option<std::time::Instant>,
    #[rust]
    tick_cadence: TickCadence,
    #[rust]
    search_timer: Timer,
    #[rust]
    bg_sync_dirty: bool,
    #[rust]
    auth_flow: Option<crate::login::Login>,
    #[rust]
    storage_rx: Option<mpsc::Receiver<StorageReport>>,
    #[rust]
    search_rx: Option<mpsc::Receiver<(u64, String, Option<SearchResponse>)>>,
    #[rust]
    wave_rx: Option<mpsc::Receiver<Option<Track>>>,
    #[rust]
    uncensor_search_rx: Option<mpsc::Receiver<UncensorSearchOutcome>>,
    #[rust]
    local_scan_rx: Option<mpsc::Receiver<LocalScanOutcome>>,
    #[rust]
    pending_bg_toasts: Vec<String>,
    #[rust]
    pending_bg_detail_scroll: Option<bool>,
    #[rust]
    pending_bg_yt_versions: bool,
}

impl ScriptHook for App {
    fn on_after_apply(
        &mut self,
        vm: &mut ScriptVm,
        apply: &Apply,
        _scope: &mut Scope,
        _value: ScriptValue,
    ) {
        if matches!(apply, Apply::Rebake | Apply::Reload) {
            let reduce_transparency = runtime::get_core()
                .is_some_and(|c| c.state.read().settings.mobile_reduce_transparency);
            let solid = reduce_transparency || self.state.suspended;
            vm.with_cx_mut(|cx| {
                screens::clear_liquid_glass_held_snapshots(&self.ui, cx);
                screens::sync_liquid_glass_runtime(&self.ui, cx, solid);
            });
        }
    }
}

impl App {
    fn paint_launch(&self, cx: &mut Cx, fade: f32) {
        let palette = &self.state.palette;
        let layer = self.ui.widget(cx, ids!(launch_layer));
        let mut bg = palette.bg_outer;
        let mut ink = palette.text_primary;
        let mut accent = palette.accent_primary;
        bg.w = fade;
        ink.w = fade;
        accent.w = fade;
        crate::widgets::tint(cx, layer.clone(), bg);
        for id in [
            ids!(launch_bar_0) as &[LiveId], ids!(launch_bar_1), ids!(launch_bar_2),
            ids!(launch_bar_3), ids!(launch_bar_4),
        ] {
            crate::widgets::tint(cx, layer.widget(cx, id), accent);
        }
        layer.label(cx, ids!(launch_title)).set_text_color(cx, ink);
        if let Some(mut mark) = layer.view(cx, ids!(launch_mark)).borrow_mut() {
            mark.layout.padding.bottom = 14.0 * f64::from(fade);
        }
        layer.redraw(cx);
    }

    fn finish_launch(&mut self, cx: &mut Cx) {
        if self.launch_pending || self.launch_start.is_some() {
            self.launch_pending = false;
            self.launch_start = None;
            self.launch_frame = None;
            self.ui.view(cx, ids!(launch_layer)).set_visible(cx, false);
        }
    }

    fn has_current_track(&self) -> bool {
        runtime::get_core()
            .map(|c| c.state.read().current_track.is_some())
            .unwrap_or_else(|| render_snapshot().read().current_track_id.is_some())
    }

    /// Cancel all in-flight drag/slide/carousel/scrub gestures and restore shell/player visibility
    /// cleanly to `self.state.now_playing_open`. Must be invoked before opening modals/sheets,
    /// on suspend/auth interrupts, and whenever a modal intercepts input with a stranded `pull_height`.
    fn cancel_active_gestures(&mut self, cx: &mut Cx) {
        let was_sliding_or_pulling = self.state.pull_height.is_some()
            || self.state.player_slide.is_some()
            || self.player_driver.slide_frame.is_some();

        self.ui
            .route_stage(cx, ids!(content_area))
            .finish_immediately(cx);
        self.ui
            .route_stage(cx, ids!(np_stage_wrap))
            .finish_immediately(cx);

        if self.state.carousel.is_some() || self.player_driver.carousel_frame.is_some() {
            screens::player::clear_carousel(
                &self.ui,
                cx,
                &mut self.state,
                &mut self.player_driver,
            );
        }

        // Cancel any active `np_seek` scrub so finger capture and preview state cannot linger.
        let seek_widget = self.ui.widget(cx, ids!(np_seek));
        let seek_area = seek_widget.area();
        if let Some(digit_id) = cx.fingers.find_digit_for_captured_area(seek_area) {
            cx.fingers.cancel_digit(digit_id);
            let cancel_ev = Event::FingerCancel(FingerCancelEvent {
                window_id: CxWindowPool::id_zero(),
                digit_id,
                device: DigitDevice::Touch { uid: 0 },
                abs: dvec2(0.0, 0.0),
                time: 0.0,
                modifiers: KeyModifiers::default(),
            });
            seek_widget.handle_event(cx, &cancel_ev, &mut Scope::empty());
        }
        let seek_was_dragging = {
            let mut snap = render_snapshot().write();
            snap.route_transitioning = false;
            let was = snap.seek_dragging;
            if was {
                snap.seek_dragging = false;
                snap.seek_preview_frac = snap.progress_frac;
            }
            if snap.connect_volume_dragging {
                snap.connect_volume_dragging = false;
                snap.connect_volume_preview = snap.connect_volume;
            }
            was
        };
        if seek_was_dragging {
            seek_widget.redraw(cx);
        }

        self.state.reset_active_gestures();

        if was_sliding_or_pulling {
            screens::player::finish_slide(&self.ui, cx, &mut self.state, &mut self.player_driver);
        } else {
            self.player_driver.slide_frame = None;
            self.ui.view(cx, ids!(player_shade)).set_visible(cx, false);
            self.ui
                .view(cx, ids!(shell_view))
                .set_visible(cx, !self.state.now_playing_open);
            self.ui
                .view(cx, ids!(now_playing_overlay))
                .set_visible(cx, self.state.now_playing_open);
        }
    }

    /// Close all transient overlays and collapse `NowPlayingOverlay` before executing an explicit
    /// navigation so navigation never happens silently behind a sheet or the full-screen player.
    fn dismiss_overlays_for_navigation(&mut self, cx: &mut Cx) {
        self.cancel_active_gestures(cx);
        cx.set_key_focus(Area::Empty);
        cx.hide_text_ime();
        if self.state.choice_open {
            screens::overlays::close_choices(&self.ui, cx, &mut self.state, &mut self.sheet_driver);
        }
        if self.state.connect.sheet_open {
            screens::overlays::close_connect_sheet(
                &self.ui,
                cx,
                &mut self.state,
                &mut self.sheet_driver,
            );
        }
        if self.state.pending_track.is_some() {
            screens::overlays::close_track_actions(&self.ui, cx, &mut self.state);
        }
        if self.state.now_playing_open || self.state.lyrics_open {
            self.state.now_playing_open = false;
            self.state.lyrics_open = false;
            screens::player::finish_slide(&self.ui, cx, &mut self.state, &mut self.player_driver);
            screens::player::sync(
                &self.ui,
                cx,
                &self.state,
                runtime::get_core().as_deref(),
            );
        }
    }

    fn close_sibling_sheets(
        &mut self,
        cx: &mut Cx,
        keep_choice: bool,
        keep_connect: bool,
        keep_track_actions: bool,
    ) {
        if !keep_choice && self.state.choice_open {
            screens::overlays::close_choices(
                &self.ui,
                cx,
                &mut self.state,
                &mut self.sheet_driver,
            );
        }
        if !keep_connect && self.state.connect.sheet_open {
            screens::overlays::close_connect_sheet(
                &self.ui,
                cx,
                &mut self.state,
                &mut self.sheet_driver,
            );
        }
        if !keep_track_actions && self.state.pending_track.is_some() {
            screens::overlays::close_track_actions(&self.ui, cx, &mut self.state);
        }
    }

    fn open_choices_modal(
        &mut self,
        cx: &mut Cx,
        title: &str,
        hint: &str,
        options: Vec<ChoiceEntry>,
    ) {
        if self.state.auth_visible {
            return;
        }
        self.cancel_active_gestures(cx);
        cx.set_key_focus(Area::Empty);
        cx.hide_text_ime();
        self.close_sibling_sheets(cx, true, false, false);
        screens::overlays::open_choices(
            &self.ui,
            cx,
            &mut self.state,
            &mut self.sheet_driver,
            title,
            hint,
            options,
        );
    }

    fn open_yt_input_modal(&mut self, cx: &mut Cx, kind: YtInputModalKind, initial_text: &str) {
        if self.state.auth_visible {
            return;
        }
        self.cancel_active_gestures(cx);
        cx.set_key_focus(Area::Empty);
        cx.hide_text_ime();
        self.close_sibling_sheets(cx, true, false, false);
        screens::overlays::open_yt_input_sheet(
            &self.ui,
            cx,
            &mut self.state,
            &mut self.sheet_driver,
            kind,
            initial_text,
        );
    }

    fn open_connect_modal(
        &mut self,
        cx: &mut Cx,
        mode: ConnectSheetMode,
        core: Option<&noctune_core::PlayerCore>,
    ) {
        if self.state.auth_visible {
            return;
        }
        self.cancel_active_gestures(cx);
        cx.set_key_focus(Area::Empty);
        cx.hide_text_ime();
        self.close_sibling_sheets(cx, false, true, false);
        if !self.state.connect.sheet_open {
            self.state.connect.root_mode = mode;
        }
        screens::overlays::open_connect_sheet(
            &self.ui,
            cx,
            &mut self.state,
            &mut self.sheet_driver,
            mode,
            core,
        );
        self.ui
            .view(cx, ids!(btn_connect_back))
            .set_visible(cx, self.state.connect.connect_can_step_back());
    }

    fn open_track_actions_modal(
        &mut self,
        cx: &mut Cx,
        track: Track,
        slot: Option<(usize, u64)>,
    ) {
        if self.state.auth_visible {
            return;
        }
        self.cancel_active_gestures(cx);
        cx.set_key_focus(Area::Empty);
        cx.hide_text_ime();
        self.close_sibling_sheets(cx, false, false, true);
        screens::overlays::open_track_actions(&self.ui, cx, &mut self.state, track, slot);
    }

    fn show_auth_modal(&mut self, cx: &mut Cx, visible: bool, dismissible: bool) {
        self.cancel_active_gestures(cx);
        if visible {
            cx.set_key_focus(Area::Empty);
            cx.hide_text_ime();
            if self.state.choice_open {
                screens::overlays::close_choices(
                    &self.ui,
                    cx,
                    &mut self.state,
                    &mut self.sheet_driver,
                );
            }
            if self.state.connect.sheet_open {
                screens::overlays::close_connect_sheet(
                    &self.ui,
                    cx,
                    &mut self.state,
                    &mut self.sheet_driver,
                );
            }
            if self.state.pending_track.is_some() {
                screens::overlays::close_track_actions(&self.ui, cx, &mut self.state);
            }
            if self.state.now_playing_open {
                self.state.now_playing_open = false;
                screens::player::finish_slide(
                    &self.ui,
                    cx,
                    &mut self.state,
                    &mut self.player_driver,
                );
            }
            self.state.cancel_pending_detail_request();
        }
        screens::overlays::show_auth_overlay(&self.ui, cx, &mut self.state, visible, dismissible);
    }

    fn resync_open_sheets(&mut self, cx: &mut Cx) {
        if self.state.choice_open {
            screens::overlays::resync_open_choice(&self.ui, cx, &mut self.state);
        }
        if self.state.connect.sheet_open {
            screens::overlays::resync_open_connect(&self.ui, cx, &mut self.state);
            self.ui
                .view(cx, ids!(btn_connect_back))
                .set_visible(cx, self.state.connect.connect_can_step_back());
        }
        if let Some((track, slot)) = self.state.pending_track.clone() {
            if runtime::get_core().is_some() {
                let prev_confirm = self.state.confirm_download_removal;
                screens::overlays::open_track_actions(&self.ui, cx, &mut self.state, track, slot);
                self.state.confirm_download_removal = prev_confirm;
            } else {
                let artist_targets = crate::state::track_artist_targets(&track);
                let show_go_artist = !artist_targets.is_empty();
                let show_go_album = crate::state::track_album_id(&track).is_some();
                self.ui
                    .label(cx, ids!(action_title))
                    .set_text(cx, &track.display_title());
                self.ui
                    .label(cx, ids!(action_artist))
                    .set_text(cx, &track.artist_names());
                self.ui
                    .view(cx, ids!(btn_go_artist))
                    .set_visible(cx, show_go_artist);
                self.ui.label(cx, ids!(btn_go_artist.label)).set_text(
                    cx,
                    if artist_targets.len() > 1 {
                        "Артисты…"
                    } else {
                        "Перейти к артисту"
                    },
                );
                self.ui
                    .view(cx, ids!(btn_go_album))
                    .set_visible(cx, show_go_album);
                let screen_h = cx.display_context.screen_size.y;
                let top_inset = cx.display_context.safe_area_insets.top;
                let available = if screen_h > 1.0 {
                    (screen_h - top_inset).max(1.0)
                } else {
                    680.0
                };
                let bottom_pad =
                    screens::panel_bottom_padding(&self.ui, cx, ids!(track_actions_panel))
                        .unwrap_or(10.0);
                let mut walk = self.ui.widget(cx, ids!(track_actions_panel)).walk(cx);
                let avail_for_panel = (available - walk.margin.bottom.max(0.0)).max(160.0);
                let height = screens::overlays::compute_track_actions_height(
                    screens::is_classic(&self.ui, cx),
                    false,
                    slot.is_some(),
                    false,
                    false,
                    show_go_artist,
                    show_go_album,
                    bottom_pad,
                    avail_for_panel,
                );
                walk.height = Size::Fixed(height);
                screens::set_panel_walk(&self.ui, cx, ids!(track_actions_panel), walk);
                if screens::is_liquid_glass(&self.ui, cx) {
                    use crate::widgets::NoctuneGlassPaneWidgetRefExt;
                    self.ui
                        .noctune_glass_pane(cx, ids!(track_actions_panel))
                        .clear_held_snapshot();
                }
                self.ui.view(cx, ids!(track_actions)).set_visible(cx, true);
                self.ui.redraw(cx);
            }
        }
    }

    fn sync_liquid_glass_nav_captions(&self, cx: &mut Cx) {
        if self.state.interface != crate::state::MobileInterface::LiquidGlass {
            return;
        }
        let captions = self.state.effective_nav_labels(None);
        for id in [
            ids!(nav_home) as &[LiveId],
            ids!(nav_library),
            ids!(nav_jam),
            ids!(nav_settings),
        ] {
            let tab = self.ui.widget(cx, id);
            tab.widget(cx, ids!(idle.caption)).set_visible(cx, captions);
            tab.widget(cx, ids!(selected.caption))
                .set_visible(cx, captions);
            tab.widget(cx, ids!(selected.pill.caption))
                .set_visible(cx, captions);
        }
    }
    fn needs_active_tick(&self) -> bool {
        if self.state.suspended {
            return false;
        }
        if self.auth_flow.is_some()
            || self.search_rx.is_some()
            || self.wave_rx.is_some()
            || self.storage_rx.is_some()
            || self.uncensor_search_rx.is_some()
            || self.local_scan_rx.is_some()
            || self.player_driver.lyrics_rx.is_some()
            || self.state.toast_ticks > 0
            || self.state.metrics.enabled
            || (self.state.connect.sheet_open
                && self.state.connect.sheet_mode == ConnectSheetMode::CreateCode
                && self.state.connect.spake2_expires_at_ms.is_some())
        {
            return true;
        }
        runtime::get_core().is_some_and(|core| {
            let st = core.state.read();
            st.is_playing || st.is_buffering || st.dj_mixing
        })
    }

    fn update_tick_timer(&mut self, cx: &mut Cx) {
        let target = if self.state.suspended {
            TickCadence::Stopped
        } else if self.needs_active_tick() {
            TickCadence::Active
        } else {
            TickCadence::IdleForeground
        };
        if target != self.tick_cadence {
            if !self.tick_timer.is_empty() {
                cx.stop_timer(self.tick_timer);
                self.tick_timer = Timer::empty();
            }
            self.tick_cadence = target;
            match target {
                TickCadence::Stopped => {}
                TickCadence::IdleForeground => self.tick_timer = cx.start_interval(1.0),
                TickCadence::Active => self.tick_timer = cx.start_interval(0.25),
            }
        }
    }

    fn active_trim_sets(&self) -> (HashSet<String>, HashSet<PathBuf>) {
        let core = runtime::get_core();
        let st_guard = core.as_ref().map(|c| c.state.read());
        let snap = render_snapshot().read();
        let keep_urls = st_guard
            .as_deref()
            .map(active_cover_urls)
            .unwrap_or_default();
        let keep_paths = active_cover_paths(st_guard.as_deref(), &snap);
        (keep_urls, keep_paths)
    }

    fn evict_image_cache_except(&self, cx: &mut Cx, keep_paths: &HashSet<PathBuf>) {
        if !cx.has_global::<ImageCache>() {
            return;
        }
        let to_evict: Vec<PathBuf> = {
            let cache = cx.get_global::<ImageCache>();
            cache
                .map
                .keys()
                .filter(|path| !keep_paths.contains(*path))
                .cloned()
                .collect()
        };
        for path in to_evict {
            evict_image_from_cache(cx, &path);
        }
    }

    fn trim_image_cache_and_covers(&mut self, cx: &mut Cx, clear_all: bool) {
        if clear_all {
            self.state.recent_cover_paths.clear();
            let _ = render_snapshot().write().clear_cover_paths();
            self.evict_image_cache_except(cx, &HashSet::new());
            return;
        }
        let (keep_urls, keep_paths) = self.active_trim_sets();
        self.evict_image_cache_except(cx, &keep_paths);
        self.state
            .recent_cover_paths
            .retain(|path| keep_paths.contains(path));
        let pruned = render_snapshot().write().prune_cover_paths(&keep_urls);
        for path in pruned {
            if !keep_paths.contains(&path) {
                evict_image_from_cache(cx, &path);
            }
        }
    }

    fn enforce_image_cache_budget(&mut self, cx: &mut Cx) {
        let has_pending_cover_updates = {
            let snap = render_snapshot().read();
            !snap.recent_cover_paths.is_empty() || !snap.evicted_cover_paths.is_empty()
        };
        let over_budget = cx.has_global::<ImageCache>()
            && cx.get_global::<ImageCache>().map.len() > image_cache_limit();
        if !has_pending_cover_updates && !over_budget {
            return;
        }
        let (recent_hits, evicted_from_snap) = if has_pending_cover_updates {
            let mut snap = render_snapshot().write();
            let recent: Vec<PathBuf> = snap.recent_cover_paths.drain(..).collect();
            let evicted: Vec<PathBuf> = std::mem::take(&mut snap.evicted_cover_paths);
            (recent, evicted)
        } else {
            (Vec::new(), Vec::new())
        };
        for path in recent_hits {
            self.state.note_recent_cover_path(path);
        }

        if !cx.has_global::<ImageCache>() {
            return;
        }

        if !evicted_from_snap.is_empty() {
            let (_, keep_paths) = self.active_trim_sets();
            for old in evicted_from_snap {
                if !keep_paths.contains(&old) {
                    self.state.recent_cover_paths.retain(|p| p != &old);
                    evict_image_from_cache(cx, &old);
                }
            }
        }

        let limit = image_cache_limit();
        let total = cx.get_global::<ImageCache>().map.len();
        if total <= limit {
            return;
        }
        let (_, keep_paths) = self.active_trim_sets();
        let untracked_evict: Vec<PathBuf> = {
            let cache = cx.get_global::<ImageCache>();
            self.state
                .recent_cover_paths
                .retain(|path| cache.map.contains_key(path));
            let tracked: HashSet<&PathBuf> = self.state.recent_cover_paths.iter().collect();
            cache
                .map
                .keys()
                .filter(|path| !tracked.contains(*path) && !keep_paths.contains(*path))
                .cloned()
                .collect()
        };

        let mut remaining = total.saturating_sub(limit);
        for old in untracked_evict {
            if remaining == 0 {
                break;
            }
            if evict_image_from_cache(cx, &old) {
                remaining = remaining.saturating_sub(1);
            }
        }

        let max_iters = self.state.recent_cover_paths.len();
        let mut checked = 0;
        while remaining > 0 && checked < max_iters {
            let Some(oldest) = self.state.recent_cover_paths.pop_front() else {
                break;
            };
            checked += 1;
            if keep_paths.contains(&oldest) {
                self.state.recent_cover_paths.push_back(oldest);
                continue;
            }
            if evict_image_from_cache(cx, &oldest) {
                remaining = remaining.saturating_sub(1);
            }
        }
    }

    fn handle_async_image_load_errors(&mut self, cx: &mut Cx, actions: &Actions) {
        let mut failed_paths: Vec<PathBuf> = Vec::new();
        for action in actions {
            if let Some(load) = action.downcast_ref::<AsyncImageLoad>() {
                // CRITICAL: borrow immutably only — NEVER `.take()` `load.result` here,
                // otherwise Makepad's `Image::handle_event` will never receive the result.
                if matches!(load.result.borrow().as_ref(), Some(Err(_))) {
                    failed_paths.push(load.image_path.clone());
                }
            }
        }
        if failed_paths.is_empty() {
            return;
        }
        let now = std::time::Instant::now();
        let core = runtime::get_core();
        for image_path in failed_paths {
            if cx.has_global::<ImageCache>() {
                evict_image_from_cache(cx, &image_path);
            }
            self.state.recent_cover_paths.retain(|p| p != &image_path);
            let mut removed_urls = render_snapshot()
                .write()
                .invalidate_cover_path(&image_path);
            let mut reset_current_track = false;
            if let Some(core) = core.as_ref() {
                let st = core.state.read();
                let current_track_urls: Vec<String> = st
                    .current_track
                    .as_ref()
                    .map(|tr| {
                        [400, 300, 200]
                            .into_iter()
                            .filter_map(|sz| tr.cover_url(sz))
                            .collect()
                    })
                    .unwrap_or_default();
                let matched_current_path = st.current_cover_path.as_deref() == Some(image_path.as_path());
                let matched_current_url = current_track_urls
                    .iter()
                    .any(|u| removed_urls.iter().any(|r| r == u));
                reset_current_track = matched_current_path || matched_current_url;
                if matched_current_path
                    && let Some(url400) = st.current_track.as_ref().and_then(|tr| tr.cover_url(400))
                    && !removed_urls.iter().any(|u| u == &url400)
                {
                    removed_urls.push(url400);
                }
                drop(st);
                core.invalidate_cover(None, &image_path);
            }
            screens::player::on_cover_decode_failed(
                &self.ui,
                cx,
                &self.state,
                &mut self.player_driver,
                &image_path,
                reset_current_track,
            );
            screens::tree::on_cover_failed(&self.ui, cx, &self.state, &removed_urls);

            for url in removed_urls {
                let retry_now = render_snapshot()
                    .write()
                    .record_cover_decode_failure(&url, now);
                if retry_now && let Some(core) = core.as_ref() {
                    core.request_cover(url);
                }
            }
        }
        self.ui.redraw(cx);
    }

    fn show_toast(&mut self, cx: &mut Cx, msg: &str) {
        self.state.pending_detail_load = None;
        screens::overlays::show_toast(&self.ui, cx, &mut self.state, msg);
        screens::apply_toast_placement(&self.ui, cx, self.state.now_playing_open);
        self.update_tick_timer(cx);
    }

    fn show_loading_toast(&mut self, cx: &mut Cx, msg: &str, target: PendingDetailLoad) {
        self.show_toast(cx, msg);
        self.state.pending_detail_load = Some(target);
    }

    fn clear_loading_toast_for(&mut self, cx: &mut Cx, target: &PendingDetailLoad) {
        if self
            .state
            .pending_detail_load
            .as_ref()
            .is_some_and(|pending| pending.matches(target))
        {
            screens::overlays::clear_toast(&self.ui, cx, &mut self.state);
            self.update_tick_timer(cx);
        }
    }

    fn clear_loading_toast_state_for(&mut self, target: &PendingDetailLoad) {
        if self
            .state
            .pending_detail_load
            .as_ref()
            .is_some_and(|pending| pending.matches(target))
        {
            self.state.pending_detail_load = None;
            self.state.toast_ticks = 0;
            self.state.toast_message = None;
        }
    }

    fn sync_route_page(&self, cx: &mut Cx, route: NavRoute) {
        let core = runtime::get_core();
        match route {
            NavRoute::Home => screens::home::sync(&self.ui, cx, &self.state, core.as_deref()),
            NavRoute::Tree => {
                if let Some(core) = core.as_deref() {
                    screens::tree::sync(&self.ui, cx, &self.state, core);
                }
            }
            NavRoute::Search => screens::search::sync(&self.ui, cx, &self.state, core.as_deref()),
            NavRoute::Library => screens::library::sync(&self.ui, cx, &self.state, core.as_deref()),
            NavRoute::Studio => screens::studio::sync(&self.ui, cx, &self.state, core.as_deref()),
            NavRoute::Stats => screens::stats::sync(&self.ui, cx, &self.state, core.as_deref()),
            NavRoute::Jam => screens::jam::sync(&self.ui, cx, &self.state, core.as_deref()),
            NavRoute::Settings => {
                screens::settings::sync(&self.ui, cx, &self.state, core.as_deref())
            }
            NavRoute::Profile => screens::profile::sync(&self.ui, cx, &self.state, core.as_deref()),
            NavRoute::Equalizer => {
                screens::equalizer::sync(&self.ui, cx, &self.state, core.as_deref())
            }
            NavRoute::Queue => screens::queue::sync(&self.ui, cx, &self.state, core.as_deref()),
            NavRoute::DjMix => screens::dj::sync(&self.ui, cx, &self.state, core.as_deref()),
        }
    }

    fn navigate(&mut self, cx: &mut Cx, route: NavRoute) {
        self.navigate_with(cx, route, NavTransition::Auto);
    }

    fn navigate_with(&mut self, cx: &mut Cx, route: NavRoute, transition: NavTransition) {
        let prev_route = self.state.route;
        if route != prev_route {
            self.state.cancel_pending_detail_request();
        }
        let effective = match transition {
            NavTransition::Auto => classify_nav_transition(prev_route, route, &self.state),
            other => other,
        };
        self.ui
            .route_stage(cx, ids!(content_area))
            .finish_immediately(cx);

        if self.state.route == NavRoute::Search && route != NavRoute::Search {
            cx.stop_timer(self.search_timer);
            self.search_timer = Timer::empty();
            cx.set_key_focus(Area::Empty);
            cx.hide_text_ime();
        }
        let was_rail = is_rail_route(self.state.route);
        let is_rail = is_rail_route(route);
        if is_rail && !was_rail {
            let returning_to_rail = self.state.rail_origin.is_some();
            let origin = self
                .state
                .rail_origin
                .or_else(|| {
                    if route == NavRoute::Equalizer {
                        self.state.eq_origin
                    } else {
                        None
                    }
                })
                .unwrap_or(self.state.route);
            let from_player = self.state.now_playing_open
                || self.state.rail_from_player
                || (route == NavRoute::Equalizer && self.state.eq_from_player);
            self.state.rail_origin = Some(origin);
            self.state.rail_from_player = from_player;
            self.state.queue_origin = Some(origin);
            self.state.queue_from_player = from_player;
            self.state.eq_origin = Some(origin);
            self.state.eq_from_player = from_player;
            if !(returning_to_rail && route == NavRoute::DjMix) {
                self.state.dj_entered_from_queue = false;
            }
            if route == NavRoute::Queue {
                screens::queue::show_played_queue(&self.ui, cx, &mut self.state, false);
            }
        } else if is_rail && was_rail {
            if prev_route == NavRoute::Queue && route == NavRoute::DjMix {
                self.state.dj_entered_from_queue = true;
            } else if route != NavRoute::DjMix {
                self.state.dj_entered_from_queue = false;
            }
        } else if !is_rail {
            let preserve_rail_stack = route == NavRoute::Library
                && self.state.return_route.is_some_and(is_rail_route);
            if !preserve_rail_stack {
                self.state.rail_origin = None;
                self.state.rail_from_player = false;
                self.state.queue_origin = None;
                self.state.queue_from_player = false;
                self.state.eq_origin = None;
                self.state.eq_from_player = false;
                self.state.dj_entered_from_queue = false;
            }
        }
        if route != NavRoute::Queue {
            screens::queue::close_queue_form(&self.ui, cx, &mut self.state);
        }

        self.state.route = route;
        if route == NavRoute::Home {
            self.maybe_refresh_landing(false);
        }
        if route == NavRoute::Settings {
            self.refresh_platform_permissions();
            self.refresh_storage(false);
            if let Some(core) = runtime::get_core()
                && core.state.read().settings.ynison_enabled
            {
                runtime::spawn(async move {
                    core.refresh_ynison(false).await;
                });
            }
        }
        if route == NavRoute::Profile
            && let Some(core) = runtime::get_core()
            && !core.is_youtube_only()
            && core.state.read().account.is_none()
        {
            runtime::spawn(async move {
                let _ = core.refresh_account_status().await;
            });
        }
        if route == NavRoute::Search {
            let snap = render_snapshot().read();
            let retry = !snap.search_has_response && !snap.search_in_progress && !snap.search_failed;
            drop(snap);
            if retry && !screens::search::query_text(&self.ui, cx).trim().is_empty() {
                cx.stop_timer(self.search_timer);
                self.search_timer = cx.start_timeout(0.35);
            }
        }
        if route == NavRoute::Tree {
            if self.state.tree_artists.is_empty() {
                self.state.tree_loading = true;
                screens::tree::render(&self.ui, cx, &self.state, true);
            } else {
                self.state.tree_loading = false;
                screens::tree::render(&self.ui, cx, &self.state, false);
            }
            if let Some(core) = runtime::get_core() {
                core.load_holiday_tree_artists(screens::tree::SLOTS);
            }
        }
        if route == NavRoute::Stats {
            self.state.return_route = if prev_route == NavRoute::Profile {
                Some(NavRoute::Profile)
            } else {
                None
            };
            self.request_stats(cx, self.state.stats_days);
        }

        let reduce_motion = render_snapshot().read().reduce_motion || self.state.suspended;
        let from_id = screens::page_id_for_route(prev_route);
        let to_id = screens::page_id_for_route(route);
        let stage = self.ui.route_stage(cx, ids!(content_area));
        match effective {
            NavTransition::Push => {
                stage.start_push(cx, to_id, (from_id != to_id).then_some(from_id), reduce_motion);
            }
            NavTransition::Pop => {
                if from_id != to_id {
                    stage.start_pop(cx, from_id, Some(to_id), reduce_motion);
                } else {
                    stage.start_intra_pop_reveal(cx, to_id, reduce_motion);
                }
            }
            NavTransition::IntraPush => {
                stage.start_push(cx, to_id, None, reduce_motion);
            }
            NavTransition::Auto | NavTransition::Instant => {}
        }

        if let Some(core) = runtime::get_core() {
            let st = core.state.read();
            self.state.rebuild_lists(&st);
            drop(st);
            self.sync_ui(cx);
        } else {
            screens::sync_all(&self.ui, cx, &self.state, None);
            self.sync_liquid_glass_nav_captions(cx);
            self.ui.redraw(cx);
        }

        {
            let transitioning = stage.is_transitioning();
            let mut snap = render_snapshot().write();
            snap.route_transitioning = transitioning;
            if prev_route == NavRoute::Home || route == NavRoute::Home {
                let (tr_top, tr_under) = stage.transition_pages();
                let home_showing = route == NavRoute::Home
                    || tr_top == Some(live_id!(page_home))
                    || tr_under == Some(live_id!(page_home));
                snap.wave_visible = !transitioning
                    && !self.state.suspended
                    && home_showing
                    && !self.state.now_playing_open
                    && !self.state.auth_visible;
            }
        }
        self.update_tick_timer(cx);
    }

    fn set_lyrics_open(&mut self, cx: &mut Cx, open: bool, animate: bool) {
        if self.state.lyrics_open == open {
            if !animate {
                self.ui
                    .route_stage(cx, ids!(np_stage_wrap))
                    .finish_immediately(cx);
            }
            return;
        }
        self.state.lyrics_open = open;
        if open {
            screens::player::follow_lyrics_now(
                &self.ui,
                cx,
                &mut self.state,
                &mut self.player_driver,
            );
        }
        let np_stage = self.ui.route_stage(cx, ids!(np_stage_wrap));
        if !animate || !self.state.now_playing_open {
            np_stage.finish_immediately(cx);
            self.ui
                .view(cx, ids!(np_cover_stage))
                .set_visible(cx, !open);
            self.ui
                .view(cx, ids!(np_lyrics_stage))
                .set_visible(cx, open);
            self.sync_ui(cx);
            return;
        }
        np_stage.finish_immediately(cx);
        self.sync_ui(cx);
        let reduce_motion = render_snapshot().read().reduce_motion || self.state.suspended;
        if open {
            np_stage.start_push(
                cx,
                live_id!(np_lyrics_stage),
                Some(live_id!(np_cover_stage)),
                reduce_motion,
            );
        } else {
            np_stage.start_pop(
                cx,
                live_id!(np_lyrics_stage),
                Some(live_id!(np_cover_stage)),
                reduce_motion,
            );
        }
    }

    fn switch_player_rail(&mut self, cx: &mut Cx, target: PlayerRailTarget) {
        if self.state.now_playing_open {
            match target {
                PlayerRailTarget::Player => {
                    self.set_lyrics_open(cx, false, true);
                }
                PlayerRailTarget::Lyrics => {
                    self.set_lyrics_open(cx, true, true);
                }
                PlayerRailTarget::Queue | PlayerRailTarget::Dj | PlayerRailTarget::Equalizer => {
                    let route = match target {
                        PlayerRailTarget::Queue => NavRoute::Queue,
                        PlayerRailTarget::Dj => NavRoute::DjMix,
                        PlayerRailTarget::Equalizer => NavRoute::Equalizer,
                        _ => NavRoute::Queue,
                    };
                    let (origin, from_player) = if is_rail_route(self.state.route) {
                        let origin = self
                            .state
                            .rail_origin
                            .or(self.state.queue_origin)
                            .or(self.state.eq_origin)
                            .unwrap_or(NavRoute::Home);
                        let from_player = self.state.rail_from_player
                            || self.state.queue_from_player
                            || self.state.eq_from_player;
                        (origin, from_player)
                    } else {
                        (self.state.route, true)
                    };
                    self.state.rail_origin = Some(origin);
                    self.state.rail_from_player = from_player;
                    self.state.queue_origin = Some(origin);
                    self.state.queue_from_player = from_player;
                    self.state.eq_origin = Some(origin);
                    self.state.eq_from_player = from_player;
                    self.state.dj_entered_from_queue = false;
                    self.state.now_playing_open = false;
                    self.ui
                        .route_stage(cx, ids!(np_stage_wrap))
                        .finish_immediately(cx);
                    screens::player::clear_carousel(
                        &self.ui,
                        cx,
                        &mut self.state,
                        &mut self.player_driver,
                    );
                    screens::player::finish_slide(
                        &self.ui,
                        cx,
                        &mut self.state,
                        &mut self.player_driver,
                    );
                    self.navigate_with(cx, route, NavTransition::Instant);
                    self.state.dj_entered_from_queue = false;
                    screens::sync_route_stage_config(&self.ui, cx, &self.state);
                }
            }
            return;
        }

        match target {
            PlayerRailTarget::Player | PlayerRailTarget::Lyrics => {
                if !self.has_current_track() {
                    self.show_toast(cx, "Нет активного трека");
                    return;
                }
                let wants_lyrics = target == PlayerRailTarget::Lyrics;
                self.state.lyrics_open = wants_lyrics;
                self.ui
                    .route_stage(cx, ids!(np_stage_wrap))
                    .finish_immediately(cx);
                self.ui
                    .view(cx, ids!(np_cover_stage))
                    .set_visible(cx, !wants_lyrics);
                self.ui
                    .view(cx, ids!(np_lyrics_stage))
                    .set_visible(cx, wants_lyrics);
                if wants_lyrics {
                    screens::player::follow_lyrics_now(
                        &self.ui,
                        cx,
                        &mut self.state,
                        &mut self.player_driver,
                    );
                }
                screens::player::slide_player(
                    &self.ui,
                    cx,
                    &mut self.state,
                    &mut self.player_driver,
                    true,
                );
                self.sync_ui(cx);
            }
            PlayerRailTarget::Queue | PlayerRailTarget::Dj | PlayerRailTarget::Equalizer => {
                let route = match target {
                    PlayerRailTarget::Queue => NavRoute::Queue,
                    PlayerRailTarget::Dj => NavRoute::DjMix,
                    PlayerRailTarget::Equalizer => NavRoute::Equalizer,
                    _ => NavRoute::Queue,
                };
                if self.state.route != route {
                    self.navigate_with(cx, route, NavTransition::Instant);
                }
                self.state.dj_entered_from_queue = false;
                screens::sync_route_stage_config(&self.ui, cx, &self.state);
            }
        }
    }

    fn go_back(&mut self, cx: &mut Cx) -> bool {
        self.go_back_inner(cx, None)
    }

    fn go_back_inner(&mut self, cx: &mut Cx, from_gesture: Option<bool>) -> bool {
        let inter_gesture_done = from_gesture == Some(false);
        let pop_transition = if inter_gesture_done {
            NavTransition::Instant
        } else {
            NavTransition::Pop
        };
        let reduce_motion = render_snapshot().read().reduce_motion || self.state.suspended;

        // AuthOverlay always holds highest back-stack priority so Back can never leak beneath it.
        if self.auth_flow.is_some() {
            self.finish_auth(cx, "Вход отменён");
            if self.state.auth_dismissible || self.state.local_access {
                self.show_auth_modal(cx, false, false);
            }
            return true;
        }
        if self.state.auth_visible {
            if self.state.auth_dismissible || self.state.local_access {
                self.show_auth_modal(cx, false, false);
                return true;
            }
            if !self.state.auth_pick_style {
                let onboarding_done = runtime::get_core()
                    .is_some_and(|c| c.state.read().settings.mobile_onboarding_done);
                if !onboarding_done {
                    self.state.auth_pick_style = true;
                    screens::overlays::sync_auth_overlay(&self.ui, cx, &self.state);
                    self.ui.redraw(cx);
                    return true;
                }
            }
            return false;
        }
        if self.state.choice_open {
            screens::overlays::close_choices(&self.ui, cx, &mut self.state, &mut self.sheet_driver);
            self.cancel_active_gestures(cx);
            return true;
        }
        if self.state.connect.sheet_open {
            if self.state.connect.connect_can_step_back() {
                let root = self.state.connect.root_mode;
                self.open_connect_modal(cx, root, runtime::get_core().as_deref());
            } else {
                screens::overlays::dismiss_connect_sheet(
                    &self.ui,
                    cx,
                    &mut self.state,
                    &mut self.sheet_driver,
                );
                self.cancel_active_gestures(cx);
            }
            return true;
        }
        if self.state.pending_track.is_some() {
            screens::overlays::close_track_actions(&self.ui, cx, &mut self.state);
            self.cancel_active_gestures(cx);
            return true;
        }
        if self.state.pull_height.is_some() {
            screens::player::finish_slide(&self.ui, cx, &mut self.state, &mut self.player_driver);
            return true;
        }
        if self.state.player_slide.is_some() {
            if self.state.now_playing_open {
                screens::player::slide_player(
                    &self.ui,
                    cx,
                    &mut self.state,
                    &mut self.player_driver,
                    false,
                );
            }
            return true;
        }
        if self.state.now_playing_open && self.state.lyrics_open {
            self.set_lyrics_open(cx, false, from_gesture.is_none());
            return true;
        }
        if self.state.now_playing_open {
            screens::player::slide_player(
                &self.ui,
                cx,
                &mut self.state,
                &mut self.player_driver,
                false,
            );
            return true;
        }
        match self.state.route {
            NavRoute::Equalizer => {
                let from_player = self.state.rail_from_player || self.state.eq_from_player;
                let origin = self
                    .state
                    .rail_origin
                    .or(self.state.eq_origin)
                    .unwrap_or(NavRoute::Settings);
                self.navigate_with(cx, origin, pop_transition);
                if from_player && self.has_current_track() {
                    screens::player::slide_player(
                        &self.ui,
                        cx,
                        &mut self.state,
                        &mut self.player_driver,
                        true,
                    );
                    self.sync_ui(cx);
                }
            }
            NavRoute::DjMix => {
                if self.state.dj_entered_from_queue {
                    self.state.dj_entered_from_queue = false;
                    self.navigate_with(cx, NavRoute::Queue, pop_transition);
                } else {
                    let from_player = self.state.rail_from_player
                        || self.state.queue_from_player
                        || self.state.eq_from_player;
                    let origin = self
                        .state
                        .rail_origin
                        .or(self.state.queue_origin)
                        .or(self.state.eq_origin)
                        .unwrap_or(NavRoute::Queue);
                    self.navigate_with(cx, origin, pop_transition);
                    if from_player && self.has_current_track() {
                        screens::player::slide_player(
                            &self.ui,
                            cx,
                            &mut self.state,
                            &mut self.player_driver,
                            true,
                        );
                        self.sync_ui(cx);
                    }
                }
            }
            NavRoute::Queue if self.state.queue_form_open => {
                screens::queue::close_queue_form(&self.ui, cx, &mut self.state);
                screens::sync_route_stage_config(&self.ui, cx, &self.state);
                if from_gesture == Some(true) {
                    self.ui
                        .route_stage(cx, ids!(content_area))
                        .start_intra_pop_reveal(cx, live_id!(page_queue), reduce_motion);
                }
            }
            NavRoute::Queue if self.state.queue_show_played => {
                screens::queue::show_played_queue(&self.ui, cx, &mut self.state, false);
                self.sync_ui(cx);
                self.ui
                    .route_stage(cx, ids!(content_area))
                    .start_intra_pop_reveal(cx, live_id!(page_queue), reduce_motion);
            }
            NavRoute::Queue => {
                let from_player = self.state.rail_from_player || self.state.queue_from_player;
                let origin = self
                    .state
                    .rail_origin
                    .or(self.state.queue_origin)
                    .unwrap_or(NavRoute::Home);
                self.navigate_with(cx, origin, pop_transition);
                if from_player && self.has_current_track() {
                    screens::player::slide_player(
                        &self.ui,
                        cx,
                        &mut self.state,
                        &mut self.player_driver,
                        true,
                    );
                    self.sync_ui(cx);
                }
            }
            NavRoute::Library
                if self.state.moving_playlist.is_some()
                    || self.state.opened_playlist.is_some()
                    || self.state.opened_artist.is_some()
                    || self.state.folder.is_some()
                    || self.state.return_route.is_some()
                    || screens::library::has_back_button(&self.ui, cx) =>
            {
                match screens::library::go_back(&self.ui, cx, &mut self.state) {
                    screens::library::LibraryBackOutcome::NavigateTo(origin) => {
                        self.navigate_with(cx, origin, pop_transition);
                    }
                    screens::library::LibraryBackOutcome::IntraPage => {
                        if let Some(core) = runtime::get_core() {
                            let st = core.state.read();
                            self.state.rebuild_lists(&st);
                        }
                        self.sync_ui(cx);
                        self.ui
                            .route_stage(cx, ids!(content_area))
                            .start_intra_pop_reveal(cx, live_id!(page_library), reduce_motion);
                    }
                }
            }
            NavRoute::Settings => {
                if !screens::settings::back(&self.ui, cx, &mut self.state) {
                    cx.hide_text_ime();
                    cx.set_key_focus(Area::Empty);
                    self.navigate_with(cx, NavRoute::Home, pop_transition);
                }
            }
            NavRoute::Search => {
                cx.hide_text_ime();
                cx.set_key_focus(Area::Empty);
                if !inter_gesture_done && screens::search::has_clear_button(&self.ui, cx) {
                    self.clear_search(cx);
                } else {
                    self.navigate_with(cx, NavRoute::Home, pop_transition);
                }
            }
            NavRoute::Stats => {
                let back = self.state.return_route.take().unwrap_or(NavRoute::Home);
                self.navigate_with(cx, back, pop_transition);
            }
            NavRoute::Profile => {
                let back = self.state.return_route.take().unwrap_or(NavRoute::Settings);
                self.navigate_with(cx, back, pop_transition);
            }
            NavRoute::Home => return false,
            _ => self.navigate_with(cx, NavRoute::Home, pop_transition),
        }
        true
    }

    fn refresh_storage(&mut self, clear: bool) {
        let Some(core) = runtime::get_core() else {
            return;
        };
        self.state.covers_since_trim = 0;
        let (send, receive) = mpsc::channel();
        self.storage_rx = Some(receive);
        runtime::tokio_rt().spawn_blocking(move || {
            let budget = core
                .state
                .read()
                .settings
                .max_cache_mb
                .saturating_mul(1 << 20);
            let result = core.trim_mobile_artwork(if clear { 0 } else { budget });
            let sizes = core.storage_usage_bytes();
            let _ = send.send(StorageReport {
                sizes,
                cleared: clear,
                trimmed: matches!(result, Ok(true)),
                failed: result.is_err() || (clear && sizes.0 != 0),
            });
            runtime::notify_ui();
        });
    }

    fn update_storage(&mut self, cx: &mut Cx) {
        let report = match self.storage_rx.as_ref().map(|r| r.try_recv()) {
            Some(Ok(report)) => {
                self.storage_rx = None;
                report
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.storage_rx = None;
                return;
            }
            Some(Err(mpsc::TryRecvError::Empty)) | None => return,
        };
        self.state.storage_sizes = Some(report.sizes);
        if report.cleared {
            self.trim_image_cache_and_covers(cx, true);
        } else if report.trimmed {
            self.trim_image_cache_and_covers(cx, false);
        }
        if report.failed {
            self.show_toast(cx, "Не весь кэш удалось очистить");
        } else if report.cleared {
            self.show_toast(cx, "Кэш очищен");
        }
        screens::settings::sync(&self.ui, cx, &self.state, runtime::get_core().as_deref());
    }

    fn is_http_url(s: &str) -> bool {
        s.as_bytes()
            .get(..7)
            .is_some_and(|p| p.eq_ignore_ascii_case(b"http://"))
            || s.as_bytes()
                .get(..8)
                .is_some_and(|p| p.eq_ignore_ascii_case(b"https://"))
    }

    fn is_content_uri(s: &str) -> bool {
        s.trim()
            .trim_matches('"')
            .trim_matches('\'')
            .trim()
            .as_bytes()
            .get(..10)
            .is_some_and(|p| p.eq_ignore_ascii_case(b"content://"))
    }

    fn read_platform_clipboard() -> Option<String> {
        #[cfg(target_os = "android")]
        {
            crate::android_auto::read_clipboard_text()
        }
        #[cfg(target_os = "ios")]
        {
            crate::ios_bridge::read_clipboard_text()
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            None
        }
    }

    fn clear_yt_auth_and_sync(&self, core: &Arc<noctune_core::PlayerCore>) {
        core.clear_yt_cookies();
        let sync_cfg = core.cloud_sync_config();
        if sync_cfg.is_configured() && sync_cfg.auto_sync && sync_cfg.sync_yt_auth {
            let core_bg = core.clone();
            runtime::spawn(async move {
                core_bg.run_cloud_sync(true).await;
            });
        }
    }

    fn open_yt_import_sheet(&mut self, cx: &mut Cx) {
        let prefill = Self::read_platform_clipboard()
            .map(|s| s.trim().to_owned())
            .filter(|s| s.contains("youtube") || s.contains("list="))
            .unwrap_or_default();
        self.open_yt_input_modal(cx, YtInputModalKind::ImportPlaylist, &prefill);
    }

    #[cfg(target_os = "ios")]
    fn sync_ios_notification_permission(&mut self, cx: &mut Cx) {
        let cached = crate::ios_bridge::cached_notification_permission();
        if cached.is_some() && self.state.notif_granted != cached {
            self.state.notif_granted = cached;
            if self.state.route == NavRoute::Settings {
                screens::settings::sync(
                    &self.ui,
                    cx,
                    &self.state,
                    runtime::get_core().as_deref(),
                );
            }
            self.maybe_prompt_notifications_once();
        }
    }

    fn start_uncensor_track_search(
        &mut self,
        cx: &mut Cx,
        core: &Arc<noctune_core::PlayerCore>,
        track: Track,
    ) {
        if core.client().is_none() {
            let fallback = noctune_core::uncensor::rank_catalog_candidates(&track, Vec::new());
            let result = if !fallback.is_empty() {
                Ok(fallback)
            } else {
                Err("нет входа в аккаунт".into())
            };
            let st = core.state.read();
            let (title, hint, options) =
                crate::uncensor_ui::build_track_versions_choices(&st, &track, result);
            drop(st);
            if self.state.pending_track.is_some() {
                screens::overlays::close_track_actions(&self.ui, cx, &mut self.state);
            }
            self.open_choices_modal(cx, &title, &hint, options);
            return;
        }
        self.show_toast(cx, "Ищем оригинальные и Explicit версии…");
        let (tx, rx) = mpsc::channel();
        self.uncensor_search_rx = Some(rx);
        let core = core.clone();
        runtime::spawn(async move {
            let result = core
                .search_uncensor_candidates(&track)
                .await
                .map_err(|e| crate::uncensor_ui::truncate_chars(&e.to_string(), 64));
            let _ = tx.send(UncensorSearchOutcome { track, result });
            runtime::notify_ui();
        });
        self.update_tick_timer(cx);
    }

    fn start_local_audio_scan(
        &mut self,
        cx: &mut Cx,
        core: &Arc<noctune_core::PlayerCore>,
        target_track: Option<Track>,
    ) {
        let dir = core.state.read().settings.modules.effective_local_audio_dir();
        self.show_toast(cx, "Сканируем папку локальных аудиофайлов…");
        let (tx, rx) = mpsc::channel();
        self.local_scan_rx = Some(rx);
        runtime::tokio_rt().spawn_blocking(move || {
            if dir == noctune_cache::default_local_audio_dir() {
                let _ = std::fs::create_dir_all(&dir);
            }
            let (files, error) = match noctune_core::uncensor::scan_local_audio_dir(&dir, 500) {
                Ok(mut list) => {
                    if let Some(ref tr) = target_track {
                        list = noctune_core::uncensor::match_local_audio_for_track(list, tr);
                    }
                    (list, None)
                }
                Err(e) => (
                    Vec::new(),
                    Some(crate::uncensor_ui::truncate_chars(&e.to_string(), 64)),
                ),
            };
            let _ = tx.send(LocalScanOutcome {
                target_track,
                dir,
                files,
                error,
            });
            runtime::notify_ui();
        });
        self.update_tick_timer(cx);
    }

    fn poll_uncensor_tasks(&mut self, cx: &mut Cx) {
        let search_done = match self.uncensor_search_rx.as_ref().map(|rx| rx.try_recv()) {
            Some(Ok(outcome)) => {
                self.uncensor_search_rx = None;
                Some(Some(outcome))
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.uncensor_search_rx = None;
                Some(None)
            }
            Some(Err(mpsc::TryRecvError::Empty)) | None => None,
        };
        if let Some(Some(outcome)) = search_done {
            if !self.state.auth_visible {
                screens::overlays::clear_toast(&self.ui, cx, &mut self.state);
                if let Some(core) = runtime::get_core() {
                    let st = core.state.read();
                    let (title, hint, options) = crate::uncensor_ui::build_track_versions_choices(
                        &st,
                        &outcome.track,
                        outcome.result,
                    );
                    drop(st);
                    self.open_choices_modal(cx, &title, &hint, options);
                }
            }
        }
        let scan_done = match self.local_scan_rx.as_ref().map(|rx| rx.try_recv()) {
            Some(Ok(outcome)) => {
                self.local_scan_rx = None;
                Some(Some(outcome))
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.local_scan_rx = None;
                Some(None)
            }
            Some(Err(mpsc::TryRecvError::Empty)) | None => None,
        };
        if let Some(Some(outcome)) = scan_done {
            if let Some(track) = outcome.target_track {
                if !self.state.auth_visible {
                    screens::overlays::clear_toast(&self.ui, cx, &mut self.state);
                    if let Some(core) = runtime::get_core() {
                        let st = core.state.read();
                        let (title, hint, options) = crate::uncensor_ui::build_local_files_choices(
                            &st,
                            &track,
                            &outcome.dir,
                            outcome.files,
                            outcome.error,
                        );
                        drop(st);
                        self.open_choices_modal(cx, &title, &hint, options);
                    }
                }
            } else {
                let short = crate::uncensor_ui::format_short_dir_label(&outcome.dir);
                if let Some(err) = outcome.error {
                    self.show_toast(
                        cx,
                        &format!(
                            "Нет доступа к «{short}»: {err}. Разрешите доступ к аудио или выберите local_audio."
                        ),
                    );
                } else if outcome.files.is_empty() {
                    self.show_toast(
                        cx,
                        &format!("В папке «{short}» аудиофайлов пока нет"),
                    );
                } else {
                    self.show_toast(
                        cx,
                        &format!(
                            "В «{short}» найдено: {}",
                            crate::state::plural_ru(
                                outcome.files.len(),
                                "аудиофайл",
                                "аудиофайла",
                                "аудиофайлов",
                            )
                        ),
                    );
                }
            }
        }
    }

    fn apply_provider_mode_reset(&mut self, prev: MusicProviderMode, next: MusicProviderMode) {
        self.state.provider_mode = next;
        render_snapshot().write().provider_mode = next;
        if next.is_youtube_only() {
            self.state.auth_visible = false;
            self.state.auth_dismissible = true;
            self.state.auth_pick_style = false;
            self.auth_flow = None;
            self.state.auth_busy = false;
            self.state.auth_code = None;
            self.state.auth_copied = false;
            self.state.confirm_url = None;
            self.state.auth_error.clear();
        }
        if prev != next {
            if prev.is_youtube_only() != next.is_youtube_only() {
                self.state.landing = None;
                self.state.landing_failed = false;
                self.state.landing_fetched_at = None;
                self.state.landing_last_attempt = None;
                self.state.studio.stations.clear();
                self.state.studio.selected.clear();
                self.state.studio.last_wave = None;
                self.state.studio.loading = false;
                self.state.studio.page = 0;
            }
            self.state.unified_search = None;
            self.state.search_resp = None;
            self.state.invalidate_search_request();
            self.state.cancel_pending_detail_request();
            self.state.search_pages = [0; 4];
            self.state.search_exhausted = [false; 4];
            self.state.yt_search_tabs_fetched = [false; 4];
            self.state.search_loading_more = false;
            self.search_rx = None;
            {
                let mut snap = render_snapshot().write();
                snap.search_entries = Arc::default();
                snap.search_in_progress = false;
                snap.search_failed = false;
                snap.search_has_response = false;
                snap.choice_entries = Arc::new(Vec::new());
            }
            self.state.choice_open = false;
            self.state.sheet_motion = None;
            self.state.yt_input_modal = None;
            self.state.pending_track = None;
            self.state.confirm_download_removal = false;
            self.state.connect.sheet_open = false;
            self.state.connect.sheet_motion = None;
            self.state.yt_versions_sheet = YtVersionsSheetState::default();
            self.pending_bg_yt_versions = false;
            self.state.studio.reset_drawers();
            self.state.studio.stations.clear();
            self.state.studio.loading = false;
            self.state.studio.page = 0;
            self.state.wave_preview = None;
            self.wave_rx = None;
            if let Some(ref col) = self.state.opened_playlist {
                let disabled_yt =
                    !next.uses_youtube() && col.tracks.iter().any(|t| t.is_youtube());
                let disabled_ym =
                    !next.uses_yandex() && col.tracks.iter().any(|t| !t.is_youtube());
                if disabled_yt || disabled_ym {
                    self.state.opened_playlist = None;
                }
            }
            if let Some(ref artist) = self.state.opened_artist {
                let is_yt = artist.artist.id.starts_with("yt:");
                if (!next.uses_youtube() && is_yt) || (!next.uses_yandex() && !is_yt) {
                    self.state.opened_artist = None;
                }
            }
            self.state.playback_stamp = None;
            if let Some(core) = runtime::get_core() {
                let st = core.state.read();
                self.state.rebuild_lists(&st);
            }
        }
    }

    fn apply_provider_mode_reset_ui(
        &mut self,
        cx: &mut Cx,
        prev: MusicProviderMode,
        next: MusicProviderMode,
    ) {
        if prev != next {
            self.cancel_active_gestures(cx);
            if self.state.choice_open {
                screens::overlays::close_choices(
                    &self.ui,
                    cx,
                    &mut self.state,
                    &mut self.sheet_driver,
                );
            }
            if self.state.pending_track.is_some() {
                screens::overlays::close_track_actions(&self.ui, cx, &mut self.state);
            }
            if self.state.connect.sheet_open {
                screens::overlays::close_connect_sheet(
                    &self.ui,
                    cx,
                    &mut self.state,
                    &mut self.sheet_driver,
                );
            }
        }
        self.apply_provider_mode_reset(prev, next);
    }

    fn apply_provider_mode_switch(&mut self, cx: &mut Cx, mode: MusicProviderMode) {
        let core_opt = runtime::get_core();
        let prev = core_opt
            .as_ref()
            .map(|c| c.provider_mode())
            .unwrap_or(self.state.provider_mode);
        if let Some(ref core) = core_opt {
            if mode.is_youtube_only() {
                core.mutate_settings(|s| {
                    s.mobile_onboarding_done = true;
                });
            }
            core.switch_provider_mode(mode);
        }
        self.apply_provider_mode_reset_ui(cx, prev, mode);
        if mode.is_youtube_only() {
            self.finish_auth(cx, "");
            self.show_auth_modal(cx, false, true);
            self.maybe_prompt_notifications_once();
        }
        self.show_toast(cx, &format!("Режим: {}", mode.label_ru()));
    }

    fn apply_unified_search_loaded(&mut self, incoming: UnifiedSearchResponse) {
        if let Some(ref mut cur) = self.state.unified_search
            && cur.query.trim().eq_ignore_ascii_case(incoming.query.trim())
        {
            if !incoming.tracks.is_empty() {
                cur.tracks = incoming.tracks;
            }
            if !incoming.artists.is_empty() {
                cur.artists = incoming.artists;
            }
            if !incoming.albums.is_empty() {
                cur.albums = incoming.albums;
            }
            if !incoming.playlists.is_empty() {
                cur.playlists = incoming.playlists;
            }
        } else {
            self.state.unified_search = Some(incoming);
        }
    }

    fn apply_search_loaded(&mut self, incoming: SearchResponse) {
        if let Some(ref mut cur) = self.state.search_resp {
            if let Some(b) = incoming.tracks
                && !b.results.is_empty()
            {
                cur.tracks = Some(b);
            }
            if let Some(b) = incoming.artists
                && !b.results.is_empty()
            {
                cur.artists = Some(b);
            }
            if let Some(b) = incoming.albums
                && !b.results.is_empty()
            {
                cur.albums = Some(b);
            }
            if let Some(b) = incoming.playlists
                && !b.results.is_empty()
            {
                cur.playlists = Some(b);
            }
        } else {
            self.state.search_resp = Some(incoming);
        }
    }

    fn maybe_refresh_landing(&mut self, force: bool) {
        let Some(core) = runtime::get_core() else {
            return;
        };
        if core.client().is_none() && !core.is_youtube_only() {
            return;
        }
        let stale = self
            .state
            .landing_fetched_at
            .is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(10 * 60));
        let needs = force || self.state.landing_failed || self.state.landing.is_none() || stale;
        if !needs {
            return;
        }
        if !force
            && self
                .state
                .landing_last_attempt
                .is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(15))
        {
            return;
        }
        self.state.landing_last_attempt = Some(std::time::Instant::now());
        self.state.landing_failed = false;
        runtime::spawn(async move {
            core.load_landing().await;
        });
    }

    fn apply_artist_loaded(&mut self, info: ArtistBriefInfo, set_route: bool) {
        if self.state.route != NavRoute::Library {
            self.state.return_route = Some(self.state.route);
        }
        self.state.moving_playlist = None;
        self.state.opened_playlist = None;
        self.state.opened_artist = Some(info);
        self.state.artist_show_all_releases = false;
        self.state.artist_albums_loading = false;
        if set_route {
            self.state.route = NavRoute::Library;
        }
    }

    fn apply_artist_albums_page(
        &mut self,
        artist_id: &str,
        sort_by: &str,
        page: u32,
        mut pager: Pager,
        albums: Vec<Album>,
    ) {
        if sort_by != "year" {
            return;
        }
        self.state.artist_albums_loading = false;
        if let Some(ref mut artist) = self.state.opened_artist
            && artist.artist.id == artist_id
        {
            let mut existing: HashSet<String> =
                artist.albums.iter().map(|a| a.id.clone()).collect();
            let mut added = 0usize;
            for alb in albums {
                if alb.id.is_empty() || existing.insert(alb.id.clone()) {
                    artist.albums.push(alb);
                    added += 1;
                }
            }
            if added == 0 && page > 0 {
                pager.total = artist.albums.len() as u32;
            }
            artist.albums_pager = Some(pager);
        }
    }

    fn apply_search_page_loaded(
        &mut self,
        query: &str,
        kind: &str,
        page: u32,
        response: SearchResponse,
    ) {
        if self.state.search_query.trim() != query {
            return;
        }
        self.state.search_loading_more = false;
        let filter_idx = match kind {
            "track" => 0,
            "artist" => 1,
            "album" => 2,
            "playlist" => 3,
            _ => return,
        };
        let mut added = 0usize;
        if let Some(ref mut cur) = self.state.search_resp {
            match filter_idx {
                0 => {
                    if let Some(next) = response.tracks {
                        let bucket = cur.tracks.get_or_insert_default();
                        bucket.total = next.total.max(bucket.total);
                        if next.per_page > 0 {
                            bucket.per_page = next.per_page;
                        }
                        let mut existing: HashSet<String> =
                            bucket.results.iter().map(|t| t.id.clone()).collect();
                        for t in next.results {
                            if existing.insert(t.id.clone()) {
                                bucket.results.push(t);
                                added += 1;
                            }
                        }
                    }
                }
                1 => {
                    if let Some(next) = response.artists {
                        let bucket = cur.artists.get_or_insert_default();
                        bucket.total = next.total.max(bucket.total);
                        if next.per_page > 0 {
                            bucket.per_page = next.per_page;
                        }
                        let mut existing: HashSet<String> =
                            bucket.results.iter().map(|a| a.id.clone()).collect();
                        for a in next.results {
                            if existing.insert(a.id.clone()) {
                                bucket.results.push(a);
                                added += 1;
                            }
                        }
                    }
                }
                2 => {
                    if let Some(next) = response.albums {
                        let bucket = cur.albums.get_or_insert_default();
                        bucket.total = next.total.max(bucket.total);
                        if next.per_page > 0 {
                            bucket.per_page = next.per_page;
                        }
                        let mut existing: HashSet<String> =
                            bucket.results.iter().map(|a| a.id.clone()).collect();
                        for a in next.results {
                            if existing.insert(a.id.clone()) {
                                bucket.results.push(a);
                                added += 1;
                            }
                        }
                    }
                }
                3 => {
                    if let Some(next) = response.playlists {
                        let bucket = cur.playlists.get_or_insert_default();
                        bucket.total = next.total.max(bucket.total);
                        if next.per_page > 0 {
                            bucket.per_page = next.per_page;
                        }
                        let mut existing: HashSet<(u64, u64)> = bucket
                            .results
                            .iter()
                            .map(|p| (p.owner_uid(), p.kind))
                            .collect();
                        for p in next.results {
                            if existing.insert((p.owner_uid(), p.kind)) {
                                bucket.results.push(p);
                                added += 1;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        self.state.search_pages[filter_idx] = page;
        if added == 0 {
            self.state.search_exhausted[filter_idx] = true;
        }
    }

    fn apply_album_loaded(&mut self, album: AlbumWithTracks, set_route: bool) -> bool {
        let tracks = album.all_tracks();
        if tracks.is_empty() {
            return false;
        }
        if self.state.route != NavRoute::Library {
            self.state.return_route = Some(self.state.route);
            self.state.opened_artist = None;
        }
        self.state.moving_playlist = None;
        let artists_str = album
            .artists
            .iter()
            .map(|a| a.name.as_str())
            .filter(|s| !s.trim().is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        let subtitle = match (artists_str.is_empty(), album.release_date_short()) {
            (false, Some(d)) => Some(format!("{artists_str} · {d}")),
            (false, None) => Some(artists_str),
            (true, Some(d)) => Some(d),
            (true, None) => None,
        };
        self.state.opened_playlist = Some(OpenedCollection {
            title: album.display_title(),
            kind_label: album.kind_label().to_uppercase(),
            subtitle,
            cover_url: album.cover_url(400),
            tracks,
        });
        if set_route {
            self.state.route = NavRoute::Library;
        }
        true
    }

    fn apply_playlist_loaded(&mut self, pl: Playlist, set_route: bool) -> bool {
        let tracks: Vec<Track> = pl.tracks.iter().filter_map(|i| i.track.clone()).collect();
        if tracks.is_empty() {
            return false;
        }
        if self.state.route != NavRoute::Library {
            self.state.return_route = Some(self.state.route);
            self.state.opened_artist = None;
        }
        self.state.moving_playlist = None;
        self.state.opened_playlist = Some(OpenedCollection {
            title: pl.title.clone(),
            kind_label: "ПЛЕЙЛИСТ".to_owned(),
            subtitle: None,
            cover_url: pl.cover_url(400),
            tracks,
        });
        if set_route {
            self.state.route = NavRoute::Library;
        }
        true
    }

    fn detail_header_matches_cover(&self, url: &str) -> bool {
        if self.state.route != NavRoute::Library {
            return false;
        }
        if let Some(ref col) = self.state.opened_playlist {
            if col.cover_url.as_deref() == Some(url) {
                return true;
            }
            if let Some(first) = col.tracks.first()
                && [200, 400]
                    .iter()
                    .any(|&sz| first.cover_url(sz).as_deref() == Some(url))
            {
                return true;
            }
        } else if let Some(ref artist) = self.state.opened_artist
            && artist.artist.cover_url(400).as_deref() == Some(url)
        {
            return true;
        }
        false
    }

    fn submit_search(&mut self, cx: &mut Cx, explicit_query: Option<String>) {
        let is_explicit = explicit_query.is_some();
        if is_explicit {
            cx.stop_timer(self.search_timer);
            self.search_timer = Timer::empty();
        }
        let q = explicit_query
            .unwrap_or_else(|| screens::search::query_text(&self.ui, cx))
            .trim()
            .to_owned();
        screens::search::reset_scroll(&self.ui, cx);
        if q.is_empty() {
            self.clear_search(cx);
            return;
        }
        // Only skip automatic debounce re-fetches if the exact same query already succeeded or is in flight.
        // Explicit submissions (Return / Search button) always re-run so users can refresh or retry.
        if !is_explicit
            && self.state.search_query == q
            && (self.search_rx.is_some()
                || render_snapshot().read().search_in_progress
                || self.state.search_resp.is_some()
                || self.state.unified_search.is_some())
        {
            return;
        }
        self.state.search_query = q.clone();
        let search_req_id = self.state.begin_search_request(&q);
        self.state.search_resp = None;
        self.state.unified_search = None;
        self.state.search_pages = [0; 4];
        self.state.search_exhausted = [false; 4];
        self.state.yt_search_tabs_fetched = [false; 4];
        self.state.search_loading_more = false;
        let Some(core) = runtime::get_core() else {
            self.search_rx = None;
            let mut snap = render_snapshot().write();
            snap.search_entries = Arc::default();
            snap.search_in_progress = false;
            snap.search_failed = true;
            snap.search_has_response = false;
            self.ui.redraw(cx);
            return;
        };
        let (is_yt_only, yt_enabled, unified_enabled) = {
            let st = core.state.read();
            let mode = st.settings.effective_provider_mode();
            (
                mode.is_youtube_only(),
                mode.uses_youtube() && st.settings.yt_music.enabled,
                mode.is_youtube_only() || st.settings.yt_music.unified_search,
            )
        };
        let client_opt = core.client();
        if (yt_enabled && unified_enabled) || (yt_enabled && client_opt.is_none()) {
            self.search_rx = None;
            {
                let mut snap = render_snapshot().write();
                snap.search_entries = Arc::default();
                snap.search_in_progress = true;
                snap.search_failed = false;
                snap.search_has_response = false;
            }
            let active_tab = self.state.search_filter;
            let extra_kind: Option<&'static str> = if is_yt_only {
                match active_tab {
                    1 => {
                        self.state.yt_search_tabs_fetched[1] = true;
                        Some("artist")
                    }
                    2 => {
                        self.state.yt_search_tabs_fetched[2] = true;
                        Some("album")
                    }
                    3 => {
                        self.state.yt_search_tabs_fetched[3] = true;
                        Some("playlist")
                    }
                    _ => None,
                }
            } else {
                None
            };
            self.ui.redraw(cx);
            runtime::spawn(async move {
                if let Some(kind) = extra_kind {
                    let q_cat = q.clone();
                    tokio::join!(
                        core.search_page_with_request_id(
                            q,
                            "all".into(),
                            0,
                            Some(search_req_id),
                        ),
                        core.search_page_with_request_id(
                            q_cat,
                            kind.into(),
                            0,
                            Some(search_req_id),
                        ),
                    );
                } else {
                    core.search_page_with_request_id(q, "all".into(), 0, Some(search_req_id))
                        .await;
                }
                runtime::notify_ui();
            });
            return;
        }
        if client_opt.is_none() {
            self.search_rx = None;
            let mut snap = render_snapshot().write();
            snap.search_entries = Arc::default();
            snap.search_in_progress = false;
            snap.search_failed = true;
            snap.search_has_response = false;
            self.ui.redraw(cx);
            return;
        }
        self.search_rx = None;
        {
            let mut snap = render_snapshot().write();
            snap.search_entries = Arc::default();
            snap.search_in_progress = true;
            snap.search_failed = false;
            snap.search_has_response = false;
        }
        self.ui.redraw(cx);
        runtime::spawn(async move {
            core.search_page_with_request_id(q, "all".into(), 0, Some(search_req_id))
                .await;
            runtime::notify_ui();
        });
    }

    fn clear_search(&mut self, cx: &mut Cx) {
        cx.stop_timer(self.search_timer);
        self.search_rx = None;
        self.state.unified_search = None;
        screens::search::clear(&self.ui, cx, &mut self.state);
    }

    fn provider_capabilities(&self) -> ProviderCapabilities {
        if let Some(core) = runtime::get_core() {
            ProviderCapabilities {
                has_ym: core.client().is_some(),
                has_yt: core.is_youtube_enabled(),
            }
        } else if self.state.local_access {
            ProviderCapabilities {
                has_ym: false,
                has_yt: false,
            }
        } else {
            ProviderCapabilities {
                has_ym: self.state.provider_mode.uses_yandex(),
                has_yt: self.state.provider_mode.uses_youtube(),
            }
        }
    }

    fn open_search_with_query(&mut self, cx: &mut Cx, query: String, filter_idx: usize) {
        let trimmed = query.trim().to_owned();
        if trimmed.is_empty() {
            return;
        }
        self.state.search_filter = filter_idx.min(3);
        screens::search::set_query_text(&self.ui, cx, &trimmed);
        self.navigate(cx, NavRoute::Search);
        self.submit_search(cx, Some(trimmed));
        screens::search::sync(&self.ui, cx, &self.state, runtime::get_core().as_deref());
    }

    fn open_artist_target(&mut self, cx: &mut Cx, id: String, name: String) {
        let caps = self.provider_capabilities();
        let clean_id = id.trim().to_owned();
        let clean_name = name.trim().to_owned();
        if !clean_id.is_empty() && caps.can_load_id(&clean_id) {
            self.dismiss_overlays_for_navigation(cx);
            let target = PendingDetailLoad::Artist(clean_id.clone());
            self.state.begin_detail_request(target.clone());
            self.show_loading_toast(cx, "Загружаем артиста…", target);
            if let Some(core) = runtime::get_core() {
                runtime::spawn(async move {
                    core.load_artist(clean_id).await;
                });
            }
            return;
        }
        if caps.can_search() {
            if !clean_name.is_empty() {
                self.dismiss_overlays_for_navigation(cx);
                self.open_search_with_query(cx, clean_name, 1);
            } else {
                self.show_toast(cx, "Артист не указан");
            }
            return;
        }
        self.show_toast(cx, "Недоступно без сети или аккаунта");
    }

    fn open_track_artist(&mut self, cx: &mut Cx, track: Track) {
        if !self.provider_capabilities().can_search() {
            self.show_toast(cx, "Недоступно без сети или аккаунта");
            return;
        }
        let artists = crate::state::track_artist_targets(&track);
        if artists.len() > 1 {
            let options = artists
                .into_iter()
                .map(|(id, name)| {
                    ChoiceEntry::new(
                        ChoiceValue::OpenArtist {
                            id,
                            name: name.clone(),
                        },
                        name,
                        false,
                    )
                })
                .collect();
            self.open_choices_modal(cx, "Выберите артиста", "", options);
        } else if let Some((id, name)) = artists.into_iter().next() {
            self.open_artist_target(cx, id, name);
        } else {
            self.show_toast(cx, "Артист не указан");
        }
    }

    fn open_track_album(&mut self, cx: &mut Cx, track: Track) {
        let caps = self.provider_capabilities();
        if let Some(album_id) = crate::state::track_album_id(&track)
            && caps.can_load_id(&album_id)
        {
            self.dismiss_overlays_for_navigation(cx);
            let target = PendingDetailLoad::Album(album_id.clone());
            self.state.begin_detail_request(target.clone());
            self.show_loading_toast(cx, "Загружаем альбом…", target);
            if let Some(core) = runtime::get_core() {
                runtime::spawn(async move {
                    core.load_album(album_id).await;
                });
            }
            return;
        }
        if caps.can_search() {
            let title = track.display_title();
            let trimmed = title.trim();
            if !trimmed.is_empty() {
                self.dismiss_overlays_for_navigation(cx);
                self.open_search_with_query(cx, trimmed.to_owned(), 0);
            } else {
                self.show_toast(cx, "Альбом не указан");
            }
            return;
        }
        self.show_toast(cx, "Недоступно без сети или аккаунта");
    }

    fn request_stats(&mut self, cx: &mut Cx, days: Option<i64>) {
        if self.state.stats_busy {
            return;
        }
        let has_cached_for_days = self
            .state
            .stats_cache
            .as_ref()
            .is_some_and(|(cached_days, _)| *cached_days == days);
        if has_cached_for_days && !self.state.stats_rendered {
            if let Some((_, ref report)) = self.state.stats_cache {
                screens::stats::render_report(&self.ui, cx, report);
                self.state.stats_rendered = true;
            }
        }
        let Some(core) = runtime::get_core() else {
            return;
        };
        self.state.stats_busy = true;
        self.state.stats_days = days;
        if !has_cached_for_days {
            self.state.stats_rendered = false;
            screens::stats::set_loading(&self.ui, cx, days);
        }
        core.load_listening_stats(days);
    }

    fn apply_choice(&mut self, cx: &mut Cx, value: ChoiceValue) {
        if let ChoiceValue::OpenArtist { id, name } = value {
            self.open_artist_target(cx, id, name);
            return;
        }
        let Some(core) = runtime::get_core() else {
            return;
        };
        match value {
            ChoiceValue::OpenArtist { .. } => {}
            ChoiceValue::Interface(interface) => {
                let already_showing = self.state.interface == interface
                    && screens::active_interface(&self.ui, cx) == Some(interface);
                if already_showing {
                    return;
                }
                let prev_interface = core.state.read().settings.mobile_interface;
                core.mutate_settings(|settings| settings.switch_mobile_interface(interface));
                if !self.show_interface(cx, interface) {
                    core.mutate_settings(|settings| {
                        settings.switch_mobile_interface(prev_interface)
                    });
                    return;
                }
            }
            ChoiceValue::SleepMenu => {
                let st = core.state.read();
                let count = st.sleep_tracks_remaining();
                let mut options = vec![
                    ChoiceEntry::new(ChoiceValue::SleepTimeMenu, "По времени", st.sleep_timer_end_ts.is_some()),
                    ChoiceEntry::new(ChoiceValue::SleepCountMenu, "По количеству треков", count > 0),
                ];
                if count > 0 || st.sleep_timer_end_ts.is_some() {
                    options.push(ChoiceEntry::new(
                        ChoiceValue::SleepMinutes(None),
                        "Выключить таймер",
                        false,
                    ));
                }
                drop(st);
                self.open_choices_modal(
                    cx,
                    "Таймер сна",
                    "Когда поставить музыку на паузу?",
                    options,
                );
                return;
            }
            ChoiceValue::SleepTimeMenu => {
                let options = [5, 10, 15, 30, 45, 60, 90, 120].into_iter().map(|m| {
                    ChoiceEntry::new(ChoiceValue::SleepMinutes(Some(m)), format!("{m} мин"), false)
                }).collect();
                self.open_choices_modal(cx, "По времени", "Когда поставить музыку на паузу?", options);
                return;
            }
            ChoiceValue::SleepCountMenu => {
                let left = core.state.read().sleep_tracks_remaining();
                let options = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 15, 20].into_iter().map(|n| {
                    ChoiceEntry::new(
                        ChoiceValue::SleepTracks(n),
                        crate::state::plural_ru(n as usize, "трек", "трека", "треков"),
                        n == left,
                    )
                }).collect();
                self.open_choices_modal(cx, "По количеству треков", "Текущий трек считается первым", options);
                return;
            }
            ChoiceValue::SleepTracks(n) => {
                core.mutate_settings(|s| s.modules.sleep_timer = true);
                core.set_sleep_tracks(n);
                let label = crate::state::plural_ru(n as usize, "трек", "трека", "треков");
                self.show_toast(cx, &format!("Пауза через {label}"));
            }
            ChoiceValue::SleepAfterTrack => {
                core.mutate_settings(|s| s.modules.sleep_timer = true);
                core.set_sleep_after_current(true);
                self.show_toast(cx, "Пауза после трека");
            }
            ChoiceValue::SleepMinutes(minutes) => {
                if minutes.is_some() {
                    core.mutate_settings(|s| s.modules.sleep_timer = true);
                }
                core.set_sleep_timer_mins(minutes);
                if let Some(m) = minutes {
                    self.show_toast(cx, &format!("Пауза через {m} мин"));
                } else {
                    self.show_toast(cx, "Таймер выключен");
                }
            }
            ChoiceValue::Quality(q) => core.set_quality(q),
            ChoiceValue::Preset(name) => core.set_eq(eq_preset(name)),
            ChoiceValue::Coat(coat) => core.mutate_settings(|s| s.holiday_cat_coat = coat),
            ChoiceValue::ResetEq => core.set_eq(EqSettings::flat()),
            ChoiceValue::ResetColors => {
                let (accent, bg) = self.state.interface.default_colors();
                core.set_theme(accent.into(), bg.into());
            }
            ChoiceValue::Logout => {
                self.clear_search(cx);
                self.uncensor_search_rx = None;
                self.local_scan_rx = None;
                self.state.cancel_pending_detail_request();
                self.state.moving_playlist = None;
                self.state.folder = None;
                self.state.opened_playlist = None;
                self.state.opened_artist = None;
                self.state.return_route = None;
                self.state.artist_show_all_releases = false;
                self.state.artist_albums_loading = false;
                self.state.studio.reset_drawers();
                self.state.studio.stations.clear();
                self.state.studio.selected.clear();
                self.state.studio.result = None;
                self.state.studio.last_wave = None;
                self.state.studio.status.clear();
                self.state.studio.loading = false;
                self.state.studio.busy = false;
                self.state.studio.saving = false;
                self.state.studio.page = 0;
                self.state.landing = None;
                self.state.landing_failed = false;
                self.state.landing_fetched_at = None;
                self.state.landing_last_attempt = None;
                self.state.lib_positions = Default::default();
                self.state.karaoke = Default::default();
                self.state.tree_artists.clear();
                self.state.tree_loading = false;
                self.state.stats_cache = None;
                self.state.stats_rendered = false;
                self.state.stats_busy = false;
                self.pending_bg_toasts.clear();
                self.pending_bg_detail_scroll = None;
                self.pending_bg_yt_versions = false;
                {
                    let mut snap = render_snapshot().write();
                    let palette = snap.palette;
                    let provider_mode = snap.provider_mode;
                    let yt_status_text = std::mem::take(&mut snap.yt_status_text);
                    let reduce_motion = snap.reduce_motion;
                    let foreground = snap.foreground;
                    *snap = Default::default();
                    snap.palette = palette;
                    snap.provider_mode = provider_mode;
                    snap.yt_status_text = yt_status_text;
                    snap.reduce_motion = reduce_motion;
                    snap.foreground = foreground;
                }
                self.trim_image_cache_and_covers(cx, true);
                core.logout();
                self.show_auth_modal(cx, true, false);
            }
            ChoiceValue::Room(url) => {
                let found = core
                    .state
                    .read()
                    .multivibe_rooms
                    .iter()
                    .position(|r| r.invite_url() == url);
                if let Some(i) = found {
                    self.state.studio.room = i;
                } else {
                    self.show_toast(cx, "Комната больше недоступна");
                }
                screens::studio::sync(&self.ui, cx, &self.state, Some(&core));
            }
            ChoiceValue::Wave(id) => {
                let found = {
                    let st = core.state.read();
                    st.settings
                        .wave_presets
                        .iter()
                        .chain(st.settings.recent_waves.iter())
                        .position(|p| p.id == id)
                };
                if let Some(i) = found {
                    self.state.studio.preset = i;
                } else {
                    self.show_toast(cx, "Волна больше недоступна");
                }
                screens::studio::sync(&self.ui, cx, &self.state, Some(&core));
            }
            ChoiceValue::Library(mode) => {
                let acts = screens::library::play_mode(&self.state, mode);
                self.dispatch_actions(cx, acts);
                return;
            }
            ChoiceValue::MixNow => {
                let act = screens::dj::mix_next_track();
                self.dispatch_actions(cx, vec![act]);
                return;
            }
            ChoiceValue::TrackWave => {
                if core.state.read().jam.role == JamRole::Guest {
                    return;
                }
                self.show_toast(cx, "Запускаем волну по треку…");
                let core = core.clone();
                runtime::spawn(async move {
                    core.continue_wave_from_current_track().await;
                });
                screens::player::slide_player(
                    &self.ui,
                    cx,
                    &mut self.state,
                    &mut self.player_driver,
                    false,
                );
                return;
            }
            ChoiceValue::Accent(id) => {
                let bg = core.state.read().settings.theme_bg.clone();
                core.set_theme(id.into(), bg);
            }
            ChoiceValue::Background(id) => {
                let accent = core.state.read().settings.theme_accent.clone();
                core.set_theme(accent, id.into());
            }
            ChoiceValue::Fade(seconds) => core.set_crossfade(f32::from(seconds)),
            ChoiceValue::LyricsOffset(ms) => {
                core.mutate_settings(|s| s.mobile_lyrics_offset_ms = ms)
            }
            ChoiceValue::CoverLimit(mb) => {
                core.mutate_settings(|s| s.max_cache_mb = mb);
                self.refresh_storage(false);
            }
            ChoiceValue::ClearCovers => self.refresh_storage(true),
            ChoiceValue::Queue(choice) => {
                let acts =
                    screens::queue::apply_queue_choice(&self.ui, cx, &mut self.state, choice);
                self.dispatch_actions(cx, acts);
                return;
            }
            ChoiceValue::DjTransition(style) => {
                screens::dj::apply_dj_update(|c| c.style = style);
            }
            ChoiceValue::DjMode(mode) => {
                screens::dj::apply_dj_update(|c| c.set_mode = mode);
            }
            ChoiceValue::DjDuration(seconds) => {
                screens::dj::apply_dj_update(|c| c.transition_secs = f32::from(seconds));
            }
            ChoiceValue::MovePlaylist(key, destination) => {
                let mut moved = false;
                core.mutate_settings(|s| match destination.as_deref() {
                    Some(id) if s.folders.iter().any(|folder| folder.id == id) => {
                        s.move_item_to_folder(&key, id);
                        moved = true;
                    }
                    None => {
                        s.remove_item_from_folders(&key);
                        moved = true;
                    }
                    Some(_) => {}
                });
                if !moved {
                    self.show_toast(cx, "Этой папки уже нет");
                    return;
                }
                let st = core.state.read();
                self.state.rebuild_lists(&st);
                drop(st);
                self.show_toast(cx, "Плейлист перемещён");
            }
            ChoiceValue::NewPlaylistFolder(key) => {
                let prev_route = self.state.route;
                if prev_route != NavRoute::Library {
                    self.state.return_route = Some(prev_route);
                }
                self.state.lib_sub = LibrarySubTab::Playlists;
                self.state.opened_playlist = None;
                self.state.opened_artist = None;
                self.state.artist_show_all_releases = false;
                self.state.artist_albums_loading = false;
                self.state.folder = None;
                self.state.moving_playlist = Some(key);
                screens::library::clear_folder_input(&self.ui, cx);
                if prev_route != NavRoute::Library {
                    self.dismiss_overlays_for_navigation(cx);
                    self.navigate(cx, NavRoute::Library);
                    return;
                }
                let st = core.state.read();
                self.state.rebuild_lists(&st);
            }
            ChoiceValue::CloudSyncBackend(backend) => {
                let mut cfg = core.cloud_sync_config();
                cfg.backend = backend;
                if backend == noctune_cache::CloudSyncBackend::Nostr
                    && cfg.nostr_sync_key.trim().is_empty()
                {
                    cfg.nostr_sync_key = noctune_core::generate_nostr_sync_key();
                }
                if let Err(err) = core.save_cloud_sync_config(cfg.clone()) {
                    self.show_toast(cx, &format!("Ошибка сохранения синхронизации: {err}"));
                } else if backend == noctune_cache::CloudSyncBackend::Disabled {
                    self.show_toast(cx, "Облачная синхронизация выключена");
                } else if cfg.is_configured() {
                    self.show_toast(cx, "Режим обновлён — синхронизируем…");
                    let c = core.clone();
                    runtime::spawn(async move {
                        c.run_cloud_sync(false).await;
                    });
                } else {
                    self.show_toast(
                        cx,
                        "Отсканируйте QR-код на компьютере, чтобы передать параметры",
                    );
                }
            }
            ChoiceValue::UncensorToggleManifest(url) => {
                let (active, warn_acked) = {
                    let st = core.state.read();
                    (
                        st.settings
                            .modules
                            .effective_uncensor_manifest_urls()
                            .iter()
                            .any(|u| u == &url),
                        st.settings.modules.uncensor_external_warn_acked,
                    )
                };
                if active {
                    core.remove_uncensor_manifest_url(&url);
                } else {
                    let is_remote = Self::is_http_url(&url);
                    if is_remote && !warn_acked {
                        let name = noctune_core::uncensor::KNOWN_UNCENSOR_MANIFESTS
                            .iter()
                            .find(|p| p.url == url)
                            .map(|p| p.name.to_owned())
                            .unwrap_or_else(|| crate::uncensor_ui::truncate_chars(&url, 28));
                        let (title, hint, options) =
                            crate::uncensor_ui::build_manifest_confirm_choices(&name, url);
                        self.open_choices_modal(cx, &title, &hint, options);
                        return;
                    }
                    core.add_uncensor_manifest_url(url);
                    self.show_toast(cx, "Подключаем базу подмен…");
                }
            }
            ChoiceValue::UncensorConfirmManifest(url) => {
                core.set_uncensor_external_warn_acked(true);
                core.add_uncensor_manifest_url(url);
                self.show_toast(cx, "Подключаем стороннюю базу подмен…");
            }
            ChoiceValue::UncensorPasteManifest => {
                let Some(raw) = Self::read_platform_clipboard() else {
                    self.show_toast(
                        cx,
                        "Буфер пуст. Скопируйте ссылку https://…/list_v2.json или путь к .json",
                    );
                    return;
                };
                let cleaned = raw.trim().trim_matches('"').trim_matches('\'').trim().to_owned();
                let is_remote = Self::is_http_url(&cleaned);
                if !is_remote {
                    let local_path = noctune_core::uncensor::normalize_local_path_input(&cleaned);
                    if !local_path.is_file() {
                        self.show_toast(
                            cx,
                            "Файл манифеста не найден — скопируйте ссылку https://… или путь к .json",
                        );
                        return;
                    }
                    core.add_uncensor_manifest_url(local_path.display().to_string());
                    self.show_toast(cx, "Подключаем локальный манифест…");
                } else if !core.state.read().settings.modules.uncensor_external_warn_acked {
                    let name = crate::uncensor_ui::truncate_chars(&cleaned, 28);
                    let (title, hint, options) =
                        crate::uncensor_ui::build_manifest_confirm_choices(&name, cleaned);
                    self.open_choices_modal(cx, &title, &hint, options);
                    return;
                } else {
                    core.add_uncensor_manifest_url(cleaned);
                    self.show_toast(cx, "Подключаем базу подмен…");
                }
            }
            ChoiceValue::UncensorReloadManifests => {
                if !core.state.read().settings.modules.prefer_original_tracks {
                    core.mutate_modules(|m| m.prefer_original_tracks = true);
                }
                let c = core.clone();
                runtime::spawn(async move {
                    c.reload_uncensor_manifests(true).await;
                });
                self.show_toast(cx, "Обновляем базы подмен…");
            }
            ChoiceValue::UncensorClearManifests => {
                core.clear_all_uncensor_manifests();
            }
            ChoiceValue::SetLocalAudioDir(raw) => {
                if raw.trim().is_empty() {
                    let def = noctune_cache::default_local_audio_dir();
                    let _ = std::fs::create_dir_all(&def);
                }
                core.set_local_audio_dir(raw);
                let resolved = core.state.read().settings.modules.effective_local_audio_dir();
                self.show_toast(
                    cx,
                    &format!(
                        "Папка локальных файлов: {}",
                        crate::uncensor_ui::format_short_dir_label(&resolved)
                    ),
                );
            }
            ChoiceValue::PasteLocalAudioDir => {
                let Some(raw) = Self::read_platform_clipboard() else {
                    self.show_toast(cx, "Буфер пуст. Скопируйте путь к папке с аудиофайлами");
                    return;
                };
                if Self::is_content_uri(&raw) {
                    self.show_toast(
                        cx,
                        "Ссылки content:// не поддерживаются. Укажите обычный путь к папке (или папку Noctune local_audio)",
                    );
                    return;
                }
                let path = noctune_core::uncensor::normalize_local_path_input(&raw);
                if !path.is_dir() {
                    self.show_toast(
                        cx,
                        &format!(
                            "Папка не найдена: {}",
                            crate::uncensor_ui::truncate_chars(&path.display().to_string(), 42)
                        ),
                    );
                    return;
                }
                core.set_local_audio_dir(path.display().to_string());
                self.show_toast(
                    cx,
                    &format!(
                        "Папка выбрана: {}",
                        crate::uncensor_ui::format_short_dir_label(&path)
                    ),
                );
            }
            ChoiceValue::CopyLocalAudioDir(path_str) => {
                cx.copy_to_clipboard(&path_str);
                self.show_toast(cx, "Путь папки скопирован в буфер");
            }
            ChoiceValue::ScanLocalAudioDir => {
                self.start_local_audio_scan(cx, &core, None);
                return;
            }
            ChoiceValue::OpenLocalAudioDirPicker => {
                let st = core.state.read();
                let (title, hint, options) = crate::uncensor_ui::build_local_dir_choices(&st);
                drop(st);
                self.open_choices_modal(cx, &title, &hint, options);
                return;
            }
            ChoiceValue::RequestAudioStoragePermission => {
                #[cfg(target_os = "android")]
                {
                    let perm = crate::android_auto::audio_storage_permission();
                    if crate::android_auto::check_permission_granted(perm) {
                        self.show_toast(cx, "Доступ к аудиофайлам уже разрешён");
                    } else if let Err(err) =
                        crate::android_auto::request_runtime_permission(perm, true)
                    {
                        self.show_toast(cx, &format!("Не удалось запросить доступ: {err}"));
                    }
                }
                #[cfg(not(target_os = "android"))]
                {
                    self.show_toast(cx, "Дополнительное разрешение не требуется");
                }
                return;
            }
            ChoiceValue::UncensorSearchTrack(track) => {
                self.start_uncensor_track_search(cx, &core, track);
                return;
            }
            ChoiceValue::UncensorApplyCatalog {
                track_id,
                replacement_id,
                label,
            } => {
                core.set_uncensor_track_override(track_id, replacement_id, Some(label));
            }
            ChoiceValue::UncensorPickLocalForTrack(track) => {
                self.start_local_audio_scan(cx, &core, Some(track));
                return;
            }
            ChoiceValue::UncensorBindLocalFile { track_id, path } => {
                let p = PathBuf::from(&path);
                if !p.is_file() {
                    self.show_toast(
                        cx,
                        &format!(
                            "Файл не найден: {}",
                            crate::uncensor_ui::truncate_chars(&path, 42)
                        ),
                    );
                    return;
                }
                core.apply_local_audio_override(track_id, path);
            }
            ChoiceValue::UncensorPasteLocalForTrack(track) => {
                let Some(raw) = Self::read_platform_clipboard() else {
                    self.show_toast(
                        cx,
                        "Буфер пуст. Скопируйте путь к аудиофайлу (.flac, .mp3, .m4a, .ogg, .wav, .mp4, .mka)",
                    );
                    return;
                };
                if Self::is_content_uri(&raw) {
                    self.show_toast(
                        cx,
                        "Ссылки content:// не поддерживаются. Скопируйте файл в папку Noctune (local_audio) или вставьте обычный путь",
                    );
                    return;
                }
                let path = noctune_core::uncensor::normalize_local_path_input(&raw);
                if !path.is_file() {
                    self.show_toast(
                        cx,
                        &format!(
                            "Аудиофайл не найден: {}",
                            crate::uncensor_ui::truncate_chars(&path.display().to_string(), 42)
                        ),
                    );
                    return;
                }
                if !noctune_core::uncensor::is_supported_audio_file(&path) {
                    self.show_toast(
                        cx,
                        "Нужен аудиофайл (.flac, .mp3, .m4a, .ogg, .wav, .mp4, .mka)",
                    );
                    return;
                }
                core.apply_local_audio_override(track.id, path.display().to_string());
            }
            ChoiceValue::UncensorRevertTrack {
                track_id,
                pin_original,
            } => {
                core.revert_track_uncensor(&track_id, pin_original);
            }
            ChoiceValue::UncensorClearCache => {
                core.clear_uncensor_cache();
            }
            ChoiceValue::UncensorClearAllOverrides => {
                core.clear_all_uncensor_overrides();
            }
            ChoiceValue::ConnectRelayMode(mode) => {
                runtime::connect_set_relay_mode(&core, &mut self.state.connect, mode);
                if mode == noctune_cache::ConnectRelayMode::Private
                    && self
                        .state
                        .connect
                        .config
                        .private_relay_url
                        .trim()
                        .is_empty()
                {
                    self.open_connect_modal(
                        cx,
                        ConnectSheetMode::EditPrivateUrl,
                        Some(&core),
                    );
                } else {
                    self.show_toast(cx, "Режим сети Connect обновлён");
                }
            }
            ChoiceValue::ConnectTrustedDeviceSelect {
                device_id,
                device_name,
            } => {
                self.open_choices_modal(
                    cx,
                    &device_name,
                    "Отозвать доступ этого устройства к комнате Noctune Connect?",
                    vec![ChoiceEntry::new(
                        ChoiceValue::ConnectRevokeDevice(device_id),
                        "Отозвать доступ",
                        false,
                    )],
                );
                return;
            }
            ChoiceValue::ConnectRevokeDevice(device_id) => {
                runtime::connect_revoke_device(&core, device_id);
                self.show_toast(cx, "Доступ устройства отозван");
            }
            ChoiceValue::YtProxyInput => {
                let cur = core.state.read().settings.yt_music.proxy_url.clone();
                self.open_yt_input_modal(cx, YtInputModalKind::Proxy, &cur);
                return;
            }
            ChoiceValue::YtProxyClear => {
                core.set_yt_proxy(String::new());
                self.show_toast(cx, "Прокси YouTube Music сброшен");
            }
            ChoiceValue::YtWaveMix(pct) => {
                core.set_yt_super_wave_percent(pct);
                self.show_toast(cx, &format!("Доля YT в Супер-Волне: {pct}%"));
            }
            ChoiceValue::YtAuthScanQr => {
                self.dispatch_actions(cx, vec![UiAction::OpenQrScanner]);
                return;
            }
            ChoiceValue::YtAuthPaste => {
                if let Some(clip) = Self::read_platform_clipboard()
                    && !clip.trim().is_empty()
                {
                    let raw = clip.trim().to_owned();
                    let core_bg = core.clone();
                    runtime::spawn(async move {
                        let _ = core_bg.yt_login_with_input(raw).await;
                    });
                    self.show_toast(cx, "Проверяем вход YouTube Music…");
                } else {
                    self.open_yt_input_modal(cx, YtInputModalKind::Cookie, "");
                    return;
                }
            }
            ChoiceValue::YtAuthManualSheet => {
                self.open_yt_input_modal(cx, YtInputModalKind::Cookie, "");
                return;
            }
            ChoiceValue::YtAuthVerify => {
                let core_bg = core.clone();
                runtime::spawn(async move {
                    let _ = core_bg.yt_verify_account().await;
                });
                self.show_toast(cx, "Проверяем сессию YouTube Music…");
            }
            ChoiceValue::YtAuthImportLibrary => {
                let core_bg = core.clone();
                runtime::spawn(async move {
                    let _ = core_bg.yt_import_personal_library().await;
                });
                self.show_toast(cx, "Загружаем медиатеку YouTube Music…");
            }
            ChoiceValue::YtAuthClear => {
                self.clear_yt_auth_and_sync(&core);
            }
            ChoiceValue::YtVersionSelect(idx) => {
                if let (Some(base_track), Some(yt)) = (
                    self.state.yt_versions_sheet.track.clone(),
                    self.state.yt_versions_sheet.versions.get(idx).cloned(),
                ) {
                    let pinned_video = if base_track.is_youtube() {
                        None
                    } else {
                        core.cache()
                            .get_canonical_link_for_ym(
                                &base_track.id,
                                Some(noctune_cache::CanonicalLinkKind::Manual),
                            )
                            .map(|link| link.yt_video_id)
                    };
                    let (title, hint, options) = screens::overlays::build_yt_version_actions(
                        &base_track,
                        pinned_video.as_deref(),
                        idx,
                        &yt,
                    );
                    self.open_choices_modal(cx, &title, &hint, options);
                    return;
                }
            }
            ChoiceValue::YtVersionPlay(idx) => {
                if let Some(yt_track) = self.state.yt_versions_sheet.versions.get(idx).cloned() {
                    runtime::yt_play_version(&core, yt_track);
                    self.show_toast(cx, "Включаем версию с YouTube…");
                }
            }
            ChoiceValue::YtVersionQueue(idx) => {
                if let Some(yt_track) = self.state.yt_versions_sheet.versions.get(idx).cloned() {
                    runtime::yt_queue_version(&core, yt_track, true);
                    self.show_toast(cx, "Добавлено следующим в очередь");
                }
            }
            ChoiceValue::YtVersionQueueTail(idx) => {
                if let Some(yt_track) = self.state.yt_versions_sheet.versions.get(idx).cloned() {
                    runtime::yt_queue_version(&core, yt_track, false);
                    self.show_toast(cx, "Добавлено в конец очереди");
                }
            }
            ChoiceValue::YtVersionPin(idx) => {
                if let (Some(base_track), Some(yt_track)) = (
                    self.state.yt_versions_sheet.track.clone(),
                    self.state.yt_versions_sheet.versions.get(idx).cloned(),
                ) && !base_track.is_youtube()
                {
                    runtime::yt_pin_version(&core, base_track.id, yt_track);
                    self.show_toast(cx, "Версия с YouTube закреплена");
                }
            }
            ChoiceValue::YtVersionUnpin(track_id) => {
                runtime::yt_unpin_version(&core, track_id);
                self.show_toast(cx, "Закреплённая версия сброшена");
            }
            ChoiceValue::YtImportPlaylistPaste => {
                self.open_yt_import_sheet(cx);
                return;
            }
            ChoiceValue::ProviderMode(mode) => {
                self.apply_provider_mode_switch(cx, mode);
            }
        }
        self.sync_ui(cx);
    }

    fn execute_entry_action(&mut self, cx: &mut Cx, action: EntryAction) {
        let Some(core) = runtime::get_core() else {
            return;
        };
        if core.state.read().jam.role == JamRole::Guest
            && matches!(
                &action,
                EntryAction::PlayTrackInList { .. }
                    | EntryAction::JumpQueue { .. }
                    | EntryAction::WavePreset { .. }
            )
        {
            self.show_toast(cx, "В Jam ведёт хост. Добавьте трек через •••");
            return;
        }
        match action {
            EntryAction::Folder(id) => {
                self.state.folder = Some(id);
                self.navigate(cx, NavRoute::Library);
            }
            EntryAction::WavePreset { seeds, title } => {
                let prefix = if core.is_youtube_only() {
                    "Волна YouTube"
                } else {
                    "Моя волна"
                };
                self.show_toast(cx, &format!("{prefix}: {title}"));
                runtime::spawn(async move {
                    core.start_wave(seeds, title).await;
                });
            }
            EntryAction::PlayTrackInList { tracks, index } => {
                let list = (*tracks).clone();
                runtime::spawn(async move {
                    core.play_queue(list, index, false).await;
                });
            }
            EntryAction::FiledPlaylist {
                owner_uid,
                kind,
                title,
            }
            | EntryAction::OpenPlaylist {
                owner_uid,
                kind,
                title,
            } => {
                let target = PendingDetailLoad::Playlist { owner_uid, kind };
                self.state.begin_detail_request(target.clone());
                self.show_loading_toast(cx, &format!("Открываем: {title}"), target);
                runtime::spawn(async move {
                    core.load_playlist(owner_uid, kind).await;
                });
            }
            EntryAction::Artist(id) => {
                let target = PendingDetailLoad::Artist(id.clone());
                self.state.begin_detail_request(target.clone());
                self.show_loading_toast(cx, "Загружаем артиста…", target);
                runtime::spawn(async move {
                    core.load_artist(id).await;
                });
            }
            EntryAction::Album(id) => {
                let target = PendingDetailLoad::Album(id.clone());
                self.state.begin_detail_request(target.clone());
                self.show_loading_toast(cx, "Загружаем альбом…", target);
                runtime::spawn(async move {
                    core.load_album(id).await;
                });
            }
            EntryAction::LoadMoreArtistAlbums {
                artist_id,
                next_page,
            } => {
                if self.state.artist_albums_loading {
                    return;
                }
                self.state.artist_albums_loading = true;
                let st = core.state.read();
                self.state.rebuild_lists(&st);
                drop(st);
                self.ui.redraw(cx);
                runtime::spawn(async move {
                    core.load_artist_albums_page(artist_id, next_page, "year".to_owned())
                        .await;
                });
            }
            EntryAction::LoadMoreSearch {
                query,
                kind,
                next_page,
                ..
            } => {
                if self.state.search_loading_more {
                    return;
                }
                self.state.search_loading_more = true;
                let st = core.state.read();
                self.state.rebuild_lists(&st);
                drop(st);
                self.ui.redraw(cx);
                runtime::spawn(async move {
                    core.search_page(query, kind, next_page).await;
                });
            }
            EntryAction::JumpQueue { index, revision } => {
                if core.state.read().queue_revision != revision {
                    let st = core.state.read();
                    self.state.rebuild_lists(&st);
                    return;
                }
                runtime::spawn(async move {
                    core.jump_to_queue_index(index).await;
                });
            }
        }
    }

    fn dispatch_actions(&mut self, cx: &mut Cx, actions: Vec<UiAction>) {
        for act in actions {
            match act {
                UiAction::Navigate(route) => {
                    self.dismiss_overlays_for_navigation(cx);
                    self.navigate(cx, route);
                }
                UiAction::SwitchPlayerRail(target) => self.switch_player_rail(cx, target),
                UiAction::GoBack => {
                    self.go_back(cx);
                }
                UiAction::SyncUi => self.sync_ui(cx),
                UiAction::RebuildLists => {
                    if let Some(core) = runtime::get_core() {
                        let st = core.state.read();
                        self.state.rebuild_lists(&st);
                    }
                    self.ui.redraw(cx);
                }
                UiAction::Redraw => self.ui.redraw(cx),
                UiAction::ShowToast(msg) => {
                    self.show_toast(cx, &msg);
                }
                UiAction::SlidePlayer(opening) => {
                    screens::player::slide_player(
                        &self.ui,
                        cx,
                        &mut self.state,
                        &mut self.player_driver,
                        opening,
                    );
                }
                UiAction::ToggleLyrics => {
                    let next = !self.state.lyrics_open;
                    self.set_lyrics_open(cx, next, true);
                }
                UiAction::OpenStudio { ai } => {
                    self.dismiss_overlays_for_navigation(cx);
                    screens::studio::open(&mut self.state, ai);
                    self.navigate(cx, NavRoute::Studio);
                }
                UiAction::OpenCollection { title, tracks } => {
                    if tracks.is_empty() {
                        self.show_toast(cx, "Нет доступных треков");
                    } else {
                        self.dismiss_overlays_for_navigation(cx);
                        if self.state.route != NavRoute::Library {
                            self.state.return_route = Some(self.state.route);
                            self.state.opened_artist = None;
                        }
                        self.state.moving_playlist = None;
                        self.state.folder = None;
                        self.state.opened_playlist = Some(OpenedCollection {
                            title,
                            kind_label: "ПОДБОРКА".to_owned(),
                            subtitle: None,
                            cover_url: None,
                            tracks,
                        });
                        screens::library::discard_folder_input(&self.ui, cx);
                        screens::library::reset_detail_scroll(&self.ui, cx, false);
                        self.navigate(cx, NavRoute::Library);
                    }
                }
                UiAction::OpenChoices {
                    title,
                    hint,
                    options,
                } => {
                    self.open_choices_modal(cx, &title, &hint, options);
                }
                UiAction::CloseChoices => {
                    screens::overlays::close_choices(
                        &self.ui,
                        cx,
                        &mut self.state,
                        &mut self.sheet_driver,
                    );
                    self.cancel_active_gestures(cx);
                }
                UiAction::ApplyChoice(val) => self.apply_choice(cx, val),
                UiAction::ShowAuthOverlay {
                    visible,
                    dismissible,
                } => {
                    self.show_auth_modal(cx, visible, dismissible);
                }
                UiAction::StartAuth => {
                    if self.auth_flow.is_some() {
                        self.finish_auth(cx, "Вход отменён");
                    } else {
                        self.state.auth_error.clear();
                        self.state.auth_busy = true;
                        self.state.auth_code = None;
                        self.state.auth_copied = false;
                        self.state.confirm_url = None;
                        screens::overlays::sync_auth_overlay(&self.ui, cx, &self.state);
                        self.ui.redraw(cx);
                        self.auth_flow = Some(crate::login::Login::begin());
                    }
                }
                UiAction::CancelAuth(msg) => self.finish_auth(cx, &msg),
                UiAction::OpenOAuthUrl(url) => {
                    if let Some(code) = self.state.auth_code.clone() {
                        cx.copy_to_clipboard(&code);
                        self.state.auth_copied = true;
                        screens::overlays::sync_auth_overlay(&self.ui, cx, &self.state);
                    }
                    self.open_login(cx, &url);
                }
                UiAction::EnterLocalAccess => {
                    self.finish_auth(cx, "");
                    self.show_auth_modal(cx, false, false);
                    self.state.moving_playlist = None;
                    self.state.folder = None;
                    self.state.opened_playlist = None;
                    self.state.opened_artist = None;
                    self.state.artist_show_all_releases = false;
                    self.state.artist_albums_loading = false;
                    self.state.return_route = None;
                    self.state.lib_sub = LibrarySubTab::Offline;
                    screens::library::discard_folder_input(&self.ui, cx);
                    self.navigate(cx, NavRoute::Library);
                }
                UiAction::ExecuteEntry(action) => self.execute_entry_action(cx, action),
                UiAction::OpenTrackArtist(track) => self.open_track_artist(cx, track),
                UiAction::OpenTrackAlbum(track) => self.open_track_album(cx, track),
                UiAction::OpenTrackActions { track, slot } => {
                    self.open_track_actions_modal(cx, track, slot);
                }
                UiAction::CloseTrackActions => {
                    screens::overlays::close_track_actions(&self.ui, cx, &mut self.state);
                    self.cancel_active_gestures(cx);
                }
                UiAction::RequestStats(days) => self.request_stats(cx, days),
                UiAction::RequestSearch(q) => self.submit_search(cx, Some(q)),
                UiAction::ScheduleSearchDebounce => {
                    cx.stop_timer(self.search_timer);
                    self.search_rx = None;
                    if !screens::search::query_text(&self.ui, cx).trim().is_empty() {
                        self.search_timer = cx.start_timeout(0.35);
                    }
                }
                UiAction::ClearSearch => self.clear_search(cx),
                UiAction::RefreshStorage { clear } => self.refresh_storage(clear),
                UiAction::RequestLyrics { track_id } => {
                    if let Some(core) = runtime::get_core() {
                        screens::player::request_lyrics(
                            &self.ui,
                            cx,
                            &mut self.state,
                            &mut self.player_driver,
                            &core,
                            track_id,
                        );
                    }
                }
                UiAction::FollowLyricsNow => {
                    screens::player::follow_lyrics_now(
                        &self.ui,
                        cx,
                        &mut self.state,
                        &mut self.player_driver,
                    );
                }
                UiAction::SeekFraction(val) => {
                    if let Some(core) = runtime::get_core() {
                        let dur = core.state.read().duration_secs;
                        if dur > 0.5 {
                            let target = val.clamp(0.0, 1.0) * dur;
                            runtime::spawn(async move {
                                core.seek_secs(target).await;
                            });
                        }
                    }
                }
                UiAction::TogglePlayPause => {
                    if let Some(core) = runtime::get_core() {
                        core.toggle_play_pause();
                        self.sync_ui(cx);
                    }
                }
                UiAction::NextTrack => {
                    if let Some(core) = runtime::get_core() {
                        runtime::spawn(async move {
                            core.mobile_skip(true, true).await;
                            runtime::notify_ui();
                        });
                    }
                }
                UiAction::PrevTrack => {
                    if let Some(core) = runtime::get_core() {
                        runtime::spawn(async move {
                            core.mobile_skip(false, true).await;
                            runtime::notify_ui();
                        });
                    }
                }
                UiAction::ToggleLike(track) => {
                    if let Some(core) = runtime::get_core() {
                        runtime::spawn(async move {
                            core.toggle_like_track(track).await;
                        });
                    }
                }
                UiAction::CycleShuffle => {
                    if let Some(core) = runtime::get_core() {
                        self.show_toast(cx, "Перемешивание переключено");
                        runtime::spawn(async move {
                            core.cycle_shuffle_mode(None).await;
                        });
                    }
                }
                UiAction::CycleRepeat => {
                    if let Some(core) = runtime::get_core() {
                        let next = core.state.read().repeat.cycle();
                        core.set_repeat(next);
                        let msg = match next {
                            noctune_cache::RepeatMode::None => "Повтор: выкл",
                            noctune_cache::RepeatMode::Playlist => "Повтор: плейлист",
                            noctune_cache::RepeatMode::Track => "Повтор: трек",
                        };
                        self.show_toast(cx, msg);
                        self.sync_ui(cx);
                    }
                }
                UiAction::DownloadOffline(track) => {
                    if let Some(core) = runtime::get_core() {
                        self.show_toast(cx, "Скачиваем трек в офлайн…");
                        runtime::spawn(async move {
                            core.download_offline_track(track).await;
                        });
                    }
                }
                UiAction::RemoveOffline(track_id) => {
                    if let Some(core) = runtime::get_core() {
                        runtime::tokio_rt()
                            .spawn_blocking(move || core.remove_offline_track(&track_id));
                    }
                }
                UiAction::OpenNotificationsSettings => {
                    #[cfg(target_os = "android")]
                    {
                        use crate::android_auto::{open_activity, Destination};
                        if open_activity(Destination::Notifications).is_err() {
                            self.show_toast(
                                cx,
                                "Откройте настройки Android → Noctune → Уведомления",
                            );
                        }
                    }
                    #[cfg(target_os = "ios")]
                    crate::ios_bridge::open_app_settings(true);
                    #[cfg(not(any(target_os = "android", target_os = "ios")))]
                    self.show_toast(cx, "Доступно на Android и iOS");
                }
                UiAction::CopyToClipboard(text) => {
                    cx.copy_to_clipboard(&text);
                }
                UiAction::CollectDebugReport => {
                    if let Some(core) = runtime::get_core() {
                        match core.save_debug_report() {
                            Ok(report) => {
                                cx.copy_to_clipboard(&report.text);
                                self.show_toast(
                                    cx,
                                    "Дебаг-отчёт скопирован в буфер и сохранён",
                                );
                            }
                            Err(_) => {
                                let text = core.collect_debug_report();
                                cx.copy_to_clipboard(&text);
                                self.show_toast(cx, "Дебаг-отчёт скопирован в буфер");
                            }
                        }
                    } else {
                        self.show_toast(cx, "Ядро плеера ещё запускается");
                    }
                }
                UiAction::PickAuthInterface(interface) => {
                    if let Some(core) = runtime::get_core() {
                        core.mutate_settings(|settings| settings.switch_mobile_interface(interface));
                    } else {
                        self.state.interface = interface;
                    }
                    self.sync_ui(cx);
                }
                UiAction::PickAuthAccent(accent_id) => {
                    if let Some(core) = runtime::get_core() {
                        core.mutate_settings(|settings| {
                            settings.theme_accent = accent_id.to_owned();
                        });
                    }
                    self.sync_ui(cx);
                }
                UiAction::CompleteOnboarding => {
                    if let Some(core) = runtime::get_core() {
                        core.mutate_settings(|settings| {
                            settings.mobile_onboarding_done = true;
                        });
                    }
                    self.state.auth_pick_style = false;
                    screens::overlays::sync_auth_overlay(&self.ui, cx, &self.state);
                    self.ui.redraw(cx);
                }
                UiAction::OpenStylePicker => {
                    if self.auth_flow.is_some() {
                        self.finish_auth(cx, "");
                    }
                    self.state.auth_pick_style = true;
                    screens::overlays::sync_auth_overlay(&self.ui, cx, &self.state);
                    self.ui.redraw(cx);
                }
                UiAction::CopyAuthCode => {
                    if let Some(code) = self.state.auth_code.clone() {
                        cx.copy_to_clipboard(&code);
                        self.state.auth_copied = true;
                        screens::overlays::sync_auth_overlay(&self.ui, cx, &self.state);
                        self.show_toast(cx, "Код скопирован в буфер обмена");
                    }
                }
                UiAction::RefreshAccountProfile => {
                    if let Some(core) = runtime::get_core() {
                        if core.is_youtube_only() {
                            if core.is_yt_authenticated() {
                                self.show_toast(cx, "Проверяем аккаунт YouTube Music…");
                                runtime::spawn(async move {
                                    let _ = core.yt_verify_account().await;
                                });
                            } else {
                                self.show_toast(cx, "Проверяем соединение с YouTube Music…");
                                runtime::spawn(async move {
                                    let _ = core.check_yt_connectivity().await;
                                });
                            }
                        } else {
                            self.show_toast(cx, "Обновляем статус профиля…");
                            runtime::spawn(async move {
                                match core.refresh_account_status().await {
                                    Ok(_) => core.emit(CoreNotification::Toast(
                                        "Статус профиля обновлён".into(),
                                    )),
                                    Err(e) => core.emit(CoreNotification::Toast(format!(
                                        "Не удалось обновить профиль: {e}"
                                    ))),
                                }
                            });
                        }
                    }
                }
                UiAction::OpenExternalUrl(url) => {
                    #[cfg(target_os = "android")]
                    {
                        use crate::android_auto::{open_activity, Destination};
                        if open_activity(Destination::ExternalUrl(&url)).is_err() {
                            self.show_toast(cx, "Не удалось открыть ссылку в браузере");
                        }
                    }
                    #[cfg(target_os = "ios")]
                    {
                        if !crate::ios_bridge::open_url(&url) {
                            self.show_toast(cx, "Не удалось открыть ссылку");
                        }
                    }
                    #[cfg(not(any(target_os = "android", target_os = "ios")))]
                    cx.open_url(&url, OpenUrlInPlace::No);
                }
                UiAction::OpenLibraryTab { tab, artists_mode } => {
                    self.dismiss_overlays_for_navigation(cx);
                    let origin = (self.state.route != NavRoute::Library).then_some(self.state.route);
                    self.state.moving_playlist = None;
                    self.state.opened_playlist = None;
                    self.state.opened_artist = None;
                    self.state.artist_show_all_releases = false;
                    self.state.artist_albums_loading = false;
                    self.state.return_route = origin;
                    self.state.folder = None;
                    self.state.lib_sub = tab;
                    self.state.lib_albums_show_artists = artists_mode;
                    self.navigate(cx, NavRoute::Library);
                }
                UiAction::OpenQrScanner => {
                    #[cfg(target_os = "android")]
                    {
                        if crate::android_auto::open_qr_scanner().is_err() {
                            self.show_toast(cx, "Не удалось открыть камеру для сканирования QR");
                        }
                    }
                    #[cfg(target_os = "ios")]
                    {
                        if !crate::ios_bridge::open_qr_scanner() {
                            self.show_toast(cx, "Не удалось открыть сканер QR");
                        }
                    }
                    #[cfg(not(any(target_os = "android", target_os = "ios")))]
                    self.show_toast(cx, "Сканер QR доступен на Android и iOS");
                }
                UiAction::SyncCloudNow => {
                    if let Some(core) = runtime::get_core() {
                        let cfg = core.cloud_sync_config();
                        if !cfg.is_configured() {
                            self.show_toast(
                                cx,
                                "Сначала отсканируйте QR-код на компьютере или вставьте код переноса",
                            );
                        } else {
                            self.show_toast(cx, "Синхронизируем данные…");
                            runtime::spawn(async move {
                                core.run_cloud_sync(false).await;
                            });
                        }
                    }
                }
                UiAction::PasteCloudSyncCode => {
                    let Some(raw) = Self::read_platform_clipboard() else {
                        self.show_toast(
                            cx,
                            "Буфер пуст. Скопируйте «Код переноса» в настройках на ПК или отсканируйте QR.",
                        );
                        continue;
                    };
                    self.apply_scanned_or_pasted_payload(cx, &raw);
                }
                UiAction::ToggleCloudAutoSync => {
                    if let Some(core) = runtime::get_core() {
                        let mut cfg = core.cloud_sync_config();
                        cfg.auto_sync = !cfg.auto_sync;
                        let _ = core.save_cloud_sync_config(cfg);
                        self.sync_ui(cx);
                    }
                }
                UiAction::ToggleCloudSyncProfile => {
                    if let Some(core) = runtime::get_core() {
                        let mut cfg = core.cloud_sync_config();
                        cfg.sync_profile = !cfg.sync_profile;
                        let _ = core.save_cloud_sync_config(cfg);
                        self.sync_ui(cx);
                    }
                }
                UiAction::ToggleCloudSyncYtAuth => {
                    if let Some(core) = runtime::get_core() {
                        let mut cfg = core.cloud_sync_config();
                        cfg.sync_yt_auth = !cfg.sync_yt_auth;
                        let enabled = cfg.sync_yt_auth;
                        if let Err(err) = core.save_cloud_sync_config(cfg) {
                            self.show_toast(cx, &format!("Ошибка сохранения синка: {err}"));
                        } else if enabled {
                            let saved = core.cloud_sync_config();
                            if saved.is_configured() {
                                let core_bg = core.clone();
                                runtime::spawn(async move {
                                    core_bg.run_cloud_sync(false).await;
                                });
                            } else {
                                self.show_toast(
                                    cx,
                                    "Включено — отсканируйте QR синхронизации на ПК",
                                );
                            }
                        } else {
                            self.show_toast(cx, "Синхронизация входа YouTube Music выключена");
                        }
                        self.sync_ui(cx);
                    }
                }
                UiAction::RequestNotificationPermission => {
                    #[cfg(target_os = "android")]
                    {
                        use crate::android_auto::{
                            check_permission_granted, open_activity, request_runtime_permission,
                            Destination,
                        };
                        let granted =
                            check_permission_granted("android.permission.POST_NOTIFICATIONS");
                        self.state.notif_granted = Some(granted);
                        if granted {
                            let _ = open_activity(Destination::Notifications);
                        } else if request_runtime_permission(
                            "android.permission.POST_NOTIFICATIONS",
                            true,
                        )
                        .is_err()
                        {
                            let _ = open_activity(Destination::Notifications);
                        }
                        self.sync_ui(cx);
                    }
                    #[cfg(target_os = "ios")]
                    {
                        if self.state.notif_granted == Some(true) {
                            crate::ios_bridge::open_app_settings(true);
                        } else {
                            crate::ios_bridge::request_notification_permission(true);
                        }
                    }
                    #[cfg(not(any(target_os = "android", target_os = "ios")))]
                    self.show_toast(cx, "Доступно на Android и iOS");
                }
                UiAction::RequestCameraPermission => {
                    #[cfg(target_os = "android")]
                    {
                        use crate::android_auto::{
                            check_permission_granted, request_runtime_permission,
                        };
                        let granted = check_permission_granted("android.permission.CAMERA");
                        self.state.camera_granted = Some(granted);
                        if granted {
                            self.show_toast(cx, "Доступ к камере уже разрешён");
                        } else if request_runtime_permission("android.permission.CAMERA", true)
                            .is_err()
                        {
                            self.show_toast(
                                cx,
                                "Разрешите доступ к камере в настройках Android → Noctune",
                            );
                        }
                        self.sync_ui(cx);
                    }
                    #[cfg(target_os = "ios")]
                    {
                        let granted = crate::ios_bridge::camera_permission_granted();
                        self.state.camera_granted = Some(granted);
                        if granted {
                            self.show_toast(cx, "Доступ к камере уже разрешён");
                        } else {
                            crate::ios_bridge::request_camera_permission(true);
                        }
                        self.sync_ui(cx);
                    }
                    #[cfg(not(any(target_os = "android", target_os = "ios")))]
                    self.show_toast(cx, "Доступно на Android и iOS");
                }
                UiAction::OpenConnectSheet(mode) => {
                    if mode == ConnectSheetMode::ShowQr
                        && let Some(core) = runtime::get_core()
                        && let Err(err) =
                            runtime::connect_generate_qr(&core, &mut self.state.connect)
                    {
                        self.state.connect.last_error = Some(err.clone());
                        self.show_toast(cx, &err);
                    } else if mode == ConnectSheetMode::CreateCode
                        && let Some(core) = runtime::get_core()
                    {
                        runtime::connect_create_code(&core, &mut self.state.connect);
                    }
                    self.open_connect_modal(cx, mode, runtime::get_core().as_deref());
                }
                UiAction::CloseConnectSheet => {
                    screens::overlays::dismiss_connect_sheet(
                        &self.ui,
                        cx,
                        &mut self.state,
                        &mut self.sheet_driver,
                    );
                    self.cancel_active_gestures(cx);
                }
                UiAction::ConnectTransferTo(target_device_id) => {
                    if let Some(core) = runtime::get_core() {
                        runtime::connect_transfer_to(&core, target_device_id);
                        self.sync_ui(cx);
                    }
                }
                UiAction::ConnectTakeoverLocal => {
                    if let Some(core) = runtime::get_core() {
                        runtime::connect_listen_here(&core);
                        self.sync_ui(cx);
                    }
                }
                UiAction::ConnectSetActiveVolume(vol) => {
                    if let Some(core) = runtime::get_core() {
                        runtime::connect_set_active_volume(&core, &mut self.state.connect, vol);
                        self.sync_ui(cx);
                    }
                }
                UiAction::ConnectToggleActiveMute => {
                    if let Some(core) = runtime::get_core() {
                        runtime::connect_toggle_active_mute(&core, &mut self.state.connect);
                        self.sync_ui(cx);
                    }
                }
                UiAction::ConnectToggleEnabled => {
                    if let Some(core) = runtime::get_core() {
                        runtime::connect_toggle_enabled(&core, &mut self.state.connect);
                        self.sync_ui(cx);
                    }
                }
                UiAction::ConnectGenerateQr => {
                    if let Some(core) = runtime::get_core() {
                        match runtime::connect_generate_qr(&core, &mut self.state.connect) {
                            Ok(()) => {
                                self.open_connect_modal(cx, ConnectSheetMode::ShowQr, Some(&core));
                            }
                            Err(err) => self.show_toast(cx, &err),
                        }
                    }
                }
                UiAction::ConnectCreateCode => {
                    if let Some(core) = runtime::get_core() {
                        runtime::connect_create_code(&core, &mut self.state.connect);
                        self.open_connect_modal(cx, ConnectSheetMode::CreateCode, Some(&core));
                    }
                }
                UiAction::ConnectJoinInput(raw) => {
                    if let Some(core) = runtime::get_core() {
                        match runtime::connect_join_input(&core, &mut self.state.connect, &raw) {
                            Ok(msg) => {
                                self.show_toast(cx, &msg);
                                self.state.connect.root_mode = ConnectSheetMode::Devices;
                                self.state.connect.sheet_mode = ConnectSheetMode::Devices;
                                self.sync_ui(cx);
                            }
                            Err(err) => {
                                self.state.connect.last_error = Some(err.clone());
                                self.show_toast(cx, &err);
                                self.sync_ui(cx);
                            }
                        }
                    }
                }
                UiAction::ConnectSaveDeviceName(name) => {
                    if let Some(core) = runtime::get_core() {
                        match runtime::connect_set_device_name(
                            &core,
                            &mut self.state.connect,
                            name,
                        ) {
                            Ok(()) => {
                                self.show_toast(cx, "Имя устройства сохранено");
                                screens::overlays::dismiss_connect_sheet(
                                    &self.ui,
                                    cx,
                                    &mut self.state,
                                    &mut self.sheet_driver,
                                );
                                self.sync_ui(cx);
                            }
                            Err(err) => self.show_toast(cx, &err),
                        }
                    }
                }
                UiAction::ConnectSavePrivateUrl(url) => {
                    if let Some(core) = runtime::get_core() {
                        match runtime::connect_set_private_url(
                            &core,
                            &mut self.state.connect,
                            url,
                        ) {
                            Ok(()) => {
                                self.show_toast(cx, "Адрес relay-сервера сохранён");
                                screens::overlays::dismiss_connect_sheet(
                                    &self.ui,
                                    cx,
                                    &mut self.state,
                                    &mut self.sheet_driver,
                                );
                                self.sync_ui(cx);
                            }
                            Err(err) => self.show_toast(cx, &err),
                        }
                    }
                }
                UiAction::ConnectPasteInput => {
                    if let Some(clip) = Self::read_platform_clipboard() {
                        let trimmed = clip.trim().to_owned();
                        self.state.connect.active_input = trimmed.clone();
                        screens::overlays::set_connect_input_text(&self.ui, cx, &trimmed);
                        self.ui.redraw(cx);
                    } else {
                        self.show_toast(cx, "Буфер обмена пуст");
                    }
                }
                UiAction::ConnectDeriveFromCloudSync => {
                    if let Some(core) = runtime::get_core() {
                        match runtime::connect_derive_from_cloud_sync(
                            &core,
                            &mut self.state.connect,
                        ) {
                            Ok(msg) => {
                                self.show_toast(cx, &msg);
                                self.state.connect.root_mode = ConnectSheetMode::Devices;
                                self.state.connect.sheet_mode = ConnectSheetMode::Devices;
                                self.sync_ui(cx);
                            }
                            Err(err) => {
                                self.state.connect.last_error = Some(err.clone());
                                self.show_toast(cx, &err);
                                self.sync_ui(cx);
                            }
                        }
                    }
                }
                UiAction::YtCheckConnection => {
                    if let Some(core) = runtime::get_core() {
                        runtime::yt_check_connectivity(&core);
                        self.show_toast(cx, "Проверяем соединение с YouTube Music…");
                    }
                }
                UiAction::YtSetProxy(url) => {
                    if let Some(core) = runtime::get_core() {
                        let trimmed = url.trim();
                        if trimmed.is_empty() {
                            core.set_yt_proxy(String::new());
                            self.show_toast(cx, "Прокси YouTube Music сброшен");
                            self.sync_ui(cx);
                        } else {
                            match noctune_ytmusic::normalize_yt_proxy_url(trimmed) {
                                Ok(normalized) => {
                                    core.set_yt_proxy(normalized);
                                    self.show_toast(cx, "Прокси YouTube Music обновлён");
                                    self.sync_ui(cx);
                                }
                                Err(err) => {
                                    self.show_toast(cx, &format!("Некорректный прокси: {err}"));
                                }
                            }
                        }
                    }
                }
                UiAction::YtSetCookie(cookie) => {
                    if let Some(core) = runtime::get_core() {
                        let trimmed = cookie.trim().to_owned();
                        if trimmed.is_empty() {
                            self.show_toast(cx, "Вставьте непустой заголовок Cookie");
                        } else {
                            core.import_yt_cookies(trimmed, None);
                            self.sync_ui(cx);
                        }
                    }
                }
                UiAction::YtClearCookie => {
                    if let Some(core) = runtime::get_core() {
                        self.clear_yt_auth_and_sync(&core);
                        self.sync_ui(cx);
                    }
                }
                UiAction::YtSearchSwitchSource { canonical_key } => {
                    if let Some(core) = runtime::get_core() {
                        let _ = core.switch_unified_search_source(&canonical_key);
                    }
                }
                UiAction::YtVersionsLoad(track) => {
                    let uses_yt = runtime::get_core()
                        .map(|c| c.provider_mode().uses_youtube())
                        .unwrap_or(self.state.provider_mode.uses_youtube());
                    if !uses_yt {
                        continue;
                    }
                    self.state.yt_versions_sheet = YtVersionsSheetState {
                        open: true,
                        loading: true,
                        track: Some(track.clone()),
                        versions: Vec::new(),
                        error: None,
                    };
                    if let Some(core) = runtime::get_core() {
                        runtime::yt_load_versions(&core, track);
                        self.show_toast(cx, "Ищем версии на YouTube Music…");
                    }
                }
                UiAction::YtVersionPlay { yt_track, .. } => {
                    if let Some(core) = runtime::get_core() {
                        runtime::yt_play_version(&core, yt_track);
                        self.show_toast(cx, "Включаем версию с YouTube…");
                    }
                }
                UiAction::YtVersionQueue { yt_track, next } => {
                    if let Some(core) = runtime::get_core() {
                        runtime::yt_queue_version(&core, yt_track, next);
                        self.show_toast(
                            cx,
                            if next {
                                "Добавлено следующим в очередь"
                            } else {
                                "Добавлено в конец очереди"
                            },
                        );
                    }
                }
                UiAction::YtVersionPin {
                    ym_track_id,
                    yt_track,
                } => {
                    if let Some(core) = runtime::get_core() {
                        runtime::yt_pin_version(&core, ym_track_id, yt_track);
                        self.show_toast(cx, "Версия с YouTube закреплена");
                    }
                }
                UiAction::YtVersionUnpin(ym_track_id) => {
                    if let Some(core) = runtime::get_core() {
                        runtime::yt_unpin_version(&core, ym_track_id);
                        self.show_toast(cx, "Закреплённая версия сброшена");
                    }
                }
                UiAction::YtImportPlaylist(url_or_id) => {
                    if let Some(core) = runtime::get_core() {
                        let trimmed = url_or_id.trim().to_owned();
                        if trimmed.is_empty() {
                            self.show_toast(cx, "Укажите ссылку или ID плейлиста YouTube");
                        } else {
                            runtime::yt_import_playlist(&core, trimmed);
                            self.show_toast(cx, "Импортируем плейлист YouTube…");
                        }
                    }
                }
                UiAction::YtOpenImportSheet => {
                    self.open_yt_import_sheet(cx);
                }
                UiAction::YtOpenProxySheet => {
                    let cur = runtime::get_core()
                        .map(|core| core.state.read().settings.yt_music.proxy_url.clone())
                        .unwrap_or_default();
                    self.open_yt_input_modal(cx, YtInputModalKind::Proxy, &cur);
                }
                UiAction::YtOpenAuthSheet => {
                    let (authed, acc_label) = runtime::get_core()
                        .map(|core| {
                            let yt = &core.state.read().settings.yt_music;
                            let ok = !yt.cookie_header.trim().is_empty()
                                || !yt.oauth_token.trim().is_empty();
                            let lbl = if !yt.account_name.trim().is_empty() {
                                if yt.account_handle.trim().is_empty() {
                                    yt.account_name.trim().to_string()
                                } else {
                                    format!(
                                        "{} ({})",
                                        yt.account_name.trim(),
                                        yt.account_handle.trim()
                                    )
                                }
                            } else {
                                "Авторизован".to_string()
                            };
                            (ok, lbl)
                        })
                        .unwrap_or((false, String::new()));

                    let mut options = Vec::new();
                    if authed {
                        options.push(ChoiceEntry {
                            value: ChoiceValue::YtAuthImportLibrary,
                            label: "Загрузить мою медиатеку YT".to_owned(),
                            current: false,
                        });
                        options.push(ChoiceEntry {
                            value: ChoiceValue::YtAuthVerify,
                            label: "Проверить сессию".to_owned(),
                            current: false,
                        });
                    }
                    options.push(ChoiceEntry {
                        value: ChoiceValue::YtAuthScanQr,
                        label: "Войти по QR с ПК".to_owned(),
                        current: false,
                    });
                    options.push(ChoiceEntry {
                        value: ChoiceValue::YtAuthPaste,
                        label: "Вставить код / cURL из буфера".to_owned(),
                        current: false,
                    });
                    options.push(ChoiceEntry {
                        value: ChoiceValue::YtAuthManualSheet,
                        label: "Ввести вручную".to_owned(),
                        current: false,
                    });
                    if authed {
                        options.push(ChoiceEntry {
                            value: ChoiceValue::YtAuthClear,
                            label: "Выйти из аккаунта YouTube".to_owned(),
                            current: false,
                        });
                    }
                    let hint = if authed {
                        format!(
                            "Текущий аккаунт: {acc_label}. Можно загрузить личные плейлисты или сменить аккаунт по QR с ПК."
                        )
                    } else {
                        "На ПК: Настройки → YouTube Music → Войти из браузера → «QR для телефона», затем отсканируйте камерой.".to_owned()
                    };
                    self.dispatch_actions(
                        cx,
                        vec![UiAction::OpenChoices {
                            title: "Аккаунт YouTube Music".to_owned(),
                            hint,
                            options,
                        }],
                    );
                }
                UiAction::YtPasteModalInput => {
                    if let Some(clip) = Self::read_platform_clipboard() {
                        screens::overlays::set_yt_input_text(&self.ui, cx, clip.trim());
                        self.ui.redraw(cx);
                    } else {
                        self.show_toast(cx, "Буфер обмена пуст");
                    }
                }
                UiAction::YtClearModalInput => {
                    let Some(core) = runtime::get_core() else {
                        continue;
                    };
                    match self.state.yt_input_modal {
                        Some(YtInputModalKind::Proxy) => {
                            screens::overlays::close_choices(
                                &self.ui,
                                cx,
                                &mut self.state,
                                &mut self.sheet_driver,
                            );
                            core.set_yt_proxy(String::new());
                            self.show_toast(cx, "Прокси YouTube Music сброшен");
                            self.sync_ui(cx);
                        }
                        Some(YtInputModalKind::Cookie) => {
                            screens::overlays::close_choices(
                                &self.ui,
                                cx,
                                &mut self.state,
                                &mut self.sheet_driver,
                            );
                            self.clear_yt_auth_and_sync(&core);
                            self.sync_ui(cx);
                        }
                        Some(YtInputModalKind::ImportPlaylist) | None => {
                            screens::overlays::set_yt_input_text(&self.ui, cx, "");
                            self.ui.redraw(cx);
                        }
                    }
                }
                UiAction::YtSubmitModalInput(raw) => {
                    let Some(core) = runtime::get_core() else {
                        continue;
                    };
                    let trimmed = raw.trim().to_owned();
                    match self.state.yt_input_modal {
                        Some(YtInputModalKind::Proxy) => {
                            if trimmed.is_empty() {
                                screens::overlays::close_choices(
                                    &self.ui,
                                    cx,
                                    &mut self.state,
                                    &mut self.sheet_driver,
                                );
                                core.set_yt_proxy(String::new());
                                self.show_toast(cx, "Прокси YouTube Music сброшен");
                                self.sync_ui(cx);
                            } else {
                                match noctune_ytmusic::normalize_yt_proxy_url(&trimmed) {
                                    Ok(normalized) => {
                                        screens::overlays::close_choices(
                                            &self.ui,
                                            cx,
                                            &mut self.state,
                                            &mut self.sheet_driver,
                                        );
                                        core.set_yt_proxy(normalized);
                                        self.show_toast(cx, "Прокси YouTube Music обновлён");
                                        self.sync_ui(cx);
                                    }
                                    Err(err) => {
                                        self.show_toast(cx, &format!("Некорректный прокси: {err}"));
                                    }
                                }
                            }
                        }
                        Some(YtInputModalKind::Cookie) => {
                            if trimmed.is_empty() {
                                self.show_toast(cx, "Вставьте код переноса, cURL или cookie");
                            } else {
                                screens::overlays::close_choices(
                                    &self.ui,
                                    cx,
                                    &mut self.state,
                                    &mut self.sheet_driver,
                                );
                                let core_bg = core.clone();
                                runtime::spawn(async move {
                                    let _ = core_bg.yt_login_with_input(trimmed).await;
                                });
                                self.show_toast(cx, "Проверяем вход YouTube Music…");
                                self.sync_ui(cx);
                            }
                        }
                        Some(YtInputModalKind::ImportPlaylist) => {
                            if trimmed.is_empty() {
                                self.show_toast(
                                    cx,
                                    "Вставьте ссылку на плейлист music.youtube.com/playlist?list=...",
                                );
                            } else {
                                screens::overlays::close_choices(
                                    &self.ui,
                                    cx,
                                    &mut self.state,
                                    &mut self.sheet_driver,
                                );
                                runtime::yt_import_playlist(&core, trimmed);
                                self.show_toast(cx, "Импортируем плейлист YouTube…");
                            }
                        }
                        None => {}
                    }
                }
                UiAction::YtToggleEnabled(enabled) => {
                    if let Some(core) = runtime::get_core() {
                        let prev = core.provider_mode();
                        core.set_yt_enabled(enabled);
                        let next = core.provider_mode();
                        self.apply_provider_mode_reset_ui(cx, prev, next);
                        self.show_toast(
                            cx,
                            if enabled {
                                "YouTube Music включён"
                            } else {
                                "YouTube Music выключен"
                            },
                        );
                        self.sync_ui(cx);
                    }
                }
                UiAction::YtToggleUseLanGateway(enabled) => {
                    if let Some(core) = runtime::get_core() {
                        core.set_yt_use_lan_gateway(enabled);
                        self.sync_ui(cx);
                    }
                }
                UiAction::YtToggleAutoFallback(enabled) => {
                    if let Some(core) = runtime::get_core() {
                        core.set_yt_auto_fallback(enabled);
                        self.sync_ui(cx);
                    }
                }
                UiAction::YtToggleAutoUncensor(enabled) => {
                    if let Some(core) = runtime::get_core() {
                        core.set_yt_auto_uncensor(enabled);
                        self.sync_ui(cx);
                    }
                }
                UiAction::YtToggleUnifiedSearch(enabled) => {
                    if let Some(core) = runtime::get_core() {
                        core.set_yt_unified_search(enabled);
                        self.sync_ui(cx);
                    }
                }
                UiAction::YtSetWaveMixPercent(pct) => {
                    if let Some(core) = runtime::get_core() {
                        core.set_yt_super_wave_percent(pct);
                        self.sync_ui(cx);
                    }
                }
                UiAction::SetProviderMode(mode) => {
                    self.apply_provider_mode_switch(cx, mode);
                    self.sync_ui(cx);
                }
                UiAction::FetchSearchCategory { query, filter_idx } => {
                    if let Some(core) = runtime::get_core() {
                        let req_id = self.state.begin_search_request(&query);
                        let kind = match filter_idx {
                            0 => "track",
                            1 => "artist",
                            2 => "album",
                            3 => "playlist",
                            _ => "all",
                        };
                        let has_any =
                            self.state.unified_search.as_ref().is_some_and(|u| match filter_idx {
                                0 => !u.tracks.is_empty(),
                                1 => !u.artists.is_empty(),
                                2 => !u.albums.is_empty(),
                                3 => !u.playlists.is_empty(),
                                _ => false,
                            });
                        if !has_any {
                            {
                                let mut snap = render_snapshot().write();
                                snap.search_in_progress = true;
                                snap.search_failed = false;
                            }
                            self.ui.redraw(cx);
                        }
                        let kind = kind.to_owned();
                        runtime::spawn(async move {
                            core.search_page_with_request_id(query, kind, 0, Some(req_id))
                                .await;
                            runtime::notify_ui();
                        });
                    }
                }
                UiAction::OpenProviderModePicker => {
                    let current = runtime::get_core()
                        .map(|c| c.provider_mode())
                        .unwrap_or(self.state.provider_mode);
                    let options = noctune_cache::MusicProviderMode::ALL
                        .into_iter()
                        .map(|mode| {
                            ChoiceEntry::new(
                                ChoiceValue::ProviderMode(mode),
                                mode.label_ru(),
                                mode == current,
                            )
                        })
                        .collect();
                    self.open_choices_modal(
                        cx,
                        "Режим сервисов",
                        "Выберите источники музыки — переключение работает на лету.",
                        options,
                    );
                }
            }
        }
        self.update_tick_timer(cx);
    }

    fn refresh_platform_permissions(&mut self) {
        #[cfg(target_os = "android")]
        {
            self.state.notif_granted = Some(crate::android_auto::check_permission_granted(
                "android.permission.POST_NOTIFICATIONS",
            ));
            self.state.camera_granted = Some(crate::android_auto::check_permission_granted(
                "android.permission.CAMERA",
            ));
        }
        #[cfg(target_os = "ios")]
        {
            self.state.notif_granted = crate::ios_bridge::refresh_notification_permission();
            self.state.camera_granted = Some(crate::ios_bridge::camera_permission_granted());
        }
    }

    fn maybe_prompt_notifications_once(&mut self) {
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            if self.state.suspended
                || self.state.auth_visible
                || self.state.notif_prompted_session
            {
                return;
            }
            let Some(core) = runtime::get_core() else {
                return;
            };
            let (can_prompt, already_prompted) = {
                let st = core.state.read();
                (
                    st.account.is_some()
                        || st.settings.effective_provider_mode().is_youtube_only(),
                    st.settings.mobile_notif_prompted,
                )
            };
            if !can_prompt || already_prompted {
                return;
            }
            self.refresh_platform_permissions();
            #[cfg(target_os = "android")]
            {
                self.state.notif_prompted_session = true;
                if self.state.notif_granted == Some(false) {
                    core.mutate_settings(|s| s.mobile_notif_prompted = true);
                    let _ = crate::android_auto::request_runtime_permission(
                        "android.permission.POST_NOTIFICATIONS",
                        false,
                    );
                }
            }
            #[cfg(target_os = "ios")]
            if let Some(granted) = self.state.notif_granted {
                self.state.notif_prompted_session = true;
                if !granted {
                    core.mutate_settings(|s| s.mobile_notif_prompted = true);
                    crate::ios_bridge::request_notification_permission(false);
                }
            }
        }
    }

    fn apply_scanned_or_pasted_payload(&mut self, cx: &mut Cx, raw: &str) {
        let Some(core) = runtime::get_core() else {
            return;
        };
        match crate::qr_scan::classify_qr_payload(raw) {
            Some(crate::qr_scan::QrPayload::Sync(cfg)) => {
                if let Err(err) = core.save_cloud_sync_config(cfg) {
                    self.show_toast(cx, &format!("Ошибка сохранения синхронизации: {err}"));
                } else {
                    self.show_toast(cx, "Синхронизация подключена — обновляем данные…");
                    runtime::spawn(async move {
                        core.run_cloud_sync(false).await;
                    });
                    self.sync_ui(cx);
                }
            }
            Some(crate::qr_scan::QrPayload::Jam(target)) => {
                self.dismiss_overlays_for_navigation(cx);
                core.join_jam_room(target);
                self.navigate(cx, NavRoute::Jam);
                self.show_toast(cx, "Подключаемся к комнате Jam…");
            }
            Some(crate::qr_scan::QrPayload::Connect(uri)) => {
                match runtime::connect_join_qr_uri(&core, &mut self.state.connect, uri) {
                    Ok(msg) => {
                        self.show_toast(cx, &msg);
                        self.open_connect_modal(cx, ConnectSheetMode::Devices, Some(&core));
                        self.sync_ui(cx);
                    }
                    Err(err) => {
                        self.show_toast(cx, &err);
                    }
                }
            }
            Some(crate::qr_scan::QrPayload::YtAuth(uri)) => {
                let core_bg = core.clone();
                runtime::spawn(async move {
                    let _ = core_bg.yt_login_with_input(uri).await;
                });
                self.show_toast(cx, "Подключаем аккаунт YouTube Music по QR…");
            }
            None => {
                self.show_toast(
                    cx,
                    "Код не распознан. Откройте QR синхронизации, Connect, YouTube или Jam.",
                );
            }
        }
    }

    fn process_platform_events(&mut self, cx: &mut Cx) {
        let events = crate::qr_scan::drain_platform_events();
        if events.is_empty() {
            return;
        }
        for ev in events {
            match ev {
                crate::qr_scan::PlatformEvent::QrScanned(raw) => {
                    self.apply_scanned_or_pasted_payload(cx, &raw);
                }
                crate::qr_scan::PlatformEvent::PermissionResult {
                    permission,
                    granted,
                } => {
                    if permission.ends_with("POST_NOTIFICATIONS") || permission == "notifications" {
                        self.state.notif_granted = Some(granted);
                        self.show_toast(
                            cx,
                            if granted {
                                "Уведомления разрешены"
                            } else {
                                "Уведомления отключены — можно включить в настройках"
                            },
                        );
                    } else if permission.ends_with("CAMERA") || permission == "camera" {
                        self.state.camera_granted = Some(granted);
                        self.show_toast(
                            cx,
                            if granted {
                                "Камера разрешена"
                            } else {
                                "Нет доступа к камере"
                            },
                        );
                    } else if permission.ends_with("READ_MEDIA_AUDIO")
                        || permission.ends_with("READ_EXTERNAL_STORAGE")
                    {
                        self.show_toast(
                            cx,
                            if granted {
                                "Доступ к аудиофайлам разрешён — можно сканировать Музыку и Загрузки"
                            } else {
                                "Нет доступа к общей памяти — используйте папку local_audio"
                            },
                        );
                    }
                    self.sync_ui(cx);
                }
                crate::qr_scan::PlatformEvent::OpenPlayer => {
                    if !self.state.auth_visible && self.has_current_track() {
                        self.cancel_active_gestures(cx);
                        if self.state.choice_open {
                            screens::overlays::close_choices(
                                &self.ui,
                                cx,
                                &mut self.state,
                                &mut self.sheet_driver,
                            );
                        }
                        if self.state.connect.sheet_open {
                            screens::overlays::close_connect_sheet(
                                &self.ui,
                                cx,
                                &mut self.state,
                                &mut self.sheet_driver,
                            );
                        }
                        if self.state.pending_track.is_some() {
                            screens::overlays::close_track_actions(&self.ui, cx, &mut self.state);
                        }
                        self.state.lyrics_open = false;
                        screens::player::slide_player(
                            &self.ui,
                            cx,
                            &mut self.state,
                            &mut self.player_driver,
                            true,
                        );
                        self.sync_ui(cx);
                    }
                }
                crate::qr_scan::PlatformEvent::OpenLyrics => {
                    if !self.state.auth_visible && self.has_current_track() {
                        self.cancel_active_gestures(cx);
                        if self.state.choice_open {
                            screens::overlays::close_choices(
                                &self.ui,
                                cx,
                                &mut self.state,
                                &mut self.sheet_driver,
                            );
                        }
                        if self.state.connect.sheet_open {
                            screens::overlays::close_connect_sheet(
                                &self.ui,
                                cx,
                                &mut self.state,
                                &mut self.sheet_driver,
                            );
                        }
                        if self.state.pending_track.is_some() {
                            screens::overlays::close_track_actions(&self.ui, cx, &mut self.state);
                        }
                        self.state.lyrics_open = true;
                        screens::player::slide_player(
                            &self.ui,
                            cx,
                            &mut self.state,
                            &mut self.player_driver,
                            true,
                        );
                        if let Some(core) = runtime::get_core() {
                            let tid = core
                                .state
                                .read()
                                .current_track
                                .as_ref()
                                .map(|t| t.id.clone());
                            if let Some(tid) = tid {
                                screens::player::request_lyrics(
                                    &self.ui,
                                    cx,
                                    &mut self.state,
                                    &mut self.player_driver,
                                    &core,
                                    tid,
                                );
                            }
                        }
                        self.sync_ui(cx);
                    }
                }
            }
        }
    }

    fn finish_auth(&mut self, cx: &mut Cx, message: &str) {
        self.auth_flow = None;
        self.state.auth_busy = false;
        self.state.auth_code = None;
        self.state.auth_copied = false;
        self.state.confirm_url = None;
        self.state.auth_error = message.to_owned();
        screens::overlays::sync_auth_overlay(&self.ui, cx, &self.state);
        self.ui.redraw(cx);
    }

    fn open_login(&mut self, cx: &mut Cx, url: &str) {
        #[cfg(target_os = "android")]
        {
            use crate::android_auto::{open_activity, Destination};
            if open_activity(Destination::Login(url)).is_err() {
                self.state.auth_error =
                    "Не удалось открыть браузер. Проверьте браузер по умолчанию.".into();
                screens::overlays::sync_auth_overlay(&self.ui, cx, &self.state);
                self.ui.redraw(cx);
            }
        }
        #[cfg(target_os = "ios")]
        {
            if !crate::ios_bridge::open_url(url) {
                self.state.auth_error = "Не удалось открыть Safari для входа в Яндекс ID.".into();
                screens::overlays::sync_auth_overlay(&self.ui, cx, &self.state);
                self.ui.redraw(cx);
            }
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        cx.open_url(url, OpenUrlInPlace::No);
    }

    fn poll_login(&mut self, cx: &mut Cx) {
        match self.auth_flow.as_mut().and_then(|login| login.next()) {
            Some(crate::login::Update::Confirm { url, code }) => {
                cx.copy_to_clipboard(&code);
                self.state.auth_busy = true;
                self.state.auth_code = Some(code);
                self.state.auth_copied = true;
                self.state.confirm_url = Some(url.clone());
                self.state.auth_error.clear();
                screens::overlays::sync_auth_overlay(&self.ui, cx, &self.state);
                self.show_toast(cx, "Код скопирован в буфер обмена");
                self.open_login(cx, &url);
            }
            Some(crate::login::Update::Failed(message)) => self.finish_auth(cx, message),
            None => {}
        }
    }

    fn drain_background_signals(&mut self) {
        if let Some(rx) = &self.search_rx {
            let result = rx.try_recv();
            if !matches!(result, Err(mpsc::TryRecvError::Empty)) {
                self.search_rx = None;
                match result {
                    Ok((req_id, query, response)) => {
                        let active = self.state.search_query.trim();
                        let fresh = req_id == self.state.search_request_id
                            && !active.is_empty()
                            && query.trim().eq_ignore_ascii_case(active);
                        if fresh {
                            self.state.search_resp = response.clone();
                            let mut snap = render_snapshot().write();
                            snap.search_in_progress = false;
                            snap.search_failed = response.is_none();
                            snap.search_has_response = response.is_some();
                            self.bg_sync_dirty = true;
                        }
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        let mut snap = render_snapshot().write();
                        if snap.search_in_progress {
                            snap.search_in_progress = false;
                            snap.search_failed = snap.search_entries.is_empty();
                            self.bg_sync_dirty = true;
                        }
                    }
                    Err(mpsc::TryRecvError::Empty) => {}
                }
            }
        }
        match self.wave_rx.as_ref().map(|rx| rx.try_recv()) {
            Some(Ok(result)) => {
                self.wave_rx = None;
                self.state.wave_preview = result;
                self.state.playback_stamp = None;
                self.bg_sync_dirty = true;
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.wave_rx = None;
            }
            Some(Err(mpsc::TryRecvError::Empty)) | None => {}
        }
        match self.storage_rx.as_ref().map(|r| r.try_recv()) {
            Some(Ok(report)) => {
                self.storage_rx = None;
                self.state.storage_sizes = Some(report.sizes);
                if report.cleared {
                    let _ = render_snapshot().write().clear_cover_paths();
                    self.state.recent_cover_paths.clear();
                } else if report.trimmed {
                    let (keep_urls, _) = self.active_trim_sets();
                    let _ = render_snapshot().write().prune_cover_paths(&keep_urls);
                }
                self.bg_sync_dirty = true;
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.storage_rx = None;
            }
            Some(Err(mpsc::TryRecvError::Empty)) | None => {}
        }
        match self.player_driver.lyrics_rx.as_ref().map(|r| r.try_recv()) {
            Some(Ok(result)) => {
                self.player_driver.lyrics_rx = None;
                let failed = result.is_none();
                let mut snap = render_snapshot().write();
                snap.lyrics_loading = false;
                snap.lyrics_failed = failed;
                let mut filtered =
                    result.filter(|l| Some(&l.track_id) == snap.lyrics_track_id.as_ref());
                if let Some(lyrics) = filtered.as_mut().filter(|l| l.synced) {
                    lyrics
                        .lines
                        .sort_by(|a, b| a.time_secs.total_cmp(&b.time_secs));
                }
                snap.lyrics = filtered.map(Arc::new);
                self.bg_sync_dirty = true;
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.player_driver.lyrics_rx = None;
            }
            Some(Err(mpsc::TryRecvError::Empty)) | None => {}
        }

        let notifs = runtime::drain_notifications();
        if notifs.is_empty() {
            return;
        }
        self.bg_sync_dirty = true;
        for n in notifs {
            match n {
                CoreNotification::AuthReady(_) => {
                    self.state.local_access = false;
                    self.auth_flow = None;
                    self.state.auth_busy = false;
                    self.state.auth_code = None;
                    self.state.auth_copied = false;
                    self.state.auth_error.clear();
                    self.state.auth_pick_style = false;
                    self.state.confirm_url = None;
                    self.state.auth_visible = false;
                    if let Some(core) = runtime::get_core()
                        && !core.state.read().settings.mobile_onboarding_done
                    {
                        core.mutate_settings(|s| s.mobile_onboarding_done = true);
                    }
                }
                CoreNotification::AuthRequired(err) => {
                    if self.state.provider_mode.is_youtube_only()
                        || runtime::get_core().is_some_and(|c| c.is_youtube_only())
                    {
                        continue;
                    }
                    let has_saved = load_saved_auth().is_some();
                    let first_run = !has_saved
                        && runtime::get_core()
                            .is_some_and(|c| !c.state.read().settings.mobile_onboarding_done);
                    if first_run && let Some(core) = runtime::get_core() {
                        let needs_default_monolith = {
                            let s = &core.state.read().settings;
                            s.mobile_interface == crate::state::MobileInterface::Classic
                                && s.mobile_alternate_theme.is_none()
                        };
                        if needs_default_monolith {
                            core.mutate_settings(apply_first_run_monolith_defaults);
                        }
                    }
                    self.state.local_access = err.is_some()
                        && has_saved
                        && runtime::get_core()
                            .is_some_and(|c| !c.state.read().offline_tracks.is_empty());
                    self.auth_flow = None;
                    self.state.auth_busy = false;
                    self.state.auth_code = None;
                    self.state.auth_copied = false;
                    self.state.confirm_url = None;
                    self.state.auth_error = err.unwrap_or_default();
                    self.state.auth_pick_style = first_run;
                    self.state.auth_visible = true;
                    self.state.auth_dismissible = self.state.local_access;
                    self.state.choice_open = false;
                    self.state.sheet_motion = None;
                    self.state.yt_input_modal = None;
                    self.state.connect.sheet_open = false;
                    self.state.connect.sheet_motion = None;
                    self.state.pending_track = None;
                    self.state.confirm_download_removal = false;
                    self.state.now_playing_open = false;
                    self.state.reset_active_gestures();
                    self.state.cancel_pending_detail_request();
                    render_snapshot().write().choice_entries = Arc::new(Vec::new());
                }
                CoreNotification::LastWaveUpdated(last) => self.state.studio.last_wave = last,
                CoreNotification::RotorCatalogLoaded {
                    stations,
                    last_wave,
                    ..
                } => {
                    self.state.studio.last_wave = last_wave;
                    self.state.studio.stations = stations;
                    self.state.studio.loading = false;
                    self.state.studio.page = 0;
                }
                CoreNotification::AiPlaylistGenerated(result) => {
                    self.state.studio.busy = false;
                    self.state.studio.status = format!(
                        "{} · {}. {}",
                        result.title,
                        crate::state::plural_ru(
                            result.tracks.len(),
                            "трек",
                            "трека",
                            "треков"
                        ),
                        result.summary
                    );
                    self.state.studio.result = Some((
                        result.title,
                        result.tracks.into_iter().map(|t| t.track).collect(),
                    ));
                }
                CoreNotification::AiPlaylistFailed(error) => {
                    self.state.studio.busy = false;
                    self.state.studio.status = error;
                }
                CoreNotification::AiPlaylistSaved {
                    title, track_count, ..
                } => {
                    self.state.studio.saving = false;
                    self.state.studio.status = format!("Сохранено в «{title}» · {track_count}");
                }
                CoreNotification::AiPlaylistSaveFailed(error) => {
                    self.state.studio.saving = false;
                    self.state.studio.status = error;
                }
                CoreNotification::MultivibeRoomCreated(room) => {
                    self.state.studio.room = runtime::get_core()
                        .and_then(|c| {
                            c.state
                                .read()
                                .multivibe_rooms
                                .iter()
                                .position(|r| r.id == room.id)
                        })
                        .unwrap_or(0);
                }
                CoreNotification::HolidayTreeArtistsLoaded(artists) => {
                    self.state.tree_loading = false;
                    if self.state.route == NavRoute::Tree && self.state.tree_artists != artists {
                        self.state.tree_artists = artists;
                    }
                }
                CoreNotification::ListeningStatsLoaded(report) => {
                    self.state.stats_busy = false;
                    let days = self.state.stats_days;
                    let same = self
                        .state
                        .stats_cache
                        .as_ref()
                        .is_some_and(|(d, r)| *d == days && *r == report);
                    if !same {
                        self.state.stats_cache = Some((days, report));
                        self.state.stats_rendered = false;
                    }
                }
                CoreNotification::LandingLoaded(landing) => {
                    self.state.landing = Some(landing);
                    self.state.landing_failed = false;
                    self.state.landing_fetched_at = Some(std::time::Instant::now());
                }
                CoreNotification::LandingLoadFailed(_) => {
                    self.state.landing_failed = true;
                }
                CoreNotification::LibraryUpdated => {
                    // Handled on Resume via `bg_sync_dirty` -> `rebuild_lists(&st)`.
                }
                CoreNotification::SearchPageLoaded {
                    query,
                    kind,
                    page,
                    response,
                } => {
                    self.apply_search_page_loaded(&query, &kind, page, response);
                }
                CoreNotification::SearchPageFailed(_) => {
                    self.state.search_loading_more = false;
                }
                CoreNotification::ArtistLoaded(info) => {
                    let primary = PendingDetailLoad::Artist(info.artist.id.clone());
                    let alt = info.source_id.clone().map(PendingDetailLoad::Artist);
                    self.clear_loading_toast_state_for(&primary);
                    if let Some(ref alt_target) = alt {
                        self.clear_loading_toast_state_for(alt_target);
                    }
                    if self
                        .state
                        .take_matching_detail_request(&primary, alt.as_ref())
                    {
                        self.apply_artist_loaded(info, true);
                        self.pending_bg_detail_scroll = Some(true);
                    }
                }
                CoreNotification::ArtistAlbumsPageLoaded {
                    artist_id,
                    sort_by,
                    page,
                    pager,
                    albums,
                } => {
                    self.apply_artist_albums_page(&artist_id, &sort_by, page, pager, albums);
                }
                CoreNotification::ArtistAlbumsPageFailed { .. } => {
                    self.state.artist_albums_loading = false;
                }
                CoreNotification::AlbumLoaded(album) => {
                    let target = PendingDetailLoad::Album(album.id.clone());
                    self.clear_loading_toast_state_for(&target);
                    if self.state.take_matching_detail_request(&target, None) {
                        if self.apply_album_loaded(album, true) {
                            self.pending_bg_detail_scroll = Some(false);
                        } else {
                            self.pending_bg_toasts
                                .push("В альбоме нет доступных треков".to_owned());
                        }
                    }
                }
                CoreNotification::PlaylistLoaded(pl) => {
                    let target = PendingDetailLoad::Playlist {
                        owner_uid: pl.owner_uid(),
                        kind: pl.kind,
                    };
                    self.clear_loading_toast_state_for(&target);
                    if self.state.take_matching_detail_request(&target, None) {
                        if self.apply_playlist_loaded(pl, true) {
                            self.pending_bg_detail_scroll = Some(false);
                        } else {
                            self.pending_bg_toasts
                                .push("В плейлисте нет доступных треков".to_owned());
                        }
                    }
                }
                CoreNotification::ArtistLoadFailed { artist_id, error } => {
                    let target = PendingDetailLoad::Artist(artist_id);
                    self.clear_loading_toast_state_for(&target);
                    if self.state.take_matching_detail_failure(&target) {
                        let msg = if error.trim().is_empty() {
                            "Не удалось открыть артиста".to_owned()
                        } else {
                            format!("Не удалось открыть артиста: {error}")
                        };
                        self.pending_bg_toasts.push(msg);
                    }
                }
                CoreNotification::AlbumLoadFailed { album_id, error } => {
                    let target = PendingDetailLoad::Album(album_id);
                    self.clear_loading_toast_state_for(&target);
                    if self.state.take_matching_detail_failure(&target) {
                        let msg = if error.trim().is_empty() {
                            "Не удалось открыть альбом".to_owned()
                        } else {
                            format!("Не удалось открыть альбом: {error}")
                        };
                        self.pending_bg_toasts.push(msg);
                    }
                }
                CoreNotification::PlaylistLoadFailed {
                    owner_uid,
                    kind,
                    error,
                } => {
                    let target = PendingDetailLoad::Playlist { owner_uid, kind };
                    self.clear_loading_toast_state_for(&target);
                    if self.state.take_matching_detail_failure(&target) {
                        let msg = if error.trim().is_empty() {
                            "Не удалось открыть плейлист".to_owned()
                        } else {
                            format!("Не удалось открыть плейлист: {error}")
                        };
                        self.pending_bg_toasts.push(msg);
                    }
                }
                CoreNotification::CoverReady { url, path } => {
                    let mut snap = render_snapshot().write();
                    snap.cover_requests.remove(&url);
                    let _ = snap.insert_cover_path(url, path);
                }
                CoreNotification::ConnectUpdated(connect_snap) => {
                    self.state.connect.apply_core_snapshot(connect_snap);
                }
                CoreNotification::YtStatusUpdated { status, text } => {
                    self.state.yt_transport_status = status;
                    self.state.yt_status_text = text.clone();
                    render_snapshot().write().yt_status_text = text;
                }
                CoreNotification::ProviderModeChanged(mode) => {
                    let prev = self.state.provider_mode;
                    self.apply_provider_mode_reset(prev, mode);
                }
                CoreNotification::UnifiedSearchLoaded(unified) => {
                    if self.state.accept_search_response(&unified.query) {
                        self.apply_unified_search_loaded(unified);
                        let mut snap = render_snapshot().write();
                        snap.search_in_progress = false;
                        snap.search_failed = false;
                        snap.search_has_response = true;
                    }
                }
                CoreNotification::SearchLoaded(resp) => {
                    if self.state.accept_search_response(&resp.text) {
                        self.apply_search_loaded(resp);
                        let mut snap = render_snapshot().write();
                        snap.search_in_progress = false;
                        snap.search_failed = false;
                        snap.search_has_response = true;
                    }
                }
                CoreNotification::LyricsLoaded(mut lyr) => {
                    let mut snap = render_snapshot().write();
                    if snap.lyrics_track_id.as_deref() == Some(lyr.track_id.as_str())
                        && snap.lyrics.is_none()
                    {
                        if lyr.synced {
                            lyr.lines.sort_by(|a, b| a.time_secs.total_cmp(&b.time_secs));
                        }
                        snap.lyrics = Some(Arc::new(lyr));
                        snap.lyrics_loading = false;
                        snap.lyrics_failed = false;
                    }
                }
                CoreNotification::SearchFailed {
                    query,
                    request_id,
                    ..
                } => {
                    if self.state.accept_search_failure(request_id, Some(&query)) {
                        let mut snap = render_snapshot().write();
                        snap.search_in_progress = false;
                        snap.search_failed = snap.search_entries.is_empty();
                        if self.state.search_filter < self.state.yt_search_tabs_fetched.len() {
                            self.state.yt_search_tabs_fetched[self.state.search_filter] = false;
                        }
                    }
                }
                CoreNotification::YtVersionsLoaded { track_id, versions }
                    if self
                        .state
                        .yt_versions_sheet
                        .track
                        .as_ref()
                        .is_some_and(|t| t.id == track_id) =>
                {
                    self.state.yt_versions_sheet.loading = false;
                    self.state.yt_versions_sheet.error = None;
                    self.state.yt_versions_sheet.versions = versions;
                    self.pending_bg_yt_versions = true;
                }
                CoreNotification::YtVersionsFailed { track_id, error }
                    if self
                        .state
                        .yt_versions_sheet
                        .track
                        .as_ref()
                        .is_some_and(|t| t.id == track_id) =>
                {
                    self.state.yt_versions_sheet.loading = false;
                    self.state.yt_versions_sheet.error = Some(error.clone());
                    self.pending_bg_toasts.push(format!("Версии YouTube: {error}"));
                }
                _ => {}
            }
        }
    }

    fn process_notifications(&mut self, cx: &mut Cx) {
        if let Some(rx) = &self.search_rx {
            let result = rx.try_recv();
            if !matches!(result, Err(mpsc::TryRecvError::Empty)) {
                self.search_rx = None;
                match result {
                    Ok((req_id, query, response)) => {
                        let active = self.state.search_query.trim();
                        let fresh = req_id == self.state.search_request_id
                            && !active.is_empty()
                            && query.trim().eq_ignore_ascii_case(active);
                        if fresh {
                            self.state.search_resp = response.clone();
                            {
                                let mut snap = render_snapshot().write();
                                snap.search_in_progress = false;
                                snap.search_failed = response.is_none();
                                snap.search_has_response = response.is_some();
                            }
                            if let Some(core) = runtime::get_core() {
                                let st = core.state.read();
                                self.state.rebuild_lists(&st);
                            }
                            self.ui.redraw(cx);
                        }
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        let should_fail = {
                            let mut snap = render_snapshot().write();
                            if snap.search_in_progress {
                                snap.search_in_progress = false;
                                snap.search_failed = snap.search_entries.is_empty();
                                true
                            } else {
                                false
                            }
                        };
                        if should_fail {
                            self.show_toast(cx, "Ошибка поиска: задача прервана");
                            self.ui.redraw(cx);
                        }
                    }
                    Err(mpsc::TryRecvError::Empty) => {}
                }
            }
        }
        match self.wave_rx.as_ref().map(|rx| rx.try_recv()) {
            Some(Ok(result)) => {
                self.wave_rx = None;
                self.state.wave_preview = result;
                self.state.playback_stamp = None;
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.wave_rx = None;
            }
            Some(Err(mpsc::TryRecvError::Empty)) | None => {}
        }

        let notifs = runtime::drain_notifications();
        if notifs.is_empty() {
            return;
        }
        let mut need_rebuild = false;
        let mut sync = false;
        let mut any_cover_ready = false;
        for n in notifs {
            if !matches!(
                &n,
                CoreNotification::CoverReady { .. }
                    | CoreNotification::HolidayTreeArtistsLoaded(_)
                    | CoreNotification::ListeningStatsLoaded(_)
                    | CoreNotification::ArtistLoaded(_)
                    | CoreNotification::AlbumLoaded(_)
                    | CoreNotification::PlaylistLoaded(_)
            ) {
                sync = true;
            }
            match n {
                CoreNotification::AuthReady(_) => {
                    self.state.local_access = false;
                    self.state.auth_pick_style = false;
                    if let Some(core) = runtime::get_core()
                        && !core.state.read().settings.mobile_onboarding_done
                    {
                        core.mutate_settings(|s| s.mobile_onboarding_done = true);
                    }
                    self.refresh_storage(false);
                    self.finish_auth(cx, "");
                    self.show_auth_modal(cx, false, false);
                    self.maybe_prompt_notifications_once();
                    need_rebuild = true;
                }
                CoreNotification::AuthRequired(err) => {
                    if self.state.provider_mode.is_youtube_only()
                        || runtime::get_core().is_some_and(|c| c.is_youtube_only())
                    {
                        continue;
                    }
                    let has_saved = load_saved_auth().is_some();
                    let first_run = !has_saved
                        && runtime::get_core()
                            .is_some_and(|c| !c.state.read().settings.mobile_onboarding_done);
                    if first_run && let Some(core) = runtime::get_core() {
                        let needs_default_monolith = {
                            let s = &core.state.read().settings;
                            s.mobile_interface == crate::state::MobileInterface::Classic
                                && s.mobile_alternate_theme.is_none()
                        };
                        if needs_default_monolith {
                            core.mutate_settings(apply_first_run_monolith_defaults);
                        }
                    }
                    self.state.local_access = err.is_some()
                        && has_saved
                        && runtime::get_core()
                            .is_some_and(|c| !c.state.read().offline_tracks.is_empty());
                    self.state.auth_pick_style = first_run;
                    self.finish_auth(cx, err.as_deref().unwrap_or(""));
                    let dismissible = self.state.local_access;
                    self.show_auth_modal(cx, true, dismissible);
                }
                CoreNotification::LastWaveUpdated(last) => self.state.studio.last_wave = last,
                CoreNotification::RotorCatalogLoaded {
                    stations,
                    last_wave,
                    ..
                } => {
                    self.state.studio.last_wave = last_wave;
                    self.state.studio.stations = stations;
                    self.state.studio.loading = false;
                    self.state.studio.page = 0;
                }
                CoreNotification::AiPlaylistGenerated(result) => {
                    self.state.studio.busy = false;
                    self.state.studio.status = format!(
                        "{} · {}. {}",
                        result.title,
                        crate::state::plural_ru(
                            result.tracks.len(),
                            "трек",
                            "трека",
                            "треков"
                        ),
                        result.summary
                    );
                    self.state.studio.result = Some((
                        result.title,
                        result.tracks.into_iter().map(|t| t.track).collect(),
                    ));
                    self.show_toast(cx, "AI-плейлист готов");
                }
                CoreNotification::AiPlaylistFailed(error) => {
                    self.state.studio.busy = false;
                    self.state.studio.status = error;
                }
                CoreNotification::AiPlaylistSaved {
                    title, track_count, ..
                } => {
                    self.state.studio.saving = false;
                    self.state.studio.status = format!("Сохранено в «{title}» · {track_count}");
                }
                CoreNotification::AiPlaylistSaveFailed(error) => {
                    self.state.studio.saving = false;
                    self.state.studio.status = error;
                }
                CoreNotification::MultivibeRoomCreated(room) => {
                    self.state.studio.room = runtime::get_core()
                        .and_then(|c| {
                            c.state
                                .read()
                                .multivibe_rooms
                                .iter()
                                .position(|r| r.id == room.id)
                        })
                        .unwrap_or(0);
                }
                CoreNotification::HolidayTreeArtistsLoaded(artists) => {
                    let was_loading = std::mem::take(&mut self.state.tree_loading);
                    let changed = self.state.tree_artists != artists;
                    if changed {
                        self.state.tree_artists = artists;
                    }
                    if self.state.route == NavRoute::Tree && (changed || was_loading) {
                        screens::tree::render(&self.ui, cx, &self.state, false);
                        if let Some(core) = runtime::get_core() {
                            screens::tree::sync(&self.ui, cx, &self.state, &core);
                        }
                        self.ui.view(cx, ids!(page_tree)).redraw(cx);
                    }
                }
                CoreNotification::ListeningStatsLoaded(report) => {
                    self.state.stats_busy = false;
                    let days = self.state.stats_days;
                    let unchanged = self.state.stats_rendered
                        && self.state.stats_cache.as_ref().is_some_and(
                            |(cached_days, cached_report)| {
                                *cached_days == days && *cached_report == report
                            },
                        );
                    if !unchanged {
                        self.state.stats_cache = Some((days, report.clone()));
                        screens::stats::render_report(&self.ui, cx, &report);
                        self.state.stats_rendered = true;
                        if self.state.route == NavRoute::Stats {
                            self.ui.view(cx, ids!(page_stats)).redraw(cx);
                        }
                    }
                }
                CoreNotification::JamUpdated(_)
                | CoreNotification::LibraryUpdated
                | CoreNotification::CloudSyncUpdated(_) => {
                    need_rebuild = true;
                }
                CoreNotification::LandingLoaded(landing) => {
                    self.state.landing = Some(landing);
                    self.state.landing_failed = false;
                    self.state.landing_fetched_at = Some(std::time::Instant::now());
                    need_rebuild = true;
                }
                CoreNotification::LandingLoadFailed(_) => {
                    self.state.landing_failed = true;
                }
                CoreNotification::SearchPageLoaded {
                    query,
                    kind,
                    page,
                    response,
                } => {
                    self.apply_search_page_loaded(&query, &kind, page, response);
                    need_rebuild = true;
                }
                CoreNotification::SearchPageFailed(_) => {
                    self.state.search_loading_more = false;
                    need_rebuild = true;
                }
                CoreNotification::ArtistLoaded(info) => {
                    let primary = PendingDetailLoad::Artist(info.artist.id.clone());
                    let alt = info.source_id.clone().map(PendingDetailLoad::Artist);
                    self.clear_loading_toast_for(cx, &primary);
                    if let Some(ref alt_target) = alt {
                        self.clear_loading_toast_for(cx, alt_target);
                    }
                    if self
                        .state
                        .take_matching_detail_request(&primary, alt.as_ref())
                    {
                        self.apply_artist_loaded(info, false);
                        screens::library::discard_folder_input(&self.ui, cx);
                        screens::library::reset_detail_scroll(&self.ui, cx, true);
                        self.navigate(cx, NavRoute::Library);
                    }
                }
                CoreNotification::ArtistAlbumsPageLoaded {
                    artist_id,
                    sort_by,
                    page,
                    pager,
                    albums,
                } => {
                    self.apply_artist_albums_page(&artist_id, &sort_by, page, pager, albums);
                    need_rebuild = true;
                }
                CoreNotification::ArtistAlbumsPageFailed { .. } => {
                    self.state.artist_albums_loading = false;
                    need_rebuild = true;
                }
                CoreNotification::AlbumLoaded(album) => {
                    let target = PendingDetailLoad::Album(album.id.clone());
                    self.clear_loading_toast_for(cx, &target);
                    if self.state.take_matching_detail_request(&target, None) {
                        if self.apply_album_loaded(album, false) {
                            screens::library::discard_folder_input(&self.ui, cx);
                            screens::library::reset_detail_scroll(&self.ui, cx, false);
                            self.navigate(cx, NavRoute::Library);
                        } else {
                            self.show_toast(cx, "В альбоме нет доступных треков");
                        }
                    }
                }
                CoreNotification::PlaylistLoaded(pl) => {
                    let target = PendingDetailLoad::Playlist {
                        owner_uid: pl.owner_uid(),
                        kind: pl.kind,
                    };
                    self.clear_loading_toast_for(cx, &target);
                    if self.state.take_matching_detail_request(&target, None) {
                        if self.apply_playlist_loaded(pl, false) {
                            screens::library::discard_folder_input(&self.ui, cx);
                            screens::library::reset_detail_scroll(&self.ui, cx, false);
                            self.navigate(cx, NavRoute::Library);
                        } else {
                            self.show_toast(cx, "В плейлисте нет доступных треков");
                        }
                    }
                }
                CoreNotification::ArtistLoadFailed { artist_id, error } => {
                    let target = PendingDetailLoad::Artist(artist_id);
                    self.clear_loading_toast_for(cx, &target);
                    if self.state.take_matching_detail_failure(&target) {
                        let msg = if error.trim().is_empty() {
                            "Не удалось открыть артиста".to_owned()
                        } else {
                            format!("Не удалось открыть артиста: {error}")
                        };
                        self.show_toast(cx, &msg);
                    }
                }
                CoreNotification::AlbumLoadFailed { album_id, error } => {
                    let target = PendingDetailLoad::Album(album_id);
                    self.clear_loading_toast_for(cx, &target);
                    if self.state.take_matching_detail_failure(&target) {
                        let msg = if error.trim().is_empty() {
                            "Не удалось открыть альбом".to_owned()
                        } else {
                            format!("Не удалось открыть альбом: {error}")
                        };
                        self.show_toast(cx, &msg);
                    }
                }
                CoreNotification::PlaylistLoadFailed {
                    owner_uid,
                    kind,
                    error,
                } => {
                    let target = PendingDetailLoad::Playlist { owner_uid, kind };
                    self.clear_loading_toast_for(cx, &target);
                    if self.state.take_matching_detail_failure(&target) {
                        let msg = if error.trim().is_empty() {
                            "Не удалось открыть плейлист".to_owned()
                        } else {
                            format!("Не удалось открыть плейлист: {error}")
                        };
                        self.show_toast(cx, &msg);
                    }
                }
                CoreNotification::CoverReady { url, path } => {
                    if self.state.metrics.enabled {
                        self.state.metrics.covers += 1;
                    }
                    self.state.covers_since_trim += 1;
                    if self.state.covers_since_trim >= 64 && self.storage_rx.is_none() {
                        self.refresh_storage(false);
                    }
                    if let Some(core) = runtime::get_core() {
                        let st = core.state.read();
                        sync |= st.current_track.as_ref().is_some_and(|track| {
                            [200, 400]
                                .iter()
                                .any(|&size| track.cover_url(size).as_ref() == Some(&url))
                        });
                        sync |= st
                            .account
                            .as_ref()
                            .and_then(|acc| acc.avatar_url())
                            .is_some_and(|av| av == url);
                    }
                    sync |= self.detail_header_matches_cover(&url);
                    let evicted = {
                        let mut snap = render_snapshot().write();
                        snap.cover_requests.remove(&url);
                        snap.insert_cover_path(url.clone(), path.clone())
                    };
                    if !evicted.is_empty() {
                        let (_, keep_paths) = self.active_trim_sets();
                        for old in evicted {
                            if !keep_paths.contains(&old) {
                                evict_image_from_cache(cx, &old);
                            }
                        }
                    }
                    if self.state.route == NavRoute::Tree {
                        screens::tree::cover_ready(&self.ui, cx, &self.state, &url);
                    }
                    self.state.note_recent_cover_path(path);
                    any_cover_ready = true;
                }
                CoreNotification::Toast(msg) => {
                    self.show_toast(cx, &msg);
                }
                CoreNotification::DownloadProgress { done, error, .. } => {
                    if let Some(e) = error {
                        self.show_toast(cx, &format!("Ошибка скачивания: {e}"));
                    } else if done {
                        self.show_toast(cx, "Трек сохранён в офлайн");
                        need_rebuild = true;
                    }
                }
                CoreNotification::ConnectUpdated(connect_snap) => {
                    self.state.connect.apply_core_snapshot(connect_snap);
                }
                CoreNotification::YtStatusUpdated { status, text } => {
                    self.state.yt_transport_status = status;
                    self.state.yt_status_text = text.clone();
                    render_snapshot().write().yt_status_text = text;
                }
                CoreNotification::ProviderModeChanged(mode) => {
                    let prev = self.state.provider_mode;
                    self.apply_provider_mode_reset_ui(cx, prev, mode);
                    if mode.is_youtube_only() {
                        if let Some(core) = runtime::get_core()
                            && !core.state.read().settings.mobile_onboarding_done
                        {
                            core.mutate_settings(|s| s.mobile_onboarding_done = true);
                        }
                        self.finish_auth(cx, "");
                        self.show_auth_modal(cx, false, true);
                        self.maybe_prompt_notifications_once();
                    }
                    need_rebuild = true;
                }
                CoreNotification::UnifiedSearchLoaded(unified) => {
                    if self.state.accept_search_response(&unified.query) {
                        self.apply_unified_search_loaded(unified);
                        {
                            let mut snap = render_snapshot().write();
                            snap.search_in_progress = false;
                            snap.search_failed = false;
                            snap.search_has_response = true;
                        }
                        need_rebuild = true;
                    }
                }
                CoreNotification::SearchLoaded(resp) => {
                    if self.state.accept_search_response(&resp.text) {
                        self.apply_search_loaded(resp);
                        {
                            let mut snap = render_snapshot().write();
                            snap.search_in_progress = false;
                            snap.search_failed = false;
                            snap.search_has_response = true;
                        }
                        need_rebuild = true;
                    }
                }
                CoreNotification::LyricsLoaded(mut lyr) => {
                    let matched = {
                        let mut snap = render_snapshot().write();
                        if snap.lyrics_track_id.as_deref() == Some(lyr.track_id.as_str())
                            && snap.lyrics.is_none()
                        {
                            if lyr.synced {
                                lyr.lines.sort_by(|a, b| a.time_secs.total_cmp(&b.time_secs));
                            }
                            snap.lyrics = Some(Arc::new(lyr));
                            snap.lyrics_loading = false;
                            snap.lyrics_failed = false;
                            true
                        } else {
                            false
                        }
                    };
                    if matched {
                        self.ui.view(cx, ids!(lyrics_retry)).set_visible(cx, false);
                        self.ui.widget(cx, ids!(np_lyrics_stage)).redraw(cx);
                    }
                }
                CoreNotification::SearchFailed {
                    query,
                    request_id,
                    error: err,
                } => {
                    if self.state.accept_search_failure(request_id, Some(&query)) {
                        {
                            let mut snap = render_snapshot().write();
                            snap.search_in_progress = false;
                            snap.search_failed = snap.search_entries.is_empty();
                        }
                        if self.state.search_filter < self.state.yt_search_tabs_fetched.len() {
                            self.state.yt_search_tabs_fetched[self.state.search_filter] = false;
                        }
                        self.show_toast(cx, &format!("Ошибка поиска: {err}"));
                    }
                }
                CoreNotification::YtVersionsLoaded { track_id, versions }
                    if self
                        .state
                        .yt_versions_sheet
                        .track
                        .as_ref()
                        .is_some_and(|t| t.id == track_id) =>
                {
                    self.state.yt_versions_sheet.loading = false;
                    self.state.yt_versions_sheet.error = None;
                    self.state.yt_versions_sheet.versions = versions.clone();
                    if !self.state.auth_visible {
                        if versions.is_empty() {
                            self.show_toast(cx, "На YouTube Music версии не найдены");
                        } else if let Some(ref tr) = self.state.yt_versions_sheet.track.clone() {
                            let (title, hint, options) =
                                screens::overlays::build_yt_versions_choices(tr, &versions);
                            self.open_choices_modal(cx, &title, &hint, options);
                        }
                    }
                }
                CoreNotification::YtVersionsFailed { track_id, error }
                    if self
                        .state
                        .yt_versions_sheet
                        .track
                        .as_ref()
                        .is_some_and(|t| t.id == track_id) =>
                {
                    self.state.yt_versions_sheet.loading = false;
                    self.state.yt_versions_sheet.error = Some(error.clone());
                    if !self.state.auth_visible {
                        self.show_toast(cx, &format!("Версии YouTube: {error}"));
                    }
                }
                CoreNotification::HybridPlaylistImported(_pl) => {
                    need_rebuild = true;
                }
                CoreNotification::HybridPlaylistImportFailed(_err) => {}
                _ => {}
            }
        }
        if any_cover_ready {
            self.enforce_image_cache_budget(cx);
            screens::player::preview_cover(
                &self.ui,
                cx,
                &self.state,
                &mut self.player_driver,
            );
        }
        if need_rebuild && let Some(core) = runtime::get_core() {
            let st = core.state.read();
            self.state.rebuild_lists(&st);
        }
        if sync {
            self.sync_ui(cx);
        } else if self.state.route == NavRoute::Studio {
            screens::studio::sync(&self.ui, cx, &self.state, runtime::get_core().as_deref());
            if any_cover_ready {
                self.ui.redraw(cx);
            }
        } else if any_cover_ready {
            self.ui.redraw(cx);
        }
    }

    fn tick_playback(&mut self, cx: &mut Cx) {
        #[cfg(target_os = "android")]
        if self.state.route == NavRoute::Settings {
            let responding = crate::android_auto::service_responding();
            if self.state.service_status != Some(responding) {
                self.state.service_status = Some(responding);
                screens::settings::sync(
                    &self.ui,
                    cx,
                    &self.state,
                    runtime::get_core().as_deref(),
                );
            }
        }
        let Some(core) = runtime::get_core() else {
            return;
        };
        self.enforce_image_cache_budget(cx);
        screens::player::check_carousel(
            &self.ui,
            cx,
            &mut self.state,
            &mut self.player_driver,
            Some(&core),
        );

        let stamp = {
            let st = core.state.read();
            PlaybackStamp {
                queue_revision: st.queue_revision,
                queue_index: st.queue_index,
                current_track_id: st.current_track.as_ref().map(|t| t.id.clone()),
                is_playing: st.is_playing,
                is_buffering: st.is_buffering,
                dj_mixing: st.dj_mixing,
                liked_ids_len: st.liked_ids.len(),
                playlists_len: st.playlists.len(),
                liked_albums_len: st.liked_albums.len(),
                liked_artists_len: st.liked_artists.len(),
                offline_tracks_len: st.offline_tracks.len(),
                history_tracks_len: st.history_tracks.len(),
                liked_tracks_len: st.liked_tracks.len(),
                current_cover_path: st.current_cover_path.clone(),
                current_track_uncensor_badge: st.current_track_uncensor_badge.clone(),
                uncensor_overrides_len: st.settings.modules.manual_uncensor_override_count(),
                prefer_original_tracks: st.settings.modules.prefer_original_tracks,
                uncensor_manifest_count: st.uncensor_manifest_count,
                current_playback_origin: st.current_playback_origin,
                provider_mode: st.settings.effective_provider_mode(),
                yt_enabled: st.settings.yt_music.enabled,
                yt_use_lan_gateway: st.settings.yt_music.use_lan_gateway,
                yt_auto_fallback: st.settings.yt_music.auto_fallback,
                yt_auto_uncensor: st.settings.yt_music.auto_uncensor,
                yt_unified_search: st.settings.yt_music.unified_search,
                yt_wave_mix_percent: st.settings.yt_music.super_wave_yt_percent,
            }
        };
        if self.state.playback_stamp.as_ref() != Some(&stamp) {
            let catalog_changed = self
                .state
                .playback_stamp
                .as_ref()
                .is_some_and(|old| {
                    old.catalog_counts() != stamp.catalog_counts()
                        || old.current_track_uncensor_badge != stamp.current_track_uncensor_badge
                        || old.uncensor_overrides_len != stamp.uncensor_overrides_len
                        || old.prefer_original_tracks != stamp.prefer_original_tracks
                        || old.uncensor_manifest_count != stamp.uncensor_manifest_count
                        || old.current_playback_origin != stamp.current_playback_origin
                        || old.provider_mode != stamp.provider_mode
                });
            self.state.playback_stamp = Some(stamp);
            if catalog_changed {
                let st = core.state.read();
                self.state.rebuild_lists(&st);
            }
            self.sync_ui(cx);
            return;
        }
        let clock = core.playback_clock_snapshot();
        if clock.track_id != stamp.current_track_id || clock.duration_secs <= 0.0 {
            return;
        }
        let pos = clock.position_secs.clamp(0.0, clock.duration_secs);
        let frac = (pos / clock.duration_secs).clamp(0.0, 1.0) as f32;
        {
            let mut snap = render_snapshot().write();
            if snap.seek_dragging || snap.progress_frac == frac {
                return;
            }
            snap.progress_frac = frac;
        }
        if self.state.now_playing_open {
            self.ui
                .label(cx, ids!(np_pos_label))
                .set_text(cx, &crate::state::fmt_time(pos));
            self.ui.widget(cx, ids!(np_seek)).redraw(cx);
            if self.state.lyrics_open {
                screens::player::sync_lyrics(
                    &self.ui,
                    cx,
                    &mut self.state,
                    &mut self.player_driver,
                    pos,
                    Some(&core),
                );
            }
        } else {
            self.ui.widget(cx, ids!(mini_progress)).redraw(cx);
        }
    }

    // The window, audio engine and asynchronous work outlive an interface change.
    fn show_interface(&mut self, cx: &mut Cx, interface: crate::state::MobileInterface) -> bool {
        if self.state.interface == interface
            && screens::active_interface(&self.ui, cx) == Some(interface)
        {
            return true;
        }
        self.ui
            .route_stage(cx, ids!(content_area))
            .finish_immediately(cx);
        self.ui
            .route_stage(cx, ids!(np_stage_wrap))
            .finish_immediately(cx);
        let query = screens::search::query_text(&self.ui, cx);
        if !screens::replace_layout(&self.ui, cx, interface) {
            self.show_toast(cx, "Не удалось открыть интерфейс");
            return false;
        }
        cx.set_key_focus(Area::Empty);
        cx.hide_text_ime();
        self.state.interface = interface;
        self.state.palette_key = None;
        self.state.playback_stamp = None;
        self.state.stats_rendered = false;
        self.state.carousel = None;
        self.state.player_slide = None;
        self.state.pull_height = None;
        self.state.ime_height_dp = 0.0;
        self.state.sheet_motion = None;
        self.state.choice_open = false;
        self.state.choice_height = 0.0;
        self.state.yt_input_modal = None;
        self.state.connect.sheet_open = false;
        self.state.connect.sheet_motion = None;
        self.state.connect.sheet_height = 0.0;
        render_snapshot().write().choice_entries = Arc::new(Vec::new());
        self.state.pending_track = None;
        self.state.confirm_download_removal = false;
        self.sheet_driver = Default::default();
        self.player_driver = Default::default();
        if !query.is_empty() {
            self.ui.text_input(cx, ids!(search_field.input)).set_text(cx, &query);
        }
        screens::overlays::sync_auth_overlay(&self.ui, cx, &self.state);
        self.ui.view(cx, ids!(player_shade)).set_visible(cx, false);
        self.ui
            .view(cx, ids!(shell_view))
            .set_visible(cx, !self.state.now_playing_open);
        self.ui
            .view(cx, ids!(now_playing_overlay))
            .set_visible(cx, self.state.now_playing_open);
        if interface == crate::state::MobileInterface::LiquidGlass {
            let reduce_transparency = runtime::get_core()
                .is_some_and(|c| c.state.read().settings.mobile_reduce_transparency);
            screens::sync_liquid_glass_runtime(
                &self.ui,
                cx,
                reduce_transparency || self.state.suspended,
            );
        }
        true
    }

    fn sync_ui(&mut self, cx: &mut Cx) {
        if self.state.metrics.enabled {
            self.state.metrics.syncs += 1;
        }
        let Some(core) = runtime::get_core() else {
            screens::sync_all(&self.ui, cx, &self.state, None);
            self.sync_liquid_glass_nav_captions(cx);
            if self.state.connect.sheet_open {
                self.ui
                    .view(cx, ids!(btn_connect_back))
                    .set_visible(cx, self.state.connect.connect_can_step_back());
            }
            return;
        };
        let interface = core.state.read().settings.mobile_interface;
        if !self.show_interface(cx, interface) {
            return;
        }
        runtime::sync_connect_state_from_core(&mut self.state.connect, &core);
        let mode_transition = {
            let st = core.state.read();
            self.state.mobile_lg_nav_labels = st.settings.mobile_lg_nav_labels.unwrap_or(true);
            let next_mode = st.settings.effective_provider_mode();
            let prev_mode = self.state.provider_mode;
            self.state.current_playback_origin = st.current_playback_origin;
            if !st.yt_transport_status_text.is_empty()
                && self.state.yt_status_text == noctune_core::YtTransportStatus::default().ui_label()
            {
                self.state.yt_transport_status = st.yt_transport_status.clone();
                self.state.yt_status_text = st.yt_transport_status_text.clone();
            }
            (prev_mode != next_mode).then_some((prev_mode, next_mode))
        };
        if let Some((prev_mode, next_mode)) = mode_transition {
            self.apply_provider_mode_reset_ui(cx, prev_mode, next_mode);
        }
        let live_pos = core.playback_clock_snapshot().position_secs;
        let date = chrono::Local::now().date_naive();
        self.state.local_date = Some(date);

        let (
            owner,
            cover_url,
            lyrics_id,
            accent_id,
            bg_id,
            wants_service,
            lights,
            snow,
            reduce_transparency,
        ) = {
            let mut st = core.state.read();
            let missing_pl =
                render_snapshot().read().playlist_cards.is_empty() && !st.playlists.is_empty();
            if self.state.queue_snapshot != Some(st.queue_revision) || missing_pl {
                self.state.queue_snapshot = Some(st.queue_revision);
                self.state.rebuild_lists(&st);
            }
            drop(st);
            st = core.state.read();
            let (prev_playing, prev_wave_vis) = {
                let snap = render_snapshot().read();
                (snap.is_playing, snap.wave_visible)
            };
            self.state.sync_render_flags(&st, date);
            let mut snap = render_snapshot().write();
            snap.eq_settings = st.settings.eq.clone();
            let lights = st.settings.show_holiday_lights(date);
            let snow = snap.snow_enabled;
            let now_playing = snap.is_playing;
            let now_wave_vis = snap.wave_visible;
            drop(snap);
            if now_wave_vis && (prev_playing != now_playing || !prev_wave_vis) {
                self.ui.widget(cx, ids!(wave_orb)).redraw(cx);
            }

            let owner = st.account.as_ref().map(|a| a.account.uid);
            let cover_url = st.current_track.as_ref().and_then(|tr| {
                let snap = render_snapshot().read();
                let has = tr
                    .cover_url(400)
                    .is_some_and(|u| snap.cover_paths.contains_key(&u))
                    || tr
                        .cover_url(200)
                        .is_some_and(|u| snap.cover_paths.contains_key(&u))
                    || st.current_cover_path.is_some();
                if has {
                    None
                } else {
                    tr.cover_url(400)
                }
            });
            let lyrics_id = if self.state.lyrics_open && self.state.now_playing_open {
                st.current_track.as_ref().and_then(|tr| {
                    let mut snap = render_snapshot().write();
                    if snap.lyrics_track_id.as_deref() != Some(tr.id.as_str()) {
                        snap.lyrics_track_id = Some(tr.id.clone());
                        snap.lyrics = None;
                        snap.lyrics_loading = true;
                        snap.lyrics_failed = false;
                        snap.active_line = None;
                        snap.active_word = None;
                        snap.previous_line = None;
                        Some(tr.id.clone())
                    } else {
                        None
                    }
                })
            } else {
                None
            };
            let wants_service =
                st.current_track.is_some() && (st.is_playing || st.is_buffering);
            (
                owner,
                cover_url,
                lyrics_id,
                st.settings.theme_accent.clone(),
                st.settings.theme_bg.clone(),
                wants_service,
                lights,
                snow,
                st.settings.mobile_reduce_transparency,
            )
        };

        if self.state.apply_palette(&accent_id, &bg_id) {
            screens::apply_palette_all(&self.ui, cx, &self.state.palette);
            let a = self.state.palette.accent_primary;
            let to_u8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
            let accent_hex = (to_u8(a.x) << 16) | (to_u8(a.y) << 8) | to_u8(a.z);
            let secondary_hex =
                (to_u8(a.x * 0.18) << 16) | (to_u8(a.y * 0.18) << 8) | to_u8(a.z * 0.18);
            core.set_live_activity_accent(accent_hex, secondary_hex);
        }

        self.ui.view(cx, ids!(light_strip)).set_visible(cx, lights);
        self.ui.view(cx, ids!(snow_layer)).set_visible(cx, snow);
        screens::sync_liquid_glass_runtime(
            &self.ui,
            cx,
            reduce_transparency || self.state.suspended,
        );

        if self.state.wave_owner != owner {
            self.state.wave_owner = owner;
            self.state.wave_preview = None;
            self.wave_rx = None;
            let wave_active = core.state.read().wave_active;
            if owner.is_some() && !wave_active {
                let (tx, rx) = mpsc::channel();
                self.wave_rx = Some(rx);
                let player = core.clone();
                runtime::spawn(async move {
                    let _ = tx.send(player.mobile_wave_preview().await);
                    runtime::notify_ui();
                });
            }
        }
        {
            let st = core.state.read();
            if st.wave_active
                && (owner.is_some() || core.is_youtube_only())
                && st.current_track.is_some()
            {
                self.wave_rx = None;
                self.state.wave_preview = st.current_track.clone();
            }
        }

        if let Some(url) = cover_url
            && let Some(path) = visible_cover(&url)
        {
            self.state.note_recent_cover_path(path);
        }

        screens::sync_all(&self.ui, cx, &self.state, Some(&core));
        self.sync_liquid_glass_nav_captions(cx);
        if self.state.connect.sheet_open {
            self.ui
                .view(cx, ids!(btn_connect_back))
                .set_visible(cx, self.state.connect.connect_can_step_back());
        }

        if let Some(p) = runtime::get_core()
            .and_then(|c| c.state.read().current_cover_path.clone())
        {
            self.state.note_recent_cover_path(p);
        }
        self.enforce_image_cache_budget(cx);
        if let Some(id) = lyrics_id {
            screens::player::request_lyrics(
                &self.ui,
                cx,
                &mut self.state,
                &mut self.player_driver,
                &core,
                id,
            );
        }

        #[cfg(target_os = "android")]
        {
            if wants_service && !self.state.media_started {
                if crate::android_auto::start_playback_service().is_err() {
                    self.show_toast(cx, "Android не разрешил управление в фоне");
                }
            }
            self.state.media_started = wants_service;
        }
        #[cfg(not(target_os = "android"))]
        let _ = wants_service;

        if self.state.now_playing_open && self.state.lyrics_open {
            screens::player::sync_lyrics(
                &self.ui,
                cx,
                &mut self.state,
                &mut self.player_driver,
                live_pos,
                Some(&core),
            );
        }
        self.ui.redraw(cx);
    }
}

impl MatchEvent for App {
    fn handle_startup(&mut self, cx: &mut Cx) {
        #[cfg(all(test, target_os = "linux"))]
        if screens::preview::apply_queue_preview_fixture(
            &self.ui,
            cx,
            &mut self.state,
            &mut self.sheet_driver,
        ) {
            return;
        }
        let data_dir = cx.os_type().get_data_dir().map(PathBuf::from);
        runtime::ensure_core_started(data_dir);
        self.state.studio.request.track_count = 25;
        self.state.stats_days = Some(7);
        if let Some(core) = runtime::get_core() {
            self.state.mobile_lg_nav_labels = core
                .state
                .read()
                .settings
                .mobile_lg_nav_labels
                .unwrap_or(true);
            self.state.provider_mode = core.provider_mode();
            if load_saved_auth().is_none() && !core.is_youtube_only() {
                let first_run = !core.state.read().settings.mobile_onboarding_done;
                if first_run {
                    let needs_default_monolith = {
                        let s = &core.state.read().settings;
                        s.mobile_interface == crate::state::MobileInterface::Classic
                            && s.mobile_alternate_theme.is_none()
                    };
                    if needs_default_monolith {
                        core.mutate_settings(apply_first_run_monolith_defaults);
                    }
                }
                self.state.auth_pick_style = first_run;
                self.state.auth_visible = true;
                self.state.auth_dismissible = false;
            }
        }
        screens::apply_palette_all(&self.ui, cx, &self.state.palette);
        self.refresh_platform_permissions();
        self.navigate_with(cx, NavRoute::Home, NavTransition::Instant);
        if !render_snapshot().read().reduce_motion {
            self.launch_pending = true;
            self.ui.view(cx, ids!(launch_layer)).set_visible(cx, true);
            self.paint_launch(cx, 1.0);
        }
        if self.state.provider_mode.is_youtube_only() {
            self.maybe_prompt_notifications_once();
        }
    }

    fn handle_signal(&mut self, cx: &mut Cx) {
        if runtime::take_ui_mem_trim() {
            self.trim_image_cache_and_covers(cx, false);
        }
        if self.state.suspended {
            self.drain_background_signals();
            return;
        }
        self.process_platform_events(cx);
        #[cfg(target_os = "ios")]
        self.sync_ios_notification_permission(cx);
        self.process_notifications(cx);
        self.poll_login(cx);
        self.update_storage(cx);
        self.poll_uncensor_tasks(cx);
        let core = runtime::get_core();
        screens::player::poll_lyrics(
            &self.ui,
            cx,
            &mut self.state,
            &mut self.player_driver,
            core.as_deref(),
        );
        self.tick_playback(cx);
        self.update_tick_timer(cx);
    }

    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        let _rt_guard = runtime::tokio_rt().enter();

        self.handle_async_image_load_errors(cx, actions);

        match self.ui.route_stage(cx, ids!(np_stage_wrap)).action(actions) {
            RouteStageAction::None => {}
            RouteStageAction::InteractiveBackStarted { .. } => {
                self.ui.view(cx, ids!(np_cover_stage)).set_visible(cx, true);
                return;
            }
            RouteStageAction::InteractiveBackCancelled => {
                self.sync_ui(cx);
                return;
            }
            RouteStageAction::InteractiveBackCommitted { .. } => {
                self.set_lyrics_open(cx, false, false);
                return;
            }
            RouteStageAction::TransitionFinished => {
                if !self.ui.route_stage(cx, ids!(np_stage_wrap)).is_transitioning() {
                    self.sync_ui(cx);
                    self.ui.redraw(cx);
                }
            }
        }

        match self.ui.route_stage(cx, ids!(content_area)).action(actions) {
            RouteStageAction::None => {}
            RouteStageAction::InteractiveBackStarted { under_page } => {
                {
                    let mut snap = render_snapshot().write();
                    snap.route_transitioning = true;
                    snap.wave_visible = false;
                }
                screens::apply_liquid_glass_rails_visibility(&self.ui, cx, &self.state, true);
                if let Some(id) = under_page
                    && let Some(route) = screens::route_for_page_id(id)
                {
                    self.sync_route_page(cx, route);
                }
                return;
            }
            RouteStageAction::InteractiveBackCancelled => {
                render_snapshot().write().route_transitioning = false;
                screens::apply_route_visibility(&self.ui, cx, &self.state);
                self.ui.redraw(cx);
                return;
            }
            RouteStageAction::InteractiveBackCommitted { intra_page } => {
                let _ = self.go_back_inner(cx, Some(intra_page));
                return;
            }
            RouteStageAction::TransitionFinished => {
                if !self.ui.route_stage(cx, ids!(content_area)).is_transitioning() {
                    render_snapshot().write().route_transitioning = false;
                    screens::apply_route_visibility(&self.ui, cx, &self.state);
                    self.sync_ui(cx);
                    self.ui.redraw(cx);
                }
            }
        }

        if self.state.auth_visible {
            let acts =
                screens::overlays::handle_actions(&self.ui, cx, actions, &mut self.state);
            self.dispatch_actions(cx, acts);
            return;
        }

        if self.state.choice_open {
            let acts = screens::overlays::handle_choice_actions(
                &self.ui,
                cx,
                actions,
                &mut self.state,
                &mut self.sheet_driver,
            );
            self.dispatch_actions(cx, acts);
            if !self.state.choice_open
                && (self.state.pull_height.is_some() || self.state.player_slide.is_some())
            {
                self.cancel_active_gestures(cx);
            }
            return;
        }

        if self.state.connect.sheet_open {
            let acts = screens::overlays::handle_connect_actions(
                &self.ui,
                cx,
                actions,
                &mut self.state,
                &mut self.sheet_driver,
            );
            self.dispatch_actions(cx, acts);
            if !self.state.connect.sheet_open
                && (self.state.pull_height.is_some() || self.state.player_slide.is_some())
            {
                self.cancel_active_gestures(cx);
            }
            return;
        }

        if self.state.pending_track.is_some() {
            let acts =
                screens::overlays::handle_actions(&self.ui, cx, actions, &mut self.state);
            self.dispatch_actions(cx, acts);
            if self.state.pending_track.is_none()
                && (self.state.pull_height.is_some() || self.state.player_slide.is_some())
            {
                self.cancel_active_gestures(cx);
            }
            return;
        }

        if screens::player::track_gesture(
            &self.ui,
            cx,
            actions,
            &mut self.state,
            &mut self.player_driver,
        ) || screens::player::pull_player(
            &self.ui,
            cx,
            actions,
            &mut self.state,
            &mut self.player_driver,
        ) {
            return;
        }

        let mut collected =
            screens::player::handle_actions(&self.ui, cx, actions, &mut self.state);
        if !collected.is_empty() {
            self.dispatch_actions(cx, collected);
            return;
        }

        if let Some(route) = screens::handle_nav_actions(&self.ui, cx, actions) {
            self.state.return_route = None;
            if route == NavRoute::Library
                && (self.state.moving_playlist.is_some()
                    || self.state.folder.is_some()
                    || self.state.opened_playlist.is_some()
                    || self.state.opened_artist.is_some())
            {
                self.state.moving_playlist = None;
                self.state.folder = None;
                self.state.opened_playlist = None;
                self.state.opened_artist = None;
                self.state.artist_show_all_releases = false;
                self.state.artist_albums_loading = false;
                screens::library::discard_folder_input(&self.ui, cx);
                screens::library::reset_detail_scroll(&self.ui, cx, true);
            }
            self.navigate_with(cx, route, NavTransition::Instant);
            return;
        }

        collected = match self.state.route {
            NavRoute::Home => {
                screens::home::handle_actions(&self.ui, cx, actions, &mut self.state)
            }
            NavRoute::Search => {
                screens::search::handle_actions(&self.ui, cx, actions, &mut self.state)
            }
            NavRoute::Library => {
                screens::library::handle_actions(&self.ui, cx, actions, &mut self.state)
            }
            NavRoute::Studio => {
                screens::studio::handle_actions(&self.ui, cx, actions, &mut self.state)
            }
            NavRoute::Tree => screens::tree::handle_actions(&self.ui, cx, actions, &self.state),
            NavRoute::Stats => {
                screens::stats::handle_actions(&self.ui, cx, actions, &mut self.state)
            }
            NavRoute::Jam => {
                screens::jam::handle_actions(&self.ui, cx, actions, &mut self.state)
            }
            NavRoute::Settings => {
                screens::settings::handle_actions(&self.ui, cx, actions, &mut self.state)
            }
            NavRoute::Profile => screens::profile::handle_actions(
                &self.ui,
                cx,
                actions,
                &self.state,
                runtime::get_core().as_deref(),
            ),
            NavRoute::Equalizer => {
                screens::equalizer::handle_actions(&self.ui, cx, actions, &mut self.state)
            }
            NavRoute::Queue => {
                screens::queue::handle_actions(&self.ui, cx, actions, &mut self.state)
            }
            NavRoute::DjMix => {
                screens::dj::handle_actions(&self.ui, cx, actions, &mut self.state)
            }
        };
        if !collected.is_empty() {
            self.dispatch_actions(cx, collected);
        }
    }
}

impl AppMain for App {
    fn script_mod(vm: &mut ScriptVm) -> ScriptValue {
        crate::makepad_widgets::script_mod(vm);
        screens::script_mod(vm);
        self::script_mod(vm)
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event) {
        if let (Some(start), Event::NextFrame(frame)) = (self.launch_start, event) {
            if self.launch_frame.is_some_and(|id| frame.set.contains(&id)) {
                let t = (start.elapsed().as_secs_f32() / 0.72).min(1.0);
                if t >= 1.0 || render_snapshot().read().reduce_motion {
                    self.finish_launch(cx);
                } else {
                    self.paint_launch(cx, 1.0 - t * t * (3.0 - 2.0 * t));
                    self.launch_frame = Some(cx.new_next_frame());
                }
            }
        }
        if self.state.metrics.enabled && matches!(event, Event::Draw(_)) {
            let y = self
                .ui
                .view(cx, ids!(page_home))
                .scroll_extent()
                .map(|s| s.pos.y)
                .unwrap_or_default();
            self.state.metrics.draw(y);
        }

        if let Event::NextFrame(ne) = event {
            screens::overlays::on_next_frame(
                &self.ui,
                cx,
                ne,
                &mut self.state,
                &mut self.sheet_driver,
            );
            let core = runtime::get_core();
            screens::player::on_next_frame(
                &self.ui,
                cx,
                ne,
                &mut self.state,
                &mut self.player_driver,
                core.as_deref(),
            );
        }

        if let Event::VirtualKeyboard(vk) = event {
            let next_height = match vk {
                VirtualKeyboardEvent::WillShow { height, .. }
                | VirtualKeyboardEvent::DidShow { height, .. } => height.max(0.0),
                VirtualKeyboardEvent::WillHide { .. } | VirtualKeyboardEvent::DidHide { .. } => 0.0,
            };
            if (self.state.ime_height_dp - next_height).abs() > 0.5 {
                self.state.ime_height_dp = next_height;
                self.resync_open_sheets(cx);
                screens::apply_route_visibility(&self.ui, cx, &self.state);
                self.ui.redraw(cx);
            }
        }

        if matches!(event, Event::WindowGeomChange(_)) {
            screens::clear_liquid_glass_held_snapshots(&self.ui, cx);
            self.resync_open_sheets(cx);
        }

        if matches!(event, Event::LiveEdit | Event::ScriptReapply) {
            self.cancel_active_gestures(cx);
            self.state.palette_key = None;
            self.state.playback_stamp = None;
            screens::clear_liquid_glass_held_snapshots(&self.ui, cx);
            let reduce_transparency = runtime::get_core()
                .is_some_and(|c| c.state.read().settings.mobile_reduce_transparency);
            screens::sync_liquid_glass_runtime(
                &self.ui,
                cx,
                reduce_transparency || self.state.suspended,
            );
            if runtime::get_core().is_none() {
                screens::apply_palette_all(&self.ui, cx, &self.state.palette);
            }
            self.sync_ui(cx);
            self.resync_open_sheets(cx);
        }

        if let Event::BackPressed { handled } = event {
            let predictive_active = self
                .ui
                .route_stage(cx, ids!(np_stage_wrap))
                .is_back_gesture_active()
                || self
                    .ui
                    .route_stage(cx, ids!(content_area))
                    .is_back_gesture_active();
            if !handled.get() && !predictive_active && self.go_back(cx) {
                handled.set(true);
                return;
            }
        }

        if let Event::KeyDown(key) = event {
            if key.key_code == KeyCode::Escape && self.go_back(cx) {
                return;
            }
        }

        if matches!(event, Event::Resume | Event::Foreground) {
            self.state.suspended = false;
            render_snapshot().write().foreground = true;
            let reduce_transparency = runtime::get_core()
                .is_some_and(|c| c.state.read().settings.mobile_reduce_transparency);
            screens::sync_liquid_glass_runtime(&self.ui, cx, reduce_transparency);
            let prev_perms = (self.state.notif_granted, self.state.camera_granted);
            self.refresh_platform_permissions();
            let perms_changed =
                prev_perms != (self.state.notif_granted, self.state.camera_granted);
            self.process_platform_events(cx);
            self.maybe_prompt_notifications_once();
            if runtime::take_ui_mem_trim() {
                self.trim_image_cache_and_covers(cx, false);
            }
            self.state.playback_stamp = None;
            let dirty = std::mem::take(&mut self.bg_sync_dirty) || perms_changed;
            if dirty && self.state.route == NavRoute::Tree {
                screens::tree::render(&self.ui, cx, &self.state, false);
            }
            if dirty && self.state.route == NavRoute::Stats && !self.state.stats_rendered {
                if let Some((_, ref report)) = self.state.stats_cache {
                    screens::stats::render_report(&self.ui, cx, report);
                    self.state.stats_rendered = true;
                }
            }
            if let Some(core) = runtime::get_core() {
                #[cfg(target_os = "ios")]
                crate::ios_bridge::end_bg_task();
                runtime::connect_on_foreground(&core);
                let st = core.state.read();
                if dirty {
                    self.state.rebuild_lists(&st);
                }
                self.state.sync_render_flags(&st, chrono::Local::now().date_naive());
                drop(st);
                if dirty {
                    self.sync_ui(cx);
                    self.resync_open_sheets(cx);
                } else {
                    self.ui.redraw(cx);
                }
            } else if dirty {
                screens::sync_all(&self.ui, cx, &self.state, None);
                self.resync_open_sheets(cx);
                self.ui.redraw(cx);
            } else {
                self.ui.redraw(cx);
            }
            if let Some(reset_artist_carousel) = self.pending_bg_detail_scroll.take() {
                screens::library::discard_folder_input(&self.ui, cx);
                screens::library::reset_detail_scroll(&self.ui, cx, reset_artist_carousel);
            }
            if std::mem::take(&mut self.pending_bg_yt_versions)
                && !self.state.auth_visible
                && self.state.yt_versions_sheet.open
            {
                let versions = self.state.yt_versions_sheet.versions.clone();
                if versions.is_empty() {
                    self.show_toast(cx, "На YouTube Music версии не найдены");
                } else if let Some(ref tr) = self.state.yt_versions_sheet.track.clone() {
                    let (title, hint, options) =
                        screens::overlays::build_yt_versions_choices(tr, &versions);
                    self.open_choices_modal(cx, &title, &hint, options);
                }
            }
            self.poll_uncensor_tasks(cx);
            let pending_toasts = std::mem::take(&mut self.pending_bg_toasts);
            if !self.state.auth_visible {
                for msg in pending_toasts {
                    self.show_toast(cx, &msg);
                }
            }
            if self.state.route == NavRoute::Home {
                self.maybe_refresh_landing(false);
            }
            self.update_tick_timer(cx);
        }

        if matches!(event, Event::Background | Event::Pause) {
            self.finish_launch(cx);
            self.cancel_active_gestures(cx);
            let had_ime = self.state.ime_height_dp > 0.0;
            self.state.ime_height_dp = 0.0;
            if had_ime {
                screens::apply_route_visibility(&self.ui, cx, &self.state);
                self.resync_open_sheets(cx);
                self.bg_sync_dirty = true;
            }
            self.state.suspended = true;
            render_snapshot().write().foreground = false;
            screens::sync_liquid_glass_runtime(&self.ui, cx, true);
            if !self.search_timer.is_empty() {
                cx.stop_timer(self.search_timer);
                self.search_timer = Timer::empty();
            }
            self.update_tick_timer(cx);
            self.trim_image_cache_and_covers(cx, false);
            if let Some(core) = runtime::get_core() {
                if matches!(event, Event::Background) {
                    #[cfg(target_os = "ios")]
                    crate::ios_bridge::begin_bg_task();
                    runtime::connect_on_background(&core);
                }
                core.save_session_now();
                runtime::tokio_rt().spawn_blocking(move || core.trim_on_background());
            }
        }

        if self.player_driver.carousel_timeout.is_event(event).is_some() {
            self.player_driver.carousel_timeout = Timer::empty();
            screens::player::clear_carousel(&self.ui, cx, &mut self.state, &mut self.player_driver);
        }

        if self.search_timer.is_event(event).is_some() && self.state.route == NavRoute::Search {
            self.submit_search(cx, None);
            self.update_tick_timer(cx);
        }

        if self.tick_timer.is_event(event).is_some() {
            if runtime::take_ui_mem_trim() {
                self.trim_image_cache_and_covers(cx, false);
            }
            if self.state.suspended {
                self.drain_background_signals();
                self.update_tick_timer(cx);
            } else {
                self.poll_login(cx);
                self.update_storage(cx);
                self.poll_uncensor_tasks(cx);
                let core = runtime::get_core();
                screens::player::poll_lyrics(
                    &self.ui,
                    cx,
                    &mut self.state,
                    &mut self.player_driver,
                    core.as_deref(),
                );
                if self.state.metrics.enabled {
                    if let Some(summary) = self.state.metrics.report() {
                        tracing::info!("{summary}");
                        self.state.perf_summary = Some(summary);
                        screens::settings::sync(&self.ui, cx, &self.state, core.as_deref());
                    }
                }
                screens::overlays::tick_toast(&self.ui, cx, &mut self.state);
                self.process_platform_events(cx);
                #[cfg(target_os = "ios")]
                self.sync_ios_notification_permission(cx);
                self.process_notifications(cx);
                if self.state.connect.sheet_open
                    && self.state.connect.sheet_mode == ConnectSheetMode::CreateCode
                {
                    screens::overlays::sync(
                        &self.ui,
                        cx,
                        &self.state,
                        runtime::get_core().as_deref(),
                    );
                }
                if self
                    .state
                    .local_date
                    .is_some_and(|date| date != chrono::Local::now().date_naive())
                {
                    self.state.playback_stamp = None;
                }
                self.tick_playback(cx);
                self.update_tick_timer(cx);
            }
        }

        // AuthOverlay ALWAYS takes strictly highest modal input priority.
        let modal = if self.state.auth_visible {
            Some(ids!(auth_overlay))
        } else if self.state.choice_open {
            Some(ids!(choice_sheet))
        } else if self.state.connect.sheet_open {
            Some(ids!(connect_sheet))
        } else if self.state.pending_track.is_some() {
            Some(ids!(track_actions))
        } else {
            None
        };
        if let Some(modal) = modal {
            if matches!(
                event,
                Event::TouchUpdate(_)
                    | Event::MouseDown(_)
                    | Event::MouseMove(_)
                    | Event::MouseUp(_)
                    | Event::MouseLeave(_)
                    | Event::LongPress(_)
                    | Event::Scroll(_)
                    | Event::Pinch(_)
                    | Event::KeyDown(_)
                    | Event::KeyUp(_)
                    | Event::TextInput(_)
                    | Event::TextRangeReplace(_)
                    | Event::TextCopy(_)
                    | Event::TextCut(_)
                    | Event::ImeAction(_)
                    | Event::SelectionHandleDrag(_)
                    | Event::Drag(_)
                    | Event::Drop(_)
                    | Event::DragEnd
                    | Event::BackGesture(_)
                    | Event::A11yAction(_)
            ) {
                let is_connect_modal = self.state.connect.sheet_open
                    && !self.state.auth_visible
                    && !self.state.choice_open;
                let has_active_gesture = self.state.pull_height.is_some()
                    || self.state.player_slide.is_some()
                    || self.player_driver.slide_frame.is_some()
                    || self.state.carousel.is_some()
                    || self.player_driver.carousel_frame.is_some()
                    || self.ui.route_stage(cx, ids!(content_area)).is_transitioning()
                    || self.ui.route_stage(cx, ids!(np_stage_wrap)).is_transitioning()
                    || {
                        let snap = render_snapshot().read();
                        snap.seek_dragging || (!is_connect_modal && snap.connect_volume_dragging)
                    };
                if has_active_gesture {
                    self.cancel_active_gestures(cx);
                }
                self.ui
                    .widget(cx, modal)
                    .handle_event(cx, event, &mut Scope::empty());
                return;
            }
        }

        self.match_event(cx, event);
        self.ui.handle_event(cx, event, &mut Scope::empty());

        let is_draw = matches!(event, Event::Draw(_));
        {
            let content_transitioning = self
                .ui
                .route_stage(cx, ids!(content_area))
                .is_transitioning();
            let np_transitioning = self
                .ui
                .route_stage(cx, ids!(np_stage_wrap))
                .is_transitioning();
            let route_transitioning = content_transitioning || np_transitioning;
            let wave_vis = !route_transitioning
                && !self.state.suspended
                && !self.state.now_playing_open
                && self.state.route == NavRoute::Home
                && !self.state.auth_visible;
            let (was_transitioning, was_wave) = {
                let snap = render_snapshot().read();
                (snap.route_transitioning, snap.wave_visible)
            };
            if was_transitioning != route_transitioning || was_wave != wave_vis {
                let mut snap = render_snapshot().write();
                snap.route_transitioning = route_transitioning;
                snap.wave_visible = wave_vis;
            }
            if !is_draw {
                if was_transitioning && !route_transitioning {
                    screens::apply_route_visibility(&self.ui, cx, &self.state);
                    if self.ui.view(cx, ids!(snow_layer)).visible() {
                        self.ui.view(cx, ids!(snow_layer)).redraw(cx);
                    }
                    if self.ui.view(cx, ids!(light_strip)).visible() {
                        self.ui.view(cx, ids!(light_strip)).redraw(cx);
                    }
                    if wave_vis {
                        self.ui.widget(cx, ids!(wave_orb)).redraw(cx);
                    }
                } else if !was_wave && wave_vis {
                    self.ui.widget(cx, ids!(wave_orb)).redraw(cx);
                }
            }
        }

        // Defense-in-depth safety net: if the pointer/touch definitively ended while
        // `pull_height` is still active AND no matching `TouchAction::Release` is queued
        // in `cx.new_actions`, recover immediately so a dropped/OS-cancelled touch can
        // never strand `pull_height` or freeze the UI.
        if self.state.pull_height.is_some() {
            let pointer_released = match event {
                Event::MouseUp(_) => true,
                Event::FingerCancel(ce) => cx.fingers.press_taken_away(ce.digit_id),
                Event::TouchUpdate(te) => {
                    let is_ended = |s| {
                        matches!(
                            s,
                            makepad_widgets::makepad_platform::event::TouchState::Stop
                                | makepad_widgets::makepad_platform::event::TouchState::Cancel
                        )
                    };
                    let all_ended = !te.touches.is_empty() && te.touches.iter().all(|t| is_ended(t.state));
                    if all_ended {
                        true
                    } else if te.touches.iter().any(|t| is_ended(t.state)) {
                        let primary_area = if self.state.now_playing_open {
                            self.ui.widget(cx, ids!(np_cover_stage.press_pad)).area()
                        } else {
                            self.ui.widget(cx, ids!(mini_open_hit.row_pad)).area()
                        };
                        let handle_area = self
                            .state
                            .now_playing_open
                            .then(|| self.ui.widget(cx, ids!(handle_pad)).area());
                        let pull_digit = cx
                            .fingers
                            .find_digit_for_captured_area(primary_area)
                            .or_else(|| {
                                handle_area.and_then(|a| cx.fingers.find_digit_for_captured_area(a))
                            });
                        match pull_digit {
                            Some(active_digit) => te.touches.iter().any(|t| {
                                is_ended(t.state) && {
                                    let td: makepad_widgets::makepad_platform::event::DigitId =
                                        live_id_num!(touch, t.uid).into();
                                    td == active_digit
                                }
                            }),
                            None => true,
                        }
                    } else {
                        false
                    }
                }
                _ => false,
            };
            if pointer_released
                && !screens::player::has_pending_pull_release(&self.ui, cx, &self.state)
            {
                self.cancel_active_gestures(cx);
            }
        }
        if is_draw {
            if self.launch_pending {
                self.launch_pending = false;
                self.launch_start = Some(std::time::Instant::now());
                self.launch_frame = Some(cx.new_next_frame());
            }
            self.enforce_image_cache_budget(cx);
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
pub mod queue_screen {
    #[test]
    #[ignore = "Launches the actual Makepad application with example data for offscreen visual checks"]
    pub fn render_queue_preview() {
        crate::screens::preview::run_queue_preview();
    }
}

#[cfg(all(test, not(any(target_os = "android", target_os = "ios"))))]
mod tests {
    use super::*;

    struct SnapshotResetGuard {
        _guard: std::sync::MutexGuard<'static, ()>,
    }

    impl SnapshotResetGuard {
        fn new() -> Self {
            let guard = crate::state::snapshot_test_guard();
            *render_snapshot().write() = Default::default();
            Self { _guard: guard }
        }
    }

    impl Drop for SnapshotResetGuard {
        fn drop(&mut self) {
            *render_snapshot().write() = Default::default();
        }
    }

    fn snapshot_test_guard() -> SnapshotResetGuard {
        SnapshotResetGuard::new()
    }

    #[test]
    fn mobile_script_builds_navigation_and_choice_sheet() {
        let _guard = snapshot_test_guard();
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        let mut app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            assert!(
                value.as_object().is_some(),
                "mobile script did not create an app"
            );
            App::script_from_value(vm, value)
        });
        assert!(screens::is_classic(&app.ui, &mut cx));
        let window = app.ui.widget(&mut cx, ids!(main_window)).widget_uid();
        for interface in [
            crate::state::MobileInterface::Monolith,
            crate::state::MobileInterface::LiquidGlass,
            crate::state::MobileInterface::Classic,
            crate::state::MobileInterface::LiquidGlass,
            crate::state::MobileInterface::Monolith,
        ] {
            assert!(app.show_interface(&mut cx, interface));
            app.navigate(&mut cx, NavRoute::Settings);
            let classic = interface == crate::state::MobileInterface::Classic;
            assert_eq!(screens::active_interface(&app.ui, &mut cx), Some(interface));
            assert_eq!(screens::is_classic(&app.ui, &mut cx), classic);
            assert_eq!(
                screens::is_liquid_glass(&app.ui, &mut cx),
                interface == crate::state::MobileInterface::LiquidGlass
            );
            assert_eq!(app.ui.widget(&mut cx, ids!(main_window)).widget_uid(), window);
            assert_ne!(app.ui.widget(&mut cx, ids!(pref_interface.press_pad)).widget_uid(), WidgetUid(0));
            assert_ne!(app.ui.widget(&mut cx, ids!(pref_reduce_transparency.press_pad)).widget_uid(), WidgetUid(0));
            assert_ne!(app.ui.widget(&mut cx, ids!(shortcut_search)).widget_uid(), WidgetUid(0));
            if interface == crate::state::MobileInterface::LiquidGlass {
                assert_ne!(
                    app.ui.widget(&mut cx, ids!(liquid_glass_deck)).widget_uid(),
                    WidgetUid(0)
                );
                assert_ne!(
                    app.ui.widget(&mut cx, ids!(modals_host)).widget_uid(),
                    WidgetUid(0)
                );
                use crate::widgets::NoctuneGlassPaneWidgetRefExt;
                screens::sync_liquid_glass_runtime(&app.ui, &mut cx, true);
                assert!(app.ui.noctune_glass_pane(&cx, ids!(liquid_glass_deck)).is_solid_mode());
                screens::sync_liquid_glass_runtime(&app.ui, &mut cx, false);
                assert!(!app.ui.noctune_glass_pane(&cx, ids!(liquid_glass_deck)).is_solid_mode());
            }
        }
        app.navigate(&mut cx, NavRoute::Home);
        for id in [
            ids!(shortcut_search.press_pad) as &[LiveId],
            ids!(nav_library.press_pad),
            ids!(shortcut_tree.press_pad),
            ids!(tree_star.press_pad),
            ids!(tree_ball_5.press_pad),
            ids!(choice_list.list),
            ids!(choice_cancel),
        ] {
            assert_ne!(app.ui.widget(&mut cx, id).widget_uid(), WidgetUid(0));
        }
        assert!(!app.ui.view(&mut cx, ids!(choice_sheet)).visible());
        screens::overlays::open_choices(
            &app.ui,
            &mut cx,
            &mut app.state,
            &mut app.sheet_driver,
            "Плавный переход",
            "",
            vec![ChoiceEntry::new(ChoiceValue::Fade(0), "Выключен", true)],
        );
        assert!(app.ui.view(&mut cx, ids!(choice_sheet)).visible());
        assert!(app.state.sheet_motion.is_some());
        assert!(app.go_back(&mut cx));
        render_snapshot().write().reduce_motion = true;
        screens::overlays::open_choices(
            &app.ui,
            &mut cx,
            &mut app.state,
            &mut app.sheet_driver,
            "Звук",
            "",
            vec![ChoiceEntry::new(ChoiceValue::Fade(0), "Выкл", true)],
        );
        assert!(app.state.sheet_motion.is_none());
        screens::overlays::dismiss_sheet(&app.ui, &mut cx, &mut app.state, &mut app.sheet_driver);
        render_snapshot().write().reduce_motion = false;
        assert!(render_snapshot().read().choice_entries.is_empty());
        assert!(!app.ui.view(&mut cx, ids!(choice_sheet)).visible());

        // MonolithDeck widgets and visibility contract
        for id in [
            ids!(deck_top_divider) as &[LiveId],
            ids!(mini_player),
            ids!(bottom_nav_divider),
            ids!(bottom_nav),
            ids!(nav_home.selected.dot),
        ] {
            assert_ne!(app.ui.widget(&mut cx, id).widget_uid(), WidgetUid(0));
        }
        render_snapshot().write().current_track_id = Some("track_1".into());
        app.navigate(&mut cx, NavRoute::Home);
        assert!(app.ui.view(&mut cx, ids!(bottom_nav)).visible());
        assert!(app.ui.view(&mut cx, ids!(mini_player)).visible());
        assert!(app.ui.view(&mut cx, ids!(deck_top_divider)).visible());
        assert!(app.ui.view(&mut cx, ids!(bottom_nav_divider)).visible());

        app.navigate(&mut cx, NavRoute::Stats);
        assert!(app.ui.view(&mut cx, ids!(bottom_nav)).visible());
        assert!(!app.ui.view(&mut cx, ids!(mini_player)).visible());
        assert!(app.ui.view(&mut cx, ids!(deck_top_divider)).visible());
        assert!(!app.ui.view(&mut cx, ids!(bottom_nav_divider)).visible());

        // Deterministic PlayerRail flow: Home -> NowPlaying -> Queue -> DjMix -> Equalizer -> Back
        render_snapshot().write().reduce_motion = true;
        app.navigate(&mut cx, NavRoute::Home);
        app.state.now_playing_open = true;
        app.switch_player_rail(&mut cx, PlayerRailTarget::Queue);
        assert_eq!(app.state.route, NavRoute::Queue);
        assert!(!app.state.now_playing_open);
        assert_eq!(app.state.rail_origin, Some(NavRoute::Home));
        assert!(app.state.rail_from_player);
        assert!(!app.ui.view(&mut cx, ids!(bottom_nav)).visible());
        assert!(!app.ui.view(&mut cx, ids!(mini_player)).visible());

        app.switch_player_rail(&mut cx, PlayerRailTarget::Dj);
        assert_eq!(app.state.route, NavRoute::DjMix);
        assert_eq!(app.state.rail_origin, Some(NavRoute::Home));
        assert!(app.state.rail_from_player);

        app.switch_player_rail(&mut cx, PlayerRailTarget::Equalizer);
        assert_eq!(app.state.route, NavRoute::Equalizer);
        assert_eq!(app.state.rail_origin, Some(NavRoute::Home));
        assert!(app.state.rail_from_player);

        assert!(app.go_back(&mut cx));
        assert_eq!(app.state.route, NavRoute::Home);
        assert!(app.state.now_playing_open);
        assert!(app.go_back(&mut cx));
        assert!(!app.state.now_playing_open);

        // Background event stops tick_timer and prunes non-active ImageCache/cover_paths
        let active_cover = PathBuf::from("/tmp/noctune_active_cover.jpg");
        let stale_cover = PathBuf::from("/tmp/noctune_stale_cover.jpg");
        {
            let mut snap = render_snapshot().write();
            snap.current_cover_path = Some(active_cover.clone());
            snap.insert_cover_path("https://example.com/stale".into(), stale_cover.clone());
        }
        if !cx.has_global::<ImageCache>() {
            cx.set_global(ImageCache::new());
        }
        let active_tex = Texture::new(&mut cx);
        let stale_tex = Texture::new(&mut cx);
        cx.get_global::<ImageCache>()
            .insert_loaded(active_cover.clone(), active_tex);
        cx.get_global::<ImageCache>()
            .insert_loaded(stale_cover.clone(), stale_tex);
        app.handle_event(&mut cx, &Event::Background);
        assert!(app.state.suspended);
        assert!(app.tick_timer.is_empty());
        assert_eq!(app.tick_cadence, TickCadence::Stopped);
        assert!(cx.get_global::<ImageCache>().map.contains_key(&active_cover));
        assert!(!cx.get_global::<ImageCache>().map.contains_key(&stale_cover));
        assert!(!render_snapshot()
            .read()
            .cover_paths
            .contains_key("https://example.com/stale"));
        render_snapshot().write().current_track_id = None;
        render_snapshot().write().current_cover_path = None;
        render_snapshot().write().reduce_motion = false;

        // 1. Toast placement moves to top safe area when NowPlayingOverlay is open
        app.state.now_playing_open = true;
        app.show_toast(&mut cx, "Пауза через 30 мин");
        assert_eq!(app.ui.view(&mut cx, ids!(toast_layer)).borrow().unwrap().layout.align.y, 0.0);
        assert_eq!(app.ui.widget(&mut cx, ids!(toast_bar)).walk(&mut cx).margin.top, 8.0);
        app.state.now_playing_open = false;
        app.show_toast(&mut cx, "Обычный тост");
        assert_eq!(app.ui.view(&mut cx, ids!(toast_layer)).borrow().unwrap().layout.align.y, 1.0);
        assert_eq!(app.ui.widget(&mut cx, ids!(toast_bar)).walk(&mut cx).margin.top, 0.0);

        // 2. Proactive ImageCache budget enforcement even for covers loaded directly from cover_paths
        app.handle_event(&mut cx, &Event::Foreground);
        assert!(!app.state.suspended);
        let limit = image_cache_limit();
        for i in 0..(limit + 10) {
            let p = PathBuf::from(format!("/tmp/noctune_scroll_cover_{i:03}.jpg"));
            let tex = Texture::new(&mut cx);
            cx.get_global::<ImageCache>().insert_loaded(p, tex);
        }
        assert!(cx.get_global::<ImageCache>().map.len() > limit);
        app.enforce_image_cache_budget(&mut cx);
        assert_eq!(cx.get_global::<ImageCache>().map.len(), limit);

        // 3. Suspended handle_signal drains notifications/channels without redraw/sync_ui, then clears dirty on Resume
        app.handle_event(&mut cx, &Event::Background);
        let (tx, rx) = mpsc::channel();
        let _ = tx.send(None);
        app.wave_rx = Some(rx);
        app.handle_signal(&mut cx);
        assert!(app.bg_sync_dirty);
        assert!(app.wave_rx.is_none());
        app.handle_event(&mut cx, &Event::Resume);
        assert!(!app.bg_sync_dirty);

        // 4. New releases shelf, Library Albums tab, and Artist releases widgets exist and toggle visibility in both skins
        for interface in [
            crate::state::MobileInterface::Monolith,
            crate::state::MobileInterface::Classic,
            crate::state::MobileInterface::Monolith,
        ] {
            assert!(app.show_interface(&mut cx, interface));
            for id in [
                ids!(releases_section) as &[LiveId],
                ids!(releases_carousel_wrap),
                ids!(releases_carousel),
                ids!(btn_home_releases_filter.press_pad),
                ids!(btn_lib_albums.press_pad),
                ids!(lib_albums_mode_bar),
                ids!(btn_lib_albums_mode.press_pad),
                ids!(artist_releases_section),
                ids!(artist_releases_carousel_wrap),
                ids!(artist_releases_carousel),
                ids!(btn_artist_releases_mode.press_pad),
                ids!(page_profile),
                ids!(btn_open_profile.press_pad),
                ids!(btn_sync_qr.press_pad),
                ids!(btn_sync_now.press_pad),
                ids!(btn_jam_scan_qr.press_pad),
                ids!(pref_notifications.press_pad),
                ids!(pref_camera.press_pad),
                ids!(pref_debug_report.press_pad),
            ] {
                assert_ne!(app.ui.widget(&mut cx, id).widget_uid(), WidgetUid(0));
            }
        }

        // 5. Search -> Artist -> Album -> Back (to Artist) -> Back (to Search) navigation stack,
        //    plus Search timer cancellation and carousel wrap visibility in BOTH skins
        app.navigate(&mut cx, NavRoute::Search);
        app.search_timer = cx.start_timeout(0.35);
        assert!(!app.search_timer.is_empty());
        app.apply_artist_loaded(
            ArtistBriefInfo {
                artist: noctune_api::Artist {
                    id: "6373919".into(),
                    name: "плм".into(),
                    cover: Some(noctune_api::Cover {
                        uri: Some("avatars.yandex.net/get-music-content/1/art/%%".into()),
                        items_uri: Vec::new(),
                    }),
                    ..Default::default()
                },
                albums: vec![Album {
                    id: "45451495".into(),
                    title: "коммершл".into(),
                    year: Some(2026),
                    release_date: Some("2026-12-18T00:00:00+03:00".into()),
                    ..Default::default()
                }],
                popular_tracks: vec![Track {
                    id: "t1".into(),
                    title: "track".into(),
                    ..Default::default()
                }],
                albums_pager: Some(Pager {
                    page: 0,
                    per_page: 1,
                    total: 5,
                }),
                ..Default::default()
            },
            false,
        );
        // Route must still be Search until navigate() runs so search_timer & IME get cleaned up.
        assert_eq!(app.state.route, NavRoute::Search);
        app.navigate(&mut cx, NavRoute::Library);
        assert!(app.search_timer.is_empty());
        assert_eq!(app.state.return_route, Some(NavRoute::Search));
        assert!(app.state.opened_artist.is_some());
        assert!(app.detail_header_matches_cover(
            "https://avatars.yandex.net/get-music-content/1/art/400x400"
        ));

        // Verify artist_releases_carousel_wrap actually toggles visibility in BOTH skins!
        let ui_empty = noctune_core::PlayerUiState::default();
        for interface in [
            crate::state::MobileInterface::Monolith,
            crate::state::MobileInterface::Classic,
            crate::state::MobileInterface::Monolith,
        ] {
            assert!(app.show_interface(&mut cx, interface));
            app.state.artist_show_all_releases = false;
            app.state.rebuild_lists(&ui_empty);
            screens::library::sync(&app.ui, &mut cx, &app.state, None);
            assert!(app.ui.view(&mut cx, ids!(artist_releases_section)).visible());
            assert!(
                app.ui
                    .view(&mut cx, ids!(artist_releases_carousel_wrap))
                    .visible()
            );

            app.state.artist_show_all_releases = true;
            app.state.rebuild_lists(&ui_empty);
            screens::library::sync(&app.ui, &mut cx, &app.state, None);
            assert!(app.ui.view(&mut cx, ids!(artist_releases_section)).visible());
            assert!(
                !app.ui
                    .view(&mut cx, ids!(artist_releases_carousel_wrap))
                    .visible()
            );
        }
        app.state.artist_show_all_releases = false;

        // Verify empty page on ArtistAlbumsPageLoaded stops pagination cleanly.
        app.apply_artist_albums_page(
            "6373919",
            "year",
            1,
            Pager {
                page: 1,
                per_page: 1,
                total: 5,
            },
            Vec::new(),
        );
        assert!(
            !app.state
                .opened_artist
                .as_ref()
                .and_then(|a| a.albums_pager.as_ref())
                .is_some_and(Pager::has_more)
        );

        assert!(app.apply_album_loaded(
            AlbumWithTracks {
                id: "45451495".into(),
                title: "коммершл".into(),
                year: Some(2026),
                cover_uri: Some("avatars.yandex.net/get-music-content/1/alb/%%".into()),
                volumes: vec![vec![Track {
                    id: "t2".into(),
                    title: "t2".into(),
                    ..Default::default()
                }]],
                ..Default::default()
            },
            false,
        ));
        app.navigate(&mut cx, NavRoute::Library);
        assert!(app.detail_header_matches_cover(
            "https://avatars.yandex.net/get-music-content/1/alb/400x400"
        ));
        assert!(app.state.opened_playlist.is_some());
        assert!(app.state.opened_artist.is_some());
        assert!(app.go_back(&mut cx));
        assert!(app.state.opened_playlist.is_none());
        assert!(app.state.opened_artist.is_some());
        assert_eq!(app.state.route, NavRoute::Library);
        assert!(app.go_back(&mut cx));
        assert!(app.state.opened_artist.is_none());
        assert_eq!(app.state.route, NavRoute::Search);

        // 6. Background ArtistLoaded + Event::Resume must switch visible page to page_library.
        app.navigate(&mut cx, NavRoute::Home);
        assert!(app.ui.view(&mut cx, ids!(page_home)).visible());
        assert!(!app.ui.view(&mut cx, ids!(page_library)).visible());
        app.handle_event(&mut cx, &Event::Background);
        app.apply_artist_loaded(
            ArtistBriefInfo {
                artist: noctune_api::Artist {
                    id: "6373919".into(),
                    name: "плм".into(),
                    ..Default::default()
                },
                ..Default::default()
            },
            true,
        );
        app.bg_sync_dirty = true;
        app.handle_event(&mut cx, &Event::Resume);
        assert_eq!(app.state.route, NavRoute::Library);
        assert!(app.ui.view(&mut cx, ids!(page_library)).visible());
        assert!(!app.ui.view(&mut cx, ids!(page_home)).visible());
        app.state.opened_artist = None;
        app.state.return_route = None;

        // 7. Home releases_carousel_wrap hides when filtered to 0 full albums in both skins.
        let single_only = Album {
            id: "1".into(),
            title: "only single".into(),
            album_type: Some("single".into()),
            ..Default::default()
        };
        app.state.landing = Some(noctune_api::LandingResponse {
            blocks: vec![noctune_api::LandingBlock {
                id: "new-releases".into(),
                block_type: "new-releases".into(),
                title: "Новые релизы".into(),
                entities: vec![noctune_api::LandingEntity {
                    id: "1".into(),
                    entity_type: "album".into(),
                    data: serde_json::to_value(&single_only).unwrap(),
                }],
            }],
        });
        for interface in [
            crate::state::MobileInterface::Monolith,
            crate::state::MobileInterface::Classic,
            crate::state::MobileInterface::Monolith,
        ] {
            assert!(app.show_interface(&mut cx, interface));
            app.state.new_releases_albums_only = false;
            app.state.rebuild_lists(&ui_empty);
            screens::home::sync(&app.ui, &mut cx, &app.state, None);
            assert!(app.ui.view(&mut cx, ids!(releases_section)).visible());
            assert!(app.ui.view(&mut cx, ids!(releases_carousel_wrap)).visible());

            app.state.new_releases_albums_only = true;
            app.state.rebuild_lists(&ui_empty);
            screens::home::sync(&app.ui, &mut cx, &app.state, None);
            assert!(app.ui.view(&mut cx, ids!(releases_section)).visible());
            assert!(!app.ui.view(&mut cx, ids!(releases_carousel_wrap)).visible());
        }

        // 8. Repeat explicit submit_search clears search_timer and search_resp; search pagination merges and exhausts.
        app.state.search_query = "плм".into();
        app.state.search_resp = Some(SearchResponse {
            albums: Some(noctune_api::SearchBucket {
                total: 25,
                per_page: 10,
                results: vec![Album {
                    id: "10".into(),
                    title: "alb10".into(),
                    ..Default::default()
                }],
            }),
            ..Default::default()
        });
        app.apply_search_page_loaded(
            "плм",
            "album",
            1,
            SearchResponse {
                albums: Some(noctune_api::SearchBucket {
                    total: 25,
                    per_page: 10,
                    results: vec![
                        Album {
                            id: "10".into(),
                            title: "alb10".into(),
                            ..Default::default()
                        },
                        Album {
                            id: "11".into(),
                            title: "alb11".into(),
                            ..Default::default()
                        },
                    ],
                }),
                ..Default::default()
            },
        );
        assert_eq!(app.state.search_pages[2], 1);
        assert!(!app.state.search_exhausted[2]);
        assert_eq!(
            app.state
                .search_resp
                .as_ref()
                .and_then(|r| r.albums.as_ref())
                .map(|b| b.results.len()),
            Some(2)
        );
        // Empty next page marks bucket exhausted.
        app.apply_search_page_loaded(
            "плм",
            "album",
            2,
            SearchResponse {
                albums: Some(noctune_api::SearchBucket {
                    total: 25,
                    per_page: 10,
                    results: Vec::new(),
                }),
                ..Default::default()
            },
        );
        assert!(app.state.search_exhausted[2]);

        app.search_timer = cx.start_timeout(0.35);
        app.submit_search(&mut cx, Some("плм".into()));
        assert!(app.search_timer.is_empty());
        assert!(app.state.search_resp.is_none());
        assert_eq!(app.state.search_pages, [0; 4]);
        assert_eq!(app.state.search_exhausted, [false; 4]);

        // 9. Safe-area inset Rebake (Android WindowGeomChange -> Event::LiveEdit) must preserve
        //    the active Monolith interface AND update SAFE_INSET_PAD_* padding in-place.
        assert!(app.show_interface(&mut cx, crate::state::MobileInterface::Monolith));
        assert!(!screens::is_classic(&app.ui, &mut cx));
        let insets = SafeAreaInsets {
            top: 48.0,
            right: 0.0,
            bottom: 24.0,
            left: 0.0,
        };
        cx.display_context.safe_area_insets = insets;
        cx.update_safe_inset_script_values(insets);
        cx.reload_generation += 1;
        cx.with_vm(|vm| {
            let value = vm.with_reload(|vm| <App as AppMain>::script_mod(vm));
            <App as ScriptApply>::script_apply(
                &mut app,
                vm,
                &Apply::Rebake,
                &mut Scope::empty(),
                value,
            );
        });
        app.handle_event(&mut cx, &Event::LiveEdit);
        assert!(
            !screens::is_classic(&app.ui, &mut cx),
            "Apply::Rebake clobbered Monolith back to ClassicAppShellRoot"
        );
        assert_ne!(
            app.ui.widget(&mut cx, ids!(monolith_layout)).widget_uid(),
            WidgetUid(0)
        );
        assert_eq!(
            app.ui.widget(&mut cx, ids!(classic_layout)).widget_uid(),
            WidgetUid(0)
        );
        let top_pad = app
            .ui
            .view(&mut cx, ids!(shell_view))
            .borrow()
            .unwrap()
            .layout
            .padding
            .top;
        assert!(
            (top_pad - 48.0).abs() < 0.01,
            "Monolith shell_view did not receive rebaked SAFE_INSET_PAD_TOP: got {top_pad}"
        );

        // 10. Classic also preserves itself on Apply::Rebake, updates insets, and switching back
        //     to Monolith inherits the rebaked insets; album/artist headers render in both skins.
        assert!(app.show_interface(&mut cx, crate::state::MobileInterface::Classic));
        assert!(screens::is_classic(&app.ui, &mut cx));
        let insets2 = SafeAreaInsets {
            top: 60.0,
            right: 0.0,
            bottom: 30.0,
            left: 0.0,
        };
        cx.display_context.safe_area_insets = insets2;
        cx.update_safe_inset_script_values(insets2);
        cx.reload_generation += 1;
        cx.with_vm(|vm| {
            let value = vm.with_reload(|vm| <App as AppMain>::script_mod(vm));
            <App as ScriptApply>::script_apply(
                &mut app,
                vm,
                &Apply::Rebake,
                &mut Scope::empty(),
                value,
            );
        });
        app.handle_event(&mut cx, &Event::LiveEdit);
        assert!(screens::is_classic(&app.ui, &mut cx));
        let classic_top = app
            .ui
            .view(&mut cx, ids!(shell_view))
            .borrow()
            .unwrap()
            .layout
            .padding
            .top;
        assert!(
            (classic_top - 60.0).abs() < 0.01,
            "Classic shell_view did not receive rebaked SAFE_INSET_PAD_TOP: got {classic_top}"
        );

        // Open album and artist in Classic -> lib_header_label must be visible with the title.
        assert!(app.apply_album_loaded(
            AlbumWithTracks {
                id: "99".into(),
                title: "Новый альбом".into(),
                volumes: vec![vec![Track {
                    id: "t99".into(),
                    title: "Трек 1".into(),
                    ..Default::default()
                }]],
                ..Default::default()
            },
            false,
        ));
        app.navigate(&mut cx, NavRoute::Library);
        assert!(app.ui.label(&mut cx, ids!(lib_header_label)).visible());
        assert_eq!(
            app.ui.label(&mut cx, ids!(lib_header_label)).text(),
            "Новый альбом"
        );

        // Switch to Monolith -> inherits rebaked 60dp top inset AND shows editorial album title.
        assert!(app.show_interface(&mut cx, crate::state::MobileInterface::Monolith));
        app.navigate(&mut cx, NavRoute::Library);
        assert!(!screens::is_classic(&app.ui, &mut cx));
        let monolith_top = app
            .ui
            .view(&mut cx, ids!(shell_view))
            .borrow()
            .unwrap()
            .layout
            .padding
            .top;
        assert!(
            (monolith_top - 60.0).abs() < 0.01,
            "Newly instantiated Monolith did not inherit rebaked SAFE_INSET_PAD_TOP: got {monolith_top}"
        );
        assert!(app.ui.view(&mut cx, ids!(lib_editorial_header)).visible());
        assert_eq!(
            app.ui.label(&mut cx, ids!(lib_pl_title)).text(),
            "Новый альбом"
        );
        app.state.opened_playlist = None;

        // 11. Loading toast dismisses cleanly when matching AlbumLoaded/ArtistLoaded/PlaylistLoaded
        //     arrive, while back-to-back newer loads and regular non-loading toasts are preserved.
        let alb_a = PendingDetailLoad::Album("100".into());
        let alb_b = PendingDetailLoad::Album("200".into());
        app.show_loading_toast(&mut cx, "Загружаем альбом…", alb_a.clone());
        assert_eq!(app.state.pending_detail_load.as_ref(), Some(&alb_a));
        assert!(app.state.toast_ticks > 0);
        assert_eq!(app.tick_cadence, TickCadence::Active);
        assert!(app.ui.view(&mut cx, ids!(toast_bar)).visible());

        // User taps a second album before the first completes: first response must NOT wipe B's toast.
        app.show_loading_toast(&mut cx, "Загружаем альбом…", alb_b.clone());
        app.clear_loading_toast_for(&mut cx, &alb_a);
        assert!(app.ui.view(&mut cx, ids!(toast_bar)).visible());
        assert_eq!(app.state.pending_detail_load.as_ref(), Some(&alb_b));

        // Matching B response clears the loading toast cleanly.
        app.clear_loading_toast_for(&mut cx, &alb_b);
        assert!(app.state.pending_detail_load.is_none());
        assert_eq!(app.state.toast_ticks, 0);
        assert!(app.state.toast_message.is_none());
        assert!(!app.ui.view(&mut cx, ids!(toast_bar)).visible());

        // Non-loading toast must NOT be wiped by clear_loading_toast_for.
        app.show_toast(&mut cx, "Трек сохранён в офлайн");
        assert!(app.state.pending_detail_load.is_none());
        app.clear_loading_toast_for(&mut cx, &alb_b);
        assert!(app.ui.view(&mut cx, ids!(toast_bar)).visible());
        assert_eq!(
            app.state.toast_message.as_deref(),
            Some("Трек сохранён в офлайн")
        );

        // Background loading-toast clear must hide toast_bar on sync/Resume.
        let art = PendingDetailLoad::Artist("777".into());
        app.show_loading_toast(&mut cx, "Загружаем артиста…", art.clone());
        assert!(app.ui.view(&mut cx, ids!(toast_bar)).visible());
        app.clear_loading_toast_state_for(&art);
        screens::overlays::sync(&app.ui, &mut cx, &app.state, None);
        assert!(!app.ui.view(&mut cx, ids!(toast_bar)).visible());

        // 12. Open ChoiceSheet survives landscape/portrait Apply::Rebake in BOTH skins without
        //     losing its backdrop scrim or resetting choice_panel to DSL default 420dp.
        for interface in [
            crate::state::MobileInterface::Monolith,
            crate::state::MobileInterface::Classic,
            crate::state::MobileInterface::LiquidGlass,
        ] {
            assert!(app.show_interface(&mut cx, interface));
            cx.display_context.screen_size = dvec2(412.0, 915.0);
            let port_insets = SafeAreaInsets {
                top: 36.0,
                right: 0.0,
                bottom: 24.0,
                left: 0.0,
            };
            cx.display_context.safe_area_insets = port_insets;
            cx.update_safe_inset_script_values(port_insets);
            cx.reload_generation += 1;
            cx.with_vm(|vm| {
                let value = vm.with_reload(|vm| <App as AppMain>::script_mod(vm));
                <App as ScriptApply>::script_apply(
                    &mut app,
                    vm,
                    &Apply::Rebake,
                    &mut Scope::empty(),
                    value,
                );
            });
            app.handle_event(&mut cx, &Event::LiveEdit);

            render_snapshot().write().reduce_motion = true;
            screens::overlays::open_choices(
                &app.ui,
                &mut cx,
                &mut app.state,
                &mut app.sheet_driver,
                "Интерфейс",
                "Акцент сохраняется при переключении",
                vec![
                    ChoiceEntry::new(
                        ChoiceValue::Interface(crate::state::MobileInterface::Classic),
                        "Классический",
                        false,
                    ),
                    ChoiceEntry::new(
                        ChoiceValue::Interface(crate::state::MobileInterface::Monolith),
                        "Monolith",
                        true,
                    ),
                ],
            );
            assert!(app.state.choice_open);
            let expected_port_h = app.state.choice_height;
            assert!(
                (expected_port_h - 420.0).abs() > 10.0,
                "expected compact 2-item choice height distinct from DSL default 420, got {expected_port_h}"
            );

            // Rotate to landscape (412dp tall, 48dp left display cutout, 24dp top/bottom).
            cx.display_context.screen_size = dvec2(915.0, 412.0);
            let land_insets = SafeAreaInsets {
                top: 24.0,
                right: 0.0,
                bottom: 24.0,
                left: 48.0,
            };
            cx.display_context.safe_area_insets = land_insets;
            cx.update_safe_inset_script_values(land_insets);
            cx.reload_generation += 1;
            cx.with_vm(|vm| {
                let value = vm.with_reload(|vm| <App as AppMain>::script_mod(vm));
                <App as ScriptApply>::script_apply(
                    &mut app,
                    vm,
                    &Apply::Rebake,
                    &mut Scope::empty(),
                    value,
                );
            });
            app.handle_event(&mut cx, &Event::LiveEdit);

            assert!(app.ui.view(&mut cx, ids!(choice_sheet)).visible());
            let land_h = match app.ui.widget(&mut cx, ids!(choice_panel)).walk(&mut cx).height {
                Size::Fixed(h) => h,
                other => panic!("choice_panel height was not Fixed after landscape rebake: {other:?}"),
            };
            assert!(
                land_h <= 412.0 - 24.0 + 0.01,
                "choice_panel overlapped landscape status bar: height={land_h}"
            );
            let scrim_view_id = if interface == crate::state::MobileInterface::LiquidGlass {
                ids!(choice_sheet)
            } else {
                ids!(choice_scrim)
            };
            let mut scrim_rgba = [0.0f32; 4];
            app.ui
                .view(&mut cx, scrim_view_id)
                .borrow()
                .unwrap()
                .draw_bg
                .draw_vars
                .get_instance(&mut cx, id!(color), &mut scrim_rgba);
            let expected_scrim_alpha = if interface == crate::state::MobileInterface::LiquidGlass {
                0.42
            } else {
                crate::motion::SHEET_SCRIM_MAX_ALPHA
            };
            assert!(
                (scrim_rgba[3] - expected_scrim_alpha).abs() < 0.02,
                "choice_scrim lost backdrop alpha after rebake in {interface:?}: got {}, expected {expected_scrim_alpha}",
                scrim_rgba[3]
            );
            let toast_top_pad = app
                .ui
                .view(&mut cx, ids!(toast_layer))
                .borrow()
                .unwrap()
                .layout
                .padding
                .top;
            assert!(
                (toast_top_pad - 24.0).abs() < 0.01,
                "toast_layer did not receive rebaked SAFE_INSET_PAD_TOP in {interface:?}: got {toast_top_pad}"
            );

            // Rotate back to portrait -> choice_panel restores portrait height & keeps scrim.
            cx.display_context.screen_size = dvec2(412.0, 915.0);
            cx.display_context.safe_area_insets = port_insets;
            cx.update_safe_inset_script_values(port_insets);
            cx.reload_generation += 1;
            cx.with_vm(|vm| {
                let value = vm.with_reload(|vm| <App as AppMain>::script_mod(vm));
                <App as ScriptApply>::script_apply(
                    &mut app,
                    vm,
                    &Apply::Rebake,
                    &mut Scope::empty(),
                    value,
                );
            });
            app.handle_event(&mut cx, &Event::LiveEdit);
            let port_h_after = match app.ui.widget(&mut cx, ids!(choice_panel)).walk(&mut cx).height {
                Size::Fixed(h) => h,
                other => panic!("choice_panel height was not Fixed after portrait rebake: {other:?}"),
            };
            assert!(
                (port_h_after - expected_port_h).abs() < 0.5,
                "choice_panel height drifted after rotation round-trip: before={expected_port_h}, after={port_h_after}"
            );
            let mut scrim_rgba_after = [0.0f32; 4];
            app.ui
                .view(&mut cx, scrim_view_id)
                .borrow()
                .unwrap()
                .draw_bg
                .draw_vars
                .get_instance(&mut cx, id!(color), &mut scrim_rgba_after);
            assert!(
                (scrim_rgba_after[3] - expected_scrim_alpha).abs() < 0.02,
                "choice_scrim lost backdrop alpha after portrait rebake in {interface:?}: got {}, expected {expected_scrim_alpha}",
                scrim_rgba_after[3]
            );
            render_snapshot().write().reduce_motion = false;
        }

        // 13. show_interface while choice_open / now_playing_open are active must clear transient
        //     modal locks (preventing invisible touch-traps) and keep shell/player visibility in sync.
        app.state.choice_open = true;
        app.state.now_playing_open = true;
        assert!(app.show_interface(&mut cx, crate::state::MobileInterface::Monolith));
        assert!(!app.state.choice_open);
        assert!(app.state.pending_track.is_none());
        assert!(!app.ui.view(&mut cx, ids!(shell_view)).visible());
        assert!(app.ui.view(&mut cx, ids!(now_playing_overlay)).visible());
        app.state.now_playing_open = false;
        screens::player::sync(&app.ui, &mut cx, &app.state, None);
        assert!(app.ui.view(&mut cx, ids!(shell_view)).visible());
        assert!(!app.ui.view(&mut cx, ids!(now_playing_overlay)).visible());
    }

    #[test]
    fn route_back_preview_and_transition_classification_cover_all_flows() {
        let mut st = MobileState {
            interface: crate::state::MobileInterface::Monolith,
            ..Default::default()
        };

        // Root bottom-nav tabs cannot swipe back and switch instantaneously.
        for root in [
            NavRoute::Home,
            NavRoute::Library,
            NavRoute::Jam,
            NavRoute::Settings,
        ] {
            st.route = root;
            assert_eq!(screens::route_back_preview(&st), (false, None));
        }
        assert_eq!(
            classify_nav_transition(NavRoute::Home, NavRoute::Search, &st),
            NavTransition::Push
        );
        assert_eq!(
            classify_nav_transition(NavRoute::Home, NavRoute::Library, &st),
            NavTransition::Instant
        );

        // Search opens from Home in every layout.
        st.interface = crate::state::MobileInterface::Classic;
        st.route = NavRoute::Search;
        assert_eq!(
            screens::route_back_preview(&st),
            (true, Some(live_id!(page_home)))
        );
        assert_eq!(
            classify_nav_transition(NavRoute::Home, NavRoute::Search, &st),
            NavTransition::Push
        );
        assert_eq!(
            classify_nav_transition(NavRoute::Search, NavRoute::Home, &st),
            NavTransition::Pop
        );

        // Monolith pushed routes reveal live parent pages underneath.
        st.interface = crate::state::MobileInterface::Monolith;
        for (child, expected_under) in [
            (NavRoute::Studio, live_id!(page_home)),
            (NavRoute::Stats, live_id!(page_home)),
            (NavRoute::Tree, live_id!(page_home)),
            (NavRoute::Profile, live_id!(page_settings)),
            (NavRoute::Equalizer, live_id!(page_settings)),
            (NavRoute::Queue, live_id!(page_home)),
            (NavRoute::DjMix, live_id!(page_queue)),
        ] {
            st.route = child;
            assert_eq!(
                screens::route_back_preview(&st),
                (true, Some(expected_under)),
                "unexpected back preview for {child:?}"
            );
            assert_eq!(
                classify_nav_transition(NavRoute::Home, child, &st),
                NavTransition::Push
            );
            assert_eq!(
                classify_nav_transition(child, NavRoute::Home, &st),
                NavTransition::Pop
            );
        }

        // PlayerRail transitions: Queue -> DjMix pushes, DjMix -> Queue pops, Queue <-> Equalizer is instant.
        assert_eq!(
            classify_nav_transition(NavRoute::Queue, NavRoute::DjMix, &st),
            NavTransition::Push
        );
        assert_eq!(
            classify_nav_transition(NavRoute::DjMix, NavRoute::Queue, &st),
            NavTransition::Pop
        );
        assert_eq!(
            classify_nav_transition(NavRoute::Queue, NavRoute::Equalizer, &st),
            NavTransition::Instant
        );

        // Library detail pushed from Search reveals Search underneath; intra-Library pops with None preview.
        st.route = NavRoute::Library;
        st.opened_playlist = Some(OpenedCollection {
            title: "Album".into(),
            kind_label: "АЛЬБОМ".into(),
            subtitle: None,
            cover_url: None,
            tracks: Vec::new(),
        });
        st.return_route = Some(NavRoute::Search);
        assert_eq!(
            classify_nav_transition(NavRoute::Search, NavRoute::Library, &st),
            NavTransition::Push
        );
        assert_eq!(
            screens::route_back_preview(&st),
            (true, Some(live_id!(page_search)))
        );
        st.return_route = None;
        assert_eq!(
            classify_nav_transition(NavRoute::Library, NavRoute::Library, &st),
            NavTransition::IntraPush
        );
        assert_eq!(screens::route_back_preview(&st), (true, None));
    }

    #[test]
    fn route_stage_interactive_back_commits_inter_page_intra_page_and_lyrics() {
        let _guard = snapshot_test_guard();
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        let mut app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            App::script_from_value(vm, value)
        });
        assert!(app.show_interface(&mut cx, crate::state::MobileInterface::Monolith));
        let stage_uid = app.ui.widget(&cx, ids!(content_area)).widget_uid();
        let np_stage_uid = app.ui.widget(&cx, ids!(np_stage_wrap)).widget_uid();
        assert_ne!(stage_uid, WidgetUid(0));
        assert_ne!(np_stage_uid, WidgetUid(0));

        // 1. Inter-page interactive swipe commit: Home -> Studio -> swipe back -> Home.
        app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);
        app.navigate(&mut cx, NavRoute::Studio);
        assert_eq!(app.state.route, NavRoute::Studio);
        let actions = cx.capture_actions(|cx| {
            cx.widget_action(
                stage_uid,
                RouteStageAction::InteractiveBackCommitted { intra_page: false },
            );
        });
        app.handle_actions(&mut cx, &actions);
        assert_eq!(app.state.route, NavRoute::Home);

        // 2. Inter-page Library detail from Search -> swipe back returns directly to Search.
        app.navigate_with(&mut cx, NavRoute::Search, NavTransition::Instant);
        app.state.return_route = Some(NavRoute::Search);
        app.state.opened_playlist = Some(OpenedCollection {
            title: "Search Album".into(),
            kind_label: "АЛЬБОМ".into(),
            subtitle: None,
            cover_url: None,
            tracks: Vec::new(),
        });
        app.navigate(&mut cx, NavRoute::Library);
        assert_eq!(app.state.route, NavRoute::Library);
        let actions = cx.capture_actions(|cx| {
            cx.widget_action(
                stage_uid,
                RouteStageAction::InteractiveBackCommitted { intra_page: false },
            );
        });
        app.handle_actions(&mut cx, &actions);
        assert_eq!(app.state.route, NavRoute::Search);
        assert!(app.state.opened_playlist.is_none());

        // 3. Intra-page Library detail -> swipe back closes detail and stays on Library root.
        app.navigate_with(&mut cx, NavRoute::Library, NavTransition::Instant);
        app.state.opened_playlist = Some(OpenedCollection {
            title: "My Playlist".into(),
            kind_label: "ПЛЕЙЛИСТ".into(),
            subtitle: None,
            cover_url: None,
            tracks: Vec::new(),
        });
        app.navigate(&mut cx, NavRoute::Library);
        let actions = cx.capture_actions(|cx| {
            cx.widget_action(
                stage_uid,
                RouteStageAction::InteractiveBackCommitted { intra_page: true },
            );
        });
        app.handle_actions(&mut cx, &actions);
        assert_eq!(app.state.route, NavRoute::Library);
        assert!(app.state.opened_playlist.is_none());

        // 4. NowPlaying Lyrics -> np_stage_wrap interactive swipe back closes lyrics cleanly.
        app.state.now_playing_open = true;
        app.set_lyrics_open(&mut cx, true, true);
        assert!(app.state.lyrics_open);
        let actions = cx.capture_actions(|cx| {
            cx.widget_action(
                np_stage_uid,
                RouteStageAction::InteractiveBackCommitted { intra_page: false },
            );
        });
        app.handle_actions(&mut cx, &actions);
        assert!(!app.state.lyrics_open);
        assert!(app.state.now_playing_open);
    }

    #[test]
    fn liquid_glass_shell_rebake_solid_mode_and_overlay_visibility() {
        let _guard = snapshot_test_guard();
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        let mut app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            App::script_from_value(vm, value)
        });

        assert!(app.show_interface(&mut cx, crate::state::MobileInterface::LiquidGlass));
        assert_eq!(
            screens::active_interface(&app.ui, &mut cx),
            Some(crate::state::MobileInterface::LiquidGlass)
        );
        assert!(screens::is_liquid_glass(&app.ui, &mut cx));
        assert!(!screens::is_classic(&app.ui, &mut cx));

        // 1. Safe-area inset Rebake preserves LiquidGlass AND propagates SAFE_INSET_PAD_TOP.
        let insets = SafeAreaInsets {
            top: 44.0,
            right: 0.0,
            bottom: 22.0,
            left: 0.0,
        };
        cx.display_context.safe_area_insets = insets;
        cx.update_safe_inset_script_values(insets);
        cx.reload_generation += 1;
        cx.with_vm(|vm| {
            let value = vm.with_reload(|vm| <App as AppMain>::script_mod(vm));
            <App as ScriptApply>::script_apply(
                &mut app,
                vm,
                &Apply::Rebake,
                &mut Scope::empty(),
                value,
            );
        });
        app.handle_event(&mut cx, &Event::LiveEdit);
        assert_eq!(
            screens::active_interface(&app.ui, &mut cx),
            Some(crate::state::MobileInterface::LiquidGlass),
            "Apply::Rebake clobbered LiquidGlass"
        );
        let top_pad = app
            .ui
            .view(&mut cx, ids!(shell_view))
            .borrow()
            .unwrap()
            .layout
            .padding
            .top;
        assert!((top_pad - 44.0).abs() < 0.01, "got top_pad={top_pad}");

        // 2. Floating dock hides on full-screen player / auth / non-deck routes.
        app.state.route = NavRoute::Home;
        app.state.now_playing_open = false;
        app.state.auth_visible = false;
        screens::apply_route_visibility(&app.ui, &mut cx, &app.state);
        assert!(app.ui.view(&mut cx, ids!(liquid_glass_deck_wrap)).visible());
        assert!(screens::panel_visible(&app.ui, &mut cx, ids!(liquid_glass_deck)));

        app.state.now_playing_open = true;
        screens::apply_route_visibility(&app.ui, &mut cx, &app.state);
        assert!(!app.ui.view(&mut cx, ids!(liquid_glass_deck_wrap)).visible());
        assert!(!screens::panel_visible(&app.ui, &mut cx, ids!(liquid_glass_deck)));

        app.state.now_playing_open = false;
        app.state.auth_visible = true;
        screens::apply_route_visibility(&app.ui, &mut cx, &app.state);
        assert!(!app.ui.view(&mut cx, ids!(liquid_glass_deck_wrap)).visible());

        app.state.auth_visible = false;
        app.state.route = NavRoute::Queue;
        screens::apply_route_visibility(&app.ui, &mut cx, &app.state);
        assert!(!app.ui.view(&mut cx, ids!(liquid_glass_deck_wrap)).visible());

        // 3. No hidden child visible inside NoctuneOverlayHost at rest.
        use crate::widgets::{NoctuneGlassPaneWidgetRefExt, NoctuneOverlayHostWidgetRefExt};
        assert!(!app.ui.noctune_overlay_host(&cx, ids!(modals_host)).has_visible_child());

        // 4. Toast toggles toast_layer so NoctuneOverlayHost opens ONLY while toast is visible.
        app.show_toast(&mut cx, "Проверка стекла");
        assert!(app.ui.view(&mut cx, ids!(toast_layer)).visible());
        assert!(app.ui.noctune_overlay_host(&cx, ids!(modals_host)).has_visible_child());
        screens::overlays::clear_toast(&app.ui, &mut cx, &mut app.state);
        assert!(!app.ui.view(&mut cx, ids!(toast_layer)).visible());
        assert!(!app.ui.noctune_overlay_host(&cx, ids!(modals_host)).has_visible_child());

        // 5. Reduce transparency switches ALL 12 Liquid Glass panes into Solid mode.
        screens::sync_liquid_glass_runtime(&app.ui, &mut cx, true);
        for pane_id in screens::LIQUID_GLASS_PANES {
            assert!(
                app.ui.noctune_glass_pane(&cx, pane_id).is_solid_mode(),
                "pane {pane_id:?} did not enter solid mode"
            );
        }
        screens::sync_liquid_glass_runtime(&app.ui, &mut cx, false);
        for pane_id in screens::LIQUID_GLASS_PANES {
            assert!(
                !app.ui.noctune_glass_pane(&cx, pane_id).is_solid_mode(),
                "pane {pane_id:?} did not leave solid mode"
            );
        }

        // 6. Background/Pause forces Solid mode so zero GPU captures run while suspended.
        app.handle_event(&mut cx, &Event::Pause);
        assert!(app.state.suspended);
        assert!(app.ui.noctune_glass_pane(&cx, ids!(liquid_glass_deck)).is_solid_mode());
        app.handle_event(&mut cx, &Event::Resume);
        assert!(!app.state.suspended);
        assert!(!app.ui.noctune_glass_pane(&cx, ids!(liquid_glass_deck)).is_solid_mode());

        // 7. show_auth_overlay hides and restores the floating dock immediately.
        app.state.route = NavRoute::Home;
        app.state.now_playing_open = false;
        screens::overlays::show_auth_overlay(&app.ui, &mut cx, &mut app.state, true, true);
        assert!(!screens::panel_visible(&app.ui, &mut cx, ids!(liquid_glass_deck)));
        screens::overlays::show_auth_overlay(&app.ui, &mut cx, &mut app.state, false, false);
        assert!(screens::panel_visible(&app.ui, &mut cx, ids!(liquid_glass_deck)));

        // 8. pref_nav_labels exists on LiquidGlass settings.
        assert_ne!(
            app.ui.widget(&mut cx, ids!(pref_nav_labels.press_pad)).widget_uid(),
            WidgetUid(0)
        );

        // 9. No shader errors anywhere in LiquidGlass shell/player/overlays.
        let err = makepad_platform::shader_error::take();
        assert!(err.is_none(), "shader error in LiquidGlass: {err:?}");
    }

    #[test]
    fn route_stage_full_app_draw_and_touch_e2e() {
        use makepad_widgets::event::{TouchPoint, TouchState, TouchUpdateEvent};
        use makepad_widgets::makepad_draw::cx_draw::CxDraw;
        use std::cell::Cell;

        let _guard = snapshot_test_guard();
        render_snapshot().write().reduce_motion = false;
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        let size = dvec2(390.0, 844.0);
        cx.display_context.screen_size = size;
        let mut app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            App::script_from_value(vm, value)
        });
        assert!(app.show_interface(&mut cx, crate::state::MobileInterface::Monolith));
        app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);

        let pass = DrawPass::new(&mut cx);
        let mut draw_list = DrawList2d::new(&mut cx);
        let draw_frame = |cx: &mut Cx, app: &App, pass: &DrawPass, list: &mut DrawList2d| {
            pass.set_size(cx, size);
            let event = DrawEvent::default();
            let mut draw = CxDraw::new(cx, &event);
            let mut cx2d = Cx2d::new(&mut draw);
            cx2d.begin_pass(pass, None);
            list.begin_always(&mut cx2d);
            cx2d.begin_root_turtle(size, Layout::flow_down());
            let host = app.ui.widget(&cx2d, ids!(interface_host));
            let _ = host.draw_walk(&mut cx2d, &mut Scope::empty(), Walk::fixed(size.x, size.y));
            cx2d.end_pass_sized_turtle();
            list.end(&mut cx2d);
            cx2d.end_pass(pass);
        };

        // Initial frame on Home
        draw_frame(&mut cx, &app, &pass, &mut draw_list);

        let stage_ref = app.ui.route_stage(&cx, ids!(content_area));
        let (back_en_home, blocked_home, _, _, rect_home) =
            stage_ref.borrow().map(|s| s.debug_state_for_test(&cx)).unwrap();
        assert!(!back_en_home && !blocked_home && rect_home.size.x > 100.0);

        // Navigate Home -> Studio (should start GPU Push transition!)
        app.navigate(&mut cx, NavRoute::Studio);
        let is_pushing = stage_ref.is_transitioning();
        draw_frame(&mut cx, &app, &pass, &mut draw_list);
        let gpu_push = stage_ref
            .borrow()
            .and_then(|s| s.debug_gpu_state_for_test(&cx))
            .expect("GPU layers must be allocated on push Frame 0");
        assert!(is_pushing, "Home -> Studio did NOT start push transition!");
        assert!(
            gpu_push.top_tx > 300.0,
            "Studio GPU view_transform did not start off-screen right during Push! got {gpu_push:?}"
        );
        assert!(gpu_push.hard_clip.is_some(), "clip_list hard_clip must be set during Push");

        // Finish push so we rest on Studio and verify GPU state cleanly resets to identity
        stage_ref.finish_immediately(&mut cx);
        let gpu_reset = stage_ref
            .borrow()
            .and_then(|s| s.debug_gpu_state_for_test(&cx))
            .unwrap();
        assert_eq!(gpu_reset.under_tx, 0.0, "under_list transform must reset to 0 after push");
        assert_eq!(gpu_reset.top_tx, 0.0, "top_list transform must reset to 0 after push");
        assert!(gpu_reset.hard_clip.is_none(), "clip_list hard_clip must clear after push");

        draw_frame(&mut cx, &app, &pass, &mut draw_list);
        let (back_en, blocked, active_pg, preview_pg, stage_rect) =
            stage_ref.borrow().map(|s| s.debug_state_for_test(&cx)).unwrap();
        assert!(stage_rect.size.x > 100.0 && stage_rect.size.y > 100.0);
        assert!(back_en && !blocked);
        assert_eq!(active_pg, Some(live_id!(page_studio)));
        assert_eq!(preview_pg, Some(live_id!(page_home)));

        // Send REAL TouchUpdate events directly to interface_host (same path as Window -> body)
        let host = app.ui.widget(&cx, ids!(interface_host));
        let mk_touch = |state, x, y, time| {
            Event::TouchUpdate(TouchUpdateEvent {
                time,
                window_id: WindowId(0, 0),
                modifiers: KeyModifiers::default(),
                touches: vec![TouchPoint {
                    state,
                    abs: dvec2(x, y),
                    time,
                    uid: 7,
                    rotation_angle: 0.0,
                    force: 0.0,
                    radius: dvec2(10.0, 10.0),
                    handled: Cell::new(Area::Empty),
                    sweep_lock: Cell::new(Area::Empty),
                }],
            })
        };
        let a1 = cx.capture_actions(|cx| {
            host.handle_event(cx, &mk_touch(TouchState::Start, 10.0, 300.0, 2.00), &mut Scope::empty());
            host.handle_event(cx, &mk_touch(TouchState::Move, 22.0, 300.0, 2.016), &mut Scope::empty());
            host.handle_event(cx, &mk_touch(TouchState::Move, 140.0, 300.0, 2.032), &mut Scope::empty());
        });
        app.handle_actions(&mut cx, &a1);
        assert!(stage_ref.is_transitioning(), "RouteStage did NOT start dragging on left-edge swipe!");

        // Frame 0 records both layers once on GPU
        draw_frame(&mut cx, &app, &pass, &mut draw_list);
        let gpu_f0 = stage_ref
            .borrow()
            .and_then(|s| s.debug_gpu_state_for_test(&cx))
            .unwrap();
        assert!(
            gpu_f0.top_tx > 100.0,
            "Studio GPU transform did NOT slide right on drag Frame 0! got {gpu_f0:?}"
        );
        assert!(
            gpu_f0.under_tx < -10.0,
            "Home GPU transform did NOT parallax left on drag Frame 0! got {gpu_f0:?}"
        );

        // Frame 1: finger moves further right WITHOUT calling draw_frame — GPU fast path only!
        cx.passes[pass.draw_pass_id()].paint_dirty = false;
        cx.passes[pass.draw_pass_id()].repaint_requested = false;
        host.handle_event(&mut cx, &mk_touch(TouchState::Move, 240.0, 300.0, 2.040), &mut Scope::empty());
        let gpu_f1 = stage_ref
            .borrow()
            .and_then(|s| s.debug_gpu_state_for_test(&cx))
            .unwrap();
        assert_eq!(
            gpu_f1.under_recording_gen, gpu_f0.under_recording_gen,
            "under_list must NOT re-record on mid-drag frame"
        );
        assert_eq!(
            gpu_f1.top_recording_gen, gpu_f0.top_recording_gen,
            "top_list must NOT re-record on mid-drag frame"
        );
        assert!(gpu_f1.under_uniforms_gen > gpu_f0.under_uniforms_gen, "under_list uniforms_gen must bump on GPU drag");
        assert!(gpu_f1.top_uniforms_gen > gpu_f0.top_uniforms_gen, "top_list uniforms_gen must bump on GPU drag");
        assert!(
            gpu_f1.top_tx > gpu_f0.top_tx + 80.0,
            "Studio GPU transform did not track finger! f0={gpu_f0:?} f1={gpu_f1:?}"
        );
        assert!(
            cx.passes[pass.draw_pass_id()].paint_dirty
                && cx.passes[pass.draw_pass_id()].repaint_requested,
            "GPU fast path must request pass repaint without full redraw"
        );

        // Even if an unrelated Event::Draw runs mid-drag, retained layers must skip re-recording!
        draw_frame(&mut cx, &app, &pass, &mut draw_list);
        let gpu_f2 = stage_ref
            .borrow()
            .and_then(|s| s.debug_gpu_state_for_test(&cx))
            .unwrap();
        assert_eq!(
            gpu_f2.under_recording_gen, gpu_f0.under_recording_gen,
            "under_list must skip re-record on unrelated Draw mid-drag"
        );
        assert_eq!(
            gpu_f2.top_recording_gen, gpu_f0.top_recording_gen,
            "top_list must skip re-record on unrelated Draw mid-drag"
        );

        // Shortcut routes: Home -> Likes and Profile -> Stats preserve back targets
        stage_ref.finish_immediately(&mut cx);
        app.state.return_route = Some(NavRoute::Home);
        app.navigate(&mut cx, NavRoute::Library);
        assert_eq!(
            screens::route_back_preview(&app.state),
            (true, Some(live_id!(page_home)))
        );
        app.navigate_with(&mut cx, NavRoute::Profile, NavTransition::Instant);
        app.navigate(&mut cx, NavRoute::Stats);
        assert_eq!(
            screens::route_back_preview(&app.state),
            (true, Some(live_id!(page_profile)))
        );
    }

    #[test]
    fn all_touchpads_have_bounded_press_feedback_rects_across_routes() {
        let _guard = snapshot_test_guard();
        render_snapshot().write().reduce_motion = true;
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        let size = dvec2(390.0, 844.0);
        cx.display_context.screen_size = size;
        let mut app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            App::script_from_value(vm, value)
        });
        let pass = DrawPass::new(&mut cx);
        let mut draw_list = DrawList2d::new(&mut cx);
        let draw_frame = |cx: &mut Cx, app: &App, pass: &DrawPass, list: &mut DrawList2d| {
            pass.set_size(cx, size);
            let event = DrawEvent::default();
            let mut draw = CxDraw::new(cx, &event);
            let mut cx2d = Cx2d::new(&mut draw);
            cx2d.begin_pass(pass, None);
            list.begin_always(&mut cx2d);
            cx2d.begin_root_turtle(size, Layout::flow_down());
            let host = app.ui.widget(&cx2d, ids!(interface_host));
            let _ = host.draw_walk(&mut cx2d, &mut Scope::empty(), Walk::fixed(size.x, size.y));
            cx2d.end_pass_sized_turtle();
            list.end(&mut cx2d);
            cx2d.end_pass(pass);
        };

        fn walk_widget(
            cx: &Cx,
            w: &WidgetRef,
            path: &str,
            out: &mut Vec<(String, Rect, bool, bool)>,
        ) {
            if let Some(pad) = w.borrow::<crate::widgets::TouchPad>() {
                let r = pad.area().rect(cx);
                out.push((path.to_owned(), r, pad.press_feedback, pad.pull_player));
                return;
            }
            w.children(&mut |id, child| {
                let sub = format!("{path}.{id}");
                walk_widget(cx, &child, &sub, out);
            });
        }

        let mut saw_queue_dj = false;
        for iface in [
            crate::state::MobileInterface::Monolith,
            crate::state::MobileInterface::Classic,
            crate::state::MobileInterface::LiquidGlass,
        ] {
            assert!(app.show_interface(&mut cx, iface));
            for route in [
                NavRoute::Home,
                NavRoute::Search,
                NavRoute::Library,
                NavRoute::Jam,
                NavRoute::Settings,
                NavRoute::Studio,
                NavRoute::Stats,
                NavRoute::Tree,
                NavRoute::Queue,
                NavRoute::DjMix,
                NavRoute::Equalizer,
                NavRoute::Profile,
            ] {
                app.navigate_with(&mut cx, route, NavTransition::Instant);
                draw_frame(&mut cx, &app, &pass, &mut draw_list);
                let mut found = Vec::new();
                walk_widget(&cx, &app.ui.widget(&cx, ids!(interface_host)), "root", &mut found);
                for (p, r, fb, pull) in &found {
                    if *fb && !*pull && (r.size.x > 0.0 || r.size.y > 0.0) {
                        assert!(
                            r.size.x.is_finite() && r.size.y.is_finite() && r.size.y < 240.0,
                            "oversized press_feedback TouchPad [{iface:?} {route:?}] {p}: {r:?}"
                        );
                    }
                    if iface == crate::state::MobileInterface::Monolith
                        && route == NavRoute::Queue
                        && p.contains("btn_queue_dj.press_pad")
                    {
                        saw_queue_dj = true;
                        assert!(
                            r.size.x >= 24.0 && r.size.y >= 24.0,
                            "btn_queue_dj.press_pad should have non-zero hit rect, got {r:?}"
                        );
                    }
                }
            }
            let assert_bounded = |cx: &Cx, app: &App, tag: &str| {
                let mut found = Vec::new();
                walk_widget(cx, &app.ui.widget(cx, ids!(interface_host)), "root", &mut found);
                for (p, r, fb, pull) in &found {
                    if *fb && !*pull && (r.size.x > 0.0 || r.size.y > 0.0) {
                        assert!(
                            r.size.x.is_finite() && r.size.y.is_finite() && r.size.y < 240.0,
                            "oversized press_feedback TouchPad [{iface:?} {tag}] {p}: {r:?}"
                        );
                    }
                    if p.contains("player_shade")
                        || p.contains("actions_scrim")
                        || p.contains("choice_scrim")
                        || p.contains("connect_scrim")
                    {
                        assert!(!*fb, "scrim {p} must have press_feedback=false");
                    }
                }
            };

            // Detail sub-screens: album/playlist detail, artist detail (popular & all-releases), queue form/played
            let sample_track = Track {
                id: "t-audit".into(),
                title: "Audit Track".into(),
                duration_ms: 210_000,
                available: true,
                ..Default::default()
            };
            app.state.opened_playlist = Some(OpenedCollection {
                title: "Audit Album".into(),
                kind_label: "АЛЬБОМ".into(),
                subtitle: Some("Artist · 2026".into()),
                cover_url: None,
                tracks: vec![sample_track.clone()],
            });
            app.navigate_with(&mut cx, NavRoute::Library, NavTransition::Instant);
            draw_frame(&mut cx, &app, &pass, &mut draw_list);
            assert_bounded(&cx, &app, "Library:opened_playlist");
            app.state.opened_playlist = None;

            app.state.opened_artist = Some(ArtistBriefInfo {
                artist: noctune_api::Artist {
                    id: "a-audit".into(),
                    name: "Audit Artist".into(),
                    ..Default::default()
                },
                albums: vec![Album {
                    id: "alb-audit".into(),
                    title: "Audit Release".into(),
                    ..Default::default()
                }],
                popular_tracks: vec![sample_track],
                ..Default::default()
            });
            for all_releases in [false, true] {
                app.state.artist_show_all_releases = all_releases;
                app.navigate_with(&mut cx, NavRoute::Library, NavTransition::Instant);
                draw_frame(&mut cx, &app, &pass, &mut draw_list);
                assert_bounded(&cx, &app, "Library:opened_artist");
            }
            app.state.opened_artist = None;
            app.state.artist_show_all_releases = false;

            app.state.queue_form_open = true;
            app.ui.view(&mut cx, ids!(queue_form)).set_visible(&mut cx, true);
            app.navigate_with(&mut cx, NavRoute::Queue, NavTransition::Instant);
            draw_frame(&mut cx, &app, &pass, &mut draw_list);
            assert_bounded(&cx, &app, "Queue:form_open");
            app.state.queue_form_open = false;
            app.ui.view(&mut cx, ids!(queue_form)).set_visible(&mut cx, false);

            // Overlays: NowPlaying (cover + lyrics), TrackActions, ChoiceSheet, AuthOverlay (welcome + login)
            for lyrics_open in [false, true] {
                app.state.now_playing_open = true;
                app.state.lyrics_open = lyrics_open;
                screens::player::sync(&app.ui, &mut cx, &app.state, None);
                draw_frame(&mut cx, &app, &pass, &mut draw_list);
                assert_bounded(&cx, &app, if lyrics_open { "NowPlaying:lyrics" } else { "NowPlaying:cover" });
                let play_pad_radius = app
                    .ui
                    .widget(&cx, ids!(btn_np_play.press_pad))
                    .borrow::<crate::widgets::TouchPad>()
                    .expect("btn_np_play.press_pad must be TouchPad")
                    .radius;
                let expected_radius = match (iface, lyrics_open) {
                    (crate::state::MobileInterface::Monolith, false)
                    | (crate::state::MobileInterface::LiquidGlass, false) => 14.0,
                    (crate::state::MobileInterface::Monolith, true)
                    | (crate::state::MobileInterface::LiquidGlass, true) => 12.0,
                    (crate::state::MobileInterface::Classic, _) => 10.0,
                };
                assert!(
                    (play_pad_radius - expected_radius).abs() < 0.01,
                    "btn_np_play.press_pad.radius mismatch for {iface:?} lyrics={lyrics_open}: got {play_pad_radius}, expected {expected_radius}"
                );
            }
            app.state.now_playing_open = false;
            app.state.lyrics_open = false;

            app.ui.view(&mut cx, ids!(player_shade)).set_visible(&mut cx, true);
            app.ui.view(&mut cx, ids!(now_playing_overlay)).set_visible(&mut cx, true);
            app.ui.view(&mut cx, ids!(track_actions)).set_visible(&mut cx, true);
            app.ui.view(&mut cx, ids!(choice_sheet)).set_visible(&mut cx, true);
            screens::overlays::open_connect_sheet(
                &app.ui,
                &mut cx,
                &mut app.state,
                &mut app.sheet_driver,
                ConnectSheetMode::Devices,
                None,
            );
            draw_frame(&mut cx, &app, &pass, &mut draw_list);
            assert_bounded(&cx, &app, "Overlays");
            screens::overlays::close_connect_sheet(
                &app.ui,
                &mut cx,
                &mut app.state,
                &mut app.sheet_driver,
            );
            app.ui.view(&mut cx, ids!(player_shade)).set_visible(&mut cx, false);
            app.ui.view(&mut cx, ids!(now_playing_overlay)).set_visible(&mut cx, false);
            app.ui.view(&mut cx, ids!(track_actions)).set_visible(&mut cx, false);
            app.ui.view(&mut cx, ids!(choice_sheet)).set_visible(&mut cx, false);

            for pick_style in [true, false] {
                app.state.auth_visible = true;
                app.state.auth_pick_style = pick_style;
                app.state.auth_dismissible = true;
                screens::overlays::sync_auth_overlay(&app.ui, &mut cx, &app.state);
                draw_frame(&mut cx, &app, &pass, &mut draw_list);
                assert_bounded(
                    &cx,
                    &app,
                    if pick_style {
                        "AuthOverlay:welcome"
                    } else {
                        "AuthOverlay:login"
                    },
                );
            }
            app.state.auth_visible = false;
            app.state.auth_pick_style = false;
            screens::overlays::sync_auth_overlay(&app.ui, &mut cx, &app.state);
        }
        assert!(saw_queue_dj, "expected to audit Monolith btn_queue_dj.press_pad");
    }

    #[test]
    fn uncensor_ui_controls_and_choice_sheets_work_in_both_monolith_and_classic() {
        let _guard = snapshot_test_guard();
        render_snapshot().write().reduce_motion = true;
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        let size = dvec2(390.0, 844.0);
        cx.display_context.screen_size = size;
        let mut app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            App::script_from_value(vm, value)
        });

        let track = Track {
            id: "t-42".into(),
            title: "Starboy (Clean)".into(),
            duration_ms: 230_000,
            available: true,
            artists: vec![noctune_api::Artist {
                id: "a1".into(),
                name: "The Weeknd".into(),
                ..Default::default()
            }],
            content_warning: Some("clean".into()),
            ..Default::default()
        };
        let mut ui_st = noctune_core::PlayerUiState::default();
        ui_st.settings.modules.prefer_original_tracks = true;
        ui_st
            .settings
            .modules
            .uncensor_manifest_urls
            .push(noctune_core::uncensor::KNOWN_UNCENSOR_MANIFESTS[0].url.into());
        ui_st.uncensor_manifest_count = 3300;
        ui_st.current_track = Some(track.clone());
        ui_st.queue.push(track.clone());

        // Verify list subtitle projection with manual override -> revert
        ui_st
            .settings
            .modules
            .uncensor_track_overrides
            .insert("t-42".into(), "t-99".into());
        ui_st
            .settings
            .modules
            .uncensor_track_override_labels
            .insert("t-42".into(), "[E] Starboy".into());
        app.state.rebuild_lists(&ui_st);
        assert_eq!(
            render_snapshot().read().queue_entries[0].subtitle,
            "The Weeknd · Explicit"
        );
        ui_st.settings.modules.uncensor_track_overrides.remove("t-42");
        ui_st
            .settings
            .modules
            .local_audio_overrides
            .insert("t-42".into(), "/tmp/starboy.flac".into());
        app.state.rebuild_lists(&ui_st);
        assert_eq!(
            render_snapshot().read().queue_entries[0].subtitle,
            "The Weeknd · Локальный"
        );

        let pass = DrawPass::new(&mut cx);
        let mut draw_list = DrawList2d::new(&mut cx);
        let draw_frame = |cx: &mut Cx, app: &App, pass: &DrawPass, list: &mut DrawList2d, sz: DVec2| {
            cx.display_context.screen_size = sz;
            pass.set_size(cx, sz);
            let event = DrawEvent::default();
            let mut draw = CxDraw::new(cx, &event);
            let mut cx2d = Cx2d::new(&mut draw);
            cx2d.begin_pass(pass, None);
            list.begin_always(&mut cx2d);
            cx2d.begin_root_turtle(sz, Layout::flow_down());
            let host = app.ui.widget(&cx2d, ids!(interface_host));
            let _ = host.draw_walk(&mut cx2d, &mut Scope::empty(), Walk::fixed(sz.x, sz.y));
            cx2d.end_pass_sized_turtle();
            list.end(&mut cx2d);
            cx2d.end_pass(pass);
        };

        for iface in [
            crate::state::MobileInterface::Monolith,
            crate::state::MobileInterface::Classic,
            crate::state::MobileInterface::LiquidGlass,
        ] {
            assert!(app.show_interface(&mut cx, iface));
            app.navigate_with(&mut cx, NavRoute::Settings, NavTransition::Instant);
            render_snapshot().write().reduce_motion = true;
            for id in [
                ids!(pref_uncensor) as &[LiveId],
                ids!(pref_uncensor_manifests),
                ids!(pref_local_audio_dir),
                ids!(pref_uncensor_overrides),
                ids!(uncensor_status_note),
                ids!(btn_track_uncensor),
                ids!(np_quality_label),
                ids!(np_source_label),
            ] {
                assert_ne!(
                    app.ui.widget(&cx, id).widget_uid(),
                    WidgetUid(0),
                    "Missing Uncensor widget {id:?} in {iface:?}"
                );
            }

            // Open and draw all Uncensor ChoiceSheets across narrow portrait, standard portrait,
            // and short landscape screens, asserting choice_list & choice_cancel remain visible.
            let long_dir = std::path::PathBuf::from(
                "/storage/emulated/0/Android/data/ru.nexys.ymrust/files/local_audio",
            );
            let sheets = [
                crate::uncensor_ui::build_manifest_choices(&ui_st),
                crate::uncensor_ui::build_manifest_confirm_choices(
                    "FkCensorData",
                    noctune_core::uncensor::KNOWN_UNCENSOR_MANIFESTS[0].url.into(),
                ),
                crate::uncensor_ui::build_local_dir_choices(&ui_st),
                crate::uncensor_ui::build_overrides_choices(&ui_st, 3),
                crate::uncensor_ui::build_track_versions_choices(&ui_st, &track, Ok(Vec::new())),
                crate::uncensor_ui::build_local_files_choices(
                    &ui_st,
                    &track,
                    &long_dir,
                    Vec::new(),
                    None,
                ),
            ];
            for vp in [dvec2(320.0, 568.0), dvec2(360.0, 640.0), dvec2(640.0, 360.0)] {
                cx.display_context.screen_size = vp;
                for (title, hint, options) in &sheets {
                    assert!(!options.is_empty(), "empty Uncensor choice sheet: {title}");
                    screens::overlays::open_choices(
                        &app.ui,
                        &mut cx,
                        &mut app.state,
                        &mut app.sheet_driver,
                        title,
                        hint,
                        options.clone(),
                    );
                    assert!(app.state.choice_open);
                    draw_frame(&mut cx, &app, &pass, &mut draw_list, vp);
                    let scrim_rect = app.ui.widget(&cx, ids!(choice_scrim)).area().rect(&cx);
                    let panel_rect = app.ui.widget(&cx, ids!(choice_panel)).area().rect(&cx);
                    let list_rect = app.ui.widget(&cx, ids!(choice_list)).area().rect(&cx);
                    let cancel_rect = app.ui.widget(&cx, ids!(choice_cancel)).area().rect(&cx);
                    assert!(
                        list_rect.size.y >= 48.0,
                        "[{iface:?} {vp:?}] choice_list collapsed ({list_rect:?}, panel={panel_rect:?}, scrim={scrim_rect:?}) on sheet '{title}'"
                    );
                    assert!(
                        cancel_rect.pos.y + cancel_rect.size.y <= vp.y + 1.0,
                        "[{iface:?} {vp:?}] choice_cancel clipped off-screen (cancel={cancel_rect:?}, list={list_rect:?}, panel={panel_rect:?}, scrim={scrim_rect:?}) on sheet '{title}'"
                    );
                    screens::overlays::close_choices(
                        &app.ui,
                        &mut cx,
                        &mut app.state,
                        &mut app.sheet_driver,
                    );
                }

                // Verify TrackActionsSheet stays inside viewport (even on 320x568 and 640x360)
                app.ui.view(&mut cx, ids!(btn_remove_entry)).set_visible(&mut cx, true);
                app.ui.view(&mut cx, ids!(track_actions)).set_visible(&mut cx, true);
                let panel = app.ui.widget(&cx, ids!(track_actions_panel));
                let mut walk = panel.walk(&mut cx);
                walk.height = Size::Fixed((vp.y - 24.0).min(560.0));
                screens::set_panel_walk(&app.ui, &mut cx, ids!(track_actions_panel), walk);
                draw_frame(&mut cx, &app, &pass, &mut draw_list, vp);
                let panel_rect = app.ui.widget(&cx, ids!(track_actions_panel)).area().rect(&cx);
                let back_rect = app.ui.widget(&cx, ids!(btn_actions_back)).area().rect(&cx);
                assert!(
                    panel_rect.pos.y >= -1.0 && panel_rect.pos.y + panel_rect.size.y <= vp.y + 1.0,
                    "[{iface:?} {vp:?}] track_actions_panel overflowed viewport: {panel_rect:?}"
                );
                assert!(
                    back_rect.pos.y + back_rect.size.y <= vp.y + 1.0,
                    "[{iface:?} {vp:?}] btn_actions_back clipped off-screen: {back_rect:?}"
                );
                app.ui.view(&mut cx, ids!(track_actions)).set_visible(&mut cx, false);
            }

            // Verify NowPlaying top bar with long quality + uncensor badge never pushes np_eq /
            // btn_np_more off-screen on a 320px narrow phone.
            let narrow = dvec2(320.0, 568.0);
            app.ui
                .label(&mut cx, ids!(np_quality_label))
                .set_text(&mut cx, "FLAC 24/96 · Б/Ц");
            app.ui
                .label(&mut cx, ids!(np_source_label))
                .set_text(&mut cx, "МОЯ ВОЛНА · БЕЗ ЦЕНЗУРЫ");
            app.ui.view(&mut cx, ids!(player_shade)).set_visible(&mut cx, true);
            app.ui.view(&mut cx, ids!(now_playing_overlay)).set_visible(&mut cx, true);
            draw_frame(&mut cx, &app, &pass, &mut draw_list, narrow);
            let eq_rect = app.ui.widget(&cx, ids!(np_eq)).area().rect(&cx);
            assert!(
                eq_rect.size.x > 0.0 && eq_rect.pos.x + eq_rect.size.x <= narrow.x + 1.0,
                "[{iface:?}] np_eq pushed off 320px screen: {eq_rect:?}"
            );
            let more_rect = app.ui.widget(&cx, ids!(btn_np_more)).area().rect(&cx);
            assert!(
                more_rect.size.x > 0.0 && more_rect.pos.x + more_rect.size.x <= narrow.x + 1.0,
                "[{iface:?}] btn_np_more pushed off 320px screen: {more_rect:?}"
            );
            app.ui.view(&mut cx, ids!(now_playing_overlay)).set_visible(&mut cx, false);
            app.ui.view(&mut cx, ids!(player_shade)).set_visible(&mut cx, false);
        }

        // Verify disconnected background receivers clear cleanly instead of leaking tick timer.
        let (tx_s, rx_s) = mpsc::channel::<UncensorSearchOutcome>();
        let (tx_l, rx_l) = mpsc::channel::<LocalScanOutcome>();
        drop(tx_s);
        drop(tx_l);
        app.uncensor_search_rx = Some(rx_s);
        app.local_scan_rx = Some(rx_l);
        assert!(app.needs_active_tick());
        app.poll_uncensor_tasks(&mut cx);
        assert!(app.uncensor_search_rx.is_none());
        assert!(app.local_scan_rx.is_none());
        assert!(!app.needs_active_tick());
    }

    #[test]
    fn covers_lru_decode_errors_deck_invariance_and_polish_regressions() {
        use makepad_widgets::makepad_draw::cx_draw::CxDraw;
        use makepad_widgets::makepad_draw::image_cache::ImageError;
        use std::cell::RefCell;

        let _guard = snapshot_test_guard();
        render_snapshot().write().clear_cover_paths();
        render_snapshot().write().reduce_motion = true;
        render_snapshot().write().current_track_id = Some("t-deck".into());

        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        let size = dvec2(390.0, 844.0);
        cx.display_context.screen_size = size;
        let mut app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            App::script_from_value(vm, value)
        });

        let pass = DrawPass::new(&mut cx);
        let mut draw_list = DrawList2d::new(&mut cx);
        let draw_frame = |cx: &mut Cx, app: &App, pass: &DrawPass, list: &mut DrawList2d| {
            pass.set_size(cx, size);
            let event = DrawEvent::default();
            let mut draw = CxDraw::new(cx, &event);
            let mut cx2d = Cx2d::new(&mut draw);
            cx2d.begin_pass(pass, None);
            list.begin_always(&mut cx2d);
            cx2d.begin_root_turtle(size, Layout::flow_down());
            let host = app.ui.widget(&cx2d, ids!(interface_host));
            let _ = host.draw_walk(&mut cx2d, &mut Scope::empty(), Walk::fixed(size.x, size.y));
            cx2d.end_pass_sized_turtle();
            list.end(&mut cx2d);
            cx2d.end_pass(pass);
        };

        // 1. Block 2: LRU budget synchronization and zero SHA-256 alphabetical inversion
        assert_eq!(image_cache_limit(), MAX_IMAGE_CACHE_COVERS);
        if !cx.has_global::<ImageCache>() {
            cx.set_global(ImageCache::new());
        }
        app.trim_image_cache_and_covers(&mut cx, true);
        let limit = image_cache_limit();
        // Older untracked cover whose name sorts LAST alphabetically must be evicted FIRST
        let untracked_old = PathBuf::from("/tmp/zzzz_untracked_old_cover.jpg");
        let tex_untracked = Texture::new(&mut cx);
        cx.get_global::<ImageCache>()
            .insert_loaded(untracked_old.clone(), tex_untracked);
        // Evicted-from-snapshot path must also be drained and evicted from Makepad ImageCache
        let snap_evicted = PathBuf::from("/tmp/zzzz_evicted_from_snap.jpg");
        let tex_evicted = Texture::new(&mut cx);
        cx.get_global::<ImageCache>()
            .insert_loaded(snap_evicted.clone(), tex_evicted);
        render_snapshot()
            .write()
            .evicted_cover_paths
            .push(snap_evicted.clone());

        let mut tracked_paths = Vec::new();
        for i in 0..limit {
            let p = PathBuf::from(format!("/tmp/0000_tracked_cover_{i:03}.jpg"));
            let tex = Texture::new(&mut cx);
            cx.get_global::<ImageCache>()
                .insert_loaded(p.clone(), tex);
            render_snapshot().write().record_recent_cover_path(p.clone());
            tracked_paths.push(p);
        }
        // Re-touch tracked_paths[0] so it moves to the MRU tail and survives eviction
        render_snapshot()
            .write()
            .record_recent_cover_path(tracked_paths[0].clone());
        let newest = PathBuf::from("/tmp/0001_brand_new_visible.jpg");
        let tex_newest = Texture::new(&mut cx);
        cx.get_global::<ImageCache>()
            .insert_loaded(newest.clone(), tex_newest);
        render_snapshot()
            .write()
            .record_recent_cover_path(newest.clone());

        app.enforce_image_cache_budget(&mut cx);
        let cache = cx.get_global::<ImageCache>();
        assert_eq!(cache.map.len(), limit);
        assert!(
            !cache.map.contains_key(&snap_evicted),
            "evicted_cover_paths must be evicted from ImageCache"
        );
        assert!(
            !cache.map.contains_key(&untracked_old),
            "untracked old entry must be evicted first regardless of alphabetical path order"
        );
        assert!(
            cache.map.contains_key(&tracked_paths[0]),
            "re-touched cover must stay in ImageCache (real LRU order)"
        );
        assert!(
            cache.map.contains_key(&newest),
            "most recently viewed cover must stay in ImageCache"
        );
        assert!(
            !cache.map.contains_key(&tracked_paths[1]),
            "oldest untouched tracked cover should be evicted next"
        );

        // 2. Block 3: AsyncImageLoad Err must NOT `.take()` result, must clear snapshot + restore placeholders
        assert!(app.show_interface(&mut cx, crate::state::MobileInterface::Monolith));
        let corrupt_url = "https://example.com/corrupt_bauble.jpg".to_owned();
        let corrupt_path = PathBuf::from("/tmp/corrupt_bauble.jpg");
        render_snapshot()
            .write()
            .insert_cover_path(corrupt_url.clone(), corrupt_path.clone());
        app.state.tree_artists = vec![noctune_core::HolidayTreeArtist {
            artist_id: "art-1".into(),
            name: "Кино".into(),
            cover_url: Some(corrupt_url.clone()),
            plays: 10,
            from_history: true,
        }];
        app.ui
            .widget(&mut cx, ids!(tree_ball_0.portrait))
            .set_visible(&mut cx, true);
        app.player_driver.carousel_artwork = Some(corrupt_path.clone());
        let actions = cx.capture_actions(|cx| {
            cx.action(AsyncImageLoad {
                image_path: corrupt_path.clone(),
                result: RefCell::new(Some(Err(ImageError::EmptyData))),
            });
        });
        app.handle_actions(&mut cx, &actions);
        let still_present = actions
            .iter()
            .filter_map(|a| a.downcast_ref::<AsyncImageLoad>())
            .all(|l| l.result.borrow().is_some());
        assert!(
            still_present,
            "handle_actions MUST NOT call .take() on AsyncImageLoad.result"
        );
        // Now forward the same Event::Actions to the UI tree and verify Makepad's Image consumes it cleanly.
        app.ui
            .handle_event(&mut cx, &Event::Actions(actions), &mut Scope::empty());
        assert!(
            !render_snapshot().read().cover_paths.contains_key(&corrupt_url),
            "corrupt cover path must be removed from render_snapshot().cover_paths"
        );
        assert!(
            app.player_driver.carousel_artwork.is_none(),
            "failed carousel cover path must be cleared"
        );
        assert!(
            !app.ui.widget(&cx, ids!(tree_ball_0.portrait)).visible(),
            "failed tree portrait must hide so initials/fallback show"
        );
        assert_eq!(
            render_snapshot()
                .read()
                .cover_decode_retries
                .get(&corrupt_url)
                .map(|r| (r.failures, r.retries_issued)),
            Some((1, 1))
        );

        // 3. Block 5: Overlay deck keeps `content_area` height strictly invariant across ALL routes in both skins
        for iface in [
            crate::state::MobileInterface::Monolith,
            crate::state::MobileInterface::Classic,
            crate::state::MobileInterface::LiquidGlass,
        ] {
            assert!(app.show_interface(&mut cx, iface));
            app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);
            draw_frame(&mut cx, &app, &pass, &mut draw_list);
            let h_home = app.ui.widget(&cx, ids!(content_area)).area().rect(&cx).size.y;
            assert!(h_home > 700.0, "expected full-height content_area in {iface:?}, got {h_home}");

            for route in [NavRoute::Stats, NavRoute::Queue, NavRoute::DjMix, NavRoute::Studio, NavRoute::Home] {
                app.navigate_with(&mut cx, route, NavTransition::Instant);
                draw_frame(&mut cx, &app, &pass, &mut draw_list);
                let h_now = app.ui.widget(&cx, ids!(content_area)).area().rect(&cx).size.y;
                assert!(
                    (h_now - h_home).abs() < 0.01,
                    "content_area height jumped in {iface:?} on {route:?}: home={h_home}, now={h_now}"
                );
            }
            if iface == crate::state::MobileInterface::Monolith {
                app.navigate_with(&mut cx, NavRoute::Queue, NavTransition::Instant);
                assert!(!app.ui.view(&mut cx, ids!(monolith_deck)).visible());
                assert_eq!(
                    app.ui.view(&mut cx, ids!(page_queue)).borrow().unwrap().layout.padding.bottom,
                    0.0
                );
                assert_eq!(
                    app.ui.view(&mut cx, ids!(page_home)).borrow().unwrap().layout.padding.bottom,
                    106.0
                );
                assert_eq!(
                    app.ui.view(&mut cx, ids!(page_stats)).borrow().unwrap().layout.padding.bottom,
                    51.0
                );
            } else if iface == crate::state::MobileInterface::LiquidGlass {
                app.navigate_with(&mut cx, NavRoute::Queue, NavTransition::Instant);
                assert!(!screens::panel_visible(&app.ui, &mut cx, ids!(liquid_glass_deck)));
                assert_eq!(
                    app.ui.view(&mut cx, ids!(page_queue)).borrow().unwrap().layout.padding.bottom,
                    0.0
                );
                // Full-height scroll-under glass: outer page padding.bottom is 0.0 while inner
                // scrollers & PortalList bottom spacers reserve the floating dock clearance.
                assert_eq!(
                    app.ui.view(&mut cx, ids!(page_home)).borrow().unwrap().layout.padding.bottom,
                    0.0
                );
                assert_eq!(
                    app.ui.view(&mut cx, ids!(page_stats)).borrow().unwrap().layout.padding.bottom,
                    0.0
                );
                assert_eq!(
                    app.ui.view(&mut cx, ids!(stats_scroll_body)).borrow().unwrap().layout.padding.bottom,
                    133.0
                );
                assert_eq!(
                    crate::widgets::lists::list_bottom_spacer(&app.ui, &cx, ids!(search_list)),
                    133.0
                );
                assert_eq!(
                    crate::widgets::lists::list_bottom_spacer(&app.ui, &cx, ids!(library_list)),
                    133.0
                );
            } else {
                app.navigate_with(&mut cx, NavRoute::Queue, NavTransition::Instant);
                assert_eq!(
                    app.ui.view(&mut cx, ids!(page_queue)).borrow().unwrap().layout.padding.bottom,
                    56.0
                );
                assert_eq!(
                    app.ui.view(&mut cx, ids!(page_home)).borrow().unwrap().layout.padding.bottom,
                    118.0
                );
            }
        }

        // 4. Block 6: Cached Stats report is preserved on revisit instead of wiping into set_loading
        assert!(app.show_interface(&mut cx, crate::state::MobileInterface::Monolith));
        let cached_report = noctune_core::ListeningStatsReport {
            total_plays: 42,
            total_skips: 3,
            total_hours: 12.5,
            completion_pct: 91,
            ..Default::default()
        };
        app.state.stats_days = Some(7);
        app.state.stats_cache = Some((Some(7), cached_report.clone()));
        screens::stats::render_report(&app.ui, &mut cx, &cached_report);
        app.state.stats_rendered = true;
        app.request_stats(&mut cx, Some(7));
        assert_eq!(app.ui.label(&mut cx, ids!(stats_hours)).text(), "12,5 ч");
        assert!(app.ui.view(&mut cx, ids!(stats_rankings)).visible());

        // 5. Block 8 A1 & A4 & A7: np_stage_wrap edge_zone_dp, ChoiceList mini-previews, first-run accent guard
        screens::sync_route_stage_config(&app.ui, &mut cx, &app.state);
        assert_eq!(
            app.ui
                .route_stage(&cx, ids!(np_stage_wrap))
                .borrow()
                .unwrap()
                .edge_zone_dp,
            screens::NP_STAGE_EDGE_ZONE_DP
        );

        // A4: Draw InterfaceOption + Background/Accent ShadeOption mini-previews cleanly
        screens::overlays::open_choices(
            &app.ui,
            &mut cx,
            &mut app.state,
            &mut app.sheet_driver,
            "Оформление",
            "",
            vec![
                ChoiceEntry::new(
                    ChoiceValue::Interface(crate::state::MobileInterface::Monolith),
                    "Monolith",
                    true,
                ),
                ChoiceEntry::new(
                    ChoiceValue::Interface(crate::state::MobileInterface::Classic),
                    "Классический",
                    false,
                ),
                ChoiceEntry::new(ChoiceValue::Background("midnight"), "Полночь", false),
                ChoiceEntry::new(ChoiceValue::Accent("crimson"), "Рубин", false),
            ],
        );
        draw_frame(&mut cx, &app, &pass, &mut draw_list);
        screens::overlays::close_choices(&app.ui, &mut cx, &mut app.state, &mut app.sheet_driver);

        // A7: First-run Monolith defaults only replace default "gold" accent with "amber"
        let mut fresh_defaults = noctune_cache::AppSettings::default();
        assert_eq!(fresh_defaults.theme_accent, "gold");
        apply_first_run_monolith_defaults(&mut fresh_defaults);
        assert_eq!(
            fresh_defaults.mobile_interface,
            crate::state::MobileInterface::Monolith
        );
        assert_eq!(fresh_defaults.theme_accent, "amber");
        assert_eq!(fresh_defaults.theme_bg, "monolith");

        let mut custom_accent = noctune_cache::AppSettings::default();
        custom_accent.theme_accent = "crimson".to_owned();
        apply_first_run_monolith_defaults(&mut custom_accent);
        assert_eq!(
            custom_accent.mobile_interface,
            crate::state::MobileInterface::Monolith
        );
        assert_eq!(
            custom_accent.theme_accent, "crimson",
            "first-run migration must preserve non-default custom theme_accent"
        );

        render_snapshot().write().current_track_id = None;
        render_snapshot().write().reduce_motion = false;
    }

    #[test]
    fn url_and_content_uri_checks_handle_multibyte_utf8_without_panicking() {
        for non_url in ["привет!", "Музыка/трек", "абвг", "", "ht"] {
            assert!(!App::is_http_url(non_url));
            assert!(!App::is_content_uri(non_url));
        }
        assert!(App::is_http_url("http://example.com/a.json"));
        assert!(App::is_http_url("HTTPS://example.com/a.json"));
        assert!(!App::is_http_url("file:///tmp/a.json"));
        assert!(App::is_content_uri("content://media/external/audio/media/42"));
        assert!(App::is_content_uri("  \"CONTENT://com.android.providers/doc\"  "));
        assert!(!App::is_content_uri("file:///sdcard/Music"));
    }

    #[test]
    fn connect_ui_widgets_and_sheets_render_in_both_monolith_and_classic() {
        let _guard = snapshot_test_guard();
        render_snapshot().write().reduce_motion = true;
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        let size = dvec2(390.0, 844.0);
        cx.display_context.screen_size = size;
        let mut app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            App::script_from_value(vm, value)
        });

        app.state.connect.enabled = true;
        app.state.connect.connected = true;
        app.state.connect.is_remote = true;
        app.state.connect.active_device_id = Some("desk-1".into());
        app.state.connect.active_device_name = "Рабочий ПК".into();
        app.state.connect.status_text = "В сети · 2 устройства".into();
        app.state.connect.active_volume = 0.58;
        app.state.connect.active_muted = false;
        app.state.connect.pairing_qr_uri = Some("noctune-connect://join?v=2&room=demo".into());
        app.state.connect.spake2_code = Some("ABCD-EFGH".into());
        app.state.connect.spake2_expires_at_ms = Some(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as i64
                + 180_000,
        );
        app.state.connect.devices = vec![
            crate::state::ConnectDeviceUiItem {
                device_id: "desk-1".into(),
                device_name: "Рабочий ПК".into(),
                device_kind: noctune_core::DeviceKind::Desktop,
                device_kind_label: "ПК",
                is_self: false,
                is_active: true,
                is_sleeping: false,
                volume: 0.58,
                muted: false,
            },
            crate::state::ConnectDeviceUiItem {
                device_id: "phone-1".into(),
                device_name: "Этот телефон".into(),
                device_kind: noctune_core::DeviceKind::Android,
                device_kind_label: "Телефон",
                is_self: true,
                is_active: false,
                is_sleeping: false,
                volume: 0.80,
                muted: false,
            },
            crate::state::ConnectDeviceUiItem {
                device_id: "spk-1".into(),
                device_name: "Спальня".into(),
                device_kind: noctune_core::DeviceKind::Speaker,
                device_kind_label: noctune_core::DeviceKind::Speaker.label_ru(),
                is_self: false,
                is_active: false,
                is_sleeping: false,
                volume: 0.70,
                muted: false,
            },
        ];
        app.state.connect.trusted_devices = vec![crate::state::TrustedDeviceUiItem {
            device_id: "desk-1".into(),
            device_name: "Рабочий ПК".into(),
            device_kind: noctune_core::DeviceKind::Desktop,
            device_kind_label: "ПК",
            is_self: false,
            fingerprint: "deadbe…beef".into(),
        }];

        let pass = DrawPass::new(&mut cx);
        let mut draw_list = DrawList2d::new(&mut cx);
        let draw_frame = |cx: &mut Cx, app: &App, pass: &DrawPass, list: &mut DrawList2d| {
            pass.set_size(cx, size);
            let event = DrawEvent::default();
            let mut draw = CxDraw::new(cx, &event);
            let mut cx2d = Cx2d::new(&mut draw);
            cx2d.begin_pass(pass, None);
            list.begin_always(&mut cx2d);
            cx2d.begin_root_turtle(size, Layout::flow_down());
            let host = app.ui.widget(&cx2d, ids!(interface_host));
            let _ = host.draw_walk(&mut cx2d, &mut Scope::empty(), Walk::fixed(size.x, size.y));
            cx2d.end_pass_sized_turtle();
            list.end(&mut cx2d);
            cx2d.end_pass(pass);
        };

        for iface in [
            crate::state::MobileInterface::Monolith,
            crate::state::MobileInterface::Classic,
            crate::state::MobileInterface::LiquidGlass,
        ] {
            assert!(app.show_interface(&mut cx, iface));
            app.navigate_with(&mut cx, NavRoute::Settings, NavTransition::Instant);
            screens::settings::sync(&app.ui, &mut cx, &app.state, None);
            app.state.now_playing_open = true;
            screens::player::sync(&app.ui, &mut cx, &app.state, None);
            draw_frame(&mut cx, &app, &pass, &mut draw_list);

            for id in [
                ids!(btn_mini_devices) as &[LiveId],
                ids!(btn_np_devices),
                ids!(np_remote_banner),
                ids!(btn_np_listen_here),
                ids!(pref_connect_enabled),
                ids!(pref_connect_name),
                ids!(pref_connect_mode),
                ids!(pref_connect_url),
                ids!(btn_connect_qr),
                ids!(btn_connect_code),
                ids!(btn_connect_show_qr),
                ids!(btn_connect_create_code),
                ids!(pref_connect_devices),
                ids!(connect_status_note),
            ] {
                assert_ne!(
                    app.ui.widget(&cx, id).widget_uid(),
                    WidgetUid(0),
                    "Missing Connect widget {id:?} in {iface:?}"
                );
            }
            app.state.connect.active_device_name = "   ".into();
            screens::player::sync(&app.ui, &mut cx, &app.state, None);
            assert!(app.ui.view(&cx, ids!(np_remote_banner)).visible());
            assert_eq!(
                app.ui.label(&cx, ids!(np_remote_label)).text(),
                "Играет на другом устройстве"
            );

            app.state.connect.active_device_name = "Рабочий ПК".into();
            screens::player::sync(&app.ui, &mut cx, &app.state, None);
            assert!(app.ui.view(&cx, ids!(np_remote_banner)).visible());
            assert!(app
                .ui
                .label(&cx, ids!(np_remote_label))
                .text()
                .contains("Рабочий ПК"));

            // Single-dispatch invariant: tapping Show QR / Create Code in Settings must NOT
            // additionally emit OpenConnectSheet (which would double-call generate/create).
            let show_qr_pad = app.ui.widget(&cx, ids!(btn_connect_show_qr.press_pad)).widget_uid();
            let qr_actions = cx.capture_actions(|cx| {
                cx.widget_action(show_qr_pad, crate::widgets::touch_pad::TouchAction::Tap);
            });
            let dispatched_qr =
                screens::settings::handle_actions(&app.ui, &mut cx, &qr_actions, &mut app.state);
            assert_eq!(dispatched_qr.len(), 1);
            assert!(matches!(dispatched_qr[0], UiAction::ConnectGenerateQr));

            let create_code_pad = app
                .ui
                .widget(&cx, ids!(btn_connect_create_code.press_pad))
                .widget_uid();
            let code_actions = cx.capture_actions(|cx| {
                cx.widget_action(
                    create_code_pad,
                    crate::widgets::touch_pad::TouchAction::Tap,
                );
            });
            let dispatched_code =
                screens::settings::handle_actions(&app.ui, &mut cx, &code_actions, &mut app.state);
            assert_eq!(dispatched_code.len(), 1);
            assert!(matches!(dispatched_code[0], UiAction::ConnectCreateCode));

            for mode in [
                ConnectSheetMode::Devices,
                ConnectSheetMode::ShowQr,
                ConnectSheetMode::CreateCode,
                ConnectSheetMode::JoinInput,
                ConnectSheetMode::EditDeviceName,
                ConnectSheetMode::EditPrivateUrl,
            ] {
                screens::overlays::open_connect_sheet(
                    &app.ui,
                    &mut cx,
                    &mut app.state,
                    &mut app.sheet_driver,
                    mode,
                    None,
                );
                draw_frame(&mut cx, &app, &pass, &mut draw_list);
                assert!(app.ui.view(&cx, ids!(connect_sheet)).visible());
                let panel_rect = app.ui.widget(&cx, ids!(connect_panel)).area().rect(&cx);
                assert!(
                    panel_rect.size.x >= 280.0 && panel_rect.size.y >= 240.0,
                    "connect_panel rect too small for {iface:?} {mode:?}: {panel_rect:?}"
                );
                if mode == ConnectSheetMode::Devices {
                    let dev0 = app.ui.view(&cx, ids!(connect_dev_0));
                    let dev1 = app.ui.view(&cx, ids!(connect_dev_1));
                    let dev2 = app.ui.view(&cx, ids!(connect_dev_2));
                    assert!(dev0.visible());
                    assert!(dev1.visible());
                    assert!(dev2.visible());
                    assert!(!app.ui.view(&cx, ids!(connect_dev_3)).visible());
                    assert!(dev0.view(&cx, ids!(icon_default)).visible());
                    assert!(!dev0.view(&cx, ids!(icon_speaker)).visible());
                    assert!(!dev2.view(&cx, ids!(icon_default)).visible());
                    assert!(dev2.view(&cx, ids!(icon_speaker)).visible());
                    assert_eq!(dev2.label(&cx, ids!(meta)).text(), "Колонка · Перенести");
                }
            }
            screens::overlays::close_connect_sheet(
                &app.ui,
                &mut cx,
                &mut app.state,
                &mut app.sheet_driver,
            );
            app.state.now_playing_open = false;
        }
        render_snapshot().write().reduce_motion = false;
    }

    #[test]
    fn yt_settings_and_overlays_work_across_monolith_and_classic() {
        let _guard = snapshot_test_guard();
        render_snapshot().write().reduce_motion = true;
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        let size = dvec2(390.0, 844.0);
        cx.display_context.screen_size = size;
        let mut app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            App::script_from_value(vm, value)
        });
        let pass = DrawPass::new(&mut cx);
        let mut draw_list = DrawList2d::new(&mut cx);
        let draw_frame = |cx: &mut Cx, app: &App, pass: &DrawPass, list: &mut DrawList2d| {
            pass.set_size(cx, size);
            let event = DrawEvent::default();
            let mut draw = CxDraw::new(cx, &event);
            let mut cx2d = Cx2d::new(&mut draw);
            cx2d.begin_pass(pass, None);
            list.begin_always(&mut cx2d);
            cx2d.begin_root_turtle(size, Layout::flow_down());
            let host = app.ui.widget(&cx2d, ids!(interface_host));
            let _ = host.draw_walk(&mut cx2d, &mut Scope::empty(), Walk::fixed(size.x, size.y));
            cx2d.end_pass_sized_turtle();
            list.end(&mut cx2d);
            cx2d.end_pass(pass);
        };

        for iface in [
            crate::state::MobileInterface::Monolith,
            crate::state::MobileInterface::Classic,
            crate::state::MobileInterface::LiquidGlass,
        ] {
            assert!(app.show_interface(&mut cx, iface));
            app.navigate_with(&mut cx, NavRoute::Settings, NavTransition::Instant);
            app.state.yt_status_text = "YT: через SOCKS5".into();
            screens::settings::sync(&app.ui, &mut cx, &app.state, None);
            draw_frame(&mut cx, &app, &pass, &mut draw_list);

            for id in [
                ids!(pref_provider_mode) as &[LiveId],
                ids!(pref_yt_enabled),
                ids!(pref_yt_proxy),
                ids!(btn_yt_check),
                ids!(yt_status_note),
                ids!(pref_yt_lan_client),
                ids!(pref_yt_fallback),
                ids!(pref_yt_uncensor),
                ids!(pref_yt_unified_search),
                ids!(pref_yt_wave_mix),
                ids!(pref_yt_auth),
                ids!(pref_sync_yt_auth),
                ids!(btn_track_yt_versions),
                ids!(btn_auth_yt_only),
            ] {
                assert_ne!(
                    app.ui.widget(&cx, id).widget_uid(),
                    WidgetUid(0),
                    "Missing YT widget {id:?} in {iface:?}"
                );
            }

            let provider_mode_pad = app
                .ui
                .widget(&cx, ids!(pref_provider_mode.press_pad))
                .widget_uid();
            let provider_mode_actions = cx.capture_actions(|cx| {
                cx.widget_action(
                    provider_mode_pad,
                    crate::widgets::touch_pad::TouchAction::Tap,
                );
            });
            let dispatched_mode = screens::settings::handle_actions(
                &app.ui,
                &mut cx,
                &provider_mode_actions,
                &mut app.state,
            );
            assert_eq!(dispatched_mode.len(), 1);
            assert!(matches!(
                dispatched_mode[0],
                UiAction::OpenProviderModePicker
            ));

            app.dispatch_actions(&mut cx, dispatched_mode);
            assert!(app.ui.view(&cx, ids!(choice_sheet)).visible());
            assert_eq!(render_snapshot().read().choice_entries.len(), 3);
            screens::overlays::close_choices(
                &app.ui,
                &mut cx,
                &mut app.state,
                &mut app.sheet_driver,
            );

            app.state.auth_pick_style = false;
            screens::overlays::show_auth_overlay(&app.ui, &mut cx, &mut app.state, true, false);
            let auth_yt_pad = app
                .ui
                .widget(&cx, ids!(btn_auth_yt_only.press_pad))
                .widget_uid();
            let auth_yt_actions = cx.capture_actions(|cx| {
                cx.widget_action(auth_yt_pad, crate::widgets::touch_pad::TouchAction::Tap);
            });
            let dispatched_auth_yt = screens::overlays::handle_actions(
                &app.ui,
                &mut cx,
                &auth_yt_actions,
                &mut app.state,
            );
            assert_eq!(dispatched_auth_yt.len(), 1);
            assert!(matches!(
                dispatched_auth_yt[0],
                UiAction::SetProviderMode(noctune_cache::MusicProviderMode::YoutubeOnly)
            ));
            app.dispatch_actions(&mut cx, dispatched_auth_yt);
            assert_eq!(
                app.state.provider_mode,
                noctune_cache::MusicProviderMode::YoutubeOnly
            );
            assert!(!app.state.auth_visible);

            // In YoutubeOnly mode, account_card action opens YT account sheet and Home/Profile adapt.
            screens::settings::sync(&app.ui, &mut cx, &app.state, None);
            assert_eq!(app.ui.label(&cx, ids!(pref_provider_mode.value)).text(), "Только YT");
            assert_eq!(
                app.ui.label(&cx, ids!(account_label)).text(),
                "YouTube Music · Гость"
            );
            assert_eq!(
                app.ui.label(&cx, ids!(btn_account_action.label)).text(),
                "Войти в YT"
            );
            let account_action_pad = app
                .ui
                .widget(&cx, ids!(btn_account_action.press_pad))
                .widget_uid();
            let account_actions = cx.capture_actions(|cx| {
                cx.widget_action(
                    account_action_pad,
                    crate::widgets::touch_pad::TouchAction::Tap,
                );
            });
            let dispatched_acc = screens::settings::handle_actions(
                &app.ui,
                &mut cx,
                &account_actions,
                &mut app.state,
            );
            assert_eq!(dispatched_acc.len(), 1);
            assert!(matches!(dispatched_acc[0], UiAction::YtOpenAuthSheet));

            screens::home::sync(&app.ui, &mut cx, &app.state, None);
            assert_eq!(
                app.ui.label(&cx, ids!(wave_title_lbl)).text(),
                "Волна YouTube Music"
            );

            screens::profile::sync(&app.ui, &mut cx, &app.state, None);
            assert_eq!(
                app.ui.label(&cx, ids!(prof_name)).text(),
                "YouTube Music · Гость"
            );
            assert!(!app.ui.view(&cx, ids!(prof_plus_card)).visible());

            app.state.provider_mode = noctune_cache::MusicProviderMode::YandexOnly;
            screens::home::sync(&app.ui, &mut cx, &app.state, None);
            assert_eq!(app.ui.label(&cx, ids!(wave_title_lbl)).text(), "Моя волна");
            assert!(!app.ui.label(&cx, ids!(wave_sub_lbl)).text().contains("YT"));

            app.state.provider_mode = noctune_cache::MusicProviderMode::Hybrid;
            render_snapshot().write().provider_mode = noctune_cache::MusicProviderMode::Hybrid;
            screens::settings::sync(&app.ui, &mut cx, &app.state, None);

            let yt_sync_pad = app.ui.widget(&cx, ids!(pref_sync_yt_auth.press_pad)).widget_uid();
            let yt_sync_actions = cx.capture_actions(|cx| {
                cx.widget_action(yt_sync_pad, crate::widgets::touch_pad::TouchAction::Tap);
            });
            let dispatched_sync = screens::settings::handle_actions(
                &app.ui,
                &mut cx,
                &yt_sync_actions,
                &mut app.state,
            );
            assert_eq!(dispatched_sync.len(), 1);
            assert!(matches!(dispatched_sync[0], UiAction::ToggleCloudSyncYtAuth));

            let yt_check_pad = app.ui.widget(&cx, ids!(btn_yt_check.press_pad)).widget_uid();
            let check_actions = cx.capture_actions(|cx| {
                cx.widget_action(yt_check_pad, crate::widgets::touch_pad::TouchAction::Tap);
            });
            let dispatched =
                screens::settings::handle_actions(&app.ui, &mut cx, &check_actions, &mut app.state);
            assert_eq!(dispatched.len(), 1);
            assert!(matches!(dispatched[0], UiAction::YtCheckConnection));

            screens::overlays::open_yt_input_sheet(
                &app.ui,
                &mut cx,
                &mut app.state,
                &mut app.sheet_driver,
                YtInputModalKind::ImportPlaylist,
                "https://music.youtube.com/playlist?list=PL123",
            );
            draw_frame(&mut cx, &app, &pass, &mut draw_list);
            assert!(app.ui.view(&cx, ids!(choice_sheet)).visible());
            assert!(app.ui.view(&cx, ids!(yt_input_box)).visible());
            assert!(app.ui.widget(&cx, ids!(choice_panel)).area().rect(&cx).size.y >= 200.0);
            assert_eq!(
                screens::overlays::yt_input_text(&app.ui, &cx),
                "https://music.youtube.com/playlist?list=PL123"
            );
            screens::overlays::close_choices(
                &app.ui,
                &mut cx,
                &mut app.state,
                &mut app.sheet_driver,
            );
        }
        render_snapshot().write().reduce_motion = false;

        let base_track = Track {
            id: "100".into(),
            title: "Original".into(),
            ..Default::default()
        };
        let versions = vec![noctune_core::YtTrack {
            video_id: "vid123".into(),
            title: "Original (Live)".into(),
            artists: vec![noctune_ytmusic::YtArtistRef {
                browse_id: None,
                name: "Artist".into(),
            }],
            duration_secs: Some(215),
            category: noctune_core::YtTrackCategory::Live,
            ..Default::default()
        }];
        let (v_title, _, v_opts) =
            screens::overlays::build_yt_versions_choices(&base_track, &versions);
        assert!(v_title.contains("Original"));
        assert_eq!(v_opts.len(), 1);
        assert!(v_opts[0].label.contains("[Live]"));
        assert!(v_opts[0].label.contains("Artist"));

        let (_, _, unpinned_opts) =
            screens::overlays::build_yt_version_actions(&base_track, None, 0, &versions[0]);
        assert!(unpinned_opts
            .iter()
            .any(|o| matches!(o.value, ChoiceValue::YtVersionPin(0))));

        let (_, _, pinned_opts) = screens::overlays::build_yt_version_actions(
            &base_track,
            Some("vid123"),
            0,
            &versions[0],
        );
        assert!(pinned_opts
            .iter()
            .any(|o| matches!(o.value, ChoiceValue::YtVersionUnpin(ref id) if id == "100")));
    }

    #[test]
    fn provider_mode_strict_visibility_and_copy_across_monolith_and_classic() {
        let _guard = snapshot_test_guard();
        render_snapshot().write().reduce_motion = true;
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        let size = dvec2(390.0, 844.0);
        cx.display_context.screen_size = size;
        let mut app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            App::script_from_value(vm, value)
        });

        for iface in [
            crate::state::MobileInterface::Monolith,
            crate::state::MobileInterface::Classic,
            crate::state::MobileInterface::LiquidGlass,
        ] {
            let is_classic = iface == crate::state::MobileInterface::Classic;
            assert!(app.show_interface(&mut cx, iface));

            // 1. Settings strict visibility in YoutubeOnly
            app.navigate_with(&mut cx, NavRoute::Settings, NavTransition::Instant);
            app.state.provider_mode = MusicProviderMode::YoutubeOnly;
            screens::settings::sync(&app.ui, &mut cx, &app.state, None);

            for hidden in [
                ids!(pref_quality) as &[LiveId],
                ids!(pref_adaptive_quality),
                ids!(settings_heading_uncensor),
                ids!(pref_uncensor),
                ids!(pref_uncensor_manifests),
                ids!(pref_local_audio_dir),
                ids!(pref_uncensor_overrides),
                ids!(uncensor_status_note),
                ids!(pref_ynison),
                ids!(pref_yt_enabled),
                ids!(pref_yt_fallback),
                ids!(pref_yt_uncensor),
                ids!(pref_yt_unified_search),
                ids!(pref_yt_wave_mix),
            ] {
                assert!(
                    !app.ui.widget(&cx, hidden).visible(),
                    "{hidden:?} must be hidden in YoutubeOnly ({iface:?})"
                );
            }
            for shown in [
                ids!(pref_sync_yt_auth) as &[LiveId],
                ids!(pref_yt_proxy),
                ids!(pref_yt_lan_client),
                ids!(pref_yt_auth),
                ids!(yt_check_wrap),
                ids!(btn_yt_check),
            ] {
                assert!(
                    app.ui.widget(&cx, shown).visible(),
                    "{shown:?} must be visible in YoutubeOnly ({iface:?})"
                );
            }
            if is_classic {
                for hidden_div in [
                    ids!(settings_div_0) as &[LiveId],
                    ids!(settings_div_audio_adapt),
                    ids!(settings_group_uncensor),
                    ids!(settings_div_9),
                    ids!(settings_div_yt_0),
                    ids!(settings_div_yt_2),
                    ids!(settings_div_yt_3),
                    ids!(settings_div_yt_4),
                    ids!(settings_div_yt_5),
                    ids!(device_info),
                ] {
                    assert!(
                        !app.ui.widget(&cx, hidden_div).visible(),
                        "Classic {hidden_div:?} must be hidden in YoutubeOnly"
                    );
                }
                for shown_div in [
                    ids!(settings_div_sync_3) as &[LiveId],
                    ids!(settings_div_yt_1),
                    ids!(settings_div_yt_6),
                ] {
                    assert!(
                        app.ui.widget(&cx, shown_div).visible(),
                        "Classic {shown_div:?} must be visible in YoutubeOnly"
                    );
                }
            }

            // 2. Settings strict visibility in YandexOnly
            app.state.provider_mode = MusicProviderMode::YandexOnly;
            screens::settings::sync(&app.ui, &mut cx, &app.state, None);

            for hidden in [
                ids!(pref_sync_yt_auth) as &[LiveId],
                ids!(pref_yt_proxy),
                ids!(pref_yt_lan_client),
                ids!(pref_yt_auth),
                ids!(yt_check_wrap),
                ids!(btn_yt_check),
                ids!(pref_yt_fallback),
                ids!(pref_yt_uncensor),
                ids!(pref_yt_unified_search),
                ids!(pref_yt_wave_mix),
            ] {
                assert!(
                    !app.ui.widget(&cx, hidden).visible(),
                    "{hidden:?} must be hidden in YandexOnly ({iface:?})"
                );
            }
            for shown in [
                ids!(pref_quality) as &[LiveId],
                ids!(pref_adaptive_quality),
                ids!(settings_heading_uncensor),
                ids!(pref_uncensor),
                ids!(pref_ynison),
                ids!(pref_yt_enabled),
            ] {
                assert!(
                    app.ui.widget(&cx, shown).visible(),
                    "{shown:?} must be visible in YandexOnly ({iface:?})"
                );
            }
            if is_classic {
                for hidden_div in [
                    ids!(settings_div_sync_3) as &[LiveId],
                    ids!(settings_div_yt_0),
                    ids!(settings_div_yt_1),
                    ids!(settings_div_yt_2),
                    ids!(settings_div_yt_3),
                    ids!(settings_div_yt_4),
                    ids!(settings_div_yt_5),
                    ids!(settings_div_yt_6),
                ] {
                    assert!(
                        !app.ui.widget(&cx, hidden_div).visible(),
                        "Classic {hidden_div:?} must be hidden in YandexOnly"
                    );
                }
            }

            // 3. Studio Neuro & Multivibe gating + restart copy
            app.navigate_with(&mut cx, NavRoute::Studio, NavTransition::Instant);
            app.state.studio.ai = false;
            app.state.provider_mode = MusicProviderMode::YoutubeOnly;
            screens::studio::sync(&app.ui, &mut cx, &app.state, None);
            assert!(!app.ui.label(&cx, ids!(neuro_title)).visible());
            assert!(!app.ui.view(&cx, ids!(gen_focus)).visible());
            if is_classic {
                assert!(!app.ui.label(&cx, ids!(rooms_title)).visible());
                assert!(!app.ui.view(&cx, ids!(room_create)).visible());
                assert_eq!(
                    app.ui.label(&cx, ids!(studio_restart.label)).text(),
                    "Сбросить волну YouTube"
                );
            } else {
                assert!(!app.ui.view(&cx, ids!(multivibe_card)).visible());
                assert_eq!(
                    app.ui.label(&cx, ids!(studio_restart.lbl)).text(),
                    "Сбросить волну YouTube"
                );
            }

            app.state.provider_mode = MusicProviderMode::Hybrid;
            screens::studio::sync(&app.ui, &mut cx, &app.state, None);
            assert!(app.ui.label(&cx, ids!(neuro_title)).visible());
            assert!(app.ui.view(&cx, ids!(gen_focus)).visible());
            if is_classic {
                assert!(app.ui.label(&cx, ids!(rooms_title)).visible());
                assert_eq!(
                    app.ui.label(&cx, ids!(studio_restart.label)).text(),
                    "Сбросить волну"
                );
            } else {
                assert!(app.ui.view(&cx, ids!(multivibe_card)).visible());
                assert_eq!(
                    app.ui.label(&cx, ids!(studio_restart.lbl)).text(),
                    "Сбросить волну"
                );
            }

            // 4. Library "YouTube · Плейлист по URL" gating
            app.navigate_with(&mut cx, NavRoute::Library, NavTransition::Instant);
            app.state.lib_sub = LibrarySubTab::Playlists;
            app.state.opened_playlist = None;
            app.state.opened_artist = None;
            app.state.folder = None;
            app.state.moving_playlist = None;
            app.state.provider_mode = MusicProviderMode::YandexOnly;
            screens::library::sync(&app.ui, &mut cx, &app.state, None);
            assert!(
                !app.ui.view(&cx, ids!(lib_playlists_actions)).visible(),
                "lib_playlists_actions must be hidden in YandexOnly ({iface:?})"
            );
            app.state.provider_mode = MusicProviderMode::YoutubeOnly;
            screens::library::sync(&app.ui, &mut cx, &app.state, None);
            assert!(
                app.ui.view(&cx, ids!(lib_playlists_actions)).visible(),
                "lib_playlists_actions must be visible in YoutubeOnly ({iface:?})"
            );

            // 5. Home: never leak FLAC in YoutubeOnly, relabel editorial & wave tune, show chart_tracks_section
            app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);
            {
                let mut snap = render_snapshot().write();
                snap.chart_tracks_title = "Quick Picks".into();
                snap.chart_track_cards = Arc::new(vec![crate::state::CardEntry {
                    title: "YT Track".into(),
                    subtitle: "YT Artist".into(),
                    cover_url: None,
                    action: EntryAction::PlayTrackInList {
                        tracks: Arc::new(Vec::new()),
                        index: 0,
                    },
                }]);
            }
            app.state.provider_mode = MusicProviderMode::YoutubeOnly;
            screens::home::sync(&app.ui, &mut cx, &app.state, None);
            assert_eq!(app.ui.label(&cx, ids!(home_quality_lbl)).text(), "YT");
            assert!(app.ui.view(&cx, ids!(chart_tracks_section)).visible());
            if is_classic {
                assert_eq!(
                    app.ui.label(&cx, ids!(home_title_chart_tracks)).text(),
                    "Quick Picks"
                );
                assert_eq!(
                    app.ui.label(&cx, ids!(home_title_editorial)).text(),
                    "Для вас · YouTube Music"
                );
            } else {
                assert_eq!(
                    app.ui.label(&cx, ids!(home_title_chart_tracks)).text(),
                    "QUICK PICKS"
                );
                assert_eq!(
                    app.ui.label(&cx, ids!(home_title_editorial)).text(),
                    "ДЛЯ ВАС · YOUTUBE MUSIC"
                );
                assert_eq!(
                    app.ui.label(&cx, ids!(btn_wave_tune.content.label)).text(),
                    "Настроить волну"
                );
            }

            // 6. Search header & placeholder adapt per provider mode
            app.navigate_with(&mut cx, NavRoute::Search, NavTransition::Instant);
            app.state.search_query = "daft punk".into();
            app.state.unified_search = Some(UnifiedSearchResponse {
                query: "daft punk".into(),
                tracks: Vec::new(),
                artists: Vec::new(),
                albums: Vec::new(),
                playlists: Vec::new(),
            });
            {
                let mut snap = render_snapshot().write();
                snap.search_in_progress = false;
                snap.search_has_response = true;
                snap.search_entries = Arc::new(vec![crate::state::ListEntry {
                    title: "One More Time".into(),
                    subtitle: "Daft Punk".into(),
                    meta: "5:20".into(),
                    is_ai: false,
                    cover_url: None,
                    is_liked: false,
                    can_like: true,
                    source_badge: Some("YT".into()),
                    alt_switch_action: None,
                    yt_versions_track: None,
                    action: EntryAction::PlayTrackInList {
                        tracks: Arc::new(Vec::new()),
                        index: 0,
                    },
                }]);
            }
            for (mode, expected_hdr, expected_ph) in [
                (
                    MusicProviderMode::YoutubeOnly,
                    "YOUTUBE MUSIC ПО ЗАПРОСУ «DAFT PUNK»",
                    "Поиск в YouTube Music",
                ),
                (
                    MusicProviderMode::Hybrid,
                    "YM + YT ПО ЗАПРОСУ «DAFT PUNK»",
                    "Трек, артист или альбом (ЯМ + YT)",
                ),
                (
                    MusicProviderMode::YandexOnly,
                    "НАЙДЕНО ПО ЗАПРОСУ «DAFT PUNK»",
                    "Трек, артист или альбом",
                ),
            ] {
                app.state.provider_mode = mode;
                screens::search::sync(&app.ui, &mut cx, &app.state, None);
                assert_eq!(
                    app.ui.label(&cx, ids!(search_status_label)).text(),
                    expected_hdr,
                    "Search header mismatch in {mode:?} ({iface:?})"
                );
                let ti = app.ui.text_input(&cx, ids!(search_field.input));
                assert_eq!(
                    ti.borrow().map(|t| t.empty_text().to_owned()),
                    Some(expected_ph.to_owned()),
                    "Search placeholder mismatch in {mode:?} ({iface:?})"
                );
            }

            // 7. AuthOverlay updated copy
            assert_eq!(
                app.ui.label(&cx, ids!(auth_kicker)).text(),
                "ЯНДЕКС МУЗЫКА · YOUTUBE MUSIC · FLAC · JAM"
            );
            assert!(app.ui.label(&cx, ids!(auth_desc)).text().contains("YouTube Music"));
        }

        // Home quality header helper never leaks FLAC in YoutubeOnly
        assert_eq!(
            screens::home::format_home_header_quality(
                "YT · OPUS 160",
                noctune_api::AudioQuality::Lossless,
                noctune_core::PlaybackOrigin::Yt,
                true,
                MusicProviderMode::YoutubeOnly,
            ),
            ("OPUS", false)
        );
        assert_eq!(
            screens::home::format_home_header_quality(
                "AAC 128",
                noctune_api::AudioQuality::Lossless,
                noctune_core::PlaybackOrigin::Yt,
                true,
                MusicProviderMode::YoutubeOnly,
            ),
            ("AAC", false)
        );
        assert_eq!(
            screens::home::format_home_header_quality(
                "FLAC 24/96",
                noctune_api::AudioQuality::Lossless,
                noctune_core::PlaybackOrigin::YmFlac,
                false,
                MusicProviderMode::YoutubeOnly,
            ),
            ("YT", false)
        );

        render_snapshot().write().provider_mode = MusicProviderMode::Hybrid;
        render_snapshot().write().reduce_motion = false;
    }

    #[test]
    fn yt_tracks_can_like_chart_shelf_and_playlist_subtitle_projection() {
        let _guard = snapshot_test_guard();
        let make_yt_track = |vid: &str, title: &str| Track {
            id: format!("yt:{vid}"),
            title: title.into(),
            duration_ms: 190_000,
            available: true,
            artists: vec![noctune_api::Artist {
                id: "yt:UC1".into(),
                name: "YT Artist".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let t1 = make_yt_track("abc1", "Quick Song 1");
        let t2 = make_yt_track("abc2", "Quick Song 2");
        let ym_t = Track {
            id: "12345".into(),
            title: "Quick Song 1".into(),
            duration_ms: 190_000,
            available: true,
            artists: vec![noctune_api::Artist {
                id: "99".into(),
                name: "YT Artist".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let empty_yt_pl = Playlist {
            kind: 7001,
            uid: 0,
            title: "Discover Mix".into(),
            track_count: 0,
            ..Default::default()
        };

        let mut st = noctune_core::PlayerUiState::default();
        st.settings.set_provider_mode(MusicProviderMode::YoutubeOnly);
        st.settings.wave_presets.push(noctune_cache::WavePreset {
            id: "preset-1".into(),
            name: "YM Preset".into(),
            seeds: vec!["mood:calm".into()],
            subtitle: String::new(),
            cover_url: None,
            session_id: None,
            saved_feedbacks: Vec::new(),
            incognito: false,
            ai_content_reduced: false,
        });
        st.playlists = vec![empty_yt_pl.clone()];
        st.offline_tracks = vec![(t1.clone(), 4 * 1_048_576)];
        st.history_tracks = vec![t2.clone()];
        st.queue = vec![t1.clone(), t2.clone()];
        st.liked_tracks = vec![t1.clone()];

        let dual_group = noctune_core::UnifiedTrackGroup {
            canonical_key: "yt artist::quick song 1".into(),
            ym_track: Some(ym_t),
            yt_track: Some(t1.clone()),
            default_source: noctune_core::TrackSource::YouTube {
                video_id: "abc1".into(),
            },
            selected_source: noctune_core::TrackSource::YouTube {
                video_id: "abc1".into(),
            },
            badge: "YT".into(),
        };

        let mut ms = MobileState::default();
        ms.provider_mode = MusicProviderMode::YoutubeOnly;
        ms.search_query = "quick".into();
        ms.search_filter = 0;
        ms.unified_search = Some(UnifiedSearchResponse {
            query: "quick".into(),
            tracks: vec![dual_group],
            artists: Vec::new(),
            albums: Vec::new(),
            playlists: vec![empty_yt_pl.clone()],
        });
        ms.landing = Some(noctune_api::LandingResponse {
            blocks: vec![
                noctune_api::LandingBlock {
                    id: "yt-home-tracks-0".into(),
                    block_type: "chart".into(),
                    title: "Quick Picks".into(),
                    entities: vec![
                        noctune_api::LandingEntity {
                            id: "e1".into(),
                            entity_type: "track".into(),
                            data: serde_json::json!({ "track": t1 }),
                        },
                        noctune_api::LandingEntity {
                            id: "e2".into(),
                            entity_type: "track".into(),
                            data: serde_json::json!({ "track": t2 }),
                        },
                    ],
                },
                noctune_api::LandingBlock {
                    id: "yt-home-playlists-1".into(),
                    block_type: "personal-playlists".into(),
                    title: "Mixes".into(),
                    entities: vec![noctune_api::LandingEntity {
                        id: "p1".into(),
                        entity_type: "playlist".into(),
                        data: serde_json::to_value(&empty_yt_pl).unwrap_or_default(),
                    }],
                },
            ],
        });

        // 1. Unified search (YoutubeOnly): can_like == true, alt_switch_action == None (not Hybrid!)
        //    Chart shelf projected with PlayTrackInList; YM wave_presets NOT injected; YT empty playlist != "0 треков".
        ms.rebuild_lists(&st);
        {
            let snap = render_snapshot().read();
            assert_eq!(snap.chart_tracks_title, "Quick Picks");
            assert_eq!(snap.chart_track_cards.len(), 2);
            assert!(matches!(
                &snap.chart_track_cards[1].action,
                EntryAction::PlayTrackInList { tracks, index: 1 } if tracks.len() == 2 && tracks[1].id == "yt:abc2"
            ));
            assert_eq!(snap.editorial_cards.len(), 1);
            assert_eq!(snap.editorial_cards[0].title, "Discover Mix");
            assert_eq!(snap.editorial_cards[0].subtitle, "YouTube Music");
            assert_eq!(snap.playlist_cards[0].subtitle, "YouTube Music");
            assert_eq!(snap.search_entries.len(), 1);
            assert!(snap.search_entries[0].can_like);
            assert!(snap.search_entries[0].alt_switch_action.is_none());
            assert_eq!(snap.queue_entries.len(), 2);
            assert!(snap.queue_entries.iter().all(|e| e.can_like));
            assert!(snap.library_hide_like);
        }

        // 2. Search playlists tab: empty YT playlist shows "Плейлист YT"
        ms.search_filter = 3;
        ms.rebuild_lists(&st);
        assert_eq!(
            render_snapshot().read().search_entries[0].subtitle,
            "Плейлист YT"
        );

        // 3. In Hybrid mode, dual group enables alt_switch_action ("YT ⇄ YM")
        ms.search_filter = 0;
        st.settings.set_provider_mode(MusicProviderMode::Hybrid);
        ms.rebuild_lists(&st);
        {
            let snap = render_snapshot().read();
            assert!(snap.search_entries[0].can_like);
            assert!(snap.search_entries[0].alt_switch_action.is_some());
            assert_eq!(snap.search_entries[0].source_badge.as_deref(), Some("YT ⇄ YM"));
            // YM wave_preset appears in Hybrid editorial shelf
            assert!(snap.editorial_cards.iter().any(|c| c.title == "YM Preset"));
        }

        // 4. All remaining list builders set can_like: true for YT tracks:
        //    Offline, History, Opened Playlist, Opened Artist popular tracks
        ms.lib_sub = LibrarySubTab::Offline;
        ms.rebuild_lists(&st);
        assert!(render_snapshot().read().library_entries[0].can_like);
        assert!(!render_snapshot().read().library_hide_like);

        ms.lib_sub = LibrarySubTab::History;
        ms.rebuild_lists(&st);
        assert!(render_snapshot().read().library_entries[0].can_like);

        ms.opened_playlist = Some(OpenedCollection {
            title: "YT Mix".into(),
            kind_label: "ПЛЕЙЛИСТ".into(),
            subtitle: None,
            cover_url: None,
            tracks: vec![t1.clone()],
        });
        ms.rebuild_lists(&st);
        assert!(render_snapshot().read().library_entries[0].can_like);

        ms.opened_playlist = None;
        ms.opened_artist = Some(ArtistBriefInfo {
            artist: noctune_api::Artist {
                id: "yt:UC1".into(),
                name: "YT Artist".into(),
                ..Default::default()
            },
            popular_tracks: vec![t2.clone()],
            ..Default::default()
        });
        ms.rebuild_lists(&st);
        assert!(render_snapshot().read().library_entries[0].can_like);

        render_snapshot().write().provider_mode = MusicProviderMode::Hybrid;
    }

    #[test]
    fn track_actions_sheet_gating_geometry_and_hot_switch_reset_across_themes() {
        let _guard = snapshot_test_guard();
        render_snapshot().write().reduce_motion = true;
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        cx.display_context.screen_size = dvec2(390.0, 844.0);
        let mut app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            App::script_from_value(vm, value)
        });

        let yt_track = Track {
            id: "yt:vid42".into(),
            title: "YT Track".into(),
            duration_ms: 200_000,
            available: true,
            artists: vec![noctune_api::Artist {
                id: "yt:UC1".into(),
                name: "Artist".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let ym_track = Track {
            id: "555".into(),
            title: "YM Track".into(),
            duration_ms: 200_000,
            available: true,
            artists: vec![noctune_api::Artist {
                id: "1".into(),
                name: "Artist".into(),
                ..Default::default()
            }],
            ..Default::default()
        };

        for iface in [
            crate::state::MobileInterface::Monolith,
            crate::state::MobileInterface::Classic,
            crate::state::MobileInterface::LiquidGlass,
        ] {
            let is_classic = iface == crate::state::MobileInterface::Classic;
            assert!(app.show_interface(&mut cx, iface));

            // YoutubeOnly + YT track: hide uncensor, show yt_versions, never stamp FLAC
            let mut st_yt = noctune_core::PlayerUiState::default();
            st_yt.settings.set_provider_mode(MusicProviderMode::YoutubeOnly);
            st_yt.settings.quality = noctune_api::AudioQuality::Lossless;
            let data_yt = screens::overlays::TrackActionsViewData::from_state(&st_yt, &yt_track, None);
            screens::overlays::apply_track_actions_view_data(&app.ui, &mut cx, &app.state, &data_yt);
            assert!(!app.ui.view(&cx, ids!(btn_track_uncensor)).visible());
            assert!(app.ui.widget(&cx, ids!(btn_track_yt_versions)).visible());
            if !is_classic {
                assert_eq!(app.ui.label(&cx, ids!(btn_save_track.meta)).text(), "");
            }

            // YandexOnly + YM track: show uncensor, hide yt_versions, FLAC allowed
            let mut st_ym = noctune_core::PlayerUiState::default();
            st_ym.settings.set_provider_mode(MusicProviderMode::YandexOnly);
            st_ym.settings.quality = noctune_api::AudioQuality::Lossless;
            let data_ym = screens::overlays::TrackActionsViewData::from_state(&st_ym, &ym_track, None);
            screens::overlays::apply_track_actions_view_data(&app.ui, &mut cx, &app.state, &data_ym);
            assert!(app.ui.view(&cx, ids!(btn_track_uncensor)).visible());
            assert!(!app.ui.widget(&cx, ids!(btn_track_yt_versions)).visible());
            if !is_classic {
                assert_eq!(app.ui.label(&cx, ids!(btn_save_track.meta)).text(), "FLAC");
            }

            // Dynamic height grows strictly when adding optional rows (never clips YT versions / nav rows)
            let h_base = screens::overlays::compute_track_actions_height(
                is_classic, false, false, false, false, false, false, 12.0, 900.0,
            );
            let h_nav = screens::overlays::compute_track_actions_height(
                is_classic, false, false, false, false, true, true, 12.0, 900.0,
            );
            let h_yt = screens::overlays::compute_track_actions_height(
                is_classic, false, false, false, true, true, true, 12.0, 900.0,
            );
            let h_both = screens::overlays::compute_track_actions_height(
                is_classic, false, false, true, true, true, true, 12.0, 900.0,
            );
            let h_rem = screens::overlays::compute_track_actions_height(
                is_classic, false, true, true, true, true, true, 12.0, 900.0,
            );
            assert!(h_nav > h_base);
            assert!(h_yt > h_nav);
            assert!(h_both > h_yt);
            assert!(h_rem > h_both);
            let h_landscape = screens::overlays::compute_track_actions_height(
                is_classic, false, true, true, true, true, true, 12.0, 390.0,
            );
            assert!(h_landscape <= 390.0);
        }

        // Hot-switch reset: Hybrid -> YandexOnly closes YT playlist/artist & clears search/studio/wave
        app.state.landing = Some(noctune_api::LandingResponse { blocks: Vec::new() });
        app.state.landing_fetched_at = Some(std::time::Instant::now());
        app.state.search_query = "rock".into();
        app.state.unified_search = Some(UnifiedSearchResponse {
            query: "rock".into(),
            tracks: Vec::new(),
            artists: Vec::new(),
            albums: Vec::new(),
            playlists: Vec::new(),
        });
        app.state.search_resp = Some(SearchResponse::default());
        app.state.search_pages = [2, 1, 0, 0];
        app.state.search_exhausted = [true, false, false, false];
        app.state.yt_search_tabs_fetched = [true, true, false, false];
        app.state.yt_versions_sheet.open = true;
        app.state.yt_versions_sheet.track = Some(yt_track.clone());
        app.state.studio.stations.push(noctune_api::RotorStationItem::default());
        app.state.wave_preview = Some(yt_track.clone());
        app.state.opened_playlist = Some(OpenedCollection {
            title: "YT Pl".into(),
            kind_label: "ПЛЕЙЛИСТ".into(),
            subtitle: None,
            cover_url: None,
            tracks: vec![yt_track.clone()],
        });
        app.state.opened_artist = Some(ArtistBriefInfo {
            artist: noctune_api::Artist {
                id: "yt:UC1".into(),
                name: "YT Artist".into(),
                ..Default::default()
            },
            ..Default::default()
        });

        app.apply_provider_mode_reset(MusicProviderMode::Hybrid, MusicProviderMode::YandexOnly);
        assert_eq!(app.state.provider_mode, MusicProviderMode::YandexOnly);
        assert!(app.state.landing.is_some()); // still Yandex landing
        assert!(app.state.unified_search.is_none());
        assert!(app.state.search_resp.is_none());
        assert_eq!(app.state.search_pages, [0; 4]);
        assert_eq!(app.state.search_exhausted, [false; 4]);
        assert_eq!(app.state.yt_search_tabs_fetched, [false; 4]);
        assert!(!app.state.yt_versions_sheet.open);
        assert!(app.state.studio.stations.is_empty());
        assert!(app.state.wave_preview.is_none());
        assert!(app.state.opened_playlist.is_none());
        assert!(app.state.opened_artist.is_none());

        // YandexOnly -> YoutubeOnly clears landing + closes YM opened items + hides auth
        app.state.auth_visible = true;
        app.state.opened_playlist = Some(OpenedCollection {
            title: "YM Pl".into(),
            kind_label: "ПЛЕЙЛИСТ".into(),
            subtitle: None,
            cover_url: None,
            tracks: vec![ym_track.clone()],
        });
        app.state.opened_artist = Some(ArtistBriefInfo {
            artist: noctune_api::Artist {
                id: "99".into(),
                name: "YM Artist".into(),
                ..Default::default()
            },
            ..Default::default()
        });
        app.apply_provider_mode_reset(MusicProviderMode::YandexOnly, MusicProviderMode::YoutubeOnly);
        assert!(app.state.landing.is_none());
        assert!(app.state.landing_fetched_at.is_none());
        assert!(app.state.opened_playlist.is_none());
        assert!(app.state.opened_artist.is_none());
        assert!(!app.state.auth_visible);

        // Search category merge preserves tracks when artists response arrives
        app.state.search_query = "metallica".into();
        app.apply_unified_search_loaded(UnifiedSearchResponse {
            query: "metallica".into(),
            tracks: vec![noctune_core::UnifiedTrackGroup {
                canonical_key: "metallica::one".into(),
                ym_track: None,
                yt_track: Some(yt_track.clone()),
                default_source: noctune_core::TrackSource::YouTube {
                    video_id: "vid42".into(),
                },
                selected_source: noctune_core::TrackSource::YouTube {
                    video_id: "vid42".into(),
                },
                badge: "YT".into(),
            }],
            artists: Vec::new(),
            albums: Vec::new(),
            playlists: Vec::new(),
        });
        app.apply_unified_search_loaded(UnifiedSearchResponse {
            query: "metallica".into(),
            tracks: Vec::new(),
            artists: vec![noctune_api::Artist {
                id: "yt:UCmeta".into(),
                name: "Metallica".into(),
                ..Default::default()
            }],
            albums: Vec::new(),
            playlists: Vec::new(),
        });
        let merged = app.state.unified_search.as_ref().expect("merged search");
        assert_eq!(merged.tracks.len(), 1);
        assert_eq!(merged.artists.len(), 1);

        // NowPlaying source pill in YoutubeOnly wave has no duplicate YOUTUBE suffix
        let mut np_st = noctune_core::PlayerUiState::default();
        np_st.settings.set_provider_mode(MusicProviderMode::YoutubeOnly);
        np_st.wave_active = true;
        np_st.current_playback_origin = noctune_core::PlaybackOrigin::Yt;
        np_st.current_track = Some(yt_track);
        assert_eq!(screens::player::format_np_source(&np_st, false), "ВОЛНА YT");
        assert_eq!(
            screens::player::format_np_source(&np_st, true),
            "ВОЛНА YT · СКАЧАНО"
        );

        render_snapshot().write().provider_mode = MusicProviderMode::Hybrid;
        render_snapshot().write().reduce_motion = false;
    }

    #[test]
    fn paused_pop_and_player_dismiss_restore_dock_in_monolith_and_liquid_glass() {
        use makepad_widgets::makepad_draw::cx_draw::CxDraw;

        let _guard = snapshot_test_guard();
        render_snapshot().write().reduce_motion = false;
        render_snapshot().write().current_track_id = Some("paused-track-1".into());
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        let size = dvec2(390.0, 844.0);
        cx.display_context.screen_size = size;
        let mut app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            App::script_from_value(vm, value)
        });

        let pass = DrawPass::new(&mut cx);
        let mut draw_list = DrawList2d::new(&mut cx);
        let draw_frame = |cx: &mut Cx, app: &App, pass: &DrawPass, list: &mut DrawList2d| {
            pass.set_size(cx, size);
            let event = DrawEvent::default();
            let mut draw = CxDraw::new(cx, &event);
            let mut cx2d = Cx2d::new(&mut draw);
            cx2d.begin_pass(pass, None);
            list.begin_always(&mut cx2d);
            cx2d.begin_root_turtle(size, Layout::flow_down());
            let host = app.ui.widget(&cx2d, ids!(interface_host));
            let _ = host.draw_walk(&mut cx2d, &mut Scope::empty(), Walk::fixed(size.x, size.y));
            cx2d.end_pass_sized_turtle();
            list.end(&mut cx2d);
            cx2d.end_pass(pass);
        };

        let drive_stage_until_idle =
            |cx: &mut Cx, app: &mut App, pass: &DrawPass, list: &mut DrawList2d| -> bool {
                let mut saw_finished = false;
                let mut t = 10.0;
                for frame in 0..120 {
                    draw_frame(cx, app, pass, list);
                    let Some(nf) = app
                        .ui
                        .route_stage(cx, ids!(content_area))
                        .borrow()
                        .and_then(|s| s.active_next_frame_for_test())
                    else {
                        break;
                    };
                    let ev = Event::NextFrame(NextFrameEvent {
                        set: std::iter::once(nf).collect(),
                        time: t,
                        frame,
                    });
                    // Deliver NextFrame directly to active shell (exact App::handle_event path)
                    // WITHOUT calling tick_playback (playback is paused).
                    let actions = cx.capture_actions(|cx| {
                        let host = app.ui.widget(cx, ids!(interface_host));
                        host.handle_event(cx, &ev, &mut Scope::empty());
                    });
                    if matches!(
                        app.ui.route_stage(cx, ids!(content_area)).action(&actions),
                        RouteStageAction::TransitionFinished
                    ) {
                        saw_finished = true;
                    }
                    app.handle_actions(cx, &actions);
                    t += 0.016;
                    if !app.ui.route_stage(cx, ids!(content_area)).is_transitioning() {
                        break;
                    }
                }
                saw_finished
            };

        for iface in [
            crate::state::MobileInterface::Monolith,
            crate::state::MobileInterface::LiquidGlass,
        ] {
            assert!(app.show_interface(&mut cx, iface));
            app.state.now_playing_open = false;
            app.state.auth_visible = false;
            app.navigate_with(&mut cx, NavRoute::Search, NavTransition::Instant);
            draw_frame(&mut cx, &app, &pass, &mut draw_list);

            let assert_dock_visible = |cx: &mut Cx, app: &App, expected: bool, ctx: &str| {
                if iface == crate::state::MobileInterface::LiquidGlass {
                    assert_eq!(
                        app.ui.view(cx, ids!(liquid_glass_deck_wrap)).visible(),
                        expected,
                        "liquid_glass_deck_wrap visibility mismatch ({ctx})"
                    );
                    assert_eq!(
                        screens::panel_visible(&app.ui, cx, ids!(liquid_glass_deck)),
                        expected,
                        "liquid_glass_deck panel visibility mismatch ({ctx})"
                    );
                } else {
                    assert_eq!(
                        app.ui.view(cx, ids!(monolith_deck)).visible(),
                        expected,
                        "monolith_deck visibility mismatch ({ctx})"
                    );
                }
            };

            assert_dock_visible(&mut cx, &app, true, "initial Search");

            // Test BOTH Search -> Equalizer -> Pop AND Search -> Queue -> Pop while paused.
            for hidden_route in [NavRoute::Equalizer, NavRoute::Queue] {
                if hidden_route == NavRoute::Equalizer {
                    app.state.eq_origin = Some(NavRoute::Search);
                } else {
                    app.state.queue_origin = Some(NavRoute::Search);
                }
                app.state.rail_origin = Some(NavRoute::Search);
                app.navigate(&mut cx, hidden_route);
                assert!(
                    app.ui.route_stage(&cx, ids!(content_area)).is_transitioning(),
                    "Push Search -> {hidden_route:?} should animate in {iface:?}"
                );
                let push_finished = drive_stage_until_idle(&mut cx, &mut app, &pass, &mut draw_list);
                assert!(push_finished, "Push to {hidden_route:?} must emit TransitionFinished");
                assert!(!app.ui.route_stage(&cx, ids!(content_area)).is_transitioning());
                assert_dock_visible(&mut cx, &app, false, "settled on non-deck route");

                // Now Pop back to Search while playback is PAUSED (zero ticks).
                assert!(app.go_back(&mut cx), "go_back from {hidden_route:?} must succeed");
                assert_eq!(app.state.route, NavRoute::Search);
                assert!(
                    app.ui.route_stage(&cx, ids!(content_area)).is_transitioning(),
                    "Pop {hidden_route:?} -> Search should animate in {iface:?}"
                );
                let pop_finished = drive_stage_until_idle(&mut cx, &mut app, &pass, &mut draw_list);
                assert!(pop_finished, "Pop from {hidden_route:?} -> Search must emit TransitionFinished");
                assert!(!app.ui.route_stage(&cx, ids!(content_area)).is_transitioning());
                assert!(!render_snapshot().read().route_transitioning);
                assert_dock_visible(
                    &mut cx,
                    &app,
                    true,
                    "after paused Pop back to Search (user must NEVER be trapped)",
                );
            }
        }

        // Also verify dismissing NowPlayingOverlay while paused restores the LiquidGlass dock!
        assert!(app.show_interface(&mut cx, crate::state::MobileInterface::LiquidGlass));
        app.navigate_with(&mut cx, NavRoute::Search, NavTransition::Instant);
        draw_frame(&mut cx, &app, &pass, &mut draw_list);
        screens::player::slide_player(&app.ui, &mut cx, &mut app.state, &mut app.player_driver, true);
        let mut t = 20.0;
        for frame in 0..120 {
            draw_frame(&mut cx, &app, &pass, &mut draw_list);
            if let Some(nf) = app.player_driver.slide_frame {
                let ne = NextFrameEvent {
                    set: std::iter::once(nf).collect(),
                    time: t,
                    frame,
                };
                screens::player::on_next_frame(
                    &app.ui,
                    &mut cx,
                    &ne,
                    &mut app.state,
                    &mut app.player_driver,
                    None,
                );
            }
            t += 0.016;
            if app.state.player_slide.is_none() {
                break;
            }
        }
        assert!(app.state.now_playing_open);
        assert!(!app.ui.view(&mut cx, ids!(liquid_glass_deck_wrap)).visible());

        screens::player::slide_player(&app.ui, &mut cx, &mut app.state, &mut app.player_driver, false);
        for frame in 0..120 {
            draw_frame(&mut cx, &app, &pass, &mut draw_list);
            if let Some(nf) = app.player_driver.slide_frame {
                let ne = NextFrameEvent {
                    set: std::iter::once(nf).collect(),
                    time: t,
                    frame,
                };
                screens::player::on_next_frame(
                    &app.ui,
                    &mut cx,
                    &ne,
                    &mut app.state,
                    &mut app.player_driver,
                    None,
                );
            }
            t += 0.016;
            if app.state.player_slide.is_none() {
                break;
            }
        }
        assert!(!app.state.now_playing_open);
        assert!(
            app.ui.view(&mut cx, ids!(liquid_glass_deck_wrap)).visible(),
            "liquid_glass_deck_wrap must restore after paused player dismiss"
        );
        assert!(
            screens::panel_visible(&app.ui, &mut cx, ids!(liquid_glass_deck)),
            "liquid_glass_deck must restore after paused player dismiss"
        );

        render_snapshot().write().current_track_id = None;
    }

    #[test]
    fn liquid_glass_hotfix_architecture_rails_dj_layout_and_accent_propagation() {
        use crate::widgets::{NoctuneGlassPaneWidgetRefExt, NoctuneOverlayHostWidgetRefExt};
        use makepad_widgets::makepad_draw::cx_draw::CxDraw;

        let _guard = snapshot_test_guard();
        render_snapshot().write().reduce_motion = true;
        render_snapshot().write().current_track_id = Some("lg-hotfix-track".into());
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        let size = dvec2(390.0, 844.0);
        cx.display_context.screen_size = size;
        let mut app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            App::script_from_value(vm, value)
        });
        assert!(app.show_interface(&mut cx, crate::state::MobileInterface::LiquidGlass));
        screens::sync_liquid_glass_runtime(&app.ui, &mut cx, false);

        let pass = DrawPass::new(&mut cx);
        let mut draw_list = DrawList2d::new(&mut cx);
        let draw_frame = |cx: &mut Cx, app: &App, pass: &DrawPass, list: &mut DrawList2d| {
            pass.set_size(cx, size);
            let event = DrawEvent::default();
            let mut draw = CxDraw::new(cx, &event);
            let mut cx2d = Cx2d::new(&mut draw);
            cx2d.begin_pass(pass, None);
            list.begin_always(&mut cx2d);
            cx2d.begin_root_turtle(size, Layout::flow_down());
            let host = app.ui.widget(&cx2d, ids!(interface_host));
            let _ = host.draw_walk(&mut cx2d, &mut Scope::empty(), Walk::fixed(size.x, size.y));
            cx2d.end_pass_sized_turtle();
            list.end(&mut cx2d);
            cx2d.end_pass(pass);
        };

        // Defect #2: NowPlayingOverlay lives in the body pass (NOT modals_host), so
        // sheets over NowPlayingOverlay ALWAYS keep sample_backdrop == true and refract it!
        app.state.now_playing_open = true;
        screens::player::sync(&app.ui, &mut cx, &app.state, None);
        assert!(app.ui.view(&mut cx, ids!(now_playing_overlay)).visible());
        assert!(
            !app.ui.noctune_overlay_host(&cx, ids!(modals_host)).has_visible_child(),
            "now_playing_overlay must live in body pass, NOT inside modals_host"
        );
        for sheet_id in [
            ids!(track_actions_panel) as &[LiveId],
            ids!(choice_panel),
            ids!(connect_panel),
            ids!(toast_bar),
        ] {
            assert!(
                app.ui.noctune_glass_pane(&cx, sheet_id).sample_backdrop(),
                "sheet {sheet_id:?} must keep sample_backdrop=true over NowPlayingOverlay"
            );
        }
        // Defect #5: Unified top-bar glass capsules + np_rail use overlay_under + sample_backdrop.
        for np_glass_id in [
            ids!(np_pill_close) as &[LiveId],
            ids!(np_pill_quality),
            ids!(np_pill_actions),
            ids!(np_rail),
        ] {
            let pane = app.ui.noctune_glass_pane(&cx, np_glass_id);
            assert!(
                pane.overlay_under() && pane.sample_backdrop(),
                "player glass {np_glass_id:?} must use overlay_under + sample_backdrop"
            );
        }
        // Grouped right capsule owns EQ, Devices, and More buttons cleanly.
        let right_pill = app.ui.widget(&cx, ids!(np_pill_actions));
        assert_ne!(right_pill.widget(&cx, ids!(np_eq)).widget_uid(), WidgetUid(0));
        assert_ne!(right_pill.widget(&cx, ids!(btn_np_devices)).widget_uid(), WidgetUid(0));
        assert_ne!(right_pill.widget(&cx, ids!(btn_np_more)).widget_uid(), WidgetUid(0));

        // Defect #3: Unified LiquidGlassPlayerRail across Queue / DJ / Equalizer (all 12 panes).
        assert_eq!(screens::LIQUID_GLASS_PANES.len(), 12);
        for rail_id in [
            ids!(np_rail) as &[LiveId],
            ids!(queue_rail),
            ids!(dj_rail),
            ids!(eq_rail),
        ] {
            assert_ne!(
                app.ui.noctune_glass_pane(&cx, rail_id).widget_uid(),
                WidgetUid(0),
                "{rail_id:?} must be a NoctuneGlassPane in LiquidGlass"
            );
        }

        // Defect #3b: DJ page `btn_dj_mix_now` fits completely unclipped above `dj_rail` on 390x844!
        app.state.now_playing_open = false;
        screens::player::sync(&app.ui, &mut cx, &app.state, None);
        app.navigate_with(&mut cx, NavRoute::DjMix, NavTransition::Instant);
        draw_frame(&mut cx, &app, &pass, &mut draw_list);
        let mix_rect = app.ui.widget(&cx, ids!(btn_dj_mix_now)).area().rect(&cx);
        let rail_rect = app.ui.widget(&cx, ids!(dj_rail)).area().rect(&cx);
        assert!(
            mix_rect.size.y >= 44.0,
            "btn_dj_mix_now height too small / collapsed: {mix_rect:?}"
        );
        assert!(
            mix_rect.pos.y + mix_rect.size.y <= rail_rect.pos.y + 1.0,
            "btn_dj_mix_now clipped or overlapping dj_rail: mix={mix_rect:?}, rail={rail_rect:?}"
        );

        // Defect #4: Bottom fade scrim sits inside liquid_glass_deck_wrap.
        app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);
        draw_frame(&mut cx, &app, &pass, &mut draw_list);
        let scrim_rect = app.ui.widget(&cx, ids!(dock_bottom_scrim)).area().rect(&cx);
        assert!(scrim_rect.size.y >= 24.0, "dock_bottom_scrim missing or zero-height: {scrim_rect:?}");

        // Defect #6: Crimson accent propagates to mini_devices_dot, np_devices_dot, and AccentVectors!
        assert!(app.state.apply_palette("crimson", "graphite"));
        screens::apply_palette_all(&app.ui, &mut cx, &app.state.palette);
        app.state.connect.connected = true;
        screens::player::sync(&app.ui, &mut cx, &app.state, None);
        let expected_accent = app.state.palette.accent_primary;
        let mut mini_dot_rgba = [0.0f32; 4];
        app.ui
            .view(&mut cx, ids!(mini_devices_dot))
            .borrow()
            .unwrap()
            .draw_bg
            .draw_vars
            .get_instance(&mut cx, id!(color), &mut mini_dot_rgba);
        assert!(
            (mini_dot_rgba[0] - expected_accent.x).abs() < 0.02
                && (mini_dot_rgba[1] - expected_accent.y).abs() < 0.02
                && (mini_dot_rgba[2] - expected_accent.z).abs() < 0.02,
            "mini_devices_dot did not adopt crimson accent: got {mini_dot_rgba:?}, expected {expected_accent:?}"
        );
        let mut np_dot_rgba = [0.0f32; 4];
        app.ui
            .view(&mut cx, ids!(np_devices_dot))
            .borrow()
            .unwrap()
            .draw_bg
            .draw_vars
            .get_instance(&mut cx, id!(color), &mut np_dot_rgba);
        assert!(
            (np_dot_rgba[0] - expected_accent.x).abs() < 0.02
                && (np_dot_rgba[1] - expected_accent.y).abs() < 0.02
                && (np_dot_rgba[2] - expected_accent.z).abs() < 0.02,
            "np_devices_dot did not adopt crimson accent: got {np_dot_rgba:?}, expected {expected_accent:?}"
        );

        // Draw Home, Search, and Player with crimson accent -> 0 shader errors.
        for route in [NavRoute::Home, NavRoute::Search] {
            app.navigate_with(&mut cx, route, NavTransition::Instant);
            draw_frame(&mut cx, &app, &pass, &mut draw_list);
        }
        app.state.now_playing_open = true;
        screens::player::sync(&app.ui, &mut cx, &app.state, None);
        draw_frame(&mut cx, &app, &pass, &mut draw_list);

        let err = makepad_platform::shader_error::take();
        assert!(err.is_none(), "shader error in LiquidGlass hotfix test: {err:?}");
        render_snapshot().write().current_track_id = None;
        render_snapshot().write().reduce_motion = false;
    }

    #[test]
    fn p0_state_machine_overhaul_covers_all_seven_p0_and_p1_invariants() {
        use makepad_widgets::event::{
            TouchPoint, TouchState, TouchUpdateEvent, VirtualKeyboardEvent, WindowGeomChangeEvent,
        };

        let _guard = snapshot_test_guard();
        render_snapshot().write().reduce_motion = true;
        render_snapshot().write().current_track_id = None;

        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        cx.display_context.screen_size = dvec2(390.0, 844.0);
        let mut app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            App::script_from_value(vm, value)
        });
        assert!(app.show_interface(&mut cx, crate::state::MobileInterface::LiquidGlass));
        app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);

        // ------------------------------------------------------------------
        // P0-1: pull_height deadlock eliminated on modal open, TouchUpdate & Pause
        // ------------------------------------------------------------------
        app.state.now_playing_open = false;
        app.state.pull_height = Some(844.0);
        app.ui.view(&mut cx, ids!(player_shade)).set_visible(&mut cx, true);
        app.ui
            .view(&mut cx, ids!(now_playing_overlay))
            .set_visible(&mut cx, true);
        render_snapshot().write().seek_dragging = true;

        app.open_choices_modal(
            &mut cx,
            "Тест",
            "",
            vec![ChoiceEntry::new(ChoiceValue::Fade(0), "Выкл", true)],
        );
        assert!(app.state.choice_open);
        assert!(
            app.state.pull_height.is_none(),
            "P0-1: opening ChoiceSheet must clear pull_height"
        );
        assert!(
            !render_snapshot().read().seek_dragging,
            "P0-1: opening modal must cancel active seek scrub"
        );
        assert!(!app.ui.view(&mut cx, ids!(player_shade)).visible());
        assert!(app.ui.view(&mut cx, ids!(shell_view)).visible());
        assert!(!app.ui.view(&mut cx, ids!(now_playing_overlay)).visible());

        // Stranded pull_height during modal TouchUpdate interception must clear immediately.
        app.state.pull_height = Some(844.0);
        let touch_ev = Event::TouchUpdate(TouchUpdateEvent {
            time: 1.0,
            window_id: CxWindowPool::id_zero(),
            modifiers: KeyModifiers::default(),
            touches: vec![TouchPoint {
                state: TouchState::Move,
                uid: 1,
                rotation_angle: 0.0,
                force: 0.0,
                radius: dvec2(0.0, 0.0),
                handled: std::cell::Cell::new(Area::Empty),
                sweep_lock: std::cell::Cell::new(Area::Empty),
                abs: dvec2(180.0, 400.0),
                time: 1.0,
            }],
        });
        app.handle_event(&mut cx, &touch_ev);
        assert!(
            app.state.pull_height.is_none(),
            "P0-1: modal TouchUpdate interception must clear stranded pull_height"
        );
        assert!(app.go_back(&mut cx));
        assert!(!app.state.choice_open);

        // ------------------------------------------------------------------
        // P0-2: Library NewPlaylistFolder from Search never dead-ends,
        //       return_route keeps btn_lib_back visible across sub-tabs,
        //       EnterLocalAccess & Library tab re-tap clear moving_playlist
        // ------------------------------------------------------------------
        for iface in [
            crate::state::MobileInterface::LiquidGlass,
            crate::state::MobileInterface::Monolith,
            crate::state::MobileInterface::Classic,
        ] {
            assert!(app.show_interface(&mut cx, iface));
            app.navigate_with(&mut cx, NavRoute::Search, NavTransition::Instant);
            // Simulate ChoiceValue::NewPlaylistFolder from Search atomically.
            let prev = app.state.route;
            app.state.return_route = Some(prev);
            app.state.lib_sub = LibrarySubTab::Playlists;
            app.state.opened_playlist = None;
            app.state.opened_artist = None;
            app.state.folder = None;
            app.state.moving_playlist = Some("pl:42:3".into());
            app.navigate(&mut cx, NavRoute::Library);
            assert_eq!(app.state.route, NavRoute::Library);
            assert!(
                app.ui.view(&mut cx, ids!(folder_controls)).visible(),
                "P0-2: folder_controls must be visible in {iface:?}"
            );
            assert!(
                app.ui.view(&mut cx, ids!(btn_lib_back)).visible(),
                "P0-2: btn_lib_back must be visible while creating folder in {iface:?}"
            );
            // Back cancels moving_playlist AND returns directly to Search.
            assert!(app.go_back(&mut cx));
            assert!(app.state.moving_playlist.is_none());
            assert_eq!(app.state.route, NavRoute::Search);
            assert!(app.state.return_route.is_none());

            // Structural invariant: even if moving_playlist is set on non-Playlists sub-tab,
            // folder_controls and btn_lib_back remain visible (zero dead-end).
            app.navigate_with(&mut cx, NavRoute::Library, NavTransition::Instant);
            app.state.lib_sub = LibrarySubTab::Likes;
            app.state.moving_playlist = Some("pl:99:1".into());
            screens::library::sync(&app.ui, &mut cx, &app.state, None);
            assert!(app.ui.view(&mut cx, ids!(folder_controls)).visible());
            assert!(app.ui.view(&mut cx, ids!(btn_lib_back)).visible());

            // EnterLocalAccess clears moving_playlist / folder / opened detail cleanly.
            app.state.folder = Some("f1".into());
            app.dispatch_actions(&mut cx, vec![UiAction::EnterLocalAccess]);
            assert_eq!(app.state.route, NavRoute::Library);
            assert_eq!(app.state.lib_sub, LibrarySubTab::Offline);
            assert!(app.state.moving_playlist.is_none());
            assert!(app.state.folder.is_none());
            assert!(app.state.opened_playlist.is_none());
            assert!(app.state.opened_artist.is_none());

            // Home -> Likes sets return_route -> btn_lib_back visible even after switching sub-tab.
            app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);
            app.dispatch_actions(
                &mut cx,
                vec![UiAction::OpenLibraryTab {
                    tab: LibrarySubTab::Likes,
                    artists_mode: false,
                }],
            );
            assert_eq!(app.state.route, NavRoute::Library);
            assert_eq!(app.state.return_route, Some(NavRoute::Home));
            assert!(app.ui.view(&mut cx, ids!(btn_lib_back)).visible());

            // Switching sub-tab to Offline preserves return_route and keeps Back button visible.
            let offline_pad = app.ui.widget(&cx, ids!(btn_lib_offline.press_pad)).widget_uid();
            let sub_acts = cx.capture_actions(|cx| {
                cx.widget_action(offline_pad, crate::widgets::touch_pad::TouchAction::Tap);
            });
            let lib_out = screens::library::handle_actions(&app.ui, &mut cx, &sub_acts, &mut app.state);
            app.dispatch_actions(&mut cx, lib_out);
            assert_eq!(app.state.lib_sub, LibrarySubTab::Offline);
            assert_eq!(app.state.return_route, Some(NavRoute::Home));
            assert!(app.ui.view(&mut cx, ids!(btn_lib_back)).visible());

            // Back from Library returns cleanly to Home.
            assert!(app.go_back(&mut cx));
            assert_eq!(app.state.route, NavRoute::Home);
            assert!(app.state.return_route.is_none());

            // Tapping root Library tab clears moving_playlist, folder, and return_route.
            app.navigate_with(&mut cx, NavRoute::Library, NavTransition::Instant);
            app.state.moving_playlist = Some("pl:7:1".into());
            app.state.folder = Some("f2".into());
            app.state.return_route = Some(NavRoute::Settings);
            let nav_lib_pad = app.ui.widget(&cx, ids!(nav_library.press_pad)).widget_uid();
            let nav_acts = cx.capture_actions(|cx| {
                cx.widget_action(nav_lib_pad, crate::widgets::touch_pad::TouchAction::Tap);
            });
            app.handle_actions(&mut cx, &nav_acts);
            assert!(app.state.moving_playlist.is_none());
            assert!(app.state.folder.is_none());
            assert!(app.state.return_route.is_none());
        }

        // ------------------------------------------------------------------
        // P0-3: Connect -> Settings closes NowPlayingOverlay & stale async dropped
        // ------------------------------------------------------------------
        assert!(app.show_interface(&mut cx, crate::state::MobileInterface::LiquidGlass));
        render_snapshot().write().current_track_id = Some("track_42".into());
        app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);
        app.state.now_playing_open = true;
        screens::player::finish_slide(&app.ui, &mut cx, &mut app.state, &mut app.player_driver);
        app.open_connect_modal(&mut cx, ConnectSheetMode::Devices, None);
        assert!(app.state.now_playing_open);
        assert!(app.state.connect.sheet_open);

        // "Настройки Noctune Connect" emits Navigate(NavRoute::Settings) -> must collapse overlays & player!
        app.dispatch_actions(&mut cx, vec![UiAction::Navigate(NavRoute::Settings)]);
        assert_eq!(app.state.route, NavRoute::Settings);
        assert!(!app.state.now_playing_open);
        assert!(!app.state.connect.sheet_open);
        assert!(app.ui.view(&mut cx, ids!(shell_view)).visible());
        assert!(!app.ui.view(&mut cx, ids!(now_playing_overlay)).visible());

        // Stale detail load rejection:
        app.navigate_with(&mut cx, NavRoute::Search, NavTransition::Instant);
        let req_a = app
            .state
            .begin_detail_request(PendingDetailLoad::Artist("artist_a".into()));
        let req_b = app
            .state
            .begin_detail_request(PendingDetailLoad::Artist("artist_b".into()));
        assert!(req_b > req_a);
        assert!(
            !app.state
                .take_matching_detail_request(&PendingDetailLoad::Artist("artist_a".into()), None),
            "P0-3: superseded artist response must be dropped"
        );
        // Opening NowPlaying or Auth must block late detail hijack.
        app.state.now_playing_open = true;
        assert!(!app.state
            .take_matching_detail_request(&PendingDetailLoad::Artist("artist_b".into()), None));
        app.state.now_playing_open = false;
        app.state.auth_visible = true;
        assert!(!app.state
            .take_matching_detail_request(&PendingDetailLoad::Artist("artist_b".into()), None));
        app.state.auth_visible = false;
        // Navigating away to Settings invalidates in-flight detail request from Search.
        app.navigate_with(&mut cx, NavRoute::Settings, NavTransition::Instant);
        assert!(!app.state
            .take_matching_detail_request(&PendingDetailLoad::Artist("artist_b".into()), None));
        // Fresh detail request on current route succeeds cleanly.
        let _ = app
            .state
            .begin_detail_request(PendingDetailLoad::Album("alb_1".into()));
        assert!(app
            .state
            .take_matching_detail_request(&PendingDetailLoad::Album("alb_1".into()), None));

        // Stale search response rejection:
        app.navigate_with(&mut cx, NavRoute::Search, NavTransition::Instant);
        app.state.search_query = "daft".into();
        let old_search_id = app.state.begin_search_request("daft");
        app.state.search_query = "punk".into();
        let new_search_id = app.state.begin_search_request("punk");
        assert!(new_search_id > old_search_id);
        assert!(!app.state.accept_search_response("daft"));
        assert!(app.state.accept_search_response("punk"));
        // Stale search_rx payload with old_search_id must be ignored by process_notifications.
        let (stx, srx) = mpsc::channel();
        let _ = stx.send((
            old_search_id,
            "daft".to_owned(),
            Some(SearchResponse {
                text: "daft".into(),
                ..Default::default()
            }),
        ));
        app.search_rx = Some(srx);
        app.process_notifications(&mut cx);
        assert!(
            app.state.search_resp.is_none(),
            "P0-3: stale search_rx response must not overwrite fresh search"
        );
        app.clear_search(&mut cx);
        assert!(!app.state.accept_search_response("punk"));
        assert!(!app.state.accept_search_response(""));

        // ------------------------------------------------------------------
        // P0-4: AuthOverlay absolute priority & safe OpenPlayer / OpenLyrics
        // ------------------------------------------------------------------
        app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);
        app.state.now_playing_open = true;
        app.state.pull_height = Some(844.0);
        app.open_choices_modal(
            &mut cx,
            "Меню",
            "",
            vec![ChoiceEntry::new(ChoiceValue::Fade(1), "1 с", false)],
        );
        app.open_connect_modal(&mut cx, ConnectSheetMode::Devices, None);
        app.show_auth_modal(&mut cx, true, false);
        assert!(app.state.auth_visible);
        assert!(!app.state.choice_open);
        assert!(!app.state.connect.sheet_open);
        assert!(app.state.pending_track.is_none());
        assert!(!app.state.now_playing_open);
        assert!(app.state.pull_height.is_none());

        // Even if choice_open were somehow active alongside non-dismissible auth_visible,
        // AuthOverlay wins Back priority and never lets Back close/navigate beneath it:
        // first Back (when onboarding not done) steps back to style picker; second Back returns false.
        app.state.choice_open = true;
        app.state.auth_pick_style = true;
        assert!(
            !app.go_back(&mut cx),
            "P0-4: locked AuthOverlay must block Back from leaking to ChoiceSheet beneath"
        );
        assert!(app.state.auth_visible);
        assert!(
            app.state.choice_open,
            "P0-4: ChoiceSheet beneath locked AuthOverlay must not be touched by Back"
        );
        // Dismissible AuthOverlay also takes strict priority over ChoiceSheet on Back.
        app.state.auth_dismissible = true;
        assert!(app.go_back(&mut cx));
        assert!(!app.state.auth_visible);
        assert!(app.state.choice_open);
        app.state.choice_open = false;
        assert!(!app.state.auth_visible);

        // Safe OpenPlayer / OpenLyrics when no track is loaded.
        render_snapshot().write().current_track_id = None;
        crate::qr_scan::push_platform_event(crate::qr_scan::PlatformEvent::OpenPlayer);
        crate::qr_scan::push_platform_event(crate::qr_scan::PlatformEvent::OpenLyrics);
        app.process_platform_events(&mut cx);
        assert!(
            !app.state.now_playing_open,
            "P0-4: OpenPlayer/OpenLyrics must ignore when current_track is None"
        );

        // With a current track, OpenPlayer closes transient ChoiceSheet and opens player cleanly.
        render_snapshot().write().current_track_id = Some("track_99".into());
        app.open_choices_modal(
            &mut cx,
            "Качество",
            "",
            vec![ChoiceEntry::new(ChoiceValue::Fade(0), "Выкл", true)],
        );
        assert!(app.state.choice_open);
        crate::qr_scan::push_platform_event(crate::qr_scan::PlatformEvent::OpenPlayer);
        app.process_platform_events(&mut cx);
        assert!(!app.state.choice_open);
        assert!(app.state.now_playing_open);
        assert!(!app.state.lyrics_open);
        app.state.now_playing_open = false;
        screens::player::finish_slide(&app.ui, &mut cx, &mut app.state, &mut app.player_driver);

        // ------------------------------------------------------------------
        // Search is opened from Home and has its own Back action in every layout.
        // ------------------------------------------------------------------
        for iface in [
            crate::state::MobileInterface::Monolith,
            crate::state::MobileInterface::LiquidGlass,
        ] {
            assert!(app.show_interface(&mut cx, iface));
            app.navigate_with(&mut cx, NavRoute::Search, NavTransition::Instant);
            app.ui
                .text_input(&mut cx, ids!(search_field.input))
                .set_text(&mut cx, "Кино");
            app.state.search_query = "Кино".into();
            screens::search::sync(&app.ui, &mut cx, &app.state, None);
            assert!(
                app.ui.view(&mut cx, ids!(btn_search_back)).visible(),
                "Search in {iface:?} must keep the Back button visible"
            );
            assert!(app.ui.view(&mut cx, ids!(btn_search_clear)).visible());
        }
        assert!(app.show_interface(&mut cx, crate::state::MobileInterface::Classic));
        app.navigate_with(&mut cx, NavRoute::Search, NavTransition::Instant);
        screens::search::sync(&app.ui, &mut cx, &app.state, None);
        assert!(
            app.ui.view(&mut cx, ids!(btn_search_back)).visible(),
            "P0-5: Classic pushed Search must keep btn_search_back visible"
        );
        app.clear_search(&mut cx);
        assert!(
            app.ui.view(&mut cx, ids!(btn_search_back)).visible(),
            "P0-5: Classic Search must keep btn_search_back visible even after clear"
        );

        // ------------------------------------------------------------------
        // P0-6: PlayerRail guards Player/Lyrics when no track is active
        // ------------------------------------------------------------------
        assert!(app.show_interface(&mut cx, crate::state::MobileInterface::LiquidGlass));
        render_snapshot().write().current_track_id = None;
        app.navigate_with(&mut cx, NavRoute::Settings, NavTransition::Instant);
        app.navigate_with(&mut cx, NavRoute::Equalizer, NavTransition::Instant);
        app.switch_player_rail(&mut cx, PlayerRailTarget::Player);
        assert!(!app.state.now_playing_open);
        assert_eq!(app.state.toast_message.as_deref(), Some("Нет активного трека"));
        app.switch_player_rail(&mut cx, PlayerRailTarget::Lyrics);
        assert!(!app.state.now_playing_open);

        // ------------------------------------------------------------------
        // P0-7: ConnectSheet 2-level Back stack + 3 PlayerRail Back stack fixes
        // ------------------------------------------------------------------
        // Note: navigating to Settings above synced AppSettings::default().mobile_reduce_motion (false);
        // re-enable reduce_motion for synchronous sheet close assertions.
        render_snapshot().write().reduce_motion = true;
        // ConnectSheet: Devices -> JoinInput -> Back (returns to Devices) -> Back (closes)
        app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);
        app.open_connect_modal(&mut cx, ConnectSheetMode::Devices, None);
        assert_eq!(app.state.connect.root_mode, ConnectSheetMode::Devices);
        assert!(!app.state.connect.connect_can_step_back());
        assert!(!app.ui.view(&mut cx, ids!(btn_connect_back)).visible());

        app.open_connect_modal(&mut cx, ConnectSheetMode::JoinInput, None);
        assert_eq!(app.state.connect.root_mode, ConnectSheetMode::Devices);
        assert_eq!(app.state.connect.sheet_mode, ConnectSheetMode::JoinInput);
        assert!(app.state.connect.connect_can_step_back());
        assert!(app.ui.view(&mut cx, ids!(btn_connect_back)).visible());

        assert!(app.go_back(&mut cx));
        assert!(app.state.connect.sheet_open);
        assert_eq!(app.state.connect.sheet_mode, ConnectSheetMode::Devices);
        assert!(!app.state.connect.connect_can_step_back());

        assert!(app.go_back(&mut cx));
        assert!(!app.state.connect.sheet_open);

        // ConnectSheet opened directly in EditDeviceName from Settings -> Back closes directly.
        app.open_connect_modal(&mut cx, ConnectSheetMode::EditDeviceName, None);
        assert_eq!(app.state.connect.root_mode, ConnectSheetMode::EditDeviceName);
        assert!(!app.state.connect.connect_can_step_back());
        assert!(!app.ui.view(&mut cx, ids!(btn_connect_back)).visible());
        assert!(app.go_back(&mut cx));
        assert!(!app.state.connect.sheet_open);

        // PlayerRail Fix #1: Settings -> Equalizer -> rail(DJ) -> Back => Settings (NOT Queue!)
        render_snapshot().write().current_track_id = Some("track_rail".into());
        app.navigate_with(&mut cx, NavRoute::Settings, NavTransition::Instant);
        app.state.eq_from_player = false;
        app.state.eq_origin = Some(NavRoute::Settings);
        app.navigate_with(&mut cx, NavRoute::Equalizer, NavTransition::Instant);
        app.switch_player_rail(&mut cx, PlayerRailTarget::Dj);
        assert_eq!(app.state.route, NavRoute::DjMix);
        assert!(!app.state.dj_entered_from_queue);
        assert!(app.go_back(&mut cx));
        assert_eq!(
            app.state.route,
            NavRoute::Settings,
            "P0-7 #1: Settings -> EQ -> rail(DJ) -> Back must return to Settings"
        );
        assert!(!app.state.now_playing_open);

        // PlayerRail Fix #2: Jam -> Queue -> rail(Player) -> rail(DJ) -> Back => Jam (NOT trapped in NowPlaying!)
        app.navigate_with(&mut cx, NavRoute::Jam, NavTransition::Instant);
        app.navigate_with(&mut cx, NavRoute::Queue, NavTransition::Instant);
        assert_eq!(app.state.rail_origin, Some(NavRoute::Jam));
        assert!(!app.state.rail_from_player);
        app.switch_player_rail(&mut cx, PlayerRailTarget::Player);
        assert!(app.state.now_playing_open);
        app.switch_player_rail(&mut cx, PlayerRailTarget::Dj);
        assert_eq!(app.state.route, NavRoute::DjMix);
        assert!(!app.state.now_playing_open);
        assert_eq!(app.state.rail_origin, Some(NavRoute::Jam));
        assert!(!app.state.rail_from_player);
        assert!(app.go_back(&mut cx));
        assert_eq!(
            app.state.route,
            NavRoute::Jam,
            "P0-7 #2: Jam -> Queue -> rail(Player) -> rail(DJ) -> Back must return to Jam"
        );
        assert!(!app.state.now_playing_open);

        // PlayerRail Fix #3: Home -> NowPlaying -> Queue -> (button "Сведение") -> DjMix -> Back => Queue -> Back => Home+NowPlaying
        app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);
        app.state.now_playing_open = true;
        app.switch_player_rail(&mut cx, PlayerRailTarget::Queue);
        assert_eq!(app.state.route, NavRoute::Queue);
        assert_eq!(app.state.rail_origin, Some(NavRoute::Home));
        assert!(app.state.rail_from_player);
        // Queue's "Сведение" button emits UiAction::Navigate(NavRoute::DjMix).
        app.dispatch_actions(&mut cx, vec![UiAction::Navigate(NavRoute::DjMix)]);
        assert_eq!(app.state.route, NavRoute::DjMix);
        assert!(app.state.dj_entered_from_queue);
        assert!(app.go_back(&mut cx));
        assert_eq!(
            app.state.route,
            NavRoute::Queue,
            "P0-7 #3: Back from DjMix entered via Queue button must return to Queue"
        );
        assert!(!app.state.now_playing_open);
        assert!(app.go_back(&mut cx));
        assert_eq!(app.state.route, NavRoute::Home);
        assert!(app.state.now_playing_open);
        assert!(app.go_back(&mut cx));
        assert!(!app.state.now_playing_open);

        // ------------------------------------------------------------------
        // P1: StudioState drawer flags, Provider mode switch closes sheets,
        //     WindowGeomChange resizes TrackActionsSheet, Rebake syncs LiquidGlass,
        //     VirtualKeyboard tracks ime_height_dp, LiquidGlass defaults nav labels ON
        // ------------------------------------------------------------------
        app.state.studio.genres_open = true;
        app.state.studio.clean_open = true;
        app.state.studio.room_manage_open = true;
        app.state.studio.preset_open = true;
        app.open_yt_input_modal(&mut cx, YtInputModalKind::Proxy, "socks5://127.0.0.1:1080");
        app.open_connect_modal(&mut cx, ConnectSheetMode::Devices, None);
        app.state.pending_track = Some((Track::default(), None));
        app.ui.view(&mut cx, ids!(track_actions)).set_visible(&mut cx, true);

        app.apply_provider_mode_reset_ui(&mut cx, MusicProviderMode::Hybrid, MusicProviderMode::YandexOnly);
        assert!(!app.state.studio.genres_open);
        assert!(!app.state.studio.clean_open);
        assert!(!app.state.studio.room_manage_open);
        assert!(!app.state.studio.preset_open);
        assert!(!app.state.choice_open);
        assert!(app.state.yt_input_modal.is_none());
        assert!(!app.state.connect.sheet_open);
        assert!(app.state.pending_track.is_none());
        assert!(!app.ui.view(&mut cx, ids!(choice_sheet)).visible());
        assert!(!app.ui.view(&mut cx, ids!(connect_sheet)).visible());
        assert!(!app.ui.view(&mut cx, ids!(track_actions)).visible());

        // IME tracking via Event::VirtualKeyboard
        app.handle_event(
            &mut cx,
            &Event::VirtualKeyboard(VirtualKeyboardEvent::DidShow {
                time: 1.0,
                height: 312.0,
            }),
        );
        assert!((app.state.ime_height_dp - 312.0).abs() < 0.01);
        assert!(app.state.is_ime_visible());
        app.handle_event(
            &mut cx,
            &Event::VirtualKeyboard(VirtualKeyboardEvent::DidHide { time: 2.0 }),
        );
        assert_eq!(app.state.ime_height_dp, 0.0);
        assert!(!app.state.is_ime_visible());

        // WindowGeomChange recalculates open TrackActionsSheet height for landscape rotation.
        app.state.pending_track = Some((Track::default(), Some((0, 1))));
        app.ui.view(&mut cx, ids!(track_actions)).set_visible(&mut cx, true);
        cx.display_context.screen_size = dvec2(844.0, 390.0);
        app.handle_event(
            &mut cx,
            &Event::WindowGeomChange(WindowGeomChangeEvent {
                window_id: CxWindowPool::id_zero(),
                old_geom: WindowGeom::default(),
                new_geom: WindowGeom::default(),
            }),
        );
        let land_h = match app
            .ui
            .widget(&cx, ids!(track_actions_panel))
            .walk(&mut cx)
            .height
        {
            Size::Fixed(h) => h,
            other => panic!("expected fixed TrackActionsSheet height, got {other:?}"),
        };
        assert!(
            land_h <= 390.0 - 24.0 + 0.5,
            "P1: landscape TrackActionsSheet height {land_h} must fit 390dp viewport"
        );
        app.state.pending_track = None;
        app.ui.view(&mut cx, ids!(track_actions)).set_visible(&mut cx, false);

        // Apply::Rebake immediately re-syncs LiquidGlass runtime out of DSL solid_mode (no 1-frame flash).
        cx.display_context.screen_size = dvec2(390.0, 844.0);
        assert!(app.show_interface(&mut cx, crate::state::MobileInterface::LiquidGlass));
        app.state.suspended = false;
        cx.reload_generation += 1;
        cx.with_vm(|vm| {
            let value = vm.with_reload(|vm| <App as AppMain>::script_mod(vm));
            <App as ScriptApply>::script_apply(
                &mut app,
                vm,
                &Apply::Rebake,
                &mut Scope::empty(),
                value,
            );
        });
        {
            use crate::widgets::NoctuneGlassPaneWidgetRefExt;
            assert!(
                !app.ui.noctune_glass_pane(&cx, ids!(liquid_glass_deck)).is_solid_mode(),
                "P1: Apply::Rebake must immediately re-sync LiquidGlass panes without 1-frame Solid flash"
            );
        }

        // Default LiquidGlass nav labels ON (all four dock captions visible), Classic defaults OFF.
        assert!(app.state.mobile_lg_nav_labels);
        assert!(app.state.effective_nav_labels(None));
        app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);
        for nav_id in [
            ids!(nav_home) as &[LiveId],
            ids!(nav_library),
            ids!(nav_jam),
            ids!(nav_settings),
        ] {
            let tab = app.ui.widget(&cx, nav_id);
            assert!(
                tab.widget(&cx, ids!(idle.caption)).visible(),
                "P1: LiquidGlass dock tab {nav_id:?} caption must be visible by default"
            );
        }
        let mut classic_st = MobileState::default();
        classic_st.interface = crate::state::MobileInterface::Classic;
        assert!(!classic_st.effective_nav_labels(Some(&noctune_cache::AppSettings::default())));

        render_snapshot().write().current_track_id = None;
        render_snapshot().write().reduce_motion = false;
    }

    #[test]
    fn wave2_liquid_glass_z_order_overlays_ime_scroll_under_rails_and_player_craft() {
        use makepad_widgets::makepad_draw::cx_draw::CxDraw;

        let _guard = snapshot_test_guard();
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        cx.display_context.screen_size = dvec2(390.0, 844.0);
        cx.display_context.safe_area_insets = SafeAreaInsets::default();

        let mut app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            App::script_from_value(vm, value)
        });
        let pass = DrawPass::new(&mut cx);
        let mut draw_list = DrawList2d::new(&mut cx);
        let draw_frame = |cx: &mut Cx, app: &App, pass: &DrawPass, list: &mut DrawList2d| {
            let size = cx.display_context.screen_size;
            pass.set_size(cx, size);
            let event = DrawEvent::default();
            let mut draw = CxDraw::new(cx, &event);
            let mut cx2d = Cx2d::new(&mut draw);
            cx2d.begin_pass(pass, None);
            list.begin_always(&mut cx2d);
            cx2d.begin_root_turtle(size, Layout::flow_down());
            let host = app.ui.widget(&cx2d, ids!(interface_host));
            let _ = host.draw_walk(&mut cx2d, &mut Scope::empty(), Walk::fixed(size.x, size.y));
            cx2d.end_pass_sized_turtle();
            list.end(&mut cx2d);
            cx2d.end_pass(pass);
        };

        // 1. P0-4 Z-order: `auth_overlay` must be STRICTLY LAST across ALL 3 shells
        //    (paints above track_actions, connect_sheet, choice_sheet, AND toast_layer).
        for (iface, container_id) in [
            (crate::state::MobileInterface::Monolith, ids!(monolith_layout) as &[LiveId]),
            (crate::state::MobileInterface::Classic, ids!(classic_layout)),
            (crate::state::MobileInterface::LiquidGlass, ids!(modals_host)),
        ] {
            assert!(app.show_interface(&mut cx, iface));
            let container = app.ui.widget(&cx, container_id);
            let mut ids_order = Vec::new();
            container.children(&mut |id, _| ids_order.push(id));
            let pos = |target: LiveId| {
                ids_order
                    .iter()
                    .position(|id| *id == target)
                    .unwrap_or_else(|| panic!("missing {target:?} in {iface:?} {container_id:?}"))
            };
            let auth_idx = pos(live_id!(auth_overlay));
            assert_eq!(
                auth_idx,
                ids_order.len() - 1,
                "P0-4: auth_overlay must be strictly last in {iface:?}: order={ids_order:?}"
            );
            assert!(pos(live_id!(track_actions)) < auth_idx);
            assert!(pos(live_id!(connect_sheet)) < auth_idx);
            assert!(pos(live_id!(choice_sheet)) < auth_idx);
            assert!(pos(live_id!(toast_layer)) < auth_idx);
        }

        // 2. LiquidGlass overlays: all 5 ID/layout fixes + frosted interiors + IME lift.
        assert!(app.show_interface(&mut cx, crate::state::MobileInterface::LiquidGlass));
        assert!(app.state.apply_palette("crimson", "graphite"));
        screens::apply_palette_all(&app.ui, &mut cx, &app.state.palette);
        screens::sync_liquid_glass_runtime(&app.ui, &mut cx, false);
        render_snapshot().write().reduce_motion = true;
        render_snapshot().write().current_track_id = Some("track-w2".into());

        // (a) `actions_scroll` exists & `sleep_strip_wrap` is visible.
        assert_ne!(
            app.ui.widget(&cx, ids!(actions_scroll)).widget_uid(),
            WidgetUid(0)
        );
        assert!(app.ui.view(&mut cx, ids!(sleep_strip_wrap)).visible());

        // (b) `connect_status_pill.label` updates live; `connect_remote_banner` lives inside
        //     `connect_devices_view` (hidden in JoinInput); `connect_grip` has ZERO overlap with
        //     `btn_connect_close`.
        app.state.connect.enabled = true;
        app.state.connect.connected = true;
        app.state.connect.is_remote = true;
        app.state.connect.active_device_name = "Studio Mac".into();
        app.open_connect_modal(&mut cx, ConnectSheetMode::Devices, None);
        assert_eq!(app.ui.label(&cx, ids!(connect_status_pill.label)).text(), "В СЕТИ");
        assert!(app.ui.view(&mut cx, ids!(connect_devices_view)).visible());
        assert!(app.ui.view(&mut cx, ids!(connect_remote_banner)).visible());
        assert_ne!(
            app.ui
                .widget(&cx, ids!(connect_devices_view))
                .widget(&cx, ids!(connect_remote_banner))
                .widget_uid(),
            WidgetUid(0),
            "connect_remote_banner must live inside connect_devices_view"
        );
        draw_frame(&mut cx, &app, &pass, &mut draw_list);
        let grip_rect = app.ui.widget(&cx, ids!(connect_grip)).area().rect(&cx);
        let close_rect = app.ui.widget(&cx, ids!(btn_connect_close)).area().rect(&cx);
        assert!(
            (grip_rect.size.y - 24.0).abs() < 0.5,
            "connect_grip height must be 24dp: got {grip_rect:?}"
        );
        assert!(
            grip_rect.pos.y + grip_rect.size.y <= close_rect.pos.y + 0.5,
            "P0-7: connect_grip overlapped btn_connect_close: grip={grip_rect:?}, close={close_rect:?}"
        );

        // (c) Frosted interior cards stay translucent (alpha < 0.25, NOT opaque #242834 bricks!).
        let mut active_card_rgba = [0.0f32; 4];
        app.ui
            .view(&mut cx, ids!(connect_active_card))
            .borrow()
            .unwrap()
            .draw_bg
            .draw_vars
            .get_instance(&mut cx, id!(color), &mut active_card_rgba);
        assert!(
            active_card_rgba[3] > 0.02 && active_card_rgba[3] < 0.25,
            "LiquidGlass connect_active_card must stay frosted translucent: got {active_card_rgba:?}"
        );

        // (d) 2-level Connect Back button: tapping btn_connect_back in JoinInput returns to Devices.
        app.open_connect_modal(&mut cx, ConnectSheetMode::JoinInput, None);
        assert!(app.ui.view(&mut cx, ids!(btn_connect_back)).visible());
        assert!(!app.ui.view(&mut cx, ids!(connect_devices_view)).visible());
        let back_uid = app
            .ui
            .widget(&cx, ids!(btn_connect_back.press_pad))
            .widget_uid();
        let back_acts = cx.capture_actions(|cx| {
            cx.widget_action(back_uid, crate::widgets::touch_pad::TouchAction::Tap);
        });
        let conn_out = screens::overlays::handle_connect_actions(
            &app.ui,
            &mut cx,
            &back_acts,
            &mut app.state,
            &mut app.sheet_driver,
        );
        assert!(
            matches!(conn_out.as_slice(), [UiAction::OpenConnectSheet(ConnectSheetMode::Devices)]),
            "tapping btn_connect_back must pop back to root_mode Devices, got {conn_out:?}"
        );

        // (e) IME lift on ConnectSheet JoinInput + dock hidden while IME is active.
        app.open_connect_modal(&mut cx, ConnectSheetMode::JoinInput, None);
        app.handle_event(
            &mut cx,
            &Event::VirtualKeyboard(VirtualKeyboardEvent::DidShow {
                time: 1.0,
                height: 312.0,
            }),
        );
        let lifted_margin = app.ui.widget(&cx, ids!(connect_panel)).walk(&mut cx).margin.bottom;
        assert!(
            lifted_margin > 150.0,
            "IME DidShow must lift connect_panel above keyboard: got margin.bottom={lifted_margin}"
        );
        assert!(
            !screens::panel_visible(&app.ui, &mut cx, ids!(liquid_glass_deck)),
            "floating liquid_glass_deck must hide while IME keyboard is open"
        );
        app.handle_event(
            &mut cx,
            &Event::VirtualKeyboard(VirtualKeyboardEvent::DidHide { time: 2.0 }),
        );
        assert_eq!(app.ui.widget(&cx, ids!(connect_panel)).walk(&mut cx).margin.bottom, 0.0);
        screens::overlays::close_connect_sheet(&app.ui, &mut cx, &mut app.state, &mut app.sheet_driver);

        // (f) IME lift on ChoiceSheet yt_input_modal.
        app.open_yt_input_modal(&mut cx, YtInputModalKind::Proxy, "socks5://127.0.0.1:1080");
        app.handle_event(
            &mut cx,
            &Event::VirtualKeyboard(VirtualKeyboardEvent::DidShow {
                time: 3.0,
                height: 300.0,
            }),
        );
        let choice_lifted = app.ui.widget(&cx, ids!(choice_panel)).walk(&mut cx).margin.bottom;
        assert!(
            choice_lifted > 150.0,
            "IME DidShow must lift choice_panel for yt_input_box: got {choice_lifted}"
        );
        app.handle_event(
            &mut cx,
            &Event::VirtualKeyboard(VirtualKeyboardEvent::DidHide { time: 4.0 }),
        );
        screens::overlays::close_choices(&app.ui, &mut cx, &mut app.state, &mut app.sheet_driver);

        // 3. Stats keeps mini_player visible in LiquidGlass (no dock jump 133 -> 74),
        //    and live-glass rails on Queue/DJ/EQ use overlay_under + sample_backdrop & never ghost.
        app.navigate_with(&mut cx, NavRoute::Stats, NavTransition::Instant);
        assert!(app.ui.view(&mut cx, ids!(mini_player)).visible());
        assert!(screens::panel_visible(&app.ui, &mut cx, ids!(liquid_glass_deck)));

        use crate::widgets::NoctuneGlassPaneWidgetRefExt;
        for (route, rail_id) in [
            (NavRoute::Queue, ids!(queue_rail) as &[LiveId]),
            (NavRoute::DjMix, ids!(dj_rail)),
            (NavRoute::Equalizer, ids!(eq_rail)),
        ] {
            app.navigate_with(&mut cx, route, NavTransition::Instant);
            let pane = app.ui.noctune_glass_pane(&cx, rail_id);
            assert!(
                pane.overlay_under() && pane.sample_backdrop(),
                "LiquidGlass {rail_id:?} must use overlay_under + sample_backdrop"
            );
            assert!(screens::panel_visible(&app.ui, &mut cx, rail_id));
            // Opening NowPlayingOverlay must immediately hide route rail (no ghost rail!).
            app.state.now_playing_open = true;
            screens::player::sync(&app.ui, &mut cx, &app.state, None);
            assert!(
                !screens::panel_visible(&app.ui, &mut cx, rail_id),
                "route rail {rail_id:?} must hide when NowPlayingOverlay is open"
            );
            app.state.now_playing_open = false;
            screens::player::sync(&app.ui, &mut cx, &app.state, None);
        }

        // 4. DjMix back preview honors `dj_entered_from_queue`.
        app.state.route = NavRoute::DjMix;
        app.state.rail_origin = Some(NavRoute::Settings);
        app.state.dj_entered_from_queue = false;
        assert_eq!(
            screens::route_back_preview(&app.state),
            (true, Some(live_id!(page_settings)))
        );
        app.state.dj_entered_from_queue = true;
        assert_eq!(
            screens::route_back_preview(&app.state),
            (true, Some(live_id!(page_queue)))
        );

        // 5. Player Clear pills height == 48dp & narrow 320x568 viewport keeps np_quality_pill uncrushed.
        cx.display_context.screen_size = dvec2(320.0, 568.0);
        app.state.now_playing_open = true;
        screens::player::sync(&app.ui, &mut cx, &app.state, None);
        draw_frame(&mut cx, &app, &pass, &mut draw_list);
        for pill_id in [
            ids!(np_pill_close) as &[LiveId],
            ids!(np_pill_quality),
            ids!(np_pill_actions),
        ] {
            let r = app.ui.widget(&cx, pill_id).area().rect(&cx);
            assert!(
                (r.size.y - 48.0).abs() < 0.5,
                "{pill_id:?} must be 48dp tall without clipping children: got {r:?}"
            );
        }
        let q_rect = app.ui.widget(&cx, ids!(np_pill_quality)).area().rect(&cx);
        assert!(
            q_rect.size.x >= 48.0,
            "np_pill_quality got crushed on 320x568: got {q_rect:?}"
        );

        // Ambient glow produces vivid non-black wash for both track & fallback.
        let (gp, gs) = screens::player::compute_player_glow_colors(&app.state.palette, None);
        assert!(gp.x + gp.y + gp.z > app.state.palette.bg_outer.x + app.state.palette.bg_outer.y + app.state.palette.bg_outer.z + 0.08);
        assert!(gs.x + gs.y + gs.z > 0.08);

        render_snapshot().write().current_track_id = None;
        render_snapshot().write().reduce_motion = false;
    }

    fn test_draw_frame(cx: &mut Cx, app: &App, pass: &DrawPass, list: &mut DrawList2d) {
        use makepad_widgets::makepad_draw::cx_draw::CxDraw;
        let size = cx.display_context.screen_size;
        pass.set_size(cx, size);
        let event = DrawEvent::default();
        let mut draw = CxDraw::new(cx, &event);
        let mut cx2d = Cx2d::new(&mut draw);
        cx2d.begin_pass(pass, None);
        list.begin_always(&mut cx2d);
        cx2d.begin_root_turtle(size, Layout::flow_down());
        let host = app.ui.widget(&cx2d, ids!(interface_host));
        let _ = host.draw_walk(&mut cx2d, &mut Scope::empty(), Walk::fixed(size.x, size.y));
        cx2d.end_pass_sized_turtle();
        list.end(&mut cx2d);
        cx2d.end_pass(pass);
    }

    fn test_tap_point(app: &mut App, cx: &mut Cx, pos: Vec2d) {
        use makepad_widgets::event::{MouseButton, MouseDownEvent, MouseUpEvent};
        cx.fingers.first_mouse_button = Some((MouseButton::PRIMARY, CxWindowPool::id_zero()));
        let down = Event::MouseDown(MouseDownEvent {
            abs: pos,
            button: MouseButton::PRIMARY,
            window_id: CxWindowPool::id_zero(),
            modifiers: KeyModifiers::default(),
            handled: std::cell::Cell::new(Area::Empty),
            time: 1.0,
        });
        let up = Event::MouseUp(MouseUpEvent {
            abs: pos,
            button: MouseButton::PRIMARY,
            window_id: CxWindowPool::id_zero(),
            modifiers: KeyModifiers::default(),
            time: 1.05,
        });
        let acts_down = cx.capture_actions(|cx| app.handle_event(cx, &down));
        if !acts_down.is_empty() {
            app.handle_event(cx, &Event::Actions(acts_down));
        }
        let acts_up = cx.capture_actions(|cx| app.handle_event(cx, &up));
        if !acts_up.is_empty() {
            app.handle_event(cx, &Event::Actions(acts_up));
        }
        cx.fingers = Default::default();
    }

    fn rect_center(r: Rect) -> Vec2d {
        dvec2(r.pos.x + r.size.x * 0.5, r.pos.y + r.size.y * 0.5)
    }

    #[test]
    fn wave3a_1_liquid_glass_sheet_coordinate_hit_tests_and_modal_exclusion() {
        let _guard = snapshot_test_guard();
        render_snapshot().write().reduce_motion = true;

        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        cx.display_context.screen_size = dvec2(390.0, 844.0);
        cx.display_context.safe_area_insets = SafeAreaInsets::default();

        let mut app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            App::script_from_value(vm, value)
        });
        let pass = DrawPass::new(&mut cx);
        let mut draw_list = DrawList2d::new(&mut cx);
        assert!(app.show_interface(&mut cx, crate::state::MobileInterface::LiquidGlass));
        app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);

        // (a) LiquidGlass TrackActionsSheet: tap non-interactive `actions_header_div` inside panel stays open;
        //     tap in `actions_scrim` closes.
        app.state.pending_track = Some((
            Track {
                id: "t1".into(),
                title: "Test Track".into(),
                ..Default::default()
            },
            None,
        ));
        app.ui.label(&cx, ids!(action_title)).set_text(&mut cx, "Test Track");
        app.resync_open_sheets(&mut cx);
        test_draw_frame(&mut cx, &app, &pass, &mut draw_list);

        let ta_scrim_r = app.ui.widget(&cx, ids!(actions_scrim)).area().rect(&cx);
        let ta_panel_r = app.ui.widget(&cx, ids!(track_actions_panel)).area().rect(&cx);
        let ta_div_r = app.ui.widget(&cx, ids!(actions_header_div)).area().rect(&cx);
        assert!(ta_scrim_r.size.y > 40.0 && ta_div_r.size.x > 10.0);
        assert!(
            ta_scrim_r.pos.y + ta_scrim_r.size.y <= ta_panel_r.pos.y + 0.5,
            "actions_scrim must end strictly above track_actions_panel: scrim={ta_scrim_r:?}, panel={ta_panel_r:?}"
        );
        test_tap_point(&mut app, &mut cx, rect_center(ta_div_r));
        assert!(
            app.state.pending_track.is_some() && app.ui.view(&cx, ids!(track_actions)).visible(),
            "P0-NEW-1: tapping inside TrackActionsSheet actions_header_div must NOT fall through to actions_scrim"
        );
        test_tap_point(&mut app, &mut cx, rect_center(ta_scrim_r));
        assert!(
            app.state.pending_track.is_none() && !app.ui.view(&cx, ids!(track_actions)).visible(),
            "P0-NEW-1: tapping actions_scrim above panel must close TrackActionsSheet"
        );

        // (b) LiquidGlass ChoiceSheet: tap inside `choice_title` stays open; tap in `choice_scrim` closes.
        app.open_choices_modal(
            &mut cx,
            "Выбор качества",
            "Выберите поток",
            vec![
                ChoiceEntry::new(ChoiceValue::SleepMinutes(Some(15)), "15 минут", false),
                ChoiceEntry::new(ChoiceValue::SleepMinutes(Some(30)), "30 минут", false),
            ],
        );
        test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
        let ch_scrim_r = app.ui.widget(&cx, ids!(choice_scrim)).area().rect(&cx);
        let ch_panel_r = app.ui.widget(&cx, ids!(choice_panel)).area().rect(&cx);
        let ch_title_r = app.ui.widget(&cx, ids!(choice_title)).area().rect(&cx);
        assert!(ch_scrim_r.size.y > 40.0 && ch_title_r.size.x > 10.0);
        assert!(
            ch_scrim_r.pos.y + ch_scrim_r.size.y <= ch_panel_r.pos.y + 0.5,
            "choice_scrim must end strictly above choice_panel: scrim={ch_scrim_r:?}, panel={ch_panel_r:?}"
        );
        test_tap_point(&mut app, &mut cx, rect_center(ch_title_r));
        assert!(
            app.state.choice_open && app.ui.view(&cx, ids!(choice_sheet)).visible(),
            "P0-NEW-1: tapping inside ChoiceSheet choice_title must NOT fall through to choice_scrim"
        );
        test_tap_point(&mut app, &mut cx, rect_center(ch_scrim_r));
        assert!(
            !app.state.choice_open && !app.ui.view(&cx, ids!(choice_sheet)).visible(),
            "P0-NEW-1: tapping choice_scrim above panel must close ChoiceSheet"
        );

        // (c) LiquidGlass ConnectSheet: taps inside active_card, qr_view, and spake2_code stay open; scrim closes.
        app.open_connect_modal(&mut cx, ConnectSheetMode::Devices, None);
        test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
        let co_scrim_r = app.ui.widget(&cx, ids!(connect_scrim)).area().rect(&cx);
        let co_panel_r = app.ui.widget(&cx, ids!(connect_panel)).area().rect(&cx);
        let co_card_r = app.ui.widget(&cx, ids!(connect_active_card)).area().rect(&cx);
        assert!(co_scrim_r.size.y > 40.0 && co_card_r.size.y > 20.0);
        assert!(
            co_scrim_r.pos.y + co_scrim_r.size.y <= co_panel_r.pos.y + 0.5,
            "connect_scrim must end strictly above connect_panel: scrim={co_scrim_r:?}, panel={co_panel_r:?}"
        );
        test_tap_point(&mut app, &mut cx, rect_center(co_card_r));
        assert!(
            app.state.connect.sheet_open && app.ui.view(&cx, ids!(connect_sheet)).visible(),
            "P0-NEW-1: tapping connect_active_card must NOT dismiss ConnectSheet"
        );

        app.open_connect_modal(&mut cx, ConnectSheetMode::ShowQr, None);
        test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
        let qr_r = app.ui.widget(&cx, ids!(connect_qr_view)).area().rect(&cx);
        assert!(qr_r.size.x > 40.0 && qr_r.size.y > 40.0);
        test_tap_point(&mut app, &mut cx, rect_center(qr_r));
        assert!(
            app.state.connect.sheet_open,
            "P0-NEW-1: tapping connect_qr_view must NOT dismiss ConnectSheet"
        );

        app.open_connect_modal(&mut cx, ConnectSheetMode::CreateCode, None);
        test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
        let code_r = app.ui.widget(&cx, ids!(connect_spake2_code)).area().rect(&cx);
        assert!(code_r.size.x > 10.0 && code_r.size.y > 10.0);
        test_tap_point(&mut app, &mut cx, rect_center(code_r));
        assert!(
            app.state.connect.sheet_open,
            "P0-NEW-1: tapping connect_spake2_code must NOT dismiss ConnectSheet"
        );

        let co_scrim_r2 = app.ui.widget(&cx, ids!(connect_scrim)).area().rect(&cx);
        test_tap_point(&mut app, &mut cx, rect_center(co_scrim_r2));
        assert!(
            !app.state.connect.sheet_open && !app.ui.view(&cx, ids!(connect_sheet)).visible(),
            "P0-NEW-1: tapping connect_scrim above panel must close ConnectSheet"
        );

        // (d) P1-5: Strict modal mutual exclusion & priority order.
        app.open_choices_modal(
            &mut cx,
            "A",
            "",
            vec![ChoiceEntry::new(ChoiceValue::SleepMinutes(Some(15)), "15", false)],
        );
        assert!(app.state.choice_open);
        app.open_connect_modal(&mut cx, ConnectSheetMode::Devices, None);
        assert!(!app.state.choice_open, "opening ConnectSheet must close ChoiceSheet");
        assert!(app.state.connect.sheet_open);
        app.open_choices_modal(
            &mut cx,
            "B",
            "",
            vec![ChoiceEntry::new(ChoiceValue::SleepMinutes(Some(30)), "30", false)],
        );
        assert!(!app.state.connect.sheet_open, "opening ChoiceSheet must close ConnectSheet");
        assert!(app.state.choice_open);
        screens::overlays::close_choices(&app.ui, &mut cx, &mut app.state, &mut app.sheet_driver);

        // Auth blocks all modal openers and outranks pending_track in overlays::handle_actions.
        app.state.auth_visible = true;
        app.open_choices_modal(
            &mut cx,
            "Blocked",
            "",
            vec![ChoiceEntry::new(ChoiceValue::SleepMinutes(Some(15)), "15", false)],
        );
        assert!(!app.state.choice_open);
        app.open_connect_modal(&mut cx, ConnectSheetMode::Devices, None);
        assert!(!app.state.connect.sheet_open);
        app.open_yt_input_modal(&mut cx, YtInputModalKind::Proxy, "socks5://127.0.0.1:1080");
        assert!(!app.state.choice_open);

        app.state.pending_track = Some((Track::default(), None));
        let back_uid = app.ui.widget(&cx, ids!(btn_actions_back.press_pad)).widget_uid();
        let tap_acts = cx.capture_actions(|cx| {
            cx.widget_action(back_uid, crate::widgets::touch_pad::TouchAction::Tap);
        });
        let _ = screens::overlays::handle_actions(&app.ui, &mut cx, &tap_acts, &mut app.state);
        assert!(
            app.state.pending_track.is_some(),
            "P1-5: auth_visible must take priority over pending_track in overlays::handle_actions"
        );
        app.state.auth_visible = false;

        // pending_track takes priority over pull_height in go_back_inner.
        app.state.pull_height = Some(844.0);
        assert!(app.go_back(&mut cx));
        assert!(
            app.state.pending_track.is_none(),
            "P1-5: go_back must close TrackActions before pull_height"
        );

        render_snapshot().write().reduce_motion = false;
    }

    #[test]
    fn wave3a_2_ime_background_resume_restores_dock_and_sheet_lift_all_themes() {
        let _guard = snapshot_test_guard();
        render_snapshot().write().reduce_motion = true;
        render_snapshot().write().current_track_id = Some("t1".into());

        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        cx.display_context.screen_size = dvec2(390.0, 844.0);
        cx.display_context.safe_area_insets = SafeAreaInsets::default();

        let mut app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            App::script_from_value(vm, value)
        });

        let dock_visible = |app: &App, cx: &mut Cx, iface: crate::state::MobileInterface| match iface {
            crate::state::MobileInterface::Monolith => app.ui.view(cx, ids!(monolith_deck)).visible(),
            crate::state::MobileInterface::LiquidGlass => {
                screens::panel_visible(&app.ui, cx, ids!(liquid_glass_deck))
            }
            crate::state::MobileInterface::Classic => app.ui.view(cx, ids!(classic_deck)).visible(),
        };

        for iface in [
            crate::state::MobileInterface::Monolith,
            crate::state::MobileInterface::LiquidGlass,
            crate::state::MobileInterface::Classic,
        ] {
            assert!(app.show_interface(&mut cx, iface));
            app.navigate_with(&mut cx, NavRoute::Search, NavTransition::Instant);
            assert!(
                dock_visible(&app, &mut cx, iface),
                "dock must start visible on Search in {iface:?}"
            );

            // (a) Without DidHide: ChoiceSheet (yt_input_modal) + Background -> Resume restores dock & resets lift.
            app.open_yt_input_modal(&mut cx, YtInputModalKind::Proxy, "socks5://127.0.0.1:1080");
            app.handle_event(
                &mut cx,
                &Event::VirtualKeyboard(VirtualKeyboardEvent::DidShow {
                    time: 1.0,
                    height: 300.0,
                }),
            );
            assert!(
                !dock_visible(&app, &mut cx, iface),
                "dock must hide while IME is open in {iface:?}"
            );
            assert!(
                app.ui.widget(&cx, ids!(choice_panel)).walk(&mut cx).margin.bottom > 100.0,
                "choice_panel must lift while IME is open in {iface:?}"
            );
            app.handle_event(&mut cx, &Event::Background);
            app.handle_event(&mut cx, &Event::Resume);
            assert!(
                dock_visible(&app, &mut cx, iface),
                "P0-NEW-2: dock must restore after Background->Resume without DidHide in {iface:?}"
            );
            assert_eq!(
                app.ui.widget(&cx, ids!(choice_panel)).walk(&mut cx).margin.bottom,
                0.0,
                "P0-NEW-2: choice_panel IME lift must reset after Background->Resume in {iface:?}"
            );
            screens::overlays::close_choices(&app.ui, &mut cx, &mut app.state, &mut app.sheet_driver);

            // (b) Without DidHide: ConnectSheet (JoinInput) + Pause -> Foreground restores dock & resets lift.
            app.open_connect_modal(&mut cx, ConnectSheetMode::JoinInput, None);
            app.handle_event(
                &mut cx,
                &Event::VirtualKeyboard(VirtualKeyboardEvent::DidShow {
                    time: 2.0,
                    height: 300.0,
                }),
            );
            assert!(!dock_visible(&app, &mut cx, iface));
            assert!(
                app.ui.widget(&cx, ids!(connect_panel)).walk(&mut cx).margin.bottom > 100.0,
                "connect_panel must lift while IME is open in {iface:?}"
            );
            app.handle_event(&mut cx, &Event::Pause);
            app.handle_event(&mut cx, &Event::Foreground);
            assert!(
                dock_visible(&app, &mut cx, iface),
                "P0-NEW-2: dock must restore after Pause->Foreground in {iface:?}"
            );
            assert_eq!(
                app.ui.widget(&cx, ids!(connect_panel)).walk(&mut cx).margin.bottom,
                0.0,
                "P0-NEW-2: connect_panel IME lift must reset after Pause->Foreground in {iface:?}"
            );
            screens::overlays::close_connect_sheet(
                &app.ui,
                &mut cx,
                &mut app.state,
                &mut app.sheet_driver,
            );

            // (c) With DidHide interleaved between Background & Resume.
            app.handle_event(
                &mut cx,
                &Event::VirtualKeyboard(VirtualKeyboardEvent::DidShow {
                    time: 3.0,
                    height: 300.0,
                }),
            );
            assert!(!dock_visible(&app, &mut cx, iface));
            app.handle_event(&mut cx, &Event::Background);
            app.handle_event(
                &mut cx,
                &Event::VirtualKeyboard(VirtualKeyboardEvent::DidHide { time: 4.0 }),
            );
            app.handle_event(&mut cx, &Event::Resume);
            assert!(
                dock_visible(&app, &mut cx, iface),
                "P0-NEW-2: dock must stay visible after Background->DidHide->Resume in {iface:?}"
            );
        }

        // P1-8: LiquidGlass Queue `queue_bottom_actions.margin.bottom` collapses to 0 while IME is open.
        assert!(app.show_interface(&mut cx, crate::state::MobileInterface::LiquidGlass));
        app.navigate_with(&mut cx, NavRoute::Queue, NavTransition::Instant);
        let base_margin = app
            .ui
            .view(&cx, ids!(queue_bottom_actions))
            .borrow()
            .unwrap()
            .walk
            .margin
            .bottom;
        assert!((base_margin - 68.0).abs() < 0.5, "expected 68.0, got {base_margin}");
        app.handle_event(
            &mut cx,
            &Event::VirtualKeyboard(VirtualKeyboardEvent::DidShow {
                time: 5.0,
                height: 300.0,
            }),
        );
        let ime_margin = app
            .ui
            .view(&cx, ids!(queue_bottom_actions))
            .borrow()
            .unwrap()
            .walk
            .margin
            .bottom;
        assert_eq!(ime_margin, 0.0, "P1-8: queue_bottom_actions margin must be 0.0 while IME open");
        app.handle_event(&mut cx, &Event::Background);
        app.handle_event(&mut cx, &Event::Resume);
        let restored_margin = app
            .ui
            .view(&cx, ids!(queue_bottom_actions))
            .borrow()
            .unwrap()
            .walk
            .margin
            .bottom;
        assert!(
            (restored_margin - 68.0).abs() < 0.5,
            "P1-8: queue_bottom_actions margin must restore to 68.0 after Resume, got {restored_margin}"
        );

        render_snapshot().write().current_track_id = None;
        render_snapshot().write().reduce_motion = false;
    }

    #[test]
    fn wave3a_3_async_guards_detail_behind_sheets_yt_versions_under_auth_and_stale_search_failed() {
        let _guard = snapshot_test_guard();
        let _ = runtime::drain_notifications();
        render_snapshot().write().reduce_motion = true;

        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        cx.display_context.screen_size = dvec2(390.0, 844.0);
        let mut app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            App::script_from_value(vm, value)
        });
        assert!(app.show_interface(&mut cx, crate::state::MobileInterface::LiquidGlass));
        app.navigate_with(&mut cx, NavRoute::Search, NavTransition::Instant);

        // (a) ArtistLoaded / AlbumLoaded / PlaylistLoaded blocked while ANY sheet is open.
        for sheet_kind in 0..3 {
            app.navigate_with(&mut cx, NavRoute::Search, NavTransition::Instant);
            match sheet_kind {
                0 => app.open_connect_modal(&mut cx, ConnectSheetMode::Devices, None),
                1 => {
                    app.state.pending_track = Some((Track::default(), None));
                    app.ui.view(&cx, ids!(track_actions)).set_visible(&mut cx, true);
                }
                _ => app.open_choices_modal(
                    &mut cx,
                    "Sheet",
                    "",
                    vec![ChoiceEntry::new(ChoiceValue::SleepMinutes(Some(15)), "15", false)],
                ),
            }

            // ArtistLoaded
            app.state
                .begin_detail_request(PendingDetailLoad::Artist("art-1".into()));
            let mut artist_info = ArtistBriefInfo::default();
            artist_info.artist.id = "art-1".into();
            artist_info.artist.name = "Artist 1".into();
            runtime::push_test_notification(CoreNotification::ArtistLoaded(artist_info));
            app.process_notifications(&mut cx);
            assert_eq!(
                app.state.route,
                NavRoute::Search,
                "P0-3: ArtistLoaded hijacked route behind open sheet #{sheet_kind}"
            );
            assert!(
                !app.state
                    .take_matching_detail_failure(&PendingDetailLoad::Artist("art-1".into())),
                "P0-3: take_matching_detail_failure must reject behind open sheet #{sheet_kind}"
            );

            // AlbumLoaded
            app.state
                .begin_detail_request(PendingDetailLoad::Album("alb-1".into()));
            let mut album = AlbumWithTracks::default();
            album.id = "alb-1".into();
            album.title = "Album 1".into();
            album.volumes = vec![vec![Track {
                id: "tr-1".into(),
                title: "Song 1".into(),
                ..Default::default()
            }]];
            runtime::push_test_notification(CoreNotification::AlbumLoaded(album));
            app.process_notifications(&mut cx);
            assert_eq!(
                app.state.route,
                NavRoute::Search,
                "P0-3: AlbumLoaded hijacked route behind open sheet #{sheet_kind}"
            );

            // PlaylistLoaded
            app.state.begin_detail_request(PendingDetailLoad::Playlist {
                owner_uid: 42,
                kind: 7,
            });
            let mut pl = Playlist::default();
            pl.uid = 42;
            pl.kind = 7;
            pl.title = "PL 1".into();
            runtime::push_test_notification(CoreNotification::PlaylistLoaded(pl));
            app.process_notifications(&mut cx);
            assert_eq!(
                app.state.route,
                NavRoute::Search,
                "P0-3: PlaylistLoaded hijacked route behind open sheet #{sheet_kind}"
            );

            app.close_sibling_sheets(&mut cx, false, false, false);
        }

        // (b) YtVersionsLoaded while auth_visible == true must NOT open ChoiceSheet.
        app.state.auth_visible = true;
        app.state.yt_versions_sheet = YtVersionsSheetState {
            track: Some(Track {
                id: "ym-99".into(),
                title: "Track 99".into(),
                ..Default::default()
            }),
            loading: true,
            ..Default::default()
        };
        let yt_track = noctune_ytmusic::YtTrack {
            video_id: "vid-1".into(),
            title: "Track 99 (YT)".into(),
            artists: vec![],
            album: None,
            duration_secs: Some(200),
            cover_url: None,
            category: noctune_ytmusic::YtTrackCategory::Song,
            is_explicit: false,
            views_text: None,
        };
        runtime::push_test_notification(CoreNotification::YtVersionsLoaded {
            track_id: "ym-99".into(),
            versions: vec![yt_track],
        });
        app.process_notifications(&mut cx);
        assert!(
            !app.state.choice_open,
            "P0-3: YtVersionsLoaded must NOT open ChoiceSheet under AuthOverlay"
        );
        app.state.auth_visible = false;

        // (c) Stale SearchFailed from "A" while "B" is active must NOT clear search_in_progress or show toast.
        app.state.search_query = "A".into();
        let req_a = app.state.begin_search_request("A");
        app.state.search_query = "B".into();
        let req_b = app.state.begin_search_request("B");
        {
            let mut snap = render_snapshot().write();
            snap.search_in_progress = true;
            snap.search_failed = false;
        }
        screens::overlays::clear_toast(&app.ui, &mut cx, &mut app.state);

        runtime::push_test_notification(CoreNotification::SearchFailed {
            query: "A".into(),
            request_id: Some(req_a),
            error: "network reset".into(),
        });
        app.process_notifications(&mut cx);
        assert!(
            render_snapshot().read().search_in_progress,
            "P0-3: stale SearchFailed for query A must NOT clear search_in_progress for active query B"
        );
        assert!(
            app.state.toast_message.is_none(),
            "P0-3: stale SearchFailed for query A must NOT show toast while query B is active"
        );

        // Matching SearchFailed for active query B IS accepted.
        runtime::push_test_notification(CoreNotification::SearchFailed {
            query: "B".into(),
            request_id: Some(req_b),
            error: "offline".into(),
        });
        app.process_notifications(&mut cx);
        assert!(
            !render_snapshot().read().search_in_progress,
            "matching SearchFailed for active query B must finish search_in_progress"
        );
        assert!(app.state.toast_message.is_some());

        // Cleared search rejects any late SearchFailed.
        app.state.search_query.clear();
        let _ = app.state.invalidate_search_request();
        assert!(!app.state.accept_search_failure(Some(req_b), Some("B")));

        render_snapshot().write().search_in_progress = false;
        render_snapshot().write().search_failed = false;
        render_snapshot().write().reduce_motion = false;
    }

    #[test]
    fn wave3a_4_monolith_classic_and_lg_sheet_grips_never_overlap_header_controls() {
        let _guard = snapshot_test_guard();
        render_snapshot().write().reduce_motion = true;

        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        cx.display_context.screen_size = dvec2(390.0, 844.0);
        cx.display_context.safe_area_insets = SafeAreaInsets::default();

        let mut app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            App::script_from_value(vm, value)
        });
        let pass = DrawPass::new(&mut cx);
        let mut draw_list = DrawList2d::new(&mut cx);

        for iface in [
            crate::state::MobileInterface::Monolith,
            crate::state::MobileInterface::Classic,
            crate::state::MobileInterface::LiquidGlass,
        ] {
            assert!(app.show_interface(&mut cx, iface));
            app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);

            // ConnectSheet in JoinInput (stepped from Devices so btn_connect_back is visible!).
            app.open_connect_modal(&mut cx, ConnectSheetMode::Devices, None);
            app.open_connect_modal(&mut cx, ConnectSheetMode::JoinInput, None);
            test_draw_frame(&mut cx, &app, &pass, &mut draw_list);

            let grip_r = app.ui.widget(&cx, ids!(connect_grip)).area().rect(&cx);
            let back_r = app.ui.widget(&cx, ids!(btn_connect_back)).area().rect(&cx);
            let close_r = app.ui.widget(&cx, ids!(btn_connect_close)).area().rect(&cx);
            assert!(grip_r.size.y > 0.0 && back_r.size.y > 0.0 && close_r.size.y > 0.0);
            assert!(
                grip_r.pos.y + grip_r.size.y <= back_r.pos.y + 0.5,
                "P0-7 ({iface:?}): connect_grip overlaps btn_connect_back: grip={grip_r:?}, back={back_r:?}"
            );
            assert!(
                grip_r.pos.y + grip_r.size.y <= close_r.pos.y + 0.5,
                "P0-7 ({iface:?}): connect_grip overlaps btn_connect_close: grip={grip_r:?}, close={close_r:?}"
            );
            screens::overlays::close_connect_sheet(
                &app.ui,
                &mut cx,
                &mut app.state,
                &mut app.sheet_driver,
            );

            // ChoiceSheet
            app.open_choices_modal(
                &mut cx,
                "Выбор",
                "Подсказка",
                vec![ChoiceEntry::new(ChoiceValue::SleepMinutes(Some(15)), "15", false)],
            );
            test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
            let cgrip_r = app.ui.widget(&cx, ids!(choice_grip)).area().rect(&cx);
            let ctitle_r = app.ui.widget(&cx, ids!(choice_title)).area().rect(&cx);
            assert!(cgrip_r.size.y > 0.0 && ctitle_r.size.y > 0.0);
            assert!(
                cgrip_r.pos.y + cgrip_r.size.y <= ctitle_r.pos.y + 0.5,
                "P0-7 ({iface:?}): choice_grip overlaps choice_title: grip={cgrip_r:?}, title={ctitle_r:?}"
            );
            screens::overlays::close_choices(
                &app.ui,
                &mut cx,
                &mut app.state,
                &mut app.sheet_driver,
            );
        }

        render_snapshot().write().reduce_motion = false;
    }

    #[test]
    fn wave3a_5_liquid_glass_ghost_rails_and_pull_dock_stay_hidden() {
        let _guard = snapshot_test_guard();
        render_snapshot().write().reduce_motion = false;
        render_snapshot().write().current_track_id = Some("t1".into());

        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        cx.display_context.screen_size = dvec2(390.0, 844.0);
        cx.display_context.safe_area_insets = SafeAreaInsets::default();

        let mut app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            App::script_from_value(vm, value)
        });
        let pass = DrawPass::new(&mut cx);
        let mut draw_list = DrawList2d::new(&mut cx);
        assert!(app.show_interface(&mut cx, crate::state::MobileInterface::LiquidGlass));
        app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);
        test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
        let stage_uid = app.ui.widget(&cx, ids!(content_area)).widget_uid();

        for (route, page_id, rail_id) in [
            (NavRoute::Queue, live_id!(page_queue), ids!(queue_rail) as &[LiveId]),
            (NavRoute::DjMix, live_id!(page_dj), ids!(dj_rail)),
            (NavRoute::Equalizer, live_id!(page_eq), ids!(eq_rail)),
        ] {
            app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);
            // Push transition: rail must stay hidden even when `sync_all` runs mid-transition!
            app.navigate_with(&mut cx, route, NavTransition::Push);
            assert!(app.ui.route_stage(&cx, ids!(content_area)).is_transitioning());
            screens::sync_all(&app.ui, &mut cx, &app.state, None);
            assert!(
                !screens::panel_visible(&app.ui, &mut cx, rail_id),
                "P1-1: ghost rail {rail_id:?} appeared during Push transition + sync_all"
            );

            // TransitionFinished restores rail cleanly.
            app.ui
                .route_stage(&cx, ids!(content_area))
                .finish_immediately(&mut cx);
            let fin_acts = cx.capture_actions(|cx| {
                cx.widget_action(stage_uid, RouteStageAction::TransitionFinished);
            });
            app.handle_actions(&mut cx, &fin_acts);
            assert!(
                screens::panel_visible(&app.ui, &mut cx, rail_id),
                "P1-1: rail {rail_id:?} must restore after TransitionFinished"
            );

            // InteractiveBackStarted hides rail immediately; InteractiveBackCancelled restores it.
            let start_acts = cx.capture_actions(|cx| {
                cx.widget_action(
                    stage_uid,
                    RouteStageAction::InteractiveBackStarted {
                        under_page: Some(live_id!(page_home)),
                    },
                );
            });
            app.handle_actions(&mut cx, &start_acts);
            assert!(
                !screens::panel_visible(&app.ui, &mut cx, rail_id),
                "P1-1: rail {rail_id:?} must hide immediately on InteractiveBackStarted"
            );
            let cancel_acts = cx.capture_actions(|cx| {
                cx.widget_action(stage_uid, RouteStageAction::InteractiveBackCancelled);
            });
            app.handle_actions(&mut cx, &cancel_acts);
            assert!(
                screens::panel_visible(&app.ui, &mut cx, rail_id),
                "P1-1: rail {rail_id:?} must restore on InteractiveBackCancelled"
            );

            // Pop transition: rail stays hidden even when `sync_all` runs mid-transition.
            app.ui.route_stage(&cx, ids!(content_area)).start_pop(
                &mut cx,
                page_id,
                Some(live_id!(page_home)),
                false,
            );
            assert!(app.ui.route_stage(&cx, ids!(content_area)).is_transitioning());
            screens::sync_all(&app.ui, &mut cx, &app.state, None);
            assert!(
                !screens::panel_visible(&app.ui, &mut cx, rail_id),
                "P1-1: ghost rail {rail_id:?} appeared during Pop transition + sync_all"
            );
            app.ui
                .route_stage(&cx, ids!(content_area))
                .finish_immediately(&mut cx);
        }

        // Pull-dock & slide-dock: during pull_height / player_slide, `liquid_glass_deck` stays visible
        // with `is_inline_body_pass() == true` (so `mini_open_hit` keeps receiving FingerMove/FingerUp
        // while the dock draws inline strictly below `player_shade` / `now_playing_overlay`, NEVER
        // floating in `OverlayTier::Under`), and hides cleanly once settled with `now_playing_open == true`.
        {
            use crate::widgets::NoctuneGlassPaneWidgetRefExt;
            app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);
            assert!(screens::panel_visible(&app.ui, &mut cx, ids!(liquid_glass_deck)));
            assert!(
                !app.ui
                    .noctune_glass_pane(&cx, ids!(liquid_glass_deck))
                    .is_inline_body_pass()
            );

            app.state.pull_height = Some(844.0);
            screens::sync_all(&app.ui, &mut cx, &app.state, None);
            assert!(
                screens::panel_visible(&app.ui, &mut cx, ids!(liquid_glass_deck)),
                "liquid_glass_deck must stay visible during pull_height so mini_open_hit receives FingerUp"
            );
            assert!(
                app.ui.view(&cx, ids!(mini_player)).visible()
                    && app.ui.view(&cx, ids!(mini_open_hit)).visible(),
                "mini_open_hit must remain reachable during pull_height"
            );
            assert!(
                app.ui
                    .noctune_glass_pane(&cx, ids!(liquid_glass_deck))
                    .is_inline_body_pass(),
                "liquid_glass_deck must draw in inline_body_pass during pull_height (never OverlayTier::Under)"
            );

            app.state.pull_height = None;
            app.state.player_slide = Some(crate::motion::PlayerSlideMotion::start(
                true, 0.0, 844.0, false,
            ));
            screens::sync_all(&app.ui, &mut cx, &app.state, None);
            assert!(
                screens::panel_visible(&app.ui, &mut cx, ids!(liquid_glass_deck)),
                "liquid_glass_deck must stay visible during player_slide"
            );
            assert!(
                app.ui
                    .noctune_glass_pane(&cx, ids!(liquid_glass_deck))
                    .is_inline_body_pass(),
                "liquid_glass_deck must stay in inline_body_pass during player_slide"
            );

            app.state.player_slide = None;
            app.state.now_playing_open = true;
            screens::sync_all(&app.ui, &mut cx, &app.state, None);
            assert!(
                !screens::panel_visible(&app.ui, &mut cx, ids!(liquid_glass_deck)),
                "liquid_glass_deck must hide once settled with now_playing_open == true"
            );
            assert!(
                !app.ui
                    .noctune_glass_pane(&cx, ids!(liquid_glass_deck))
                    .is_inline_body_pass(),
                "inline_body_pass must clear once settled"
            );

            app.state.now_playing_open = false;
            screens::sync_all(&app.ui, &mut cx, &app.state, None);
            assert!(
                screens::panel_visible(&app.ui, &mut cx, ids!(liquid_glass_deck)),
                "liquid_glass_deck must restore once player closes"
            );
            assert!(
                !app.ui
                    .noctune_glass_pane(&cx, ids!(liquid_glass_deck))
                    .is_inline_body_pass()
            );
        }

        render_snapshot().write().current_track_id = None;
    }

    #[test]
    fn wave3a_6_route_back_preview_matches_go_back_across_all_four_flows() {
        let _guard = snapshot_test_guard();
        render_snapshot().write().reduce_motion = false;
        render_snapshot().write().current_track_id = Some("t1".into());

        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        cx.display_context.screen_size = dvec2(390.0, 844.0);
        let mut app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            App::script_from_value(vm, value)
        });
        let pass = DrawPass::new(&mut cx);
        let mut draw_list = DrawList2d::new(&mut cx);
        assert!(app.show_interface(&mut cx, crate::state::MobileInterface::LiquidGlass));
        app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);
        test_draw_frame(&mut cx, &app, &pass, &mut draw_list);

        // Flow 1: Settings -> EQ -> rail(DJ) -> preview == page_settings, go_back == Settings.
        app.navigate_with(&mut cx, NavRoute::Settings, NavTransition::Instant);
        app.navigate_with(&mut cx, NavRoute::Equalizer, NavTransition::Instant);
        app.switch_player_rail(&mut cx, PlayerRailTarget::Dj);
        assert_eq!(app.state.route, NavRoute::DjMix);
        assert!(!app.ui.route_stage(&cx, ids!(content_area)).is_transitioning());
        assert_eq!(
            screens::route_back_preview(&app.state),
            (true, Some(live_id!(page_settings)))
        );
        assert!(app.go_back(&mut cx));
        assert_eq!(app.state.route, NavRoute::Settings);

        // Flow 2a: Jam -> Queue -> rail(Player) -> rail(DJ) -> preview == page_jam, go_back == Jam.
        app.navigate_with(&mut cx, NavRoute::Jam, NavTransition::Instant);
        app.navigate_with(&mut cx, NavRoute::Queue, NavTransition::Instant);
        app.switch_player_rail(&mut cx, PlayerRailTarget::Player);
        assert!(app.state.now_playing_open);
        app.switch_player_rail(&mut cx, PlayerRailTarget::Dj);
        assert!(!app.state.now_playing_open);
        assert_eq!(app.state.route, NavRoute::DjMix);
        assert_eq!(
            screens::route_back_preview(&app.state),
            (true, Some(live_id!(page_jam)))
        );
        assert!(app.go_back(&mut cx));
        assert_eq!(app.state.route, NavRoute::Jam);

        // Flow 2b: Jam -> Queue -> rail(DJ) -> Instant sibling switch, preview == page_jam, go_back == Jam.
        app.navigate_with(&mut cx, NavRoute::Jam, NavTransition::Instant);
        app.navigate_with(&mut cx, NavRoute::Queue, NavTransition::Instant);
        app.switch_player_rail(&mut cx, PlayerRailTarget::Dj);
        assert_eq!(app.state.route, NavRoute::DjMix);
        assert!(
            !app.ui.route_stage(&cx, ids!(content_area)).is_transitioning(),
            "P1-2: Queue -> rail(DJ) must use NavTransition::Instant, not Push"
        );
        assert!(!app.state.dj_entered_from_queue);
        assert_eq!(
            screens::route_back_preview(&app.state),
            (true, Some(live_id!(page_jam)))
        );
        assert!(app.go_back(&mut cx));
        assert_eq!(app.state.route, NavRoute::Jam);

        // Flow 3: Home -> Player -> Queue -> Сведение -> DJ -> preview == page_queue, go_back == Queue -> Home+Player.
        app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);
        app.state.now_playing_open = true;
        app.switch_player_rail(&mut cx, PlayerRailTarget::Queue);
        assert_eq!(app.state.route, NavRoute::Queue);
        app.navigate(&mut cx, NavRoute::DjMix);
        assert!(app.state.dj_entered_from_queue);
        assert_eq!(
            screens::route_back_preview(&app.state),
            (true, Some(live_id!(page_queue)))
        );
        assert!(app.go_back(&mut cx));
        assert_eq!(app.state.route, NavRoute::Queue);
        assert!(!app.state.now_playing_open);
        assert!(app.go_back(&mut cx));
        assert_eq!(app.state.route, NavRoute::Home);
        assert!(app.state.now_playing_open);
        screens::player::finish_slide(&app.ui, &mut cx, &mut app.state, &mut app.player_driver);
        app.state.now_playing_open = false;
        screens::player::finish_slide(&app.ui, &mut cx, &mut app.state, &mut app.player_driver);

        // Flow 4: Search -> Playlists -> Новая папка (`moving_playlist` with `return_route = Some(Search)`).
        app.navigate_with(&mut cx, NavRoute::Search, NavTransition::Instant);
        app.state.return_route = Some(NavRoute::Search);
        app.state.moving_playlist = Some("pl-1".into());
        app.navigate_with(&mut cx, NavRoute::Library, NavTransition::Instant);
        assert_eq!(
            screens::route_back_preview(&app.state),
            (true, Some(live_id!(page_search))),
            "P1-6: moving_playlist with return_route=Search must preview page_search"
        );
        assert!(app.go_back(&mut cx));
        assert_eq!(app.state.route, NavRoute::Search);
        assert!(app.state.moving_playlist.is_none());

        render_snapshot().write().current_track_id = None;
    }

    #[test]
    fn wave3a_7_short_screen_track_actions_lg_nav_labels_persistence_and_classic_studio_switch() {
        let _guard = snapshot_test_guard();
        render_snapshot().write().reduce_motion = true;

        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        let short_insets = SafeAreaInsets {
            top: 24.0,
            bottom: 24.0,
            left: 0.0,
            right: 0.0,
        };
        cx.display_context.screen_size = dvec2(390.0, 390.0);
        cx.display_context.safe_area_insets = short_insets;
        cx.update_safe_inset_script_values(short_insets);

        let mut app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            App::script_from_value(vm, value)
        });
        let pass = DrawPass::new(&mut cx);
        let mut draw_list = DrawList2d::new(&mut cx);
        assert!(app.show_interface(&mut cx, crate::state::MobileInterface::LiquidGlass));
        app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);

        // (a) P1-3: 390x390 with (24, 24) safe insets -> LiquidGlassTrackActionsSheet stays y >= 24.
        app.state.pending_track = Some((
            Track {
                id: "short-1".into(),
                title: "Short Viewport Track".into(),
                ..Default::default()
            },
            Some((0, 1)),
        ));
        app.resync_open_sheets(&mut cx);
        test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
        let panel_r = app.ui.widget(&cx, ids!(track_actions_panel)).area().rect(&cx);
        assert!(
            panel_r.pos.y >= 24.0 - 0.5,
            "P1-3: LiquidGlassTrackActionsSheet crossed safe_top on 390x390 (24,24): panel={panel_r:?}"
        );
        assert!(
            panel_r.pos.y + panel_r.size.y <= 390.0 - 24.0 + 0.5,
            "P1-3: LiquidGlassTrackActionsSheet crossed safe_bottom on 390x390 (24,24): panel={panel_r:?}"
        );
        screens::overlays::close_track_actions(&app.ui, &mut cx, &mut app.state);

        // (b) P1-4: mobile_lg_nav_labels = Some(false) survives JSON restart & cold startup independently of Classic.
        let mut settings = noctune_cache::AppSettings::default();
        settings.mobile_lg_nav_labels = Some(false);
        settings.mobile_nav_labels = true;
        let persisted: noctune_cache::AppSettings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert_eq!(persisted.mobile_lg_nav_labels, Some(false));
        assert!(persisted.mobile_nav_labels);

        // Cold startup hydration:
        let mut cold_lg = MobileState::default();
        cold_lg.interface = crate::state::MobileInterface::LiquidGlass;
        cold_lg.mobile_lg_nav_labels = persisted.mobile_lg_nav_labels.unwrap_or(true);
        assert!(!cold_lg.mobile_lg_nav_labels);
        assert!(!cold_lg.effective_nav_labels(Some(&persisted)));
        assert!(!cold_lg.effective_nav_labels(None));

        let mut cold_classic = MobileState::default();
        cold_classic.interface = crate::state::MobileInterface::Classic;
        assert!(cold_classic.effective_nav_labels(Some(&persisted)));

        // Legacy None still defaults true in LiquidGlass & false in Classic.
        let defaults = noctune_cache::AppSettings::default();
        let mut fresh_lg = MobileState::default();
        fresh_lg.interface = crate::state::MobileInterface::LiquidGlass;
        fresh_lg.mobile_lg_nav_labels = defaults.mobile_lg_nav_labels.unwrap_or(true);
        assert!(fresh_lg.effective_nav_labels(Some(&defaults)));
        assert!(!cold_classic.effective_nav_labels(Some(&defaults)));

        // (c) P1-7: Classic studio_switch toggles Wave <-> AI cleanly.
        cx.display_context.screen_size = dvec2(390.0, 844.0);
        cx.display_context.safe_area_insets = SafeAreaInsets::default();
        cx.update_safe_inset_script_values(SafeAreaInsets::default());
        assert!(app.show_interface(&mut cx, crate::state::MobileInterface::Classic));
        app.navigate_with(&mut cx, NavRoute::Studio, NavTransition::Instant);
        app.state.studio.ai = false;
        screens::studio::sync(&app.ui, &mut cx, &app.state, None);
        assert!(!app.ui.view(&cx, ids!(ai_options)).visible());
        assert_eq!(app.ui.label(&cx, ids!(studio_switch.label)).text(), "AI-плейлист");

        let sw_uid = app.ui.widget(&cx, ids!(studio_switch.press_pad)).widget_uid();
        let tap_sw = cx.capture_actions(|cx| {
            cx.widget_action(sw_uid, crate::widgets::touch_pad::TouchAction::Tap);
        });
        let acts = screens::studio::handle_actions(&app.ui, &mut cx, &tap_sw, &mut app.state);
        assert!(app.state.studio.ai, "P1-7: studio_switch must toggle Wave -> AI");
        assert!(matches!(acts.as_slice(), [UiAction::OpenStudio { ai: true }]));
        assert!(app.ui.view(&cx, ids!(ai_options)).visible());
        assert_eq!(app.ui.label(&cx, ids!(studio_switch.label)).text(), "К волне");

        let tap_sw2 = cx.capture_actions(|cx| {
            cx.widget_action(sw_uid, crate::widgets::touch_pad::TouchAction::Tap);
        });
        let acts2 = screens::studio::handle_actions(&app.ui, &mut cx, &tap_sw2, &mut app.state);
        assert!(!app.state.studio.ai, "P1-7: studio_switch must toggle AI -> Wave");
        assert!(matches!(acts2.as_slice(), [UiAction::OpenStudio { ai: false }]));
        assert!(!app.ui.view(&cx, ids!(ai_options)).visible());
        assert_eq!(app.ui.label(&cx, ids!(studio_switch.label)).text(), "AI-плейлист");

        render_snapshot().write().reduce_motion = false;
    }

    fn test_dispatch_event(app: &mut App, cx: &mut Cx, event: &Event) {
        let acts = cx.capture_actions(|cx| app.handle_event(cx, event));
        if !acts.is_empty() {
            app.handle_event(cx, &Event::Actions(acts));
        }
    }

    fn test_advance_player_slide(app: &mut App, cx: &mut Cx) {
        for i in 0..80 {
            let Some(frame) = app.player_driver.slide_frame else {
                break;
            };
            let mut set = std::collections::HashSet::new();
            set.insert(frame);
            let ev = Event::NextFrame(NextFrameEvent {
                frame: i as u64 + 1,
                time: (i as f64 + 1.0) * 0.016,
                set,
            });
            test_dispatch_event(app, cx, &ev);
        }
    }

    #[test]
    fn issue1_real_coordinate_pull_player_up_down_and_safety_net_across_all_themes() {
        use crate::widgets::NoctuneGlassPaneWidgetRefExt;
        use makepad_widgets::event::{
            MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, TouchPoint, TouchState,
            TouchUpdateEvent,
        };

        let _guard = snapshot_test_guard();
        render_snapshot().write().reduce_motion = false;
        let sample_track = Track {
            id: "pull-track-1".into(),
            title: "Pull Up Test".into(),
            artists: vec![noctune_api::Artist {
                id: "art-1".into(),
                name: "Test Artist".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        {
            let mut snap = render_snapshot().write();
            snap.current_track_id = Some(sample_track.id.clone());
            snap.current_track = Some(sample_track);
        }

        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        cx.display_context.screen_size = dvec2(390.0, 844.0);
        cx.display_context.safe_area_insets = SafeAreaInsets::default();

        let mut app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            App::script_from_value(vm, value)
        });
        let pass = DrawPass::new(&mut cx);
        let mut draw_list = DrawList2d::new(&mut cx);

        let mut t = 1.0_f64;
        for interface in [
            crate::state::MobileInterface::LiquidGlass,
            crate::state::MobileInterface::Monolith,
            crate::state::MobileInterface::Classic,
        ] {
            let is_lg = interface == crate::state::MobileInterface::LiquidGlass;
            assert!(app.show_interface(&mut cx, interface));
            app.state.now_playing_open = false;
            app.state.pull_height = None;
            app.state.player_slide = None;
            app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);
            test_draw_frame(&mut cx, &app, &pass, &mut draw_list);

            let mini_r = app.ui.widget(&cx, ids!(mini_open_hit)).area().rect(&cx);
            assert!(
                mini_r.size.x > 40.0 && mini_r.size.y > 24.0,
                "{interface:?}: mini_open_hit rect invalid: {mini_r:?}"
            );
            let start = rect_center(mini_r);

            // 1. Full drag-up (-160dp) from bottom mini-player -> MUST NEVER FREEZE, opens cleanly.
            t += 1.0;
            cx.fingers.first_mouse_button = Some((MouseButton::PRIMARY, CxWindowPool::id_zero()));
            test_dispatch_event(
                &mut app,
                &mut cx,
                &Event::MouseDown(MouseDownEvent {
                    abs: start,
                    button: MouseButton::PRIMARY,
                    window_id: CxWindowPool::id_zero(),
                    modifiers: KeyModifiers::default(),
                    handled: std::cell::Cell::new(Area::Empty),
                    time: t,
                }),
            );
            for dy in [-24.0, -64.0, -112.0, -160.0] {
                t += 0.016;
                test_dispatch_event(
                    &mut app,
                    &mut cx,
                    &Event::MouseMove(MouseMoveEvent {
                        abs: dvec2(start.x, start.y + dy),
                        lock_delta: dvec2(0.0, 0.0),
                        window_id: CxWindowPool::id_zero(),
                        modifiers: KeyModifiers::default(),
                        time: t,
                        handled: std::cell::Cell::new(Area::Empty),
                    }),
                );
                assert!(
                    app.state.pull_height.is_some(),
                    "{interface:?}: pull_height must engage on drag-up dy={dy}"
                );
                if is_lg {
                    assert!(
                        screens::panel_visible(&app.ui, &mut cx, ids!(liquid_glass_deck)),
                        "LiquidGlass: deck must stay visible mid-drag so mini_open_hit keeps FingerMove/FingerUp"
                    );
                    assert!(
                        app.ui.view(&cx, ids!(mini_player)).visible()
                            && app.ui.view(&cx, ids!(mini_open_hit)).visible(),
                        "LiquidGlass: mini_open_hit must stay visible mid-drag"
                    );
                    assert!(
                        app.ui
                            .noctune_glass_pane(&cx, ids!(liquid_glass_deck))
                            .is_inline_body_pass(),
                        "LiquidGlass: deck must draw in inline_body_pass mid-drag (never OverlayTier::Under)"
                    );
                }
                // Redraw mid-drag while player_shade + now_playing_overlay are visible!
                test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
            }
            t += 0.016;
            test_dispatch_event(
                &mut app,
                &mut cx,
                &Event::MouseUp(MouseUpEvent {
                    abs: dvec2(start.x, start.y - 160.0),
                    button: MouseButton::PRIMARY,
                    window_id: CxWindowPool::id_zero(),
                    modifiers: KeyModifiers::default(),
                    time: t,
                }),
            );
            cx.fingers = Default::default();
            assert!(
                app.state.pull_height.is_none(),
                "{interface:?}: pull_height MUST clear on MouseUp (no P0 freeze!)"
            );
            assert!(
                app.state.now_playing_open,
                "{interface:?}: -160dp drag-up must commit player open"
            );
            test_advance_player_slide(&mut app, &mut cx);
            assert!(app.state.player_slide.is_none());
            assert!(app.state.now_playing_open);
            assert!(app.ui.view(&cx, ids!(now_playing_overlay)).visible());
            if is_lg {
                assert!(
                    !screens::panel_visible(&app.ui, &mut cx, ids!(liquid_glass_deck)),
                    "LiquidGlass: settled open player must hide liquid_glass_deck"
                );
                assert!(
                    !app.ui
                        .noctune_glass_pane(&cx, ids!(liquid_glass_deck))
                        .is_inline_body_pass(),
                    "LiquidGlass: inline_body_pass must clear once settled"
                );
            }

            // 2. Drag-down (+220dp) on open player cover stage -> closes cleanly.
            test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
            let cover_r = app.ui.widget(&cx, ids!(np_cover_stage)).area().rect(&cx);
            assert!(cover_r.size.x > 60.0 && cover_r.size.y > 60.0);
            let cover_start = rect_center(cover_r);
            t += 1.0;
            cx.fingers.first_mouse_button = Some((MouseButton::PRIMARY, CxWindowPool::id_zero()));
            test_dispatch_event(
                &mut app,
                &mut cx,
                &Event::MouseDown(MouseDownEvent {
                    abs: cover_start,
                    button: MouseButton::PRIMARY,
                    window_id: CxWindowPool::id_zero(),
                    modifiers: KeyModifiers::default(),
                    handled: std::cell::Cell::new(Area::Empty),
                    time: t,
                }),
            );
            for dy in [36.0, 120.0, 220.0] {
                t += 0.016;
                test_dispatch_event(
                    &mut app,
                    &mut cx,
                    &Event::MouseMove(MouseMoveEvent {
                        abs: dvec2(cover_start.x, cover_start.y + dy),
                        lock_delta: dvec2(0.0, 0.0),
                        window_id: CxWindowPool::id_zero(),
                        modifiers: KeyModifiers::default(),
                        time: t,
                        handled: std::cell::Cell::new(Area::Empty),
                    }),
                );
                assert!(app.state.pull_height.is_some());
                if is_lg {
                    assert!(
                        app.ui
                            .noctune_glass_pane(&cx, ids!(liquid_glass_deck))
                            .is_inline_body_pass()
                    );
                }
                test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
            }
            t += 0.016;
            test_dispatch_event(
                &mut app,
                &mut cx,
                &Event::MouseUp(MouseUpEvent {
                    abs: dvec2(cover_start.x, cover_start.y + 220.0),
                    button: MouseButton::PRIMARY,
                    window_id: CxWindowPool::id_zero(),
                    modifiers: KeyModifiers::default(),
                    time: t,
                }),
            );
            cx.fingers = Default::default();
            assert!(app.state.pull_height.is_none());
            assert!(
                !app.state.now_playing_open,
                "{interface:?}: +220dp drag-down must close player"
            );
            test_advance_player_slide(&mut app, &mut cx);
            assert!(app.state.player_slide.is_none());
            if is_lg {
                assert!(screens::panel_visible(&app.ui, &mut cx, ids!(liquid_glass_deck)));
                assert!(
                    !app.ui
                        .noctune_glass_pane(&cx, ids!(liquid_glass_deck))
                        .is_inline_body_pass()
                );
            }

            // 3. Short drag-up (-18dp, slow velocity) + MouseUp -> snaps closed cleanly.
            test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
            let mini_r2 = app.ui.widget(&cx, ids!(mini_open_hit)).area().rect(&cx);
            let s2 = rect_center(mini_r2);
            t += 1.0;
            cx.fingers.first_mouse_button = Some((MouseButton::PRIMARY, CxWindowPool::id_zero()));
            test_dispatch_event(
                &mut app,
                &mut cx,
                &Event::MouseDown(MouseDownEvent {
                    abs: s2,
                    button: MouseButton::PRIMARY,
                    window_id: CxWindowPool::id_zero(),
                    modifiers: KeyModifiers::default(),
                    handled: std::cell::Cell::new(Area::Empty),
                    time: t,
                }),
            );
            t += 0.25;
            test_dispatch_event(
                &mut app,
                &mut cx,
                &Event::MouseMove(MouseMoveEvent {
                    abs: dvec2(s2.x, s2.y - 18.0),
                    lock_delta: dvec2(0.0, 0.0),
                    window_id: CxWindowPool::id_zero(),
                    modifiers: KeyModifiers::default(),
                    time: t,
                    handled: std::cell::Cell::new(Area::Empty),
                }),
            );
            assert!(app.state.pull_height.is_some());
            t += 0.25;
            test_dispatch_event(
                &mut app,
                &mut cx,
                &Event::MouseUp(MouseUpEvent {
                    abs: dvec2(s2.x, s2.y - 18.0),
                    button: MouseButton::PRIMARY,
                    window_id: CxWindowPool::id_zero(),
                    modifiers: KeyModifiers::default(),
                    time: t,
                }),
            );
            cx.fingers = Default::default();
            assert!(app.state.pull_height.is_none());
            assert!(
                !app.state.now_playing_open,
                "{interface:?}: short -18dp slow drag-up must snap closed"
            );
            test_advance_player_slide(&mut app, &mut cx);
            assert!(app.state.player_slide.is_none());
            if is_lg {
                assert!(screens::panel_visible(&app.ui, &mut cx, ids!(liquid_glass_deck)));
                assert!(
                    !app.ui
                        .noctune_glass_pane(&cx, ids!(liquid_glass_deck))
                        .is_inline_body_pass(),
                    "LiquidGlass: inline_body_pass must restore false after snap-close"
                );
            }

            // 4. Real iOS TouchUpdate drag-up (-160dp) on mini_open_hit -> opens cleanly without freezing.
            if is_lg {
                test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
                let mini_rt = app.ui.widget(&cx, ids!(mini_open_hit)).area().rect(&cx);
                let st = rect_center(mini_rt);
                let make_touch = |state: TouchState, pos: Vec2d, ts: f64| {
                    TouchPoint {
                        state,
                        uid: 91,
                        time: ts,
                        rotation_angle: 0.0,
                        force: 0.0,
                        radius: dvec2(4.0, 4.0),
                        handled: std::cell::Cell::new(Area::Empty),
                        sweep_lock: std::cell::Cell::new(Area::Empty),
                        abs: pos,
                    }
                };
                t += 1.0;
                let tp_start = vec![make_touch(TouchState::Start, st, t)];
                test_dispatch_event(
                    &mut app,
                    &mut cx,
                    &Event::TouchUpdate(TouchUpdateEvent {
                        time: t,
                        window_id: CxWindowPool::id_zero(),
                        modifiers: KeyModifiers::default(),
                        touches: tp_start.clone(),
                    }),
                );
                cx.fingers.process_touch_update_end(&tp_start);
                for dy in [-28.0, -90.0, -160.0] {
                    t += 0.016;
                    let tp_move = vec![make_touch(TouchState::Move, dvec2(st.x, st.y + dy), t)];
                    test_dispatch_event(
                        &mut app,
                        &mut cx,
                        &Event::TouchUpdate(TouchUpdateEvent {
                            time: t,
                            window_id: CxWindowPool::id_zero(),
                            modifiers: KeyModifiers::default(),
                            touches: tp_move.clone(),
                        }),
                    );
                    cx.fingers.process_touch_update_end(&tp_move);
                    assert!(app.state.pull_height.is_some());
                    assert!(
                        app.ui
                            .noctune_glass_pane(&cx, ids!(liquid_glass_deck))
                            .is_inline_body_pass()
                    );
                    test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
                }
                t += 0.016;
                let tp_stop = vec![make_touch(TouchState::Stop, dvec2(st.x, st.y - 160.0), t)];
                test_dispatch_event(
                    &mut app,
                    &mut cx,
                    &Event::TouchUpdate(TouchUpdateEvent {
                        time: t,
                        window_id: CxWindowPool::id_zero(),
                        modifiers: KeyModifiers::default(),
                        touches: tp_stop.clone(),
                    }),
                );
                cx.fingers.process_touch_update_end(&tp_stop);
                assert!(app.state.pull_height.is_none());
                assert!(app.state.now_playing_open);
                test_advance_player_slide(&mut app, &mut cx);
                app.state.now_playing_open = false;
                screens::player::finish_slide(
                    &app.ui,
                    &mut cx,
                    &mut app.state,
                    &mut app.player_driver,
                );
            }

            // 5. Hard defense-in-depth safety net: stranded pull_height + TouchUpdate(Stop) auto-recovers.
            app.state.pull_height = Some(844.0);
            t += 1.0;
            let stop_touch = Event::TouchUpdate(TouchUpdateEvent {
                time: t,
                window_id: CxWindowPool::id_zero(),
                modifiers: KeyModifiers::default(),
                touches: vec![TouchPoint {
                    state: TouchState::Stop,
                    uid: 77,
                    time: t,
                    rotation_angle: 0.0,
                    force: 0.0,
                    radius: dvec2(1.0, 1.0),
                    handled: std::cell::Cell::new(Area::Empty),
                    sweep_lock: std::cell::Cell::new(Area::Empty),
                    abs: dvec2(200.0, 400.0),
                }],
            });
            test_dispatch_event(&mut app, &mut cx, &stop_touch);
            assert!(
                app.state.pull_height.is_none(),
                "{interface:?}: safety net must immediately recover stranded pull_height on TouchUpdate(Stop)"
            );
        }

        let mut snap = render_snapshot().write();
        snap.current_track_id = None;
        snap.current_track = None;
        snap.reduce_motion = false;
    }

    #[test]
    fn ios_touch_update_and_loser_finger_cancel_keep_pull_up_drag_alive_across_all_themes() {
        use makepad_widgets::event::{DigitId, TouchPoint, TouchState, TouchUpdateEvent};

        let _guard = snapshot_test_guard();
        render_snapshot().write().reduce_motion = false;
        let sample_track = Track {
            id: "ios-touch-pull-1".into(),
            title: "iOS Touch Pull Regression".into(),
            artists: vec![noctune_api::Artist {
                id: "art-ios-1".into(),
                name: "Touch Artist".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        {
            let mut snap = render_snapshot().write();
            snap.current_track_id = Some(sample_track.id.clone());
            snap.current_track = Some(sample_track);
        }

        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        cx.display_context.screen_size = dvec2(390.0, 844.0);
        cx.display_context.safe_area_insets = SafeAreaInsets::default();

        let mut app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            App::script_from_value(vm, value)
        });
        let pass = DrawPass::new(&mut cx);
        let mut draw_list = DrawList2d::new(&mut cx);

        let make_touch = |uid: u64, state: TouchState, pos: Vec2d, ts: f64| TouchPoint {
            state,
            uid,
            time: ts,
            rotation_angle: 0.0,
            force: 0.0,
            radius: dvec2(4.0, 4.0),
            handled: std::cell::Cell::new(Area::Empty),
            sweep_lock: std::cell::Cell::new(Area::Empty),
            abs: pos,
        };

        let mut t = 10.0_f64;
        let mut uid_seq = 200_u64;
        for interface in [
            crate::state::MobileInterface::LiquidGlass,
            crate::state::MobileInterface::Monolith,
            crate::state::MobileInterface::Classic,
        ] {
            assert!(app.show_interface(&mut cx, interface));
            app.state.now_playing_open = false;
            app.state.pull_height = None;
            app.state.player_slide = None;
            app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);
            test_draw_frame(&mut cx, &app, &pass, &mut draw_list);

            let mini_r = app.ui.widget(&cx, ids!(mini_open_hit)).area().rect(&cx);
            assert!(
                mini_r.size.x > 40.0 && mini_r.size.y > 24.0,
                "{interface:?}: mini_open_hit rect invalid: {mini_r:?}"
            );
            let start = rect_center(mini_r);

            // 1. Real iOS TouchUpdate drag-up with loser FingerCancel (press_taken_away == false).
            uid_seq += 1;
            let touch_uid = uid_seq;
            let digit_id: DigitId = live_id_num!(touch, touch_uid).into();

            t += 1.0;
            let tp_start = vec![make_touch(touch_uid, TouchState::Start, start, t)];
            test_dispatch_event(
                &mut app,
                &mut cx,
                &Event::TouchUpdate(TouchUpdateEvent {
                    time: t,
                    window_id: CxWindowPool::id_zero(),
                    modifiers: KeyModifiers::default(),
                    touches: tp_start.clone(),
                }),
            );
            cx.fingers.process_touch_update_end(&tp_start);
            for cancel in cx.fingers.take_pending_cancels(t) {
                test_dispatch_event(&mut app, &mut cx, &Event::FingerCancel(cancel));
            }

            // Move -24dp to engage pull_player and claim_finger_gesture.
            t += 0.016;
            let pos_24 = dvec2(start.x, start.y - 24.0);
            let tp_24 = vec![make_touch(touch_uid, TouchState::Move, pos_24, t)];
            test_dispatch_event(
                &mut app,
                &mut cx,
                &Event::TouchUpdate(TouchUpdateEvent {
                    time: t,
                    window_id: CxWindowPool::id_zero(),
                    modifiers: KeyModifiers::default(),
                    touches: tp_24.clone(),
                }),
            );
            cx.fingers.process_touch_update_end(&tp_24);
            // Dispatch any real pending cancels AND explicitly simulate Makepad's loser-only
            // Event::FingerCancel (where press_taken_away(digit_id) == false).
            for cancel in cx.fingers.take_pending_cancels(t) {
                test_dispatch_event(&mut app, &mut cx, &Event::FingerCancel(cancel));
            }
            assert!(
                !cx.fingers.press_taken_away(digit_id),
                "{interface:?}: winning gesture claim must not mark digit as press_taken_away"
            );
            let loser_cancel = FingerCancelEvent {
                window_id: CxWindowPool::id_zero(),
                digit_id,
                device: DigitDevice::Touch { uid: touch_uid },
                abs: pos_24,
                time: t,
                modifiers: KeyModifiers::default(),
            };
            test_dispatch_event(&mut app, &mut cx, &Event::FingerCancel(loser_cancel));
            assert!(
                app.state.pull_height.is_some(),
                "{interface:?}: loser FingerCancel must NOT abort winning pull-up drag"
            );
            let height = app.state.pull_height.unwrap_or(844.0);
            test_draw_frame(&mut cx, &app, &pass, &mut draw_list);

            // Continue dragging -120dp and -220dp: player overlay must smoothly follow finger.
            for dy in [-120.0_f64, -220.0_f64] {
                t += 0.016;
                let tp_move = vec![make_touch(
                    touch_uid,
                    TouchState::Move,
                    dvec2(start.x, start.y + dy),
                    t,
                )];
                test_dispatch_event(
                    &mut app,
                    &mut cx,
                    &Event::TouchUpdate(TouchUpdateEvent {
                        time: t,
                        window_id: CxWindowPool::id_zero(),
                        modifiers: KeyModifiers::default(),
                        touches: tp_move.clone(),
                    }),
                );
                cx.fingers.process_touch_update_end(&tp_move);
                for cancel in cx.fingers.take_pending_cancels(t) {
                    test_dispatch_event(&mut app, &mut cx, &Event::FingerCancel(cancel));
                }
                assert!(
                    app.state.pull_height.is_some(),
                    "{interface:?}: pull_height must remain active at dy={dy}"
                );
                test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
            }
            let top_margin = app
                .ui
                .widget(&cx, ids!(now_playing_overlay))
                .walk(&mut cx)
                .margin
                .top;
            assert!(
                top_margin <= height - 200.0,
                "{interface:?}: player overlay must follow finger to -220dp (top_margin={top_margin}, height={height})"
            );

            // Lift finger at -220dp -> commits player open cleanly.
            t += 0.016;
            let tp_stop = vec![make_touch(
                touch_uid,
                TouchState::Stop,
                dvec2(start.x, start.y - 220.0),
                t,
            )];
            test_dispatch_event(
                &mut app,
                &mut cx,
                &Event::TouchUpdate(TouchUpdateEvent {
                    time: t,
                    window_id: CxWindowPool::id_zero(),
                    modifiers: KeyModifiers::default(),
                    touches: tp_stop.clone(),
                }),
            );
            cx.fingers.process_touch_update_end(&tp_stop);
            assert!(
                app.state.pull_height.is_none(),
                "{interface:?}: pull_height must clear on TouchState::Stop"
            );
            assert!(
                app.state.now_playing_open,
                "{interface:?}: -220dp iOS touch drag must commit player open"
            );

            // Reset player closed to verify genuine host cancel (press_taken_away == true).
            test_advance_player_slide(&mut app, &mut cx);
            app.state.now_playing_open = false;
            screens::player::finish_slide(
                &app.ui,
                &mut cx,
                &mut app.state,
                &mut app.player_driver,
            );
            test_draw_frame(&mut cx, &app, &pass, &mut draw_list);

            // 2. Genuine host cancel (cancel_digit -> press_taken_away == true + FingerCancel)
            // MUST still cancel pull_height cleanly.
            uid_seq += 1;
            let cancel_uid = uid_seq;
            let cancel_digit: DigitId = live_id_num!(touch, cancel_uid).into();
            let mini_r2 = app.ui.widget(&cx, ids!(mini_open_hit)).area().rect(&cx);
            let start2 = rect_center(mini_r2);

            t += 1.0;
            let tp_s2 = vec![make_touch(cancel_uid, TouchState::Start, start2, t)];
            test_dispatch_event(
                &mut app,
                &mut cx,
                &Event::TouchUpdate(TouchUpdateEvent {
                    time: t,
                    window_id: CxWindowPool::id_zero(),
                    modifiers: KeyModifiers::default(),
                    touches: tp_s2.clone(),
                }),
            );
            cx.fingers.process_touch_update_end(&tp_s2);

            t += 0.016;
            let pos_c2 = dvec2(start2.x, start2.y - 40.0);
            let tp_m2 = vec![make_touch(cancel_uid, TouchState::Move, pos_c2, t)];
            test_dispatch_event(
                &mut app,
                &mut cx,
                &Event::TouchUpdate(TouchUpdateEvent {
                    time: t,
                    window_id: CxWindowPool::id_zero(),
                    modifiers: KeyModifiers::default(),
                    touches: tp_m2.clone(),
                }),
            );
            cx.fingers.process_touch_update_end(&tp_m2);
            assert!(
                app.state.pull_height.is_some(),
                "{interface:?}: pull_height must engage before host cancel"
            );

            t += 0.016;
            cx.fingers.cancel_digit(cancel_digit);
            assert!(cx.fingers.press_taken_away(cancel_digit));
            let host_cancel = FingerCancelEvent {
                window_id: CxWindowPool::id_zero(),
                digit_id: cancel_digit,
                device: DigitDevice::Touch { uid: cancel_uid },
                abs: pos_c2,
                time: t,
                modifiers: KeyModifiers::default(),
            };
            test_dispatch_event(&mut app, &mut cx, &Event::FingerCancel(host_cancel));
            cx.fingers = Default::default();
            assert!(
                app.state.pull_height.is_none(),
                "{interface:?}: genuine host FingerCancel (press_taken_away == true) must clear pull_height"
            );
            assert!(
                !app.state.now_playing_open,
                "{interface:?}: cancelled drag must snap back closed"
            );
            test_advance_player_slide(&mut app, &mut cx);
        }

        let mut snap = render_snapshot().write();
        snap.current_track_id = None;
        snap.current_track = None;
        snap.reduce_motion = false;
    }

    #[test]
    fn issue2_clickable_artist_and_album_across_player_lyrics_and_track_actions_all_themes() {
        let _guard = snapshot_test_guard();
        render_snapshot().write().reduce_motion = true;

        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        cx.display_context.screen_size = dvec2(390.0, 844.0);
        cx.display_context.safe_area_insets = SafeAreaInsets::default();

        let mut app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            App::script_from_value(vm, value)
        });
        let pass = DrawPass::new(&mut cx);
        let mut draw_list = DrawList2d::new(&mut cx);

        let solo_track = Track {
            id: "tr-solo".into(),
            title: "Midnight Echoes Across The Horizon (Extended Symphonic Edition)".into(),
            artists: vec![noctune_api::Artist {
                id: "art-solo".into(),
                name: "Solo Artist".into(),
                ..Default::default()
            }],
            albums: vec![noctune_api::Album {
                id: "alb-solo".into(),
                title: "Echo LP".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let collab_track = Track {
            id: "tr-collab".into(),
            title: "Collab Single".into(),
            artists: vec![
                noctune_api::Artist {
                    id: "art-alpha".into(),
                    name: "Alpha".into(),
                    ..Default::default()
                },
                noctune_api::Artist {
                    id: "art-beta".into(),
                    name: "Beta".into(),
                    ..Default::default()
                },
            ],
            albums: Vec::new(),
            ..Default::default()
        };
        let local_only_track = Track {
            id: "local-1".into(),
            title: "Standalone YT Hit".into(),
            artists: vec![noctune_api::Artist {
                id: String::new(),
                name: "Local Singer".into(),
                ..Default::default()
            }],
            albums: Vec::new(),
            ..Default::default()
        };

        for interface in [
            crate::state::MobileInterface::LiquidGlass,
            crate::state::MobileInterface::Monolith,
            crate::state::MobileInterface::Classic,
        ] {
            let is_classic = interface == crate::state::MobileInterface::Classic;
            assert!(app.show_interface(&mut cx, interface));

            // --- A. Full player: single artist -> closes player, begins PendingDetailLoad::Artist,
            //        ArtistLoaded opens Library with return_route = Some(Jam), Back returns to Jam.
            {
                let mut snap = render_snapshot().write();
                snap.current_track_id = Some(solo_track.id.clone());
                snap.current_track = Some(solo_track.clone());
            }
            app.navigate_with(&mut cx, NavRoute::Jam, NavTransition::Instant);
            app.state.now_playing_open = true;
            app.state.lyrics_open = false;
            screens::sync_all(&app.ui, &mut cx, &app.state, None);

            // Check caption_clip never clips np_title/np_artist across 320x568, 390x844, 844x390.
            for (w, h) in [(320.0, 568.0), (844.0, 390.0), (390.0, 844.0)] {
                cx.display_context.screen_size = dvec2(w, h);
                test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
                let clip_r = app.ui.widget(&cx, ids!(caption_clip)).area().rect(&cx);
                let title_r = app
                    .ui
                    .widget(&cx, ids!(caption_current.btn_np_title))
                    .area()
                    .rect(&cx);
                let artist_r = app
                    .ui
                    .widget(&cx, ids!(caption_current.btn_np_artist))
                    .area()
                    .rect(&cx);
                assert!(
                    title_r.size.y > 10.0 && artist_r.size.y > 10.0,
                    "{interface:?} {w}x{h}: caption hit rects empty: title={title_r:?} artist={artist_r:?}"
                );
                assert!(
                    artist_r.pos.y + artist_r.size.y <= clip_r.pos.y + clip_r.size.y + 1.0,
                    "{interface:?} {w}x{h}: btn_np_artist clipped below caption_clip: artist={artist_r:?}, clip={clip_r:?}"
                );
            }

            let np_artist_r = app
                .ui
                .widget(&cx, ids!(caption_current.btn_np_artist))
                .area()
                .rect(&cx);
            test_tap_point(&mut app, &mut cx, rect_center(np_artist_r));
            assert!(
                !app.state.now_playing_open,
                "{interface:?}: tapping btn_np_artist must dismiss full player"
            );
            assert_eq!(
                app.state
                    .pending_detail_request
                    .as_ref()
                    .map(|r| &r.target),
                Some(&PendingDetailLoad::Artist("art-solo".into())),
                "{interface:?}: tapping btn_np_artist must start PendingDetailLoad::Artist"
            );
            let mut artist_info = ArtistBriefInfo::default();
            artist_info.artist.id = "art-solo".into();
            artist_info.artist.name = "Solo Artist".into();
            runtime::push_test_notification(CoreNotification::ArtistLoaded(artist_info));
            app.process_notifications(&mut cx);
            assert_eq!(app.state.route, NavRoute::Library);
            assert_eq!(
                app.state.opened_artist.as_ref().map(|a| a.artist.id.as_str()),
                Some("art-solo")
            );
            assert_eq!(
                app.state.return_route,
                Some(NavRoute::Jam),
                "{interface:?}: ArtistLoaded from player over Jam must preserve return_route=Jam"
            );
            assert!(app.go_back(&mut cx));
            assert_eq!(app.state.route, NavRoute::Jam);

            // --- B. Full player: 2 artists -> ChoiceSheet "Выберите артиста" -> pick 2nd artist!
            {
                let mut snap = render_snapshot().write();
                snap.current_track_id = Some(collab_track.id.clone());
                snap.current_track = Some(collab_track.clone());
            }
            app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);
            app.state.now_playing_open = true;
            app.state.lyrics_open = false;
            screens::sync_all(&app.ui, &mut cx, &app.state, None);
            test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
            let np_artist_r2 = app
                .ui
                .widget(&cx, ids!(caption_current.btn_np_artist))
                .area()
                .rect(&cx);
            test_tap_point(&mut app, &mut cx, rect_center(np_artist_r2));
            assert!(
                app.state.choice_open,
                "{interface:?}: 2-artist track must open ChoiceSheet"
            );
            assert_eq!(
                app.ui.label(&cx, ids!(choice_title)).text(),
                "Выберите артиста"
            );
            let second_choice = render_snapshot().read().choice_entries[1].value.clone();
            assert_eq!(
                second_choice,
                ChoiceValue::OpenArtist {
                    id: "art-beta".into(),
                    name: "Beta".into(),
                }
            );
            app.apply_choice(&mut cx, second_choice);
            assert!(!app.state.choice_open && !app.state.now_playing_open);
            assert_eq!(
                app.state
                    .pending_detail_request
                    .as_ref()
                    .map(|r| &r.target),
                Some(&PendingDetailLoad::Artist("art-beta".into()))
            );
            let mut beta_info = ArtistBriefInfo::default();
            beta_info.artist.id = "art-beta".into();
            beta_info.artist.name = "Beta".into();
            runtime::push_test_notification(CoreNotification::ArtistLoaded(beta_info));
            app.process_notifications(&mut cx);
            assert_eq!(app.state.route, NavRoute::Library);
            assert_eq!(
                app.state.opened_artist.as_ref().map(|a| a.artist.id.as_str()),
                Some("art-beta")
            );
            assert_eq!(app.state.return_route, Some(NavRoute::Home));

            // --- C. Full player: btn_np_title WITH album -> loads album & preserves return_route.
            {
                let mut snap = render_snapshot().write();
                snap.current_track_id = Some(solo_track.id.clone());
                snap.current_track = Some(solo_track.clone());
            }
            app.navigate_with(&mut cx, NavRoute::Settings, NavTransition::Instant);
            app.state.now_playing_open = true;
            app.state.lyrics_open = false;
            screens::sync_all(&app.ui, &mut cx, &app.state, None);
            test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
            let np_title_r = app
                .ui
                .widget(&cx, ids!(caption_current.btn_np_title))
                .area()
                .rect(&cx);
            test_tap_point(&mut app, &mut cx, rect_center(np_title_r));
            assert!(!app.state.now_playing_open);
            assert_eq!(
                app.state
                    .pending_detail_request
                    .as_ref()
                    .map(|r| &r.target),
                Some(&PendingDetailLoad::Album("alb-solo".into()))
            );
            let mut alb = AlbumWithTracks::default();
            alb.id = "alb-solo".into();
            alb.title = "Echo LP".into();
            alb.volumes = vec![vec![solo_track.clone()]];
            runtime::push_test_notification(CoreNotification::AlbumLoaded(alb));
            app.process_notifications(&mut cx);
            assert_eq!(app.state.route, NavRoute::Library);
            assert_eq!(
                app.state
                    .opened_playlist
                    .as_ref()
                    .map(|p| p.title.as_str()),
                Some("Echo LP")
            );
            assert_eq!(app.state.return_route, Some(NavRoute::Settings));

            // --- D. Full player: btn_np_title WITHOUT album & artist WITHOUT id -> Search fallbacks!
            {
                let mut snap = render_snapshot().write();
                snap.current_track_id = Some(local_only_track.id.clone());
                snap.current_track = Some(local_only_track.clone());
            }
            app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);
            app.state.now_playing_open = true;
            app.state.lyrics_open = false;
            screens::sync_all(&app.ui, &mut cx, &app.state, None);
            test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
            let np_title_no_alb = app
                .ui
                .widget(&cx, ids!(caption_current.btn_np_title))
                .area()
                .rect(&cx);
            test_tap_point(&mut app, &mut cx, rect_center(np_title_no_alb));
            assert!(!app.state.now_playing_open);
            assert_eq!(app.state.route, NavRoute::Search);
            assert_eq!(app.state.search_query, "Standalone YT Hit");
            assert_eq!(app.state.search_filter, 0);

            app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);
            app.state.now_playing_open = true;
            app.state.lyrics_open = false;
            screens::sync_all(&app.ui, &mut cx, &app.state, None);
            test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
            let np_artist_no_id = app
                .ui
                .widget(&cx, ids!(caption_current.btn_np_artist))
                .area()
                .rect(&cx);
            test_tap_point(&mut app, &mut cx, rect_center(np_artist_no_id));
            assert!(!app.state.now_playing_open);
            assert_eq!(app.state.route, NavRoute::Search);
            assert_eq!(app.state.search_query, "Local Singer");
            assert_eq!(app.state.search_filter, 1);

            // --- E. Lyrics header (Monolith & LiquidGlass) / CaptionCard in lyrics mode (Classic).
            {
                let mut snap = render_snapshot().write();
                snap.current_track_id = Some(solo_track.id.clone());
                snap.current_track = Some(solo_track.clone());
            }
            app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);
            app.state.now_playing_open = true;
            app.state.lyrics_open = true;
            screens::sync_all(&app.ui, &mut cx, &app.state, None);
            test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
            let (lyr_artist_id, lyr_title_id): (&[LiveId], &[LiveId]) = if is_classic {
                (
                    ids!(caption_current.btn_np_artist),
                    ids!(caption_current.btn_np_title),
                )
            } else {
                (ids!(btn_lyrics_artist), ids!(btn_lyrics_title))
            };
            let lyr_art_r = app.ui.widget(&cx, lyr_artist_id).area().rect(&cx);
            assert!(lyr_art_r.size.x > 20.0 && lyr_art_r.size.y > 10.0);
            test_tap_point(&mut app, &mut cx, rect_center(lyr_art_r));
            assert!(!app.state.now_playing_open);
            assert_eq!(
                app.state
                    .pending_detail_request
                    .as_ref()
                    .map(|r| &r.target),
                Some(&PendingDetailLoad::Artist("art-solo".into()))
            );

            app.state.now_playing_open = true;
            app.state.lyrics_open = true;
            screens::sync_all(&app.ui, &mut cx, &app.state, None);
            test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
            let lyr_title_r = app.ui.widget(&cx, lyr_title_id).area().rect(&cx);
            assert!(lyr_title_r.size.x > 20.0 && lyr_title_r.size.y > 10.0);
            test_tap_point(&mut app, &mut cx, rect_center(lyr_title_r));
            assert!(!app.state.now_playing_open);
            assert_eq!(
                app.state
                    .pending_detail_request
                    .as_ref()
                    .map(|r| &r.target),
                Some(&PendingDetailLoad::Album("alb-solo".into()))
            );

            // --- F. TrackActionsSheet: btn_action_artist, btn_action_title, btn_go_artist, btn_go_album
            //        (both single-artist and multi-artist).
            app.state.lyrics_open = false;
            app.state.now_playing_open = false;
            app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);
            for (target_id, expected_load) in [
                (
                    ids!(btn_action_artist) as &[LiveId],
                    PendingDetailLoad::Artist("art-solo".into()),
                ),
                (
                    ids!(btn_action_title),
                    PendingDetailLoad::Album("alb-solo".into()),
                ),
                (
                    ids!(btn_go_artist),
                    PendingDetailLoad::Artist("art-solo".into()),
                ),
                (
                    ids!(btn_go_album),
                    PendingDetailLoad::Album("alb-solo".into()),
                ),
            ] {
                app.state.cancel_pending_detail_request();
                app.state.pending_track = Some((solo_track.clone(), None));
                app.resync_open_sheets(&mut cx);
                assert!(app.ui.view(&cx, ids!(btn_go_artist)).visible());
                assert_eq!(
                    app.ui.label(&cx, ids!(btn_go_artist.label)).text(),
                    "Перейти к артисту"
                );
                assert!(app.ui.view(&cx, ids!(btn_go_album)).visible());
                test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
                let target_r = app.ui.widget(&cx, target_id).area().rect(&cx);
                assert!(
                    target_r.size.x > 20.0 && target_r.size.y > 10.0,
                    "{interface:?}: TrackActionsSheet target {target_id:?} rect invalid: {target_r:?}"
                );
                test_tap_point(&mut app, &mut cx, rect_center(target_r));
                assert!(
                    app.state.pending_track.is_none()
                        && !app.ui.view(&cx, ids!(track_actions)).visible(),
                    "{interface:?}: tapping {target_id:?} must close TrackActionsSheet"
                );
                assert_eq!(
                    app.state
                        .pending_detail_request
                        .as_ref()
                        .map(|r| &r.target),
                    Some(&expected_load),
                    "{interface:?}: tapping {target_id:?} must navigate to {expected_load:?}"
                );
            }

            // Multi-artist track in TrackActionsSheet: btn_go_artist shows "Артисты…" and opens ChoiceSheet;
            // btn_go_album is hidden when track has no album.
            if !is_classic {
                app.state.cancel_pending_detail_request();
                app.state.pending_track = Some((solo_track.clone(), None));
                app.resync_open_sheets(&mut cx);
                test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
                let cover_r = app
                    .ui
                    .widget(&cx, ids!(action_cover_wrap))
                    .area()
                    .rect(&cx);
                assert!(cover_r.size.x >= 40.0 && cover_r.size.y >= 40.0);
                test_tap_point(&mut app, &mut cx, rect_center(cover_r));
                assert!(app.state.pending_track.is_none());
                assert_eq!(
                    app.state
                        .pending_detail_request
                        .as_ref()
                        .map(|r| &r.target),
                    Some(&PendingDetailLoad::Album("alb-solo".into())),
                    "{interface:?}: tapping action_cover_wrap must load album"
                );
            }
            app.state.pending_track = Some((collab_track.clone(), None));
            app.resync_open_sheets(&mut cx);
            assert!(app.ui.view(&cx, ids!(btn_go_artist)).visible());
            assert_eq!(
                app.ui.label(&cx, ids!(btn_go_artist.label)).text(),
                "Артисты…"
            );
            assert!(!app.ui.view(&cx, ids!(btn_go_album)).visible());
            test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
            let go_art_r = app.ui.widget(&cx, ids!(btn_go_artist)).area().rect(&cx);
            test_tap_point(&mut app, &mut cx, rect_center(go_art_r));
            assert!(
                app.state.pending_track.is_none(),
                "{interface:?}: tapping multi-artist btn_go_artist must close TrackActionsSheet (rect={go_art_r:?})"
            );
            assert!(
                app.state.choice_open,
                "{interface:?}: tapping multi-artist btn_go_artist must open ChoiceSheet"
            );
            assert_eq!(
                app.ui.label(&cx, ids!(choice_title)).text(),
                "Выберите артиста"
            );
            screens::overlays::close_choices(
                &app.ui,
                &mut cx,
                &mut app.state,
                &mut app.sheet_driver,
            );
        }

        let mut snap = render_snapshot().write();
        snap.current_track_id = None;
        snap.current_track = None;
        snap.reduce_motion = false;
    }

    #[test]
    fn issue2_audit_change2_acceptance_all_six_scenarios() {
        let _guard = snapshot_test_guard();
        render_snapshot().write().reduce_motion = true;

        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        cx.display_context.screen_size = dvec2(390.0, 844.0);
        cx.display_context.safe_area_insets = SafeAreaInsets::default();
        cx.update_safe_inset_script_values(SafeAreaInsets::default());

        let mut app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            App::script_from_value(vm, value)
        });
        let pass = DrawPass::new(&mut cx);
        let mut draw_list = DrawList2d::new(&mut cx);

        let ym_track = Track {
            id: "tr-ym-1".into(),
            title: "Long Symphonic Horizon Track Title For Two-Line Wrapping Check".into(),
            artists: vec![noctune_api::Artist {
                id: "12345".into(),
                name: "Yandex Band".into(),
                ..Default::default()
            }],
            albums: vec![noctune_api::Album {
                id: "alb-999".into(),
                title: "Yandex LP".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let yt_track = Track {
            id: "yt:dQw4w9WgXcQ".into(),
            title: "YT Live Session".into(),
            artists: vec![noctune_api::Artist {
                id: "yt:UC123".into(),
                name: "YT Creator".into(),
                ..Default::default()
            }],
            albums: vec![noctune_api::Album {
                id: "yt:MPREb_123".into(),
                title: "YT Release".into(),
                ..Default::default()
            }],
            ..Default::default()
        };

        // Direct capability matrix verification.
        let caps_yt_only = ProviderCapabilities {
            has_ym: false,
            has_yt: true,
        };
        assert!(!caps_yt_only.can_load_id("12345"));
        assert!(caps_yt_only.can_load_id("yt:UC123"));
        assert!(caps_yt_only.can_search());
        let caps_ym_only = ProviderCapabilities {
            has_ym: true,
            has_yt: false,
        };
        assert!(caps_ym_only.can_load_id("12345"));
        assert!(!caps_ym_only.can_load_id("yt:UC123"));
        assert!(caps_ym_only.can_search());
        let caps_offline = ProviderCapabilities {
            has_ym: false,
            has_yt: false,
        };
        assert!(!caps_offline.can_load_id("12345"));
        assert!(!caps_offline.can_load_id("yt:UC123"));
        assert!(!caps_offline.can_search());

        for interface in [
            crate::state::MobileInterface::LiquidGlass,
            crate::state::MobileInterface::Monolith,
            crate::state::MobileInterface::Classic,
        ] {
            let is_classic = interface == crate::state::MobileInterface::Classic;
            assert!(app.show_interface(&mut cx, interface));
            app.state.provider_mode = noctune_cache::MusicProviderMode::Hybrid;
            app.state.local_access = false;
            cx.display_context.screen_size = dvec2(390.0, 844.0);
            cx.display_context.safe_area_insets = SafeAreaInsets::default();

            // 1. P0-CHANGE2-1: Library with moving_playlist = Some("pl:1:2") -> open player ->
            //    tap btn_np_artist / btn_np_title -> deliver ArtistLoaded / AlbumLoaded ->
            //    moving_playlist cleared and artist/album page visible (not folder creator).
            {
                let mut snap = render_snapshot().write();
                snap.current_track_id = Some(ym_track.id.clone());
                snap.current_track = Some(ym_track.clone());
            }
            app.navigate_with(&mut cx, NavRoute::Library, NavTransition::Instant);
            app.state.lib_sub = LibrarySubTab::Playlists;
            app.state.moving_playlist = Some("pl:1:2".into());
            app.ui
                .text_input(&cx, ids!(folder_input.input))
                .set_text(&mut cx, "Draft Folder");
            app.state.now_playing_open = true;
            app.state.lyrics_open = false;
            screens::sync_all(&app.ui, &mut cx, &app.state, None);
            test_draw_frame(&mut cx, &app, &pass, &mut draw_list);

            let np_art_r = app
                .ui
                .widget(&cx, ids!(caption_current.btn_np_artist))
                .area()
                .rect(&cx);
            test_tap_point(&mut app, &mut cx, rect_center(np_art_r));
            let mut art_info = ArtistBriefInfo::default();
            art_info.artist.id = "12345".into();
            art_info.artist.name = "Yandex Band".into();
            runtime::push_test_notification(CoreNotification::ArtistLoaded(art_info));
            app.process_notifications(&mut cx);
            assert!(
                app.state.moving_playlist.is_none(),
                "{interface:?}: ArtistLoaded must clear moving_playlist"
            );
            assert_eq!(app.state.route, NavRoute::Library);
            assert!(app.state.opened_artist.is_some());
            assert_eq!(
                app.ui.text_input(&cx, ids!(folder_input.input)).text(),
                "",
                "{interface:?}: ArtistLoaded must discard folder input text"
            );
            assert!(
                !app.ui.view(&cx, ids!(folder_controls)).visible(),
                "{interface:?}: ArtistLoaded must hide folder creator and show artist page"
            );

            // Same for AlbumLoaded:
            app.state.opened_artist = None;
            app.state.moving_playlist = Some("pl:1:2".into());
            app.ui
                .text_input(&cx, ids!(folder_input.input))
                .set_text(&mut cx, "Another Draft");
            app.state.now_playing_open = true;
            screens::sync_all(&app.ui, &mut cx, &app.state, None);
            test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
            let np_title_r = app
                .ui
                .widget(&cx, ids!(caption_current.btn_np_title))
                .area()
                .rect(&cx);
            test_tap_point(&mut app, &mut cx, rect_center(np_title_r));
            let mut alb_info = AlbumWithTracks::default();
            alb_info.id = "alb-999".into();
            alb_info.title = "Yandex LP".into();
            alb_info.volumes = vec![vec![ym_track.clone()]];
            runtime::push_test_notification(CoreNotification::AlbumLoaded(alb_info));
            app.process_notifications(&mut cx);
            assert!(
                app.state.moving_playlist.is_none(),
                "{interface:?}: AlbumLoaded must clear moving_playlist"
            );
            assert!(app.state.opened_playlist.is_some());
            assert!(
                !app.ui.view(&cx, ids!(folder_controls)).visible(),
                "{interface:?}: AlbumLoaded must hide folder creator and show album page"
            );
            // Also verify apply_playlist_loaded clears moving_playlist:
            app.state.moving_playlist = Some("pl:9:9".into());
            let mut pl = Playlist::default();
            pl.title = "Loaded PL".into();
            pl.tracks = vec![noctune_api::PlaylistTrackEntry {
                id: ym_track.id.clone(),
                track: Some(ym_track.clone()),
                ..Default::default()
            }];
            assert!(app.apply_playlist_loaded(pl, false));
            assert!(app.state.moving_playlist.is_none());
            app.state.opened_playlist = None;

            // 2. P1-CHANGE2-1: Provider & offline fallbacks.
            // (a) YoutubeOnly + YM track artist.id = "12345" -> Search with artist name.
            app.state.provider_mode = noctune_cache::MusicProviderMode::YoutubeOnly;
            app.state.local_access = false;
            app.state.cancel_pending_detail_request();
            {
                let mut snap = render_snapshot().write();
                snap.current_track_id = Some(ym_track.id.clone());
                snap.current_track = Some(ym_track.clone());
            }
            app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);
            app.state.now_playing_open = true;
            app.state.lyrics_open = false;
            screens::sync_all(&app.ui, &mut cx, &app.state, None);
            test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
            let r = app
                .ui
                .widget(&cx, ids!(caption_current.btn_np_artist))
                .area()
                .rect(&cx);
            test_tap_point(&mut app, &mut cx, rect_center(r));
            assert!(!app.state.now_playing_open);
            assert_eq!(
                app.state.route,
                NavRoute::Search,
                "{interface:?}: YoutubeOnly + YM artist must fall back to Search"
            );
            assert_eq!(app.state.search_filter, 1);
            assert_eq!(app.state.search_query, "Yandex Band");
            assert!(app.state.pending_detail_request.is_none());

            // (b) YandexOnly + YT track artist.id = "yt:UC123" -> Search with artist name.
            app.state.provider_mode = noctune_cache::MusicProviderMode::YandexOnly;
            app.state.local_access = false;
            {
                let mut snap = render_snapshot().write();
                snap.current_track_id = Some(yt_track.id.clone());
                snap.current_track = Some(yt_track.clone());
            }
            app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);
            app.state.now_playing_open = true;
            app.state.lyrics_open = false;
            screens::sync_all(&app.ui, &mut cx, &app.state, None);
            test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
            let r = app
                .ui
                .widget(&cx, ids!(caption_current.btn_np_artist))
                .area()
                .rect(&cx);
            test_tap_point(&mut app, &mut cx, rect_center(r));
            assert!(!app.state.now_playing_open);
            assert_eq!(
                app.state.route,
                NavRoute::Search,
                "{interface:?}: YandexOnly + YT artist must fall back to Search"
            );
            assert_eq!(app.state.search_filter, 1);
            assert_eq!(app.state.search_query, "YT Creator");
            assert!(app.state.pending_detail_request.is_none());

            // (c) Offline (client == None && !yt_enabled, modeled via local_access = true):
            //     keeps now_playing_open == true, stays off Search, shows honest toast.
            app.state.provider_mode = noctune_cache::MusicProviderMode::YandexOnly;
            app.state.local_access = true;
            app.state.toast_message = None;
            app.navigate_with(&mut cx, NavRoute::Library, NavTransition::Instant);
            app.state.now_playing_open = true;
            app.state.lyrics_open = false;
            screens::sync_all(&app.ui, &mut cx, &app.state, None);
            test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
            let r_art = app
                .ui
                .widget(&cx, ids!(caption_current.btn_np_artist))
                .area()
                .rect(&cx);
            test_tap_point(&mut app, &mut cx, rect_center(r_art));
            assert!(
                app.state.now_playing_open,
                "{interface:?}: offline artist tap must NOT close NowPlayingOverlay"
            );
            assert_eq!(
                app.state.route,
                NavRoute::Library,
                "{interface:?}: offline artist tap must stay off Search"
            );
            assert_eq!(
                app.state.toast_message.as_deref(),
                Some("Недоступно без сети или аккаунта")
            );
            app.state.toast_message = None;
            let r_title = app
                .ui
                .widget(&cx, ids!(caption_current.btn_np_title))
                .area()
                .rect(&cx);
            test_tap_point(&mut app, &mut cx, rect_center(r_title));
            assert!(
                app.state.now_playing_open,
                "{interface:?}: offline album tap must NOT close NowPlayingOverlay"
            );
            assert_eq!(app.state.route, NavRoute::Library);
            assert_eq!(
                app.state.toast_message.as_deref(),
                Some("Недоступно без сети или аккаунта")
            );

            // Restore Hybrid online for subsequent checks.
            app.state.provider_mode = noctune_cache::MusicProviderMode::Hybrid;
            app.state.local_access = false;
            {
                let mut snap = render_snapshot().write();
                snap.current_track_id = Some(ym_track.id.clone());
                snap.current_track = Some(ym_track.clone());
            }

            // 3. P1-CHANGE2-2: From Lyrics (now_playing_open = true, lyrics_open = true),
            //    tap lyrics artist -> BOTH now_playing_open == false AND lyrics_open == false,
            //    and cover stage is synced back to visible so reopening shows Cover view.
            app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);
            app.state.now_playing_open = true;
            app.state.lyrics_open = true;
            screens::sync_all(&app.ui, &mut cx, &app.state, None);
            test_draw_frame(&mut cx, &app, &pass, &mut draw_list);

            // 5a. Also assert real >= 24.0dp layout bounding-box height on lyrics header targets
            //     at 390x844 while Lyrics mode is drawn.
            if !is_classic {
                let lt_r = app.ui.widget(&cx, ids!(btn_lyrics_title)).area().rect(&cx);
                let la_r = app.ui.widget(&cx, ids!(btn_lyrics_artist)).area().rect(&cx);
                assert!(
                    lt_r.size.y >= 24.0,
                    "{interface:?}: btn_lyrics_title height must be >= 24.0dp (got {lt_r:?})"
                );
                assert!(
                    la_r.size.y >= 24.0,
                    "{interface:?}: btn_lyrics_artist height must be >= 24.0dp (got {la_r:?})"
                );
                test_tap_point(&mut app, &mut cx, rect_center(la_r));
            } else {
                let la_r = app
                    .ui
                    .widget(&cx, ids!(caption_current.btn_np_artist))
                    .area()
                    .rect(&cx);
                test_tap_point(&mut app, &mut cx, rect_center(la_r));
            }
            assert!(
                !app.state.now_playing_open && !app.state.lyrics_open,
                "{interface:?}: navigating from Lyrics must clear both now_playing_open and lyrics_open"
            );
            assert!(
                app.ui.view(&cx, ids!(np_cover_stage)).visible()
                    && !app.ui.view(&cx, ids!(np_lyrics_stage)).visible(),
                "{interface:?}: dismissing from Lyrics must restore np_cover_stage visibility"
            );
            app.state.cancel_pending_detail_request();

            // 4. P1-CHANGE2-3: Jam -> Queue -> TrackActions -> btn_go_artist -> ArtistLoaded
            //    -> Back -> Back => 1st Back returns to Queue, 2nd Back returns to Jam!
            app.navigate_with(&mut cx, NavRoute::Jam, NavTransition::Instant);
            app.navigate_with(&mut cx, NavRoute::Queue, NavTransition::Instant);
            assert_eq!(app.state.rail_origin, Some(NavRoute::Jam));
            app.state.pending_track = Some((ym_track.clone(), Some((0, 1))));
            app.resync_open_sheets(&mut cx);
            test_draw_frame(&mut cx, &app, &pass, &mut draw_list);

            // 5b. Assert TrackActionsSheet header touch targets >= 24.0dp at 390x844.
            let act_title_r = app.ui.widget(&cx, ids!(btn_action_title)).area().rect(&cx);
            let act_artist_r = app.ui.widget(&cx, ids!(btn_action_artist)).area().rect(&cx);
            assert!(
                act_title_r.size.y >= 24.0,
                "{interface:?}: btn_action_title height must be >= 24.0dp (got {act_title_r:?})"
            );
            assert!(
                act_artist_r.size.y >= 24.0,
                "{interface:?}: btn_action_artist height must be >= 24.0dp (got {act_artist_r:?})"
            );

            let go_art_r = app.ui.widget(&cx, ids!(btn_go_artist)).area().rect(&cx);
            test_tap_point(&mut app, &mut cx, rect_center(go_art_r));
            let mut art_info = ArtistBriefInfo::default();
            art_info.artist.id = "12345".into();
            art_info.artist.name = "Yandex Band".into();
            runtime::push_test_notification(CoreNotification::ArtistLoaded(art_info));
            app.process_notifications(&mut cx);
            assert_eq!(app.state.route, NavRoute::Library);
            assert_eq!(app.state.return_route, Some(NavRoute::Queue));
            assert_eq!(
                app.state.rail_origin,
                Some(NavRoute::Jam),
                "{interface:?}: rail_origin=Jam must survive Queue -> Library(Artist)"
            );
            assert!(app.go_back(&mut cx));
            assert_eq!(
                app.state.route,
                NavRoute::Queue,
                "{interface:?}: 1st Back must return to Queue"
            );
            assert_eq!(
                app.state.rail_origin,
                Some(NavRoute::Jam),
                "{interface:?}: rail_origin=Jam must survive return to Queue"
            );
            assert!(app.go_back(&mut cx));
            assert_eq!(
                app.state.route,
                NavRoute::Jam,
                "{interface:?}: 2nd Back must return to Jam"
            );

            // 5c. Assert btn_np_artist >= 24.0dp at 390x844 and caption_clip never clips
            //     btn_np_title / btn_np_artist at 320x568 and 844x390.
            app.state.now_playing_open = true;
            app.state.lyrics_open = false;
            screens::sync_all(&app.ui, &mut cx, &app.state, None);
            for (w, h) in [(390.0, 844.0), (320.0, 568.0), (844.0, 390.0)] {
                cx.display_context.screen_size = dvec2(w, h);
                test_draw_frame(&mut cx, &app, &pass, &mut draw_list);
                let clip_r = app.ui.widget(&cx, ids!(caption_clip)).area().rect(&cx);
                let title_r = app
                    .ui
                    .widget(&cx, ids!(caption_current.btn_np_title))
                    .area()
                    .rect(&cx);
                let artist_r = app
                    .ui
                    .widget(&cx, ids!(caption_current.btn_np_artist))
                    .area()
                    .rect(&cx);
                assert!(
                    title_r.size.y >= 24.0 && artist_r.size.y >= 24.0,
                    "{interface:?} {w}x{h}: caption touch targets must be >= 24.0dp: title={title_r:?} artist={artist_r:?}"
                );
                assert!(
                    title_r.pos.y >= clip_r.pos.y - 0.5
                        && artist_r.pos.y + artist_r.size.y <= clip_r.pos.y + clip_r.size.y + 0.5,
                    "{interface:?} {w}x{h}: caption targets must fit inside caption_clip: title={title_r:?} artist={artist_r:?} clip={clip_r:?}"
                );
            }
            app.state.now_playing_open = false;
        }

        // 6. LiquidGlassTrackActionsSheet with BOTH artist AND album (show_go_artist = true,
        //    show_go_album = true) at 390x390 with (24, 24) safe insets ->
        //    panel.pos.y >= 24.0 and panel.pos.y + panel.size.y <= 366.0.
        let short_insets = SafeAreaInsets {
            top: 24.0,
            bottom: 24.0,
            left: 0.0,
            right: 0.0,
        };
        cx.display_context.screen_size = dvec2(390.0, 390.0);
        cx.display_context.safe_area_insets = short_insets;
        cx.update_safe_inset_script_values(short_insets);
        let mut short_app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            App::script_from_value(vm, value)
        });
        assert!(short_app.show_interface(&mut cx, crate::state::MobileInterface::LiquidGlass));
        short_app.navigate_with(&mut cx, NavRoute::Home, NavTransition::Instant);
        short_app.state.pending_track = Some((ym_track.clone(), Some((0, 1))));
        short_app.resync_open_sheets(&mut cx);
        assert!(short_app.ui.view(&cx, ids!(btn_go_artist)).visible());
        assert!(short_app.ui.view(&cx, ids!(btn_go_album)).visible());
        test_draw_frame(&mut cx, &short_app, &pass, &mut draw_list);
        let panel_r = short_app
            .ui
            .widget(&cx, ids!(track_actions_panel))
            .area()
            .rect(&cx);
        assert!(
            panel_r.pos.y >= 24.0,
            "LiquidGlassTrackActionsSheet with artist+album crossed safe_top at 390x390 (24,24): panel={panel_r:?}"
        );
        assert!(
            panel_r.pos.y + panel_r.size.y <= 366.0,
            "LiquidGlassTrackActionsSheet with artist+album crossed safe_bottom at 390x390 (24,24): panel={panel_r:?}"
        );

        let mut snap = render_snapshot().write();
        snap.current_track_id = None;
        snap.current_track = None;
        snap.reduce_motion = false;
    }
}
