//! Mobile screen modules, unified `AppShellRoot` composition, palette propagation, and route switching.

pub mod dj;
pub mod equalizer;
pub mod home;
pub mod jam;
pub mod library;
pub mod overlays;
pub mod player;
#[cfg(all(test, target_os = "linux"))]
pub mod preview;
pub mod queue;
pub mod search;
pub mod settings;
pub mod stats;
pub mod studio;

use crate::state::{render_snapshot, MobileState, NavRoute};
use crate::theme::ThemePalette;
use crate::widgets::primitives::{set_tab_visual, tint, tint_with_border};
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

mod dsl {
    use makepad_widgets::*;

    script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.AppShellRoot = View{
        width: Fill height: Fill
        flow: Overlay

        // Main shell (safe-inset padded)
        shell_view := SolidView{
            width: Fill height: Fill
            flow: Down spacing: 0
            draw_bg.color: #x000000
            padding: Inset{
                top: mod.widgets.SAFE_INSET_PAD_TOP
                right: mod.widgets.SAFE_INSET_PAD_RIGHT
                bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM
                left: mod.widgets.SAFE_INSET_PAD_LEFT
            }

            light_strip := View{
                new_batch: true
                visible: false
                width: Fill height: 44
                clip_x: true clip_y: true
                WinterLayer{bulbs: true}
            }

            content_area := View{
                new_batch: true
                width: Fill height: Fill
                flow: Overlay

                page_studio := mod.widgets.StudioPage{}
                page_stats := mod.widgets.StatsPage{}
                page_jam := mod.widgets.JamPage{}
                page_home := mod.widgets.HomePage{ visible: true }
                page_search := mod.widgets.SearchPage{}
                page_library := mod.widgets.LibraryPage{}
                page_queue := mod.widgets.QueuePage{}
                page_dj := mod.widgets.DjPage{}
                page_settings := mod.widgets.SettingsPage{}
                page_eq := mod.widgets.EqualizerPage{}
            }

            mini_player := mod.widgets.MiniPlayerView{}

            bottom_nav_divider := SolidView{ width: Fill height: 1 draw_bg.color: #x18181a }

            bottom_nav := SolidView{
                new_batch: true
                width: Fill height: 70
                padding: Inset{left: 4 right: 4 top: 2 bottom: 2}
                flow: Right align: Align{y: 0.5}
                draw_bg.color: #x121212

                nav_home := TabItem{
                    idle := NavState{
                        visible: false
                        marker := NavMarker{ IconHomeOff{} }
                        caption := NavCaption{ text: "Главная" }
                    }
                    selected := NavState{
                        visible: true
                        marker := NavMarker{ draw_bg.color: #x514128 IconHomeOn{} }
                        caption := NavCaption{ text: "Главная" draw_text.color: #xffedc2 }
                    }
                    press_pad := TouchPad{ a11y_name: "Главная" }
                }
                nav_search := TabItem{
                    idle := NavState{
                        visible: true
                        marker := NavMarker{ IconSearchOff{} }
                        caption := NavCaption{ text: "Поиск" }
                    }
                    selected := NavState{
                        visible: false
                        marker := NavMarker{ draw_bg.color: #x514128 IconSearchOn{} }
                        caption := NavCaption{ text: "Поиск" draw_text.color: #xffedc2 }
                    }
                    press_pad := TouchPad{ a11y_name: "Поиск" }
                }
                nav_library := TabItem{
                    idle := NavState{
                        visible: true
                        marker := NavMarker{ IconLibraryOff{} }
                        caption := NavCaption{ text: "Медиа" }
                    }
                    selected := NavState{
                        visible: false
                        marker := NavMarker{ draw_bg.color: #x514128 IconLibraryOn{} }
                        caption := NavCaption{ text: "Медиа" draw_text.color: #xffedc2 }
                    }
                    press_pad := TouchPad{ a11y_name: "Медиатека" }
                }
                nav_jam := TabItem{
                    idle := NavState{
                        visible: true
                        marker := NavMarker{ IconJamOff{} }
                        caption := NavCaption{ text: "Jam" }
                    }
                    selected := NavState{
                        visible: false
                        marker := NavMarker{ draw_bg.color: #x514128 IconJamOn{} }
                        caption := NavCaption{ text: "Jam" draw_text.color: #xffedc2 }
                    }
                    press_pad := TouchPad{ a11y_name: "Jam" }
                }
                nav_settings := TabItem{
                    idle := NavState{
                        visible: true
                        marker := NavMarker{ IconSlidersOff{} }
                        caption := NavCaption{ text: "Опции" }
                    }
                    selected := NavState{
                        visible: false
                        marker := NavMarker{ draw_bg.color: #x514128 IconSlidersOn{} }
                        caption := NavCaption{ text: "Опции" draw_text.color: #xffedc2 }
                    }
                    press_pad := TouchPad{ a11y_name: "Настройки" }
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
                bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 68.0
            }
            WinterLayer{bulbs: false}
        }

        player_shade := SolidView{
            visible: false width: Fill height: Fill
            draw_bg.color: #x00000000
            TouchPad{}
        }
        now_playing_overlay := mod.widgets.NowPlayingOverlay{}
        track_actions := mod.widgets.TrackActionsSheet{}
        toast_layer := mod.widgets.ToastBar{}
        auth_overlay := mod.widgets.AuthOverlay{}
        choice_sheet := mod.widgets.ChoiceSheet{}
    }
    }
}

pub(crate) fn script_mod(vm: &mut ScriptVm) {
    crate::widgets::script_mod(vm);
    home::script_mod(vm);
    search::script_mod(vm);
    library::script_mod(vm);
    studio::script_mod(vm);
    stats::script_mod(vm);
    jam::script_mod(vm);
    settings::script_mod(vm);
    equalizer::script_mod(vm);
    queue::script_mod(vm);
    dj::script_mod(vm);
    player::script_mod(vm);
    overlays::script_mod(vm);
    dsl::script_mod(vm);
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

pub(crate) fn apply_palette_all(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    tint(cx, ui.widget(cx, ids!(shell_view)), palette.bg_outer);
    tint(cx, ui.widget(cx, ids!(bottom_nav)), palette.bg_island);
    tint(
        cx,
        ui.widget(cx, ids!(bottom_nav_divider)),
        palette.border_subtle,
    );
    for id in NAV_ITEMS {
        let item = ui.widget(cx, id);
        tint(
            cx,
            item.widget(cx, ids!(selected.marker)),
            palette.accent_surface,
        );
        item.label(cx, ids!(selected.caption))
            .set_text_color(cx, palette.text_primary);
        item.label(cx, ids!(idle.caption))
            .set_text_color(cx, palette.text_muted);
    }

    home::apply_palette(ui, cx, palette);
    search::apply_palette(ui, cx, palette);
    library::apply_palette(ui, cx, palette);
    studio::apply_palette(ui, cx, palette);
    stats::apply_palette(ui, cx, palette);
    jam::apply_palette(ui, cx, palette);
    settings::apply_palette(ui, cx, palette);
    equalizer::apply_palette(ui, cx, palette);
    queue::apply_palette(ui, cx, palette);
    dj::apply_palette(ui, cx, palette);
    player::apply_palette(ui, cx, palette);
    overlays::apply_palette(ui, cx, palette);
}

pub(crate) fn apply_route_visibility(ui: &WidgetRef, cx: &mut Cx, state: &MobileState) {
    let route = state.route;
    ui.view(cx, ids!(page_studio))
        .set_visible(cx, route == NavRoute::Studio);
    ui.view(cx, ids!(page_stats))
        .set_visible(cx, route == NavRoute::Stats);
    ui.view(cx, ids!(page_jam))
        .set_visible(cx, route == NavRoute::Jam);
    ui.view(cx, ids!(page_home))
        .set_visible(cx, route == NavRoute::Home);
    ui.view(cx, ids!(page_search))
        .set_visible(cx, route == NavRoute::Search);
    ui.view(cx, ids!(page_library))
        .set_visible(cx, route == NavRoute::Library);
    ui.view(cx, ids!(page_queue))
        .set_visible(cx, route == NavRoute::Queue);
    ui.view(cx, ids!(page_dj))
        .set_visible(cx, route == NavRoute::DjMix);
    ui.view(cx, ids!(page_settings))
        .set_visible(cx, route == NavRoute::Settings);
    ui.view(cx, ids!(page_eq))
        .set_visible(cx, route == NavRoute::Equalizer);

    let selected = if matches!(route, NavRoute::Queue | NavRoute::DjMix) {
        state.queue_origin.unwrap_or(NavRoute::Home)
    } else {
        route
    };
    let home = matches!(selected, NavRoute::Home | NavRoute::Studio | NavRoute::Stats);
    set_tab_visual(ui, cx, ids!(nav_home), home);
    set_tab_visual(ui, cx, ids!(nav_search), selected == NavRoute::Search);
    set_tab_visual(ui, cx, ids!(nav_library), selected == NavRoute::Library);
    set_tab_visual(ui, cx, ids!(nav_jam), selected == NavRoute::Jam);
    set_tab_visual(
        ui,
        cx,
        ids!(nav_settings),
        matches!(selected, NavRoute::Settings | NavRoute::Equalizer),
    );

    render_snapshot().write().wave_visible =
        !state.suspended && route == NavRoute::Home && !state.now_playing_open && !state.auth_visible;
}

pub(crate) fn sync_all(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    core: Option<&PlayerCore>,
) {
    apply_route_visibility(ui, cx, state);
    home::sync(ui, cx, state, core);
    search::sync(ui, cx, state, core);
    library::sync(ui, cx, state, core);
    studio::sync(ui, cx, state, core);
    stats::sync(ui, cx, state, core);
    jam::sync(ui, cx, state, core);
    settings::sync(ui, cx, state, core);
    equalizer::sync(ui, cx, state, core);
    queue::sync(ui, cx, state, core);
    dj::sync(ui, cx, state, core);
    player::sync(ui, cx, state, core);
    overlays::sync(ui, cx, state, core);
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
