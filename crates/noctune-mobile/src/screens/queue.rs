//! Playback Queue screen (M4) with underlined tabs, now-playing row, DJ crossfade bridge, and PlayerRail.

#[path = "classic/queue.rs"]
pub(crate) mod classic;

use crate::gestures::Contact;
use crate::runtime;
use crate::screens::{
    apply_player_rail_palette, handle_player_rail_actions, set_player_rail_active,
    PlayerRailTarget,
};
use crate::state::{
    dj_style_name, render_snapshot, ChoiceEntry, ChoiceValue, EntryAction, MobileState, NavRoute,
    QueueChoice, UiAction, plural_ru,
};
use crate::theme::ThemePalette;
use crate::widgets::lists::visible_cover;
use crate::widgets::primitives::{set_seg_active, set_tab_visual, tint, PLAYER_RAIL_ITEMS};
use crate::widgets::touch_pad::{contact, tapped};
use makepad_widgets::*;
use noctune_core::{JamRole, PlayerCore, PlayerUiState};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.QueuePageContent = View{
        width: Fill height: Fill
        flow: Down spacing: 0

        ScreenBar{
            padding: Inset{left: 12 right: 12}
            btn_queue_back := HeaderIcon{
                IconBack{} press_pad.a11y_name: "Назад"
            }
            ScreenTitle{ text: "Очередь" }
            btn_queue_dj := TabItem{
                width: Fit height: 48
                padding: Inset{left: 6 right: 6}
                dj_btn_label := Label{
                    padding: 0
                    text: "Сведение"
                    draw_text.color: #xff6b2c
                    draw_text.text_style: theme.font_bold{font_size: 9.75}
                }
                press_pad := TouchPad{ width: Fill height: Fill radius: 8.0 a11y_name: "Настройки сведения" }
            }
            btn_queue_more := HeaderIcon{
                IconMoreDots{} press_pad.a11y_name: "Действия с очередью"
            }
        }

        View{
            width: Fill height: 48
            padding: Inset{left: 24 right: 24}
            flow: Right spacing: 4
            tab_queue_next := SegBtn{
                height: 48
                idle.padding: Inset{left: 2 right: 2}
                active.padding: Inset{left: 2 right: 2}
                idle.lbl.text: "Далее · 0"
                active.lbl.text: "Далее · 0"
                idle.lbl.draw_text.text_style: theme.font_regular{font_size: 8.75}
                active.lbl.draw_text.text_style: theme.font_bold{font_size: 8.75}
                press_pad.a11y_name: "Следующие треки"
            }
            tab_queue_played := SegBtn{
                height: 48
                idle.padding: Inset{left: 2 right: 2}
                active.padding: Inset{left: 2 right: 2}
                idle.lbl.text: "Уже прозвучали · 0"
                active.lbl.text: "Уже прозвучали · 0"
                idle.lbl.draw_text.text_style: theme.font_regular{font_size: 8.75}
                active.lbl.draw_text.text_style: theme.font_bold{font_size: 8.75}
                press_pad.a11y_name: "Уже прозвучавшие треки"
            }
        }

        queue_now := View{
            visible: false
            width: Fill height: Fit
            flow: Down spacing: 4
            padding: Inset{left: 24 right: 16 top: 10 bottom: 4}
            queue_now_state := ScreenKicker{ text: "СЕЙЧАС ИГРАЕТ" }
            queue_now_card := View{
                width: Fill height: 60
                flow: Right align: Align{y: 0.5} spacing: 4
                btn_queue_player := View{
                    width: Fill height: Fill flow: Overlay
                    View{
                        width: Fill height: Fill flow: Right spacing: 10 align: Align{y: 0.5}
                        queue_now_lead := RoundedView{
                            width: 2 height: 26
                            draw_bg.color: #xff6b2c
                            draw_bg.border_radius: 0.5
                        }
                        queue_now_cover_wrap := RoundedView{
                            width: 42 height: 42 flow: Overlay align: Center padding: 0
                            draw_bg.color: #x111114
                            draw_bg.border_radius: 2.0
                            draw_bg.border_size: 0.0
                            draw_bg.border_color: #x00000000
                            queue_now_placeholder := View{
                                visible: true width: Fit height: Fit
                                mod.widgets.Record{ width: 32 height: 32 }
                            }
                            queue_now_cover := Image{
                                visible: false width: Fill height: Fill
                                fit: ImageFit.CropToFill
                                draw_bg.border_radius: 2.0
                            }
                        }
                        View{
                            width: Fill height: Fit flow: Down spacing: 2
                            queue_now_title := Label{
                                width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                                text: "" draw_text.color: #xf3efe8
                                draw_text.text_style: theme.font_bold{font_size: 11.25}
                            }
                            queue_now_artist := Label{
                                width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                                text: "" draw_text.color: #x9c9891
                                draw_text.text_style: theme.font_regular{font_size: 9.5}
                            }
                        }
                    }
                    press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Открыть текущий трек в плеере" }
                }
                btn_queue_transport := HeaderIcon{
                    queue_play_icon := View{ visible: true width: Fit height: Fit IconPlayWhite{} }
                    queue_pause_icon := View{ visible: false width: Fit height: Fit IconPauseWhite{} }
                    press_pad.a11y_name: "Воспроизвести или поставить на паузу"
                }
            }
        }

        btn_queue_bridge := RoundedView{
            visible: true
            width: Fill height: 54
            margin: Inset{left: 24 right: 24 top: 4 bottom: 6}
            flow: Overlay
            cursor: MouseCursor.Hand
            draw_bg.color: #x111114
            draw_bg.border_radius: 6.0
            draw_bg.border_size: 0.0
            draw_bg.border_color: #x00000000
            View{
                width: Fill height: Fill
                padding: Inset{left: 14 right: 12}
                flow: Right spacing: 12 align: Align{y: 0.5}
                bridge_curve := mod.widgets.DjCurveCanvas{ width: 80 height: 30 }
                View{
                    width: Fill height: Fit flow: Down spacing: 2
                    queue_bridge_title := Label{
                        width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                        text: "АВТОСВЕДЕНИЕ · 8 С"
                        draw_text.color: #xf3efe8
                        draw_text.text_style: theme.font_code{font_size: 8.25}
                    }
                    queue_bridge_sub := Label{
                        width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                        text: "ОБМЕН БАСОМ · РОВНЫЙ ТЕМП"
                        draw_text.color: #x38d9a9
                        draw_text.text_style: theme.font_code{font_size: 8.25}
                    }
                }
                IconChevronRight{}
            }
            press_pad := TouchPad{ width: Fill height: Fill radius: 6.0 a11y_name: "Настройки автосведения" }
        }

        queue_form := RoundedView{
            visible: false
            width: Fill height: Fit
            margin: Inset{left: 24 right: 24 top: 4 bottom: 8}
            padding: Inset{left: 16 right: 16 top: 14 bottom: 14}
            draw_bg.color: #x111114
            draw_bg.border_radius: 7.0
            draw_bg.border_size: 0.0
            draw_bg.border_color: #x00000000
            flow: Down spacing: 10
            queue_form_kicker := ScreenKicker{ text: "СОХРАНИТЬ КАК ПЛЕЙЛИСТ" }
            queue_name := mod.widgets.TextField{
                input.empty_text: "Название плейлиста"
                input.return_key_type: Done
            }
            View{
                width: Fill height: Fit flow: Right spacing: 8
                Filler{}
                btn_cancel_queue := MatteBtn{
                    draw_bg.color: #x18181c
                    content.label.text: "Отмена"
                    press_pad.a11y_name: "Отменить сохранение"
                }
                btn_confirm_queue := IvoryBtn{
                    content.label.text: "Сохранить"
                    press_pad.a11y_name: "Сохранить очередь как плейлист"
                }
            }
        }

        View{
            width: Fill height: 48 flow: Right align: Align{y: 0.5}
            padding: Inset{left: 24 right: 16}
            queue_list_title := ScreenKicker{ width: Fill text: "СЛЕДУЮЩИЕ" }
            btn_queue_clear_all := View{
                visible: false
                width: Fit height: 48
                flow: Overlay align: Center
                cursor: MouseCursor.Hand
                padding: Inset{left: 8 right: 8}
                clear_lbl := Label{
                    padding: 0
                    text: "Убрать всё"
                    draw_text.color: #x9c9891
                    draw_text.text_style: theme.font_regular{font_size: 9.5}
                }
                press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Убрать следующие треки" }
            }
        }

        queue_body_stage := View{
            width: Fill height: Fill
            flow: Down spacing: 0

            queue_list := mod.widgets.QueueList{}

            queue_bottom_actions := View{
                width: Fill height: Fit flow: Down spacing: 0
                queue_actions_divider := SolidView{
                    width: Fill height: 1
                    margin: Inset{left: 24 right: 24}
                    draw_bg.color: #xffffff0f
                }
                View{
                    width: Fill height: Fit
                    padding: Inset{left: 24 right: 24 top: 10 bottom: 10}
                    flow: Right spacing: 8
                    btn_queue_add_rec := MatteBtn{
                        width: Fill height: 48
                        content.padding: Inset{left: 8 right: 8}
                        content.label.text: "+ Рекомендации"
                        content.label.draw_text.text_style: theme.font_bold{font_size: 9.75}
                        press_pad.a11y_name: "Добавить рекомендации в очередь"
                    }
                    btn_queue_save := MatteBtn{
                        width: Fill height: 48
                        content.padding: Inset{left: 8 right: 8}
                        content.label.text: "В плейлист"
                        content.label.draw_text.text_style: theme.font_bold{font_size: 9.75}
                        press_pad.a11y_name: "Сохранить очередь в плейлист"
                    }
                }
            }
        }
    }

    mod.widgets.QueuePage = View{
        visible: false
        width: Fill height: Fill
        flow: Down spacing: 0
        mod.widgets.QueuePageContent{}
        queue_rail := PlayerRail{}
    }
}

