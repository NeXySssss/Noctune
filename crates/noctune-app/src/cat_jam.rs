//! Cult-favorite BPM-synced head-bobbing cat ("CatJam") for the player bar.
//! Rendered purely via GPUI 0.3 `canvas` (`fill` + `PathBuilder`).

use crate::theme;
use gpui::{
    Bounds, Hsla, PathBuilder, Pixels, Point, Window, canvas, fill, hsla, point, prelude::*, px,
    size,
};
use std::f32::consts::TAU;

#[derive(Debug, Clone, Copy)]
struct BeatMotion {
    /// Normalized sharp beat-peak bob in `0.0..=1.0` (`0.0` at rest, `1.0` on downbeat).
    bob_norm: f32,
    /// Alternating-beat horizontal sway in virtual units (`-2.2..=2.2`).
    sway: f32,
    /// Subtle alternating-beat head tilt angle in radians.
    tilt_rad: f32,
}

#[inline]
fn compute_beat_motion(anim_clock: f32, bpm: f32, is_playing: bool) -> BeatMotion {
    if !is_playing {
        return BeatMotion {
            bob_norm: 0.0,
            sway: 0.0,
            tilt_rad: 0.0,
        };
    }

    let clock = if anim_clock.is_finite() {
        anim_clock
    } else {
        0.0
    };
    let clamped_bpm = if bpm.is_finite() {
        bpm.clamp(60.0, 200.0)
    } else {
        120.0
    };

    let phi = clock * (clamped_bpm / 60.0) * TAU;
    let wave = (0.5 - 0.5 * phi.cos()).clamp(0.0, 1.0);
    let bob_norm = wave.powf(1.6).clamp(0.0, 1.0);
    let half_sin = (phi * 0.5).sin();
    let sway = half_sin * 2.2;
    let tilt_rad = half_sin * 0.11;

    BeatMotion {
        bob_norm,
        sway,
        tilt_rad,
    }
}

/// Render a BPM-synced head-bobbing cat badge for the player bar (`size_px` around `28.0..34.0`).
///
/// When `is_playing` is `true`, the cat nods sharply on every beat, sways gently on alternating
/// beats, and squints happily at the beat peak. When paused, it rests cleanly in a neutral pose.
pub fn render_cat_jam(
    anim_clock: f32,
    bpm: f32,
    is_playing: bool,
    accent: Hsla,
    size_px: f32,
) -> impl IntoElement {
    let dim = if size_px.is_finite() {
        size_px.clamp(16.0, 128.0)
    } else {
        32.0
    };
    let motion = compute_beat_motion(anim_clock, bpm, is_playing);

    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let w = f32::from(bounds.size.width);
            let h = f32::from(bounds.size.height);
            let s = w.min(h);
            if !s.is_finite() || s < 12.0 {
                return;
            }
            paint_cat(bounds, s, motion, is_playing, accent, window);
        },
    )
    .w(px(dim))
    .h(px(dim))
    .flex_shrink_0()
}

