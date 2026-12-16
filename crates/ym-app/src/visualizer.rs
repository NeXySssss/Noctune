//! Real-time 32-band GPU audio visualizer with three hi-fi visual modes:
//! `"bars"`, `"wave"`, and `"radial"`.
//! Rendered purely via GPUI 0.3 `canvas` primitives (`fill` + `PathBuilder`).

use crate::theme;
use gpui::{
    Bounds, Hsla, PathBuilder, Pixels, Point, Window, canvas, fill, hsla, point, prelude::*, px,
    rgba, size,
};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

const BAND_COUNT: usize = 32;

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

fn sanitize_spectrum(raw: [f32; BAND_COUNT]) -> [f32; BAND_COUNT] {
    let mut out = [0.0f32; BAND_COUNT];
    for (dst, src) in out.iter_mut().zip(raw.iter()) {
        *dst = sanitize_band(*src);
    }
    out
}

/// Render a crisp GPU audio visualizer for a 32-band normalized spectrum (`0.0..=1.0`).
///
/// Supported styles:
/// - `"bars"`: 32 evenly spaced vertical rounded bars with dark background tracks
///   and luminous accent opacity (`0.22 + 0.78 * val`).
/// - `"wave"`: smooth continuous stereo-mirrored filled/stroked wave ribbon with soft glow.
/// - `"radial"`: centered circular acoustic ring (Noctune / Teenage Engineering aesthetic).
///
/// Unknown styles fall back cleanly to `"bars"`. Non-finite or out-of-range inputs are clamped
/// so the visualizer always renders a quiet minimal baseline with zero `NaN` geometry.
pub fn render_visualizer(
    spectrum: [f32; 32],
    style: &str,
    accent: Hsla,
    height_px: f32,
) -> impl IntoElement {
    let mode = VisualizerStyle::from_str(style);
    let bands = sanitize_spectrum(spectrum);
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

            match mode {
                VisualizerStyle::Bars => paint_bars(bounds, w, h, &bands, accent, window),
                VisualizerStyle::Wave => paint_wave(bounds, w, h, &bands, accent, window),
                VisualizerStyle::Radial => paint_radial(bounds, w, h, &bands, accent, window),
            }
        },
    )
    .w_full()
    .h(px(height))
}

