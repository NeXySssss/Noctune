//! Mobile screen modules, unified `AppShellRoot` composition, palette propagation, and route switching.

#[path = "classic/shell.rs"]
pub(crate) mod classic;
#[path = "liquid_glass/shell.rs"]
pub(crate) mod liquid_glass;

pub mod dj;
pub mod equalizer;
pub mod home;
pub mod jam;
pub mod library;
pub mod overlays;
pub mod player;
#[cfg(all(test, target_os = "linux"))]
pub mod preview;
pub mod profile;
pub mod queue;
pub mod search;
pub mod settings;
pub mod stats;
pub mod studio;
pub mod tree;

use crate::runtime;
use crate::state::{render_snapshot, MobileInterface, MobileState, NavRoute};
use crate::theme::ThemePalette;
#[allow(unused_imports)]
pub use crate::widgets::primitives::{
    apply_player_rail_palette, handle_player_rail_actions, set_player_rail_active,
    set_tab_visual, PlayerRailTarget,
};
use crate::widgets::primitives::{tint, tint_with_border};
use crate::widgets::route_stage::RouteStageWidgetRefExt;
use crate::widgets::touch_pad::tapped;
use makepad_widgets::*;
use noctune_core::PlayerCore;

const NAV_ITEMS: [&[LiveId]; 5] = [
    ids!(nav_home),
    ids!(nav_search),
    ids!(nav_library),
    ids!(nav_jam),
    ids!(nav_settings),
];

const ALL_PAGE_ROUTES: [(&[LiveId], NavRoute); 12] = [
    (ids!(page_studio), NavRoute::Studio),
    (ids!(page_stats), NavRoute::Stats),
    (ids!(page_tree), NavRoute::Tree),
    (ids!(page_jam), NavRoute::Jam),
    (ids!(page_home), NavRoute::Home),
    (ids!(page_search), NavRoute::Search),
    (ids!(page_library), NavRoute::Library),
    (ids!(page_queue), NavRoute::Queue),
    (ids!(page_dj), NavRoute::DjMix),
    (ids!(page_settings), NavRoute::Settings),
    (ids!(page_profile), NavRoute::Profile),
    (ids!(page_eq), NavRoute::Equalizer),
];

#[cfg(target_os = "ios")]
pub const NP_STAGE_EDGE_ZONE_DP: f64 = 56.0;
#[cfg(not(target_os = "ios"))]
pub const NP_STAGE_EDGE_ZONE_DP: f64 = 28.0;

mod dsl {
    use makepad_widgets::*;

    script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.InterfaceHostBase = #(super::InterfaceHost::register_widget(vm))
    mod.widgets.InterfaceHost = set_type_default() do mod.widgets.InterfaceHostBase{
        width: Fill height: Fill
    }

    mod.widgets.AppShellRoot = View{
        width: Fill height: Fill
        flow: Overlay

        // Main shell (safe-inset padded, overlay deck so `content_area` never changes height)
        shell_view := SolidView{
            width: Fill height: Fill
            flow: Overlay
            draw_bg.color: #x08080a
            padding: Inset{
                top: mod.widgets.SAFE_INSET_PAD_TOP
                right: mod.widgets.SAFE_INSET_PAD_RIGHT
                bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM
                left: mod.widgets.SAFE_INSET_PAD_LEFT
            }

            content_area := mod.widgets.RouteStage{
                width: Fill height: Fill
                flow: Overlay
                clip_x: true clip_y: true

                page_studio := mod.widgets.StudioPage{}
                page_stats := mod.widgets.StatsPage{}
                page_tree := mod.widgets.TreePage{}
                page_jam := mod.widgets.JamPage{}
                page_home := mod.widgets.HomePage{ visible: true }
                page_search := mod.widgets.SearchPage{}
                page_library := mod.widgets.LibraryPage{}
                page_queue := mod.widgets.QueuePage{}
                page_dj := mod.widgets.DjPage{}
                page_settings := mod.widgets.SettingsPage{}
                page_profile := mod.widgets.ProfilePage{}
                page_eq := mod.widgets.EqualizerPage{}
            }

            View{
                width: Fill height: Fill
                align: Align{y: 1.0}
                monolith_deck := SolidView{
                    width: Fill height: Fit
                    flow: Down spacing: 0
                    cursor: MouseCursor.Default
                    draw_bg.color: #x08080a

                deck_top_divider := SolidView{
                    visible: false
                    width: Fill height: 1
                    draw_bg.color: #xffffff1c
                }

                mini_player := mod.widgets.MiniPlayerView{
                    height: 54
                    margin: 0
                    draw_bg.color: #x08080a
                    draw_bg.border_radius: 0.0
                    draw_bg.border_size: 0.0
                    draw_bg.border_color: #x00000000
                    mini_progress.height: 2
                }

                bottom_nav_divider := SolidView{
                    visible: false
                    width: Fill height: 1
                    margin: Inset{left: 16 right: 16}
                    draw_bg.color: #xffffff0f
                }

                bottom_nav := SolidView{
                    new_batch: true
                    width: Fill height: 50
                    padding: Inset{left: 10 right: 10}
                    flow: Right align: Align{y: 0.5}
                    draw_bg.color: #x08080a

                    nav_home := TabItem{
                        height: 50
                        idle := View{
                            visible: false
                            width: Fill height: Fill
                            flow: Down spacing: 4 align: Align{x: 0.5 y: 0.5}
                            caption := NavCaption{
                                text: "Главная"
                                draw_text.color: #x8a8680
                                draw_text.text_style: theme.font_regular{font_size: 9.0}
                            }
                        }
                        selected := View{
                            visible: true
                            width: Fill height: Fill
                            flow: Down spacing: 4 align: Align{x: 0.5 y: 0.5}
                            caption := NavCaption{
                                text: "Главная"
                                draw_text.color: #xf3efe8
                                draw_text.text_style: theme.font_bold{font_size: 9.0}
                            }
                            dot := RoundedView{
                                width: 4 height: 4
                                draw_bg.color: #xff6b2c
                                draw_bg.border_radius: 1.0
                            }
                        }
                        press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Главная" }
                    }
                    nav_search := TabItem{
                        height: 50
                        idle := View{
                            visible: true
                            width: Fill height: Fill
                            flow: Down spacing: 4 align: Align{x: 0.5 y: 0.5}
                            caption := NavCaption{
                                text: "Поиск"
                                draw_text.color: #x8a8680
                                draw_text.text_style: theme.font_regular{font_size: 9.0}
                            }
                        }
                        selected := View{
                            visible: false
                            width: Fill height: Fill
                            flow: Down spacing: 4 align: Align{x: 0.5 y: 0.5}
                            caption := NavCaption{
                                text: "Поиск"
                                draw_text.color: #xf3efe8
                                draw_text.text_style: theme.font_bold{font_size: 9.0}
                            }
                            dot := RoundedView{
                                width: 4 height: 4
                                draw_bg.color: #xff6b2c
                                draw_bg.border_radius: 1.0
                            }
                        }
                        press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Поиск" }
                    }
                    nav_library := TabItem{
                        height: 50
                        idle := View{
                            visible: true
                            width: Fill height: Fill
                            flow: Down spacing: 4 align: Align{x: 0.5 y: 0.5}
                            caption := NavCaption{
                                text: "Медиа"
                                draw_text.color: #x8a8680
                                draw_text.text_style: theme.font_regular{font_size: 9.0}
                            }
                        }
                        selected := View{
                            visible: false
                            width: Fill height: Fill
                            flow: Down spacing: 4 align: Align{x: 0.5 y: 0.5}
                            caption := NavCaption{
                                text: "Медиа"
                                draw_text.color: #xf3efe8
                                draw_text.text_style: theme.font_bold{font_size: 9.0}
                            }
                            dot := RoundedView{
                                width: 4 height: 4
                                draw_bg.color: #xff6b2c
                                draw_bg.border_radius: 1.0
                            }
                        }
                        press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Медиатека" }
                    }
                    nav_jam := TabItem{
                        height: 50
                        idle := View{
                            visible: true
                            width: Fill height: Fill
                            flow: Down spacing: 4 align: Align{x: 0.5 y: 0.5}
                            caption := NavCaption{
                                text: "Jam"
                                draw_text.color: #x8a8680
                                draw_text.text_style: theme.font_regular{font_size: 9.0}
                            }
                        }
                        selected := View{
                            visible: false
                            width: Fill height: Fill
                            flow: Down spacing: 4 align: Align{x: 0.5 y: 0.5}
                            caption := NavCaption{
                                text: "Jam"
                                draw_text.color: #xf3efe8
                                draw_text.text_style: theme.font_bold{font_size: 9.0}
                            }
                            dot := RoundedView{
                                width: 4 height: 4
                                draw_bg.color: #xff6b2c
                                draw_bg.border_radius: 1.0
                            }
                        }
                        press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Jam" }
                    }
                    nav_settings := TabItem{
                        height: 50
                        idle := View{
                            visible: true
                            width: Fill height: Fill
                            flow: Down spacing: 4 align: Align{x: 0.5 y: 0.5}
                            caption := NavCaption{
                                text: "Опции"
                                draw_text.color: #x8a8680
                                draw_text.text_style: theme.font_regular{font_size: 9.0}
                            }
                        }
                        selected := View{
                            visible: false
                            width: Fill height: Fill
                            flow: Down spacing: 4 align: Align{x: 0.5 y: 0.5}
                            caption := NavCaption{
                                text: "Опции"
                                draw_text.color: #xf3efe8
                                draw_text.text_style: theme.font_bold{font_size: 9.0}
                            }
                            dot := RoundedView{
                                width: 4 height: 4
                                draw_bg.color: #xff6b2c
                                draw_bg.border_radius: 1.0
                            }
                        }
                        press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Настройки" }
                    }
                }
                }
            }
        }

        // Clipped snow overlay placed BELOW player/modals/toasts
        snow_layer := View{
            new_batch: true
            visible: false
            width: Fill height: Fill
            clip_x: true clip_y: true
            padding: Inset{
                top: mod.widgets.SAFE_INSET_PAD_TOP
                bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 54.0
            }
            WinterLayer{bulbs: false}
        }

        player_shade := SolidView{
            visible: false width: Fill height: Fill
            draw_bg.color: #x00000000
            TouchPad{ press_feedback: false }
        }
        now_playing_overlay := mod.widgets.NowPlayingOverlay{}
        track_actions := mod.widgets.TrackActionsSheet{}
        connect_sheet := mod.widgets.ConnectSheet{}
        choice_sheet := mod.widgets.ChoiceSheet{}
        toast_layer := mod.widgets.ToastBar{
            padding.top: mod.widgets.SAFE_INSET_PAD_TOP
        }
        auth_overlay := mod.widgets.AuthOverlay{}
    }
    }
}

