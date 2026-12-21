//! Crisp analytical GPU wave field for the Home hero card.
//! Zero CPU texture blits, resolution-independent at any DPI, and 0 FPS while idle.

use crate::state::render_snapshot;
use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    set_type_default() do #(DrawWaveOrb::script_shader(vm)){
        ..mod.draw.DrawQuad
        phase: 0.0
        energy: 0.0
        classic_mode: 0.0
        cloud_mode: 0.0
        cloud_drift: #x00000000
        cloud_spin: #x00000000
        accent_col: #xff6b2c
        secondary_col: #x38d9a9
        pixel: fn() {
            let size = max(self.rect_size, vec2(1.0, 1.0))
            let p = self.pos * size
            let accent = self.accent_col.rgb
            let secondary = self.secondary_col.rgb
            let t = self.phase
            let e = clamp(self.energy, 0.0, 1.0)

            if self.cloud_mode > 0.5 {
                // Restore the original Classic field, not a circular halo or a bitmap.
                let uv = self.pos * 2.0 - vec2(1.0, 1.0)
                let min_dim = min(size.x, size.y)
                let q = vec2(uv.x, uv.y + 0.08) * (size / min_dim) * 1.06
                let radius = length(q)
                let n = q / max(radius, 0.025)
                let x2 = n.x * n.x - n.y * n.y
                let y2 = 2.0 * n.x * n.y
                let s4 = 2.0 * x2 * y2 * self.cloud_drift.x
                    + (x2 * x2 - y2 * y2) * self.cloud_drift.y
                let c3 = (x2 * n.x - y2 * n.y) * self.cloud_drift.z
                    + (x2 * n.y + y2 * n.x) * self.cloud_drift.w
                let r = radius + 0.055 * s4 + 0.037 * c3
                let heat = 1.0 - smoothstep(0.17, 0.73, r + 0.075 * (y2 * self.cloud_drift.x + x2 * self.cloud_drift.y))
                let rim = mix(
                    vec3(0.62, 0.02, 0.52),
                    vec3(1.0, 0.16, 0.18),
                    0.5 + 0.45 * (n.y * self.cloud_spin.x + n.x * self.cloud_spin.y)
                )
                let core = mix(
                    vec3(1.0, 0.52, 0.08),
                    vec3(1.0, 0.79, 0.15),
                    0.5 + 0.5 * (n.x * self.cloud_drift.x + n.y * self.cloud_drift.y)
                )
                let mask = (1.0 - smoothstep(0.42, 0.94, r))
                    * (1.0 - smoothstep(0.62, 1.0, abs(uv.y)))
                return vec4(mix(rim, core, heat) * mask, mask)
            }

            if self.classic_mode > 0.5 {
                let center = vec2(size.x * 0.5, size.y * 0.44)
                let d = p - center
                let dist = length(d)
                let dir = d / max(dist, 0.001)
                let scale = max(min(size.x, size.y), 80.0)

                let c1 = cos(t * 0.8)
                let s1 = sin(t * 0.8)
                let drift = vec2(c1, s1) * (scale * 0.06 * (0.3 + e))
                let d_warm = length(p - (center + drift))
                let d_cool = length(p - (center - drift * 1.3))

                let warm_glow = exp(-d_warm * d_warm / (scale * scale * 0.34)) * (0.42 + 0.14 * e)
                let cool_glow = exp(-d_cool * d_cool / (scale * scale * 0.55)) * (0.24 + 0.08 * e)

                let r1 = scale * (0.28 + 0.015 * e * sin(t * 2.2))
                let r2 = scale * (0.42 + 0.02 * e * cos(t * 1.7))
                let arc1 = smoothstep(-0.35, 0.85, dir.x * c1 + dir.y * s1)
                let arc2 = smoothstep(-0.20, 0.90, -dir.x * s1 + dir.y * c1)

                let ring1 = (1.0 - smoothstep(0.0, 1.35, abs(dist - r1))) * (0.10 + 0.36 * arc1)
                let ring2 = (1.0 - smoothstep(0.0, 1.25, abs(dist - r2))) * (0.06 + 0.20 * arc2)

                let col = accent * (warm_glow + ring1) + secondary * (cool_glow + ring2 * 0.7)
                let alpha = clamp(warm_glow * 0.85 + cool_glow * 0.65 + ring1 + ring2, 0.0, 0.92)
                let clamped = min(col, vec3(alpha, alpha, alpha))
                let edge_fade = smoothstep(0.0, 36.0, p.y)
                    * smoothstep(0.0, 44.0, size.y - p.y)
                    * smoothstep(0.0, 20.0, p.x)
                    * smoothstep(0.0, 20.0, size.x - p.x)
                return vec4(clamped * edge_fade, alpha * edge_fade)
            }

            // Monolith editorial wave: crisp vinyl-inspired orbital rings centered on the right Play disc
            let center = vec2(size.x - 49.0, size.y * 0.5)
            let d = p - center
            let dist = length(d)
            let dir = d / max(dist, 0.001)

            // Smooth atmospheric gradient bleeding softly from the Play disc across the matte card
            let core_glow = exp(-dist * dist / (76.0 * 76.0)) * (0.34 + 0.14 * e)
            let wide_glow = exp(-dist * dist / (190.0 * 190.0)) * (0.16 + 0.06 * e)

            // Subtle breathing amplitude while playing
            let breath = sin(t * 2.1) * (1.8 * e)
            let r1 = 37.0 + breath * 0.6
            let r2 = 54.0 + breath * 1.0
            let r3 = 74.0 + breath * 1.3
            let r4 = 98.0

            let c1 = cos(t * 0.85 - 0.6)
            let s1 = sin(t * 0.85 - 0.6)
            let c2 = cos(-t * 0.55 + 1.4)
            let s2 = sin(-t * 0.55 + 1.4)

            // Smooth glowing arc segments (zero atan seam, crisp sub-pixel 1.2dp strokes)
            let arc1 = smoothstep(-0.25, 0.82, dir.x * c1 + dir.y * s1)
            let arc2 = smoothstep(0.05, 0.92, dir.x * c2 + dir.y * s2)

            let stroke1 = 1.0 - smoothstep(0.0, 1.45, abs(dist - r1))
            let halo1 = exp(-abs(dist - r1) * 0.24) * 0.14 * arc1 * (0.65 + 0.55 * e)
            let ring1 = stroke1 * (0.12 + 0.58 * arc1) + halo1

            let stroke2 = 1.0 - smoothstep(0.0, 1.20, abs(dist - r2))
            let ring2 = stroke2 * (0.07 + 0.26 * arc2)

            let stroke3 = 1.0 - smoothstep(0.0, 1.05, abs(dist - r3))
            let ring3 = stroke3 * (0.045 + 0.08 * arc1)

            let stroke4 = 1.0 - smoothstep(0.0, 1.0, abs(dist - r4))
            let ring4 = stroke4 * 0.03

            let warm_ivory = vec3(0.953, 0.937, 0.910)
            let col = accent * (core_glow + wide_glow + ring1 + ring2 * 0.85)
                + warm_ivory * (ring3 + ring4 + stroke1 * arc1 * 0.16)
            let alpha = clamp(core_glow + wide_glow + ring1 + ring2 + ring3 + ring4, 0.0, 0.95)
            let clamped = min(col, vec3(alpha, alpha, alpha))

            // Match WaveHero's 18dp rounded top corners (inset 1dp inside 1dp hairline border)
            // and softly dissolve the bottom edge into #111114 so there is no horizontal seam.
            let cr = 17.5
            let mut corner_mask = 1.0
            if p.y < cr {
                if p.x < cr {
                    corner_mask = 1.0 - smoothstep(cr - 1.2, cr + 0.3, length(p - vec2(cr, cr)))
                } else if p.x > size.x - cr {
                    corner_mask = 1.0 - smoothstep(cr - 1.2, cr + 0.3, length(p - vec2(size.x - cr, cr)))
                }
            }
            let edge_mask = smoothstep(0.5, 2.0, p.x)
                * smoothstep(0.5, 2.0, size.x - p.x)
                * smoothstep(0.5, 2.0, p.y)
            let bottom_fade = smoothstep(0.0, 34.0, size.y - p.y)
            let mask = corner_mask * edge_mask * bottom_fade
            return vec4(clamped * mask, alpha * mask)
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
    #[live]
    phase: f32,
    #[live]
    energy: f32,
    #[live]
    classic_mode: f32,
    #[live]
    cloud_mode: f32,
    #[live]
    cloud_drift: Vec4f,
    #[live]
    cloud_spin: Vec4f,
    #[live]
    accent_col: Vec4f,
    #[live]
    secondary_col: Vec4f,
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
    #[live]
    classic: bool,
    #[rust]
    time: f32,
    #[rust]
    cloud_time: f32,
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

/// Exact common period for every shader frequency in `DrawWaveOrb`
/// (`20 * {0.85, -0.55, 2.1, 0.8, 2.2, 1.7} = {17, -11, 42, 16, 44, 34}`),
/// eliminating the visible 6.28s teleport snap on wrap.
pub const WAVE_ORB_PHASE_PERIOD: f32 = 20.0 * std::f32::consts::TAU;

impl WaveOrb {
    fn uses_classic_cloud(android: bool, classic: bool) -> bool {
        // Classic's cloud has its own moving colors, independent of the UI palette.
        android && classic
    }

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
            let clipped = self.area.clipped_rect(cx);
            if clipped.size.x <= 0.0 || clipped.size.y <= 0.0 {
                self.animating = false;
                self.last_time = 0.0;
                return;
            }
            let (visible, foreground, reduce_motion, snap_playing, route_transitioning) = {
                let snap = render_snapshot().read();
                (
                    snap.wave_visible,
                    snap.foreground,
                    snap.reduce_motion,
                    snap.is_playing,
                    snap.route_transitioning,
                )
            };
            let is_playing = crate::runtime::get_core()
                .map(|c| c.state.read().is_playing)
                .unwrap_or(snap_playing);
            if !visible || !foreground || reduce_motion || route_transitioning {
                self.animating = false;
                self.last_time = 0.0;
                return;
            }

            let dt = Self::step_dt(&mut self.last_time, ne.time);
            let target = if is_playing { 1.0 } else { 0.0 };
            self.active += (target - self.active) * (1.0 - (-6.0 * dt).exp());
            let phase_step = dt * (0.42 + self.active * 0.58);
            self.time = (self.time + phase_step) % WAVE_ORB_PHASE_PERIOD;
            if self.draw_bg.cloud_mode > 0.5 {
                // The 1.3x and 0.37x harmonics only repeat together after 100 turns.
                self.cloud_time = (self.cloud_time + phase_step) % (100.0 * std::f32::consts::TAU);
            }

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
        let (visible, foreground, reduce_motion, snap_playing, route_transitioning, palette) = {
            let snap = render_snapshot().read();
            (
                snap.wave_visible,
                snap.foreground,
                snap.reduce_motion,
                snap.is_playing,
                snap.route_transitioning,
                snap.palette,
            )
        };
        let is_playing = crate::runtime::get_core()
            .map(|c| c.state.read().is_playing)
            .unwrap_or(snap_playing);
        if reduce_motion {
            self.active = if is_playing { 1.0 } else { 0.0 };
        }
        if !self.animating
            && !route_transitioning
            && Self::should_animate(visible, foreground, reduce_motion, is_playing, self.active)
        {
            self.animating = true;
            self.last_time = 0.0;
            self.next_frame = cx.new_next_frame();
        }

        cx.begin_turtle(walk, self.layout);
        let rect = cx.turtle().rect();
        if rect.size.x > 0.0 && rect.size.y > 0.0 {
            self.draw_bg.phase = self.time;
            self.draw_bg.energy = self.active;
            self.draw_bg.classic_mode = if self.classic { 1.0 } else { 0.0 };
            let cloud = Self::uses_classic_cloud(cfg!(target_os = "android"), self.classic);
            self.draw_bg.cloud_mode = if cloud { 1.0 } else { 0.0 };
            if cloud {
                let t = self.cloud_time;
                let (sin, cos) = t.sin_cos();
                let (sin3, cos3) = (t * 1.3).sin_cos();
                let (sin1, cos1) = (t * 0.37).sin_cos();
                self.draw_bg.cloud_drift = vec4f(cos, sin, cos3, sin3);
                self.draw_bg.cloud_spin = vec4f(cos1, sin1, 0.0, 0.0);
            }
            self.draw_bg.accent_col = palette.accent_primary;
            self.draw_bg.secondary_col = palette.accent_secondary;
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
    fn cloud_is_limited_to_android_classic_regardless_of_palette() {
        assert!(WaveOrb::uses_classic_cloud(true, true));
        assert!(!WaveOrb::uses_classic_cloud(true, false));
        assert!(!WaveOrb::uses_classic_cloud(false, true));
        assert!(!WaveOrb::uses_classic_cloud(false, false));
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

    #[test]
    fn phase_wrap_is_continuous_across_all_shader_frequencies() {
        for freq in [0.85_f32, -0.55, 2.1, 0.8, 2.2, 1.7] {
            let wrapped = WAVE_ORB_PHASE_PERIOD * freq;
            assert!(
                (wrapped.sin() - 0.0_f32.sin()).abs() < 1e-4,
                "sin discontinuity at freq={freq}"
            );
            assert!(
                (wrapped.cos() - 0.0_f32.cos()).abs() < 1e-4,
                "cos discontinuity at freq={freq}"
            );
        }
    }
}
