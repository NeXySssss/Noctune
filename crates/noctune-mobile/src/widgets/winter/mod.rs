//! Holiday lights, snow, and RepairCat widget with clipping, zero-width guard, and 0fps paused idle.

use crate::runtime;
use crate::state::render_snapshot;
use crate::theme::srgb;
use makepad_widgets::*;

mod cat;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    set_type_default() do #(DrawWinter::script_shader(vm)){
        ..mod.draw.DrawQuad
        mode: 0.0
        glow: 0.0
        tint: #xffffff
        pixel: fn() {
            let p = self.pos * 2.0 - vec2(1.0, 1.0)
            let r = length(p)
            if self.mode > 5.5 {
                let edge = mix(r, max(abs(p.y), abs(p.x) * 2.0 - p.y), step(6.5, self.mode))
                let aa = clamp(1.8 / max(min(self.rect_size.x, self.rect_size.y), 1.0), 0.04, 0.22)
                let alpha = 1.0 - smoothstep(1.0 - aa, 1.0, edge)
                return vec4(self.tint.rgb * (self.tint.a * alpha), self.tint.a * alpha)
            }
            if self.mode < 0.5 {
                let alpha = (1.0 - smoothstep(0.32, 1.0, r)) * self.glow
                return vec4(alpha, alpha, alpha, alpha)
            }
            if self.mode < 1.5 {
                let sag = sin(self.pos.x * 6.283185)
                let wire = 1.0 - smoothstep(0.1, 1.1, abs(self.pos.y * self.rect_size.y - 2.0 - 8.0 * sag * sag))
                return Pal.premul(vec4(0.32, 0.30, 0.25, 0.86)) * wire
            }
            let socket = (1.0 - smoothstep(0.12, 0.20, abs(p.x))) * (1.0 - smoothstep(0.15, 0.23, abs(p.y + 0.48)))
            let metal = vec4(0.35, 0.32, 0.26, 1.0) * socket
            if self.mode > 4.5 {
                return metal
            }
            let narrow = step(2.5, self.mode)
            let cone = step(3.5, self.mode)
            let shape = length(vec2(p.x * (1.0 + narrow * 0.28 + cone * p.y), p.y * (1.0 - narrow * 0.22)))
            let glass = 1.0 - smoothstep(0.24, 0.34, shape)
            let halo = (1.0 - smoothstep(0.14, 1.0, r)) * 0.52 * self.glow
            let lit = mix(vec4(0.18, 0.18, 0.20, 1.0), self.tint, self.glow)
            let bulb = mix(self.tint * halo, lit, glass)
            return mix(bulb, metal, socket)
        }
    }

    mod.widgets.WinterBase = #(Winter::register_widget(vm))
    mod.widgets.Winter = set_type_default() do mod.widgets.WinterBase{
        width: Fill
        height: Fill
        clip_x: true
        clip_y: true
    }
    mod.widgets.WinterLayer = mod.widgets.Winter
}

#[derive(Script, ScriptHook)]
#[repr(C)]
pub struct DrawWinter {
    #[deref]
    draw_super: DrawQuad,
    #[live]
    mode: f32,
    #[live]
    glow: f32,
    #[live]
    tint: Vec4f,
}

#[derive(Script, ScriptHook, Widget)]
pub struct Winter {
    #[uid]
    uid: WidgetUid,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[redraw]
    #[live]
    draw_bg: DrawWinter,
    #[live]
    pub bulbs: bool,
    #[rust]
    area: Area,
    #[rust]
    frame: Option<NextFrame>,
    #[rust]
    clock: f64,
    #[rust]
    last: f64,
    #[rust]
    intensity: f32,
    #[rust]
    rhythm: Rhythm,
    #[rust]
    broken: u32,
    #[rust]
    cat: cat::RepairCat,
}

#[derive(Default)]
struct Rhythm {
    previous: Option<(u32, u32)>,
    pulse: f32,
    group: usize,
    energy: [f32; 3],
}