fn paint_cat(
    bounds: Bounds<Pixels>,
    s: f32,
    motion: BeatMotion,
    is_playing: bool,
    accent: Hsla,
    window: &mut Window,
) {
    // Center a 32×32 virtual coordinate system inside `bounds`
    let k = s / 32.0;
    let ox = f32::from(bounds.origin.x) + (f32::from(bounds.size.width) - s) * 0.5;
    let oy = f32::from(bounds.origin.y) + (f32::from(bounds.size.height) - s) * 0.5;

    let to_screen = |vx: f32, vy: f32| -> Point<Pixels> { point(px(ox + vx * k), px(oy + vy * k)) };

    // Subtle soft accent backdrop halo pulsing gently on the beat
    if is_playing {
        let halo_r = s * 0.46;
        let halo_cx = ox + 16.0 * k;
        let halo_cy = oy + 17.5 * k;
        let halo_rect = Bounds::new(
            point(px(halo_cx - halo_r), px(halo_cy - halo_r)),
            size(px(halo_r * 2.0), px(halo_r * 2.0)),
        );
        window.paint_quad(
            fill(
                halo_rect,
                theme::with_alpha(accent, 0.05 + 0.12 * motion.bob_norm),
            )
            .corner_radii(px(halo_r)),
        );
    }

    // Palette tuned for high clarity on dark player bars
    let fur_main = hsla(40.0 / 360.0, 0.14, 0.94, 0.97);
    let fur_shoulder = hsla(40.0 / 360.0, 0.12, 0.86, 0.94);
    let inner_ear = theme::with_alpha(accent, 0.52);
    let ink = hsla(240.0 / 360.0, 0.16, 0.10, 0.96);
    let nose_color = theme::lerp_hsla(hsla(350.0 / 360.0, 0.65, 0.64, 0.95), accent, 0.35);
    let whisker_color = theme::with_alpha(theme::white(), 0.56);

    // Subtle grounded shoulders at the bottom so the head visibly bobs relative to the torso
    let body_sway = motion.sway * 0.18;
    let body_bob = motion.bob_norm * 0.7;
    let mut shoulders = PathBuilder::fill();
    shoulders.move_to(to_screen(9.6 + body_sway, 30.0));
    shoulders.curve_to(
        to_screen(16.0 + body_sway, 23.2 + body_bob),
        to_screen(10.2 + body_sway, 24.0 + body_bob),
    );
    shoulders.curve_to(
        to_screen(22.4 + body_sway, 30.0),
        to_screen(21.8 + body_sway, 24.0 + body_bob),
    );
    shoulders.close();
    if let Ok(path) = shoulders.build() {
        window.paint_path(path, fur_shoulder);
    }

    // Head transform: rotate around neck pivot (16, 22) then translate by (sway, bob)
    let pivot_x = 16.0f32;
    let pivot_y = 22.0f32;
    let (sin_t, cos_t) = motion.tilt_rad.sin_cos();
    let bob_y = motion.bob_norm * 3.3;
    let sway_x = motion.sway * 0.65;

    let head_pt = |vx: f32, vy: f32| -> Point<Pixels> {
        let dx = vx - pivot_x;
        let dy = vy - pivot_y;
        let rx = pivot_x + dx * cos_t - dy * sin_t + sway_x;
        let ry = pivot_y + dx * sin_t + dy * cos_t + bob_y;
        to_screen(rx, ry)
    };

    // 1. Pointed outer ears
    paint_triangle(
        window,
        head_pt(7.2, 15.2),
        head_pt(6.6, 5.6),
        head_pt(13.8, 10.6),
        fur_main,
    );
    paint_triangle(
        window,
        head_pt(24.8, 15.2),
        head_pt(25.4, 5.6),
        head_pt(18.2, 10.6),
        fur_main,
    );

    // 2. Soft accent inner-ear tint
    paint_triangle(
        window,
        head_pt(8.6, 13.6),
        head_pt(8.2, 8.0),
        head_pt(12.2, 11.1),
        inner_ear,
    );
    paint_triangle(
        window,
        head_pt(23.4, 13.6),
        head_pt(23.8, 8.0),
        head_pt(19.8, 11.1),
        inner_ear,
    );

    // 3. Rounded cat head with slightly fuller cheeks
    const HEAD_STEPS: usize = 24;
    let mut head = PathBuilder::fill();
    for i in 0..HEAD_STEPS {
        let a = (i as f32 / HEAD_STEPS as f32) * TAU;
        let (sa, ca) = a.sin_cos();
        let rx = if sa > 0.0 { 9.5 } else { 8.8 };
        let ry = 7.4;
        let p = head_pt(16.0 + ca * rx, 16.4 + sa * ry);
        if i == 0 {
            head.move_to(p);
        } else {
            head.line_to(p);
        }
    }
    head.close();
    if let Ok(path) = head.build() {
        window.paint_path(path, fur_main);
    }

    // 4. Lively eyes: happy squinting arcs at the beat peak, bright round eyes otherwise
    if is_playing && motion.bob_norm > 0.55 {
        let eye_w = px((1.65 * k).max(1.15));

        let mut left_eye = PathBuilder::stroke(eye_w);
        left_eye.move_to(head_pt(10.3, 16.6));
        left_eye.curve_to(head_pt(13.9, 16.6), head_pt(12.1, 14.2));
        if let Ok(path) = left_eye.build() {
            window.paint_path(path, ink);
        }

        let mut right_eye = PathBuilder::stroke(eye_w);
        right_eye.move_to(head_pt(18.1, 16.6));
        right_eye.curve_to(head_pt(21.7, 16.6), head_pt(19.9, 14.2));
        if let Ok(path) = right_eye.build() {
            window.paint_path(path, ink);
        }
    } else {
        // Slight vertical squash anticipation right before the beat peak
        let squash = if is_playing {
            1.0 - motion.bob_norm * 0.25
        } else {
            1.0
        };
        let eye_rx = (1.6 * k).max(1.1);
        let eye_ry = (1.6 * k * squash).max(0.95);

        for ex in [12.1f32, 19.9f32] {
            let center = head_pt(ex, 16.0);
            let rect = Bounds::new(
                point(center.x - px(eye_rx), center.y - px(eye_ry)),
                size(px(eye_rx * 2.0), px(eye_ry * 2.0)),
            );
            window.paint_quad(fill(rect, ink).corner_radii(px(eye_ry)));

            // Crisp catchlight glint so eyes feel alive
            let glint_r = (0.52 * k).max(0.5);
            let glint_center = head_pt(ex - 0.45, 15.45);
            let glint = Bounds::new(
                point(glint_center.x - px(glint_r), glint_center.y - px(glint_r)),
                size(px(glint_r * 2.0), px(glint_r * 2.0)),
            );
            window.paint_quad(fill(glint, theme::white()).corner_radii(px(glint_r)));
        }
    }

    // 5. Tiny inverted-triangle nose
    paint_triangle(
        window,
        head_pt(15.0, 18.0),
        head_pt(17.0, 18.0),
        head_pt(16.0, 19.2),
        nose_color,
    );

    // 6. Subtle little 'w' cat mouth
    let mut mouth = PathBuilder::stroke(px((1.0 * k).max(0.85)));
    mouth.move_to(head_pt(14.2, 19.9));
    mouth.curve_to(head_pt(16.0, 19.2), head_pt(15.1, 20.7));
    mouth.curve_to(head_pt(17.8, 19.9), head_pt(16.9, 20.7));
    if let Ok(path) = mouth.build() {
        window.paint_path(path, theme::with_alpha(ink, 0.78));
    }

    // 7. Delicate side whiskers
    let whisker_stroke = px((0.9 * k).max(0.75));
    let whisker_pairs = [
        ((8.2, 17.5), (3.4, 16.7)),
        ((8.4, 19.1), (3.8, 19.8)),
        ((23.8, 17.5), (28.6, 16.7)),
        ((23.6, 19.1), (28.2, 19.8)),
    ];
    for ((x0, y0), (x1, y1)) in whisker_pairs {
        let mut w_path = PathBuilder::stroke(whisker_stroke);
        w_path.move_to(head_pt(x0, y0));
        w_path.line_to(head_pt(x1, y1));
        if let Ok(path) = w_path.build() {
            window.paint_path(path, whisker_color);
        }
    }
}

