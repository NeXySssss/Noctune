//! Overlays: ChoiceSheet (with SheetMotion & faded choice_scrim), TrackActionsSheet,
//! bottom-aligned non-overlapping ToastBar, and dismissible AuthOverlay.

use crate::gestures::Contact;
use crate::motion::{sheet_target_height, SheetMotion};
use crate::runtime;
use crate::state::{render_snapshot, ChoiceEntry, MobileState, UiAction};
use crate::theme::ThemePalette;
use crate::widgets::primitives::{tint, tint_with_border};
use crate::widgets::touch_pad::{contact, tapped};
use makepad_widgets::*;
use noctune_api::Track;
use noctune_core::{JamRole, PlayerCore};
use std::sync::Arc;

#[derive(Default)]
pub(crate) struct SheetDriver {
    pub frame: Option<NextFrame>,
}

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.TrackActionsSheet = SolidView{
        visible: false
        width: Fill height: Fill
        flow: Down
        draw_bg.color: #x00000099

        actions_scrim := View{
            flow: Overlay
            width: Fill height: Fill show_bg: true
            draw_bg.color: #x00000000
            press_pad := mod.widgets.TouchPad{ a11y_name: "Закрыть меню действий" }
        }

        track_actions_panel := RoundedView{
            width: Fill height: Fit
            flow: Down spacing: 6
            draw_bg.border_radius: 12.0
            draw_bg.border_size: 1.0
            draw_bg.border_color: #x342f3c
            draw_bg.color: #x211e26
            padding: Inset{
                top: 20
                bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 12.0
                left: mod.widgets.SAFE_INSET_PAD_LEFT + 18.0
                right: mod.widgets.SAFE_INSET_PAD_RIGHT + 18.0
            }
            View{
                width: Fill height: Fit flow: Down spacing: 8
                action_title := Label{
                    width: Fill padding: 0 max_lines: 2 text_overflow: Ellipsis
                    text: "" draw_text.color: #xffffff
                    draw_text.text_style: theme.font_bold{font_size: 21.0}
                }
                action_artist := Label{
                    width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                    text: "" draw_text.color: #xb7b4cd
                    draw_text.text_style: theme.font_regular{font_size: 15.0}
                }
                btn_send_jam := VioletBtn{ visible: false width: Fill height: 50 content.label.text: "Добавить в Jam" }
                btn_next_up := AccentBtn{ width: Fill height: 50 content.label.text: "Играть следующим" }
                btn_append := SubtleBtn{ width: Fill height: 50 content.label.text: "В конец очереди" }
                btn_track_like := SubtleBtn{ visible: false width: Fill height: 50 content.label.text: "В избранное" }
                btn_save_track := SubtleBtn{ width: Fill height: 50 content.label.text: "Скачать для офлайна" }
                btn_remove_entry := DestructiveBtn{ width: Fill height: 50 content.label.text: "Убрать из очереди" }
                btn_actions_back := GlassPill{ width: Fill height: 48 content.label.text: "Отмена" }
            }
        }
    }

    mod.widgets.ToastBar = View{
        width: Fill height: Fill
        align: Align{x: 0.5 y: 1.0}
        padding: Inset{
            left: mod.widgets.SAFE_INSET_PAD_LEFT + 16.0
            right: mod.widgets.SAFE_INSET_PAD_RIGHT + 16.0
            bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM
        }

        toast_bar := RoundedView{
            visible: false
            width: Fill height: Fit
            margin: Inset{bottom: 82.0}
            padding: Inset{left: 14 right: 14 top: 10 bottom: 10}
            draw_bg.color: #x1b1b24
            draw_bg.border_radius: 7.0
            draw_bg.border_size: 1.0
            draw_bg.border_color: #x343444
            toast_label := Label{
                width: Fill padding: 0
                max_lines: 2 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xf5f5f7
                draw_text.text_style: theme.font_regular{font_size: 12.5}
            }
        }
    }

    mod.widgets.AuthOverlay = SolidView{
        visible: false
        width: Fill height: Fill
        flow: Down spacing: 16
        align: Center
        draw_bg.color: #x000000
        padding: Inset{
            left: mod.widgets.SAFE_INSET_PAD_LEFT + 22.0
            right: mod.widgets.SAFE_INSET_PAD_RIGHT + 22.0
            top: mod.widgets.SAFE_INSET_PAD_TOP + 32.0
            bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 32.0
        }

        auth_card := RoundedView{
            width: Fill height: Fit
            padding: Inset{left: 20 right: 20 top: 24 bottom: 24}
            flow: Down spacing: 14
            draw_bg.color: #x161618
            draw_bg.border_radius: 8.5
            draw_bg.border_size: 1.0
            draw_bg.border_color: #x2c2c38

            Label{
                padding: 0
                text: "Noctune"
                draw_text.color: #xffffff
                draw_text.text_style: theme.font_bold{font_size: 24.0}
            }
            Label{
                width: Fill padding: 0
                text: "Подтвердите вход в Яндексе и вернитесь в Noctune. Пароль остаётся у Яндекса."
                draw_text.color: #xc3c3c9
                draw_text.text_style: theme.font_regular{font_size: 13.0}
            }
            btn_login := AccentBtn{ width: Fill height: 50 content.label.text: "Войти через Яндекс" }
            login_hint := Label{
                width: Fill padding: 0 text: ""
                draw_text.color: #xffd426
                draw_text.text_style: theme.font_bold{font_size: 15.0}
            }
            btn_local := SubtleBtn{ visible: false width: Fill height: 48 content.label.text: "Открыть скачанные треки" }
            btn_open_oauth := SubtleBtn{ visible: false width: Fill height: 48 content.label.text: "Открыть Яндекс ещё раз" }
            btn_auth_close := GlassPill{ visible: false width: Fill height: 48 content.label.text: "Закрыть" press_pad.a11y_name: "Закрыть окно входа" }
            auth_error := Label{
                width: Fill padding: 0
                text: ""
                draw_text.color: #xff453a
                draw_text.text_style: theme.font_regular{font_size: 12.5}
            }
        }
    }

    mod.widgets.ChoiceSheet = View{
        visible: false
        width: Fill height: Fill
        flow: Down

        choice_scrim := SolidView{
            width: Fill height: Fill flow: Overlay
            draw_bg.color: #x00000000
            press_pad := mod.widgets.TouchPad{ a11y_name: "Закрыть выбор" }
        }

        choice_panel := RoundedView{
            width: Fill height: 420
            flow: Overlay
            draw_bg.color: #x211e26
            draw_bg.border_radius: 12.0
            draw_bg.border_size: 1.0
            draw_bg.border_color: #x342f3c
            padding: Inset{
                top: 0
                bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 12.0
                left: mod.widgets.SAFE_INSET_PAD_LEFT + 16.0
                right: mod.widgets.SAFE_INSET_PAD_RIGHT + 16.0
            }

            View{
                width: Fill height: Fill
                padding: Inset{top: 26}
                flow: Down spacing: 8
                choice_title := Label{
                    width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                    text: "" draw_text.color: #xfff8ff
                    draw_text.text_style: theme.font_bold{font_size: 17.0}
                }
                choice_hint := Note{}
                choice_list := mod.widgets.ChoiceList{}
                choice_cancel := mod.widgets.ChoiceButton{
                    height: 48
                    content.align: Center
                    content.label.width: Fit
                    content.label.text: "Отмена"
                    draw_bg.color: #x3a3149
                }
            }

            // >= 48dp drag grip touch area positioned cleanly at the top edge
            choice_grip := View{
                width: Fill height: 48 flow: Overlay
                align: Align{x: 0.5 y: 0.30}
                RoundedView{width: 36 height: 4 draw_bg.color: #x9d94a6 draw_bg.border_radius: 1.0}
                press_pad := mod.widgets.TouchPad{pull_player: true a11y_name: "Потяните вниз, чтобы закрыть"}
            }
        }
    }
}

