//! Custom GPU seek bar and 32-band EQ fader sharing `TRACK_PAD` geometry and drag/cancel safety.

use crate::gestures::Contact;
use crate::runtime;
use crate::state::render_snapshot;
use crate::theme::srgba;
use makepad_widgets::makepad_platform::event::DigitId;
use makepad_widgets::*;
use noctune_audio::EqSettings;

pub const TRACK_PAD: f64 = 7.0;

const WAVEFORM_PATTERN: [f64; 46] = [
    0.18, 0.30, 0.48, 0.38, 0.64, 0.86, 0.70, 0.54, 0.36, 0.60,
    0.92, 1.00, 0.80, 0.66, 0.88, 0.96, 0.74, 0.56, 0.42, 0.50,
    0.72, 0.90, 0.82, 0.62, 0.76, 0.96, 0.86, 0.68, 0.52, 0.38,
    0.58, 0.78, 0.72, 0.54, 0.42, 0.34, 0.46, 0.62, 0.46, 0.30,
    0.24, 0.36, 0.28, 0.20, 0.16, 0.14,
];

#[derive(Clone, Debug, Default, PartialEq)]
pub enum SeekBarAction {
    #[default]
    None,
    Seeked(f64),
}

pub fn seek_fraction_at(rect_pos_x: f64, rect_size_x: f64, abs_x: f64) -> f32 {
    if !rect_pos_x.is_finite() || !rect_size_x.is_finite() || !abs_x.is_finite() {
        return 0.0;
    }
    let track_w = (rect_size_x - TRACK_PAD * 2.0).max(1.0);
    let frac = (abs_x - rect_pos_x - TRACK_PAD) / track_w;
    if frac.is_nan() {
        0.0
    } else {
        frac.clamp(0.0, 1.0) as f32
    }
}

pub fn eq_gain_at(slot: usize, progress: f32) -> f32 {
    let span = if slot == 8 { 18.0 } else { 24.0 };
    let p = if progress.is_finite() { progress } else { 0.0 };
    ((p.clamp(0.0, 1.0) * span - 12.0) * 2.0).round() / 2.0
}

pub fn eq_band_gain(eq: &EqSettings, group: usize, slot: usize) -> f32 {
    if slot == 8 {
        eq.preamp_db
    } else {
        eq.gains_db
            .get(group * 8 + slot)
            .copied()
            .unwrap_or_default()
    }
}

pub fn eq_progress(slot: usize, db: f32) -> f32 {
    let span = if slot == 8 { 18.0 } else { 24.0 };
    let d = if db.is_finite() { db } else { 0.0 };
    ((d + 12.0) / span).clamp(0.0, 1.0)
}

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    set_type_default() do #(DrawSeekBar::script_shader(vm)){
        ..mod.draw.DrawQuad
        progress: 0.0
        accent: #xff6b2c
        track_bg: #xffffff1f
        knob_color: #xf3efe8
        dragging: 0.0
        bar_mode: 0.0

        pixel: fn() {
            let sdf = Sdf2d.viewport(self.pos * self.rect_size)
            let w = self.rect_size.x
            let h = self.rect_size.y
            if self.bar_mode > 0.5 {
                sdf.box(0.0, 0.0, w, h, min(w, h) * 0.25)
                sdf.fill(self.accent)
                return sdf.result
            }
            let cy = h * 0.5
            let pad = 7.0
            let track_w = max(w - pad * 2.0, 1.0)
            let track_h = mix(2.0, 3.0, self.dragging)
            let p = clamp(self.progress, 0.0, 1.0)

            // Ultra-thin 2px hairline track
            sdf.box(pad, cy - track_h * 0.5, track_w, track_h, track_h * 0.25)
            sdf.fill(self.track_bg)

            // Filled segment
            if p > 0.001 {
                let fill_w = track_w * p
                sdf.box(pad, cy - track_h * 0.5, fill_w, track_h, track_h * 0.25)
                sdf.fill(mix(self.accent, self.knob_color, self.dragging * 0.25))
            }

            // Crisp 10dp Ivory circular knob
            let cx = pad + track_w * p
            let knob_d = mix(10.0, 13.0, self.dragging)
            let knob_r = knob_d * 0.5
            sdf.box(cx - knob_r, cy - knob_r, knob_d, knob_d, knob_d * 0.25)
            sdf.fill(self.knob_color)

            return sdf.result
        }
    }

    mod.widgets.SeekBarBase = #(SeekBar::register_widget(vm))
    mod.widgets.SeekBar = set_type_default() do mod.widgets.SeekBarBase{
        width: Fill
        height: 48.0
    }

    mod.widgets.EqSliderBase = #(EqSlider::register_widget(vm))
    mod.widgets.EqSlider = set_type_default() do mod.widgets.EqSliderBase{
        width: Fill
        height: 48.0
    }
    mod.widgets.EqFader = mod.widgets.EqSlider
}

