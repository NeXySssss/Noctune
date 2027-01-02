//! Overlays (M15 & M16): TrackActionsSheet with inline SleepStrip, ChoiceSheet, ToastBar, and AuthOverlay.

#[path = "classic/overlays.rs"]
pub(crate) mod classic;

use crate::gestures::Contact;
use crate::motion::{
    sheet_target_height_with_item_height, SheetMotion, SHEET_SCRIM_MAX_ALPHA,
};
use crate::runtime;
use crate::state::{
    fmt_time, plural_ru, render_snapshot, ChoiceEntry, ChoiceValue, ConnectSheetMode,
    MobileInterface, MobileState, UiAction, YtInputModalKind,
};
use crate::theme::{srgb, srgba, ThemePalette};
use crate::widgets::lists::visible_cover;
use crate::widgets::primitives::{tint, tint_with_border};
use crate::widgets::qr_code::QrCodeViewWidgetRefExt;
use crate::widgets::seek_bar::{seek_fraction_at, DrawSeekBar};
use crate::widgets::touch_pad::{contact, tapped};
use makepad_widgets::makepad_platform::event::DigitId;
use makepad_widgets::*;
use noctune_api::{AudioQuality, Track};
use noctune_core::{DeviceKind, JamRole, PlayerCore, YtTrack};
use std::sync::Arc;

#[derive(Default)]
pub(crate) struct SheetDriver {
    pub frame: Option<NextFrame>,
    pub last_time: Option<f64>,
    pub connect_frame: Option<NextFrame>,
    pub connect_last_time: Option<f64>,
}

fn frame_dt(last_time: &mut Option<f64>, now: f64) -> f64 {
    if !now.is_finite() {
        *last_time = None;
        return 0.016;
    }
    match last_time.replace(now) {
        Some(last) if last.is_finite() && now >= last => (now - last).clamp(0.0, 0.05),
        _ => 0.016,
    }
}