#[derive(Default)]
struct QueueUiCache {
    last_ime_visible: bool,
    last_dj_enabled: bool,
    last_dj_curve_key: Option<(bool, &'static str, u32, bool)>,
}

thread_local! {
    static QUEUE_UI_CACHE: std::cell::RefCell<QueueUiCache> =
        std::cell::RefCell::new(QueueUiCache::default());
}

pub(crate) fn close_queue_form(ui: &WidgetRef, cx: &mut Cx, state: &mut MobileState) {
    if state.queue_form_open {
        state.queue_form_open = false;
        ui.view(cx, ids!(queue_form)).set_visible(cx, false);
        ui.text_input(cx, ids!(queue_name.input)).set_text(cx, "");
        cx.set_key_focus(Area::Empty);
        cx.hide_text_ime();
        ui.redraw(cx);
    }
}

pub(crate) fn show_played_queue(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    show: bool,
) {
    close_queue_form(ui, cx, state);
    state.queue_show_played = show;
    render_snapshot().write().queue_show_played = show;
    let list = ui.portal_list(cx, ids!(queue_list.list));
    list.stop_scrolling();
    list.set_first_id_and_scroll(0, 0.0);
}

fn update_tab_labels(
    ui: &WidgetRef,
    cx: &mut Cx,
    upcoming_count: usize,
    played_count: usize,
    show_played: bool,
) {
    let next_text = format!("Далее · {upcoming_count}");
    let played_text = format!("Уже прозвучали · {played_count}");

    let next_tab = ui.widget(cx, ids!(tab_queue_next));
    next_tab.label(cx, ids!(idle.lbl)).set_text(cx, &next_text);
    next_tab.label(cx, ids!(active.lbl)).set_text(cx, &next_text);

    let played_tab = ui.widget(cx, ids!(tab_queue_played));
    played_tab
        .label(cx, ids!(idle.lbl))
        .set_text(cx, &played_text);
    played_tab
        .label(cx, ids!(active.lbl))
        .set_text(cx, &played_text);

    set_seg_active(ui, cx, ids!(tab_queue_next), !show_played);
    set_seg_active(ui, cx, ids!(tab_queue_played), show_played);
}

pub(crate) fn apply_queue_now_cover(
    ui: &WidgetRef,
    cx: &mut Cx,
    resolved_cover: Option<std::path::PathBuf>,
) {
    ui.view(cx, ids!(queue_now_placeholder))
        .set_visible(cx, resolved_cover.is_none());
    ui.widget(cx, ids!(queue_now_cover))
        .set_visible(cx, resolved_cover.is_some());
    if let Some(ref path) = resolved_cover {
        let _ = ui
            .image(cx, ids!(queue_now_cover))
            .load_image_file_in_background(cx, path);
    } else {
        ui.image(cx, ids!(queue_now_cover)).set_texture(cx, None);
    }
}

fn sync_state_locked(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    st: &PlayerUiState,
) -> Option<(Option<std::path::PathBuf>, Option<String>)> {
    let has_current = MobileState::current_in_queue(st);
    {
        let mut snap = render_snapshot().write();
        snap.queue_has_current = has_current;
        snap.queue_index = st.queue_index;
        snap.queue_show_played = state.queue_show_played;
    }

    if state.route != NavRoute::Queue {
        return None;
    }

    let upcoming_count =
        MobileState::visible_queue_range(st.queue.len(), st.queue_index, has_current, false).len();
    let played_count =
        MobileState::visible_queue_range(st.queue.len(), st.queue_index, has_current, true).len();
    let guest = st.jam.role == JamRole::Guest;
    let can_save_or_rec =
        st.account.is_some() || st.settings.effective_provider_mode().is_youtube_only();
    let has_actions = state.queue_show_played
        || (has_current && st.queue_index > 0)
        || (!guest
            && (can_save_or_rec
                || (has_current && st.queue_index + 1 < st.queue.len())));

    update_tab_labels(ui, cx, upcoming_count, played_count, state.queue_show_played);

    ui.view(cx, ids!(btn_queue_more)).set_visible(cx, has_actions);
    ui.view(cx, ids!(btn_queue_dj)).set_visible(cx, !guest);
    ui.view(cx, ids!(queue_now))
        .set_visible(cx, st.current_track.is_some() && !state.queue_show_played);
    ui.view(cx, ids!(btn_queue_bridge))
        .set_visible(cx, !guest && !state.queue_show_played);
    ui.view(cx, ids!(btn_queue_clear_all)).set_visible(
        cx,
        !guest && !state.queue_show_played && has_current && st.queue_index + 1 < st.queue.len(),
    );
    ui.view(cx, ids!(queue_bottom_actions))
        .set_visible(cx, !guest);
    let ime_visible = state.is_ime_visible();
    QUEUE_UI_CACHE.with(|c| {
        let mut cache = c.borrow_mut();
        cache.last_ime_visible = ime_visible;
        cache.last_dj_enabled = st.dj_enabled;
    });
    if state.interface == crate::state::MobileInterface::LiquidGlass {
        let spacer = if ime_visible {
            if guest { 0.0 } else { 76.0 }
        } else if guest {
            76.0
        } else {
            144.0
        };
        crate::widgets::lists::set_list_bottom_spacer(ui, cx, ids!(queue_list), spacer);
    }

    if !guest && !state.queue_show_played {
        let palette = render_snapshot().read().palette;
        let bridge_title = if st.dj_enabled {
            format!("АВТОСВЕДЕНИЕ · {:.0} С", st.dj_transition_secs)
        } else {
            format!("СВЕДЕНИЕ ВЫКЛ · {:.0} С", st.dj_transition_secs)
        };
        let style_name = dj_style_name(st.dj_style);
        let style_upper = style_name.to_uppercase();
        let bridge_sub = if st.dj_beatmatch {
            format!("{style_upper} · РОВНЫЙ ТЕМП")
        } else {
            style_upper
        };
        ui.label(cx, ids!(queue_bridge_title))
            .set_text(cx, &bridge_title);
        let sub_lbl = ui.label(cx, ids!(queue_bridge_sub));
        sub_lbl.set_text(cx, &bridge_sub);
        sub_lbl.set_text_color(
            cx,
            if st.dj_enabled {
                palette.mint
            } else {
                palette.text_secondary
            },
        );
        let curve_key = (
            st.dj_enabled,
            style_name,
            st.dj_transition_secs.to_bits(),
            st.dj_beatmatch,
        );
        let curve_changed = QUEUE_UI_CACHE.with(|c| {
            let mut cache = c.borrow_mut();
            if cache.last_dj_curve_key != Some(curve_key) {
                cache.last_dj_curve_key = Some(curve_key);
                true
            } else {
                false
            }
        });
        if curve_changed {
            ui.widget(cx, ids!(btn_queue_bridge.bridge_curve)).redraw(cx);
        }
    }

    let cover_lookup = if let Some(track) = &st.current_track {
        let playback_label = if st.is_buffering {
            "ЗАГРУЗКА"
        } else if st.is_playing {
            "СЕЙЧАС ИГРАЕТ"
        } else {
            "НА ПАУЗЕ"
        };
        let origin_tag = if st.current_playback_origin.is_youtube() {
            Some(st.current_playback_origin.badge())
        } else if track.is_youtube() {
            Some("YT")
        } else {
            st.current_track_uncensor_badge
                .as_deref()
                .filter(|b| !b.trim().is_empty())
                .map(crate::uncensor_ui::uncensor_short_badge)
        };
        let state_text = match origin_tag {
            Some(tag) => format!("{playback_label} · {tag}"),
            None => playback_label.to_owned(),
        };
        ui.label(cx, ids!(queue_now_state))
            .set_text(cx, &state_text);
        ui.label(cx, ids!(queue_now_title))
            .set_text(cx, &track.display_title());
        ui.label(cx, ids!(queue_now_artist))
            .set_text(cx, &track.artist_names());
        ui.view(cx, ids!(btn_queue_transport))
            .set_visible(cx, !guest);
        ui.view(cx, ids!(queue_play_icon))
            .set_visible(cx, !st.is_playing);
        ui.view(cx, ids!(queue_pause_icon))
            .set_visible(cx, st.is_playing);
        let url400 = track.cover_url(400);
        let resolved_cover = {
            let snap = render_snapshot().read();
            url400
                .as_deref()
                .and_then(|u| snap.cover_paths.get(u).cloned())
                .or_else(|| {
                    track
                        .cover_url(200)
                        .and_then(|u| snap.cover_paths.get(&u).cloned())
                })
                .or_else(|| st.current_cover_path.clone())
                .or_else(|| snap.current_cover_path.clone())
        };
        Some((resolved_cover, url400))
    } else {
        None
    };

    ui.label(cx, ids!(queue_list_title)).set_text(
        cx,
        if state.queue_show_played {
            "УЖЕ ПРОЗВУЧАЛИ"
        } else {
            "СЛЕДУЮЩИЕ"
        },
    );
    set_player_rail_active(ui, cx, ids!(queue_rail), PlayerRailTarget::Queue);
    let rail = ui.widget(cx, ids!(queue_rail));
    for (item_id, target) in PLAYER_RAIL_ITEMS {
        set_tab_visual(&rail, cx, item_id, target == PlayerRailTarget::Queue);
    }
    sync_liquid_glass_bottom_actions_margin(ui, cx, state);
    cover_lookup
}

fn sync_liquid_glass_bottom_actions_margin(ui: &WidgetRef, cx: &mut Cx, state: &MobileState) {
    let ime_visible = state.is_ime_visible();
    QUEUE_UI_CACHE.with(|c| c.borrow_mut().last_ime_visible = ime_visible);
    let target = if state.interface == crate::state::MobileInterface::LiquidGlass {
        if ime_visible { 0.0 } else { 68.0 }
    } else {
        0.0
    };
    if let Some(mut actions) = ui.view(cx, ids!(queue_bottom_actions)).borrow_mut()
        && (actions.walk.margin.bottom - target).abs() > 0.5
    {
        actions.walk.margin.bottom = target;
        actions.redraw(cx);
    }
}

#[allow(dead_code)]
pub(crate) fn sync_state(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    st: &PlayerUiState,
) {
    if state.interface == crate::state::MobileInterface::Classic {
        classic::sync_state(ui, cx, state, st);
        return;
    }
    if let Some((resolved, url400)) = sync_state_locked(ui, cx, state, st) {
        let resolved = resolved.or_else(|| url400.as_deref().and_then(visible_cover));
        apply_queue_now_cover(ui, cx, resolved);
    }
}

pub(crate) fn sync(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    core: Option<&PlayerCore>,
) {
    if state.interface == crate::state::MobileInterface::Classic {
        classic::sync(ui, cx, state, core);
        return;
    }
    if let Some(core) = core {
        let cover_lookup = {
            let st = core.state.read();
            sync_state_locked(ui, cx, state, &st)
        };
        if let Some((resolved, url400)) = cover_lookup {
            let resolved = resolved.or_else(|| url400.as_deref().and_then(visible_cover));
            apply_queue_now_cover(ui, cx, resolved);
        }
    } else if state.route == NavRoute::Queue {
        let (upcoming_count, played_count, show_played) = {
            let snap = render_snapshot().read();
            let up = MobileState::visible_queue_range(
                snap.queue_entries.len(),
                snap.queue_index,
                snap.queue_has_current,
                false,
            )
            .len();
            let pl = MobileState::visible_queue_range(
                snap.queue_entries.len(),
                snap.queue_index,
                snap.queue_has_current,
                true,
            )
            .len();
            (up, pl, snap.queue_show_played)
        };
        update_tab_labels(ui, cx, upcoming_count, played_count, show_played);
        ui.label(cx, ids!(queue_list_title)).set_text(
            cx,
            if show_played {
                "УЖЕ ПРОЗВУЧАЛИ"
            } else {
                "СЛЕДУЮЩИЕ"
            },
        );
        set_player_rail_active(ui, cx, ids!(queue_rail), PlayerRailTarget::Queue);
        let rail = ui.widget(cx, ids!(queue_rail));
        for (item_id, target) in PLAYER_RAIL_ITEMS {
            set_tab_visual(&rail, cx, item_id, target == PlayerRailTarget::Queue);
        }
        sync_liquid_glass_bottom_actions_margin(ui, cx, state);
    }
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    if crate::screens::is_classic(ui, cx) {
        classic::apply_palette(ui, cx, palette);
        return;
    }
    ui.label(cx, ids!(btn_queue_dj.dj_btn_label))
        .set_text_color(cx, palette.accent_primary);

    for id in [ids!(tab_queue_next), ids!(tab_queue_played)] {
        crate::widgets::primitives::apply_seg_palette(cx, ui.widget(cx, id), palette);
    }

    ui.label(cx, ids!(queue_now_state))
        .set_text_color(cx, palette.text_muted);
    tint(cx, ui.widget(cx, ids!(queue_now_lead)), palette.accent_primary);
    tint(cx, ui.widget(cx, ids!(queue_now_cover_wrap)), palette.bg_card);
    ui.label(cx, ids!(queue_now_title))
        .set_text_color(cx, palette.ivory);
    ui.label(cx, ids!(queue_now_artist))
        .set_text_color(cx, palette.text_secondary);

    crate::widgets::primitives::tint_card_surface(
        cx,
        ui.widget(cx, ids!(btn_queue_bridge)),
        palette,
        palette.bg_card,
        Vec4f::default(),
        0.0,
        12.0,
    );
    ui.label(cx, ids!(queue_bridge_title))
        .set_text_color(cx, palette.ivory);
    let dj_enabled = runtime::get_core()
        .map(|core| core.state.read().dj_enabled)
        .unwrap_or_else(|| QUEUE_UI_CACHE.with(|c| c.borrow().last_dj_enabled));
    ui.label(cx, ids!(queue_bridge_sub)).set_text_color(
        cx,
        if dj_enabled {
            palette.mint
        } else {
            palette.text_secondary
        },
    );
    ui.widget(cx, ids!(btn_queue_bridge.bridge_curve)).redraw(cx);

    crate::widgets::primitives::tint_card_surface(
        cx,
        ui.widget(cx, ids!(queue_form)),
        palette,
        palette.bg_card,
        Vec4f::default(),
        0.0,
        12.0,
    );
    ui.label(cx, ids!(queue_form_kicker))
        .set_text_color(cx, palette.text_muted);
    tint(
        cx,
        ui.widget(cx, ids!(queue_name.underline)),
        palette.hairline_hi,
    );
    let mut input = ui.widget(cx, ids!(queue_name.input));
    script_apply_eval!(cx, input, {
        draw_text +: { color: #(palette.ivory), color_empty: #(palette.text_muted) }
        draw_cursor +: { color: #(palette.accent_primary) }
    });

    tint(cx, ui.widget(cx, ids!(btn_cancel_queue)), palette.bg_hover);
    ui.label(cx, ids!(btn_cancel_queue.label))
        .set_text_color(cx, palette.ivory);

    tint(cx, ui.widget(cx, ids!(btn_confirm_queue)), palette.cta_bg);
    ui.label(cx, ids!(btn_confirm_queue.label))
        .set_text_color(cx, palette.cta_fg);

    ui.label(cx, ids!(queue_list_title))
        .set_text_color(cx, palette.text_muted);
    ui.label(cx, ids!(btn_queue_clear_all.clear_lbl))
        .set_text_color(cx, palette.text_secondary);

    // In LiquidGlass, let `queue_list` span 100% height behind both `queue_bottom_actions` and
    // floating live-glass `queue_rail` so tracks visibly refract & blur behind the rail while the
    // two CTA buttons stay cleanly pinned above the 74dp rail zone.
    let mut was_liquid_glass = false;
    if let Some(mut stage) = ui.view(cx, ids!(queue_body_stage)).borrow_mut() {
        was_liquid_glass = matches!(stage.layout.flow, Flow::Overlay);
        if palette.is_liquid_glass {
            stage.layout.flow = Flow::Overlay;
            stage.layout.align = Align { x: 0.0, y: 1.0 };
        } else {
            stage.layout.flow = Flow::Down;
            stage.layout.align = Align { x: 0.0, y: 0.0 };
        }
    }
    if let Some(mut actions) = ui.view(cx, ids!(queue_bottom_actions)).borrow_mut() {
        if palette.is_liquid_glass {
            if !was_liquid_glass {
                let ime_visible = QUEUE_UI_CACHE.with(|c| c.borrow().last_ime_visible);
                actions.walk.margin.bottom = if ime_visible { 0.0 } else { 68.0 };
            }
        } else {
            actions.walk.margin.bottom = 0.0;
        }
    }
    ui.view(cx, ids!(queue_actions_divider))
        .set_visible(cx, !palette.is_liquid_glass);
    tint(
        cx,
        ui.widget(cx, ids!(queue_actions_divider)),
        palette.hairline,
    );
    for btn_id in [ids!(btn_queue_add_rec) as &[LiveId], ids!(btn_queue_save)] {
        if palette.is_liquid_glass {
            let mut btn = ui.widget(cx, btn_id);
            let mut bg = palette.bg_card;
            bg.w = 0.94;
            let border = crate::theme::srgba(0xffffff, 0.14);
            script_apply_eval!(cx, btn, {
                draw_bg +: {
                    color: #(bg)
                    border_size: 1.0
                    border_color: #(border)
                    border_radius: 10.0
                }
            });
        } else {
            tint(cx, ui.widget(cx, btn_id), palette.bg_card);
        }
    }
    ui.label(cx, ids!(btn_queue_add_rec.label))
        .set_text_color(cx, palette.ivory);
    ui.label(cx, ids!(btn_queue_save.label))
        .set_text_color(cx, palette.ivory);

    apply_player_rail_palette(ui, cx, ids!(queue_rail), palette);
}

fn open_queue_menu(st: &PlayerUiState, show_played: bool) -> UiAction {
    let mut options = Vec::new();
    let has_current = MobileState::current_in_queue(st);
    let can_save_or_rec =
        st.account.is_some() || st.settings.effective_provider_mode().is_youtube_only();
    if st.jam.role != JamRole::Guest {
        if can_save_or_rec && !st.queue.is_empty() {
            options.push(ChoiceEntry::new(
                ChoiceValue::Queue(QueueChoice::Save),
                "Сохранить как плейлист",
                false,
            ));
        }
        if can_save_or_rec {
            options.push(ChoiceEntry::new(
                ChoiceValue::Queue(QueueChoice::AddRecommendations),
                "Добавить рекомендации",
                false,
            ));
        }
    }
    if show_played || (has_current && st.queue_index > 0) {
        options.push(ChoiceEntry::new(
            ChoiceValue::Queue(QueueChoice::ShowPlayed(!show_played)),
            if show_played {
                "Показать следующие треки"
            } else {
                "Показать уже сыгранные"
            },
            false,
        ));
    }
    if st.jam.role != JamRole::Guest && has_current && st.queue_index + 1 < st.queue.len() {
        options.push(ChoiceEntry::new(
            ChoiceValue::Queue(QueueChoice::ReviewClear),
            "Убрать следующие треки…",
            false,
        ));
    }
    if options.is_empty() {
        UiAction::ShowToast("Нет доступных действий для этой очереди".into())
    } else {
        UiAction::OpenChoices {
            title: "Действия с очередью".into(),
            hint: String::new(),
            options,
        }
    }
}

pub(crate) fn apply_queue_choice(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    choice: QueueChoice,
) -> Vec<UiAction> {
    let Some(core) = runtime::get_core() else {
        return Vec::new();
    };
    if let QueueChoice::ShowPlayed(show) = choice {
        show_played_queue(ui, cx, state, show);
        return vec![UiAction::SyncUi];
    }
    if core.state.read().jam.role == JamRole::Guest {
        return vec![UiAction::ShowToast("Очередью управляет ведущий Jam".into())];
    }
    match choice {
        QueueChoice::Save => {
            state.queue_form_open = true;
            ui.view(cx, ids!(queue_form)).set_visible(cx, true);
            ui.redraw(cx);
            Vec::new()
        }
        QueueChoice::AddRecommendations => {
            let core = core.clone();
            runtime::spawn(async move {
                core.inject_smart_shuffle_tracks(None).await;
            });
            vec![UiAction::ShowToast("Добавляем рекомендации…".into())]
        }
        QueueChoice::ReviewClear => {
            let (revision, index, wave, count) = {
                let st = core.state.read();
                (
                    st.queue_revision,
                    st.queue_index,
                    st.wave_active || st.wave_generative_active,
                    if MobileState::current_in_queue(&st) {
                        st.queue.len() - st.queue_index - 1
                    } else {
                        0
                    },
                )
            };
            if count == 0 {
                return Vec::new();
            }
            let hint = if wave {
                "Текущий трек останется. Волна остановится после него."
            } else {
                "Текущий трек и уже сыгранные останутся."
            };
            vec![UiAction::OpenChoices {
                title: "Убрать следующие треки?".into(),
                hint: hint.into(),
                options: vec![ChoiceEntry::new(
                    ChoiceValue::Queue(QueueChoice::Clear { revision, index }),
                    format!("Убрать ({})", plural_ru(count, "трек", "трека", "треков")),
                    false,
                )],
            }]
        }
        QueueChoice::Clear { revision, index } => {
            if core.clear_upcoming_queue_at(revision, index).is_some() {
                vec![
                    UiAction::RebuildLists,
                    UiAction::SyncUi,
                    UiAction::ShowToast("Следующие треки убраны".into()),
                ]
            } else {
                vec![UiAction::ShowToast(
                    "Очередь уже изменилась. Откройте меню снова.".into(),
                )]
            }
        }
        QueueChoice::ShowPlayed(_) => Vec::new(),
    }
}

pub(crate) fn handle_actions(
    ui: &WidgetRef,
    cx: &mut Cx,
    actions: &Actions,
    state: &mut MobileState,
) -> Vec<UiAction> {
    if state.interface == crate::state::MobileInterface::Classic {
        return classic::handle_actions(ui, cx, actions, state);
    }
    if state.route != NavRoute::Queue {
        return Vec::new();
    }
    macro_rules! tap {
        ($id:ident) => {
            tapped(ui.widget(cx, ids!($id)), actions, cx)
        };
    }

    if tap!(btn_queue_back) {
        return vec![UiAction::GoBack];
    }
    if let Some(target) = handle_player_rail_actions(ui, cx, ids!(queue_rail), actions) {
        return vec![UiAction::SwitchPlayerRail(target)];
    }

    if tap!(tab_queue_next) {
        show_played_queue(ui, cx, state, false);
        return vec![UiAction::SyncUi];
    }
    if tap!(tab_queue_played) {
        show_played_queue(ui, cx, state, true);
        return vec![UiAction::SyncUi];
    }

    let Some(core) = runtime::get_core() else {
        return Vec::new();
    };

    if tap!(btn_queue_transport) && core.state.read().jam.role != JamRole::Guest {
        return vec![UiAction::TogglePlayPause];
    }
    if tap!(btn_queue_player) {
        return vec![UiAction::SlidePlayer(true), UiAction::SyncUi];
    }
    if tap!(btn_queue_more) {
        let st = core.state.read();
        return vec![open_queue_menu(&st, state.queue_show_played)];
    }
    if (tap!(btn_queue_dj) || tap!(btn_queue_bridge)) && core.state.read().jam.role != JamRole::Guest
    {
        return vec![UiAction::Navigate(NavRoute::DjMix)];
    }
    if tap!(btn_queue_clear_all) && core.state.read().jam.role != JamRole::Guest {
        return apply_queue_choice(ui, cx, state, QueueChoice::ReviewClear);
    }
    if tap!(btn_queue_add_rec) && core.state.read().jam.role != JamRole::Guest {
        let can_rec = {
            let st = core.state.read();
            st.account.is_some() || st.settings.effective_provider_mode().is_youtube_only()
        };
        if !can_rec {
            return vec![UiAction::ShowToast("Войдите в аккаунт для рекомендаций".into())];
        }
        return apply_queue_choice(ui, cx, state, QueueChoice::AddRecommendations);
    }
    if tap!(btn_queue_save) && core.state.read().jam.role != JamRole::Guest {
        let st = core.state.read();
        if st.account.is_none() && !st.settings.effective_provider_mode().is_youtube_only() {
            return vec![UiAction::ShowToast(
                "Войдите в аккаунт, чтобы сохранить плейлист".into(),
            )];
        }
        if st.queue.is_empty() {
            return vec![UiAction::ShowToast("Очередь пуста".into())];
        }
        drop(st);
        return apply_queue_choice(ui, cx, state, QueueChoice::Save);
    }
    if state.queue_form_open && tap!(btn_cancel_queue) {
        close_queue_form(ui, cx, state);
        return Vec::new();
    }
    if state.queue_form_open
        && (tap!(btn_confirm_queue)
            || ui
                .text_input(cx, ids!(queue_name.input))
                .returned(actions)
                .is_some())
    {
        let input = ui.text_input(cx, ids!(queue_name.input));
        let name = input.text().trim().to_owned();
        if name.is_empty() {
            return vec![UiAction::ShowToast("Введите название плейлиста".into())];
        }
        if core.state.read().jam.role != JamRole::Guest {
            input.set_text(cx, "");
            close_queue_form(ui, cx, state);
            let core = core.clone();
            runtime::spawn(async move {
                core.save_queue_to_playlist(name).await;
            });
            return vec![UiAction::ShowToast("Сохраняем очередь…".into())];
        }
        close_queue_form(ui, cx, state);
        return vec![UiAction::ShowToast("Очередью управляет ведущий Jam".into())];
    }

    // QueueList row interactions
    let (entries, visible) = {
        let snap = render_snapshot().read();
        let range = MobileState::visible_queue_range(
            snap.queue_entries.len(),
            snap.queue_index,
            snap.queue_has_current,
            snap.queue_show_played,
        );
        (snap.queue_entries.clone(), range)
    };
    let slice = entries.get(visible).unwrap_or_default();
    let list = ui.widget(cx, ids!(queue_list)).portal_list(cx, ids!(list));
    for (item_id, item) in list.items_with_actions(actions) {
        let Some(entry) = slice.get(item_id) else {
            continue;
        };
        let swipe = contact(item.widget(cx, ids!(row_pad)), actions);
        let trailing = entry.can_like
            || entry.yt_versions_track.is_some()
            || matches!(entry.action, EntryAction::JumpQueue { .. });
        let more = trailing
            && (matches!(swipe, Contact::Left | Contact::Right | Contact::LongPress)
                || tapped(item.widget(cx, ids!(more_hit)), actions, cx));
        let like_tap = entry.can_like && tapped(item.widget(cx, ids!(like_hit)), actions, cx);
        if more || like_tap {
            let EntryAction::JumpQueue { index, revision } = entry.action else {
                continue;
            };
            let st = core.state.read();
            if st.queue_revision != revision {
                return vec![UiAction::RebuildLists];
            }
            let Some(track) = st.queue.get(index).cloned() else {
                continue;
            };
            if more {
                return vec![UiAction::OpenTrackActions {
                    track,
                    slot: Some((index, revision)),
                }];
            }
            return vec![UiAction::ToggleLike(track)];
        } else if swipe == Contact::Tap {
            return vec![UiAction::ExecuteEntry(entry.action.clone())];
        }
    }

    Vec::new()
}
