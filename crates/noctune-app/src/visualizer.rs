//! Real-time 32-band GPU audio visualizer with three hi-fi visual modes:
//! `"bars"`, `"wave"`, and `"radial"`.
//! Rendered purely via GPUI 0.3 `canvas` primitives (`fill` + `PathBuilder`).

use crate::theme;
use gpui::{
    canvas, fill, point, prelude::*, px, size, Bounds, Hsla, PathBuilder, Pixels, Point, Window,
};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

const BAND_COUNT: usize = 32;

/// Monitor-Hz ballistic state for the GPU visualizer (smooth attack, gravity peaks, clean rest settle).
#[derive(Debug, Clone)]
pub struct VisualizerState {
    pub bands: [f32; BAND_COUNT],
    pub peaks: [f32; BAND_COUNT],
    pub peak_holds: [f32; BAND_COUNT],
    pub energy: f32,
    pub phase: f32,
}

impl Default for VisualizerState {
    fn default() -> Self {
        Self {
            bands: [0.0; BAND_COUNT],
            peaks: [0.0; BAND_COUNT],
            peak_holds: [0.0; BAND_COUNT],
            energy: 0.0,
            phase: 0.0,
        }
    }
}

impl VisualizerState {
    /// Step frame-rate-independent spectrum ballistics at native monitor VSync.
    pub fn step(&mut self, raw: [f32; BAND_COUNT], dt: f32, playing: bool) {
        let dt = if dt.is_finite() {
            dt.clamp(0.0005, 0.05)
        } else {
            1.0 / 60.0
        };
        let atk_alpha = 1.0 - (-dt / 0.022).exp();
        let rel_alpha = 1.0 - (-dt / if playing { 0.145 } else { 0.11 }).exp();

        let mut weighted_sum = 0.0f32;
        for i in 0..BAND_COUNT {
            let target = if playing {
                sanitize_band(raw[i])
            } else {
                0.0
            };
            let cur = self.bands[i];
            let alpha = if target >= cur { atk_alpha } else { rel_alpha };
            let next = (cur + (target - cur) * alpha).clamp(0.0, 1.0);
            self.bands[i] = if !playing && next < 0.002 { 0.0 } else { next };

            if self.bands[i] >= self.peaks[i] {
                self.peaks[i] = self.bands[i];
                self.peak_holds[i] = 0.24;
            } else if self.peak_holds[i] > 0.0 {
                self.peak_holds[i] = (self.peak_holds[i] - dt).max(0.0);
            } else {
                self.peaks[i] = (self.peaks[i] - dt * 0.90).max(self.bands[i]).max(0.0);
                if !playing && self.peaks[i] < 0.002 {
                    self.peaks[i] = 0.0;
                }
            }

            let weight = if i < 8 { 1.35 } else if i < 20 { 1.0 } else { 0.75 };
            weighted_sum += self.bands[i] * weight;
        }

        let target_energy = (weighted_sum / (BAND_COUNT as f32 * 0.65)).clamp(0.0, 1.0);
        let e_alpha = 1.0 - (-dt / 0.08).exp();
        self.energy = (self.energy + (target_energy - self.energy) * e_alpha).clamp(0.0, 1.0);
        if playing {
            self.phase = (self.phase + dt * (1.2 + self.energy * 3.4)).rem_euclid(TAU);
        } else if self.energy < 0.002 {
            self.energy = 0.0;
        }
    }

