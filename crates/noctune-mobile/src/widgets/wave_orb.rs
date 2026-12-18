//! Render the soft wave into one small reusable texture. Text, controls and scrolling stay native.

use crate::state::render_snapshot;
use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    set_type_default() do #(DrawWaveOrb::script_shader(vm)){
        ..mod.draw.DrawQuad
        orb: texture_2d(float)
        pixel: fn() {
            return self.orb.sample(self.pos)
        }
    }

    mod.widgets.WaveOrbBase = #(WaveOrb::register_widget(vm))
    mod.widgets.WaveOrb = set_type_default() do mod.widgets.WaveOrbBase{
        width: Fill
        height: Fill
    }
}

#[derive(Script, ScriptHook)]
#[repr(C)]
pub struct DrawWaveOrb {
    #[deref]
    draw_super: DrawQuad,
}

#[derive(Script, ScriptHook, Widget)]
pub struct WaveOrb {
    #[uid]
    uid: WidgetUid,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[redraw]
    #[live]
    draw_bg: DrawWaveOrb,
    #[rust]
    texture: Option<Texture>,
    #[live]
    classic: bool,
    #[rust]
    last_sample: Option<(f32, f32)>,
    #[rust]
    time: f32,
    #[rust]
    active: f32,
    #[rust]
    last_time: f64,
    #[rust]
    animating: bool,
    #[rust]
    next_frame: NextFrame,
    #[rust]
    area: Area,
}

// The glow is deliberately diffuse. Filtering a 72 x 72 premultiplied
// texture avoids evaluating angular harmonics for a million pixels every
// time the feed scrolls, even on a paused track.
const SIDE: usize = 72;

fn fade(a: f32, b: f32, x: f32) -> f32 {
    let v = ((x - a) / (b - a)).clamp(0.0, 1.0);
    1.0 - v * v * (3.0 - 2.0 * v)
}

fn paint_glow(pixels: &mut [u32], t: f32, aspect: f32, classic: bool) {
    let (sin, cos) = t.sin_cos();
    let (sin3, cos3) = (t * 1.3).sin_cos();
    let (sin1, cos1) = (t * 0.37).sin_cos();
    let scale_x = aspect.max(1.0) * 1.06;
    let scale_y = (1.0 / aspect).max(1.0) * 1.06;
    let coord = |i: usize| (2.0 * i as f32 + 1.0) / SIDE as f32 - 1.0;
    for (row, line) in pixels.chunks_exact_mut(SIDE).enumerate() {
        let v = coord(row);
        let edge = fade(0.62, 1.0, v.abs());
        let y = (v + 0.08) * scale_y;
        for (i, pixel) in line.iter_mut().enumerate() {
            let x = coord(i) * scale_x;
            let radius = (x*x + y*y).sqrt();
            if radius >= 1.04 {
                *pixel = 0;
                continue;
            }
            let inv = radius.max(0.025).recip();
            let (nx, ny) = (x * inv, y * inv);
            let (x2, y2) = (nx * nx - ny * ny, 2.0 * nx * ny);
            let s4 = 2.0 * x2 * y2 * cos + (x2 * x2 - y2 * y2) * sin;
            let c3 = (x2 * nx - y2 * ny) * cos3 + (x2 * ny + y2 * nx) * sin3;
            let r = radius + 0.055 * s4 + 0.037 * c3;
            let heat = fade(0.17, 0.73, r + 0.075 * (y2 * cos + x2 * sin));
            let rim = 0.5 + 0.45 * (ny * cos1 + nx * sin1);
            let core = 0.5 + 0.5 * (nx * cos + ny * sin);
            if classic {
                let alpha = fade(0.42, 0.94, r) * edge * 255.0;
                let channel = |cold: f32, hot: f32| ((cold + heat * (hot - cold)) * alpha).round() as u32;
                *pixel = (alpha.round() as u32) << 24
                    | channel(0.62 + 0.38 * rim, 1.0) << 16
                    | channel(0.02 + 0.14 * rim, 0.52 + 0.27 * core) << 8
                    | channel(0.52 - 0.34 * rim, 0.08 + 0.07 * core);
                continue;
            }
            let rim_r = 0.290 + 0.490 * rim;
            let rim_g = 0.094 + 0.146 * rim;
            let rim_b = 0.051 + 0.029 * rim;
            let core_r = 1.0;
            let core_g = 0.420 + 0.184 * core;
            let core_b = 0.173 + 0.129 * core;

            let mask = fade(0.42, 0.94, r) * edge;
            let ring_fade = fade(0.70, 0.98, radius);
            let ring_outer = fade(0.014, 0.036, (radius - 0.72).abs()) * 0.08 * ring_fade;
            let ring_inner = fade(0.012, 0.032, (radius - 0.48).abs()) * 0.22 * ring_fade;

            let alpha_f = (mask + ring_outer + ring_inner).clamp(0.0, 1.0);
            let col_r = ((rim_r + heat * (core_r - rim_r)) * mask + ring_outer + ring_inner)
                .clamp(0.0, alpha_f);
            let col_g = ((rim_g + heat * (core_g - rim_g)) * mask
                + 0.94 * ring_outer
                + 0.420 * ring_inner)
                .clamp(0.0, alpha_f);
            let col_b = ((rim_b + heat * (core_b - rim_b)) * mask
                + 0.91 * ring_outer
                + 0.173 * ring_inner)
                .clamp(0.0, alpha_f);

            let a = (alpha_f * 255.0).round() as u32;
            let pr = ((col_r * 255.0).round() as u32).min(a);
            let pg = ((col_g * 255.0).round() as u32).min(a);
            let pb = ((col_b * 255.0).round() as u32).min(a);
            *pixel = (a << 24) | (pr << 16) | (pg << 8) | pb;
        }
    }
}

