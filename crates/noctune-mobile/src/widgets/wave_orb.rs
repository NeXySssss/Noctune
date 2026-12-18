//! Native-DPI animated WaveOrb with aspect-safe bounds, frame-1 dt guard, and 0fps idle pause.

use crate::state::render_snapshot;
use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    set_type_default() do #(DrawWaveOrb::script_shader(vm)){
        ..mod.draw.DrawQuad
        drift: #x00000000
        spin: #x00000000

        pixel: fn() {
            let uv = self.pos * 2.0 - vec2(1.0, 1.0)
            let min_dim = max(min(self.rect_size.x, self.rect_size.y), 1.0)
            let p = vec2(
                uv.x * (self.rect_size.x / min_dim),
                (uv.y + 0.08) * (self.rect_size.y / min_dim)
            ) * 1.06
            let radius = length(p)
            let n = p / max(radius, 0.025)
            let x2 = n.x * n.x - n.y * n.y
            let y2 = 2.0 * n.x * n.y
            let s4 = 2.0 * x2 * y2 * self.drift.x + (x2 * x2 - y2 * y2) * self.drift.y
            let c3 = (x2 * n.x - y2 * n.y) * self.drift.z + (x2 * n.y + y2 * n.x) * self.drift.w
            let r = radius + 0.055 * s4 + 0.037 * c3
            let heat = 1.0 - smoothstep(0.17, 0.73, r + 0.075 * (y2 * self.drift.x + x2 * self.drift.y))
            let rim = mix(
                vec3(0.290, 0.094, 0.051),
                vec3(0.78, 0.24, 0.08),
                0.5 + 0.45 * (n.y * self.spin.x + n.x * self.spin.y)
            )
            let core = mix(
                vec3(1.0, 0.420, 0.173),
                vec3(1.0, 0.604, 0.302),
                0.5 + 0.5 * (n.x * self.drift.x + n.y * self.drift.y)
            )
            let ring_outer = (1.0 - smoothstep(0.008, 0.022, abs(radius - 0.72))) * 0.08
            let ring_inner = (1.0 - smoothstep(0.008, 0.020, abs(radius - 0.48))) * 0.22
            let mask = (1.0 - smoothstep(0.42, 0.94, r)) * (1.0 - smoothstep(0.62, 1.0, abs(uv.y)))
            let orb = mix(rim, core, heat) * mask
            let rings = vec3(1.0, 0.94, 0.91) * ring_outer + vec3(1.0, 0.420, 0.173) * ring_inner
            let col = orb + rings * (1.0 - smoothstep(0.70, 0.98, radius))
            let alpha = clamp(mask + (ring_outer + ring_inner) * (1.0 - smoothstep(0.70, 0.98, radius)), 0.0, 1.0)
            return vec4(col.x, col.y, col.z, alpha)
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
    drift: Vec4f,
    #[live]
    spin: Vec4f,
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

        let t = self.time;
        self.draw_bg.drift = vec4f(t.cos(), t.sin(), (1.3 * t).cos(), (1.3 * t).sin());
        self.draw_bg.spin = vec4f((0.37 * t).cos(), (0.37 * t).sin(), 0.0, 0.0);
        cx.begin_turtle(walk, self.layout);
        let rect = cx.turtle().rect();
        self.draw_bg.draw_abs(cx, rect);
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