    /// True while any bar or falling peak cap still has visible motion.
    pub fn is_settling(&self) -> bool {
        self.bands.iter().any(|&v| v > 0.003) || self.peaks.iter().any(|&p| p > 0.003)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VisualizerStyle {
    Bars,
    Wave,
    Radial,
}

impl VisualizerStyle {
    fn from_str(style: &str) -> Self {
        match style.trim().to_ascii_lowercase().as_str() {
            "wave" => Self::Wave,
            "radial" => Self::Radial,
            _ => Self::Bars,
        }
    }
}

#[inline]
fn sanitize_band(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
fn sanitize_spectrum(raw: [f32; BAND_COUNT]) -> [f32; BAND_COUNT] {
    let mut out = [0.0f32; BAND_COUNT];
    for (dst, src) in out.iter_mut().zip(raw.iter()) {
        *dst = sanitize_band(*src);
    }
    out
}

/// Render a studio-grade GPU audio visualizer driven by monitor-VSync ballistics.
///
/// Supported styles:
/// - `"bars"`: 32 precision gradient spectrum bars with floating peak-hold caps and 0 dB floor.
/// - `"wave"`: dual-harmonic acoustic wave ribbon with translucent ambient glow and crisp core.
/// - `"radial"`: open concentric polar ring designed to frame album art or illuminate stage views.
pub fn render_visualizer(
    state: &VisualizerState,
    style: &str,
    accent: Hsla,
    accent2: Hsla,
    height_px: f32,
    show_peaks: bool,
) -> impl IntoElement {
    let mode = VisualizerStyle::from_str(style);
    let bands = state.bands;
    let peaks = state.peaks;
    let energy = state.energy;
    let phase = state.phase;
    let height = if height_px.is_finite() {
        height_px.max(16.0)
    } else {
        48.0
    };

    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let w = f32::from(bounds.size.width);
            let h = f32::from(bounds.size.height);
            if !w.is_finite() || !h.is_finite() || w < 12.0 || h < 8.0 {
                return;
            }

            let ctx = VizCanvas {
                bounds,
                w,
                h,
                bands: &bands,
                peaks: &peaks,
                energy,
                phase,
                accent,
                accent2,
                show_peaks,
            };
            match mode {
                VisualizerStyle::Bars => paint_bars(&ctx, window),
                VisualizerStyle::Wave => paint_wave(&ctx, window),
                VisualizerStyle::Radial => paint_radial(&ctx, window),
            }
        },
    )
    .w_full()
    .h(px(height))
}

/// Subtle live 32-band RTA spectrum backdrop rendered behind the parametric/graphic EQ curve.
pub fn render_eq_rta(state: &VisualizerState, accent: Hsla) -> impl IntoElement {
    let bands = state.bands;
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let w = f32::from(bounds.size.width);
            let h = f32::from(bounds.size.height);
            if !w.is_finite() || !h.is_finite() || w < 24.0 || h < 20.0 {
                return;
            }
            let pad_x = 12.0f32.min(w * 0.25);
            let usable_w = (w - pad_x * 2.0).max(0.0);
            let base_y = h - 4.0;
            let max_h = (h - 10.0).max(8.0);
            let at = |x: f32, y: f32| bounds.origin + point(px(x), px(y));

            let mut pts = [Point::<Pixels>::default(); BAND_COUNT];
            let mut active = false;
            for i in 0..BAND_COUNT {
                let prev = bands[i.saturating_sub(1)];
                let cur = bands[i];
                let next = bands[(i + 1).min(BAND_COUNT - 1)];
                let sm = (prev * 0.22 + cur * 0.56 + next * 0.22).clamp(0.0, 1.0);
                if sm > 0.005 {
                    active = true;
                }
                let u = i as f32 / (BAND_COUNT - 1) as f32;
                let x = pad_x + u * usable_w;
                let y = base_y - sm * max_h * 0.85;
                pts[i] = at(x, y);
            }
            if !active {
                return;
            }

            let mut area = PathBuilder::fill();
            area.move_to(at(pad_x, base_y));
            trace_smooth_polyline(&mut area, &pts, false);
            area.line_to(at(pad_x + usable_w, base_y));
            area.close();
            if let Ok(path) = area.build() {
                window.paint_path(path, theme::with_alpha(accent, 0.11));
            }

            let mut stroke = PathBuilder::stroke(px(1.25));
            trace_smooth_polyline(&mut stroke, &pts, true);
            if let Ok(path) = stroke.build() {
                window.paint_path(path, theme::with_alpha(accent, 0.28));
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

struct VizCanvas<'a> {
    bounds: Bounds<Pixels>,
    w: f32,
    h: f32,
    bands: &'a [f32; BAND_COUNT],
    peaks: &'a [f32; BAND_COUNT],
    energy: f32,
    phase: f32,
    accent: Hsla,
    accent2: Hsla,
    show_peaks: bool,
}

fn paint_bars(ctx: &VizCanvas<'_>, window: &mut Window) {
    let &VizCanvas {
        bounds,
        w,
        h,
        bands,
        peaks,
        accent,
        accent2,
        show_peaks,
        ..
    } = ctx;
    let pad_x = 6.0f32.min(w * 0.03);
    let pad_y = 4.0f32.min(h * 0.10);
    let usable_w = (w - pad_x * 2.0).max(0.0);
    let usable_h = (h - pad_y * 2.0).max(0.0);
    if usable_w <= 0.0 || usable_h <= 0.0 {
        return;
    }

    let slot = usable_w / BAND_COUNT as f32;
    let gap = if slot >= 3.5 {
        (slot * 0.26).clamp(1.5, 6.0)
    } else if slot >= 1.5 {
        (slot * 0.26).min(slot * 0.4)
    } else {
        0.0
    };
    let bar_w = ((usable_w - gap * (BAND_COUNT - 1) as f32) / BAND_COUNT as f32).max(0.0);
    if bar_w <= 0.1 {
        return;
    }
    let total_w = bar_w * BAND_COUNT as f32 + gap * (BAND_COUNT - 1) as f32;
    let start_x = ((w - total_w) * 0.5).max(0.0);

    let radius = px(2.5f32.min(bar_w * 0.45));
    let track_color = theme::with_alpha(theme::white(), 0.045);
    let min_bar_h = 2.0f32.min(usable_h);

    for i in 0..BAND_COUNT {
        let val = bands[i];
        let peak_val = peaks[i].max(val);
        let x = start_x + i as f32 * (bar_w + gap);
        let band_tint = theme::lerp_hsla(accent, accent2, (i as f32 / (BAND_COUNT - 1) as f32) * 0.65);

        let track_rect = Bounds::new(
            bounds.origin + point(px(x), px(pad_y)),
            size(px(bar_w), px(usable_h)),
        );
        window.paint_quad(fill(track_rect, track_color).corner_radii(radius));

        let bar_h = min_bar_h + val * (usable_h - min_bar_h);
        let y = pad_y + (usable_h - bar_h);
        let alpha = (0.20 + 0.78 * val).clamp(0.0, 1.0);

        let bar_rect = Bounds::new(
            bounds.origin + point(px(x), px(y)),
            size(px(bar_w), px(bar_h)),
        );
        window.paint_quad(fill(bar_rect, theme::with_alpha(band_tint, alpha)).corner_radii(radius));

        if show_peaks && peak_val > 0.03 {
            let cap_h = 2.0f32.min(usable_h * 0.12);
            let peak_y = (pad_y + usable_h - (min_bar_h + peak_val * (usable_h - min_bar_h)))
                .max(pad_y);
            let cap_rect = Bounds::new(
                bounds.origin + point(px(x), px(peak_y)),
                size(px(bar_w), px(cap_h)),
            );
            window.paint_quad(
                fill(
                    cap_rect,
                    theme::with_alpha(theme::white(), (0.35 + 0.55 * peak_val).clamp(0.0, 0.92)),
                )
                .corner_radii(px(1.0)),
            );
        }
    }
}

/// Append a C¹ quadratic B-spline curve through `pts` onto `path`.
/// If `move_start` is true, begins with `move_to(pts[0])`; otherwise `line_to(pts[0])`.
fn trace_smooth_polyline(path: &mut PathBuilder, pts: &[Point<Pixels>], move_start: bool) {
    let n = pts.len();
    if n == 0 {
        return;
    }
    if move_start {
        path.move_to(pts[0]);
    } else {
        path.line_to(pts[0]);
    }
    if n == 1 {
        return;
    }
    if n == 2 {
        path.line_to(pts[1]);
        return;
    }

    let mid = |a: Point<Pixels>, b: Point<Pixels>| -> Point<Pixels> {
        point((a.x + b.x) * 0.5, (a.y + b.y) * 0.5)
    };

    path.line_to(mid(pts[0], pts[1]));
    for i in 1..(n - 1) {
        let next_mid = mid(pts[i], pts[i + 1]);
        path.curve_to(next_mid, pts[i]);
    }
    path.line_to(pts[n - 1]);
}

fn paint_wave(ctx: &VizCanvas<'_>, window: &mut Window) {
    let &VizCanvas {
        bounds,
        w,
        h,
        bands,
        energy,
        phase,
        accent,
        accent2,
        ..
    } = ctx;
    let pad_x = 8.0f32.min(w * 0.04);
    let usable_w = (w - pad_x * 2.0).max(8.0);
    let mid_y = h * 0.5;
    let max_amp = (h * 0.5 - 4.0).max(2.0);
    let at = |x: f32, y: f32| bounds.origin + point(px(x), px(y));

    let mut upper = [Point::<Pixels>::default(); BAND_COUNT];
    let mut lower = [Point::<Pixels>::default(); BAND_COUNT];
    let mut harmonic = [Point::<Pixels>::default(); BAND_COUNT];
    let mut peak = 0.0f32;

    for i in 0..BAND_COUNT {
        let u = i as f32 / (BAND_COUNT - 1) as f32;
        let x = pad_x + u * usable_w;
        let prev = bands[i.saturating_sub(1)];
        let cur = bands[i];
        let next = bands[(i + 1).min(BAND_COUNT - 1)];
        let smoothed = prev * 0.22 + cur * 0.56 + next * 0.22;
        let edge = (u * PI).sin().clamp(0.0, 1.0).powf(0.35);
        let ripple = 1.0 + 0.12 * (u * TAU * 2.0 + phase).sin() * energy;
        let amp = (smoothed * edge * ripple * max_amp).clamp(0.0, max_amp);
        if amp > peak {
            peak = amp;
        }
        upper[i] = at(x, mid_y - amp);
        lower[i] = at(x, mid_y + amp * 0.72);
        let h_off = (u * TAU * 3.0 - phase * 1.4).sin() * amp * 0.45;
        harmonic[i] = at(x, mid_y - h_off);
    }

    let mut baseline = PathBuilder::stroke(px(1.0));
    baseline.move_to(at(pad_x, mid_y));
    baseline.line_to(at(pad_x + usable_w, mid_y));
    if let Ok(path) = baseline.build() {
        window.paint_path(path, theme::with_alpha(theme::white(), 0.08));
    }

    if peak > 0.6 {
        let mut lower_rev = [Point::<Pixels>::default(); BAND_COUNT];
        for i in 0..BAND_COUNT {
            lower_rev[i] = lower[BAND_COUNT - 1 - i];
        }
        let mut ribbon = PathBuilder::fill();
        trace_smooth_polyline(&mut ribbon, &upper, true);
        trace_smooth_polyline(&mut ribbon, &lower_rev, false);
        ribbon.close();
        if let Ok(path) = ribbon.build() {
            let fill_alpha = (0.09 + 0.15 * (peak / max_amp).clamp(0.0, 1.0)).clamp(0.0, 0.24);
            window.paint_path(path, theme::with_alpha(accent, fill_alpha));
        }

        let mut harm_stroke = PathBuilder::stroke(px(1.5));
        trace_smooth_polyline(&mut harm_stroke, &harmonic, true);
        if let Ok(path) = harm_stroke.build() {
            window.paint_path(path, theme::with_alpha(accent2, 0.34));
        }
    }

    let mut upper_glow = PathBuilder::stroke(px(6.5));
    trace_smooth_polyline(&mut upper_glow, &upper, true);
    if let Ok(path) = upper_glow.build() {
        window.paint_path(path, theme::with_alpha(accent2, 0.18));
    }

    let mut upper_stroke = PathBuilder::stroke(px(2.4));
    trace_smooth_polyline(&mut upper_stroke, &upper, true);
    if let Ok(path) = upper_stroke.build() {
        let core_alpha = if peak > 0.6 { 0.96 } else { 0.40 };
        window.paint_path(path, theme::with_alpha(accent, core_alpha));
    }

    if peak > 0.6 {
        let mut lower_stroke = PathBuilder::stroke(px(1.6));
        trace_smooth_polyline(&mut lower_stroke, &lower, true);
        if let Ok(path) = lower_stroke.build() {
            window.paint_path(path, theme::with_alpha(accent, 0.42));
        }
    }
}

fn paint_radial(ctx: &VizCanvas<'_>, window: &mut Window) {
    let &VizCanvas {
        bounds,
        w,
        h,
        bands,
        peaks,
        energy,
        accent,
        accent2,
        ..
    } = ctx;
    let cx = bounds.origin.x + bounds.size.width * 0.5;
    let cy = bounds.origin.y + bounds.size.height * 0.5;
    let half_min = w.min(h) * 0.5;
    let r_fit = (half_min - 4.0).max(half_min * 0.5).clamp(0.0, half_min);
    if r_fit < 2.0 {
        return;
    }
    // Leaves inner core cleanly open so Fullscreen cover art sits unobstructed inside the halo
    let r_base = r_fit * 0.62;
    let r_spike_max = r_fit * 0.36;

    // Subtle concentric guide ring
    let base_bounds = Bounds::new(
        point(cx - px(r_base), cy - px(r_base)),
        size(px(r_base * 2.0), px(r_base * 2.0)),
    );
    let mut base_ring = fill(base_bounds, gpui::rgba(0x00000000));
    base_ring.corner_radii = px(r_base).into();
    base_ring.border_widths = px(1.0).into();
    base_ring.border_color = theme::with_alpha(accent, 0.14 + 0.16 * energy);
    window.paint_quad(base_ring);

    const POLAR_SEGMENTS: usize = 64;
    let mut ring_pts = [Point::<Pixels>::default(); POLAR_SEGMENTS];
    for (i, slot) in ring_pts.iter_mut().enumerate() {
        let idx = if i < BAND_COUNT {
            i
        } else {
            (POLAR_SEGMENTS - 1) - i
        };
        let prev = bands[idx.saturating_sub(1)];
        let cur = bands[idx];
        let next = bands[(idx + 1).min(BAND_COUNT - 1)];
        let val = prev * 0.2 + cur * 0.6 + next * 0.2;
        let peak_val = peaks[idx].max(val);

        let theta = -FRAC_PI_2 + (i as f32 / POLAR_SEGMENTS as f32) * TAU;
        let r = r_base + val * r_spike_max;
        *slot = point(cx + px(r * theta.cos()), cy + px(r * theta.sin()));

        let spike_len = 2.0f32.min(r_spike_max) + val * (r_spike_max - 2.0).max(0.0);
        let inner = point(cx + px(r_base * theta.cos()), cy + px(r_base * theta.sin()));
        let outer = point(
            cx + px((r_base + spike_len) * theta.cos()),
            cy + px((r_base + spike_len) * theta.sin()),
        );
        let spoke_color = theme::lerp_hsla(accent, accent2, (idx as f32 / 31.0) * 0.6);
        let mut spoke = PathBuilder::stroke(px(1.8));
        spoke.move_to(inner);
        spoke.line_to(outer);
        if let Ok(path) = spoke.build() {
            window.paint_path(path, theme::with_alpha(spoke_color, 0.22 + 0.65 * val));
        }

        if peak_val > 0.05 && i % 2 == 0 {
            let pr = (r_base + peak_val * r_spike_max + 2.0).min((half_min - 1.25).max(0.0));
            let p_dot = Bounds::new(
                point(cx + px(pr * theta.cos() - 1.25), cy + px(pr * theta.sin() - 1.25)),
                size(px(2.5), px(2.5)),
            );
            window.paint_quad(
                fill(p_dot, theme::with_alpha(theme::white(), 0.28 + 0.55 * peak_val))
                    .corner_radii(px(1.25)),
            );
        }
    }

    let mut halo = PathBuilder::stroke(px(6.0));
    for (i, &p) in ring_pts.iter().enumerate() {
        if i == 0 {
            halo.move_to(p);
        } else {
            halo.line_to(p);
        }
    }
    halo.close();
    if let Ok(path) = halo.build() {
        window.paint_path(path, theme::with_alpha(accent2, 0.16 + 0.12 * energy));
    }

    let mut contour = PathBuilder::stroke(px(2.2));
    for (i, &p) in ring_pts.iter().enumerate() {
        if i == 0 {
            contour.move_to(p);
        } else {
            contour.line_to(p);
        }
    }
    contour.close();
    if let Ok(path) = contour.build() {
        let contour_alpha = if energy > 0.01 { 0.92 } else { 0.42 };
        window.paint_path(path, theme::with_alpha(accent, contour_alpha));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_spectrum_handles_nan_inf_and_bounds() {
        let mut raw = [0.0f32; BAND_COUNT];
        raw[0] = f32::NAN;
        raw[1] = f32::INFINITY;
        raw[2] = f32::NEG_INFINITY;
        raw[3] = -0.5;
        raw[4] = 2.7;
        raw[5] = 0.42;

        let clean = sanitize_spectrum(raw);
        assert_eq!(clean[0], 0.0);
        assert_eq!(clean[1], 0.0);
        assert_eq!(clean[2], 0.0);
        assert_eq!(clean[3], 0.0);
        assert_eq!(clean[4], 1.0);
        assert!((clean[5] - 0.42).abs() < 1e-6);
        assert!(
            clean
                .iter()
                .all(|v| v.is_finite() && (0.0..=1.0).contains(v))
        );
    }

    #[test]
    fn visualizer_state_attacks_decays_and_settles() {
        let mut st = VisualizerState::default();
        assert!(!st.is_settling());
        let mut hot = [0.0f32; BAND_COUNT];
        hot[4] = 0.9;
        st.step(hot, 0.016, true);
        assert!(st.bands[4] > 0.2);
        assert!(st.peaks[4] >= st.bands[4]);
        assert!(st.is_settling());

        for _ in 0..160 {
            st.step([0.0; BAND_COUNT], 0.02, false);
        }
        assert!(!st.is_settling());
        assert_eq!(st.energy, 0.0);
    }

    #[test]
    fn style_parser_recognizes_modes_and_falls_back_safely() {
        assert_eq!(VisualizerStyle::from_str("bars"), VisualizerStyle::Bars);
        assert_eq!(VisualizerStyle::from_str("wave"), VisualizerStyle::Wave);
        assert_eq!(VisualizerStyle::from_str("RADIAL"), VisualizerStyle::Radial);
        assert_eq!(VisualizerStyle::from_str("unknown"), VisualizerStyle::Bars);
    }
}