pub(crate) fn script_mod(vm: &mut ScriptVm) {
    crate::widgets::script_mod(vm);
    tree::script_mod(vm);
    home::script_mod(vm);
    search::script_mod(vm);
    library::script_mod(vm);
    studio::script_mod(vm);
    stats::script_mod(vm);
    jam::script_mod(vm);
    settings::script_mod(vm);
    profile::script_mod(vm);
    equalizer::script_mod(vm);
    queue::script_mod(vm);
    dj::script_mod(vm);
    player::script_mod(vm);
    overlays::script_mod(vm);
    dsl::script_mod(vm);

    // Keep the templates separate. Only the chosen tree owns widgets, timers and textures.
    crate::widgets::primitives::classic::script_mod(vm);
    crate::widgets::lists::classic::script_mod(vm);
    home::classic::script_mod(vm);
    search::classic::script_mod(vm);
    library::classic::script_mod(vm);
    studio::classic::script_mod(vm);
    stats::classic::script_mod(vm);
    jam::classic::script_mod(vm);
    settings::classic::script_mod(vm);
    equalizer::classic::script_mod(vm);
    queue::classic::script_mod(vm);
    dj::classic::script_mod(vm);
    player::classic::script_mod(vm);
    overlays::classic::script_mod(vm);
    classic::script_mod(vm);
    liquid_glass::script_mod(vm);
}

#[derive(Script, WidgetRef, WidgetRegister)]
pub struct InterfaceHost {
    #[uid]
    uid: WidgetUid,
    #[source]
    source: ScriptObjectRef,
    #[walk]
    walk: Walk,
    #[rust]
    area: Area,
    #[rust]
    templates: ComponentMap<LiveId, ScriptObjectRef>,
    #[rust]
    active: Option<(LiveId, WidgetRef)>,
}

impl ScriptHook for InterfaceHost {
    fn on_before_apply(
        &mut self,
        _vm: &mut ScriptVm,
        apply: &Apply,
        _scope: &mut Scope,
        _value: ScriptValue,
    ) {
        if apply.is_reload() {
            self.templates.clear();
        }
    }

    fn on_after_apply(
        &mut self,
        vm: &mut ScriptVm,
        apply: &Apply,
        scope: &mut Scope,
        value: ScriptValue,
    ) {
        if !apply.is_eval()
            && let Some(obj) = value.as_object()
        {
            vm.vec_with(obj, |vm, vec| {
                for kv in vec {
                    let Some(id) = kv.key.as_id() else { continue };
                    if let Some(template_obj) = kv.value.as_object() {
                        self.templates.insert(id, vm.new_object_ref(template_obj));
                    }
                    if let Some((active_id, active_widget)) = self.active.as_mut()
                        && *active_id == id
                    {
                        active_widget.script_apply(vm, apply, scope, kv.value);
                    }
                }
            });
        }
        if self.active.is_none() {
            let initial_id = id!(classic_layout);
            if let Some(template_ref) = self.templates.get(&initial_id) {
                let template_value: ScriptValue = template_ref.as_object().into();
                let widget = WidgetRef::script_from_value_scoped(vm, scope, template_value);
                self.active = Some((initial_id, widget));
            }
        }
        vm.cx_mut().widget_tree_mark_dirty(self.uid);
    }
}

impl WidgetNode for InterfaceHost {
    fn widget_uid(&self) -> WidgetUid {
        self.uid
    }

