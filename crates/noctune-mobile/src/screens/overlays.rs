//! Overlays (M15 & M16): TrackActionsSheet with inline SleepStrip, ChoiceSheet, ToastBar, and AuthOverlay.

#[path = "classic/overlays.rs"]
pub(crate) mod classic;

use crate::gestures::Contact;
use crate::motion::{sheet_target_height, SheetMotion, SHEET_SCRIM_MAX_ALPHA};
use crate::runtime;
use crate::state::{render_snapshot, ChoiceEntry, ChoiceValue, MobileState, UiAction};
use crate::theme::ThemePalette;
use crate::widgets::lists::visible_cover;
use crate::widgets::primitives::{tint, tint_with_border};
use crate::widgets::touch_pad::{contact, tapped};
use makepad_widgets::*;
use noctune_api::{AudioQuality, Track};
use noctune_core::{JamRole, PlayerCore};
use std::sync::Arc;

#[derive(Default)]
pub(crate) struct SheetDriver {
    pub frame: Option<NextFrame>,
}

const SLEEP_STRIP_BTNS: [(&[LiveId], Option<u64>); 5] = [
    (ids!(sleep_after), None),
    (ids!(sleep_15), Some(15)),
    (ids!(sleep_30), Some(30)),
    (ids!(sleep_45), Some(45)),
    (ids!(sleep_60), Some(60)),
];

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.SheetActionRow = View{
        width: Fill height: 48
        flow: Overlay
        cursor: MouseCursor.Hand
        row_shell := View{
            width: Fill height: Fill flow: Down spacing: 0
            row_body := View{
                width: Fill height: Fill
                flow: Right spacing: 12
                align: Align{y: 0.5}
                icon := View{
                    width: 22 height: 22
                    align: Center
                }
                label := Label{
                    width: Fill padding: 0
                    max_lines: 1 text_overflow: Ellipsis
                    text: ""
                    draw_text.color: #xf3efe8
                    draw_text.text_style: theme.font_regular{font_size: 14.5}
                }
                meta := Label{
                    width: Fit padding: 0
                    max_lines: 1 text_overflow: Ellipsis
                    align: Align{x: 1.0}
                    text: ""
                    draw_text.color: #xff6b2c
                    draw_text.text_style: theme.font_code{font_size: 11.0}
                }
            }
            div_wrap := View{
                width: Fill height: 1
                padding: Inset{left: 34}
                div := SolidView{ width: Fill height: 1 draw_bg.color: #xffffff0f }
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 6.0 }
    }

    mod.widgets.SleepStripBtn = TabItem{
        width: Fill height: 48
        label := Label{
            padding: 0
            max_lines: 1 text_overflow: Ellipsis
            align: Align{x: 0.5}
            text: ""
            draw_text.color: #x9c9891
            draw_text.text_style: theme.font_code{font_size: 11.0}
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 6.0 }
    }

    mod.widgets.TrackActionsSheet = SolidView{
        visible: false
        width: Fill height: Fill
        flow: Down
        draw_bg.color: #x08080ad8

        actions_scrim := View{
            flow: Overlay
            width: Fill height: Fill show_bg: true
            draw_bg.color: #x00000000
            press_pad := mod.widgets.TouchPad{ a11y_name: "Закрыть меню действий" }
        }

        track_actions_panel := RoundedView{
            width: Fill height: Fit
            flow: Down spacing: 0
            draw_bg.border_radius: 11.0
            draw_bg.border_size: 0.0
            draw_bg.border_color: #x00000000
            draw_bg.color: #x111114
            padding: Inset{
                top: 8
                bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 10.0
                left: mod.widgets.SAFE_INSET_PAD_LEFT + 24.0
                right: mod.widgets.SAFE_INSET_PAD_RIGHT + 24.0
            }

            View{
                width: Fill height: 12
                align: Align{x: 0.5 y: 0.2}
                RoundedView{ width: 36 height: 3 draw_bg.color: #xffffff36 draw_bg.border_radius: 0.75 }
            }

            View{
                width: Fill height: Fit
                padding: Inset{top: 4 bottom: 10}
                flow: Right spacing: 12
                align: Align{y: 0.5}

                action_cover_wrap := RoundedView{
                    width: 44 height: 44 flow: Overlay align: Center padding: 0
                    draw_bg.color: #x18181c
                    draw_bg.border_radius: 2.5
                    draw_bg.border_size: 0.0
                    draw_bg.border_color: #x00000000
                    placeholder := View{
                        visible: true width: Fit height: Fit
                        mod.widgets.Record{ width: 28 height: 28 }
                    }
                    action_cover := Image{
                        visible: false
                        width: Fill height: Fill
                        fit: ImageFit.CropToFill
                        draw_bg.border_radius: 2.5
                    }
                }

                View{
                    width: Fill height: Fit flow: Down spacing: 2
                    action_title := Label{
                        width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                        text: "" draw_text.color: #xf3efe8
                        draw_text.text_style: theme.font_bold{font_size: 16.0}
                    }
                    action_artist := Label{
                        width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                        text: "" draw_text.color: #x9c9891
                        draw_text.text_style: theme.font_regular{font_size: 12.5}
                    }
                }

                btn_actions_back := mod.widgets.HeaderIcon{
                    width: 48 height: 48
                    mod.widgets.IconClose{}
                    press_pad.a11y_name: "Закрыть меню действий"
                }
            }

            actions_header_div := SolidView{ width: Fill height: 1 draw_bg.color: #xffffff1c }

            btn_send_jam := mod.widgets.SheetActionRow{
                visible: false
                row_shell.row_body.icon +: { mod.widgets.IconPlus{ width: 18 height: 18 } }
                row_shell.row_body.label.text: "Добавить в Jam"
                press_pad.a11y_name: "Добавить в Jam"
            }
            btn_next_up := mod.widgets.SheetActionRow{
                row_shell.row_body.icon +: { mod.widgets.IconPlayNext{} }
                row_shell.row_body.label.text: "Играть следующим"
                press_pad.a11y_name: "Играть следующим"
            }
            btn_append := mod.widgets.SheetActionRow{
                row_shell.row_body.icon +: { mod.widgets.IconQueue{} }
                row_shell.row_body.label.text: "В конец очереди"
                press_pad.a11y_name: "В конец очереди"
            }
            btn_track_wave := mod.widgets.SheetActionRow{
                row_shell.row_body.icon +: { mod.widgets.IconWave{} }
                row_shell.row_body.label.text: "Волна по треку"
                press_pad.a11y_name: "Волна по треку"
            }
            btn_mix_now := mod.widgets.SheetActionRow{
                row_shell.row_body.icon +: { mod.widgets.IconSlidersOff{} }
                row_shell.row_body.label.text: "Свести со следующим"
                press_pad.a11y_name: "Свести со следующим"
            }
            btn_track_like := mod.widgets.SheetActionRow{
                visible: false
                row_shell.row_body.icon +: {
                    heart_off := View{ visible: true width: Fit height: Fit mod.widgets.IconHeartOutline{} }
                    heart_on := View{ visible: false width: Fit height: Fit mod.widgets.IconHeartFilled{} }
                }
                row_shell.row_body.label.text: "В избранное"
                press_pad.a11y_name: "Избранное"
            }
            btn_save_track := mod.widgets.SheetActionRow{
                row_shell.row_body.icon +: { mod.widgets.IconDownload{} }
                row_shell.row_body.label.text: "Скачать для офлайна"
                press_pad.a11y_name: "Скачать для офлайна"
            }
            btn_sleep_menu := mod.widgets.SheetActionRow{
                row_shell.row_body.icon +: { mod.widgets.IconMoon{} }
                row_shell.row_body.label.text: "Таймер сна"
                row_shell.row_body.meta.text: "ВЫКЛ"
                row_shell.div_wrap.div.visible: false
                press_pad.a11y_name: "Таймер сна"
            }

            sleep_strip := RoundedView{
                width: Fill height: 48
                margin: Inset{top: 2 bottom: 4}
                padding: Inset{left: 4 right: 4}
                flow: Right spacing: 0
                align: Align{y: 0.5}
                draw_bg.color: #x18181c
                draw_bg.border_radius: 5.0
                draw_bg.border_size: 0.0
                draw_bg.border_color: #x00000000

                sleep_after := mod.widgets.SleepStripBtn{ label.text: "ПОСЛЕ" press_pad.a11y_name: "Пауза после трека" }
                sleep_15 := mod.widgets.SleepStripBtn{ label.text: "15 М" press_pad.a11y_name: "Таймер сна 15 минут" }
                sleep_30 := mod.widgets.SleepStripBtn{ label.text: "30 М" press_pad.a11y_name: "Таймер сна 30 минут" }
                sleep_45 := mod.widgets.SleepStripBtn{ label.text: "45 М" press_pad.a11y_name: "Таймер сна 45 минут" }
                sleep_60 := mod.widgets.SleepStripBtn{ label.text: "60 М" press_pad.a11y_name: "Таймер сна 60 минут" }
            }

            btn_remove_entry := mod.widgets.SheetActionRow{
                visible: false
                row_shell.row_body.icon +: { mod.widgets.IconTrash{} }
                row_shell.row_body.label.text: "Убрать из очереди"
                row_shell.row_body.label.draw_text.color: #xf06a6a
                row_shell.div_wrap.div.visible: false
                press_pad.a11y_name: "Убрать из очереди"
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
            draw_bg.color: #x18181c
            draw_bg.border_radius: 7.0
            draw_bg.border_size: 1.0
            draw_bg.border_color: #xffffff1c
            toast_label := Label{
                width: Fill padding: 0
                max_lines: 2 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xf3efe8
                draw_text.text_style: theme.font_regular{font_size: 12.5}
            }
        }
    }

    mod.widgets.AuthOverlay = View{
        visible: false
        width: Fill height: Fill
        flow: Overlay
        show_bg: true
        draw_bg +: {
            bg_color: instance(#x08080a)
            glow_color: instance(#x1e120d)
            pixel: fn() {
                let uv = self.pos
                let d = length((uv - vec2(0.5, 0.20)) * vec2(1.0, 1.35))
                let glow = exp(-d * d * 2.2)
                let col = mix(self.bg_color.rgb, self.glow_color.rgb, glow * 0.85)
                return vec4(col.x, col.y, col.z, 1.0)
            }
        }

        ScrollYView{
            width: Fill height: Fill
            flow: Down

            View{
                width: Fill height: Fit
                padding: Inset{
                    left: mod.widgets.SAFE_INSET_PAD_LEFT + 24.0
                    right: mod.widgets.SAFE_INSET_PAD_RIGHT + 24.0
                    top: mod.widgets.SAFE_INSET_PAD_TOP + 16.0
                    bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 24.0
                }
                flow: Down spacing: 14
                align: Align{x: 0.5}

                View{
                    width: Fill height: 48
                    flow: Right align: Align{y: 0.5}
                    Filler{}
                    btn_auth_close := mod.widgets.HeaderIcon{
                        visible: false
                        width: 48 height: 48
                        mod.widgets.IconClose{}
                        press_pad.a11y_name: "Закрыть окно входа"
                    }
                }

                auth_emblem := View{
                    width: 88 height: 88
                    margin: Inset{top: 12 bottom: 8}
                    show_bg: true
                    draw_bg +: {
                        ring: #x111114
                        core: #xff6b2c
                        hole: #x08080a
                        pixel: fn() {
                            let p = (self.pos - vec2(0.5, 0.5)) * 2.0
                            let r = length(p)
                            let px = 2.0 / 88.0
                            let outer = 1.0 - smoothstep(0.98 - px, 1.0, r)
                            let stroke = (1.0 - smoothstep(0.0, px * 1.4, abs(r - 0.97))) * 0.12
                            let groove = (1.0 - smoothstep(0.0, px * 1.4, abs(r - 0.68))) * 0.08
                            let disc = self.ring.rgb + vec3(stroke + groove)
                            let core_mask = 1.0 - smoothstep(0.32 - px, 0.32 + px, r)
                            let hole_mask = 1.0 - smoothstep(0.07 - px, 0.07 + px, r)
                            let c1 = mix(disc, self.core.rgb, core_mask)
                            let c2 = mix(c1, self.hole.rgb, hole_mask)
                            return vec4(c2 * outer, outer)
                        }
                    }
                }

                auth_title := Label{
                    width: Fill padding: 0
                    align: Align{x: 0.5}
                    text: "Noctune"
                    draw_text.color: #xf3efe8
                    draw_text.text_style: theme.font_bold{font_size: 34.0}
                }

                auth_kicker := Label{
                    width: Fill padding: 0
                    align: Align{x: 0.5}
                    text: "ЯНДЕКС МУЗЫКА · FLAC · NOCTUNE JAM"
                    draw_text.color: #x9c9891
                    draw_text.text_style: theme.font_code{font_size: 11.0}
                }

                auth_desc := Label{
                    width: Fill padding: Inset{left: 8 right: 8 top: 6 bottom: 6}
                    align: Align{x: 0.5}
                    text: "Подтвердите вход в Яндексе и вернитесь в Noctune. Пароль остаётся у Яндекса."
                    draw_text.color: #x9c9891
                    draw_text.text_style: theme.font_regular{font_size: 14.0}
                }

                auth_code_card := RoundedView{
                    visible: false
                    width: Fill height: Fit
                    padding: Inset{left: 16 right: 16 top: 16 bottom: 16}
                    flow: Down spacing: 6
                    align: Align{x: 0.5}
                    draw_bg.color: #x111114
                    draw_bg.border_radius: 8.0
                    draw_bg.border_size: 0.0
                    draw_bg.border_color: #x00000000

                    auth_code_kicker := Label{
                        width: Fill padding: 0
                        align: Align{x: 0.5}
                        text: "КОД ПОДТВЕРЖДЕНИЯ"
                        draw_text.color: #x8a8680
                        draw_text.text_style: theme.font_code{font_size: 11.0}
                    }

                    login_hint := Label{
                        width: Fill padding: 0
                        align: Align{x: 0.5}
                        max_lines: 2 text_overflow: Ellipsis
                        text: ""
                        draw_text.color: #xff6b2c
                        draw_text.text_style: theme.font_code{font_size: 22.0}
                    }
                }

                btn_login := IvoryBtn{
                    width: Fill height: 50
                    content.label.text: "Войти через Яндекс"
                }

                btn_open_oauth := MatteBtn{
                    visible: false
                    width: Fill height: 48
                    content.label.text: "Открыть Яндекс ещё раз"
                }

                auth_error := Label{
                    width: Fill padding: 0
                    align: Align{x: 0.5}
                    text: ""
                    draw_text.color: #xf06a6a
                    draw_text.text_style: theme.font_regular{font_size: 12.5}
                }

                auth_local_div := SolidView{
                    visible: false
                    width: Fill height: 1
                    margin: Inset{top: 8 bottom: 4}
                    draw_bg.color: #xffffff0f
                }

                btn_local := TabItem{
                    visible: false
                    width: Fill height: 48
                    content := View{
                        width: Fit height: Fill
                        flow: Right spacing: 8 align: Align{y: 0.5}
                        mod.widgets.IconDownloadMint{}
                        label := Label{
                            padding: 0
                            max_lines: 1 text_overflow: Ellipsis
                            text: "Открыть скачанные треки"
                            draw_text.color: #x38d9a9
                            draw_text.text_style: theme.font_bold{font_size: 14.0}
                        }
                    }
                    press_pad := mod.widgets.TouchPad{
                        width: Fill height: Fill
                        a11y_name: "Открыть скачанные треки"
                    }
                }

                auth_footer := Label{
                    width: Fill padding: Inset{top: 12}
                    align: Align{x: 0.5}
                    text: "NOCTUNE · 0.8.1"
                    draw_text.color: #x8a8680
                    draw_text.text_style: theme.font_code{font_size: 11.0}
                }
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
            draw_bg.color: #x111114
            draw_bg.border_radius: 11.0
            draw_bg.border_size: 0.0
            draw_bg.border_color: #x00000000
            padding: Inset{
                top: 0
                bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 12.0
                left: mod.widgets.SAFE_INSET_PAD_LEFT + 20.0
                right: mod.widgets.SAFE_INSET_PAD_RIGHT + 20.0
            }

            View{
                width: Fill height: Fill
                padding: Inset{top: 28}
                flow: Down spacing: 8
                choice_title := Label{
                    width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                    text: "" draw_text.color: #xf3efe8
                    draw_text.text_style: theme.font_bold{font_size: 17.0}
                }
                choice_hint := Note{}
                choice_list := mod.widgets.ChoiceList{}
                choice_cancel := mod.widgets.ChoiceButton{
                    height: 48
                    content.align: Center
                    content.label.width: Fit
                    content.label.text: "Отмена"
                    draw_bg.color: #x18181c
                    draw_bg.border_size: 0.0
                }
            }

            choice_grip := View{
                width: Fill height: 48 flow: Overlay
                align: Align{x: 0.5 y: 0.25}
                RoundedView{width: 36 height: 3 draw_bg.color: #xffffff36 draw_bg.border_radius: 0.75}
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

pub(crate) fn clear_toast(ui: &WidgetRef, cx: &mut Cx, state: &mut MobileState) {
    if state.toast_ticks == 0
        && state.toast_message.is_none()
        && state.pending_detail_load.is_none()
    {
        return;
    }
    state.toast_ticks = 0;
    state.toast_message = None;
    state.pending_detail_load = None;
    ui.view(cx, ids!(toast_bar)).set_visible(cx, false);
    ui.redraw(cx);
}

pub(crate) fn tick_toast(ui: &WidgetRef, cx: &mut Cx, state: &mut MobileState) {
    if state.toast_ticks > 0 {
        state.toast_ticks -= 1;
        if state.toast_ticks == 0 {
            state.toast_message = None;
            state.pending_detail_load = None;
            ui.view(cx, ids!(toast_bar)).set_visible(cx, false);
            ui.redraw(cx);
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
    ui.view(cx, ids!(auth_local_div))
        .set_visible(cx, visible && state.local_access);
    let has_hint = !ui.label(cx, ids!(login_hint)).text().is_empty() || state.confirm_url.is_some();
    ui.view(cx, ids!(auth_code_card))
        .set_visible(cx, visible && has_hint);
    ui.redraw(cx);
}

fn sleep_status_label(after: bool, end_ts: Option<i64>) -> String {
    if after {
        return "ПОСЛЕ ТРЕКА".into();
    }
    if let Some(end) = end_ts {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let mins = ((end - now).max(0) + 59) / 60;
        return format!("{mins} МИН");
    }
    "ВЫКЛ".into()
}

fn sync_sleep_strip(
    ui: &WidgetRef,
    cx: &mut Cx,
    palette: &ThemePalette,
    after: bool,
    end_ts: Option<i64>,
) {
    let active_mins = end_ts.map(|end| {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        ((end - now).max(0) + 59) / 60
    });
    let matched_preset = if after {
        None
    } else {
        active_mins.and_then(|m| {
            [15i64, 30, 45, 60]
                .into_iter()
                .min_by_key(|p| (p - m).abs())
                .filter(|p| (p - m).abs() <= 2)
                .map(|p| p as u64)
        })
    };

    ui.label(cx, ids!(btn_sleep_menu.meta))
        .set_text(cx, &sleep_status_label(after, end_ts));

    for (id, mins_opt) in SLEEP_STRIP_BTNS {
        let selected = match mins_opt {
            None => after,
            Some(m) => !after && matched_preset == Some(m),
        };
        ui.widget(cx, id).label(cx, ids!(label)).set_text_color(
            cx,
            if selected {
                palette.accent_primary
            } else {
                palette.text_secondary
            },
        );
    }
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
    let palette = state.palette;
    let st = core.state.read();
    let guest = st.jam.role == JamRole::Guest;
    ui.view(cx, ids!(btn_send_jam)).set_visible(cx, guest);
    ui.view(cx, ids!(btn_next_up)).set_visible(cx, !guest);
    ui.view(cx, ids!(btn_append)).set_visible(cx, !guest);
    ui.view(cx, ids!(btn_track_wave)).set_visible(cx, !guest);
    ui.view(cx, ids!(btn_mix_now)).set_visible(cx, !guest);

    let removable = !guest && slot.is_some_and(|(i, _)| i != st.queue_index);
    let offline_bytes = st
        .offline_tracks
        .iter()
        .find(|(t, _)| t.id == track.id)
        .map(|(_, b)| *b);
    let saved = offline_bytes.is_some();
    let liked = st.liked_ids.contains(&track.id);
    let is_current = st
        .current_track
        .as_ref()
        .is_some_and(|cur| cur.id == track.id);
    let artist_line = if is_current && !st.quality_badge.trim().is_empty() {
        format!(
            "{} · {}",
            track.artist_names(),
            crate::screens::player::format_np_quality(&st.quality_badge)
        )
    } else {
        track.artist_names()
    };
    let save_meta = if let Some(bytes) = offline_bytes {
        let mb = bytes as f64 / 1_048_576.0;
        if st.settings.quality == AudioQuality::Lossless {
            format!("FLAC · {mb:.0} МБ")
        } else {
            format!("{mb:.0} МБ")
        }
    } else if st.settings.quality == AudioQuality::Lossless {
        "FLAC".into()
    } else {
        String::new()
    };
    let sleep_after = st.sleep_after_current;
    let sleep_end_ts = st.sleep_timer_end_ts;
    let current_cover = is_current.then(|| st.current_cover_path.clone()).flatten();
    drop(st);

    ui.view(cx, ids!(btn_track_like)).set_visible(cx, true);
    ui.view(cx, ids!(btn_track_like.heart_off))
        .set_visible(cx, !liked);
    ui.view(cx, ids!(btn_track_like.heart_on))
        .set_visible(cx, liked);
    let like_lbl = ui.label(cx, ids!(btn_track_like.label));
    like_lbl.set_text(
        cx,
        if liked {
            "Убрать из избранного"
        } else {
            "В избранное"
        },
    );
    like_lbl.set_text_color(
        cx,
        if liked {
            palette.accent_primary
        } else {
            palette.ivory
        },
    );

    ui.label(cx, ids!(action_title))
        .set_text(cx, &track.display_title());
    ui.label(cx, ids!(action_artist))
        .set_text(cx, &artist_line);

    let cover_path = current_cover.or_else(|| {
        let snap = render_snapshot().read();
        track
            .cover_url(400)
            .and_then(|u| snap.cover_paths.get(&u).cloned())
            .or_else(|| {
                track
                    .cover_url(200)
                    .and_then(|u| snap.cover_paths.get(&u).cloned())
            })
    });
    let cover_path = cover_path.or_else(|| track.cover_url(300).and_then(|u| visible_cover(&u)));
    ui.view(cx, ids!(action_cover_wrap.placeholder))
        .set_visible(cx, cover_path.is_none());
    ui.widget(cx, ids!(action_cover_wrap.action_cover))
        .set_visible(cx, cover_path.is_some());
    if let Some(ref p) = cover_path {
        let _ = ui
            .image(cx, ids!(action_cover_wrap.action_cover))
            .load_image_file_by_path_async(cx, p);
    }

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
    ui.label(cx, ids!(btn_save_track.meta))
        .set_text(cx, &save_meta);

    sync_sleep_strip(ui, cx, &palette, sleep_after, sleep_end_ts);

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
        vec4f(0.031, 0.031, 0.039, scrim_alpha),
    );
    ui.redraw(cx);
}

fn choice_sheet_height(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    count: usize,
    has_hint: bool,
) -> f64 {
    let surface = if state.now_playing_open {
        ids!(now_playing_overlay)
    } else {
        ids!(shell_view)
    };
    let screen_h = cx.display_context.screen_size.y;
    let top_inset = cx.display_context.safe_area_insets.top;
    let available = if screen_h > 1.0 {
        (screen_h - top_inset).max(1.0)
    } else {
        let area_h = ui.widget(cx, surface).area().rect(cx).size.y;
        if area_h > 1.0 { area_h } else { 680.0 }
    };
    // The system navigation inset belongs below the cancel button. Excluding
    // it from the list budget keeps the last option fully tappable.
    let panel = ui.widget(cx, ids!(choice_panel));
    let inset = panel
        .as_view()
        .borrow()
        .map_or(0.0, |v| (v.layout.padding.bottom - 12.0).max(0.0));
    sheet_target_height(count, has_hint, available - inset) + inset
}

fn apply_open_choice_geometry(ui: &WidgetRef, cx: &mut Cx, state: &MobileState, height: f64) {
    let panel = ui.widget(cx, ids!(choice_panel));
    let mut walk = panel.walk(cx);
    walk.height = Size::Fixed(height);
    panel.as_view().set_walk(cx, walk);

    let (offset, scrim_alpha) = match state.sheet_motion.as_ref() {
        Some(motion) => (motion.offset(), motion.scrim_alpha()),
        None => (0.0, SHEET_SCRIM_MAX_ALPHA),
    };
    place_sheet(ui, cx, offset, scrim_alpha);
}

pub(crate) fn resync_open_choice(ui: &WidgetRef, cx: &mut Cx, state: &mut MobileState) {
    if !state.choice_open {
        return;
    }
    let count = render_snapshot().read().choice_entries.len();
    let has_hint = !ui.label(cx, ids!(choice_hint)).text().is_empty();
    let height = choice_sheet_height(ui, cx, state, count, has_hint);
    state.choice_height = height;
    if let Some(motion) = state.sheet_motion.as_mut() {
        motion.height = height.max(0.0);
        motion.current_offset = motion.current_offset.clamp(0.0, motion.height);
    }
    ui.label(cx, ids!(choice_hint)).set_visible(cx, has_hint);
    ui.view(cx, ids!(choice_sheet)).set_visible(cx, true);
    apply_open_choice_geometry(ui, cx, state, height);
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

    let height = choice_sheet_height(ui, cx, state, count, !hint.is_empty());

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
    core: Option<&PlayerCore>,
) {
    let has_toast = state.toast_ticks > 0 && state.toast_message.is_some();
    ui.view(cx, ids!(toast_bar)).set_visible(cx, has_toast);
    if let Some(msg) = state.toast_message.as_deref().filter(|_| has_toast) {
        ui.label(cx, ids!(toast_label)).set_text(cx, msg);
    }
    update_toast_placement(ui, cx, state);
    ui.view(cx, ids!(auth_overlay))
        .set_visible(cx, state.auth_visible);
    ui.view(cx, ids!(btn_local))
        .set_visible(cx, state.auth_visible && state.local_access);
    ui.view(cx, ids!(auth_local_div))
        .set_visible(cx, state.auth_visible && state.local_access);
    ui.view(cx, ids!(btn_auth_close))
        .set_visible(cx, state.auth_visible && (state.auth_dismissible || state.local_access));
    let has_hint = !ui.label(cx, ids!(login_hint)).text().is_empty() || state.confirm_url.is_some();
    ui.view(cx, ids!(auth_code_card))
        .set_visible(cx, state.auth_visible && has_hint);

    ui.view(cx, ids!(choice_sheet))
        .set_visible(cx, state.choice_open);
    if state.choice_open {
        let count = render_snapshot().read().choice_entries.len();
        let choice_has_hint = !ui.label(cx, ids!(choice_hint)).text().is_empty();
        let height = choice_sheet_height(ui, cx, state, count, choice_has_hint);
        ui.label(cx, ids!(choice_hint))
            .set_visible(cx, choice_has_hint);
        apply_open_choice_geometry(ui, cx, state, height);
    }

    ui.view(cx, ids!(track_actions))
        .set_visible(cx, state.pending_track.is_some());
    if let Some((ref track, _)) = state.pending_track
        && let Some(core) = core
    {
        let st = core.state.read();
        let liked = st.liked_ids.contains(&track.id);
        let sleep_after = st.sleep_after_current;
        let sleep_end_ts = st.sleep_timer_end_ts;
        drop(st);
        ui.view(cx, ids!(btn_track_like.heart_off))
            .set_visible(cx, !liked);
        ui.view(cx, ids!(btn_track_like.heart_on))
            .set_visible(cx, liked);
        let like_lbl = ui.label(cx, ids!(btn_track_like.label));
        like_lbl.set_text(
            cx,
            if liked {
                "Убрать из избранного"
            } else {
                "В избранное"
            },
        );
        let neutral = if crate::screens::is_classic(ui, cx) {
            state.palette.text_primary
        } else {
            state.palette.ivory
        };
        like_lbl.set_text_color(
            cx,
            if liked {
                state.palette.accent_primary
            } else {
                neutral
            },
        );
        sync_sleep_strip(ui, cx, &state.palette, sleep_after, sleep_end_ts);
    }
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    if crate::screens::is_classic(ui, cx) {
        classic::apply_palette(ui, cx, palette);
        return;
    }
    tint_with_border(
        cx,
        ui.widget(cx, ids!(toast_bar)),
        palette.bg_hover,
        palette.hairline_hi,
    );
    ui.label(cx, ids!(toast_label))
        .set_text_color(cx, palette.ivory);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(choice_panel)),
        palette.bg_card,
        Vec4f::default(),
    );
    ui.label(cx, ids!(choice_title))
        .set_text_color(cx, palette.ivory);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(choice_cancel)),
        palette.bg_hover,
        Vec4f::default(),
    );
    ui.label(cx, ids!(choice_cancel.label))
        .set_text_color(cx, palette.ivory);

    let mut scrim_bg = palette.bg_outer;
    scrim_bg.w = 0.85;
    tint(cx, ui.widget(cx, ids!(track_actions)), scrim_bg);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(track_actions_panel)),
        palette.bg_card,
        Vec4f::default(),
    );
    ui.label(cx, ids!(action_title))
        .set_text_color(cx, palette.ivory);
    ui.label(cx, ids!(action_artist))
        .set_text_color(cx, palette.text_secondary);
    tint(cx, ui.widget(cx, ids!(actions_header_div)), palette.hairline_hi);
    let _ = ui.widget(cx, ids!(btn_actions_back));

    for id in [
        ids!(btn_send_jam),
        ids!(btn_next_up),
        ids!(btn_append),
        ids!(btn_track_wave),
        ids!(btn_mix_now),
        ids!(btn_track_like),
        ids!(btn_save_track),
        ids!(btn_sleep_menu),
    ] {
        let row = ui.widget(cx, id);
        row.label(cx, ids!(label)).set_text_color(cx, palette.ivory);
        row.label(cx, ids!(meta))
            .set_text_color(cx, palette.accent_primary);
        tint(cx, row.widget(cx, ids!(div)), palette.hairline);
    }
    tint_with_border(
        cx,
        ui.widget(cx, ids!(sleep_strip)),
        palette.bg_hover,
        Vec4f::default(),
    );
    ui.label(cx, ids!(btn_remove_entry.label))
        .set_text_color(cx, palette.danger_fg);

    let mut auth = ui.widget(cx, ids!(auth_overlay));
    let glow = palette.accent_surface;
    script_apply_eval!(cx, auth, {
        draw_bg +: {
            bg_color: #(palette.bg_outer)
            glow_color: #(glow)
        }
    });
    let mut emblem = ui.widget(cx, ids!(auth_emblem));
    script_apply_eval!(cx, emblem, {
        draw_bg +: {
            ring: #(palette.bg_card)
            core: #(palette.accent_primary)
            hole: #(palette.bg_outer)
        }
    });
    ui.label(cx, ids!(auth_title))
        .set_text_color(cx, palette.ivory);
    ui.label(cx, ids!(auth_kicker))
        .set_text_color(cx, palette.text_secondary);
    ui.label(cx, ids!(auth_desc))
        .set_text_color(cx, palette.text_secondary);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(auth_code_card)),
        palette.bg_card,
        Vec4f::default(),
    );
    ui.label(cx, ids!(auth_code_kicker))
        .set_text_color(cx, palette.text_muted);
    ui.label(cx, ids!(login_hint))
        .set_text_color(cx, palette.accent_primary);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_login)),
        palette.cta_bg,
        Vec4f::default(),
    );
    ui.label(cx, ids!(btn_login.label))
        .set_text_color(cx, palette.cta_fg);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_open_oauth)),
        palette.bg_card,
        Vec4f::default(),
    );
    ui.label(cx, ids!(btn_open_oauth.label))
        .set_text_color(cx, palette.ivory);
    tint(cx, ui.widget(cx, ids!(auth_local_div)), palette.hairline);
    ui.label(cx, ids!(btn_local.label))
        .set_text_color(cx, palette.mint);
    ui.label(cx, ids!(auth_footer))
        .set_text_color(cx, palette.text_muted);
    let _ = ui.widget(cx, ids!(btn_auth_close));
}