pub fn toast_bottom_margin(mini_player_visible: bool, now_playing_open: bool) -> f64 {
    if mini_player_visible && !now_playing_open {
        148.0
    } else {
        82.0
    }
}

fn update_toast_placement(ui: &WidgetRef, cx: &mut Cx, state: &MobileState) {
    let mini_vis = ui.view(cx, ids!(mini_player)).visible();
    let bottom = toast_bottom_margin(mini_vis, state.now_playing_open);
    let toast = ui.widget(cx, ids!(toast_bar));
    let mut walk = toast.walk(cx);
    if (walk.margin.bottom - bottom).abs() > 0.5 {
        walk.margin.bottom = bottom;
        toast.as_view().set_walk(cx, walk);
    }
}

pub(crate) fn show_toast(ui: &WidgetRef, cx: &mut Cx, state: &mut MobileState, msg: &str) {
    state.toast_ticks = 16;
    state.toast_message = Some(msg.to_owned());
    update_toast_placement(ui, cx, state);
    ui.label(cx, ids!(toast_label)).set_text(cx, msg);
    ui.view(cx, ids!(toast_bar)).set_visible(cx, true);
    ui.redraw(cx);
}

pub(crate) fn tick_toast(ui: &WidgetRef, cx: &mut Cx, state: &mut MobileState) {
    if state.toast_ticks > 0 {
        state.toast_ticks -= 1;
        if state.toast_ticks == 0 {
            state.toast_message = None;
            ui.view(cx, ids!(toast_bar)).set_visible(cx, false);
        }
    }
}