    fn walk(&mut self, cx: &mut Cx) -> Walk {
        if let Some((_, active)) = self.active.as_ref() {
            active.walk(cx)
        } else {
            self.walk
        }
    }

    fn area(&self) -> Area {
        if let Some((_, active)) = self.active.as_ref() {
            active.area()
        } else {
            self.area
        }
    }

    fn children(&self, visit: &mut dyn FnMut(LiveId, WidgetRef)) {
        if let Some((id, active)) = self.active.as_ref() {
            visit(*id, active.clone());
        }
    }

    fn find_widgets_from_point(&self, cx: &Cx, point: DVec2, found: &mut dyn FnMut(&WidgetRef)) {
        if let Some((_, active)) = self.active.as_ref() {
            active.find_widgets_from_point(cx, point, found);
        }
    }

    fn redraw(&mut self, cx: &mut Cx) {
        if let Some((_, active)) = self.active.as_mut() {
            active.redraw(cx);
        }
    }
}

impl Widget for InterfaceHost {
    fn semantics(&self, _cx: &Cx, node: &mut a11y_tree::Node) {
        node.role = a11y_tree::Role::Generic;
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if let Some((_, active)) = self.active.as_mut() {
            active.handle_event(cx, event, scope);
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        if let Some((_, active)) = self.active.as_mut() {
            active.draw_walk(cx, scope, walk)?;
        }
        DrawStep::done()
    }
}

pub(crate) fn is_classic(ui: &WidgetRef, cx: &mut Cx) -> bool {
    ui.widget(cx, ids!(classic_layout)).widget_uid() != WidgetUid(0)
}

pub(crate) fn is_liquid_glass(ui: &WidgetRef, cx: &mut Cx) -> bool {
    ui.widget(cx, ids!(liquid_glass_layout)).widget_uid() != WidgetUid(0)
}

pub(crate) fn active_interface(ui: &WidgetRef, cx: &mut Cx) -> Option<MobileInterface> {
    if is_liquid_glass(ui, cx) {
        Some(MobileInterface::LiquidGlass)
    } else if is_classic(ui, cx) {
        Some(MobileInterface::Classic)
    } else if ui.widget(cx, ids!(monolith_layout)).widget_uid() != WidgetUid(0) {
        Some(MobileInterface::Monolith)
    } else {
        None
    }
}

pub(crate) const LIQUID_GLASS_PANES: [&[LiveId]; 12] = [
    ids!(liquid_glass_deck),
    ids!(np_pill_close),
    ids!(np_pill_quality),
    ids!(np_pill_actions),
    ids!(np_rail),
    ids!(queue_rail),
    ids!(dj_rail),
    ids!(eq_rail),
    ids!(track_actions_panel),
    ids!(choice_panel),
    ids!(connect_panel),
    ids!(toast_bar),
];

pub(crate) fn sync_liquid_glass_runtime(ui: &WidgetRef, cx: &mut Cx, solid_mode: bool) {
    if !is_liquid_glass(ui, cx) {
        return;
    }
    use crate::widgets::NoctuneGlassPaneWidgetRefExt;
    for pane_id in LIQUID_GLASS_PANES {
        let pane = ui.noctune_glass_pane(cx, pane_id);
        pane.set_solid_mode(cx, solid_mode);
    }
}

pub(crate) fn clear_liquid_glass_held_snapshots(ui: &WidgetRef, cx: &mut Cx) {
    if !is_liquid_glass(ui, cx) {
        return;
    }
    use crate::widgets::NoctuneGlassPaneWidgetRefExt;
    for pane_id in [
        ids!(track_actions_panel) as &[LiveId],
        ids!(choice_panel),
        ids!(connect_panel),
        ids!(toast_bar),
    ] {
        ui.noctune_glass_pane(cx, pane_id).clear_held_snapshot();
    }
}

pub(crate) fn replace_layout(
    ui: &WidgetRef,
    cx: &mut Cx,
    interface: crate::state::MobileInterface,
) -> bool {
    use crate::state::MobileInterface;

    let host = ui.widget(cx, ids!(interface_host));
    let uid = host.widget_uid();
    if uid == WidgetUid(0) {
        return false;
    }
    let name = match interface {
        MobileInterface::Classic => id!(classic_layout),
        MobileInterface::Monolith => id!(monolith_layout),
        MobileInterface::LiquidGlass => id!(liquid_glass_layout),
    };
    let template_obj = host
        .borrow::<InterfaceHost>()
        .and_then(|h| h.templates.get(&name).cloned());
    let root = cx.with_vm(|vm| {
        let template = match template_obj {
            Some(obj) => ScriptValue::from(obj.as_object()),
            None => match interface {
                MobileInterface::Classic => {
                    script_eval!(vm, { mod.widgets.ClassicAppShellRoot{} })
                }
                MobileInterface::Monolith => {
                    script_eval!(vm, { mod.widgets.AppShellRoot{} })
                }
                MobileInterface::LiquidGlass => {
                    script_eval!(vm, { mod.widgets.LiquidGlassAppShellRoot{} })
                }
            },
        };
        WidgetRef::script_from_value(vm, template)
    });
    if root.widget_uid() == WidgetUid(0) {
        return false;
    }
    let old = {
        let Some(mut host_mut) = host.borrow_mut::<InterfaceHost>() else {
            return false;
        };
        host_mut.active.replace((name, root.clone()))
    };
    drop(old);
    cx.widget_query_invalidation_event = Some(cx.event_id());
    cx.widget_tree_mark_dirty(uid);
    cx.widget_tree_insert_child_deep(uid, name, root);
    cx.redraw_all();
    true
}

pub(crate) fn apply_switch_palette(
    ui: &WidgetRef,
    cx: &mut Cx,
    id: &[LiveId],
    palette: &ThemePalette,
) {
    let control = ui.widget(cx, id);
    tint_with_border(
        cx,
        control.widget(cx, ids!(switch_off)),
        palette.bg_input,
        palette.border_strong,
    );
    tint_with_border(
        cx,
        control.widget(cx, ids!(switch_on)),
        palette.accent_primary,
        palette.accent_hover,
    );
}

/// Compute `(show_mini, show_nav, show_top_div, show_nav_div)` for the OLED `MonolithDeck`.
pub fn deck_visibility(route: NavRoute, has_current_track: bool) -> (bool, bool, bool, bool) {
    let show_nav = matches!(
        route,
        NavRoute::Home
            | NavRoute::Search
            | NavRoute::Library
            | NavRoute::Jam
            | NavRoute::Stats
            | NavRoute::Settings
            | NavRoute::Tree
    );
    let show_mini = has_current_track
        && matches!(
            route,
            NavRoute::Home
                | NavRoute::Search
                | NavRoute::Library
                | NavRoute::Jam
                | NavRoute::Settings
                | NavRoute::Tree
        );
    let show_top_div = show_mini || show_nav;
    let show_nav_div = show_mini && show_nav;
    (show_mini, show_nav, show_top_div, show_nav_div)
}

pub fn monolith_deck_height(route: NavRoute, has_current_track: bool) -> f64 {
    let (show_mini, show_nav, show_top_div, show_nav_div) =
        deck_visibility(route, has_current_track);
    let mut h = 0.0;
    if show_top_div {
        h += 1.0;
    }
    if show_mini {
        h += 54.0;
    }
    if show_nav_div {
        h += 1.0;
    }
    if show_nav {
        h += 50.0;
    }
    h
}

pub fn classic_show_mini(
    route: NavRoute,
    has_current_track: bool,
    queue_show_played: bool,
) -> bool {
    has_current_track && !(route == NavRoute::Queue && !queue_show_played)
}

pub fn classic_deck_height(
    route: NavRoute,
    has_current_track: bool,
    queue_show_played: bool,
) -> f64 {
    let nav_h = 56.0;
    let mini_h = if classic_show_mini(route, has_current_track, queue_show_played) {
        62.0
    } else {
        0.0
    };
    nav_h + mini_h
}

/// Compute `(show_mini, show_nav, show_any, show_nav_div)` for the floating `LiquidGlassDockPane`.
/// Keeps `mini_player` visible on `NavRoute::Stats` when a track is playing so navigating
/// `Home -> Итоги` does not shrink the floating glass dock from `133dp` to `74dp`.
pub fn liquid_glass_deck_visibility(
    route: NavRoute,
    has_current_track: bool,
) -> (bool, bool, bool, bool) {
    let show_nav = matches!(
        route,
        NavRoute::Home
            | NavRoute::Search
            | NavRoute::Library
            | NavRoute::Jam
            | NavRoute::Stats
            | NavRoute::Settings
            | NavRoute::Tree
    );
    let show_mini = has_current_track && show_nav;
    let show_any = show_mini || show_nav;
    let show_nav_div = show_mini && show_nav;
    (show_mini, show_nav, show_any, show_nav_div)
}

pub fn liquid_glass_deck_height(route: NavRoute, has_current_track: bool) -> f64 {
    let (show_mini, show_nav, _, show_nav_div) =
        liquid_glass_deck_visibility(route, has_current_track);
    if !show_mini && !show_nav {
        return 0.0;
    }
    let mut h = 8.0 + 12.0; // bottom float (8dp) + scroll breathing clearance (12dp)
    if show_mini {
        h += 58.0;
    }
    if show_nav_div {
        h += 1.0;
    }
    if show_nav {
        h += 54.0;
    }
    h
}

fn set_scroll_body_bottom_pad(ui: &WidgetRef, cx: &mut Cx, id: &[LiveId], bottom: f64) {
    if let Some(mut v) = ui.view(cx, id).borrow_mut() {
        if (v.layout.padding.bottom - bottom).abs() > 0.5 {
            v.layout.padding.bottom = bottom;
        }
    }
}

pub(crate) fn apply_page_deck_insets(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    has_current_track: bool,
) {
    let is_lg = state.interface == MobileInterface::LiquidGlass;
    for (page_id, route) in ALL_PAGE_ROUTES {
        let target = match state.interface {
            MobileInterface::Classic => {
                classic_deck_height(route, has_current_track, state.queue_show_played)
            }
            MobileInterface::Monolith => monolith_deck_height(route, has_current_track),
            // LiquidGlass pages span 100% height so scrolling content visibly blurs behind the
            // floating glass dock / player rail; bottom clearance is applied inside each scroller.
            MobileInterface::LiquidGlass => 0.0,
        };
        if let Some(mut v) = ui.view(cx, page_id).borrow_mut() {
            if (v.layout.padding.bottom - target).abs() > 0.5 {
                v.layout.padding.bottom = target;
            }
        }
    }

    if is_lg {
        let home_h = liquid_glass_deck_height(NavRoute::Home, has_current_track);
        let search_h = liquid_glass_deck_height(NavRoute::Search, has_current_track);
        let lib_h = liquid_glass_deck_height(NavRoute::Library, has_current_track);
        let jam_h = liquid_glass_deck_height(NavRoute::Jam, has_current_track);
        let settings_h = liquid_glass_deck_height(NavRoute::Settings, has_current_track);
        let stats_h = liquid_glass_deck_height(NavRoute::Stats, has_current_track);
        let tree_h = liquid_glass_deck_height(NavRoute::Tree, has_current_track);

        crate::widgets::lists::set_list_bottom_spacer(ui, cx, ids!(search_list), search_h);
        crate::widgets::lists::set_list_bottom_spacer(ui, cx, ids!(library_list), lib_h);
        let queue_has_actions = ui.view(cx, ids!(queue_bottom_actions)).visible();
        let queue_actions_margin = if state.is_ime_visible() { 0.0 } else { 68.0 };
        if let Some(mut actions) = ui.view(cx, ids!(queue_bottom_actions)).borrow_mut() {
            if (actions.walk.margin.bottom - queue_actions_margin).abs() > 0.5 {
                actions.walk.margin.bottom = queue_actions_margin;
                actions.redraw(cx);
            }
        }
        let queue_spacer = if state.is_ime_visible() {
            if queue_has_actions { 76.0 } else { 0.0 }
        } else if queue_has_actions {
            144.0
        } else {
            76.0
        };
        crate::widgets::lists::set_list_bottom_spacer(ui, cx, ids!(queue_list), queue_spacer);

        home::set_body_bottom_pad(ui, cx, home_h.max(28.0));
        set_scroll_body_bottom_pad(ui, cx, ids!(jam_scroll_body), jam_h.max(32.0));
        set_scroll_body_bottom_pad(ui, cx, ids!(settings_scroll_body), settings_h.max(32.0));
        set_scroll_body_bottom_pad(ui, cx, ids!(stats_scroll_body), stats_h.max(32.0));
        set_scroll_body_bottom_pad(ui, cx, ids!(tree_scroll_body), tree_h.max(24.0));
        set_scroll_body_bottom_pad(ui, cx, ids!(dj_scroll_body), 86.0);
        set_scroll_body_bottom_pad(ui, cx, ids!(eq_scroll_body), 86.0);
    } else {
        crate::widgets::lists::set_list_bottom_spacer(ui, cx, ids!(search_list), 0.0);
        crate::widgets::lists::set_list_bottom_spacer(ui, cx, ids!(library_list), 0.0);
        crate::widgets::lists::set_list_bottom_spacer(ui, cx, ids!(queue_list), 0.0);
        if state.interface == MobileInterface::Monolith {
            home::set_body_bottom_pad(ui, cx, 28.0);
            set_scroll_body_bottom_pad(ui, cx, ids!(jam_scroll_body), 32.0);
            set_scroll_body_bottom_pad(ui, cx, ids!(settings_scroll_body), 32.0);
            set_scroll_body_bottom_pad(ui, cx, ids!(stats_scroll_body), 32.0);
            set_scroll_body_bottom_pad(ui, cx, ids!(tree_scroll_body), 24.0);
            set_scroll_body_bottom_pad(ui, cx, ids!(dj_scroll_body), 24.0);
            set_scroll_body_bottom_pad(ui, cx, ids!(eq_scroll_body), 20.0);
        }
    }
}

pub(crate) fn set_tab_active(ui: &WidgetRef, cx: &mut Cx, id: &[LiveId], active: bool) {
    set_tab_visual(ui, cx, id, active);
}

pub(crate) fn apply_monolith_deck_visibility(
    ui: &WidgetRef,
    cx: &mut Cx,
    route: NavRoute,
    has_current_track: bool,
) {
    let (show_mini, show_nav, show_top_div, show_nav_div) =
        deck_visibility(route, has_current_track);
    ui.view(cx, ids!(monolith_deck))
        .set_visible(cx, show_top_div);
    ui.view(cx, ids!(deck_top_divider))
        .set_visible(cx, show_top_div);
    ui.view(cx, ids!(mini_player)).set_visible(cx, show_mini);
    ui.view(cx, ids!(bottom_nav_divider))
        .set_visible(cx, show_nav_div);
    ui.view(cx, ids!(bottom_nav)).set_visible(cx, show_nav);
}

pub(crate) fn apply_monolith_deck_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    tint(cx, ui.widget(cx, ids!(shell_view)), palette.bg_outer);
    tint(cx, ui.widget(cx, ids!(monolith_deck)), palette.bg_outer);
    tint(
        cx,
        ui.widget(cx, ids!(deck_top_divider)),
        palette.hairline_hi,
    );
    tint_with_border(
        cx,
        ui.widget(cx, ids!(mini_player)),
        palette.bg_outer,
        Vec4f::default(),
    );
    tint(cx, ui.widget(cx, ids!(bottom_nav_divider)), palette.hairline);
    tint(cx, ui.widget(cx, ids!(bottom_nav)), palette.bg_outer);
    for id in NAV_ITEMS {
        let item = ui.widget(cx, id);
        item.label(cx, ids!(selected.caption))
            .set_text_color(cx, palette.ivory);
        tint(cx, item.widget(cx, ids!(selected.dot)), palette.accent_primary);
        item.label(cx, ids!(idle.caption))
            .set_text_color(cx, palette.text_muted);
    }
}