pub(crate) fn handle_actions(
    ui: &WidgetRef,
    cx: &mut Cx,
    actions: &Actions,
    state: &mut MobileState,
) -> Vec<UiAction> {
    let mut out = Vec::new();

    if state.pending_track.is_some() {
        for (id, mins_opt) in SLEEP_STRIP_BTNS {
            if tapped(ui.widget(cx, id), actions, cx) {
                let already_active = runtime::get_core().is_some_and(|core| {
                    let st = core.state.read();
                    match mins_opt {
                        None => st.sleep_after_current,
                        Some(_) => false,
                    }
                });
                close_track_actions(ui, cx, state);
                let val = match mins_opt {
                    None if already_active => ChoiceValue::SleepMinutes(None),
                    None => ChoiceValue::SleepAfterTrack,
                    Some(m) => ChoiceValue::SleepMinutes(Some(m)),
                };
                out.push(UiAction::ApplyChoice(val));
                return out;
            }
        }

        if tapped(ui.widget(cx, ids!(btn_sleep_menu)), actions, cx) {
            close_track_actions(ui, cx, state);
            out.push(UiAction::ApplyChoice(ChoiceValue::SleepMenu));
            return out;
        }

        let next = tapped(ui.widget(cx, ids!(btn_next_up)), actions, cx);
        let append = tapped(ui.widget(cx, ids!(btn_append)), actions, cx);
        let track_wave = tapped(ui.widget(cx, ids!(btn_track_wave)), actions, cx);
        let mix_now = tapped(ui.widget(cx, ids!(btn_mix_now)), actions, cx);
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
            || track_wave
            || mix_now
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
                } else if track_wave {
                    let st = core.state.read();
                    let guest = st.jam.role == JamRole::Guest;
                    let is_current = st
                        .current_track
                        .as_ref()
                        .is_some_and(|cur| cur.id == track.id);
                    drop(st);
                    if !guest {
                        if is_current {
                            out.push(UiAction::ApplyChoice(ChoiceValue::TrackWave));
                        } else {
                            let seeds = vec![format!("track:{}", track.id)];
                            let title = track.display_title();
                            let core = core.clone();
                            runtime::spawn(async move {
                                core.start_wave(seeds, title).await;
                            });
                            out.push(UiAction::ShowToast("Запускаем волну по треку…".into()));
                        }
                    }
                } else if mix_now {
                    if core.state.read().jam.role != JamRole::Guest {
                        out.push(UiAction::ApplyChoice(ChoiceValue::MixNow));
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
            ui.view(cx, ids!(auth_code_card)).set_visible(cx, false);
            out.push(UiAction::CancelAuth(String::new()));
            out.push(UiAction::ShowAuthOverlay {
                visible: false,
                dismissible: false,
            });
            return out;
        }
        if state.local_access && tapped(ui.widget(cx, ids!(btn_local)), actions, cx) {
            ui.view(cx, ids!(auth_code_card)).set_visible(cx, false);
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
            let cancelling = ui.label(cx, ids!(btn_login.label)).text() == "Отменить";
            ui.view(cx, ids!(auth_code_card))
                .set_visible(cx, !cancelling);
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