pub(crate) fn show_auth_overlay(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    visible: bool,
    dismissible: bool,
) {
    state.auth_visible = visible;
    state.auth_dismissible = dismissible;
    ui.view(cx, ids!(auth_overlay)).set_visible(cx, visible);
    ui.view(cx, ids!(btn_auth_close))
        .set_visible(cx, visible && (dismissible || state.local_access));
    ui.redraw(cx);
}

pub(crate) fn open_track_actions(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    track: Track,
    slot: Option<(usize, u64)>,
) {
    let Some(core) = runtime::get_core() else {
        return;
    };
    let st = core.state.read();
    let guest = st.jam.role == JamRole::Guest;
    ui.view(cx, ids!(btn_send_jam)).set_visible(cx, guest);
    ui.view(cx, ids!(btn_next_up)).set_visible(cx, !guest);
    ui.view(cx, ids!(btn_append)).set_visible(cx, !guest);
    let removable = !guest && slot.is_some_and(|(i, _)| i != st.queue_index);
    let saved = st.offline_tracks.iter().any(|(t, _)| t.id == track.id);
    let liked = st.liked_ids.contains(&track.id);
    drop(st);

    ui.view(cx, ids!(btn_track_like)).set_visible(cx, true);
    ui.label(cx, ids!(btn_track_like.label)).set_text(
        cx,
        if liked {
            "Убрать из избранного"
        } else {
            "В избранное"
        },
    );
    ui.label(cx, ids!(action_title))
        .set_text(cx, &track.display_title());
    ui.label(cx, ids!(action_artist))
        .set_text(cx, &track.artist_names());
    ui.view(cx, ids!(btn_remove_entry))
        .set_visible(cx, removable);
    state.confirm_download_removal = false;
    ui.label(cx, ids!(btn_save_track.label)).set_text(
        cx,
        if saved {
            "Удалить из загрузок"
        } else {
            "Скачать для офлайна"
        },
    );
    state.pending_track = Some((track, slot));
    ui.view(cx, ids!(track_actions)).set_visible(cx, true);
    ui.redraw(cx);
}

pub(crate) fn close_track_actions(ui: &WidgetRef, cx: &mut Cx, state: &mut MobileState) {
    state.pending_track = None;
    state.confirm_download_removal = false;
    ui.view(cx, ids!(track_actions)).set_visible(cx, false);
    ui.redraw(cx);
}

fn place_sheet(ui: &WidgetRef, cx: &mut Cx, offset: f64, scrim_alpha: f32) {
    let panel = ui.widget(cx, ids!(choice_panel));
    let mut walk = panel.walk(cx);
    walk.margin.top = offset;
    walk.margin.bottom = -offset;
    panel.as_view().set_walk(cx, walk);

    tint(
        cx,
        ui.widget(cx, ids!(choice_scrim)),
        vec4f(0.0, 0.0, 0.0, scrim_alpha),
    );
    ui.redraw(cx);
}