pub(crate) fn set_panel_visible(ui: &WidgetRef, cx: &mut Cx, id: &[LiveId], visible: bool) {
    use crate::widgets::NoctuneGlassPane;
    let w = ui.widget(cx, id);
    if let Some(mut pane) = w.borrow_mut::<NoctuneGlassPane>() {
        pane.set_visible(cx, visible);
    } else {
        w.as_view().set_visible(cx, visible);
    }
}

#[cfg(test)]
pub(crate) fn panel_visible(ui: &WidgetRef, cx: &mut Cx, id: &[LiveId]) -> bool {
    use crate::widgets::NoctuneGlassPane;
    let w = ui.widget(cx, id);
    if let Some(pane) = w.borrow::<NoctuneGlassPane>() {
        pane.view.visible
    } else {
        w.as_view().visible()
    }
}

pub(crate) fn set_panel_walk(ui: &WidgetRef, cx: &mut Cx, id: &[LiveId], walk: Walk) {
    use crate::widgets::NoctuneGlassPane;
    let w = ui.widget(cx, id);
    if let Some(mut pane) = w.borrow_mut::<NoctuneGlassPane>() {
        pane.view.walk = walk;
        pane.view.redraw(cx);
    } else {
        w.as_view().set_walk(cx, walk);
    }
}

