use super::*;
mod cat;
use noctune_cache::settings::CatCoat;
use std::sync::atomic::{AtomicBool, Ordering};
static CAT: RwLock<(bool, CatCoat)> = RwLock::new((true, CatCoat::Ginger));
static SNOW: AtomicBool = AtomicBool::new(false);
static LIGHTS: AtomicBool = AtomicBool::new(false);
static VISIBLE: AtomicBool = AtomicBool::new(true);

pub(super) fn foreground(visible: bool) {
    VISIBLE.store(visible, Ordering::Relaxed);
}

impl App {
    pub(super) fn season(&mut self, cx: &mut Cx, settings: &noctune_cache::AppSettings) {
        let date = chrono::Local::now().date_naive();
        self.local_date = Some(date);
        let home = self.tab == Some(MobileTab::Home) && !self.now_playing_open;
        let lights = home && settings.show_holiday_lights(date);
        let snow = home && settings.snow_effect && !settings.mobile_reduce_motion;
        SNOW.store(snow, Ordering::Relaxed);
        LIGHTS.store(lights, Ordering::Relaxed);
        *CAT.write() = (
            settings.holiday_cat_repairs && !settings.mobile_reduce_motion,
            settings.holiday_cat_coat,
        );
        self.ui.view(cx, ids!(snow_layer)).set_visible(cx, snow);
        self.ui.view(cx, ids!(light_strip)).set_visible(cx, lights);
    }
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
    bulbs: bool,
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

fn bulb_count(width: f64) -> usize {
    ((width / 32.0).floor() as usize).clamp(6, 20)
}
fn sag(u: f64) -> f64 {
    2.0 + 8.0 * (u * std::f64::consts::TAU).sin().powi(2)
}

impl Winter {
    fn running(&self) -> bool {
        VISIBLE.load(Ordering::Relaxed)
            && !REDUCE_MOTION.load(Ordering::Relaxed)
            && (if self.bulbs {
                LIGHTS.load(Ordering::Relaxed)
            } else {
                SNOW.load(Ordering::Relaxed)
            })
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
        let n = bulb_count(w);
        self.draw_bg.mode = 1.0;
        self.draw_bg.glow = 0.0;
        self.draw_bg.draw_abs(cx, rect);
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
            self.draw_bg.glow = if REDUCE_MOTION.load(Ordering::Relaxed) {
                self.intensity
            } else {
                self.intensity * self.rhythm.glow(i % 3)
            };
            self.quad(cx, rect, u * w, sag(u) + 9.0, 13.0);
        }
    }

    fn snow(&mut self, cx: &mut Cx2d, rect: Rect) {
        // Stable indexed particles, no heap allocations or RNG in the render loop.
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
            let x =
                (s * 0.75487766).fract() * rect.size.x + 10.0 * (self.clock * 0.65 + s * 2.7).sin();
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
        if self.bulbs && LIGHTS.load(Ordering::Relaxed) {
            if let Hit::FingerUp(fe) = event.hits(cx, self.area) {
                if fe.is_over && fe.was_tap() {
                    let rect = self.area.rect(cx);
                    let n = bulb_count(rect.size.x);
                    let x = fe.abs.x - rect.pos.x;
                    if self
                        .cat
                        .tap(rect.size.x as f32, x as f32, (fe.abs.y - rect.pos.y) as f32)
                    {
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
            if !self.running() {
                return;
            }
            let dt = (ne.time - self.last).clamp(0.0, 0.05);
            self.last = ne.time;
            self.clock += dt;
            if self.bulbs {
                let (playing, beat) = runtime::get_core()
                    .map(|c| (c.state.read().is_playing, c.audio_beat()))
                    .unwrap_or_default();
                self.cat.advance(
                    self.area.rect(cx).size.x as f32,
                    dt as f32,
                    &mut self.broken,
                );
                self.rhythm.advance(dt as f32, playing, beat);
                let target = if playing { 1.0 } else { 0.0 };
                self.intensity += (target - self.intensity) * (1.0 - (-6.0 * dt as f32).exp());
                if !playing && self.intensity < 0.005 && !self.cat.active(self.broken) {
                    self.intensity = 0.0;
                    self.area.redraw(cx);
                    return;
                }
            }
            self.area.redraw(cx);
            self.frame = Some(cx.new_next_frame());
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, _: &mut Scope, walk: Walk) -> DrawStep {
        cx.begin_turtle(walk, self.layout);
        let rect = cx.turtle().rect();
        let playing = self.bulbs && runtime::get_core().is_some_and(|c| c.state.read().is_playing);
        if self.bulbs {
            let (enabled, coat) = *CAT.read();
            self.cat.configure(enabled, coat);
        }
        if self.frame.is_none()
            && self.running()
            && (!self.bulbs || playing || self.intensity > 0.0 || self.cat.active(self.broken))
        {
            self.frame = Some(cx.new_next_frame());
        }
        if self.bulbs {
            if REDUCE_MOTION.load(Ordering::Relaxed) {
                self.intensity = if playing { 1.0 } else { 0.0 };
            }
            self.lights(cx, rect);
            self.draw_cat(cx, rect);
        } else {
            self.snow(cx, rect);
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
}