impl Rhythm {
    fn advance(&mut self, dt: f32, playing: bool, beat: noctune_audio::AudioBeatSnapshot) {
        if !playing {
            *self = Self::default();
            return;
        }
        let seq = (beat.kick_seq, beat.snare_seq);
        self.pulse -= dt;
        if let Some(old) = self.previous.replace(seq) {
            if old != seq && self.pulse <= -0.22 {
                self.group = if old.0 != seq.0 { 0 } else { 2 };
                self.pulse = 0.075;
            }
        }
        for (energy, target) in self.energy.iter_mut().zip(beat.bands) {
            let speed = if target > *energy { 22.0 } else { 6.0 };
            *energy += (target - *energy) * (1.0 - (-speed * dt).exp());
        }
    }

    fn glow(&self, group: usize) -> f32 {
        if group == self.group && self.pulse > 0.0 {
            0.0
        } else {
            0.66 + 0.34 * self.energy[group]
        }
    }
}

pub fn bulb_count(width: f64) -> usize {
    ((width / 32.0).floor() as usize).clamp(6, 20)
}

pub fn sag(u: f64) -> f64 {
    2.0 + 8.0 * (u * std::f64::consts::TAU).sin().powi(2)
}

impl Winter {
    pub fn should_schedule_frame(
        bulbs: bool,
        running: bool,
        is_playing: bool,
        intensity: f32,
        cat_active: bool,
    ) -> bool {
        if !running {
            return false;
        }
        if bulbs {
            is_playing || intensity >= 0.005 || cat_active
        } else {
            is_playing
        }
    }

    pub fn step_dt(last: &mut f64, now_time: f64) -> f64 {
        let dt = if *last <= 0.0 {
            0.0
        } else {
            (now_time - *last).clamp(0.0, 0.05)
        };
        *last = now_time;
        dt
    }

    fn running(&self) -> bool {
        let snap = render_snapshot().read();
        snap.foreground
            && !snap.reduce_motion
            && !snap.route_transitioning
            && if self.bulbs {
                snap.lights_enabled
            } else {
                snap.snow_enabled
            }
    }

    fn quad(&mut self, cx: &mut Cx2d, mut rect: Rect, x: f64, y: f64, radius: f64) {
        rect.pos.x += x - radius;
        rect.pos.y += y - radius;
        rect.size.x = radius * 2.0;
        rect.size.y = radius * 2.0;
        self.draw_bg.draw_abs(cx, rect);
    }

    fn lights(&mut self, cx: &mut Cx2d, rect: Rect) {
        let w = rect.size.x;
        if w <= 0.0 || rect.size.y <= 0.0 {
            return;
        }
        let n = bulb_count(w);
        self.draw_bg.mode = 1.0;
        self.draw_bg.glow = 0.0;
        self.draw_bg.draw_abs(cx, rect);
        let reduce_motion = render_snapshot().read().reduce_motion;
        let colors = [
            0xff5869, 0xffb636, 0xffef99, 0x70edb0, 0x58caff, 0xae87ff, 0xff6ebc,
        ];
        for i in 0..n {
            let u = (i as f64 + 0.5) / n as f64;
            let phase = i as f64 * 1.73 + self.clock * 0.64;
            let a = phase.floor() as usize % colors.len();
            let t = phase.fract() as f32;
            self.draw_bg.tint =
                srgb(colors[a]) * (1.0 - t) + srgb(colors[(a + 1) % colors.len()]) * t;
            self.draw_bg.mode = if self.broken & (1 << i) != 0 {
                5.0
            } else {
                2.0 + (i % 3) as f32
            };
            self.draw_bg.glow = if reduce_motion {
                self.intensity
            } else {
                self.intensity * self.rhythm.glow(i % 3)
            };
            self.quad(cx, rect, u * w, sag(u) + 9.0, 13.0);
        }
    }