fn paint_bars(
    bounds: Bounds<Pixels>,
    w: f32,
    h: f32,
    bands: &[f32; BAND_COUNT],
    accent: Hsla,
    window: &mut Window,
) {
    let pad_x = 4.0f32.min(w * 0.04);
    let pad_y = 3.0f32.min(h * 0.12);
    let usable_w = (w - pad_x * 2.0).max(BAND_COUNT as f32 * 2.0);
    let usable_h = (h - pad_y * 2.0).max(4.0);

    let slot = usable_w / BAND_COUNT as f32;
    let gap = (slot * 0.28).clamp(1.2, 4.0);
    let bar_w = (slot - gap).max(1.8);
    let total_w = bar_w * BAND_COUNT as f32 + gap * (BAND_COUNT - 1) as f32;
    let start_x = ((w - total_w) * 0.5).max(0.0);

    let radius = px(2.0f32.min(bar_w * 0.5));
    let track_color = theme::with_alpha(theme::white(), 0.055);
    let min_bar_h = 2.5f32.min(usable_h);

    for (i, &val) in bands.iter().enumerate() {
        let x = start_x + i as f32 * (bar_w + gap);

        // Subtle dark background track behind every bar
        let track_rect = Bounds::new(
            bounds.origin + point(px(x), px(pad_y)),
            size(px(bar_w), px(usable_h)),
        );
        window.paint_quad(fill(track_rect, track_color).corner_radii(radius));

        // Luminous accent bar growing from the baseline
        let bar_h = min_bar_h + val * (usable_h - min_bar_h);
        let y = pad_y + (usable_h - bar_h);
        let alpha = (0.22 + 0.78 * val).clamp(0.0, 1.0);

        let bar_rect = Bounds::new(
            bounds.origin + point(px(x), px(y)),
            size(px(bar_w), px(bar_h)),
        );
        window.paint_quad(fill(bar_rect, theme::with_alpha(accent, alpha)).corner_radii(radius));

        // Crisp hi-fi specular top edge when active
        if val > 0.08 && bar_h >= 6.0 {
            let cap_h = 1.5f32.min(bar_h * 0.25);
            let cap_rect = Bounds::new(
                bounds.origin + point(px(x), px(y)),
                size(px(bar_w), px(cap_h)),
            );
            window.paint_quad(
                fill(
                    cap_rect,
                    theme::with_alpha(theme::white(), 0.14 + 0.22 * val),
                )
                .corner_radii(radius),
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

fn paint_wave(
    bounds: Bounds<Pixels>,
    w: f32,
    h: f32,
    bands: &[f32; BAND_COUNT],
    accent: Hsla,
    window: &mut Window,
) {
    let pad_x = 6.0f32.min(w * 0.05);
    let usable_w = (w - pad_x * 2.0).max(8.0);
    let mid_y = h * 0.5;
    let max_amp = (h * 0.5 - 4.0).max(2.0);
    let at = |x: f32, y: f32| bounds.origin + point(px(x), px(y));

    let mut upper = [Point::<Pixels>::default(); BAND_COUNT];
    let mut lower = [Point::<Pixels>::default(); BAND_COUNT];
    let mut peak = 0.0f32;

    for i in 0..BAND_COUNT {
        let u = i as f32 / (BAND_COUNT - 1) as f32;
        let x = pad_x + u * usable_w;
        // Light 3-tap acoustic smoothing for organic ribbon contour
        let prev = bands[i.saturating_sub(1)];
        let cur = bands[i];
        let next = bands[(i + 1).min(BAND_COUNT - 1)];
        let smoothed = prev * 0.2 + cur * 0.6 + next * 0.2;
        // Gentle Hann-like edge taper so ribbon settles neatly at left/right margins
        let edge = (u * PI).sin().clamp(0.0, 1.0).powf(0.32);
        let amp = smoothed * edge * max_amp;
        if amp > peak {
            peak = amp;
        }
        upper[i] = at(x, mid_y - amp);
        lower[i] = at(x, mid_y + amp);
    }

    // Quiet precision baseline across the center
    let mut baseline = PathBuilder::stroke(px(1.0));
    baseline.move_to(at(pad_x, mid_y));
    baseline.line_to(at(pad_x + usable_w, mid_y));
    if let Ok(path) = baseline.build() {
        window.paint_path(path, theme::with_alpha(theme::white(), 0.09));
    }

    // Stereo-mirrored translucent ribbon fill when signal is present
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
            let fill_alpha = (0.08 + 0.12 * (peak / max_amp).clamp(0.0, 1.0)).clamp(0.0, 0.22);
            window.paint_path(path, theme::with_alpha(accent, fill_alpha));
        }
    }

    // Soft translucent glow stroke (6.0px, alpha 0.18)
    let glow_color = theme::with_alpha(accent, 0.18);
    let mut upper_glow = PathBuilder::stroke(px(6.0));
    trace_smooth_polyline(&mut upper_glow, &upper, true);
    if let Ok(path) = upper_glow.build() {
        window.paint_path(path, glow_color);
    }
    if peak > 0.6 {
        let mut lower_glow = PathBuilder::stroke(px(6.0));
        trace_smooth_polyline(&mut lower_glow, &lower, true);
        if let Ok(path) = lower_glow.build() {
            window.paint_path(path, theme::with_alpha(accent, 0.14));
        }
    }

    // Crisp primary wave stroke (2.2px)
    let mut upper_stroke = PathBuilder::stroke(px(2.2));
    trace_smooth_polyline(&mut upper_stroke, &upper, true);
    if let Ok(path) = upper_stroke.build() {
        let core_alpha = if peak > 0.6 { 0.94 } else { 0.42 };
        window.paint_path(path, theme::with_alpha(accent, core_alpha));
    }

    if peak > 0.6 {
        let mut lower_stroke = PathBuilder::stroke(px(2.2));
        trace_smooth_polyline(&mut lower_stroke, &lower, true);
        if let Ok(path) = lower_stroke.build() {
            window.paint_path(path, theme::with_alpha(accent, 0.58));
        }
    }
}

fn paint_radial(
    bounds: Bounds<Pixels>,
    w: f32,
    h: f32,
    bands: &[f32; BAND_COUNT],
    accent: Hsla,
    window: &mut Window,
) {
    let cx = bounds.origin.x + bounds.size.width * 0.5;
    let cy = bounds.origin.y + bounds.size.height * 0.5;
    let r_fit = (w.min(h) * 0.5 - 3.0).max(8.0);
    let r_base = r_fit * 0.56;
    let r_spike_max = r_fit * 0.38;

    let mut energy_sum = 0.0f32;
    for &b in bands {
        energy_sum += b;
    }
    let avg_energy = (energy_sum / BAND_COUNT as f32).clamp(0.0, 1.0);

    // Sleek obsidian disc backdrop (Noctune / Teenage Engineering precision aesthetic)
    let r_disc = r_fit * 0.96;
    let disc_bounds = Bounds::new(
        point(cx - px(r_disc), cy - px(r_disc)),
        size(px(r_disc * 2.0), px(r_disc * 2.0)),
    );
    let mut disc = fill(disc_bounds, hsla(240.0 / 360.0, 0.10, 0.07, 0.72));
    disc.corner_radii = px(r_disc).into();
    disc.border_widths = px(1.0).into();
    disc.border_color = theme::with_alpha(theme::white(), 0.08);
    window.paint_quad(disc);

    // Subtle concentric base ring
    let base_bounds = Bounds::new(
        point(cx - px(r_base), cy - px(r_base)),
        size(px(r_base * 2.0), px(r_base * 2.0)),
    );
    let mut base_ring = fill(base_bounds, rgba(0x00000000));
    base_ring.corner_radii = px(r_base).into();
    base_ring.border_widths = px(1.0).into();
    base_ring.border_color = theme::with_alpha(theme::white(), 0.12);
    window.paint_quad(base_ring);

    // 64 polar segments symmetrically mirrored across the 32 bands for seamless 360° continuity
    const POLAR_SEGMENTS: usize = 64;
    let mut ring_pts = [Point::<Pixels>::default(); POLAR_SEGMENTS];
    for i in 0..POLAR_SEGMENTS {
        let idx = if i < BAND_COUNT {
            i
        } else {
            (POLAR_SEGMENTS - 1) - i
        };
        let prev = bands[idx.saturating_sub(1)];
        let cur = bands[idx];
        let next = bands[(idx + 1).min(BAND_COUNT - 1)];
        let val = prev * 0.2 + cur * 0.6 + next * 0.2;

        let theta = -FRAC_PI_2 + (i as f32 / POLAR_SEGMENTS as f32) * TAU;
        let r = r_base + val * r_spike_max;
        ring_pts[i] = point(cx + px(r * theta.cos()), cy + px(r * theta.sin()));

        // Crisp radial band ticks on every even polar step (32 acoustic spokes)
        if i % 2 == 0 {
            let spike_len = 2.0f32.min(r_spike_max) + val * (r_spike_max - 1.0).max(0.0);
            let inner = point(cx + px(r_base * theta.cos()), cy + px(r_base * theta.sin()));
            let outer = point(
                cx + px((r_base + spike_len) * theta.cos()),
                cy + px((r_base + spike_len) * theta.sin()),
            );
            let mut spoke = PathBuilder::stroke(px(1.5));
            spoke.move_to(inner);
            spoke.line_to(outer);
            if let Ok(path) = spoke.build() {
                window.paint_path(path, theme::with_alpha(accent, 0.22 + 0.62 * val));
            }
        }
    }

    // Soft outer glow halo around the 64-segment acoustic ring
    let mut halo = PathBuilder::stroke(px(5.2));
    for (i, &p) in ring_pts.iter().enumerate() {
        if i == 0 {
            halo.move_to(p);
        } else {
            halo.line_to(p);
        }
    }
    halo.close();
    if let Ok(path) = halo.build() {
        window.paint_path(path, theme::with_alpha(accent, 0.16 + 0.08 * avg_energy));
    }

    // Crisp primary acoustic contour ring
    let mut contour = PathBuilder::stroke(px(2.0));
    for (i, &p) in ring_pts.iter().enumerate() {
        if i == 0 {
            contour.move_to(p);
        } else {
            contour.line_to(p);
        }
    }
    contour.close();
    if let Ok(path) = contour.build() {
        let contour_alpha = if avg_energy > 0.01 { 0.92 } else { 0.45 };
        window.paint_path(path, theme::with_alpha(accent, contour_alpha));
    }

    // Machined obsidian inner hub + precision indicator dot
    let r_hub = (r_base * 0.44).max(3.5);
    let hub_bounds = Bounds::new(
        point(cx - px(r_hub), cy - px(r_hub)),
        size(px(r_hub * 2.0), px(r_hub * 2.0)),
    );
    let mut hub = fill(hub_bounds, hsla(240.0 / 360.0, 0.10, 0.05, 0.94));
    hub.corner_radii = px(r_hub).into();
    hub.border_widths = px(1.0).into();
    hub.border_color = theme::with_alpha(theme::white(), 0.09);
    window.paint_quad(hub);

    let r_dot = (r_hub * 0.28).clamp(1.5, 3.0);
    let dot_bounds = Bounds::new(
        point(cx - px(r_dot), cy - px(r_dot)),
        size(px(r_dot * 2.0), px(r_dot * 2.0)),
    );
    window.paint_quad(
        fill(
            dot_bounds,
            theme::with_alpha(accent, 0.30 + 0.65 * avg_energy),
        )
        .corner_radii(px(r_dot)),
    );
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
    fn style_parser_recognizes_modes_and_falls_back_safely() {
        assert_eq!(VisualizerStyle::from_str("bars"), VisualizerStyle::Bars);
        assert_eq!(VisualizerStyle::from_str("wave"), VisualizerStyle::Wave);
        assert_eq!(VisualizerStyle::from_str("RADIAL"), VisualizerStyle::Radial);
        assert_eq!(VisualizerStyle::from_str("unknown"), VisualizerStyle::Bars);
    }
}