pub(crate) fn open_choices(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    driver: &mut SheetDriver,
    title: &str,
    hint: &str,
    options: Vec<ChoiceEntry>,
) {
    if options.is_empty() {
        return;
    }
    let current = options.iter().position(|row| row.current).unwrap_or_default();
    let count = options.len();
    render_snapshot().write().choice_entries = Arc::new(options);
    cx.set_key_focus(Area::Empty);
    cx.hide_text_ime();

    let surface = if state.now_playing_open {
        ids!(now_playing_overlay)
    } else {
        ids!(shell_view)
    };
    let available = ui.widget(cx, surface).area().rect(cx).size.y;
    let available = if available > 1.0 { available } else { 680.0 };
    let height = sheet_target_height(count, !hint.is_empty(), available);

    state.choice_open = true;
    state.choice_height = height;
    ui.label(cx, ids!(choice_title)).set_text(cx, title);
    ui.label(cx, ids!(choice_hint)).set_text(cx, hint);
    ui.label(cx, ids!(choice_hint))
        .set_visible(cx, !hint.is_empty());

    let panel = ui.widget(cx, ids!(choice_panel));
    let mut walk = panel.walk(cx);
    walk.height = Size::Fixed(height);
    panel.as_view().set_walk(cx, walk);

    ui.view(cx, ids!(choice_sheet)).set_visible(cx, true);
    let list = ui.portal_list(cx, ids!(choice_list.list));
    list.stop_scrolling();
    list.set_first_id_and_scroll(current.saturating_sub(2), 0.0);

    let reduce_motion = render_snapshot().read().reduce_motion;
    let motion = SheetMotion::open(height, reduce_motion);
    place_sheet(ui, cx, motion.offset(), motion.scrim_alpha());
    if motion.is_finished() {
        state.sheet_motion = None;
        driver.frame = None;
    } else {
        state.sheet_motion = Some(motion);
        driver.frame = Some(cx.new_next_frame());
    }
}

pub(crate) fn close_choices(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    driver: &mut SheetDriver,
) {
    state.sheet_motion = None;
    driver.frame = None;
    state.choice_open = false;
    place_sheet(ui, cx, 0.0, 0.0);
    ui.view(cx, ids!(choice_sheet)).set_visible(cx, false);
    render_snapshot().write().choice_entries = Arc::new(Vec::new());
    ui.redraw(cx);
}

pub(crate) fn dismiss_sheet(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    driver: &mut SheetDriver,
) {
    if state.sheet_motion.as_ref().is_some_and(|m| m.closing) {
        return;
    }
    let from_offset = ui.widget(cx, ids!(choice_panel)).walk(cx).margin.top;
    let reduce_motion = render_snapshot().read().reduce_motion;
    let motion = SheetMotion::close(from_offset, state.choice_height, reduce_motion);
    if motion.is_finished() {
        close_choices(ui, cx, state, driver);
    } else {
        place_sheet(ui, cx, motion.offset(), motion.scrim_alpha());
        state.sheet_motion = Some(motion);
        driver.frame = Some(cx.new_next_frame());
    }
}

pub(crate) fn on_next_frame(
    ui: &WidgetRef,
    cx: &mut Cx,
    ne: &NextFrameEvent,
    state: &mut MobileState,
    driver: &mut SheetDriver,
) {
    if !driver.frame.is_some_and(|f| ne.set.contains(&f)) {
        return;
    }
    driver.frame = None;
    let Some(motion) = state.sheet_motion.as_mut() else {
        return;
    };
    let still_running = motion.advance(0.016);
    let offset = motion.offset();
    let scrim = motion.scrim_alpha();
    let closing = motion.closing;
    if still_running {
        place_sheet(ui, cx, offset, scrim);
        driver.frame = Some(cx.new_next_frame());
    } else if closing {
        close_choices(ui, cx, state, driver);
    } else {
        state.sheet_motion = None;
        place_sheet(ui, cx, 0.0, scrim);
    }
}