pub(crate) fn panel_bottom_padding(ui: &WidgetRef, cx: &Cx, id: &[LiveId]) -> Option<f64> {
    use crate::widgets::NoctuneGlassPane;
    let w = ui.widget(cx, id);
    if let Some(pane) = w.borrow::<NoctuneGlassPane>() {
        Some(pane.view.layout.padding.bottom)
    } else {
        w.as_view().borrow().map(|v| v.layout.padding.bottom)
    }
}

pub(crate) fn apply_liquid_glass_deck_visibility(
    ui: &WidgetRef,
    cx: &mut Cx,
    route: NavRoute,
    has_current_track: bool,
    hidden_by_overlay: bool,
) {
    let (show_mini, show_nav, show_any, show_nav_div) =
        liquid_glass_deck_visibility(route, has_current_track);
    let deck_visible = show_any && !hidden_by_overlay;
    ui.view(cx, ids!(liquid_glass_deck_wrap))
        .set_visible(cx, deck_visible);
    set_panel_visible(ui, cx, ids!(liquid_glass_deck), deck_visible);
    ui.view(cx, ids!(mini_player))
        .set_visible(cx, show_mini && !hidden_by_overlay);
    ui.view(cx, ids!(bottom_nav_divider))
        .set_visible(cx, show_nav_div && !hidden_by_overlay);
    ui.view(cx, ids!(bottom_nav))
        .set_visible(cx, show_nav && !hidden_by_overlay);
}

pub(crate) fn apply_liquid_glass_rails_visibility(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    transitioning: bool,
) {
    if state.interface != MobileInterface::LiquidGlass {
        return;
    }
    let suppressed = transitioning
        || state.now_playing_open
        || state.auth_visible
        || state.player_slide.is_some()
        || state.pull_height.is_some()
        || state.is_ime_visible();
    for (target_route, wrap_id, rail_id) in [
        (NavRoute::Queue, ids!(queue_rail_wrap) as &[LiveId], ids!(queue_rail) as &[LiveId]),
        (NavRoute::DjMix, ids!(dj_rail_wrap), ids!(dj_rail)),
        (NavRoute::Equalizer, ids!(eq_rail_wrap), ids!(eq_rail)),
    ] {
        let vis = !suppressed && state.route == target_route;
        ui.view(cx, wrap_id).set_visible(cx, vis);
        set_panel_visible(ui, cx, rail_id, vis);
    }
}

pub(crate) fn sync_liquid_glass_chrome(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    has_current_track: bool,
) {
    if state.interface != MobileInterface::LiquidGlass {
        return;
    }
    use crate::widgets::NoctuneGlassPaneWidgetRefExt;
    let stage = ui.route_stage(cx, ids!(content_area));
    let transitioning = stage.is_transitioning();
    let player_motion_active = state.pull_height.is_some() || state.player_slide.is_some();
    // Keep `liquid_glass_deck_wrap`, `liquid_glass_deck`, `mini_player`, and `bottom_nav`
    // visible during `pull_height` / `player_slide` (with `inline_body_pass = true`) so
    // `mini_open_hit.row_pad` never stops receiving `FingerMove` / `FingerUp` mid-drag,
    // while `liquid_glass_deck` paints inline in `shell_view`'s body pass strictly BELOW
    // `player_shade` and the sliding `now_playing_overlay`.
    let hidden_by_overlay = state.auth_visible
        || state.is_ime_visible()
        || (state.now_playing_open && !player_motion_active);
    let deck_inline_body_pass = player_motion_active && !hidden_by_overlay;
    let deck_pane = ui.noctune_glass_pane(cx, ids!(liquid_glass_deck));
    if deck_inline_body_pass {
        deck_pane.set_inline_body_pass(cx, true);
    }
    let pop_to_deck_visible = stage.is_pop_transition()
        && liquid_glass_deck_visibility(state.route, has_current_track).2;
    if hidden_by_overlay || player_motion_active || !transitioning || pop_to_deck_visible {
        apply_liquid_glass_deck_visibility(
            ui,
            cx,
            state.route,
            has_current_track,
            hidden_by_overlay,
        );
    }
    if !deck_inline_body_pass {
        deck_pane.set_inline_body_pass(cx, false);
    }
    apply_liquid_glass_rails_visibility(ui, cx, state, transitioning);
}

