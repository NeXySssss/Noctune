//! Falling parallax snow and wavy snowdrifts resting on UI islands & player bar.
//! Rendered purely via GPU `canvas` calls without intercepting mouse events.
use crate::theme;
use gpui::{
    Animation, AnimationExt, Bounds, Path, PathBuilder, Pixels, TransformationMatrix, canvas, div,
    hsla, point, prelude::*, px, size,
};
use std::f32::consts::TAU;
use std::{cell::RefCell, collections::HashMap, sync::LazyLock, time::{Duration, Instant}};

// A single alpha mask in the sprite atlas for every depth and display scale.
const FLAKE_MASK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16">
    <defs><radialGradient id="snow">
        <stop offset="0" stop-color="white"/>
        <stop offset=".35" stop-color="white" stop-opacity=".96"/>
        <stop offset=".56" stop-color="white" stop-opacity=".34"/>
        <stop offset="1" stop-color="white" stop-opacity="0"/>
    </radialGradient></defs>
    <circle cx="8" cy="8" r="8" fill="url(#snow)"/>
</svg>"##;

struct Flake {
    depth: f32,
    x: f32,
    y: f32,
    phase: f32,
    frequency: f32,
}

static FLAKES: LazyLock<[Flake; 60]> = LazyLock::new(|| std::array::from_fn(|i| {
    let id = i as u32 + 17;
    Flake {
        depth: hash01(id * 3 + 1),
        x: hash01(id * 3 + 2),
        y: hash01(id * 3 + 3),
        phase: hash01(id * 7 + 5) * TAU,
        frequency: 0.45 + hash01(id * 11 + 9) * 0.75,
    }
}));

#[inline]
fn hash01(mut x: u32) -> f32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    (x & 0x00ff_ffff) as f32 / 16_777_216.0
}

/// The frame clock only schedules paints. Motion follows real time even on
/// slow frames, when the window loses focus and after a trip to the tray.
pub(crate) fn render_snowfall(start: Instant, top: f32) -> impl IntoElement {
    let flakes = canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            let width = f32::from(bounds.size.width);
            let height = f32::from(bounds.size.height);
            if width < 16.0 || height < 16.0 {
                return;
            }

            // GPUI snaps the source rectangle to device pixels. Keep it fixed
            // and centered at zero, then translate by fractional device pixels.
            let dpi = window.scale_factor();
            let half = px(8.0 / dpi);
            let mask = Bounds::new(point(-half, -half), size(half + half, half + half));
            let elapsed = start.elapsed().as_secs_f64();
            let wind = (elapsed * 0.22).sin() as f32 * 14.0;
            let count = ((width * height / 21_000.) as usize).clamp(16, FLAKES.len());
            for (i, flake) in FLAKES.iter().take(count).enumerate() {
                let depth = flake.depth;
                // Normalized travel keeps flakes in place relative to the window on resize.
                let turns = elapsed * (15.0 + 26.0 * f64::from(depth)) / 860.0;
                let fall = (f64::from(flake.y) + turns).fract() as f32;
                let y = fall * (height + 16.0) - 8.0;
                let phase = elapsed * f64::from(flake.frequency) * 0.68 + f64::from(flake.phase);
                let sway = phase.sin() as f32 * (5.0 + depth * 12.0)
                    + wind * (0.35 + depth * 0.65);
                let x = (flake.x * (width + 16.0) + sway).rem_euclid(width + 16.0) - 8.0;
                let fade = theme::smoothstep(y / 32.0) * theme::smoothstep((height - y) / 42.0);
                let alpha = (0.14 + depth * 0.36) * fade;
                if alpha < 0.002 {
                    continue;
                }

                let scale = (1.05 + depth * 1.8) * dpi / 4.0;
                let transform = TransformationMatrix {
                    rotation_scale: [[scale, 0.0], [0.0, scale]],
                    translation: [
                        (f32::from(bounds.origin.x) + x) * dpi,
                        (f32::from(bounds.origin.y) + y) * dpi,
                    ],
                };
                let tint = if i % 3 == 0 {
                    hsla(210.0 / 360.0, 0.40, 0.96, alpha)
                } else {
                    hsla(0.0, 0.0, 1.0, alpha)
                };
                let _ = window.paint_svg(mask, "noctune-snowflake".into(), Some(FLAKE_MASK), transform, tint, cx);
            }
        },
    )
    .size_full();

    div()
        .absolute()
        .left_0()
        .right_0()
        .top(px(top))
        .bottom_0()
        .overflow_hidden()
        .child(flakes)
        .with_animation(
            "snowfall",
            Animation::new(Duration::from_secs(60)).repeat().with_max_fps(60.0),
            |layer, _| layer,
        )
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

fn drift_band(
    bounds: Bounds<Pixels>,
    seed: u32,
    height_scale: f32,
    y_offset: f32,
) -> Option<Path> {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    if w < 12.0 || h < 2.0 {
        return None;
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

    path.build().ok()
}

struct Cap {
    bounds: Bounds<Pixels>,
    base: Option<Path>,
    crest: Option<Path>,
}

thread_local! {
    // One entry per panel. Resizing replaces its previous geometry.
    static CAPS: RefCell<HashMap<u32, Cap>> = RefCell::new(HashMap::new());
}

/// Wavy snow cap sitting along the top lip of a rounded UI island or bar (Antigravity-style).
/// Attach to a `.relative()` parent container; uses negative top offset so it rests right on the border.
pub(crate) fn render_snow_cap(seed: u32, height_px: f32, inset_x: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            CAPS.with_borrow_mut(|caps| {
                if caps.get(&seed).is_none_or(|cap| cap.bounds != bounds) {
                    caps.insert(seed, Cap {
                        bounds,
                        base: drift_band(bounds, seed, 1.0, 0.0),
                        crest: drift_band(bounds, seed, 0.86, 0.8),
                    });
                }
                let cap = &caps[&seed];
                if let Some(base) = &cap.base {
                    window.paint_path(base.clone(), hsla(212.0 / 360.0, 0.42, 0.85, 0.92));
                }
                if let Some(crest) = &cap.crest {
                    window.paint_path(crest.clone(), hsla(210.0 / 360.0, 0.32, 0.96, 0.94));
                }
            });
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