pub(crate) fn handle_choice_actions(
    ui: &WidgetRef,
    cx: &mut Cx,
    actions: &Actions,
    state: &mut MobileState,
    driver: &mut SheetDriver,
) -> Vec<UiAction> {
    if !state.choice_open || state.sheet_motion.as_ref().is_some_and(|m| m.closing) {
        return Vec::new();
    }
    let reduce_motion = render_snapshot().read().reduce_motion;
    match contact(ui.widget(cx, ids!(choice_grip.press_pad)), actions) {
        Contact::Down => {
            dismiss_sheet(ui, cx, state, driver);
            return Vec::new();
        }
        Contact::Pull(dy) => {
            driver.frame = None;
            let mut motion = state
                .sheet_motion
                .take()
                .unwrap_or_else(|| SheetMotion::open(state.choice_height, reduce_motion));
            motion.set_drag_offset(f64::from(dy));
            place_sheet(ui, cx, motion.offset(), motion.scrim_alpha());
            state.sheet_motion = Some(motion);
            return Vec::new();
        }
        Contact::Release(dy) => {
            let mut motion = state
                .sheet_motion
                .take()
                .unwrap_or_else(|| SheetMotion::open(state.choice_height, reduce_motion));
            motion.release_drag(f64::from(dy), reduce_motion);
            if motion.is_finished() && motion.closing {
                close_choices(ui, cx, state, driver);
            } else {
                place_sheet(ui, cx, motion.offset(), motion.scrim_alpha());
                if !motion.is_finished() {
                    state.sheet_motion = Some(motion);
                    driver.frame = Some(cx.new_next_frame());
                }
            }
            return Vec::new();
        }
        _ => {}
    }

    if tapped(ui.widget(cx, ids!(choice_cancel)), actions, cx)
        || contact(ui.widget(cx, ids!(choice_scrim.press_pad)), actions) == Contact::Tap
    {
        dismiss_sheet(ui, cx, state, driver);
        return Vec::new();
    }

    let list = ui.portal_list(cx, ids!(choice_list.list));
    for (index, item) in list.items_with_actions(actions) {
        if !tapped(item.clone(), actions, cx) && !tapped(item.widget(cx, ids!(select)), actions, cx) {
            continue;
        }
        let selected = render_snapshot()
            .read()
            .choice_entries
            .get(index)
            .map(|row| (row.value.clone(), row.current));
        if let Some((value, current)) = selected {
            if current {
                dismiss_sheet(ui, cx, state, driver);
                return Vec::new();
            }
            close_choices(ui, cx, state, driver);
            return vec![UiAction::ApplyChoice(value)];
        }
    }
    Vec::new()
}

pub(crate) fn sync(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    _core: Option<&PlayerCore>,
) {
    update_toast_placement(ui, cx, state);
    ui.view(cx, ids!(btn_local))
        .set_visible(cx, state.auth_visible && state.local_access);
    ui.view(cx, ids!(btn_auth_close))
        .set_visible(cx, state.auth_visible && (state.auth_dismissible || state.local_access));
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    tint_with_border(
        cx,
        ui.widget(cx, ids!(toast_bar)),
        palette.bg_elevated,
        palette.border_strong,
    );
    ui.label(cx, ids!(toast_label))
        .set_text_color(cx, palette.text_primary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(choice_panel)),
        palette.bg_elevated,
        palette.border_subtle,
    );
    tint_with_border(
        cx,
        ui.widget(cx, ids!(choice_cancel)),
        palette.bg_hover,
        palette.border_subtle,
    );
    ui.label(cx, ids!(choice_cancel.label))
        .set_text_color(cx, palette.text_primary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(track_actions_panel)),
        palette.bg_elevated,
        palette.border_subtle,
    );
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_send_jam)),
        palette.accent_surface,
        palette.accent_secondary,
    );
    ui.label(cx, ids!(btn_send_jam.label))
        .set_text_color(cx, palette.text_primary);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_next_up)),
        palette.accent_primary,
        palette.accent_hover,
    );
    ui.label(cx, ids!(btn_next_up.label))
        .set_text_color(cx, palette.on_accent);
    for id in [ids!(btn_append), ids!(btn_track_like), ids!(btn_save_track)] {
        tint_with_border(
            cx,
            ui.widget(cx, id),
            palette.bg_hover,
            palette.border_subtle,
        );
        ui.label(cx, &[id[0], id!(label)])
            .set_text_color(cx, palette.text_primary);
    }
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_remove_entry)),
        palette.danger_bg,
        palette.danger_fg,
    );
    ui.label(cx, ids!(btn_remove_entry.label))
        .set_text_color(cx, palette.danger_fg);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_actions_back)),
        palette.bg_card,
        palette.border_subtle,
    );
    ui.label(cx, ids!(btn_actions_back.label))
        .set_text_color(cx, palette.text_primary);

    tint(cx, ui.widget(cx, ids!(auth_overlay)), palette.bg_outer);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(auth_card)),
        palette.bg_card,
        palette.border_subtle,
    );
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_login)),
        palette.accent_primary,
        palette.accent_hover,
    );
    ui.label(cx, ids!(btn_login.label))
        .set_text_color(cx, palette.on_accent);
    ui.label(cx, ids!(login_hint))
        .set_text_color(cx, palette.accent_primary);
    for id in [ids!(btn_local), ids!(btn_open_oauth), ids!(btn_auth_close)] {
        tint_with_border(
            cx,
            ui.widget(cx, id),
            palette.bg_hover,
            palette.border_subtle,
        );
        ui.label(cx, &[id[0], id!(label)])
            .set_text_color(cx, palette.text_primary);
    }
}