    fn snow(&mut self, cx: &mut Cx2d, rect: Rect) {
        if rect.size.x <= 0.0 || rect.size.y <= 0.0 {
            return;
        }
        self.draw_bg.mode = 0.0;
        let count = ((rect.size.x * rect.size.y / 8500.0) as usize).clamp(16, 54);
        for i in 0..count {
            let s = i as f64;
            let depth = (s * 0.618034).fract();
            let seed = (i as u32 + 11).wrapping_mul(0x9e3779b9);
            let seed = (seed ^ (seed >> 16)).wrapping_mul(0x85ebca6b);
            let y = ((seed as f64 / u32::MAX as f64) * (rect.size.y + 8.0)
                + self.clock * (14.0 + 30.0 * depth))
                % (rect.size.y + 8.0)
                - 4.0;
            let x = (s * 0.75487766).fract() * rect.size.x
                + 10.0 * (self.clock * 0.65 + s * 2.7).sin();
            self.draw_bg.glow = (0.18 + 0.48 * depth) as f32;
            self.quad(cx, rect, x, y, 1.0 + depth * 1.65);
        }
    }
}

impl Widget for Winter {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _: &mut Scope) {
        if matches!(event, Event::Pause | Event::Background) {
            self.last = 0.0;
            self.rhythm = Rhythm::default();
            self.frame = None;
            return;
        }

        let lights_enabled = render_snapshot().read().lights_enabled;
        if self.bulbs && lights_enabled {
            if let Hit::FingerUp(fe) = event.hits(cx, self.area) {
                if !fe.cancelled && !fe.is_sweep && fe.is_over && fe.was_tap() {
                    let rect = self.area.rect(cx);
                    if rect.size.x <= 0.0 || rect.size.y <= 0.0 {
                        return;
                    }
                    let n = bulb_count(rect.size.x);
                    let x = fe.abs.x - rect.pos.x;
                    if self.cat.tap(
                        rect.size.x as f32,
                        x as f32,
                        (fe.abs.y - rect.pos.y) as f32,
                    ) {
                        self.area.redraw(cx);
                        return;
                    }
                    let i = ((x / rect.size.x * n as f64) as usize).min(n - 1);
                    let u = (i as f64 + 0.5) / n as f64;
                    if (x - u * rect.size.x).hypot(fe.abs.y - rect.pos.y - sag(u) - 9.0) <= 14.0 {
                        self.broken ^= 1 << i;
                        self.area.redraw(cx);
                    }
                }
            }
        }