fn finite_unit(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

const CONNECT_DEV_IDS: [&[LiveId]; 16] = [
    ids!(connect_dev_0),
    ids!(connect_dev_1),
    ids!(connect_dev_2),
    ids!(connect_dev_3),
    ids!(connect_dev_4),
    ids!(connect_dev_5),
    ids!(connect_dev_6),
    ids!(connect_dev_7),
    ids!(connect_dev_8),
    ids!(connect_dev_9),
    ids!(connect_dev_10),
    ids!(connect_dev_11),
    ids!(connect_dev_12),
    ids!(connect_dev_13),
    ids!(connect_dev_14),
    ids!(connect_dev_15),
];

#[derive(Clone, Debug, Default, PartialEq)]
pub enum ConnectVolumeAction {
    #[default]
    None,
    Changed(f32),
}

#[derive(Script, ScriptHook, Widget)]
pub struct ConnectVolumeBar {
    #[uid]
    uid: WidgetUid,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[redraw]
    #[live]
    draw_bg: DrawSeekBar,
    #[rust]
    area: Area,
    #[rust]
    dragging: bool,
    #[rust]
    active_digit: Option<DigitId>,
    #[rust]
    last_emitted: f32,
}

impl ConnectVolumeBar {
    fn frac_from_abs(&self, cx: &Cx, abs_x: f64) -> f32 {
        let rect = self.area.rect(cx);
        seek_fraction_at(rect.pos.x, rect.size.x, abs_x)
    }

    fn cancel_drag(&mut self, cx: &mut Cx) {
        if self.dragging {
            self.dragging = false;
            self.active_digit = None;
            {
                let mut snap = render_snapshot().write();
                snap.connect_volume_dragging = false;
                snap.connect_volume_preview = snap.connect_volume;
            }
            self.draw_bg.dragging = 0.0;
            self.area.redraw(cx);
        }
    }
}

impl Widget for ConnectVolumeBar {
    fn semantics(&self, _cx: &Cx, node: &mut makepad_widgets::makepad_platform::a11y_tree::Node) {
        use makepad_widgets::makepad_platform::a11y::set_string;
        use makepad_widgets::makepad_platform::a11y_tree::{Actions, RangeValue, Role, States};
        let vol = {
            let snap = render_snapshot().read();
            let raw = if snap.connect_volume_dragging {
                snap.connect_volume_preview
            } else {
                snap.connect_volume
            };
            finite_unit(raw)
        };
        node.role = Role::Slider;
        set_string(&mut node.name, "Громкость активного устройства");
        set_string(&mut node.value, &format!("{}%", (vol * 100.0).round() as u32));
        node.states = States::FOCUSABLE | States::HORIZONTAL;
        node.actions = Actions::INCREMENT | Actions::DECREMENT | Actions::SET_VALUE;
        node.range = Some(RangeValue {
            min: 0.0,
            max: 1.0,
            now: f64::from(vol),
            step: 0.05,
        });
    }

    fn handle_action(
        &mut self,
        cx: &mut Cx,
        action: &makepad_widgets::makepad_platform::a11y_tree::ActionRequest,
        _scope: &mut Scope,
    ) -> makepad_widgets::makepad_platform::a11y_tree::ActionResult {
        use makepad_widgets::makepad_platform::a11y_tree::{ActionArg, ActionResult, Actions};
        let current = finite_unit(render_snapshot().read().connect_volume);
        let next = if action.action == Actions::INCREMENT {
            Some((current + 0.05).clamp(0.0, 1.0))
        } else if action.action == Actions::DECREMENT {
            Some((current - 0.05).clamp(0.0, 1.0))
        } else if action.action == Actions::SET_VALUE {
            match action.arg {
                ActionArg::Number(v) if v.is_finite() => Some(v.clamp(0.0, 1.0) as f32),
                _ => None,
            }
        } else {
            None
        };
        let Some(frac) = next else {
            return ActionResult::Unhandled;
        };
        {
            let mut snap = render_snapshot().write();
            snap.connect_volume_dragging = false;
            snap.connect_volume = frac;
            snap.connect_volume_preview = frac;
        }
        self.last_emitted = frac;
        self.draw_bg.progress = frac;
        self.draw_bg.dragging = 0.0;
        self.area.redraw(cx);
        cx.widget_action(self.uid, ConnectVolumeAction::Changed(frac));
        ActionResult::Handled
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _scope: &mut Scope) {
        if let Event::FingerCancel(ce) = event {
            if (self.active_digit == Some(ce.digit_id) || self.dragging)
                && cx.fingers.press_taken_away(ce.digit_id)
            {
                self.cancel_drag(cx);
                return;
            }
        }

        match event.hits(cx, self.area) {
            Hit::FingerDown(fe) => {
                cx.claim_finger_drag(fe.digit_id);
                self.dragging = true;
                self.active_digit = Some(fe.digit_id);
                let frac = self.frac_from_abs(cx, fe.abs.x);
                self.last_emitted = frac;
                {
                    let mut snap = render_snapshot().write();
                    snap.connect_volume_dragging = true;
                    snap.connect_volume_preview = frac;
                }
                self.draw_bg.progress = frac;
                self.draw_bg.dragging = 1.0;
                self.area.redraw(cx);
            }
            Hit::FingerMove(fe) if self.dragging => {
                if self.active_digit.is_some_and(|d| d != fe.digit_id) {
                    return;
                }
                if cx.fingers.press_taken_away(fe.digit_id) {
                    self.cancel_drag(cx);
                    return;
                }
                let frac = self.frac_from_abs(cx, fe.abs.x);
                render_snapshot().write().connect_volume_preview = frac;
                self.draw_bg.progress = frac;
                self.area.redraw(cx);
                if (frac - self.last_emitted).abs() >= 0.03 {
                    self.last_emitted = frac;
                    cx.widget_action(self.uid, ConnectVolumeAction::Changed(frac));
                }
            }
            Hit::FingerUp(fe) if self.dragging => {
                if self.active_digit.is_some_and(|d| d != fe.digit_id) {
                    return;
                }
                let cancelled =
                    fe.cancelled || fe.is_sweep || cx.fingers.press_taken_away(fe.digit_id);
                if cancelled {
                    self.cancel_drag(cx);
                    return;
                }
                self.dragging = false;
                self.active_digit = None;
                let frac = self.frac_from_abs(cx, fe.abs.x);
                {
                    let mut snap = render_snapshot().write();
                    snap.connect_volume_dragging = false;
                    snap.connect_volume = frac;
                    snap.connect_volume_preview = frac;
                }
                self.draw_bg.progress = frac;
                self.draw_bg.dragging = 0.0;
                self.area.redraw(cx);
                cx.widget_action(self.uid, ConnectVolumeAction::Changed(frac));
            }
            _ => {}
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        let (palette, progress, dragging, muted) = {
            let snap = render_snapshot().read();
            let p = if snap.connect_volume_dragging {
                snap.connect_volume_preview
            } else {
                snap.connect_volume
            };
            (
                snap.palette,
                finite_unit(p),
                snap.connect_volume_dragging,
                snap.connect_muted,
            )
        };
        self.draw_bg.bar_mode = 0.0;
        self.draw_bg.progress = progress;
        self.draw_bg.dragging = if dragging { 1.0 } else { 0.0 };
        self.draw_bg.track_bg = srgba(0xffffff, 0.14);
        self.draw_bg.accent = if muted {
            palette.text_muted
        } else {
            palette.accent_primary
        };
        self.draw_bg.knob_color = palette.ivory;

        cx.begin_turtle(walk, self.layout);
        let rect = cx.turtle().rect();
        if rect.size.x > 0.0 && rect.size.y > 0.0 {
            self.draw_bg.draw_abs(cx, rect);
        }
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

const SLEEP_STRIP_BTNS: [(&[LiveId], Option<u64>); 5] = [
    (ids!(sleep_after), None),
    (ids!(sleep_15), Some(15)),
    (ids!(sleep_30), Some(30)),
    (ids!(sleep_45), Some(45)),
    (ids!(sleep_60), Some(60)),
];

const WELCOME_ACCENTS: [(&[LiveId], &str, u32); 6] = [
    (ids!(pick_accent_amber), "amber", 0xff6b2c),
    (ids!(pick_accent_gold), "gold", 0xffcc00),
    (ids!(pick_accent_crimson), "crimson", 0xff375f),
    (ids!(pick_accent_spotify), "spotify", 0x1ed760),
    (ids!(pick_accent_cyber), "cyber", 0x00d4ff),
    (ids!(pick_accent_amethyst), "amethyst", 0xa855f7),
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
                    draw_text.text_style: theme.font_regular{font_size: 11.0}
                }
                meta := Label{
                    width: Fit padding: 0
                    max_lines: 1 text_overflow: Ellipsis
                    align: Align{x: 1.0}
                    text: ""
                    draw_text.color: #xff6b2c
                    draw_text.text_style: theme.font_code{font_size: 8.25}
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
            draw_text.text_style: theme.font_code{font_size: 8.25}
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
            press_pad := mod.widgets.TouchPad{ press_feedback: false a11y_name: "Закрыть меню действий" }
        }

        track_actions_panel := RoundedView{
            width: Fill height: 520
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
                    cursor: MouseCursor.Hand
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
                    press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 2.5 a11y_name: "Открыть альбом трека" }
                }

                View{
                    width: Fill height: Fit flow: Down spacing: 2
                    btn_action_title := View{
                        width: Fill height: 28
                        flow: Overlay
                        align: Align{y: 0.5}
                        cursor: MouseCursor.Hand
                        action_title := Label{
                            width: Fill padding: 0
                            max_lines: 1 text_overflow: Ellipsis
                            text: "" draw_text.color: #xf3efe8
                            draw_text.text_style: theme.font_bold{font_size: 12.0}
                        }
                        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 6.0 a11y_name: "Открыть альбом трека" }
                    }
                    btn_action_artist := View{
                        width: Fill height: 26
                        flow: Overlay
                        align: Align{y: 0.5}
                        cursor: MouseCursor.Hand
                        action_artist := Label{
                            width: Fill padding: 0
                            max_lines: 1 text_overflow: Ellipsis
                            text: "" draw_text.color: #x9c9891
                            draw_text.text_style: theme.font_regular{font_size: 9.5}
                        }
                        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 6.0 a11y_name: "Открыть артиста" }
                    }
                }

                btn_actions_back := mod.widgets.HeaderIcon{
                    width: 48 height: 48
                    mod.widgets.IconClose{}
                    press_pad.a11y_name: "Закрыть меню действий"
                }
            }

            actions_header_div := SolidView{ width: Fill height: 1 draw_bg.color: #xffffff1c }

            actions_scroll := ScrollYView{
                width: Fill height: Fill
                flow: Down

                View{
                    width: Fill height: Fit
                    flow: Down spacing: 0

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
                    btn_go_artist := mod.widgets.SheetActionRow{
                        row_shell.row_body.icon +: { mod.widgets.IconArtist{} }
                        row_shell.row_body.label.text: "Перейти к артисту"
                        press_pad.a11y_name: "Перейти к артисту"
                    }
                    btn_go_album := mod.widgets.SheetActionRow{
                        row_shell.row_body.icon +: { mod.widgets.IconAlbum{} }
                        row_shell.row_body.label.text: "Перейти к альбому"
                        press_pad.a11y_name: "Перейти к альбому"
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
                    btn_track_uncensor := mod.widgets.SheetActionRow{
                        row_shell.row_body.icon +: { mod.widgets.IconSparkAmber{} }
                        row_shell.row_body.label.text: "Оригинал / Explicit версия"
                        press_pad.a11y_name: "Найти оригинальную или локальную версию трека"
                    }
                    btn_track_yt_versions := mod.widgets.SheetActionRow{
                        row_shell.row_body.icon +: { mod.widgets.IconSparkAmber{} }
                        row_shell.row_body.label.text: "Версии с YouTube"
                        press_pad.a11y_name: "Найти живые, ремикс и акустик версии на YouTube Music"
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
                draw_text.text_style: theme.font_regular{font_size: 9.5}
            }
        }
    }

    mod.widgets.WelcomeAccentDot = TabItem{
        width: Fill height: 48
        ring := RoundedView{
            width: 34 height: 34 align: Center padding: 0
            draw_bg.color: #x00000000
            draw_bg.border_radius: 8.5
            draw_bg.border_size: 2.0
            draw_bg.border_color: #x00000000
            dot := RoundedView{
                width: 24 height: 24
                draw_bg.color: #xff6b2c
                draw_bg.border_radius: 6.0
                draw_bg.border_size: 0.0
                draw_bg.border_color: #x00000000
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 12.0 }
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
                    left: mod.widgets.SAFE_INSET_PAD_LEFT + 18.0
                    right: mod.widgets.SAFE_INSET_PAD_RIGHT + 18.0
                    top: mod.widgets.SAFE_INSET_PAD_TOP + 2.0
                    bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 10.0
                }
                flow: Down spacing: 4
                align: Align{x: 0.5}

                View{
                    width: Fill height: 48
                    flow: Right align: Align{y: 0.5}
                    btn_auth_style := TabItem{
                        visible: false
                        width: Fit height: 48
                        content := View{
                            width: Fit height: Fill
                            padding: Inset{left: 2 right: 10}
                            flow: Right spacing: 6 align: Align{y: 0.5}
                            mod.widgets.IconBack{ width: 16 height: 16 }
                            label := Label{
                                padding: 0
                                text: "Стиль"
                                draw_text.color: #x9c9891
                                draw_text.text_style: theme.font_regular{font_size: 10.0}
                            }
                        }
                        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill a11y_name: "Выбрать стиль интерфейса" }
                    }
                    Filler{}
                    btn_auth_close := mod.widgets.HeaderIcon{
                        visible: false
                        width: 48 height: 48
                        mod.widgets.IconClose{}
                        press_pad.a11y_name: "Закрыть окно входа"
                    }
                }

                // Step 1: First-run interface & accent picker
                auth_welcome_step := View{
                    visible: false
                    width: Fill height: Fit
                    flow: Down spacing: 6
                    align: Align{x: 0.5}

                    welcome_emblem := View{
                        width: 48 height: 48
                        margin: Inset{top: 0 bottom: 0}
                        show_bg: true
                        draw_bg +: {
                            ring: #x111114
                            core: #xff6b2c
                            hole: #x08080a
                            pixel: fn() {
                                let p = (self.pos - vec2(0.5, 0.5)) * 2.0
                                let r = length(p)
                                let px = 2.0 / 48.0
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

                    welcome_title := Label{
                        width: Fill padding: 0
                        align: Align{x: 0.5}
                        text: "Выберите стиль Noctune"
                        draw_text.color: #xf3efe8
                        draw_text.text_style: theme.font_bold{font_size: 15.0}
                    }

                    welcome_desc := Label{
                        width: Fill padding: Inset{left: 4 right: 4 bottom: 2}
                        align: Align{x: 0.5}
                        max_lines: 2 text_overflow: Ellipsis
                        text: "Интерфейс и акцент всегда можно переключить позже в настройках."
                        draw_text.color: #x9c9891
                        draw_text.text_style: theme.font_regular{font_size: 8.5}
                    }

                    btn_pick_monolith := RoundedView{
                        width: Fill height: 60
                        flow: Overlay cursor: MouseCursor.Hand
                        draw_bg.color: #x111114
                        draw_bg.border_radius: 7.0
                        draw_bg.border_size: 1.5
                        draw_bg.border_color: #xff6b2c
                        body := View{
                            width: Fill height: Fill
                            padding: Inset{left: 12 right: 12 top: 8 bottom: 8}
                            flow: Right spacing: 12 align: Align{y: 0.5}

                            // Mini Monolith OLED preview swatch
                            preview_monolith := RoundedView{
                                width: 40 height: 52
                                padding: Inset{left: 5 right: 5 top: 6 bottom: 6}
                                flow: Down spacing: 4
                                draw_bg.color: #x08080a
                                draw_bg.border_radius: 4.0
                                draw_bg.border_size: 1.0
                                draw_bg.border_color: #xffffff1c
                                title_bar := RoundedView{ width: 18 height: 3 draw_bg.color: #xf3efe8 draw_bg.border_radius: 0.75 }
                                accent_bar := RoundedView{ width: Fill height: 2 draw_bg.color: #xff6b2c draw_bg.border_radius: 0.5 }
                                card_bg := RoundedView{ width: Fill height: 12 draw_bg.color: #x141418 draw_bg.border_radius: 2.0 }
                                Filler{}
                                dock_bg := RoundedView{ width: Fill height: 7 draw_bg.color: #xf3efe8 draw_bg.border_radius: 2.0 }
                            }

                            View{
                                width: Fill height: Fit flow: Down spacing: 2
                                View{
                                    width: Fill height: Fit flow: Right spacing: 8 align: Align{y: 0.5}
                                    title := Label{
                                        width: Fit padding: 0
                                        text: "Monolith"
                                        draw_text.color: #xf3efe8
                                        draw_text.text_style: theme.font_bold{font_size: 11.25}
                                    }
                                    badge := Label{
                                        visible: false
                                        width: Fit padding: 0
                                        text: "НОВЫЙ"
                                        draw_text.color: #xff6b2c
                                        draw_text.text_style: theme.font_code{font_size: 8.25}
                                    }
                                }
                                desc := Label{
                                    width: Fill padding: 0 max_lines: 2 text_overflow: Ellipsis
                                    text: "Чистый OLED, аналоговый янтарь, минимум шума и рамок"
                                    draw_text.color: #x9c9891
                                    draw_text.text_style: theme.font_regular{font_size: 8.75}
                                }
                            }

                            check := View{
                                visible: true width: 20 height: 20 align: Center
                                mod.widgets.IconCheck{}
                            }
                        }
                        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 7.0 a11y_name: "Выбрать стиль Monolith" }
                    }

                    btn_pick_liquid_glass := RoundedView{
                        width: Fill height: 60
                        flow: Overlay cursor: MouseCursor.Hand
                        draw_bg.color: #x13151c
                        draw_bg.border_radius: 7.0
                        draw_bg.border_size: 1.0
                        draw_bg.border_color: #xffffff26
                        body := View{
                            width: Fill height: Fill
                            padding: Inset{left: 12 right: 12 top: 8 bottom: 8}
                            flow: Right spacing: 12 align: Align{y: 0.5}

                            // Mini Liquid Glass preview swatch
                            preview_liquid_glass := RoundedView{
                                width: 40 height: 52
                                padding: Inset{left: 4 right: 4 top: 6 bottom: 4}
                                flow: Down spacing: 4
                                draw_bg.color: #x13151c
                                draw_bg.border_radius: 5.0
                                draw_bg.border_size: 1.0
                                draw_bg.border_color: #xffffff2a
                                title_bar := RoundedView{ width: 18 height: 3 draw_bg.color: #xf5f3ee draw_bg.border_radius: 0.75 }
                                accent_bar := RoundedView{ width: Fill height: 2.5 draw_bg.color: #xff6b2c draw_bg.border_radius: 0.5 }
                                card_bg := RoundedView{ width: Fill height: 11 draw_bg.color: #x202430 draw_bg.border_radius: 2.5 }
                                Filler{}
                                dock_bg := RoundedView{
                                    width: Fill height: 10
                                    draw_bg.color: #xffffff24
                                    draw_bg.border_radius: 4.5
                                    draw_bg.border_size: 0.5
                                    draw_bg.border_color: #xffffff36
                                }
                            }

                            View{
                                width: Fill height: Fit flow: Down spacing: 2
                                View{
                                    width: Fill height: Fit flow: Right spacing: 8 align: Align{y: 0.5}
                                    title := Label{
                                        width: Fit padding: 0
                                        text: "Жидкое стекло"
                                        draw_text.color: #xf5f3ee
                                        draw_text.text_style: theme.font_bold{font_size: 11.25}
                                    }
                                    badge := Label{
                                        width: Fit padding: 0
                                        text: "НОВЫЙ"
                                        draw_text.color: #xff6b2c
                                        draw_text.text_style: theme.font_code{font_size: 8.25}
                                    }
                                }
                                desc := Label{
                                    width: Fill padding: 0 max_lines: 2 text_overflow: Ellipsis
                                    text: "Плавающий стеклянный док и мягкие скруглённые панели"
                                    draw_text.color: #xc4c0ba
                                    draw_text.text_style: theme.font_regular{font_size: 8.75}
                                }
                            }

                            check := View{
                                visible: false width: 20 height: 20 align: Center
                                mod.widgets.IconCheck{}
                            }
                        }
                        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 7.0 a11y_name: "Выбрать стиль Жидкое стекло" }
                    }

                    btn_pick_classic := RoundedView{
                        width: Fill height: 60
                        flow: Overlay cursor: MouseCursor.Hand
                        draw_bg.color: #x111114
                        draw_bg.border_radius: 7.0
                        draw_bg.border_size: 1.0
                        draw_bg.border_color: #xffffff1c
                        body := View{
                            width: Fill height: Fill
                            padding: Inset{left: 12 right: 12 top: 8 bottom: 8}
                            flow: Right spacing: 12 align: Align{y: 0.5}

                            // Mini Classic preview swatch
                            preview_classic := RoundedView{
                                width: 40 height: 52
                                padding: Inset{left: 5 right: 5 top: 6 bottom: 6}
                                flow: Down spacing: 4
                                draw_bg.color: #x0b0c10
                                draw_bg.border_radius: 4.0
                                draw_bg.border_size: 1.0
                                draw_bg.border_color: #x2c2c38
                                title_bar := RoundedView{ width: 20 height: 3 draw_bg.color: #xffffff draw_bg.border_radius: 0.75 }
                                accent_bar := RoundedView{ width: Fill height: 10 draw_bg.color: #xffcc00 draw_bg.border_radius: 3.0 }
                                card_bg := RoundedView{ width: Fill height: 10 draw_bg.color: #x1e212b draw_bg.border_radius: 2.5 }
                                Filler{}
                                dock_bg := RoundedView{ width: Fill height: 6 draw_bg.color: #x232328 draw_bg.border_radius: 2.0 }
                            }

                            View{
                                width: Fill height: Fit flow: Down spacing: 2
                                title := Label{
                                    width: Fill padding: 0
                                    text: "Классический"
                                    draw_text.color: #xf3efe8
                                    draw_text.text_style: theme.font_bold{font_size: 11.25}
                                }
                                desc := Label{
                                    width: Fill padding: 0 max_lines: 2 text_overflow: Ellipsis
                                    text: "Привычный Noctune с контрастными карточками и золотым акцентом"
                                    draw_text.color: #x9c9891
                                    draw_text.text_style: theme.font_regular{font_size: 8.75}
                                }
                            }

                            check := View{
                                visible: false width: 20 height: 20 align: Center
                                mod.widgets.IconCheck{}
                            }
                        }
                        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 7.0 a11y_name: "Выбрать классический стиль" }
                    }

                    welcome_accent_kicker := Label{
                        width: Fill padding: Inset{top: 4 bottom: 0}
                        align: Align{x: 0.5}
                        text: "АКЦЕНТ"
                        draw_text.color: #x8a8680
                        draw_text.text_style: theme.font_code{font_size: 8.25}
                    }

                    View{
                        width: Fill height: 48
                        flow: Right spacing: 4 align: Align{y: 0.5}
                        pick_accent_amber := mod.widgets.WelcomeAccentDot{ ring.dot.draw_bg.color: #xff6b2c press_pad.a11y_name: "Акцент Янтарь" }
                        pick_accent_gold := mod.widgets.WelcomeAccentDot{ ring.dot.draw_bg.color: #xffcc00 press_pad.a11y_name: "Акцент Золото" }
                        pick_accent_crimson := mod.widgets.WelcomeAccentDot{ ring.dot.draw_bg.color: #xff375f press_pad.a11y_name: "Акцент Рубин" }
                        pick_accent_spotify := mod.widgets.WelcomeAccentDot{ ring.dot.draw_bg.color: #x1ed760 press_pad.a11y_name: "Акцент Изумруд" }
                        pick_accent_cyber := mod.widgets.WelcomeAccentDot{ ring.dot.draw_bg.color: #x00d4ff press_pad.a11y_name: "Акцент Кибер" }
                        pick_accent_amethyst := mod.widgets.WelcomeAccentDot{ ring.dot.draw_bg.color: #xa855f7 press_pad.a11y_name: "Акцент Аметист" }
                    }

                    btn_welcome_continue := IvoryBtn{
                        width: Fill height: 48
                        margin: Inset{top: 2}
                        content.label.text: "Продолжить"
                        press_pad.a11y_name: "Продолжить к входу"
                    }
                }

                // Step 2: M16 Yandex ID Device OAuth login screen
                auth_login_step := View{
                    visible: true
                    width: Fill height: Fit
                    flow: Down spacing: 12
                    align: Align{x: 0.5}

                    auth_emblem := View{
                        width: 84 height: 84
                        margin: Inset{top: 8 bottom: 4}
                        show_bg: true
                        draw_bg +: {
                            ring: #x111114
                            core: #xff6b2c
                            hole: #x08080a
                            pixel: fn() {
                                let p = (self.pos - vec2(0.5, 0.5)) * 2.0
                                let r = length(p)
                                let px = 2.0 / 84.0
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
                        draw_text.text_style: theme.font_bold{font_size: 24.0}
                    }

                    auth_kicker := Label{
                        width: Fill padding: 0
                        align: Align{x: 0.5}
                        text: "ЯНДЕКС МУЗЫКА · YOUTUBE MUSIC · FLAC · JAM"
                        draw_text.color: #x9c9891
                        draw_text.text_style: theme.font_code{font_size: 8.25}
                    }

                    auth_desc := Label{
                        width: Fill padding: Inset{left: 8 right: 8 top: 4 bottom: 4}
                        align: Align{x: 0.5}
                        text: "Войдите через Яндекс ID или переключитесь на YouTube Music без аккаунта Яндекса. Пароль остаётся у Яндекса."
                        draw_text.color: #x9c9891
                        draw_text.text_style: theme.font_regular{font_size: 10.5}
                    }

                    auth_code_card := RoundedView{
                        visible: false
                        width: Fill height: Fit
                        padding: Inset{left: 16 right: 16 top: 14 bottom: 12}
                        flow: Down spacing: 6
                        align: Align{x: 0.5}
                        draw_bg.color: #x111114
                        draw_bg.border_radius: 8.0
                        draw_bg.border_size: 1.0
                        draw_bg.border_color: #xffffff14

                        auth_code_tap := View{
                            width: Fill height: Fit
                            flow: Overlay cursor: MouseCursor.Hand
                            View{
                                width: Fill height: Fit
                                padding: Inset{top: 2 bottom: 4}
                                flow: Down spacing: 6
                                align: Align{x: 0.5}

                                auth_code_kicker := Label{
                                    width: Fill padding: 0
                                    align: Align{x: 0.5}
                                    text: "КОД ПОДТВЕРЖДЕНИЯ"
                                    draw_text.color: #x8a8680
                                    draw_text.text_style: theme.font_code{font_size: 8.25}
                                }

                                login_hint := Label{
                                    width: Fill padding: 0
                                    align: Align{x: 0.5}
                                    max_lines: 2 text_overflow: Ellipsis
                                    text: ""
                                    draw_text.color: #xff6b2c
                                    draw_text.text_style: theme.font_code{font_size: 18.0}
                                }

                                auth_code_status := Label{
                                    visible: false
                                    width: Fill padding: 0
                                    align: Align{x: 0.5}
                                    text: "Скопирован в буфер обмена"
                                    draw_text.color: #x38d9a9
                                    draw_text.text_style: theme.font_regular{font_size: 8.75}
                                }
                            }
                            press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 6.0 a11y_name: "Скопировать код подтверждения" }
                        }

                        btn_copy_code := MatteBtn{
                            visible: false
                            width: Fill height: 48
                            content.label.visible: false
                            content.label.text: ""
                            content +: {
                                flow: Right spacing: 8 align: Align{y: 0.5}
                                mod.widgets.IconCopy{ width: 16 height: 16 }
                                copy_label := Label{
                                    padding: 0
                                    text: "Скопировать код"
                                    draw_text.color: #xf3efe8
                                    draw_text.text_style: theme.font_bold{font_size: 10.25}
                                }
                            }
                            press_pad.a11y_name: "Скопировать код подтверждения"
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

                    btn_auth_yt_only := MatteBtn{
                        width: Fill height: 48
                        draw_bg.border_size: 1.0
                        draw_bg.border_color: #xffffff1c
                        content.label.text: "Только YouTube Music (без Яндекса)"
                        content.label.draw_text.text_style: theme.font_bold{font_size: 9.75}
                        press_pad.a11y_name: "Работать только с YouTube Music"
                    }

                    auth_error := Label{
                        width: Fill padding: 0
                        align: Align{x: 0.5}
                        text: ""
                        draw_text.color: #xf06a6a
                        draw_text.text_style: theme.font_regular{font_size: 9.5}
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
                                draw_text.text_style: theme.font_bold{font_size: 10.5}
                            }
                        }
                        press_pad := mod.widgets.TouchPad{
                            width: Fill height: Fill
                            a11y_name: "Открыть скачанные треки"
                        }
                    }

                    auth_footer := Label{
                        width: Fill padding: Inset{top: 10}
                        align: Align{x: 0.5}
                        text: "NOCTUNE · 0.9.5"
                        draw_text.color: #x8a8680
                        draw_text.text_style: theme.font_code{font_size: 8.25}
                    }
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
            press_pad := mod.widgets.TouchPad{ press_feedback: false a11y_name: "Закрыть выбор" }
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
                    draw_text.text_style: theme.font_bold{font_size: 12.75}
                }
                choice_hint := Note{}
                yt_input_box := RoundedView{
                    visible: false
                    width: Fill height: Fit
                    padding: Inset{left: 14 right: 14 top: 10 bottom: 12}
                    flow: Down spacing: 10
                    draw_bg.color: #x18181c
                    draw_bg.border_radius: 8.0
                    draw_bg.border_size: 0.0
                    draw_bg.border_color: #x00000000

                    yt_input_field := TextField{
                        height: 48
                        input.empty_text: "Введите значение…"
                    }
                    View{
                        width: Fill height: Fit
                        flow: Right spacing: 8
                        btn_yt_modal_paste := MatteBtn{
                            width: Fit height: 48
                            content.padding: Inset{left: 14 right: 14}
                            content.label.draw_text.text_style: theme.font_bold{font_size: 9.25}
                            content.label.text: "Вставить"
                            press_pad.a11y_name: "Вставить из буфера обмена"
                        }
                        btn_yt_modal_clear := MatteBtn{
                            width: Fit height: 48
                            content.padding: Inset{left: 14 right: 14}
                            content.label.draw_text.text_style: theme.font_bold{font_size: 9.25}
                            content.label.text: "Сбросить"
                            press_pad.a11y_name: "Очистить и сбросить"
                        }
                        btn_yt_modal_submit := IvoryBtn{
                            width: Fill height: 48
                            content.label.draw_text.text_style: theme.font_bold{font_size: 9.75}
                            content.label.text: "Сохранить"
                            press_pad.a11y_name: "Сохранить и применить"
                        }
                    }
                }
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
                width: Fill height: 24 flow: Overlay
                align: Align{x: 0.5 y: 0.5}
                RoundedView{width: 36 height: 3 draw_bg.color: #xffffff36 draw_bg.border_radius: 0.75}
                press_pad := mod.widgets.TouchPad{pull_player: true a11y_name: "Потяните вниз, чтобы закрыть"}
            }
        }
    }

    mod.widgets.ConnectVolumeBarBase = #(ConnectVolumeBar::register_widget(vm))
    mod.widgets.ConnectVolumeBar = set_type_default() do mod.widgets.ConnectVolumeBarBase{
        width: Fill
        height: 48.0
    }

    mod.widgets.ConnectSheet = View{
        visible: false
        width: Fill height: Fill
        flow: Down

        connect_scrim := SolidView{
            width: Fill height: Fill flow: Overlay
            draw_bg.color: #x00000000
            press_pad := mod.widgets.TouchPad{ press_feedback: false a11y_name: "Закрыть панель устройств" }
        }

        connect_panel := RoundedView{
            width: Fill height: 540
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

                View{
                    width: Fill height: 48
                    flow: Right spacing: 6 align: Align{y: 0.5}
                    btn_connect_back := mod.widgets.HeaderIcon{
                        visible: false
                        width: 48 height: 48
                        mod.widgets.IconBack{ width: 18 height: 18 }
                        press_pad.a11y_name: "Назад к устройствам"
                    }
                    connect_title := Label{
                        width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                        text: "Устройства"
                        draw_text.color: #xf3efe8
                        draw_text.text_style: theme.font_bold{font_size: 13.5}
                    }
                    connect_status_pill := RoundedView{
                        width: Fit height: 26
                        padding: Inset{left: 10 right: 10}
                        align: Center
                        draw_bg.color: #x18181c
                        draw_bg.border_radius: 6.5
                        draw_bg.border_size: 0.0
                        draw_bg.border_color: #x00000000
                        label := Label{
                            padding: 0 max_lines: 1 text_overflow: Ellipsis
                            text: "ВЫКЛ"
                            draw_text.color: #x9c9891
                            draw_text.text_style: theme.font_code{font_size: 8.25}
                        }
                    }
                    btn_connect_close := mod.widgets.HeaderIcon{
                        width: 48 height: 48
                        mod.widgets.IconClose{}
                        press_pad.a11y_name: "Закрыть панель устройств"
                    }
                }

                connect_header_div := SolidView{ width: Fill height: 1 draw_bg.color: #xffffff1c }

                connect_scroll := ScrollYView{
                    width: Fill height: Fill
                    flow: Down

                    View{
                        width: Fill height: Fit
                        flow: Down spacing: 10
                        padding: Inset{top: 8 bottom: 8}

                        connect_devices_view := View{
                            width: Fill height: Fit
                            flow: Down spacing: 10

                            connect_remote_banner := RoundedView{
                                visible: false
                                width: Fill height: Fit
                                padding: Inset{left: 12 right: 6 top: 4 bottom: 4}
                                flow: Right spacing: 8 align: Align{y: 0.5}
                                draw_bg.color: #x18181c
                                draw_bg.border_radius: 8.0
                                draw_bg.border_size: 1.0
                                draw_bg.border_color: #xff6b2c55
                                connect_remote_label := Label{
                                    width: Fill padding: 0
                                    max_lines: 2 text_overflow: Ellipsis
                                    text: ""
                                    draw_text.color: #xf3efe8
                                    draw_text.text_style: theme.font_regular{font_size: 9.5}
                                }
                                btn_connect_listen_here := IvoryBtn{
                                    width: Fit height: 48
                                    content.padding: Inset{left: 12 right: 12}
                                    content.label.draw_text.text_style: theme.font_bold{font_size: 9.25}
                                    content.label.text: "Слушать здесь"
                                    press_pad.a11y_name: "Слушать на этом устройстве"
                                }
                            }

                            connect_active_card := RoundedView{
                                width: Fill height: Fit
                                padding: Inset{left: 14 right: 14 top: 12 bottom: 10}
                                flow: Down spacing: 4
                                draw_bg.color: #x18181c
                                draw_bg.border_radius: 8.0
                                draw_bg.border_size: 0.0
                                draw_bg.border_color: #x00000000

                                connect_active_kicker := Label{
                                    width: Fill padding: 0
                                    text: "АКТИВНЫЙ ПЛЕЕР"
                                    draw_text.color: #x8a8680
                                    draw_text.text_style: theme.font_code{font_size: 8.25}
                                }
                                connect_active_name := Label{
                                    width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                                    text: "Это устройство"
                                    draw_text.color: #xf3efe8
                                    draw_text.text_style: theme.font_bold{font_size: 12.0}
                                }
                                connect_active_sub := Label{
                                    width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                                    text: "Локальное воспроизведение"
                                    draw_text.color: #x9c9891
                                    draw_text.text_style: theme.font_regular{font_size: 9.25}
                                }
                                View{
                                    width: Fill height: 48
                                    flow: Right spacing: 8 align: Align{y: 0.5}
                                    connect_vol_slider := mod.widgets.ConnectVolumeBar{
                                        width: Fill height: 48
                                    }
                                    btn_connect_mute := MatteBtn{
                                        width: Fit height: 48
                                        content.padding: Inset{left: 12 right: 12}
                                        content.label.draw_text.text_style: theme.font_bold{font_size: 9.25}
                                        content.label.text: "Звук"
                                        press_pad.a11y_name: "Выключить или включить звук"
                                    }
                                }
                            }

                            connect_devices_kicker := Label{
                                width: Fill padding: Inset{top: 2}
                                text: "УСТРОЙСТВА В КОМНАТЕ"
                                draw_text.color: #x8a8680
                                draw_text.text_style: theme.font_code{font_size: 8.25}
                            }

                            connect_dev_0 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_1 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_2 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_3 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_4 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_5 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_6 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_7 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_8 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_9 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_10 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_11 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_12 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_13 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_14 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_15 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }

                            connect_empty_note := Note{
                                padding: Inset{top: 2 bottom: 2}
                                max_lines: 3 text_overflow: Ellipsis
                                text: "Подключите второе устройство по QR или 8-значному коду для мгновенного переноса музыки."
                            }

                            btn_connect_open_pair := IvoryBtn{
                                width: Fill height: 48
                                content.label.draw_text.text_style: theme.font_bold{font_size: 10.0}
                                content.label.text: "Подключить устройство (QR / код)"
                                press_pad.a11y_name: "Подключить устройство по QR или коду"
                            }
                            btn_connect_open_settings := MatteBtn{
                                width: Fill height: 48
                                content.label.draw_text.text_style: theme.font_bold{font_size: 10.0}
                                content.label.text: "Настройки Noctune Connect"
                                press_pad.a11y_name: "Открыть настройки Noctune Connect"
                            }
                        }

                        connect_pair_view := View{
                            visible: false
                            width: Fill height: Fit
                            flow: Down spacing: 10

                            connect_pair_desc := Note{
                                max_lines: 3 text_overflow: Ellipsis
                                text: ""
                            }

                            connect_qr_box := RoundedView{
                                visible: false
                                width: Fill height: Fit
                                padding: Inset{left: 14 right: 14 top: 14 bottom: 14}
                                flow: Down spacing: 10 align: Align{x: 0.5}
                                draw_bg.color: #x18181c
                                draw_bg.border_radius: 8.0
                                draw_bg.border_size: 0.0
                                draw_bg.border_color: #x00000000

                                connect_qr_view := mod.widgets.QrCodeView{
                                    width: 220 height: 220
                                }
                                btn_connect_copy_qr := MatteBtn{
                                    width: Fill height: 48
                                    content.label.draw_text.text_style: theme.font_bold{font_size: 9.75}
                                    content.label.text: "Копировать ссылку подключения"
                                    press_pad.a11y_name: "Копировать ссылку подключения"
                                }
                            }

                            connect_code_box := RoundedView{
                                visible: false
                                width: Fill height: Fit
                                padding: Inset{left: 14 right: 14 top: 14 bottom: 14}
                                flow: Down spacing: 6 align: Align{x: 0.5}
                                draw_bg.color: #x18181c
                                draw_bg.border_radius: 8.0
                                draw_bg.border_size: 0.0
                                draw_bg.border_color: #x00000000

                                connect_spake2_code := Label{
                                    width: Fill padding: 0
                                    align: Align{x: 0.5}
                                    text: "—"
                                    draw_text.color: #xff6b2c
                                    draw_text.text_style: theme.font_code{font_size: 18.0}
                                }
                                connect_spake2_timer := Label{
                                    width: Fill padding: 0
                                    align: Align{x: 0.5}
                                    text: ""
                                    draw_text.color: #x9c9891
                                    draw_text.text_style: theme.font_regular{font_size: 9.0}
                                }
                                btn_connect_copy_code := MatteBtn{
                                    width: Fill height: 48
                                    content.label.draw_text.text_style: theme.font_bold{font_size: 9.75}
                                    content.label.text: "Копировать код"
                                    press_pad.a11y_name: "Копировать одноразовый код"
                                }
                            }

                            connect_input_box := RoundedView{
                                visible: false
                                width: Fill height: Fit
                                padding: Inset{left: 14 right: 14 top: 10 bottom: 12}
                                flow: Down spacing: 10
                                draw_bg.color: #x18181c
                                draw_bg.border_radius: 8.0
                                draw_bg.border_size: 0.0
                                draw_bg.border_color: #x00000000

                                connect_input_field := TextField{
                                    height: 48
                                    input.empty_text: "Код XXXX-XXXX или ссылка noctune-connect://..."
                                }
                                View{
                                    width: Fill height: Fit
                                    flow: Right spacing: 8
                                    btn_connect_paste := MatteBtn{
                                        width: Fit height: 48
                                        content.padding: Inset{left: 14 right: 14}
                                        content.label.draw_text.text_style: theme.font_bold{font_size: 9.5}
                                        content.label.text: "Вставить"
                                        press_pad.a11y_name: "Вставить из буфера обмена"
                                    }
                                    btn_connect_submit := IvoryBtn{
                                        width: Fill height: 48
                                        content.label.draw_text.text_style: theme.font_bold{font_size: 10.0}
                                        content.label.text: "Подключить"
                                        press_pad.a11y_name: "Подтвердить и применить"
                                    }
                                }
                            }

                            btn_connect_scan_qr := MatteBtn{
                                width: Fill height: 48
                                content.label.draw_text.text_style: theme.font_bold{font_size: 9.75}
                                content.label.text: "Сканировать QR камерой"
                                press_pad.a11y_name: "Сканировать QR-код Noctune Connect"
                            }
                            btn_connect_sync_derive := MatteBtn{
                                width: Fill height: 48
                                content.label.draw_text.text_style: theme.font_bold{font_size: 9.75}
                                content.label.text: "Подключить по ключу синхронизации"
                                press_pad.a11y_name: "Подключить комнату по ключу синхронизации"
                            }
                        }
                    }
                }
            }

            connect_grip := View{
                width: Fill height: 24 flow: Overlay
                align: Align{x: 0.5 y: 0.5}
                RoundedView{width: 36 height: 3 draw_bg.color: #xffffff36 draw_bg.border_radius: 0.75}
                press_pad := mod.widgets.TouchPad{pull_player: true a11y_name: "Потяните вниз, чтобы закрыть"}
            }
        }
    }
}

pub fn toast_bottom_margin(mini_player_visible: bool, now_playing_open: bool) -> f64 {
    if now_playing_open {
        0.0
    } else if mini_player_visible {
        148.0
    } else {
        82.0
    }
}

fn update_toast_placement(ui: &WidgetRef, cx: &mut Cx, state: &MobileState) {
    crate::screens::apply_toast_placement(ui, cx, state.now_playing_open);
}

fn refresh_liquid_glass_sheet_capture(ui: &WidgetRef, cx: &mut Cx, pane_id: &[LiveId]) {
    if crate::screens::is_liquid_glass(ui, cx) {
        use crate::widgets::NoctuneGlassPaneWidgetRefExt;
        let pane = ui.noctune_glass_pane(cx, pane_id);
        pane.clear_held_snapshot();
        if !pane.is_solid_mode() {
            makepad_widgets::gauss_view::arm_gauss_capture(cx);
        }
    }
}

pub(crate) fn compute_sheet_ime_lift(
    ime_height_dp: f64,
    sheet_height: f64,
    available_height: f64,
    has_text_input: bool,
) -> f64 {
    if !has_text_input || ime_height_dp <= 1.0 {
        return 0.0;
    }
    let max_lift = (available_height - sheet_height - 16.0).max(0.0);
    ime_height_dp.min(max_lift)
}

fn choice_ime_lift(ui: &WidgetRef, cx: &Cx, state: &MobileState, sheet_height: f64) -> f64 {
    let available = available_overlay_height(ui, cx, state);
    compute_sheet_ime_lift(
        state.ime_height_dp,
        sheet_height,
        available,
        state.yt_input_modal.is_some(),
    )
}

fn connect_ime_lift(ui: &WidgetRef, cx: &Cx, state: &MobileState, sheet_height: f64) -> f64 {
    let available = available_overlay_height(ui, cx, state);
    let has_input = matches!(
        state.connect.sheet_mode,
        ConnectSheetMode::JoinInput
            | ConnectSheetMode::EditDeviceName
            | ConnectSheetMode::EditPrivateUrl
    );
    compute_sheet_ime_lift(state.ime_height_dp, sheet_height, available, has_input)
}

pub(crate) fn show_toast(ui: &WidgetRef, cx: &mut Cx, state: &mut MobileState, msg: &str) {
    state.toast_ticks = 16;
    state.toast_message = Some(msg.to_owned());
    update_toast_placement(ui, cx, state);
    ui.label(cx, ids!(toast_label)).set_text(cx, msg);
    if crate::screens::is_liquid_glass(ui, cx) {
        refresh_liquid_glass_sheet_capture(ui, cx, ids!(toast_bar));
        ui.view(cx, ids!(toast_layer)).set_visible(cx, true);
    }
    crate::screens::set_panel_visible(ui, cx, ids!(toast_bar), true);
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
    crate::screens::set_panel_visible(ui, cx, ids!(toast_bar), false);
    if crate::screens::is_liquid_glass(ui, cx) {
        ui.view(cx, ids!(toast_layer)).set_visible(cx, false);
    }
    ui.redraw(cx);
}

pub(crate) fn tick_toast(ui: &WidgetRef, cx: &mut Cx, state: &mut MobileState) {
    if state.toast_ticks > 0 {
        state.toast_ticks -= 1;
        if state.toast_ticks == 0 {
            state.toast_message = None;
            state.pending_detail_load = None;
            crate::screens::set_panel_visible(ui, cx, ids!(toast_bar), false);
            if crate::screens::is_liquid_glass(ui, cx) {
                ui.view(cx, ids!(toast_layer)).set_visible(cx, false);
            }
            ui.redraw(cx);
        }
    }
}

fn apply_welcome_preview_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    let mono = ui.widget(cx, ids!(btn_pick_monolith.body.preview_monolith));
    tint_with_border(cx, mono.clone(), palette.bg_outer, palette.hairline_hi);
    tint(cx, mono.widget(cx, ids!(title_bar)), palette.ivory);
    tint(cx, mono.widget(cx, ids!(accent_bar)), palette.accent_primary);
    tint(cx, mono.widget(cx, ids!(card_bg)), palette.bg_card);
    tint(cx, mono.widget(cx, ids!(dock_bg)), palette.cta_bg);
    ui.label(cx, ids!(btn_pick_monolith.body.badge))
        .set_text_color(cx, palette.accent_primary);

    let lg = ui.widget(cx, ids!(btn_pick_liquid_glass.body.preview_liquid_glass));
    let lg_glass = palette.glass_palette();
    tint_with_border(cx, lg.clone(), palette.bg_island, palette.border_strong);
    tint(cx, lg.widget(cx, ids!(title_bar)), palette.text_primary);
    tint(cx, lg.widget(cx, ids!(accent_bar)), palette.accent_primary);
    tint(cx, lg.widget(cx, ids!(card_bg)), palette.bg_hover);
    tint_with_border(
        cx,
        lg.widget(cx, ids!(dock_bg)),
        lg_glass.active_pill_bg,
        lg_glass.rim_top,
    );
    ui.label(cx, ids!(btn_pick_liquid_glass.body.badge))
        .set_text_color(cx, palette.accent_primary);

    let classic = ui.widget(cx, ids!(btn_pick_classic.body.preview_classic));
    tint_with_border(cx, classic.clone(), palette.bg_outer, palette.border_subtle);
    tint(cx, classic.widget(cx, ids!(title_bar)), palette.text_primary);
    tint(cx, classic.widget(cx, ids!(accent_bar)), palette.accent_primary);
    tint(cx, classic.widget(cx, ids!(card_bg)), palette.bg_card);
    tint(cx, classic.widget(cx, ids!(dock_bg)), palette.bg_hover);
}

pub(crate) fn sync_auth_overlay(ui: &WidgetRef, cx: &mut Cx, state: &MobileState) {
    let vis = state.auth_visible;
    let pick = state.auth_pick_style;
    ui.view(cx, ids!(auth_overlay)).set_visible(cx, vis);
    if !vis {
        return;
    }
    ui.view(cx, ids!(auth_welcome_step)).set_visible(cx, pick);
    ui.view(cx, ids!(auth_login_step)).set_visible(cx, !pick);
    ui.view(cx, ids!(btn_auth_style)).set_visible(cx, !pick);
    ui.view(cx, ids!(btn_auth_close))
        .set_visible(cx, state.auth_dismissible || (state.local_access && !pick));

    let is_mono = state.interface == MobileInterface::Monolith;
    let is_lg = state.interface == MobileInterface::LiquidGlass;
    let is_classic = state.interface == MobileInterface::Classic;
    let p = state.palette;
    ui.view(cx, ids!(btn_pick_monolith.body.check))
        .set_visible(cx, is_mono);
    ui.view(cx, ids!(btn_pick_liquid_glass.body.check))
        .set_visible(cx, is_lg);
    ui.view(cx, ids!(btn_pick_classic.body.check))
        .set_visible(cx, is_classic);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_pick_monolith)),
        p.bg_card,
        if is_mono {
            p.accent_primary
        } else {
            p.hairline_hi
        },
    );
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_pick_liquid_glass)),
        p.bg_card,
        if is_lg {
            p.accent_primary
        } else {
            p.hairline_hi
        },
    );
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_pick_classic)),
        p.bg_card,
        if is_classic {
            p.accent_primary
        } else {
            p.hairline_hi
        },
    );

    for (dot_id, accent_id, hex) in WELCOME_ACCENTS {
        let selected = p.accent_id == accent_id;
        let dot_widget = ui.widget(cx, dot_id);
        tint_with_border(
            cx,
            dot_widget.widget(cx, ids!(ring)),
            Vec4f::default(),
            if selected { p.ivory } else { Vec4f::default() },
        );
        tint(cx, dot_widget.widget(cx, ids!(ring.dot)), srgb(hex));
    }
    apply_welcome_preview_palette(ui, cx, &p);

    let has_code = state.auth_code.is_some();
    let show_card = has_code || state.auth_busy;
    ui.view(cx, ids!(auth_code_card)).set_visible(cx, show_card);
    if let Some(ref code) = state.auth_code {
        let formatted = crate::login::format_display_code(code);
        ui.label(cx, ids!(login_hint)).set_text(cx, &formatted);
        ui.label(cx, ids!(auth_code_status)).set_text(
            cx,
            if state.auth_copied {
                "Код скопирован в буфер — просто нажмите «Вставить»"
            } else {
                "Нажмите на код, чтобы скопировать"
            },
        );
        ui.label(cx, ids!(auth_code_status)).set_visible(cx, true);
        ui.view(cx, ids!(btn_copy_code)).set_visible(cx, true);
    } else if state.auth_busy {
        ui.label(cx, ids!(login_hint))
            .set_text(cx, "Открываем Яндекс…");
        ui.label(cx, ids!(auth_code_status)).set_visible(cx, false);
        ui.view(cx, ids!(btn_copy_code)).set_visible(cx, false);
    } else {
        ui.label(cx, ids!(login_hint)).set_text(cx, "");
        ui.label(cx, ids!(auth_code_status)).set_visible(cx, false);
        ui.view(cx, ids!(btn_copy_code)).set_visible(cx, false);
    }

    ui.label(cx, ids!(btn_login.label)).set_text(
        cx,
        if state.auth_busy || has_code {
            "Отменить"
        } else {
            "Войти через Яндекс"
        },
    );
    ui.view(cx, ids!(btn_open_oauth))
        .set_visible(cx, state.confirm_url.is_some());
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_auth_yt_only)),
        p.bg_card,
        if !is_classic {
            p.hairline_hi
        } else {
            p.border_subtle
        },
    );
    ui.label(cx, ids!(btn_auth_yt_only.label)).set_text_color(
        cx,
        if !is_classic { p.ivory } else { p.text_primary },
    );
    ui.label(cx, ids!(auth_error))
        .set_text(cx, &state.auth_error);
    ui.view(cx, ids!(btn_local))
        .set_visible(cx, state.local_access);
    ui.view(cx, ids!(auth_local_div))
        .set_visible(cx, state.local_access);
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
    sync_auth_overlay(ui, cx, state);
    if state.interface == MobileInterface::LiquidGlass {
        let has_track = runtime::get_core()
            .map(|c| c.state.read().current_track.is_some())
            .unwrap_or_else(|| render_snapshot().read().current_track_id.is_some());
        crate::screens::sync_liquid_glass_chrome(ui, cx, state, has_track);
    }
    crate::screens::sync_route_stage_config(ui, cx, state);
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
    tracks: u32,
    end_ts: Option<i64>,
) {
    let after = tracks == 1;
    let status = if tracks > 1 {
        crate::state::plural_ru(tracks as usize, "трек", "трека", "треков")
    } else {
        sleep_status_label(after, end_ts)
    };
    if crate::screens::is_classic(ui, cx) {
        ui.label(cx, ids!(btn_sleep_menu.content.label))
            .set_text(cx, &format!("Таймер сна · {status}"));
        return;
    }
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
        .set_text(cx, &status);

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

pub(crate) struct TrackActionsViewData {
    guest: bool,
    removable: bool,
    saved: bool,
    liked: bool,
    show_uncensor: bool,
    show_yt_versions: bool,
    artist_count: usize,
    has_album: bool,
    artist_line: String,
    save_meta: String,
    unc_meta: &'static str,
    unc_is_local: bool,
    sleep_tracks: u32,
    sleep_end_ts: Option<i64>,
    current_cover: Option<std::path::PathBuf>,
}

fn track_is_saved(st: &noctune_core::PlayerUiState, track_id: &str) -> bool {
    st.offline_ids.contains(track_id) || st.offline_tracks.iter().any(|(t, _)| t.id == track_id)
}

impl TrackActionsViewData {
    pub(crate) fn from_state(
        st: &noctune_core::PlayerUiState,
        track: &Track,
        slot: Option<(usize, u64)>,
    ) -> Self {
        let provider_mode = st.settings.effective_provider_mode();
        let show_uncensor = !provider_mode.is_youtube_only() && !track.is_youtube();
        let show_yt_versions = provider_mode.uses_youtube();
        let guest = st.jam.role == JamRole::Guest;
        let removable = !guest && slot.is_some_and(|(i, _)| i != st.queue_index);
        let offline_bytes = st
            .offline_tracks
            .iter()
            .find(|(t, _)| t.id == track.id)
            .map(|(_, b)| *b);
        let saved = track_is_saved(st, &track.id);
        let liked = st.liked_ids.contains(&track.id);
        let is_current = st
            .current_track
            .as_ref()
            .is_some_and(|cur| cur.id == track.id);
        let unc_status = crate::uncensor_ui::track_uncensor_status(st, track);
        let unc_meta = if show_uncensor {
            unc_status.short_meta()
        } else {
            ""
        };
        let unc_is_local = show_uncensor
            && matches!(
                unc_status,
                crate::uncensor_ui::TrackUncensorStatus::LocalFile(_)
            );
        let base_artist = if is_current && !st.quality_badge.trim().is_empty() {
            format!(
                "{} · {}",
                track.artist_names(),
                crate::screens::player::format_np_quality(&st.quality_badge)
            )
        } else {
            track.artist_names()
        };
        let artist_line = if !unc_meta.is_empty() {
            format!("{base_artist} · {unc_meta}")
        } else {
            base_artist
        };
        let is_lossless_ym = !track.is_youtube()
            && !provider_mode.is_youtube_only()
            && st.settings.quality == AudioQuality::Lossless;
        let save_meta = if let Some(bytes) = offline_bytes {
            let mb = bytes as f64 / 1_048_576.0;
            if is_lossless_ym {
                format!("FLAC · {mb:.0} МБ")
            } else {
                format!("{mb:.0} МБ")
            }
        } else if is_lossless_ym {
            "FLAC".into()
        } else {
            String::new()
        };
        let current_cover = is_current.then(|| st.current_cover_path.clone()).flatten();
        let artist_count = crate::state::track_artist_targets(track).len();
        let has_album = crate::state::track_album_id(track).is_some();

        Self {
            guest,
            removable,
            saved,
            liked,
            show_uncensor,
            show_yt_versions,
            artist_count,
            has_album,
            artist_line,
            save_meta,
            unc_meta,
            unc_is_local,
            sleep_tracks: st.sleep_tracks_remaining(),
            sleep_end_ts: st.sleep_timer_end_ts,
            current_cover,
        }
    }
}

pub(crate) fn apply_track_actions_view_data(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    data: &TrackActionsViewData,
) {
    let palette = state.palette;
    let is_classic = crate::screens::is_classic(ui, cx);

    ui.view(cx, ids!(btn_send_jam)).set_visible(cx, data.guest);
    ui.view(cx, ids!(btn_next_up)).set_visible(cx, !data.guest);
    ui.view(cx, ids!(btn_append)).set_visible(cx, !data.guest);
    ui.view(cx, ids!(btn_track_wave))
        .set_visible(cx, !data.guest);
    ui.view(cx, ids!(btn_mix_now)).set_visible(cx, !data.guest);
    let show_go_artist = data.artist_count > 0;
    ui.view(cx, ids!(btn_go_artist))
        .set_visible(cx, show_go_artist);
    ui.label(cx, ids!(btn_go_artist.label)).set_text(
        cx,
        if data.artist_count > 1 {
            "Артисты…"
        } else {
            "Перейти к артисту"
        },
    );
    ui.view(cx, ids!(btn_go_album))
        .set_visible(cx, data.has_album);

    ui.label(cx, ids!(action_artist))
        .set_text(cx, &data.artist_line);

    ui.view(cx, ids!(btn_track_like)).set_visible(cx, true);
    ui.view(cx, ids!(btn_track_like.heart_off))
        .set_visible(cx, !data.liked);
    ui.view(cx, ids!(btn_track_like.heart_on))
        .set_visible(cx, data.liked);
    let like_lbl = ui.label(cx, ids!(btn_track_like.label));
    like_lbl.set_text(
        cx,
        if data.liked {
            "Убрать из избранного"
        } else {
            "В избранное"
        },
    );
    let neutral = if is_classic {
        palette.text_primary
    } else {
        palette.ivory
    };
    like_lbl.set_text_color(
        cx,
        if data.liked {
            palette.accent_primary
        } else {
            neutral
        },
    );

    ui.view(cx, ids!(btn_remove_entry))
        .set_visible(cx, data.removable);
    ui.label(cx, ids!(btn_save_track.label)).set_text(
        cx,
        if data.saved {
            if state.confirm_download_removal {
                "Точно удалить с телефона?"
            } else {
                "Удалить из загрузок"
            }
        } else {
            "Скачать для офлайна"
        },
    );
    if !is_classic {
        ui.label(cx, ids!(btn_save_track.meta))
            .set_text(cx, &data.save_meta);
    }
    ui.view(cx, ids!(btn_track_uncensor))
        .set_visible(cx, data.show_uncensor);
    if data.show_uncensor {
        if is_classic {
            let classic_unc_label = if data.unc_meta.is_empty() {
                "Оригинал / Explicit".to_owned()
            } else {
                format!("Оригинал / Explicit · {}", data.unc_meta)
            };
            ui.label(cx, ids!(btn_track_uncensor.label))
                .set_text(cx, &classic_unc_label);
        } else {
            ui.label(cx, ids!(btn_track_uncensor.label))
                .set_text(cx, "Оригинал / Explicit версия");
            ui.label(cx, ids!(btn_track_uncensor.meta))
                .set_text(cx, data.unc_meta);
            ui.label(cx, ids!(btn_track_uncensor.meta)).set_text_color(
                cx,
                if data.unc_is_local {
                    palette.mint
                } else {
                    palette.accent_primary
                },
            );
        }
    }

    ui.widget(cx, ids!(btn_track_yt_versions))
        .set_visible(cx, data.show_yt_versions);

    sync_sleep_strip(ui, cx, &palette, data.sleep_tracks, data.sleep_end_ts);
    apply_track_actions_geometry(
        ui,
        cx,
        state,
        data.guest,
        data.removable,
        data.show_uncensor,
        data.show_yt_versions,
        show_go_artist,
        data.has_album,
    );
}

fn reset_track_actions_scroll(
    ui: &WidgetRef,
    cx: &mut Cx,
    prev_track_id: Option<&str>,
    next_track_id: &str,
) {
    if prev_track_id != Some(next_track_id) {
        ui.view(cx, ids!(actions_scroll))
            .set_scroll_pos(cx, dvec2(0.0, 0.0));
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
    cx.set_key_focus(Area::Empty);
    cx.hide_text_ime();
    let prev_track_id = state
        .pending_track
        .as_ref()
        .map(|(prev, _)| prev.id.clone());
    reset_track_actions_scroll(ui, cx, prev_track_id.as_deref(), &track.id);

    state.confirm_download_removal = false;
    let data = {
        let st = core.state.read();
        TrackActionsViewData::from_state(&st, &track, slot)
    };

    ui.label(cx, ids!(action_title))
        .set_text(cx, &track.display_title());

    let cover_path = data.current_cover.clone().or_else(|| {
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
    let cover_img = ui.image(cx, ids!(action_cover_wrap.action_cover));
    if prev_track_id.as_deref() != Some(track.id.as_str()) {
        cover_img.set_texture(cx, None);
    }
    let started = cover_path
        .as_deref()
        .is_some_and(|p| cover_img.load_image_file_in_background(cx, p).is_ok());
    if !started {
        cover_img.set_texture(cx, None);
    }
    let has_tex = started && cover_img.has_texture();
    ui.view(cx, ids!(action_cover_wrap.placeholder))
        .set_visible(cx, !has_tex);
    ui.widget(cx, ids!(action_cover_wrap.action_cover))
        .set_visible(cx, started);

    apply_track_actions_view_data(ui, cx, state, &data);

    state.pending_track = Some((track, slot));
    refresh_liquid_glass_sheet_capture(ui, cx, ids!(track_actions_panel));
    ui.view(cx, ids!(track_actions)).set_visible(cx, true);
    crate::screens::sync_route_stage_config(ui, cx, state);
    ui.redraw(cx);
}

fn available_overlay_height(ui: &WidgetRef, cx: &Cx, state: &MobileState) -> f64 {
    let surface = if state.now_playing_open {
        ids!(now_playing_overlay)
    } else {
        ids!(shell_view)
    };
    let screen_h = cx.display_context.screen_size.y;
    let top_inset = cx.display_context.safe_area_insets.top;
    if screen_h > 1.0 {
        (screen_h - top_inset).max(1.0)
    } else {
        let area_h = ui.widget(cx, surface).area().rect(cx).size.y;
        if area_h > 1.0 { area_h } else { 680.0 }
    }
}

pub(crate) fn compute_track_actions_height(
    is_classic: bool,
    guest: bool,
    removable: bool,
    show_uncensor: bool,
    show_yt_versions: bool,
    show_go_artist: bool,
    show_go_album: bool,
    bottom_pad: f64,
    available: f64,
) -> f64 {
    let wanted = if is_classic {
        // top(20) + title/artist(~76) + spacing(20) + buttons(50 + 8 each) + back(48) + bottom_pad
        let btn_count = if guest { 1usize } else { 2usize }
            + 3 // track_like + save_track + sleep_menu
            + usize::from(show_go_artist)
            + usize::from(show_go_album)
            + usize::from(show_uncensor)
            + usize::from(show_yt_versions)
            + usize::from(removable);
        20.0 + 76.0 + 20.0 + btn_count as f64 * 58.0 + 48.0 + bottom_pad
    } else {
        // top(8) + handle(12) + header(68) + div(1) + rows(48 each) + sleep_strip(54) + bottom_pad
        let row_count = if guest { 1usize } else { 4usize }
            + 3 // track_like + save_track + sleep_menu
            + usize::from(show_go_artist)
            + usize::from(show_go_album)
            + usize::from(show_uncensor)
            + usize::from(show_yt_versions)
            + usize::from(removable);
        8.0 + 12.0 + 68.0 + 1.0 + row_count as f64 * 48.0 + 54.0 + bottom_pad
    };
    let max_h = (available - 24.0).max(160.0).min(available.max(160.0));
    wanted.min(max_h)
}

#[allow(clippy::too_many_arguments)]
fn apply_track_actions_geometry(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    guest: bool,
    removable: bool,
    show_uncensor: bool,
    show_yt_versions: bool,
    show_go_artist: bool,
    show_go_album: bool,
) {
    let available = available_overlay_height(ui, cx, state);
    let panel = ui.widget(cx, ids!(track_actions_panel));
    let mut walk = panel.walk(cx);
    let avail_for_panel = (available - walk.margin.bottom.max(0.0)).max(160.0);
    let bottom_pad = crate::screens::panel_bottom_padding(ui, cx, ids!(track_actions_panel))
        .unwrap_or(10.0);
    let is_classic = crate::screens::is_classic(ui, cx);
    let height = compute_track_actions_height(
        is_classic,
        guest,
        removable,
        show_uncensor,
        show_yt_versions,
        show_go_artist,
        show_go_album,
        bottom_pad,
        avail_for_panel,
    );
    walk.height = Size::Fixed(height);
    crate::screens::set_panel_walk(ui, cx, ids!(track_actions_panel), walk);
}

pub(crate) fn close_track_actions(ui: &WidgetRef, cx: &mut Cx, state: &mut MobileState) {
    state.pending_track = None;
    state.confirm_download_removal = false;
    ui.view(cx, ids!(track_actions)).set_visible(cx, false);
    crate::screens::sync_route_stage_config(ui, cx, state);
    ui.redraw(cx);
}

fn place_sheet(ui: &WidgetRef, cx: &mut Cx, offset: f64, scrim_alpha: f32, ime_lift: f64) {
    let panel = ui.widget(cx, ids!(choice_panel));
    let mut walk = panel.walk(cx);
    walk.margin.top = offset;
    walk.margin.bottom = ime_lift - offset;
    crate::screens::set_panel_walk(ui, cx, ids!(choice_panel), walk);

    if crate::screens::is_liquid_glass(ui, cx) {
        let lg_alpha = (scrim_alpha * (0.42 / SHEET_SCRIM_MAX_ALPHA)).clamp(0.0, 0.42);
        let scrim_col = vec4f(0.0, 0.0, 0.0, lg_alpha);
        tint(cx, ui.widget(cx, ids!(choice_sheet)), scrim_col);
    } else {
        tint(
            cx,
            ui.widget(cx, ids!(choice_scrim)),
            vec4f(0.031, 0.031, 0.039, scrim_alpha),
        );
    }
    ui.redraw(cx);
}

fn estimate_extra_hint_height(hint: &str, panel_width: f64) -> f64 {
    let chars = hint.chars().count();
    if chars == 0 {
        return 0.0;
    }
    let usable_w = (panel_width - 40.0).max(220.0);
    // Conservative estimate for 9.5pt Cyrillic prose (~6.6dp per char -> ~33 chars on 320px phone).
    let chars_per_line = (usable_w / 6.8).max(24.0);
    let est_lines = (chars as f64 / chars_per_line).ceil() as usize;
    let extra_lines = est_lines.saturating_sub(2);
    (extra_lines as f64 * 18.0).min(180.0)
}

fn choice_sheet_height(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    count: usize,
    hint: &str,
) -> f64 {
    let available = available_overlay_height(ui, cx, state);
    let screen_w = cx.display_context.screen_size.x;
    let panel_width = if screen_w > 1.0 { screen_w } else { 360.0 };
    // The system navigation inset belongs below the cancel button. Excluding
    // it from the list budget keeps the last option fully tappable.
    let inset = crate::screens::panel_bottom_padding(ui, cx, ids!(choice_panel))
        .map_or(0.0, |b| (b - 12.0).max(0.0));
    let item_height = if render_snapshot()
        .read()
        .choice_entries
        .iter()
        .any(|row| matches!(row.value, ChoiceValue::Interface(_)))
    {
        92.0
    } else {
        56.0
    };
    let has_hint = !hint.is_empty();
    let extra_hint = estimate_extra_hint_height(hint, panel_width);
    let cap = (available - inset - 24.0).clamp(190.0, 640.0);
    if state.yt_input_modal.is_some() {
        let base = if crate::screens::is_classic(ui, cx) {
            340.0
        } else {
            304.0
        };
        return (base + extra_hint).min(cap) + inset;
    }
    let base = sheet_target_height_with_item_height(count, item_height, has_hint, available - inset);
    (base + extra_hint).min(cap) + inset
}

fn apply_open_choice_geometry(ui: &WidgetRef, cx: &mut Cx, state: &MobileState, height: f64) {
    let panel = ui.widget(cx, ids!(choice_panel));
    let mut walk = panel.walk(cx);
    walk.height = Size::Fixed(height);
    crate::screens::set_panel_walk(ui, cx, ids!(choice_panel), walk);

    let (offset, scrim_alpha) = match state.sheet_motion.as_ref() {
        Some(motion) => (motion.offset(), motion.scrim_alpha()),
        None => (0.0, SHEET_SCRIM_MAX_ALPHA),
    };
    let lift = choice_ime_lift(ui, cx, state, height);
    place_sheet(ui, cx, offset, scrim_alpha, lift);
}

pub(crate) fn resync_open_choice(ui: &WidgetRef, cx: &mut Cx, state: &mut MobileState) {
    if !state.choice_open {
        return;
    }
    let count = render_snapshot().read().choice_entries.len();
    let hint_text = ui.label(cx, ids!(choice_hint)).text();
    let has_hint = !hint_text.is_empty();
    let height = choice_sheet_height(ui, cx, state, count, &hint_text);
    state.choice_height = height;
    if let Some(motion) = state.sheet_motion.as_mut() {
        motion.height = height.max(0.0);
        motion.current_offset = motion.current_offset.clamp(0.0, motion.height);
    }
    ui.label(cx, ids!(choice_hint)).set_visible(cx, has_hint);
    refresh_liquid_glass_sheet_capture(ui, cx, ids!(choice_panel));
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

    state.yt_input_modal = None;
    ui.view(cx, ids!(yt_input_box)).set_visible(cx, false);
    ui.widget(cx, ids!(choice_list)).set_visible(cx, true);

    let height = choice_sheet_height(ui, cx, state, count, hint);

    state.choice_open = true;
    state.choice_height = height;
    ui.label(cx, ids!(choice_title)).set_text(cx, title);
    ui.label(cx, ids!(choice_hint)).set_text(cx, hint);
    ui.label(cx, ids!(choice_hint))
        .set_visible(cx, !hint.is_empty());

    let panel = ui.widget(cx, ids!(choice_panel));
    let mut walk = panel.walk(cx);
    walk.height = Size::Fixed(height);
    crate::screens::set_panel_walk(ui, cx, ids!(choice_panel), walk);

    refresh_liquid_glass_sheet_capture(ui, cx, ids!(choice_panel));
    ui.view(cx, ids!(choice_sheet)).set_visible(cx, true);
    let list = ui.portal_list(cx, ids!(choice_list.list));
    list.stop_scrolling();
    list.set_first_id_and_scroll(current.saturating_sub(2), 0.0);

    let reduce_motion = render_snapshot().read().reduce_motion;
    let motion = SheetMotion::open(height, reduce_motion);
    let lift = choice_ime_lift(ui, cx, state, height);
    place_sheet(ui, cx, motion.offset(), motion.scrim_alpha(), lift);
    if motion.is_finished() {
        state.sheet_motion = None;
        driver.frame = None;
        driver.last_time = None;
    } else {
        state.sheet_motion = Some(motion);
        driver.last_time = None;
        driver.frame = Some(cx.new_next_frame());
    }
    crate::screens::sync_route_stage_config(ui, cx, state);
}

pub(crate) fn set_yt_input_text(ui: &WidgetRef, cx: &mut Cx, text: &str) {
    ui.text_input(cx, ids!(yt_input_field.input))
        .set_text(cx, text);
}

pub(crate) fn yt_input_text(ui: &WidgetRef, cx: &Cx) -> String {
    ui.text_input(cx, ids!(yt_input_field.input))
        .text()
        .trim()
        .to_owned()
}

pub(crate) fn open_yt_input_sheet(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    driver: &mut SheetDriver,
    kind: YtInputModalKind,
    initial_text: &str,
) {
    let (title, hint, placeholder, submit_txt, clear_txt, show_clear) = match kind {
        YtInputModalKind::Proxy => (
            "Прокси для YouTube Music",
            "Укажите socks5://host:port или http://host:port",
            "socks5://127.0.0.1:1080",
            "Сохранить",
            "Без прокси",
            true,
        ),
        YtInputModalKind::Cookie => (
            "Аккаунт YouTube (Cookie)",
            "Вставьте заголовок Cookie с music.youtube.com для персональной ленты и истории",
            "SAPISID=...; __Secure-3PAPISID=...",
            "Сохранить",
            "Выйти",
            true,
        ),
        YtInputModalKind::ImportPlaylist => (
            "Импорт плейлиста YouTube",
            "Вставьте ссылку https://music.youtube.com/playlist?list=... или ID плейлиста",
            "https://music.youtube.com/playlist?list=...",
            "Импортировать",
            "Сбросить",
            false,
        ),
    };
    let already_open =
        state.choice_open && !state.sheet_motion.as_ref().is_some_and(|m| m.closing);
    let was_input_modal = state.yt_input_modal.is_some();
    if !already_open || !was_input_modal {
        cx.set_key_focus(Area::Empty);
        cx.hide_text_ime();
    }
    state.yt_input_modal = Some(kind);
    state.choice_open = true;
    render_snapshot().write().choice_entries = Arc::new(Vec::new());
    ui.label(cx, ids!(choice_title)).set_text(cx, title);
    ui.label(cx, ids!(choice_hint)).set_text(cx, hint);
    ui.label(cx, ids!(choice_hint)).set_visible(cx, true);
    ui.view(cx, ids!(yt_input_box)).set_visible(cx, true);
    ui.widget(cx, ids!(choice_list)).set_visible(cx, false);
    ui.view(cx, ids!(btn_yt_modal_clear))
        .set_visible(cx, show_clear);
    ui.label(cx, ids!(btn_yt_modal_clear.label))
        .set_text(cx, clear_txt);
    ui.label(cx, ids!(btn_yt_modal_submit.label))
        .set_text(cx, submit_txt);
    let mut ti_w = ui.widget(cx, ids!(yt_input_field.input));
    script_apply_eval!(cx, ti_w, {
        empty_text: #(placeholder)
    });
    set_yt_input_text(ui, cx, initial_text);

    let height = choice_sheet_height(ui, cx, state, 0, hint);
    state.choice_height = height;
    refresh_liquid_glass_sheet_capture(ui, cx, ids!(choice_panel));
    ui.view(cx, ids!(choice_sheet)).set_visible(cx, true);

    if !already_open {
        let reduce_motion = render_snapshot().read().reduce_motion;
        let motion = SheetMotion::open(height, reduce_motion);
        let lift = choice_ime_lift(ui, cx, state, height);
        place_sheet(ui, cx, motion.offset(), motion.scrim_alpha(), lift);
        if motion.is_finished() {
            state.sheet_motion = None;
            driver.frame = None;
            driver.last_time = None;
        } else {
            state.sheet_motion = Some(motion);
            driver.last_time = None;
            driver.frame = Some(cx.new_next_frame());
        }
    } else {
        if let Some(motion) = state.sheet_motion.as_mut() {
            motion.height = height.max(0.0);
            motion.current_offset = motion.current_offset.clamp(0.0, motion.height);
        }
        apply_open_choice_geometry(ui, cx, state, height);
    }
    crate::screens::sync_route_stage_config(ui, cx, state);
}

pub(crate) fn build_yt_versions_choices(
    track: &Track,
    versions: &[YtTrack],
) -> (String, String, Vec<ChoiceEntry>) {
    let title = format!("Версии с YouTube: {}", track.display_title());
    let hint = if versions.is_empty() {
        "Версии не найдены".to_owned()
    } else {
        format!(
            "{} · выберите версию",
            plural_ru(versions.len(), "вариант", "варианта", "вариантов")
        )
    };
    let options = versions
        .iter()
        .enumerate()
        .map(|(idx, v)| {
            let cat = v.category.label_ru();
            let dur = fmt_time(v.duration_secs.unwrap_or(0) as f64);
            let artists = if v.artists.is_empty() {
                String::new()
            } else {
                format!(" — {}", v.artist_names())
            };
            let label = format!("[{cat}] {}{artists} ({dur})", v.title);
            ChoiceEntry::new(ChoiceValue::YtVersionSelect(idx), label, false)
        })
        .collect();
    (title, hint, options)
}

pub(crate) fn build_yt_version_actions(
    base_track: &Track,
    pinned_video: Option<&str>,
    idx: usize,
    yt: &YtTrack,
) -> (String, String, Vec<ChoiceEntry>) {
    let title = yt.title.clone();
    let hint = format!(
        "{} · {}",
        yt.category.label_ru(),
        if yt.artists.is_empty() {
            "YouTube Music".to_owned()
        } else {
            yt.artist_names()
        }
    );
    let is_pinned = pinned_video == Some(yt.video_id.as_str());
    let mut options = vec![
        ChoiceEntry::new(ChoiceValue::YtVersionPlay(idx), "Слушать сейчас", false),
        ChoiceEntry::new(ChoiceValue::YtVersionQueue(idx), "Играть следующим", false),
        ChoiceEntry::new(
            ChoiceValue::YtVersionQueueTail(idx),
            "В конец очереди",
            false,
        ),
    ];
    if !base_track.is_youtube() {
        if is_pinned {
            options.push(ChoiceEntry::new(
                ChoiceValue::YtVersionUnpin(base_track.id.clone()),
                "Открепить версию с YouTube",
                true,
            ));
        } else {
            options.push(ChoiceEntry::new(
                ChoiceValue::YtVersionPin(idx),
                "Закрепить как версию трека",
                false,
            ));
        }
    }
    (title, hint, options)
}

pub(crate) fn close_choices(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    driver: &mut SheetDriver,
) {
    state.sheet_motion = None;
    driver.frame = None;
    driver.last_time = None;
    state.choice_open = false;
    state.yt_input_modal = None;
    ui.view(cx, ids!(yt_input_box)).set_visible(cx, false);
    ui.widget(cx, ids!(choice_list)).set_visible(cx, true);
    place_sheet(ui, cx, 0.0, 0.0, 0.0);
    ui.view(cx, ids!(choice_sheet)).set_visible(cx, false);
    render_snapshot().write().choice_entries = Arc::new(Vec::new());
    crate::screens::sync_route_stage_config(ui, cx, state);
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
        let lift = choice_ime_lift(ui, cx, state, state.choice_height);
        place_sheet(ui, cx, motion.offset(), motion.scrim_alpha(), lift);
        state.sheet_motion = Some(motion);
        driver.last_time = None;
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
    if driver.frame.is_some_and(|f| ne.set.contains(&f)) {
        driver.frame = None;
        if let Some(motion) = state.sheet_motion.as_mut() {
            let dt = frame_dt(&mut driver.last_time, ne.time);
            let still_running = motion.advance(dt);
            let offset = motion.offset();
            let scrim = motion.scrim_alpha();
            let closing = motion.closing;
            let lift = choice_ime_lift(ui, cx, state, state.choice_height);
            if still_running {
                place_sheet(ui, cx, offset, scrim, lift);
                driver.frame = Some(cx.new_next_frame());
            } else if closing {
                close_choices(ui, cx, state, driver);
            } else {
                state.sheet_motion = None;
                driver.last_time = None;
                place_sheet(ui, cx, 0.0, scrim, lift);
            }
        } else {
            driver.last_time = None;
        }
    }
    if driver.connect_frame.is_some_and(|f| ne.set.contains(&f)) {
        driver.connect_frame = None;
        if let Some(motion) = state.connect.sheet_motion.as_mut() {
            let dt = frame_dt(&mut driver.connect_last_time, ne.time);
            let still_running = motion.advance(dt);
            let offset = motion.offset();
            let scrim = motion.scrim_alpha();
            let closing = motion.closing;
            let lift = connect_ime_lift(ui, cx, state, state.connect.sheet_height);
            if still_running {
                place_connect_sheet(ui, cx, offset, scrim, lift);
                driver.connect_frame = Some(cx.new_next_frame());
            } else if closing {
                close_connect_sheet(ui, cx, state, driver);
            } else {
                state.connect.sheet_motion = None;
                driver.connect_last_time = None;
                place_connect_sheet(ui, cx, 0.0, scrim, lift);
            }
        } else {
            driver.connect_last_time = None;
        }
    }
}

fn place_connect_sheet(
    ui: &WidgetRef,
    cx: &mut Cx,
    offset: f64,
    scrim_alpha: f32,
    ime_lift: f64,
) {
    let panel = ui.widget(cx, ids!(connect_panel));
    let mut walk = panel.walk(cx);
    walk.margin.top = offset;
    walk.margin.bottom = ime_lift - offset;
    crate::screens::set_panel_walk(ui, cx, ids!(connect_panel), walk);

    if crate::screens::is_liquid_glass(ui, cx) {
        let lg_alpha = (scrim_alpha * (0.42 / SHEET_SCRIM_MAX_ALPHA)).clamp(0.0, 0.42);
        let scrim_col = vec4f(0.0, 0.0, 0.0, lg_alpha);
        tint(cx, ui.widget(cx, ids!(connect_sheet)), scrim_col);
    } else {
        tint(
            cx,
            ui.widget(cx, ids!(connect_scrim)),
            vec4f(0.031, 0.031, 0.039, scrim_alpha),
        );
    }
    ui.redraw(cx);
}

fn connect_sheet_height(ui: &WidgetRef, cx: &Cx, state: &MobileState) -> f64 {
    let available = available_overlay_height(ui, cx, state);
    let inset = crate::screens::panel_bottom_padding(ui, cx, ids!(connect_panel))
        .map_or(0.0, |b| (b - 12.0).max(0.0));
    let wanted = match state.connect.sheet_mode {
        ConnectSheetMode::Devices => {
            let dev_rows = state.connect.devices.len().clamp(1, 6) as f64;
            let remote_extra = if state.connect.is_remote { 58.0 } else { 0.0 };
            408.0 + remote_extra + dev_rows * 52.0
        }
        ConnectSheetMode::ShowQr | ConnectSheetMode::CreateCode => 490.0,
        ConnectSheetMode::JoinInput
        | ConnectSheetMode::EditDeviceName
        | ConnectSheetMode::EditPrivateUrl => 420.0,
    };
    let cap = (available - inset - 24.0).clamp(320.0, 660.0);
    wanted.min(cap) + inset
}

fn apply_open_connect_geometry(ui: &WidgetRef, cx: &mut Cx, state: &MobileState, height: f64) {
    let panel = ui.widget(cx, ids!(connect_panel));
    let mut walk = panel.walk(cx);
    walk.height = Size::Fixed(height);
    crate::screens::set_panel_walk(ui, cx, ids!(connect_panel), walk);

    let (offset, scrim_alpha) = match state.connect.sheet_motion.as_ref() {
        Some(motion) => (motion.offset(), motion.scrim_alpha()),
        None => (0.0, SHEET_SCRIM_MAX_ALPHA),
    };
    let lift = connect_ime_lift(ui, cx, state, height);
    place_connect_sheet(ui, cx, offset, scrim_alpha, lift);
}

pub(crate) fn set_connect_input_text(ui: &WidgetRef, cx: &mut Cx, text: &str) {
    ui.text_input(cx, ids!(connect_input_field.input))
        .set_text(cx, text);
}

pub(crate) fn connect_input_text(ui: &WidgetRef, cx: &Cx) -> String {
    ui.text_input(cx, ids!(connect_input_field.input))
        .text()
        .trim()
        .to_owned()
}

fn apply_connect_input_placeholder(ui: &WidgetRef, cx: &mut Cx, mode: ConnectSheetMode) {
    let placeholder = match mode {
        ConnectSheetMode::JoinInput => "Код XXXX-XXXX или ссылка noctune-connect://...",
        ConnectSheetMode::EditDeviceName => "Название устройства",
        ConnectSheetMode::EditPrivateUrl => "https://relay.example.com",
        _ => return,
    };
    let mut ti_w = ui.widget(cx, ids!(connect_input_field.input));
    script_apply_eval!(cx, ti_w, {
        empty_text: #(placeholder)
    });
}

pub(crate) fn open_connect_sheet(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    driver: &mut SheetDriver,
    mode: ConnectSheetMode,
    core: Option<&PlayerCore>,
) {
    let already_open = state.connect.sheet_open;
    state.connect.sheet_mode = mode;
    match mode {
        ConnectSheetMode::JoinInput => {
            state.connect.active_input.clear();
            set_connect_input_text(ui, cx, "");
            apply_connect_input_placeholder(ui, cx, mode);
        }
        ConnectSheetMode::EditDeviceName => {
            let cur = state.connect.config.device_name.clone();
            state.connect.active_input = cur.clone();
            set_connect_input_text(ui, cx, &cur);
            apply_connect_input_placeholder(ui, cx, mode);
        }
        ConnectSheetMode::EditPrivateUrl => {
            let cur = state.connect.config.private_relay_url.clone();
            state.connect.active_input = cur.clone();
            set_connect_input_text(ui, cx, &cur);
            apply_connect_input_placeholder(ui, cx, mode);
        }
        ConnectSheetMode::Devices
        | ConnectSheetMode::ShowQr
        | ConnectSheetMode::CreateCode => {}
    }

    let height = connect_sheet_height(ui, cx, state);
    state.connect.sheet_open = true;
    state.connect.sheet_height = height;
    ui.view(cx, ids!(connect_scroll))
        .set_scroll_pos(cx, dvec2(0.0, 0.0));
    sync_connect_sheet(ui, cx, state, core);

    if !already_open {
        refresh_liquid_glass_sheet_capture(ui, cx, ids!(connect_panel));
        cx.set_key_focus(Area::Empty);
        cx.hide_text_ime();
        let reduce_motion = render_snapshot().read().reduce_motion;
        let motion = SheetMotion::open(height, reduce_motion);
        let lift = connect_ime_lift(ui, cx, state, height);
        place_connect_sheet(ui, cx, motion.offset(), motion.scrim_alpha(), lift);
        if motion.is_finished() {
            state.connect.sheet_motion = None;
            driver.connect_frame = None;
            driver.connect_last_time = None;
        } else {
            state.connect.sheet_motion = Some(motion);
            driver.connect_last_time = None;
            driver.connect_frame = Some(cx.new_next_frame());
        }
    } else {
        apply_open_connect_geometry(ui, cx, state, height);
    }
    crate::screens::sync_route_stage_config(ui, cx, state);
}

pub(crate) fn resync_open_connect(ui: &WidgetRef, cx: &mut Cx, state: &mut MobileState) {
    if !state.connect.sheet_open {
        return;
    }
    let height = connect_sheet_height(ui, cx, state);
    state.connect.sheet_height = height;
    if let Some(motion) = state.connect.sheet_motion.as_mut() {
        motion.height = height.max(0.0);
        motion.current_offset = motion.current_offset.clamp(0.0, motion.height);
    }
    refresh_liquid_glass_sheet_capture(ui, cx, ids!(connect_panel));
    ui.view(cx, ids!(connect_sheet)).set_visible(cx, true);
    apply_open_connect_geometry(ui, cx, state, height);
}

pub(crate) fn close_connect_sheet(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    driver: &mut SheetDriver,
) {
    state.connect.sheet_motion = None;
    driver.connect_frame = None;
    driver.connect_last_time = None;
    state.connect.sheet_open = false;
    cx.set_key_focus(Area::Empty);
    cx.hide_text_ime();
    place_connect_sheet(ui, cx, 0.0, 0.0, 0.0);
    ui.view(cx, ids!(connect_sheet)).set_visible(cx, false);
    crate::screens::sync_route_stage_config(ui, cx, state);
    ui.redraw(cx);
}

pub(crate) fn dismiss_connect_sheet(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    driver: &mut SheetDriver,
) {
    if state
        .connect
        .sheet_motion
        .as_ref()
        .is_some_and(|m| m.closing)
    {
        return;
    }
    let from_offset = ui.widget(cx, ids!(connect_panel)).walk(cx).margin.top;
    let reduce_motion = render_snapshot().read().reduce_motion;
    let motion = SheetMotion::close(from_offset, state.connect.sheet_height, reduce_motion);
    if motion.is_finished() {
        close_connect_sheet(ui, cx, state, driver);
    } else {
        let lift = connect_ime_lift(ui, cx, state, state.connect.sheet_height);
        place_connect_sheet(ui, cx, motion.offset(), motion.scrim_alpha(), lift);
        state.connect.sheet_motion = Some(motion);
        driver.connect_last_time = None;
        driver.connect_frame = Some(cx.new_next_frame());
    }
}

fn sync_connect_sheet(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    core: Option<&PlayerCore>,
) {
    let c = &state.connect;
    ui.view(cx, ids!(connect_sheet)).set_visible(cx, c.sheet_open);
    if !c.sheet_open {
        return;
    }
    let height = connect_sheet_height(ui, cx, state);
    apply_open_connect_geometry(ui, cx, state, height);

    let is_devices = c.sheet_mode == ConnectSheetMode::Devices;
    ui.view(cx, ids!(btn_connect_back))
        .set_visible(cx, c.connect_can_step_back());
    ui.view(cx, ids!(connect_devices_view))
        .set_visible(cx, is_devices);
    ui.view(cx, ids!(connect_pair_view))
        .set_visible(cx, !is_devices);

    let title = match c.sheet_mode {
        ConnectSheetMode::Devices => "Устройства",
        ConnectSheetMode::ShowQr => "QR-код подключения",
        ConnectSheetMode::CreateCode => "Одноразовый код",
        ConnectSheetMode::JoinInput => "Подключиться по коду",
        ConnectSheetMode::EditDeviceName => "Имя устройства",
        ConnectSheetMode::EditPrivateUrl => "Адрес своего сервера",
    };
    ui.label(cx, ids!(connect_title)).set_text(cx, title);

    let pill_text = if !c.enabled {
        "ВЫКЛ"
    } else if c.connected {
        "В СЕТИ"
    } else if c.last_error.is_some() {
        "ОШИБКА"
    } else {
        "ПОИСК"
    };
    ui.label(cx, ids!(connect_status_pill.label))
        .set_text(cx, pill_text);
    let pill_fg = if !c.enabled {
        state.palette.text_muted
    } else if c.connected {
        state.palette.mint
    } else if c.last_error.is_some() {
        state.palette.danger_fg
    } else {
        state.palette.accent_primary
    };
    ui.label(cx, ids!(connect_status_pill.label))
        .set_text_color(cx, pill_fg);

    if is_devices {
        ui.view(cx, ids!(connect_remote_banner))
            .set_visible(cx, c.is_remote);
        if c.is_remote {
            ui.label(cx, ids!(connect_remote_label))
                .set_text(cx, &format!("Сейчас играет на {}", c.active_device_name));
        }

        let active_name = if c.active_device_name.trim().is_empty() {
            c.config.device_name.as_str()
        } else {
            c.active_device_name.as_str()
        };
        ui.label(cx, ids!(connect_active_name))
            .set_text(cx, active_name);
        let active_sub = if c.is_remote {
            "Удалённое управление · громкость активного плеера".to_owned()
        } else if let Some(ref err) = c.last_error {
            err.clone()
        } else {
            c.status_text.clone()
        };
        ui.label(cx, ids!(connect_active_sub))
            .set_text(cx, &active_sub);

        let muted = if c.is_remote {
            c.active_muted
        } else {
            core.is_some_and(|pc| pc.state.read().muted)
        };
        ui.label(cx, ids!(btn_connect_mute.label))
            .set_text(cx, if muted { "Без звука" } else { "Звук" });
        ui.widget(cx, ids!(connect_vol_slider)).redraw(cx);

        let mut shown = 0usize;
        for (idx, row_id) in CONNECT_DEV_IDS.iter().enumerate() {
            let row = ui.widget(cx, row_id);
            if let Some(dev) = c.devices.get(idx) {
                shown += 1;
                row.set_visible(cx, true);
                let is_speaker = dev.device_kind == DeviceKind::Speaker;
                row.view(cx, ids!(icon_speaker)).set_visible(cx, is_speaker);
                row.view(cx, ids!(icon_default)).set_visible(cx, !is_speaker);
                row.label(cx, ids!(label)).set_text(cx, &dev.device_name);
                let meta_txt = if dev.is_active {
                    if dev.is_self {
                        "Играет здесь".to_owned()
                    } else {
                        format!("{} · Играет", dev.device_kind_label)
                    }
                } else if dev.is_sleeping {
                    format!("{} · Спит", dev.device_kind_label)
                } else if dev.is_self {
                    "Это устройство · Перенести".to_owned()
                } else {
                    format!("{} · Перенести", dev.device_kind_label)
                };
                row.label(cx, ids!(meta)).set_text(cx, &meta_txt);
                row.label(cx, ids!(meta)).set_text_color(
                    cx,
                    if dev.is_active {
                        state.palette.mint
                    } else if dev.is_sleeping {
                        state.palette.text_muted
                    } else {
                        state.palette.accent_primary
                    },
                );
            } else {
                row.set_visible(cx, false);
            }
        }
        let show_empty = shown == 0 || !c.enabled || c.devices.len() <= 1;
        ui.label(cx, ids!(connect_empty_note))
            .set_visible(cx, show_empty);
        let empty_msg = if let Some(ref err) = c.last_error {
            err.clone()
        } else if !c.enabled {
            "Включите Noctune Connect, чтобы видеть устройства и переносить музыку в одно касание."
                .to_owned()
        } else if shown <= 1 {
            "Других устройств в сети сейчас нет. Подключите ПК или второй телефон по QR или коду."
                .to_owned()
        } else {
            String::new()
        };
        ui.label(cx, ids!(connect_empty_note))
            .set_text(cx, &empty_msg);
        return;
    }

    let show_qr = c.sheet_mode == ConnectSheetMode::ShowQr;
    let show_code = c.sheet_mode == ConnectSheetMode::CreateCode;
    let show_input = matches!(
        c.sheet_mode,
        ConnectSheetMode::JoinInput
            | ConnectSheetMode::EditDeviceName
            | ConnectSheetMode::EditPrivateUrl
    );
    ui.view(cx, ids!(connect_qr_box)).set_visible(cx, show_qr);
    ui.view(cx, ids!(connect_code_box))
        .set_visible(cx, show_code);
    ui.view(cx, ids!(connect_input_box))
        .set_visible(cx, show_input);
    ui.view(cx, ids!(btn_connect_scan_qr))
        .set_visible(cx, c.sheet_mode == ConnectSheetMode::JoinInput);
    let has_sync = core.is_some_and(|pc| pc.cloud_sync_config().is_configured());
    ui.view(cx, ids!(btn_connect_sync_derive)).set_visible(
        cx,
        has_sync
            && matches!(
                c.sheet_mode,
                ConnectSheetMode::JoinInput | ConnectSheetMode::ShowQr | ConnectSheetMode::CreateCode
            ),
    );

    let desc = match c.sheet_mode {
        ConnectSheetMode::ShowQr => {
            "Отсканируйте этот QR-код на другом устройстве Noctune, чтобы объединить их в одну комнату."
        }
        ConnectSheetMode::CreateCode => {
            "Введите этот одноразовый 8-значный код на другом ПК или телефоне. Срок действия — 3 минуты."
        }
        ConnectSheetMode::JoinInput => {
            "Введите 8-значный код вида XXXX-XXXX или вставьте ссылку подключения noctune-connect://..."
        }
        ConnectSheetMode::EditDeviceName => {
            "Укажите имя этого устройства, которое увидят другие ваши устройства в списке."
        }
        ConnectSheetMode::EditPrivateUrl => {
            "Укажите адрес своего сервера relay (например, https://relay.example.com или wss://host:8787/v1/ws)."
        }
        ConnectSheetMode::Devices => "",
    };
    ui.label(cx, ids!(connect_pair_desc)).set_text(cx, desc);

    if show_qr {
        if let Some(ref uri) = c.pairing_qr_uri {
            ui.qr_code_view(cx, ids!(connect_qr_view))
                .set_payload(cx, uri);
        } else {
            ui.qr_code_view(cx, ids!(connect_qr_view)).clear(cx);
        }
    }

    if show_code {
        let code_txt = c.spake2_code.as_deref().unwrap_or(if c.busy {
            "Создаём…"
        } else {
            "—"
        });
        ui.label(cx, ids!(connect_spake2_code))
            .set_text(cx, code_txt);
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        let timer_txt = match c.spake2_remaining_secs(now_ms) {
            Some(0) => "Срок кода истёк — создайте новый".to_owned(),
            Some(secs) => format!("Действует ещё {}:{:02}", secs / 60, secs % 60),
            None => c
                .last_error
                .clone()
                .unwrap_or_else(|| "Запрашиваем одноразовый код…".to_owned()),
        };
        ui.label(cx, ids!(connect_spake2_timer))
            .set_text(cx, &timer_txt);
    }

    if show_input {
        let submit_txt = match c.sheet_mode {
            ConnectSheetMode::JoinInput => {
                if c.busy { "Подключаем…" } else { "Подключить" }
            }
            ConnectSheetMode::EditDeviceName | ConnectSheetMode::EditPrivateUrl => "Сохранить",
            _ => "Готово",
        };
        ui.label(cx, ids!(btn_connect_submit.label))
            .set_text(cx, submit_txt);
    }
}

pub(crate) fn handle_connect_actions(
    ui: &WidgetRef,
    cx: &mut Cx,
    actions: &Actions,
    state: &mut MobileState,
    driver: &mut SheetDriver,
) -> Vec<UiAction> {
    if !state.connect.sheet_open
        || state
            .connect
            .sheet_motion
            .as_ref()
            .is_some_and(|m| m.closing)
    {
        return Vec::new();
    }

    let reduce_motion = render_snapshot().read().reduce_motion;
    match contact(ui.widget(cx, ids!(connect_grip.press_pad)), actions) {
        Contact::Down => {
            dismiss_connect_sheet(ui, cx, state, driver);
            return Vec::new();
        }
        Contact::Pull(dy) => {
            driver.connect_frame = None;
            driver.connect_last_time = None;
            let mut motion = state
                .connect
                .sheet_motion
                .take()
                .unwrap_or_else(|| SheetMotion::open(state.connect.sheet_height, reduce_motion));
            motion.set_drag_offset(f64::from(dy));
            let lift = connect_ime_lift(ui, cx, state, state.connect.sheet_height);
            place_connect_sheet(ui, cx, motion.offset(), motion.scrim_alpha(), lift);
            state.connect.sheet_motion = Some(motion);
            return Vec::new();
        }
        Contact::Release(dy) => {
            let mut motion = state
                .connect
                .sheet_motion
                .take()
                .unwrap_or_else(|| SheetMotion::open(state.connect.sheet_height, reduce_motion));
            motion.release_drag(f64::from(dy), reduce_motion);
            if motion.is_finished() && motion.closing {
                close_connect_sheet(ui, cx, state, driver);
            } else {
                let lift = connect_ime_lift(ui, cx, state, state.connect.sheet_height);
                place_connect_sheet(ui, cx, motion.offset(), motion.scrim_alpha(), lift);
                if !motion.is_finished() {
                    state.connect.sheet_motion = Some(motion);
                    driver.connect_last_time = None;
                    driver.connect_frame = Some(cx.new_next_frame());
                }
            }
            return Vec::new();
        }
        _ => {}
    }

    if tapped(ui.widget(cx, ids!(btn_connect_close)), actions, cx)
        || contact(ui.widget(cx, ids!(connect_scrim.press_pad)), actions) == Contact::Tap
    {
        dismiss_connect_sheet(ui, cx, state, driver);
        return Vec::new();
    }

    if tapped(ui.widget(cx, ids!(btn_connect_back)), actions, cx) {
        if state.connect.connect_can_step_back() {
            return vec![UiAction::OpenConnectSheet(state.connect.root_mode)];
        }
        dismiss_connect_sheet(ui, cx, state, driver);
        return Vec::new();
    }

    if state.connect.sheet_mode == ConnectSheetMode::Devices {
        let vol_uid = ui.widget(cx, ids!(connect_vol_slider)).widget_uid();
        if let ConnectVolumeAction::Changed(v) = actions.find_widget_action(vol_uid).cast() {
            return vec![UiAction::ConnectSetActiveVolume(v)];
        }
        if tapped(ui.widget(cx, ids!(btn_connect_mute)), actions, cx) {
            return vec![UiAction::ConnectToggleActiveMute];
        }
        if tapped(ui.widget(cx, ids!(btn_connect_listen_here)), actions, cx) {
            return vec![UiAction::ConnectTakeoverLocal];
        }
        for (idx, row_id) in CONNECT_DEV_IDS.iter().enumerate() {
            if tapped(ui.widget(cx, row_id), actions, cx) {
                if let Some(dev) = state.connect.devices.get(idx)
                    && !dev.is_active
                {
                    return vec![UiAction::ConnectTransferTo(dev.device_id.clone())];
                }
                return Vec::new();
            }
        }
        if tapped(ui.widget(cx, ids!(btn_connect_open_pair)), actions, cx) {
            return vec![UiAction::OpenConnectSheet(ConnectSheetMode::JoinInput)];
        }
        if tapped(ui.widget(cx, ids!(btn_connect_open_settings)), actions, cx) {
            close_connect_sheet(ui, cx, state, driver);
            return vec![UiAction::Navigate(crate::state::NavRoute::Settings)];
        }
        return Vec::new();
    }

    if tapped(ui.widget(cx, ids!(btn_connect_copy_qr)), actions, cx) {
        if let Some(uri) = state.connect.pairing_qr_uri.clone() {
            return vec![
                UiAction::CopyToClipboard(uri),
                UiAction::ShowToast("Ссылка подключения скопирована".into()),
            ];
        }
        return Vec::new();
    }
    if tapped(ui.widget(cx, ids!(btn_connect_copy_code)), actions, cx) {
        if let Some(code) = state.connect.spake2_code.clone() {
            return vec![
                UiAction::CopyToClipboard(code),
                UiAction::ShowToast("Код подключения скопирован".into()),
            ];
        }
        return Vec::new();
    }
    if tapped(ui.widget(cx, ids!(btn_connect_paste)), actions, cx) {
        return vec![UiAction::ConnectPasteInput];
    }
    if tapped(ui.widget(cx, ids!(btn_connect_scan_qr)), actions, cx) {
        return vec![UiAction::OpenQrScanner];
    }
    if tapped(ui.widget(cx, ids!(btn_connect_sync_derive)), actions, cx) {
        return vec![UiAction::ConnectDeriveFromCloudSync];
    }

    let submitted = tapped(ui.widget(cx, ids!(btn_connect_submit)), actions, cx)
        || ui
            .text_input(cx, ids!(connect_input_field.input))
            .returned(actions)
            .is_some();
    if submitted {
        let raw = connect_input_text(ui, cx);
        cx.set_key_focus(Area::Empty);
        cx.hide_text_ime();
        return match state.connect.sheet_mode {
            ConnectSheetMode::JoinInput => vec![UiAction::ConnectJoinInput(raw)],
            ConnectSheetMode::EditDeviceName => vec![UiAction::ConnectSaveDeviceName(raw)],
            ConnectSheetMode::EditPrivateUrl => vec![UiAction::ConnectSavePrivateUrl(raw)],
            _ => Vec::new(),
        };
    }

    Vec::new()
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
            driver.last_time = None;
            let mut motion = state
                .sheet_motion
                .take()
                .unwrap_or_else(|| SheetMotion::open(state.choice_height, reduce_motion));
            motion.set_drag_offset(f64::from(dy));
            let lift = choice_ime_lift(ui, cx, state, state.choice_height);
            place_sheet(ui, cx, motion.offset(), motion.scrim_alpha(), lift);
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
                let lift = choice_ime_lift(ui, cx, state, state.choice_height);
                place_sheet(ui, cx, motion.offset(), motion.scrim_alpha(), lift);
                if !motion.is_finished() {
                    state.sheet_motion = Some(motion);
                    driver.last_time = None;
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

    if state.yt_input_modal.is_some() {
        if tapped(ui.widget(cx, ids!(btn_yt_modal_paste)), actions, cx) {
            return vec![UiAction::YtPasteModalInput];
        }
        if tapped(ui.widget(cx, ids!(btn_yt_modal_clear)), actions, cx) {
            return vec![UiAction::YtClearModalInput];
        }
        let submitted = tapped(ui.widget(cx, ids!(btn_yt_modal_submit)), actions, cx)
            || ui
                .text_input(cx, ids!(yt_input_field.input))
                .returned(actions)
                .is_some();
        if submitted {
            let raw = yt_input_text(ui, cx);
            cx.set_key_focus(Area::Empty);
            cx.hide_text_ime();
            return vec![UiAction::YtSubmitModalInput(raw)];
        }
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
            let allow_reselect = matches!(
                value,
                ChoiceValue::UncensorToggleManifest(_) | ChoiceValue::YtVersionUnpin(_)
            );
            if current && !allow_reselect {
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
    if crate::screens::is_liquid_glass(ui, cx) {
        ui.view(cx, ids!(toast_layer)).set_visible(cx, has_toast);
    }
    crate::screens::set_panel_visible(ui, cx, ids!(toast_bar), has_toast);
    if let Some(msg) = state.toast_message.as_deref().filter(|_| has_toast) {
        ui.label(cx, ids!(toast_label)).set_text(cx, msg);
    }
    update_toast_placement(ui, cx, state);
    sync_auth_overlay(ui, cx, state);

    ui.view(cx, ids!(choice_sheet))
        .set_visible(cx, state.choice_open);
    if state.choice_open {
        let count = render_snapshot().read().choice_entries.len();
        let choice_hint_text = ui.label(cx, ids!(choice_hint)).text();
        let choice_has_hint = !choice_hint_text.is_empty();
        let height = choice_sheet_height(ui, cx, state, count, &choice_hint_text);
        ui.label(cx, ids!(choice_hint))
            .set_visible(cx, choice_has_hint);
        apply_open_choice_geometry(ui, cx, state, height);
    }

    ui.view(cx, ids!(track_actions))
        .set_visible(cx, state.pending_track.is_some());
    if let Some((ref track, slot)) = state.pending_track
        && let Some(core) = core
    {
        let data = {
            let st = core.state.read();
            TrackActionsViewData::from_state(&st, track, slot)
        };
        apply_track_actions_view_data(ui, cx, state, &data);
    }

    sync_connect_sheet(ui, cx, state, core);
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    if crate::screens::is_classic(ui, cx) {
        classic::apply_palette(ui, cx, palette);
        return;
    }
    let is_lg = crate::screens::is_liquid_glass(ui, cx);
    let glass = palette.glass_palette();
    let inner_bg = if is_lg {
        glass.glass_inner_card_bg
    } else {
        palette.bg_hover
    };
    let inner_border = if is_lg {
        glass.glass_inner_card_border
    } else {
        Vec4f::default()
    };
    let sec_bg = if is_lg {
        glass.glass_inner_card_bg
    } else {
        palette.bg_card
    };
    let sec_border = if is_lg {
        glass.glass_inner_card_border
    } else {
        palette.hairline_hi
    };
    let remote_border = if is_lg {
        crate::theme::srgba(palette.accent_hex, 0.48)
    } else {
        palette.accent_primary
    };
    if is_lg {
        use crate::widgets::{GlassMaterialRole, NoctuneGlassPaneWidgetRefExt};
        ui.noctune_glass_pane(cx, ids!(toast_bar))
            .apply_glass_palette(cx, &glass, GlassMaterialRole::Sheet);
        ui.noctune_glass_pane(cx, ids!(choice_panel))
            .apply_glass_palette(cx, &glass, GlassMaterialRole::Sheet);
        ui.noctune_glass_pane(cx, ids!(track_actions_panel))
            .apply_glass_palette(cx, &glass, GlassMaterialRole::Sheet);
        ui.noctune_glass_pane(cx, ids!(connect_panel))
            .apply_glass_palette(cx, &glass, GlassMaterialRole::Sheet);
    } else {
        tint_with_border(
            cx,
            ui.widget(cx, ids!(toast_bar)),
            palette.bg_hover,
            palette.hairline_hi,
        );
        tint_with_border(
            cx,
            ui.widget(cx, ids!(choice_panel)),
            palette.bg_card,
            Vec4f::default(),
        );
        tint_with_border(
            cx,
            ui.widget(cx, ids!(track_actions_panel)),
            palette.bg_card,
            Vec4f::default(),
        );
        tint_with_border(
            cx,
            ui.widget(cx, ids!(connect_panel)),
            palette.bg_card,
            Vec4f::default(),
        );
    }
    ui.label(cx, ids!(toast_label))
        .set_text_color(cx, palette.ivory);

    ui.label(cx, ids!(choice_title))
        .set_text_color(cx, palette.ivory);
    ui.label(cx, ids!(choice_hint))
        .set_text_color(cx, palette.text_secondary);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(choice_cancel)),
        inner_bg,
        inner_border,
    );
    ui.label(cx, ids!(choice_cancel.label))
        .set_text_color(cx, palette.ivory);

    let scrim_bg = if is_lg {
        vec4f(0.0, 0.0, 0.0, 0.42)
    } else {
        let mut bg = palette.bg_outer;
        bg.w = 0.85;
        bg
    };
    tint(cx, ui.widget(cx, ids!(track_actions)), scrim_bg);
    ui.label(cx, ids!(action_title))
        .set_text_color(cx, palette.ivory);
    ui.label(cx, ids!(action_artist))
        .set_text_color(cx, palette.text_secondary);
    tint(cx, ui.widget(cx, ids!(actions_header_div)), palette.hairline_hi);

    for id in [
        ids!(btn_send_jam),
        ids!(btn_next_up),
        ids!(btn_append),
        ids!(btn_track_wave),
        ids!(btn_mix_now),
        ids!(btn_go_artist),
        ids!(btn_go_album),
        ids!(btn_track_like),
        ids!(btn_save_track),
        ids!(btn_track_uncensor),
        ids!(btn_track_yt_versions),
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
        inner_bg,
        inner_border,
    );
    ui.label(cx, ids!(btn_remove_entry.label))
        .set_text_color(cx, palette.danger_fg);

    ui.label(cx, ids!(connect_title))
        .set_text_color(cx, palette.ivory);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(connect_status_pill)),
        inner_bg,
        inner_border,
    );
    tint(cx, ui.widget(cx, ids!(connect_header_div)), palette.hairline_hi);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(connect_remote_banner)),
        inner_bg,
        remote_border,
    );
    ui.label(cx, ids!(connect_remote_label))
        .set_text_color(cx, palette.ivory);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_connect_listen_here)),
        palette.cta_bg,
        Vec4f::default(),
    );
    ui.label(cx, ids!(btn_connect_listen_here.label))
        .set_text_color(cx, palette.cta_fg);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(connect_active_card)),
        inner_bg,
        inner_border,
    );
    ui.label(cx, ids!(connect_active_kicker))
        .set_text_color(cx, palette.text_muted);
    ui.label(cx, ids!(connect_active_name))
        .set_text_color(cx, palette.ivory);
    ui.label(cx, ids!(connect_active_sub))
        .set_text_color(cx, palette.text_secondary);
    ui.label(cx, ids!(connect_devices_kicker))
        .set_text_color(cx, palette.text_muted);
    for row_id in CONNECT_DEV_IDS {
        let row = ui.widget(cx, row_id);
        row.label(cx, ids!(label)).set_text_color(cx, palette.ivory);
        row.label(cx, ids!(meta))
            .set_text_color(cx, palette.accent_primary);
        tint(cx, row.widget(cx, ids!(div)), palette.hairline);
    }
    ui.label(cx, ids!(connect_empty_note))
        .set_text_color(cx, palette.text_secondary);
    ui.label(cx, ids!(connect_pair_desc))
        .set_text_color(cx, palette.text_secondary);
    for box_id in [
        ids!(connect_qr_box) as &[LiveId],
        ids!(connect_code_box),
        ids!(connect_input_box),
        ids!(yt_input_box),
    ] {
        tint_with_border(cx, ui.widget(cx, box_id), inner_bg, inner_border);
    }
    ui.label(cx, ids!(connect_spake2_code))
        .set_text_color(cx, palette.accent_primary);
    ui.label(cx, ids!(connect_spake2_timer))
        .set_text_color(cx, palette.text_secondary);
    tint(
        cx,
        ui.widget(cx, ids!(connect_input_field.underline)),
        palette.hairline_hi,
    );
    tint(
        cx,
        ui.widget(cx, ids!(yt_input_field.underline)),
        palette.hairline_hi,
    );
    for input_id in [
        ids!(connect_input_field.input) as &[LiveId],
        ids!(yt_input_field.input),
    ] {
        let mut input = ui.widget(cx, input_id);
        script_apply_eval!(cx, input, {
            draw_text +: { color: #(palette.ivory), color_empty: #(palette.text_muted) }
            draw_cursor +: { color: #(palette.accent_primary) }
        });
    }
    for cta_id in [
        ids!(btn_connect_open_pair) as &[LiveId],
        ids!(btn_connect_submit),
        ids!(btn_yt_modal_submit),
    ] {
        tint_with_border(cx, ui.widget(cx, cta_id), palette.cta_bg, Vec4f::default());
        ui.label(cx, &[cta_id[0], id!(label)])
            .set_text_color(cx, palette.cta_fg);
    }
    for sec_id in [
        ids!(btn_connect_mute) as &[LiveId],
        ids!(btn_connect_open_settings),
        ids!(btn_connect_copy_qr),
        ids!(btn_connect_copy_code),
        ids!(btn_connect_paste),
        ids!(btn_connect_scan_qr),
        ids!(btn_connect_sync_derive),
        ids!(btn_yt_modal_paste),
        ids!(btn_yt_modal_clear),
    ] {
        tint_with_border(cx, ui.widget(cx, sec_id), sec_bg, sec_border);
        ui.label(cx, &[sec_id[0], id!(label)])
            .set_text_color(cx, palette.ivory);
    }
    ui.widget(cx, ids!(connect_vol_slider)).redraw(cx);

    apply_auth_overlay_palette(ui, cx, palette, false);
}

pub(crate) fn apply_auth_overlay_palette(
    ui: &WidgetRef,
    cx: &mut Cx,
    palette: &ThemePalette,
    is_classic: bool,
) {
    let mut auth = ui.widget(cx, ids!(auth_overlay));
    let glow = palette.accent_surface;
    script_apply_eval!(cx, auth, {
        draw_bg +: {
            bg_color: #(palette.bg_outer)
            glow_color: #(glow)
        }
    });
    for emblem_id in [ids!(welcome_emblem) as &[LiveId], ids!(auth_emblem)] {
        let mut emblem = ui.widget(cx, emblem_id);
        script_apply_eval!(cx, emblem, {
            draw_bg +: {
                ring: #(palette.bg_card)
                core: #(palette.accent_primary)
                hole: #(palette.bg_outer)
            }
        });
    }
    let primary_fg = if is_classic {
        palette.text_primary
    } else {
        palette.ivory
    };
    let cta_bg = if is_classic {
        palette.accent_primary
    } else {
        palette.cta_bg
    };
    let cta_fg = if is_classic {
        palette.on_accent
    } else {
        palette.cta_fg
    };

    ui.label(cx, ids!(btn_auth_style.content.label))
        .set_text_color(cx, palette.text_secondary);
    ui.label(cx, ids!(welcome_title))
        .set_text_color(cx, primary_fg);
    ui.label(cx, ids!(welcome_desc))
        .set_text_color(cx, palette.text_secondary);
    ui.label(cx, ids!(welcome_accent_kicker))
        .set_text_color(cx, palette.text_muted);
    for card_id in [
        ids!(btn_pick_monolith) as &[LiveId],
        ids!(btn_pick_liquid_glass),
        ids!(btn_pick_classic),
    ] {
        let card = ui.widget(cx, card_id);
        card.label(cx, ids!(body.title))
            .set_text_color(cx, primary_fg);
        card.label(cx, ids!(body.desc))
            .set_text_color(cx, palette.text_secondary);
    }
    apply_welcome_preview_palette(ui, cx, palette);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_welcome_continue)),
        cta_bg,
        Vec4f::default(),
    );
    ui.label(cx, ids!(btn_welcome_continue.label))
        .set_text_color(cx, cta_fg);

    ui.label(cx, ids!(auth_title))
        .set_text_color(cx, primary_fg);
    ui.label(cx, ids!(auth_kicker))
        .set_text_color(cx, palette.text_secondary);
    ui.label(cx, ids!(auth_desc))
        .set_text_color(cx, palette.text_secondary);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(auth_code_card)),
        palette.bg_card,
        palette.hairline_hi,
    );
    ui.label(cx, ids!(auth_code_kicker))
        .set_text_color(cx, palette.text_muted);
    ui.label(cx, ids!(login_hint))
        .set_text_color(cx, palette.accent_primary);
    ui.label(cx, ids!(auth_code_status))
        .set_text_color(cx, palette.mint);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_copy_code)),
        palette.bg_hover,
        palette.hairline_hi,
    );
    ui.label(cx, ids!(btn_copy_code.copy_label))
        .set_text_color(cx, primary_fg);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_login)),
        cta_bg,
        Vec4f::default(),
    );
    ui.label(cx, ids!(btn_login.label))
        .set_text_color(cx, cta_fg);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_open_oauth)),
        palette.bg_card,
        palette.hairline_hi,
    );
    ui.label(cx, ids!(btn_open_oauth.label))
        .set_text_color(cx, primary_fg);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_auth_yt_only)),
        palette.bg_card,
        if is_classic {
            palette.border_subtle
        } else {
            palette.hairline_hi
        },
    );
    ui.label(cx, ids!(btn_auth_yt_only.label))
        .set_text_color(cx, primary_fg);
    tint(cx, ui.widget(cx, ids!(auth_local_div)), palette.hairline);
    ui.label(cx, ids!(btn_local.label))
        .set_text_color(cx, palette.mint);
    ui.label(cx, ids!(auth_footer))
        .set_text_color(cx, palette.text_muted);
}