#[derive(Script, ScriptHook)]
#[repr(C)]
pub struct DrawSeekBar {
    #[deref]
    draw_super: DrawQuad,
    #[live]
    pub progress: f32,
    #[live]
    pub accent: Vec4f,
    #[live]
    pub track_bg: Vec4f,
    #[live]
    pub knob_color: Vec4f,
    #[live]
    pub dragging: f32,
    #[live]
    pub bar_mode: f32,
}

#[derive(Script, ScriptHook, Widget)]
pub struct SeekBar {
    #[uid]
    uid: WidgetUid,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[redraw]
    #[live]
    draw_bg: DrawSeekBar,
    #[live]
    pub waveform: bool,
    #[rust]
    area: Area,
    #[rust]
    dragging: bool,
    #[rust]
    active_digit: Option<DigitId>,
}

impl SeekBar {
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
                snap.seek_dragging = false;
                snap.seek_preview_frac = snap.progress_frac;
            }
            self.draw_bg.dragging = 0.0;
            self.area.redraw(cx);
        }
    }
}

impl Widget for SeekBar {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _scope: &mut Scope) {
        if let Event::FingerCancel(ce) = event {
            if self.active_digit == Some(ce.digit_id)
                && cx.fingers.press_taken_away(ce.digit_id)
            {
                self.cancel_drag(cx);
                return;
            }
        }