pub(crate) fn handle_actions(
    ui: &WidgetRef,
    cx: &mut Cx,
    actions: &Actions,
    state: &mut MobileState,
) -> Vec<UiAction> {
    let mut out = Vec::new();

    if state.pending_track.is_some() {
        let next = tapped(ui.widget(cx, ids!(btn_next_up)), actions, cx);
        let append = tapped(ui.widget(cx, ids!(btn_append)), actions, cx);
        let save = tapped(ui.widget(cx, ids!(btn_save_track)), actions, cx);
        let saved = save
            && state.pending_track.as_ref().is_some_and(|(t, _)| {
                runtime::get_core()
                    .is_some_and(|core| core.state.read().offline_ids.contains(&t.id))
            });
        if saved && !state.confirm_download_removal {
            state.confirm_download_removal = true;
            ui.label(cx, ids!(btn_save_track.label))
                .set_text(cx, "Точно удалить с телефона?");
            return out;
        }
        let remove = tapped(ui.widget(cx, ids!(btn_remove_entry)), actions, cx);
        let like = tapped(ui.widget(cx, ids!(btn_track_like)), actions, cx);
        let send = tapped(ui.widget(cx, ids!(btn_send_jam)), actions, cx);
        if send
            || next
            || append
            || save
            || remove
            || like
            || tapped(ui.widget(cx, ids!(actions_scrim)), actions, cx)
            || tapped(ui.widget(cx, ids!(btn_actions_back)), actions, cx)
        {
            let pending = state.pending_track.take();
            let was_confirming = state.confirm_download_removal;
            close_track_actions(ui, cx, state);
            if let (Some((track, slot)), Some(core)) = (pending, runtime::get_core()) {
                if send {
                    if core.state.read().jam.role == JamRole::Guest {
                        core.jam_guest_add_track(track);
                        out.push(UiAction::ShowToast("Запрос отправлен ведущему".into()));
                    }
                } else if remove {
                    if let Some((index, revision)) = slot {
                        if core.remove_at_revision(index, revision).is_some() {
                            out.push(UiAction::ShowToast("Трек убран из очереди".into()));
                        } else {
                            out.push(UiAction::ShowToast(
                                "Очередь изменилась. Выберите трек ещё раз".into(),
                            ));
                        }
                    }
                } else if like {
                    out.push(UiAction::ToggleLike(track));
                } else if saved {
                    out.push(UiAction::RemoveOffline(track.id));
                } else if save && !was_confirming {
                    out.push(UiAction::DownloadOffline(track));
                } else if next {
                    let core = core.clone();
                    runtime::spawn(async move {
                        core.enqueue_next(track).await;
                    });
                } else if append {
                    core.enqueue_tail(track);
                }
            }
            out.push(UiAction::SyncUi);
        }
        return out;
    }

    if state.auth_visible {
        if (state.auth_dismissible || state.local_access)
            && tapped(ui.widget(cx, ids!(btn_auth_close)), actions, cx)
        {
            out.push(UiAction::CancelAuth(String::new()));
            out.push(UiAction::ShowAuthOverlay {
                visible: false,
                dismissible: false,
            });
            return out;
        }
        if state.local_access && tapped(ui.widget(cx, ids!(btn_local)), actions, cx) {
            out.push(UiAction::EnterLocalAccess);
            return out;
        }
        if tapped(ui.widget(cx, ids!(btn_open_oauth)), actions, cx) {
            if let Some(url) = state.confirm_url.clone() {
                out.push(UiAction::OpenOAuthUrl(url));
            }
            return out;
        }
        if tapped(ui.widget(cx, ids!(btn_login)), actions, cx) {
            out.push(UiAction::StartAuth);
            return out;
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::toast_bottom_margin;

    #[test]
    fn toast_clears_bottom_nav_and_mini_player_without_overlapping_home_cards() {
        assert_eq!(toast_bottom_margin(false, false), 82.0);
        assert_eq!(toast_bottom_margin(true, false), 148.0);
        assert_eq!(toast_bottom_margin(true, true), 82.0);
    }
}
