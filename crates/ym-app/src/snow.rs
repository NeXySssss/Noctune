//! Falling parallax snow and wavy snowdrifts resting on UI islands & player bar.
//! Rendered purely via GPU `canvas` calls without intercepting mouse events.
use crate::theme;
use gpui::{Bounds, Hsla, PathBuilder, Pixels, Window, canvas, fill, hsla, point, prelude::*, px, size};
use std::f32::consts::TAU;

const FLAKE_COUNT: usize = 84;

#[inline]
fn hash01(mut x: u32) -> f32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    (x & 0x00ff_ffff) as f32 / 16_777_216.0
}

/// Full-window parallax snowfall overlay (3 depth layers, gentle wind sway, zero click interception).
pub(crate) fn render_snowfall(time: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let width = f32::from(bounds.size.width);
            let height = f32::from(bounds.size.height);
            if width < 16.0 || height < 16.0 {
                return;
            }

            let wind_base = (time * 0.22).sin() * 14.0;

            for i in 0..FLAKE_COUNT {
                let id = (i as u32).wrapping_add(17);
                let depth = hash01(id * 3 + 1); // 0.0 = far, 1.0 = near
                let x0 = hash01(id * 3 + 2);
                let y0 = hash01(id * 3 + 3);
                let phase = hash01(id * 7 + 5) * TAU;
                let sway_freq = 0.45 + hash01(id * 11 + 9) * 0.75;

                // Speed (px/s), radius (px), sway amplitude (px), alpha scale with depth
                let speed = 16.0 + depth * 34.0;
                let radius = 0.85 + depth * 1.95;
                let sway_amp = 6.0 + depth * 16.0;
                let base_alpha = 0.14 + depth * 0.36;

                let y = (y0 * height + time * speed).rem_euclid(height + 16.0) - 8.0;
                let sway = (time * sway_freq + phase).sin() * sway_amp
                    + wind_base * (0.35 + depth * 0.65);
                let x = (x0 * width + sway).rem_euclid(width + 16.0) - 8.0;

                // Soft fade at very top & bottom edges so flakes never pop abruptly
                let edge_fade = (y / 28.0).clamp(0.0, 1.0) * ((height - y) / 36.0).clamp(0.0, 1.0);
                let alpha = base_alpha * edge_fade;
                if alpha < 0.01 {
                    continue;
                }

                // Faint cool halo on foreground flakes for crisp soft-focus depth
                if depth > 0.68 {
                    let hr = radius * 1.9;
                    let hrect = Bounds::new(
                        bounds.origin + point(px(x - hr), px(y - hr)),
                        size(px(2.0 * hr), px(2.0 * hr)),
                    );
                    window.paint_quad(
                        fill(hrect, hsla(208.0 / 360.0, 0.55, 0.90, alpha * 0.24))
                            .corner_radii(px(hr)),
                    );
                }

                let rect = Bounds::new(
                    bounds.origin + point(px(x - radius), px(y - radius)),
                    size(px(2.0 * radius), px(2.0 * radius)),
                );
                let tint = if i % 3 == 0 {
                    hsla(210.0 / 360.0, 0.40, 0.96, alpha)
                } else {
                    hsla(0.0, 0.0, 1.0, alpha)
                };
                window.paint_quad(fill(rect, tint).corner_radii(px(radius)));
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

/// Evaluate an organic snowdrift height profile in `[0.0, 1.0]` at normalized horizontal position `u`.
fn drift_profile(u: f32, seed: u32) -> f32 {
    let p1 = hash01(seed * 13 + 1) * TAU;
    let p2 = hash01(seed * 17 + 3) * TAU;
    let p3 = hash01(seed * 29 + 7) * TAU;
    let p4 = hash01(seed * 41 + 11) * TAU;

    let w1 = 0.5 + 0.5 * (u * TAU * 4.5 + p1).sin();
    let w2 = 0.5 + 0.5 * (u * TAU * 9.2 + p2).cos();
    let w3 = 0.5 + 0.5 * (u * TAU * 15.8 + p3).sin();
    let w4 = 0.5 + 0.5 * (u * TAU * 23.0 + p4).cos();

    let raw = 0.44 + 0.24 * w1 + 0.16 * w2 + 0.10 * w3 + 0.06 * w4;

    // Smooth rounded taper into both corners so the drift hugs the card radius cleanly
    let edge = (u / 0.045).min((1.0 - u) / 0.045).clamp(0.0, 1.0);
    raw * theme::smoothstep(edge)
}

fn paint_drift_band(
    bounds: Bounds<Pixels>,
    seed: u32,
    height_scale: f32,
    y_offset: f32,
    color: Hsla,
    window: &mut Window,
) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    if w < 12.0 || h < 2.0 {
        return;
    }

    let steps = ((w / 14.0).round() as usize).clamp(16, 84);
    let base_y = h;
    let max_h = (h - 1.0).max(2.0) * height_scale;

    let at = |x: f32, y: f32| bounds.origin + point(px(x), px(y));
    let mut path = PathBuilder::fill();
    path.move_to(at(0.0, base_y));

    let mut prev_x = 0.0f32;
    let mut prev_y = base_y;
    for s in 1..=steps {
        let u = s as f32 / steps as f32;
        let x = u * w;
        let y = (base_y - drift_profile(u, seed) * max_h + y_offset).clamp(0.0, base_y);
        let mid_x = (prev_x + x) * 0.5;
        let mid_y = (prev_y + y) * 0.5;
        path.curve_to(at(mid_x, mid_y), at(prev_x, prev_y));
        prev_x = x;
        prev_y = y;
    }
    path.line_to(at(w, base_y));
    path.close();

    if let Ok(built) = path.build() {
        window.paint_path(built, color);
    }
}

/// Wavy snow cap sitting along the top lip of a rounded UI island or bar (Antigravity-style).
/// Attach to a `.relative()` parent container; uses negative top offset so it rests right on the border.
pub(crate) fn render_snow_cap(seed: u32, height_px: f32, inset_x: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            // 1. Subtle cool ice-blue lower body (gives natural 3D depth along the card border)
            paint_drift_band(
                bounds,
                seed,
                1.0,
                0.0,
                hsla(212.0 / 360.0, 0.42, 0.85, 0.92),
                window,
            );
            // 2. Bright frosted-white upper crest highlight
            paint_drift_band(
                bounds,
                seed,
                0.86,
                0.8,
                hsla(210.0 / 360.0, 0.32, 0.96, 0.94),
                window,
            );
        },
    )
    .absolute()
    .top(px(-height_px + 1.5))
    .left(px(inset_x))
    .right(px(inset_x))
    .h(px(height_px))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drift_profile_tapers_smoothly_at_corners_and_stays_bounded() {
        assert_eq!(drift_profile(0.0, 42), 0.0);
        assert_eq!(drift_profile(1.0, 42), 0.0);
        for i in 1..100 {
            let u = i as f32 / 100.0;
            let v = drift_profile(u, 42);
            assert!((0.0..=1.0).contains(&v), "out of range at u={u}: {v}");
        }
        assert!(drift_profile(0.5, 42) > 0.35);
    }
}