pub(crate) fn handle_actions(
    ui: &WidgetRef,
    cx: &mut Cx,
    actions: &Actions,
    state: &mut MobileState,
) -> Vec<UiAction> {
    let mut out = Vec::new();

    if state.auth_visible {
        if (state.auth_dismissible || (state.local_access && !state.auth_pick_style))
            && tapped(ui.widget(cx, ids!(btn_auth_close)), actions, cx)
        {
            out.push(UiAction::CancelAuth(String::new()));
            out.push(UiAction::ShowAuthOverlay {
                visible: false,
                dismissible: false,
            });
            return out;
        }
        if state.auth_pick_style {
            if tapped(ui.widget(cx, ids!(btn_pick_monolith)), actions, cx) {
                out.push(UiAction::PickAuthInterface(MobileInterface::Monolith));
                return out;
            }
            if tapped(ui.widget(cx, ids!(btn_pick_liquid_glass)), actions, cx) {
                out.push(UiAction::PickAuthInterface(MobileInterface::LiquidGlass));
                return out;
            }
            if tapped(ui.widget(cx, ids!(btn_pick_classic)), actions, cx) {
                out.push(UiAction::PickAuthInterface(MobileInterface::Classic));
                return out;
            }
            for (dot_id, accent_id, _) in WELCOME_ACCENTS {
                if tapped(ui.widget(cx, dot_id), actions, cx) {
                    out.push(UiAction::PickAuthAccent(accent_id));
                    return out;
                }
            }
            if tapped(ui.widget(cx, ids!(btn_welcome_continue)), actions, cx) {
                out.push(UiAction::CompleteOnboarding);
                return out;
            }
            return out;
        }
        if tapped(ui.widget(cx, ids!(btn_auth_style)), actions, cx) {
            out.push(UiAction::OpenStylePicker);
            return out;
        }
        if state.auth_code.is_some()
            && (tapped(ui.widget(cx, ids!(btn_copy_code)), actions, cx)
                || tapped(ui.widget(cx, ids!(auth_code_tap)), actions, cx))
        {
            out.push(UiAction::CopyAuthCode);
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
        if tapped(ui.widget(cx, ids!(btn_auth_yt_only)), actions, cx) {
            out.push(UiAction::SetProviderMode(
                noctune_cache::MusicProviderMode::YoutubeOnly,
            ));
            return out;
        }
        return out;
    }

    if state.pending_track.is_some() {
        let go_artist = tapped(ui.widget(cx, ids!(btn_go_artist)), actions, cx)
            || tapped(ui.widget(cx, ids!(btn_action_artist)), actions, cx);
        let go_album = tapped(ui.widget(cx, ids!(btn_go_album)), actions, cx)
            || tapped(ui.widget(cx, ids!(btn_action_title)), actions, cx)
            || tapped(ui.widget(cx, ids!(action_cover_wrap)), actions, cx);
        if go_artist || go_album {
            let pending = state.pending_track.take();
            close_track_actions(ui, cx, state);
            if let Some((track, _)) = pending {
                if go_artist {
                    out.push(UiAction::OpenTrackArtist(track));
                } else {
                    out.push(UiAction::OpenTrackAlbum(track));
                }
            }
            return out;
        }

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
                runtime::get_core().is_some_and(|core| track_is_saved(&core.state.read(), &t.id))
            });
        if saved && !state.confirm_download_removal {
            state.confirm_download_removal = true;
            ui.label(cx, ids!(btn_save_track.label))
                .set_text(cx, "Точно удалить с телефона?");
            return out;
        }
        let remove = tapped(ui.widget(cx, ids!(btn_remove_entry)), actions, cx);
        let like = tapped(ui.widget(cx, ids!(btn_track_like)), actions, cx);
        let uncensor = tapped(ui.widget(cx, ids!(btn_track_uncensor)), actions, cx);
        let yt_versions = tapped(ui.widget(cx, ids!(btn_track_yt_versions)), actions, cx);
        let send = tapped(ui.widget(cx, ids!(btn_send_jam)), actions, cx);
        if send
            || next
            || append
            || track_wave
            || mix_now
            || save
            || remove
            || like
            || uncensor
            || yt_versions
            || tapped(ui.widget(cx, ids!(actions_scrim)), actions, cx)
            || tapped(ui.widget(cx, ids!(btn_actions_back)), actions, cx)
        {
            let pending = state.pending_track.take();
            let was_confirming = state.confirm_download_removal;
            close_track_actions(ui, cx, state);
            if let (Some((track, slot)), Some(core)) = (pending, runtime::get_core()) {
                if yt_versions {
                    if core.provider_mode().uses_youtube() {
                        out.push(UiAction::YtVersionsLoad(track));
                    }
                    return out;
                } else if uncensor {
                    if !core.is_youtube_only() && !track.is_youtube() {
                        out.push(UiAction::ApplyChoice(ChoiceValue::UncensorSearchTrack(track)));
                    }
                    return out;
                } else if send {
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
                } else if save {
                    out.push(UiAction::ShowToast("Трек уже удалён из загрузок".into()));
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

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toast_clears_bottom_nav_and_mini_player_without_overlapping_home_cards() {
        assert_eq!(toast_bottom_margin(false, false), 82.0);
        assert_eq!(toast_bottom_margin(true, false), 148.0);
        assert_eq!(toast_bottom_margin(false, true), 0.0);
        assert_eq!(toast_bottom_margin(true, true), 0.0);
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn auth_welcome_preview_cards_recolor_live_for_all_welcome_accents() {
        let _guard = crate::state::snapshot_test_guard();
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        let ui = cx.with_vm(|vm| {
            crate::makepad_widgets::script_mod(vm);
            crate::widgets::script_mod(vm);
            crate::screens::script_mod(vm);
            let value = script_eval!(vm, {
                mod.widgets.View{
                    auth_overlay := mod.widgets.AuthOverlay{}
                }
            });
            WidgetRef::script_from_value(vm, value)
        });
        let mut state = MobileState::default();
        state.auth_visible = true;
        state.auth_pick_style = true;

        for (_, accent_id, _) in WELCOME_ACCENTS {
            state.apply_palette(accent_id, "monolith");
            sync_auth_overlay(&ui, &mut cx, &state);
            let expected = state.palette.accent_primary;
            for path in [
                ids!(btn_pick_monolith.body.preview_monolith.accent_bar) as &[LiveId],
                ids!(btn_pick_liquid_glass.body.preview_liquid_glass.accent_bar),
                ids!(btn_pick_classic.body.preview_classic.accent_bar),
            ] {
                let bar = ui.view(&cx, path);
                assert_ne!(
                    bar.widget_uid(),
                    WidgetUid(0),
                    "Missing welcome preview accent bar {path:?}"
                );
                let mut rgba = [0.0f32; 4];
                bar.borrow()
                    .expect("accent_bar view")
                    .draw_bg
                    .draw_vars
                    .get_instance(&mut cx, live_id!(color), &mut rgba);
                assert!(
                    (rgba[0] - expected.x).abs() < 1e-3
                        && (rgba[1] - expected.y).abs() < 1e-3
                        && (rgba[2] - expected.z).abs() < 1e-3,
                    "Accent {accent_id} did not recolor {path:?}: got {rgba:?}, expected {expected:?}"
                );
            }
            for path in [
                ids!(btn_pick_monolith.body.preview_monolith) as &[LiveId],
                ids!(btn_pick_monolith.body.preview_monolith.card_bg),
                ids!(btn_pick_liquid_glass.body.preview_liquid_glass),
                ids!(btn_pick_liquid_glass.body.preview_liquid_glass.card_bg),
                ids!(btn_pick_classic.body.preview_classic),
                ids!(btn_pick_classic.body.preview_classic.card_bg),
            ] {
                assert_ne!(
                    ui.widget(&cx, path).widget_uid(),
                    WidgetUid(0),
                    "Missing welcome preview widget {path:?}"
                );
            }
        }
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn track_actions_sync_updates_uncensor_save_and_resets_scroll_for_new_track() {
        let _guard = crate::state::snapshot_test_guard();
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        let ui = cx.with_vm(|vm| {
            crate::makepad_widgets::script_mod(vm);
            crate::widgets::script_mod(vm);
            crate::screens::script_mod(vm);
            let value = script_eval!(vm, {
                mod.widgets.View{
                    track_actions := mod.widgets.TrackActionsSheet{}
                }
            });
            WidgetRef::script_from_value(vm, value)
        });

        let track = Track {
            id: "t-1".into(),
            title: "Song A".into(),
            duration_ms: 210_000,
            available: true,
            artists: vec![noctune_api::Artist {
                id: "a1".into(),
                name: "Artist".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut state = MobileState::default();
        let mut core_st = noctune_core::PlayerUiState::default();
        core_st.settings.quality = AudioQuality::Lossless;

        // 1. Initial unsaved + no uncensor override
        let data = TrackActionsViewData::from_state(&core_st, &track, None);
        apply_track_actions_view_data(&ui, &mut cx, &state, &data);
        assert_eq!(ui.label(&cx, ids!(btn_save_track.label)).text(), "Скачать для офлайна");
        assert_eq!(ui.label(&cx, ids!(btn_save_track.meta)).text(), "FLAC");
        assert_eq!(ui.label(&cx, ids!(btn_track_uncensor.meta)).text(), "");

        // 2. While sheet is open, track finishes downloading & gets a local uncensor file
        core_st
            .offline_tracks
            .push((track.clone(), 12 * 1_048_576));
        core_st.offline_ids.insert(track.id.clone());
        core_st
            .settings
            .modules
            .local_audio_overrides
            .insert(track.id.clone(), "/tmp/song.flac".into());
        let data = TrackActionsViewData::from_state(&core_st, &track, None);
        apply_track_actions_view_data(&ui, &mut cx, &state, &data);
        assert_eq!(ui.label(&cx, ids!(btn_save_track.label)).text(), "Удалить из загрузок");
        assert_eq!(ui.label(&cx, ids!(btn_save_track.meta)).text(), "FLAC · 12 МБ");
        assert_eq!(ui.label(&cx, ids!(btn_track_uncensor.meta)).text(), "LOCAL");
        assert_eq!(ui.label(&cx, ids!(action_artist)).text(), "Artist · LOCAL");

        // 3. Preserves download removal confirmation text across live syncs
        state.confirm_download_removal = true;
        apply_track_actions_view_data(&ui, &mut cx, &state, &data);
        assert_eq!(
            ui.label(&cx, ids!(btn_save_track.label)).text(),
            "Точно удалить с телефона?"
        );

        // 4. Scroll resets to 0.0 when opening for another track (or fresh open),
        //    and stays untouched when re-opening for the same already-open track.
        let scroll = ui.view(&cx, ids!(actions_scroll));
        scroll
            .borrow_mut()
            .expect("actions_scroll view")
            .set_scroll_pos_unclipped(&mut cx, dvec2(0.0, 140.0));
        assert_eq!(scroll.scroll_extent().map(|e| e.pos.y), Some(140.0));
        reset_track_actions_scroll(&ui, &mut cx, Some("t-1"), "t-1");
        assert_eq!(scroll.scroll_extent().map(|e| e.pos.y), Some(140.0));
        reset_track_actions_scroll(&ui, &mut cx, Some("t-1"), "t-2");
        assert_eq!(scroll.scroll_extent().map(|e| e.pos.y), Some(0.0));
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn classic_track_actions_sync_updates_uncensor_and_save_labels() {
        let _guard = crate::state::snapshot_test_guard();
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        let ui = cx.with_vm(|vm| {
            crate::makepad_widgets::script_mod(vm);
            crate::widgets::script_mod(vm);
            crate::screens::script_mod(vm);
            let value = script_eval!(vm, {
                mod.widgets.View{
                    classic_layout := mod.widgets.View{
                        visible: true
                        track_actions := mod.widgets.ClassicTrackActionsSheet{}
                    }
                }
            });
            WidgetRef::script_from_value(vm, value)
        });

        let track = Track {
            id: "t-c1".into(),
            title: "Classic Track".into(),
            duration_ms: 195_000,
            available: true,
            artists: vec![noctune_api::Artist {
                id: "a1".into(),
                name: "Artist".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let state = MobileState::default();
        let mut core_st = noctune_core::PlayerUiState::default();
        core_st
            .settings
            .modules
            .uncensor_track_overrides
            .insert(track.id.clone(), "t-explicit".into());
        core_st
            .settings
            .modules
            .uncensor_track_override_labels
            .insert(track.id.clone(), "[E] Classic Track".into());
        core_st.offline_ids.insert(track.id.clone());

        let data = TrackActionsViewData::from_state(&core_st, &track, None);
        apply_track_actions_view_data(&ui, &mut cx, &state, &data);
        assert_eq!(
            ui.label(&cx, ids!(btn_track_uncensor.label)).text(),
            "Оригинал / Explicit · EXPLICIT"
        );
        assert_eq!(
            ui.label(&cx, ids!(btn_save_track.label)).text(),
            "Удалить из загрузок"
        );
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn interface_option_previews_expose_stable_named_background_containers() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        let (mono_opt, classic_opt) = cx.with_vm(|vm| {
            crate::makepad_widgets::script_mod(vm);
            crate::widgets::script_mod(vm);
            crate::screens::script_mod(vm);
            let mono_val = script_eval!(vm, { mod.widgets.InterfaceOption{} });
            let classic_val = script_eval!(vm, { mod.widgets.ClassicInterfaceOption{} });
            (
                WidgetRef::script_from_value(vm, mono_val),
                WidgetRef::script_from_value(vm, classic_val),
            )
        });
        for opt in [&mono_opt, &classic_opt] {
            for path in [
                ids!(body.preview_monolith) as &[LiveId],
                ids!(body.preview_monolith.title_bar),
                ids!(body.preview_monolith.accent_bar),
                ids!(body.preview_monolith.card_bg),
                ids!(body.preview_monolith.dock_bg),
                ids!(body.preview_classic),
                ids!(body.preview_classic.title_bar),
                ids!(body.preview_classic.accent_bar),
                ids!(body.preview_classic.card_bg),
                ids!(body.preview_classic.dock_bg),
            ] {
                assert_ne!(
                    opt.widget(&cx, path).widget_uid(),
                    WidgetUid(0),
                    "Missing preview container {path:?}"
                );
            }
        }
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn monolith_connect_sheet_renders_speaker_icon_and_label() {
        let _guard = crate::state::snapshot_test_guard();
        render_snapshot().write().reduce_motion = true;
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        let ui = cx.with_vm(|vm| {
            crate::makepad_widgets::script_mod(vm);
            crate::widgets::script_mod(vm);
            crate::screens::script_mod(vm);
            let value = script_eval!(vm, {
                mod.widgets.View{
                    connect_sheet := mod.widgets.ConnectSheet{}
                }
            });
            WidgetRef::script_from_value(vm, value)
        });

        let mut state = MobileState::default();
        state.apply_palette("amber", "monolith");
        state.connect.enabled = true;
        state.connect.connected = true;
        state.connect.devices = vec![
            crate::state::ConnectDeviceUiItem {
                device_id: "dev-desk".into(),
                device_name: "Studio PC".into(),
                device_kind: DeviceKind::Desktop,
                device_kind_label: DeviceKind::Desktop.label_ru(),
                is_self: false,
                is_active: false,
                is_sleeping: false,
                volume: 0.7,
                muted: false,
            },
            crate::state::ConnectDeviceUiItem {
                device_id: "dev-spk".into(),
                device_name: "Гостиная".into(),
                device_kind: DeviceKind::Speaker,
                device_kind_label: DeviceKind::Speaker.label_ru(),
                is_self: false,
                is_active: true,
                is_sleeping: false,
                volume: 0.6,
                muted: false,
            },
        ];

        let mut driver = SheetDriver::default();
        open_connect_sheet(
            &ui,
            &mut cx,
            &mut state,
            &mut driver,
            ConnectSheetMode::Devices,
            None,
        );
        apply_palette(&ui, &mut cx, &state.palette);
        sync(&ui, &mut cx, &state, None);

        let dev0 = ui.widget(&cx, ids!(connect_dev_0));
        assert!(dev0.visible());
        assert!(dev0.view(&cx, ids!(icon_default)).visible());
        assert!(!dev0.view(&cx, ids!(icon_speaker)).visible());
        assert_eq!(dev0.label(&cx, ids!(meta)).text(), "ПК · Перенести");

        let dev1 = ui.widget(&cx, ids!(connect_dev_1));
        assert!(dev1.visible());
        assert!(!dev1.view(&cx, ids!(icon_default)).visible());
        assert!(dev1.view(&cx, ids!(icon_speaker)).visible());
        assert_eq!(dev1.label(&cx, ids!(label)).text(), "Гостиная");
        assert_eq!(dev1.label(&cx, ids!(meta)).text(), "Колонка · Играет");
        render_snapshot().write().reduce_motion = false;
    }
}