fn paint_triangle(
    window: &mut Window,
    a: Point<Pixels>,
    b: Point<Pixels>,
    c: Point<Pixels>,
    color: Hsla,
) {
    let mut tri = PathBuilder::fill();
    tri.move_to(a);
    tri.line_to(b);
    tri.line_to(c);
    tri.close();
    if let Ok(path) = tri.build() {
        window.paint_path(path, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beat_bob_stays_finite_and_bounded() {
        for bpm in [
            0.0,
            40.0,
            60.0,
            96.0,
            128.0,
            174.0,
            200.0,
            320.0,
            f32::NAN,
            f32::INFINITY,
        ] {
            for step in 0..120 {
                let t = step as f32 * 0.037;
                let m = compute_beat_motion(t, bpm, true);
                assert!(
                    m.bob_norm.is_finite() && (0.0..=1.0).contains(&m.bob_norm),
                    "bob_norm out of bounds for bpm={bpm}, t={t}: {}",
                    m.bob_norm
                );
                assert!(m.sway.is_finite() && m.sway.abs() <= 2.2001);
                assert!(m.tilt_rad.is_finite() && m.tilt_rad.abs() <= 0.12);
            }
        }

        // Non-finite clock and paused state settle cleanly
        let nan_clock = compute_beat_motion(f32::NAN, 120.0, true);
        assert!(nan_clock.bob_norm.is_finite() && (0.0..=1.0).contains(&nan_clock.bob_norm));

        let paused = compute_beat_motion(1.23, 128.0, false);
        assert_eq!(paused.bob_norm, 0.0);
        assert_eq!(paused.sway, 0.0);
        assert_eq!(paused.tilt_rad, 0.0);

        // At half-beat (phi = PI) bob peaks at 1.0
        let peak = compute_beat_motion(0.25, 120.0, true);
        assert!((peak.bob_norm - 1.0).abs() < 1e-5);
    }
}