impl WaveOrb {
    pub fn should_animate(
        visible: bool,
        foreground: bool,
        reduce_motion: bool,
        is_playing: bool,
        active: f32,
    ) -> bool {
        visible && foreground && !reduce_motion && (is_playing || active >= 0.005)
    }

    pub fn step_dt(last_time: &mut f64, now_time: f64) -> f32 {
        let dt = if *last_time <= 0.0 {
            0.0
        } else {
            (now_time - *last_time).clamp(0.0, 0.05) as f32
        };
        *last_time = now_time;
        dt
    }
}

impl Widget for WaveOrb {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _scope: &mut Scope) {
        if matches!(event, Event::Background | Event::Pause) {
            self.animating = false;
            self.last_time = 0.0;
            return;
        }
        if let Event::NextFrame(ne) = event {
            if !self.animating || !ne.set.contains(&self.next_frame) {
                return;
            }
            let area = self.area.rect(cx);
            if area.pos.y + area.size.y <= 0.0 {
                self.animating = false;
                self.last_time = 0.0;
                return;
            }
            let (visible, foreground, reduce_motion, is_playing) = {
                let snap = render_snapshot().read();
                (
                    snap.wave_visible,
                    snap.foreground,
                    snap.reduce_motion,
                    snap.is_playing,
                )
            };
            if !visible || !foreground || reduce_motion {
                self.animating = false;
                self.last_time = 0.0;
                return;
            }

            let dt = Self::step_dt(&mut self.last_time, ne.time);
            let target = if is_playing { 1.0 } else { 0.0 };
            self.active += (target - self.active) * (1.0 - (-6.0 * dt).exp());
            self.time += dt * (0.50 + self.active * 0.56);

            if !is_playing && self.active < 0.005 {
                self.active = 0.0;
                self.animating = false;
                self.last_time = 0.0;
                self.area.redraw(cx);
                return;
            }

            self.area.redraw(cx);
            self.next_frame = cx.new_next_frame();
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        if super::outside_viewport(cx, walk) {
            self.animating = false;
            self.last_time = 0.0;
            cx.walk_turtle_with_area(&mut self.area, walk);
            return DrawStep::done();
        }
        let (visible, foreground, reduce_motion, is_playing) = {
            let snap = render_snapshot().read();
            (
                snap.wave_visible,
                snap.foreground,
                snap.reduce_motion,
                snap.is_playing,
            )
        };
        if !self.animating
            && Self::should_animate(visible, foreground, reduce_motion, is_playing, self.active)
        {
            self.animating = true;
            self.last_time = 0.0;
            self.next_frame = cx.new_next_frame();
        }

        cx.begin_turtle(walk, self.layout);
        let rect = cx.turtle().rect();
        if rect.size.x > 0.0 && rect.size.y > 0.0 {
            let aspect = (rect.size.x / rect.size.y) as f32;
            let texture = self.texture.get_or_insert_with(|| {
                Texture::new_with_format(cx, TextureFormat::VecBGRAu8_32 {
                    width: SIDE,
                    height: SIDE,
                    data: Some(vec![0; SIDE * SIDE]),
                    updated: TextureUpdated::Full,
                })
            });
            if self.last_sample != Some((self.time, aspect)) {
                let mut pixels = texture.take_vec_u32(cx);
                paint_glow(&mut pixels, self.time, aspect, self.classic);
                texture.put_back_vec_u32(cx, pixels, None);
                self.last_sample = Some((self.time, aspect));
            }
            self.draw_bg.draw_vars.set_texture(0, texture);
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
    fn texture_is_premultiplied_and_stable_at_rest() {
        let mut pixels = vec![0; SIDE * SIDE];
        paint_glow(&mut pixels, 0.0, 1.0, false);
        let first = pixels.clone();
        assert_eq!(pixels[0], 0);
        assert_eq!(pixels[SIDE * SIDE / 2 + SIDE / 2] >> 24, 255);
        for &pixel in &pixels {
            let a = pixel >> 24;
            assert!([0, 8, 16].into_iter().all(|shift| (pixel >> shift) & 255 <= a));
        }
        paint_glow(&mut pixels, 0.0, 1.0, false);
        assert_eq!(first, pixels);
        paint_glow(&mut pixels, 1.0, 1.0, false);
        assert_ne!(first, pixels);
    }

    #[test]
    fn paused_orb_stops_scheduling_frames_once_settled() {
        assert!(!WaveOrb::should_animate(true, true, false, false, 0.0));
        assert!(!WaveOrb::should_animate(true, true, false, false, 0.004));
        assert!(WaveOrb::should_animate(true, true, false, false, 0.25));
        assert!(WaveOrb::should_animate(true, true, false, true, 0.0));
        assert!(!WaveOrb::should_animate(false, true, false, true, 1.0));
        assert!(!WaveOrb::should_animate(true, false, false, true, 1.0));
        assert!(!WaveOrb::should_animate(true, true, true, true, 1.0));
    }

    #[test]
    fn first_frame_dt_is_zero_and_subsequent_frames_clamp() {
        let mut last = 0.0;
        assert_eq!(WaveOrb::step_dt(&mut last, 12.5), 0.0);
        assert_eq!(last, 12.5);
        assert!((WaveOrb::step_dt(&mut last, 12.516) - 0.016).abs() < 1e-6);
        assert_eq!(WaveOrb::step_dt(&mut last, 15.0), 0.05);
    }

    #[test]
    fn idle_shutdown_converges_to_zero_fps_within_one_second() {
        let mut active: f32 = 1.0;
        let dt: f32 = 1.0 / 60.0;
        let mut frames = 0usize;
        while WaveOrb::should_animate(true, true, false, false, active) && frames < 120 {
            active += (0.0 - active) * (1.0 - (-6.0 * dt).exp());
            frames += 1;
            if active < 0.005 {
                active = 0.0;
                break;
            }
        }
        assert!(frames < 65);
        assert!(!WaveOrb::should_animate(true, true, false, false, active));
    }
}