        if let Event::NextFrame(ne) = event {
            if !self.frame.is_some_and(|id| ne.set.contains(&id)) {
                return;
            }
            self.frame = None;
            if !self.running() || (self.bulbs && self.area.clipped_rect(cx).size.y <= 0.0) {
                self.last = 0.0;
                return;
            }

            let snap_playing = render_snapshot().read().is_playing;
            let (playing, beat) = runtime::get_core()
                .map(|c| (c.state.read().is_playing, c.audio_beat()))
                .unwrap_or((snap_playing, Default::default()));

            if !self.bulbs && !playing {
                self.last = 0.0;
                return;
            }

            let dt = Self::step_dt(&mut self.last, ne.time);
            self.clock += dt;

            if self.bulbs {
                let width = self.area.rect(cx).size.x;
                if width > 0.0 {
                    self.cat
                        .advance(width as f32, dt as f32, &mut self.broken);
                }
                self.rhythm.advance(dt as f32, playing, beat);
                let target = if playing { 1.0 } else { 0.0 };
                self.intensity += (target - self.intensity) * (1.0 - (-6.0 * dt as f32).exp());
                if !playing && self.intensity < 0.005 && !self.cat.active(self.broken) {
                    self.intensity = 0.0;
                    self.last = 0.0;
                    self.area.redraw(cx);
                    return;
                }
            }
            self.area.redraw(cx);
            self.frame = Some(cx.new_next_frame());
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, _: &mut Scope, walk: Walk) -> DrawStep {
        if self.bulbs && super::outside_viewport(cx, walk) {
            self.frame = None;
            self.last = 0.0;
            cx.walk_turtle_with_area(&mut self.area, walk);
            return DrawStep::done();
        }
        cx.begin_turtle(walk, self.layout);
        let rect = cx.turtle().rect();
        let (reduce_motion, cat_enabled, cat_coat, snap_playing) = {
            let snap = render_snapshot().read();
            (
                snap.reduce_motion,
                snap.cat_enabled,
                snap.cat_coat,
                snap.is_playing,
            )
        };
        let playing = runtime::get_core()
            .map(|c| c.state.read().is_playing)
            .unwrap_or(snap_playing);
        if self.bulbs {
            self.cat.configure(cat_enabled, cat_coat);
        }

        if self.frame.is_none()
            && Self::should_schedule_frame(
                self.bulbs,
                self.running(),
                playing,
                self.intensity,
                self.cat.active(self.broken),
            )
        {
            self.last = 0.0;
            self.frame = Some(cx.new_next_frame());
        }

        if rect.size.x > 0.0 && rect.size.y > 0.0 {
            if self.bulbs {
                if reduce_motion {
                    self.intensity = if playing { 1.0 } else { 0.0 };
                }
                self.lights(cx, rect);
                self.draw_cat(cx, rect);
            } else {
                self.snow(cx, rect);
            }
        }
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rhythm_skips_old_beats_and_separates_groups() {
        let mut r = Rhythm::default();
        let mut beat = noctune_audio::AudioBeatSnapshot {
            kick_seq: 42,
            ..Default::default()
        };
        r.advance(0.3, true, beat);
        assert!(r.glow(0) > 0.0);
        beat.kick_seq += 1;
        r.advance(0.01, true, beat);
        assert_eq!(r.glow(0), 0.0);
        assert!(r.glow(2) > 0.0);
        r.advance(0.09, true, beat);
        assert!(r.glow(0) > 0.0);
        beat.snare_seq += 1;
        r.advance(0.01, true, beat);
        assert!(r.glow(2) > 0.0);
        beat.snare_seq += 1;
        r.advance(0.30, true, beat);
        assert_eq!(r.glow(2), 0.0);
        r.advance(0.01, false, beat);
        r.advance(0.30, true, beat);
        assert!(r.glow(2) > 0.0);
    }

    #[test]
    fn strip_bounds() {
        for width in [320.0, 360.0, 390.0, 412.0, 900.0] {
            let n = bulb_count(width);
            assert!(n <= 20 && width / n as f64 >= 28.0);
            for i in 0..n {
                let y = sag((i as f64 + 0.5) / n as f64);
                assert!(y + 16.0 < 30.0);
            }
        }
    }

    #[test]
    fn snow_and_lights_pause_at_zero_fps_when_not_playing() {
        // Snow stops scheduling frames when paused.
        assert!(!Winter::should_schedule_frame(false, true, false, 0.0, false));
        assert!(Winter::should_schedule_frame(false, true, true, 0.0, false));
        assert!(!Winter::should_schedule_frame(false, false, true, 0.0, false));

        // Lights keep running only while fading out or while cat is repairing.
        assert!(!Winter::should_schedule_frame(true, true, false, 0.0, false));
        assert!(Winter::should_schedule_frame(true, true, false, 0.5, false));
        assert!(Winter::should_schedule_frame(true, true, false, 0.0, true));
        assert!(Winter::should_schedule_frame(true, true, true, 0.0, false));
    }

    #[test]
    fn first_frame_dt_guard_prevents_50ms_jump() {
        let mut last = 0.0;
        assert_eq!(Winter::step_dt(&mut last, 5.0), 0.0);
        assert!((Winter::step_dt(&mut last, 5.016) - 0.016).abs() < 1e-6);
        assert_eq!(Winter::step_dt(&mut last, 8.0), 0.05);
    }
}