pub(crate) fn apply_liquid_glass_deck_palette(
    ui: &WidgetRef,
    cx: &mut Cx,
    palette: &ThemePalette,
) {
    use crate::widgets::{GlassMaterialRole, NoctuneGlassPaneWidgetRefExt};
    let glass = palette.glass_palette();
    tint(cx, ui.widget(cx, ids!(shell_view)), palette.bg_outer);
    for scrim_id in [
        ids!(dock_bottom_scrim) as &[LiveId],
        ids!(queue_rail_scrim),
        ids!(dj_rail_scrim),
        ids!(eq_rail_scrim),
    ] {
        let mut scrim = ui.widget(cx, scrim_id);
        script_apply_eval!(cx, scrim, {
            draw_bg +: { bg_color: #(palette.bg_outer) }
        });
    }
    ui.noctune_glass_pane(cx, ids!(liquid_glass_deck))
        .apply_glass_palette(cx, &glass, GlassMaterialRole::Regular);
    tint(
        cx,
        ui.widget(cx, ids!(bottom_nav_divider)),
        glass.divider_hairline,
    );
    for id in NAV_ITEMS {
        let item = ui.widget(cx, id);
        tint_with_border(
            cx,
            item.widget(cx, ids!(selected.pill)),
            glass.active_pill_bg,
            glass.active_pill_border,
        );
        item.label(cx, ids!(selected.pill.caption))
            .set_text_color(cx, palette.text_primary);
        item.label(cx, ids!(idle.caption))
            .set_text_color(cx, glass.inactive_caption);
    }
    clear_liquid_glass_held_snapshots(ui, cx);
}

pub(crate) fn apply_palette_all(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    home::apply_palette(ui, cx, palette);
    search::apply_palette(ui, cx, palette);
    library::apply_palette(ui, cx, palette);
    studio::apply_palette(ui, cx, palette);
    stats::apply_palette(ui, cx, palette);
    tree::apply_palette(ui, cx, palette);
    jam::apply_palette(ui, cx, palette);
    settings::apply_palette(ui, cx, palette);
    profile::apply_palette(ui, cx, palette);
    equalizer::apply_palette(ui, cx, palette);
    queue::apply_palette(ui, cx, palette);
    dj::apply_palette(ui, cx, palette);
    player::apply_palette(ui, cx, palette);
    overlays::apply_palette(ui, cx, palette);
    if is_liquid_glass(ui, cx) {
        apply_liquid_glass_deck_palette(ui, cx, palette);
    } else if is_classic(ui, cx) {
        tint(cx, ui.widget(cx, ids!(shell_view)), palette.bg_outer);
        tint(cx, ui.widget(cx, ids!(classic_deck)), palette.bg_outer);
        for id in NAV_ITEMS {
            let item = ui.widget(cx, id);
            item.label(cx, ids!(selected.caption)).set_text_color(cx, palette.accent_primary);
            item.label(cx, ids!(idle.caption)).set_text_color(cx, palette.text_muted);
        }
    } else {
        apply_monolith_deck_palette(ui, cx, palette);
    }
}

pub(crate) fn page_id_for_route(route: NavRoute) -> LiveId {
    match route {
        NavRoute::Studio => live_id!(page_studio),
        NavRoute::Tree => live_id!(page_tree),
        NavRoute::Stats => live_id!(page_stats),
        NavRoute::Jam => live_id!(page_jam),
        NavRoute::Home => live_id!(page_home),
        NavRoute::Search => live_id!(page_search),
        NavRoute::Library => live_id!(page_library),
        NavRoute::Queue => live_id!(page_queue),
        NavRoute::DjMix => live_id!(page_dj),
        NavRoute::Settings => live_id!(page_settings),
        NavRoute::Profile => live_id!(page_profile),
        NavRoute::Equalizer => live_id!(page_eq),
    }
}

pub(crate) fn route_for_page_id(id: LiveId) -> Option<NavRoute> {
    if id == live_id!(page_studio) {
        Some(NavRoute::Studio)
    } else if id == live_id!(page_tree) {
        Some(NavRoute::Tree)
    } else if id == live_id!(page_stats) {
        Some(NavRoute::Stats)
    } else if id == live_id!(page_jam) {
        Some(NavRoute::Jam)
    } else if id == live_id!(page_home) {
        Some(NavRoute::Home)
    } else if id == live_id!(page_search) {
        Some(NavRoute::Search)
    } else if id == live_id!(page_library) {
        Some(NavRoute::Library)
    } else if id == live_id!(page_queue) {
        Some(NavRoute::Queue)
    } else if id == live_id!(page_dj) {
        Some(NavRoute::DjMix)
    } else if id == live_id!(page_settings) {
        Some(NavRoute::Settings)
    } else if id == live_id!(page_profile) {
        Some(NavRoute::Profile)
    } else if id == live_id!(page_eq) {
        Some(NavRoute::Equalizer)
    } else {
        None
    }
}

/// Returns `(can_swipe_back, live_preview_under_page)` for the current shell state.
/// `live_preview_under_page = Some(id)` reveals that real sibling page underneath with iOS parallax;
/// `None` means intra-page pop (slides the current page right cleanly, then reveals restored state).
pub(crate) fn route_back_preview(state: &MobileState) -> (bool, Option<LiveId>) {
    match state.route {
        NavRoute::Home | NavRoute::Jam | NavRoute::Settings => (false, None),
        NavRoute::Search => {
            if state.interface == MobileInterface::Classic {
                (true, Some(live_id!(page_home)))
            } else {
                (false, None)
            }
        }
        NavRoute::Studio | NavRoute::Tree => (true, Some(live_id!(page_home))),
        NavRoute::Stats => {
            let back = state.return_route.unwrap_or(NavRoute::Home);
            (true, Some(page_id_for_route(back)))
        }
        NavRoute::Profile => {
            let back = state.return_route.unwrap_or(NavRoute::Settings);
            (true, Some(page_id_for_route(back)))
        }
        NavRoute::Equalizer => {
            let origin = state
                .rail_origin
                .or(state.eq_origin)
                .unwrap_or(NavRoute::Settings);
            (true, Some(page_id_for_route(origin)))
        }
        NavRoute::Queue => {
            if state.queue_form_open || state.queue_show_played {
                (true, None)
            } else {
                let origin = state
                    .rail_origin
                    .or(state.queue_origin)
                    .unwrap_or(NavRoute::Home);
                (true, Some(page_id_for_route(origin)))
            }
        }
        NavRoute::DjMix => {
            if state.dj_entered_from_queue {
                (true, Some(live_id!(page_queue)))
            } else {
                let origin = state
                    .rail_origin
                    .or(state.queue_origin)
                    .or(state.eq_origin)
                    .unwrap_or(NavRoute::Queue);
                (true, Some(page_id_for_route(origin)))
            }
        }
        NavRoute::Library => {
            if state.moving_playlist.is_some() {
                (true, state.return_route.map(page_id_for_route))
            } else if state.opened_playlist.is_some() {
                if state.opened_artist.is_some() {
                    (true, None)
                } else if let Some(origin) = state.return_route {
                    (true, Some(page_id_for_route(origin)))
                } else {
                    (true, None)
                }
            } else if state.opened_artist.is_some() {
                if let Some(origin) = state.return_route {
                    (true, Some(page_id_for_route(origin)))
                } else {
                    (true, None)
                }
            } else if state.folder.is_some() {
                (true, None)
            } else if let Some(origin) = state.return_route {
                (true, Some(page_id_for_route(origin)))
            } else {
                (false, None)
            }
        }
    }
}

pub(crate) fn sync_route_stage_config(ui: &WidgetRef, cx: &mut Cx, state: &MobileState) {
    let stage = ui.route_stage(cx, ids!(content_area));
    let active_id = page_id_for_route(state.route);
    stage.set_active_page(active_id);
    let (can_back, preview_under) = route_back_preview(state);
    stage.set_back_config(can_back, preview_under);
    let blocked = state.choice_open
        || state.connect.sheet_open
        || state.pending_track.is_some()
        || state.auth_visible
        || state.now_playing_open
        || state.pull_height.is_some()
        || state.player_slide.is_some();
    stage.set_input_blocked(blocked);

    let np_stage = ui.route_stage(cx, ids!(np_stage_wrap));
    if let Some(mut inner) = np_stage.borrow_mut() {
        inner.edge_zone_dp = NP_STAGE_EDGE_ZONE_DP;
    }
    np_stage.set_active_page(if state.lyrics_open {
        live_id!(np_lyrics_stage)
    } else {
        live_id!(np_cover_stage)
    });
    let lyrics_can_back = state.now_playing_open && state.lyrics_open;
    np_stage.set_back_config(
        lyrics_can_back,
        lyrics_can_back.then_some(live_id!(np_cover_stage)),
    );
    let np_blocked = state.choice_open
        || state.connect.sheet_open
        || state.pending_track.is_some()
        || state.auth_visible
        || !state.now_playing_open
        || state.pull_height.is_some()
        || state.player_slide.is_some();
    np_stage.set_input_blocked(np_blocked);
}

pub(crate) fn apply_route_visibility(ui: &WidgetRef, cx: &mut Cx, state: &MobileState) {
    let route = state.route;
    let stage = ui.route_stage(cx, ids!(content_area));
    let (tr_top, tr_under) = stage.transition_pages();
    let keep_visible = |page_id: LiveId, target_route: NavRoute| {
        route == target_route || tr_top == Some(page_id) || tr_under == Some(page_id)
    };

    ui.view(cx, ids!(page_studio))
        .set_visible(cx, keep_visible(live_id!(page_studio), NavRoute::Studio));
    ui.view(cx, ids!(page_tree))
        .set_visible(cx, keep_visible(live_id!(page_tree), NavRoute::Tree));
    ui.view(cx, ids!(page_stats))
        .set_visible(cx, keep_visible(live_id!(page_stats), NavRoute::Stats));
    ui.view(cx, ids!(page_jam))
        .set_visible(cx, keep_visible(live_id!(page_jam), NavRoute::Jam));
    ui.view(cx, ids!(page_home))
        .set_visible(cx, keep_visible(live_id!(page_home), NavRoute::Home));
    ui.view(cx, ids!(page_search))
        .set_visible(cx, keep_visible(live_id!(page_search), NavRoute::Search));
    ui.view(cx, ids!(page_library))
        .set_visible(cx, keep_visible(live_id!(page_library), NavRoute::Library));
    ui.view(cx, ids!(page_queue))
        .set_visible(cx, keep_visible(live_id!(page_queue), NavRoute::Queue));
    ui.view(cx, ids!(page_dj))
        .set_visible(cx, keep_visible(live_id!(page_dj), NavRoute::DjMix));
    ui.view(cx, ids!(page_settings))
        .set_visible(cx, keep_visible(live_id!(page_settings), NavRoute::Settings));
    ui.view(cx, ids!(page_profile))
        .set_visible(cx, keep_visible(live_id!(page_profile), NavRoute::Profile));
    ui.view(cx, ids!(page_eq))
        .set_visible(cx, keep_visible(live_id!(page_eq), NavRoute::Equalizer));

    sync_route_stage_config(ui, cx, state);

    let selected = if matches!(route, NavRoute::Queue | NavRoute::DjMix | NavRoute::Equalizer) {
        state
            .rail_origin
            .or(state.queue_origin)
            .or(state.eq_origin)
            .unwrap_or(NavRoute::Home)
    } else {
        route
    };
    let home = matches!(
        selected,
        NavRoute::Home | NavRoute::Studio | NavRoute::Stats | NavRoute::Tree
    );
    let classic = state.interface == MobileInterface::Classic;
    set_tab_active(ui, cx, ids!(nav_home), home || (classic && selected == NavRoute::Search));
    set_tab_active(ui, cx, ids!(nav_search), selected == NavRoute::Search);
    set_tab_active(ui, cx, ids!(nav_library), selected == NavRoute::Library);
    set_tab_active(ui, cx, ids!(nav_jam), selected == NavRoute::Jam);
    set_tab_active(
        ui,
        cx,
        ids!(nav_settings),
        matches!(selected, NavRoute::Settings | NavRoute::Profile | NavRoute::Equalizer),
    );

    let transitioning = stage.is_transitioning();
    let has_track = runtime::get_core()
        .map(|c| c.state.read().current_track.is_some())
        .unwrap_or_else(|| render_snapshot().read().current_track_id.is_some());
    let ime_visible = state.is_ime_visible();
    let pop_to_deck_visible = stage.is_pop_transition()
        && match state.interface {
            MobileInterface::LiquidGlass => liquid_glass_deck_visibility(route, has_track).2,
            _ => deck_visibility(route, has_track).2,
        };
    if state.interface == MobileInterface::LiquidGlass {
        sync_liquid_glass_chrome(ui, cx, state, has_track);
    } else if !transitioning || pop_to_deck_visible {
        match state.interface {
            MobileInterface::Classic => {
                ui.view(cx, ids!(classic_deck)).set_visible(cx, !ime_visible);
                let show_mini =
                    !ime_visible && classic_show_mini(route, has_track, state.queue_show_played);
                ui.view(cx, ids!(mini_player)).set_visible(cx, show_mini);
            }
            MobileInterface::Monolith => {
                if ime_visible {
                    ui.view(cx, ids!(monolith_deck)).set_visible(cx, false);
                } else {
                    apply_monolith_deck_visibility(ui, cx, route, has_track);
                }
            }
            MobileInterface::LiquidGlass => {}
        }
    }
    apply_page_deck_insets(ui, cx, state, has_track);

    let home_showing = keep_visible(live_id!(page_home), NavRoute::Home);
    render_snapshot().write().wave_visible = !transitioning
        && !state.suspended
        && home_showing
        && !state.now_playing_open
        && !state.auth_visible;
}

pub(crate) fn apply_toast_placement(ui: &WidgetRef, cx: &mut Cx, now_playing_open: bool) {
    if let Some(mut layer) = ui.view(cx, ids!(toast_layer)).borrow_mut() {
        let target_y = if now_playing_open { 0.0 } else { 1.0 };
        if (layer.layout.align.y - target_y).abs() > 0.01 {
            layer.layout.align.y = target_y;
        }
    }
    let toast = ui.widget(cx, ids!(toast_bar));
    let mut walk = toast.walk(cx);
    if now_playing_open {
        if (walk.margin.top - 8.0).abs() > 0.5 || walk.margin.bottom.abs() > 0.5 {
            walk.margin.top = 8.0;
            walk.margin.bottom = 0.0;
            set_panel_walk(ui, cx, ids!(toast_bar), walk);
        }
    } else if walk.margin.top.abs() > 0.5 {
        walk.margin.top = 0.0;
        set_panel_walk(ui, cx, ids!(toast_bar), walk);
    }
}

pub(crate) fn sync_all(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    core: Option<&PlayerCore>,
) {
    apply_route_visibility(ui, cx, state);
    // Each route refreshes on entry. Updating hidden lists invalidates their layouts too.
    match state.route {
        NavRoute::Home => home::sync(ui, cx, state, core),
        NavRoute::Tree => {
            if let Some(core) = core {
                tree::sync(ui, cx, state, core);
            }
        }
        NavRoute::Search => search::sync(ui, cx, state, core),
        NavRoute::Library => library::sync(ui, cx, state, core),
        NavRoute::Studio => studio::sync(ui, cx, state, core),
        NavRoute::Stats => stats::sync(ui, cx, state, core),
        NavRoute::Jam => jam::sync(ui, cx, state, core),
        NavRoute::Settings => settings::sync(ui, cx, state, core),
        NavRoute::Profile => profile::sync(ui, cx, state, core),
        NavRoute::Equalizer => equalizer::sync(ui, cx, state, core),
        NavRoute::Queue => queue::sync(ui, cx, state, core),
        NavRoute::DjMix => dj::sync(ui, cx, state, core),
    }
    player::sync(ui, cx, state, core);
    if matches!(
        state.interface,
        MobileInterface::Classic | MobileInterface::LiquidGlass
    ) {
        let captions = match core {
            Some(c) => {
                let st = c.state.read();
                state.effective_nav_labels(Some(&st.settings))
            }
            None => state.effective_nav_labels(None),
        };
        for id in NAV_ITEMS {
            let tab = ui.widget(cx, id);
            tab.widget(cx, ids!(idle.caption)).set_visible(cx, captions);
            tab.widget(cx, ids!(selected.caption)).set_visible(cx, captions);
            tab.widget(cx, ids!(selected.pill.caption))
                .set_visible(cx, captions);
        }
    }
    overlays::sync(ui, cx, state, core);
    apply_toast_placement(ui, cx, state.now_playing_open);
}

pub(crate) fn handle_nav_actions(
    ui: &WidgetRef,
    cx: &mut Cx,
    actions: &Actions,
) -> Option<NavRoute> {
    for (id, route) in [
        (ids!(nav_home), NavRoute::Home),
        (ids!(nav_search), NavRoute::Search),
        (ids!(nav_library), NavRoute::Library),
        (ids!(nav_jam), NavRoute::Jam),
        (ids!(nav_settings), NavRoute::Settings),
    ] {
        if tapped(ui.widget(cx, id), actions, cx) {
            return Some(route);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monolith_deck_visibility_contract_across_all_routes() {
        for route in [
            NavRoute::Home,
            NavRoute::Search,
            NavRoute::Library,
            NavRoute::Jam,
            NavRoute::Settings,
            NavRoute::Tree,
        ] {
            assert_eq!(deck_visibility(route, false), (false, true, true, false));
            assert_eq!(deck_visibility(route, true), (true, true, true, true));
        }

        assert_eq!(
            deck_visibility(NavRoute::Stats, false),
            (false, true, true, false)
        );
        assert_eq!(
            deck_visibility(NavRoute::Stats, true),
            (false, true, true, false)
        );

        for route in [
            NavRoute::Studio,
            NavRoute::Queue,
            NavRoute::DjMix,
            NavRoute::Equalizer,
            NavRoute::Profile,
        ] {
            assert_eq!(deck_visibility(route, false), (false, false, false, false));
            assert_eq!(deck_visibility(route, true), (false, false, false, false));
            assert_eq!(monolith_deck_height(route, false), 0.0);
            assert_eq!(monolith_deck_height(route, true), 0.0);
        }
    }

    #[test]
    fn deck_heights_and_np_edge_zone_match_skin_and_platform_contract() {
        assert_eq!(monolith_deck_height(NavRoute::Home, false), 51.0);
        assert_eq!(monolith_deck_height(NavRoute::Home, true), 106.0);
        assert_eq!(monolith_deck_height(NavRoute::Stats, true), 51.0);
        assert_eq!(monolith_deck_height(NavRoute::Queue, true), 0.0);

        assert_eq!(classic_deck_height(NavRoute::Home, false, false), 56.0);
        assert_eq!(classic_deck_height(NavRoute::Home, true, false), 118.0);
        assert_eq!(classic_deck_height(NavRoute::Queue, true, false), 56.0);
        assert_eq!(classic_deck_height(NavRoute::Queue, true, true), 118.0);

        // LiquidGlass floating dock: 54 nav + 58 mini + 1 divider + 8 float + 12 breathing
        assert_eq!(liquid_glass_deck_height(NavRoute::Home, false), 74.0);
        assert_eq!(liquid_glass_deck_height(NavRoute::Home, true), 133.0);
        assert_eq!(liquid_glass_deck_height(NavRoute::Search, false), 74.0);
        assert_eq!(liquid_glass_deck_height(NavRoute::Search, true), 133.0);
        assert_eq!(liquid_glass_deck_height(NavRoute::Library, true), 133.0);
        assert_eq!(liquid_glass_deck_height(NavRoute::Jam, true), 133.0);
        assert_eq!(liquid_glass_deck_height(NavRoute::Settings, true), 133.0);
        assert_eq!(liquid_glass_deck_height(NavRoute::Tree, true), 133.0);
        assert_eq!(liquid_glass_deck_height(NavRoute::Stats, false), 74.0);
        assert_eq!(liquid_glass_deck_height(NavRoute::Stats, true), 133.0);
        for hidden in [
            NavRoute::Studio,
            NavRoute::Queue,
            NavRoute::DjMix,
            NavRoute::Equalizer,
            NavRoute::Profile,
        ] {
            assert_eq!(liquid_glass_deck_height(hidden, false), 0.0);
            assert_eq!(liquid_glass_deck_height(hidden, true), 0.0);
        }

        #[cfg(target_os = "ios")]
        assert_eq!(NP_STAGE_EDGE_ZONE_DP, 56.0);
        #[cfg(not(target_os = "ios"))]
        assert_eq!(NP_STAGE_EDGE_ZONE_DP, 28.0);
    }
}