        match event.hits(cx, self.area) {
            Hit::FingerDown(fe) => {
                if self.dragging || self.active_digit.is_some() {
                    return;
                }
                cx.claim_finger_drag(fe.digit_id);
                self.dragging = true;
                self.active_digit = Some(fe.digit_id);
                let frac = self.frac_from_abs(cx, fe.abs.x);
                {
                    let mut snap = render_snapshot().write();
                    snap.seek_dragging = true;
                    snap.seek_preview_frac = frac;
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
                render_snapshot().write().seek_preview_frac = frac;
                self.draw_bg.progress = frac;
                self.area.redraw(cx);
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
                    snap.seek_dragging = false;
                    snap.progress_frac = frac;
                    snap.seek_preview_frac = frac;
                }
                self.draw_bg.progress = frac;
                self.draw_bg.dragging = 0.0;
                self.area.redraw(cx);
                cx.widget_action(self.uid, SeekBarAction::Seeked(f64::from(frac)));
            }
            _ => {}
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        let (palette, progress, dragging) = {
            let snap = render_snapshot().read();
            let p = if snap.seek_dragging {
                snap.seek_preview_frac
            } else {
                snap.progress_frac
            };
            let safe_p = if p.is_finite() { p.clamp(0.0, 1.0) } else { 0.0 };
            (snap.palette, safe_p, snap.seek_dragging)
        };
        let is_waveform = self.waveform;
        self.draw_bg.progress = progress;
        self.draw_bg.dragging = if dragging { 1.0 } else { 0.0 };
        self.draw_bg.knob_color = palette.ivory;

        cx.begin_turtle(walk, self.layout);
        let rect = cx.turtle().rect();
        if rect.pos.x.is_finite()
            && rect.pos.y.is_finite()
            && rect.size.x.is_finite()
            && rect.size.y.is_finite()
            && rect.size.x > 0.0
            && rect.size.y > 0.0
        {
            if is_waveform {
                self.draw_bg.bar_mode = 1.0;
                let track_w = (rect.size.x - TRACK_PAD * 2.0).max(1.0);
                let count = WAVEFORM_PATTERN.len();
                let step = track_w / count as f64;
                let max_h = (rect.size.y * 0.66).clamp(18.0, 32.0);
                let cy = rect.pos.y + rect.size.y * 0.5;
                let cut = (count as f32 * progress).floor() as usize;
                let unplayed_col = srgba(0xffffff, 0.14);

                for (i, &amp) in WAVEFORM_PATTERN.iter().enumerate() {
                    let bh = (max_h * amp).max(3.0);
                    let by = cy - bh * 0.5;
                    let bx = rect.pos.x + TRACK_PAD + i as f64 * step;
                    self.draw_bg.accent = if i < cut {
                        palette.accent_primary
                    } else {
                        unplayed_col
                    };
                    self.draw_bg.draw_abs(
                        cx,
                        Rect {
                            pos: dvec2(bx, by),
                            size: dvec2(2.0, bh),
                        },
                    );
                }

                // Crisp 1.5px Ivory needle
                let needle_x = rect.pos.x + TRACK_PAD + track_w * f64::from(progress) - 0.75;
                let needle_h = max_h + if dragging { 10.0 } else { 6.0 };
                self.draw_bg.accent = palette.ivory;
                self.draw_bg.draw_abs(
                    cx,
                    Rect {
                        pos: dvec2(needle_x, cy - needle_h * 0.5),
                        size: dvec2(1.5, needle_h),
                    },
                );
            } else {
                self.draw_bg.bar_mode = 0.0;
                self.draw_bg.accent = palette.accent_primary;
                self.draw_bg.track_bg = srgba(0xffffff, 0.12);
                self.draw_bg.draw_abs(cx, rect);
            }
        }
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

#[derive(Script, ScriptHook, Widget)]
pub struct EqSlider {
    #[uid]
    uid: WidgetUid,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[redraw]
    #[live]
    draw_bg: DrawSeekBar,
    #[live]
    pub slot: usize,
    #[rust]
    area: Area,
    #[rust]
    drag: Option<(f64, f64, bool, DigitId)>,
    #[rust]
    before_drag: Option<EqSettings>,
}

impl EqSlider {
    fn adjust(&mut self, cx: &mut Cx, x: f64, commit: bool) {
        let Some(core) = runtime::get_core() else {
            return;
        };
        let group = render_snapshot().read().eq_group;
        let rect = self.area.rect(cx);
        let fraction = seek_fraction_at(rect.pos.x, rect.size.x, x);
        let mut eq = core.state.read().settings.eq.clone();
        let db = eq_gain_at(self.slot, fraction);
        if !commit && eq_band_gain(&eq, group, self.slot) == db {
            return;
        }
        eq.enabled = true;
        eq.preset_name = "custom".into();
        if self.slot == 8 {
            eq.preamp_db = db;
        } else {
            eq.set_gain(group * 8 + self.slot, db);
        }
        render_snapshot().write().eq_settings = eq.clone();
        if commit {
            core.set_eq(eq);
        } else {
            core.preview_mobile_eq(eq);
        }
        self.area.redraw(cx);
        cx.widget_action(self.uid, Contact::Tap);
    }

    fn cancel_drag(&mut self, cx: &mut Cx) {
        self.drag = None;
        if let Some(original) = self.before_drag.take() {
            render_snapshot().write().eq_settings = original.clone();
            if let Some(core) = runtime::get_core() {
                core.preview_mobile_eq(original);
            }
            self.area.redraw(cx);
            cx.widget_action(self.uid, Contact::Tap);
        }
    }
}

impl Widget for EqSlider {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _scope: &mut Scope) {
        if let Event::FingerCancel(ce) = event {
            if self.drag.is_some_and(|(_, _, _, digit)| digit == ce.digit_id)
                && cx.fingers.press_taken_away(ce.digit_id)
            {
                self.cancel_drag(cx);
                return;
            }
        }

        match event.hits(cx, self.area) {
            Hit::FingerDown(fe) => {
                if self.drag.is_some() {
                    return;
                }
                cx.claim_finger_drag(fe.digit_id);
                self.before_drag =
                    runtime::get_core().map(|core| core.state.read().settings.eq.clone());
                self.drag = Some((fe.abs.x, fe.abs.y, false, fe.digit_id));
            }
            Hit::FingerMove(fe) => {
                let Some((x, y, locked, digit)) = self.drag else {
                    return;
                };
                if digit != fe.digit_id {
                    return;
                }
                if cx.fingers.press_taken_away(fe.digit_id) {
                    self.cancel_drag(cx);
                    return;
                }
                let dx = (fe.abs.x - x).abs();
                let dy = (fe.abs.y - y).abs();
                if !locked && dy > dx && dy > 6.0 {
                    self.drag = None;
                    self.before_drag = None;
                } else if locked || (dx > 6.0 && dx > 1.5 * dy) {
                    self.drag = Some((x, y, true, digit));
                    self.adjust(cx, fe.abs.x, false);
                }
            }
            Hit::FingerUp(fe) => {
                let Some((_, _, locked, digit)) = self.drag else {
                    return;
                };
                if digit != fe.digit_id {
                    return;
                }
                let cancelled =
                    fe.cancelled || fe.is_sweep || cx.fingers.press_taken_away(fe.digit_id);
                if cancelled {
                    self.cancel_drag(cx);
                    return;
                }
                self.drag = None;
                self.before_drag = None;
                if locked || (fe.is_over && fe.was_tap()) {
                    self.adjust(cx, fe.abs.x, true);
                }
            }
            _ => {}
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        let (palette, db) = {
            let snap = render_snapshot().read();
            let db = eq_band_gain(&snap.eq_settings, snap.eq_group, self.slot);
            (snap.palette, db)
        };
        self.draw_bg.bar_mode = 0.0;
        self.draw_bg.accent = if self.slot == 8 {
            palette.mint
        } else {
            palette.accent_primary
        };
        self.draw_bg.track_bg = srgba(0xffffff, 0.12);
        self.draw_bg.knob_color = palette.ivory;
        self.draw_bg.progress = eq_progress(self.slot, db);
        self.draw_bg.dragging = if self.drag.is_some() { 1.0 } else { 0.0 };
        cx.begin_turtle(walk, self.layout);
        let rect = cx.turtle().rect();
        if rect.pos.x.is_finite()
            && rect.pos.y.is_finite()
            && rect.size.x.is_finite()
            && rect.size.y.is_finite()
            && rect.size.x > 0.0
            && rect.size.y > 0.0
        {
            self.draw_bg.draw_abs(cx, rect);
        }
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seek_fraction_respects_track_pad_and_clamps() {
        let pos_x = 20.0;
        let width = 200.0 + TRACK_PAD * 2.0;
        assert_eq!(seek_fraction_at(pos_x, width, pos_x), 0.0);
        assert_eq!(seek_fraction_at(pos_x, width, pos_x + TRACK_PAD), 0.0);
        assert!((seek_fraction_at(pos_x, width, pos_x + TRACK_PAD + 100.0) - 0.5).abs() < 1e-6);
        assert_eq!(
            seek_fraction_at(pos_x, width, pos_x + TRACK_PAD + 200.0),
            1.0
        );
        assert_eq!(seek_fraction_at(pos_x, width, pos_x + 500.0), 1.0);
        // Zero-width guard never produces NaN.
        assert_eq!(seek_fraction_at(10.0, 0.0, 50.0), 1.0);
        assert_eq!(seek_fraction_at(10.0, 0.0, 0.0), 0.0);
    }

    #[test]
    fn eq_slider_endpoints_half_db_steps_and_group_lookup() {
        assert_eq!(eq_gain_at(0, -0.5), -12.0);
        assert_eq!(eq_gain_at(7, 0.5), 0.0);
        assert_eq!(eq_gain_at(3, 1.5), 12.0);
        assert_eq!(eq_gain_at(8, 1.0), 6.0);
        assert_eq!(eq_gain_at(8, 0.0), -12.0);

        assert_eq!(eq_progress(0, -12.0), 0.0);
        assert_eq!(eq_progress(0, 0.0), 0.5);
        assert_eq!(eq_progress(0, 12.0), 1.0);
        assert_eq!(eq_progress(8, 6.0), 1.0);
        assert!((eq_progress(8, 0.0) - (12.0 / 18.0)).abs() < 1e-6);

        let mut eq = EqSettings::default();
        eq.preamp_db = 3.5;
        eq.set_gain(10, -4.5);
        assert_eq!(eq_band_gain(&eq, 1, 2), -4.5);
        assert_eq!(eq_band_gain(&eq, 0, 8), 3.5);
    }

    #[test]
    fn negative_zero_width_and_out_of_bounds_taps_and_all_eq_roundtrips() {
        for w in [-100.0, -1.0, 0.0, 7.0, 14.0, 14.5, 360.0] {
            for x in [-10_000.0, 0.0, 10.0, 10.0 + TRACK_PAD, 500.0, 10_000.0] {
                let frac = seek_fraction_at(10.0, w, x);
                assert!(frac.is_finite() && (0.0..=1.0).contains(&frac));
            }
        }
        for slot in 0..=8 {
            let max_db = if slot == 8 { 6.0 } else { 12.0 };
            let mut db = -12.0;
            while db <= max_db {
                let p = eq_progress(slot, db);
                assert!((eq_gain_at(slot, p) - db).abs() < 1e-6);
                db += 0.5;
            }
        }
    }
}
