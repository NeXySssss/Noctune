//! Holiday lights along the top of the player. Geometry is shared by paint and hit testing.
use crate::theme;
use gpui::{
    Bounds, BoxShadow, Context, Hsla, PathBuilder, Pixels, Window, canvas, div, fill,
    linear_color_stop, linear_gradient, point, prelude::*, px, rgb, size,
};
use std::f32::consts::TAU;
use noctune_audio::AudioBeatSnapshot;
use noctune_cache::settings::CatCoat;

pub(crate) const HEIGHT: f32 = 48.0;
pub(crate) const CAT_RAGE_SCARES: u32 = 6;
const CAT_SLASH_DURATION: f32 = 1.35;
const PIN_Y: f32 = 3.0;
const BURST: f32 = 0.48;
const RELIGHT: f32 = 1.65;
const RESTORED: f32 = RELIGHT + 0.42;
const FISH_HALF_WIDTH: f32 = 17.0;
const FISH_CONTROLS_GAP: f32 = 4.0;

pub(crate) fn cat_rage_shows_recovery(rage: CatRage) -> bool {
    matches!(rage, CatRage::Shattered { elapsed, .. } if (elapsed / 0.85).clamp(0.15, 1.0) >= 0.35)
}

/// Half-width of the `.w(30.0)` click hitbox placed over each interactive bulb.
pub(crate) const BULB_HITBOX_HALF_W: f32 = 15.0;

#[inline]
fn sanitize_non_negative(v: f32) -> f32 {
    if v.is_finite() { v.max(0.0) } else { 0.0 }
}

/// Bulbs whose hitbox overlaps Windows caption controls (`x + 15.0 > width - right_reserved`)
/// remain purely decorative so their glow shines behind the transparent buttons without stealing
/// clicks/hover or spawning unclickable cat repair targets / burnouts.
pub(crate) fn is_bulb_interactive_at(x: f32, width: f32, right_reserved: f32) -> bool {
    right_reserved <= 0.0 || x + BULB_HITBOX_HALF_W <= width - right_reserved
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum CatRage {
    #[default]
    Calm,
    Slashing {
        elapsed: f32,
        seed: u64,
    },
    Shattered {
        elapsed: f32,
        seed: u64,
    },
}

/// Keep the hooks in the gaps between bulbs, even when the window is resized.
#[derive(Clone, Copy)]
struct Wire {
    width: f32,
    bulbs: usize,
    spans: usize,
    bounce_px: f32,
}

impl Wire {
    #[cfg(test)]
    fn new(width: f32, bulbs: usize) -> Self {
        Self::with_bounce(width, bulbs, 0.0)
    }

    fn with_bounce(width: f32, bulbs: usize, bounce_px: f32) -> Self {
        Self {
            width: sanitize_non_negative(width),
            bulbs,
            spans: (bulbs.saturating_add(2) / 5).max(1),
            bounce_px: if bounce_px.is_finite() {
                bounce_px.clamp(0.0, 2.2)
            } else {
                0.0
            },
        }
    }

    fn pin_x(self, pin: usize) -> f32 {
        if self.bulbs == 0 {
            return 0.0;
        }
        let gap = pin.saturating_mul(self.bulbs) / self.spans.max(1);
        self.width * gap as f32 / self.bulbs as f32
    }

    fn sag(self, span: usize) -> f32 {
        let length = (self.pin_x(span + 1) - self.pin_x(span)).max(0.0);
        let slack = [0.061, 0.072, 0.057, 0.068][span % 4];
        ((length * slack).min(16.) + self.bounce_px).min(18.)
    }

    fn socket(self, index: usize) -> (f32, f32) {
        if self.bulbs == 0 {
            return (0.0, PIN_Y);
        }
        let x = self.width * (index as f32 + 0.5) / self.bulbs as f32;
        let span = ((index.saturating_add(1).saturating_mul(self.spans.max(1))).saturating_sub(1))
            / self.bulbs;
        let left = self.pin_x(span);
        let span_w = self.pin_x(span + 1) - left;
        if span_w <= 0.0 {
            return (x, PIN_Y);
        }
        let t = ((x - left) / span_w).clamp(0.0, 1.0);
        // Same quadratic Bézier as the painted cord. Bulbs hang vertically.
        (x, PIN_Y + 4. * self.sag(span) * t * (1. - t))
    }

    fn paint(self, bounds: Bounds<Pixels>, window: &mut Window) {
        let at = |x, y| bounds.origin + point(px(x), px(y));
        let mut cord = PathBuilder::stroke(px(1.6));
        cord.move_to(at(0., PIN_Y));
        for i in 0..self.spans {
            let mid = (self.pin_x(i) + self.pin_x(i + 1)) * 0.5;
            cord.curve_to(
                at(self.pin_x(i + 1), PIN_Y),
                at(mid, PIN_Y + 2. * self.sag(i)),
            );
        }
        if let Ok(path) = cord.build() {
            window.paint_path(path, rgb(0x756b56));
        }
        for i in 1..self.spans {
            let x = self.pin_x(i);
            let pin = Bounds::new(at(x - 2.5, PIN_Y - 2.5), size(px(5.), px(5.)));
            window.paint_quad(fill(pin, rgb(0x998365)).corner_radii(px(2.5)));
            let glint = Bounds::new(at(x - 1.25, PIN_Y - 1.5), size(px(2.), px(1.5)));
            window.paint_quad(fill(glint, rgb(0xf1dfb8)).corner_radii(px(0.75)));
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Globe,
    Icicle,
    Capsule,
    Diamond,
}

impl Shape {
    fn at(index: usize) -> Self {
        use Shape::{Capsule, Diamond, Globe, Icicle};
        [
            Globe, Icicle, Capsule, Globe, Diamond, Icicle, Globe, Capsule,
        ][index % 8]
    }

    fn dimensions(self) -> (f32, f32) {
        match self {
            Self::Globe => (13.0, 13.0),
            Self::Icicle => (11.0, 19.0),
            Self::Capsule => (9.0, 16.0),
            Self::Diamond => (14.0, 17.0),
        }
    }
}

fn light_color(hue: f32, index: usize, time: f32, intensity: f32) -> Hsla {
    // Slow the travelling wave around the artwork hue without stopping the color cycle.
    let turns = time / 12.0 - index as f32 * 0.106;
    let offset = turns - 0.095 * (TAU * turns).sin();
    gpui::hsla(
        (hue + offset).rem_euclid(1.0),
        0.84 + intensity * 0.15,
        0.24 + intensity * 0.52,
        1.0,
    )
}

#[derive(Default, Clone, Copy)]
struct Bulb {
    age: Option<f32>,
    hover: f32,
    broken: bool,
}

impl Bulb {
    fn scale(self) -> f32 {
        if self.broken {
            return 0.62;
        }
        let growth = self.age.map_or(1.0, |age| {
            let t = ((age - RELIGHT) / (RESTORED - RELIGHT)).clamp(0.0, 1.0);
            // Start the rebound at the exact size of the broken glass.
            1.0 + 1.04 * (t - 1.0).powi(3) + 0.66 * (t - 1.0).powi(2)
        });
        growth * (1.0 + self.hover * 0.22)
    }

    fn pop(&mut self) {
        if !self.broken && self.age.is_none() {
            self.broken = true;
            self.age = Some(0.0);
        }
    }

    fn repair(&mut self) {
        if self.broken {
            self.broken = false;
            self.age = Some(RELIGHT);
        }
    }

    fn step(&mut self, dt: f32, hovered: bool) -> bool {
        let target = if hovered { 1.0 } else { 0.0 };
        self.hover = theme::damp(self.hover, target, 18.0, dt);
        if (self.hover - target).abs() < 0.005 {
            self.hover = target;
        }
        self.age = self.age.and_then(|age| {
            let age = age + dt;
            let limit = if self.broken { BURST } else { RESTORED };
            (age < limit).then_some(age)
        });
        self.age.is_some() || self.hover != target
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum CatPhase {
    #[default]
    Hidden,
    FetchingFish,
    Eating,
    Walking,
    Repairing,
    Startled,
    Leaving,
}

#[derive(Default, Clone, Copy)]
struct RepairCat {
    phase: CatPhase,
    x: f32,
    target: Option<usize>,
    elapsed: f32,
    stride: f32,
    speed: f32,
    facing: f32,
    work_side: f32,
    scared: bool,
    enabled: bool,
    fish_left: bool,
    coat_mode: CatCoat,
    coat: CatCoat,
}

const REACH: f32 = 25.0;
const FIX_TIME: f32 = 1.08;
const MEAL: f32 = 0.92;

impl RepairCat {
    fn choose_coat(&mut self) {
        use CatCoat::*;
        self.coat = match self.coat_mode {
            Random => [Ginger, Grey, White, Black][fastrand::usize(0..4)],
            fixed => fixed,
        };
    }

    fn enter(&mut self, width: f32, from_left: bool) {
        self.x = if from_left { -32. } else { width + 32. };
        self.facing = if from_left { 1. } else { -1. };
        self.speed = 0.;
        self.stride = 0.;
        self.choose_coat();
    }

    fn can_lure(&self) -> bool {
        self.enabled && self.scared && !self.visible()
    }

    fn lure(&mut self, width: f32) {
        if self.can_lure() {
            self.scared = false;
            self.enter(width, self.fish_left);
            self.transition(CatPhase::FetchingFish);
        }
    }

    fn fish_x(&self, wire: Wire, right_reserved: f32) -> f32 {
        // Two bulb spacings from the edge puts the fish between two sockets.
        let inset = wire.width * 2. / wire.bulbs.max(1) as f32;
        if self.fish_left {
            inset
        } else {
            let default_right = wire.width - inset;
            if right_reserved > 0.0 {
                let max_right = (wire.width - right_reserved - FISH_HALF_WIDTH - FISH_CONTROLS_GAP)
                    .max(FISH_HALF_WIDTH);
                default_right.min(max_right)
            } else {
                default_right
            }
        }
    }

    fn bite(&self) -> f32 {
        if self.phase != CatPhase::Eating { return 0.; }
        let t = self.elapsed / MEAL;
        let nod = 0.5 - 0.5 * (TAU * 3. * t).cos();
        theme::smoothstep(t * 6.) * theme::smoothstep((1. - t) * 6.) * (0.50 + 0.50 * nod)
    }

    fn visible(&self) -> bool {
        self.phase != CatPhase::Hidden
    }

    fn transition(&mut self, phase: CatPhase) {
        self.phase = phase;
        self.elapsed = 0.;
    }

    fn scare(&mut self) -> bool {
        if self.visible() && !self.scared {
            self.scared = true;
            self.target = None;
            self.speed = 0.;
            self.transition(CatPhase::Startled);
            true
        } else {
            false
        }
    }

    fn next_job(&mut self, wire: Wire, bulbs: &[Bulb], right_reserved: f32) {
        self.target = bulbs.iter().enumerate()
            .filter(|(i, bulb)| {
                bulb.broken && is_bulb_interactive_at(wire.socket(*i).0, wire.width, right_reserved)
            })
            .min_by(|(a, _), (b, _)| {
                let distance = |i| (wire.socket(i).0 - self.x).abs();
                distance(*a).total_cmp(&distance(*b))
            })
            .map(|(i, _)| i);
        if let Some(i) = self.target {
            let socket = wire.socket(i).0;
            let right_limit = (wire.width - right_reserved).max(2. * REACH);
            // Keep the cat inside the interactive strip even at the outermost sockets.
            self.work_side = if socket < 2. * REACH { -1. }
                else if socket > right_limit - 2. * REACH { 1. }
                else if socket < self.x { -1. } else { 1. };
            self.facing = self.work_side;
            self.transition(CatPhase::Walking);
        } else {
            self.transition(CatPhase::Leaving);
        }
    }

    fn walk(&mut self, dx: f32, speed: f32, dt: f32) {
        self.speed = theme::damp(self.speed, speed, 14., dt);
        let travel = (dt * self.speed).min(dx.abs());
        self.x += travel * dx.signum();
        self.stride = (self.stride + travel * TAU / 45.) % TAU;
        if dx.abs() > 0.1 {
            self.facing = dx.signum();
        }
    }

    fn step(
        &mut self,
        width: f32,
        dt: f32,
        wire: Wire,
        bulbs: &mut [Bulb],
        enabled: bool,
        right_reserved: f32,
    ) -> (bool, bool) {
        if enabled && !self.enabled {
            self.scared = false;
        }
        self.enabled = enabled;
        self.elapsed += dt;
        let mut repaired = false;
        if !enabled && matches!(self.phase, CatPhase::Walking | CatPhase::Repairing
            | CatPhase::FetchingFish | CatPhase::Eating) {
            self.transition(CatPhase::Leaving);
        }
        match self.phase {
            CatPhase::Hidden => {
                if enabled
                    && !self.scared
                    && let Some(i) = bulbs.iter().enumerate().position(|(i, b)| {
                        b.broken && is_bulb_interactive_at(wire.socket(i).0, width, right_reserved)
                    })
                {
                    self.enter(width, wire.socket(i).0 < width * 0.5);
                    self.next_job(wire, bulbs, right_reserved);
                }
            }
            CatPhase::FetchingFish | CatPhase::Eating => {
                let direction = if self.fish_left { 1. } else { -1. };
                let stop = self.fish_x(wire, right_reserved) - 16. * direction;
                let dx = stop - self.x;
                if dx.abs() > 1. {
                    self.transition(CatPhase::FetchingFish);
                    self.walk(dx, (dx.abs() * 9.).clamp(34., 215.), dt);
                } else if self.phase == CatPhase::FetchingFish {
                    self.x = stop;
                    self.speed = 0.;
                    self.facing = direction;
                    self.transition(CatPhase::Eating);
                } else if self.elapsed >= MEAL {
                    self.next_job(wire, bulbs, right_reserved);
                }
            }
            CatPhase::Walking | CatPhase::Repairing => {
                let Some(i) = self.target.filter(|&i| {
                    bulbs.get(i).is_some_and(|b| b.broken)
                        && is_bulb_interactive_at(wire.socket(i).0, width, right_reserved)
                }) else {
                    self.next_job(wire, bulbs, right_reserved);
                    return (true, false);
                };
                let socket = wire.socket(i).0;
                let right_limit = (width - right_reserved).max(2. * REACH);
                let side = if socket < 2. * REACH { -1. }
                    else if socket > right_limit - 2. * REACH { 1. }
                    else { self.work_side };
                self.work_side = side;
                let dx = socket - side * REACH - self.x;
                if dx.abs() > 1. {
                    if self.phase != CatPhase::Walking {
                        self.transition(CatPhase::Walking);
                    }
                    self.walk(dx, (dx.abs() * 8.).clamp(34., 208.), dt);
                } else if self.phase == CatPhase::Walking {
                    self.x = socket - side * REACH;
                    self.facing = side;
                    self.speed = 0.;
                    self.transition(CatPhase::Repairing);
                } else if self.elapsed >= FIX_TIME {
                    bulbs[i].repair();
                    repaired = true;
                    self.next_job(wire, bulbs, right_reserved);
                }
            }
            CatPhase::Startled => {
                if self.elapsed >= 0.32 {
                    self.transition(CatPhase::Leaving);
                }
            }
            CatPhase::Leaving => {
                let dest = if self.x < width * 0.5 { -34. } else { width + 34. };
                self.walk(dest - self.x, if self.scared { 440. } else { 210. }, dt);
                if (dest - self.x).abs() < 0.1 {
                    self.fish_left = dest < 0.;
                    self.transition(CatPhase::Hidden);
                    self.target = None;
                }
            }
        }
        (self.visible(), repaired)
    }
}

/// Alternate two sets of bulbs. Their neighbours stay lit through each beat.
#[derive(Default)]
struct Blink {
    age: Option<f32>,
    group: usize,
    previous_beat: Option<i64>,
    average: Option<f32>,
    above_threshold: bool,
}

impl Blink {
    fn step(&mut self, dt: f32, rms: f32, phase: Option<f64>) {
        self.age = self.age.map(|age| age + dt).filter(|age| *age < 0.24);

        // DJ mode supplies the beat grid. Otherwise detect attacks against the
        // recent level, with hysteresis so sustained notes don't retrigger.
        let baseline = self.average.unwrap_or(rms);
        self.average = Some(theme::damp(baseline, rms, 4.0, dt));
        let attack = !self.above_threshold && rms > baseline * 1.32 + 0.008;
        if attack {
            self.above_threshold = true;
        } else if rms < baseline * 1.10 + 0.004 {
            self.above_threshold = false;
        }
        let beat = phase.map(|p| p.floor() as i64);
        let hit = match (self.previous_beat, beat) {
            (Some(last), Some(now)) => now == last + 1 && now >= 0,
            (None, Some(_)) => false,
            (_, None) => attack,
        };
        self.previous_beat = beat;
        if hit && self.age.is_none() && rms.max(baseline) > 0.006 {
            self.group ^= 2;
            self.age = Some(0.);
        }
    }

    fn power(&self, index: usize) -> f32 {
        match self.age {
            Some(age) if index % 4 == self.group => theme::smoothstep((age - 0.100) / 0.055),
            _ => 1.,
        }
    }
}

#[derive(Default)]
struct AudioReact {
    bands: [f32; 32],
    band_floor: [f32; 32],
    band_excess: [f32; 32],
    dyn_bands: [f32; 3],
    bass_avg: f32,
    high_avg: f32,
    kick_flash: f32,
    snare_flash: f32,
    bass_hit: f32,
    mid_energy: f32,
    kick_parity: usize,
    kick_cooldown: f32,
    sparkle_cooldown: f32,
    last_kick_seq: Option<u32>,
    last_snare_seq: Option<u32>,
    sparkles: Vec<f32>,
    wire_bounce: f32,
    wire_vel: f32,
    sparkle_seed: u64,
    kick_fired_this_step: bool,
    snare_fired_this_step: bool,
    since_last_kick: f32,
    estimated_bpm: f32,
}

impl AudioReact {
    fn reset(&mut self) {
        self.bands = [0.0; 32];
        self.band_floor = [0.0; 32];
        self.band_excess = [0.0; 32];
        self.dyn_bands = [0.0; 3];
        self.bass_avg = 0.0;
        self.high_avg = 0.0;
        self.kick_flash = 0.0;
        self.snare_flash = 0.0;
        self.bass_hit = 0.0;
        self.mid_energy = 0.0;
        self.kick_cooldown = 0.0;
        self.sparkle_cooldown = 0.0;
        self.sparkles.fill(0.0);
        self.wire_bounce = 0.0;
        self.wire_vel = 0.0;
        self.kick_fired_this_step = false;
        self.snare_fired_this_step = false;
        self.since_last_kick = 0.0;
        self.estimated_bpm = 0.0;
        // Preserve monotonic last_kick_seq / last_snare_seq so the first beat after resume fires.
    }

    fn next_rand(&mut self) -> usize {
        if self.sparkle_seed == 0 {
            self.sparkle_seed = 0x9e37_79b9_7f4a_7c15;
        }
        let mut x = self.sparkle_seed;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.sparkle_seed = x;
        x as usize
    }

    fn trigger_kick(&mut self, strength: f32) {
        if !strength.is_finite() {
            return;
        }
        let s = strength.clamp(0.50, 1.0);
        self.kick_parity ^= 1;
        self.kick_flash = self.kick_flash.max(s);
        self.bass_hit = self.bass_hit.max(s);
        self.wire_vel += s * 30.0;
        self.kick_fired_this_step = true;
        if (0.20..=1.25).contains(&self.since_last_kick) {
            let instant_bpm = 60.0 / self.since_last_kick;
            self.estimated_bpm = if self.estimated_bpm > 1.0 {
                self.estimated_bpm * 0.72 + instant_bpm * 0.28
            } else {
                instant_bpm
            };
        }
        self.since_last_kick = 0.0;
    }

    fn trigger_snare(&mut self, strength: f32, bulb_count: usize) {
        if !strength.is_finite() {
            return;
        }
        let s = strength.clamp(0.45, 1.0);
        self.snare_flash = self.snare_flash.max(s);
        self.snare_fired_this_step = true;
        if bulb_count > 0 {
            let count = if s > 0.75 { 5 } else { 3 };
            let target_parity = self.kick_parity ^ 1;
            for _ in 0..count {
                let mut idx = self.next_rand() % bulb_count;
                if bulb_count > 1 && idx % 2 != target_parity {
                    idx = (idx + 1) % bulb_count;
                }
                if let Some(slot) = self.sparkles.get_mut(idx) {
                    *slot = slot.max(s);
                }
            }
        }
    }

    fn step(
        &mut self,
        dt: f32,
        bulb_count: usize,
        spectrum: Option<&[f32; 32]>,
        beat: Option<AudioBeatSnapshot>,
        beat_triggered: bool,
        rms: f32,
    ) {
        let dt = sanitize_non_negative(dt);
        let rms = sanitize_non_negative(rms);
        if self.sparkles.len() != bulb_count {
            self.sparkles.resize(bulb_count, 0.0);
        }

        self.kick_fired_this_step = false;
        self.snare_fired_this_step = false;
        self.since_last_kick = (self.since_last_kick + dt).min(4.0);
        if self.since_last_kick > 1.8 {
            self.estimated_bpm = theme::damp(self.estimated_bpm, 0.0, 2.5, dt);
        }

        for s in &mut self.sparkles {
            *s = (*s - dt * 8.5).max(0.0);
        }
        self.kick_cooldown = (self.kick_cooldown - dt).max(0.0);
        self.sparkle_cooldown = (self.sparkle_cooldown - dt).max(0.0);

        // Snappy punch decay so fast double-kicks (120..180 ms) dip visibly between hits!
        self.kick_flash = theme::damp(self.kick_flash, 0.0, 15.0, dt);
        if self.kick_flash < 0.004 {
            self.kick_flash = 0.0;
        }
        self.snare_flash = theme::damp(self.snare_flash, 0.0, 19.0, dt);
        if self.snare_flash < 0.004 {
            self.snare_flash = 0.0;
        }
        self.bass_hit = theme::damp(self.bass_hit, 0.0, 12.0, dt);
        if self.bass_hit < 0.004 {
            self.bass_hit = 0.0;
        }

        // Update 32-band per-band excess above each band's rolling floor so mastered tracks
        // don't pin the whole strip at 0.85 constant brightness.
        if let Some(raw) = spectrum {
            for i in 0..32 {
                let v = if raw[i].is_finite() {
                    raw[i].clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let rate = if v > self.bands[i] { 48.0 } else { 11.5 };
                self.bands[i] = theme::damp(self.bands[i], v, rate, dt);
                let floor_rate = if v < self.band_floor[i] { 5.5 } else { 1.4 };
                self.band_floor[i] = theme::damp(self.band_floor[i], v, floor_rate, dt);
                let excess = ((v - self.band_floor[i]).max(0.0) * 3.8).clamp(0.0, 1.0);
                let ex_rate = if excess > self.band_excess[i] {
                    52.0
                } else {
                    13.0
                };
                self.band_excess[i] = theme::damp(self.band_excess[i], excess, ex_rate, dt);
            }
        } else {
            for i in 0..32 {
                self.bands[i] = theme::damp(self.bands[i], 0.0, 10.0, dt);
                self.band_floor[i] = theme::damp(self.band_floor[i], 0.0, 6.0, dt);
                self.band_excess[i] = theme::damp(self.band_excess[i], 0.0, 12.0, dt);
            }
        }

        // Primary path: lock-free audio-thread 3-band linear PCM onset detector (zero swallowed beats!)
        if let Some(snap) = beat {
            for (dst, &src) in self.dyn_bands.iter_mut().zip(snap.bands.iter()) {
                let v = if src.is_finite() {
                    src.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let rate = if v > *dst { 55.0 } else { 14.0 };
                *dst = theme::damp(*dst, v, rate, dt);
            }
            self.mid_energy = theme::damp(self.mid_energy, self.dyn_bands[1], 14.0, dt);

            let kick_event = match self.last_kick_seq {
                Some(prev) if prev != snap.kick_seq => {
                    self.last_kick_seq = Some(snap.kick_seq);
                    true
                }
                None => {
                    self.last_kick_seq = Some(snap.kick_seq);
                    false
                }
                _ => false,
            };
            let snare_event = match self.last_snare_seq {
                Some(prev) if prev != snap.snare_seq => {
                    self.last_snare_seq = Some(snap.snare_seq);
                    true
                }
                None => {
                    self.last_snare_seq = Some(snap.snare_seq);
                    false
                }
                _ => false,
            };

            if kick_event {
                self.kick_cooldown = 0.075;
                self.trigger_kick(snap.kick_strength);
            } else if beat_triggered && self.kick_cooldown <= 0.0 && rms > 0.01 {
                self.kick_cooldown = 0.085;
                self.trigger_kick((0.58 + self.dyn_bands[0] * 0.35).clamp(0.58, 0.95));
            }
            if snare_event {
                self.trigger_snare(snap.snare_strength, bulb_count);
            }

            self.step_wire_spring(dt);
            return;
        }

        // Decay linear band envelopes when no beat telemetry is attached
        for dst in &mut self.dyn_bands {
            *dst = theme::damp(*dst, 0.0, 12.0, dt);
        }

        let Some(_) = spectrum else {
            self.mid_energy = theme::damp(self.mid_energy, 0.0, 8.0, dt);
            if beat_triggered && rms > 0.008 {
                self.trigger_kick(0.82);
            }
            self.step_wire_spring(dt);
            return;
        };

        // Fallback spectral-flux path when only FFT spectrum is provided (e.g. unit tests)
        let avg_slice = |slice: &[f32]| -> f32 {
            if slice.is_empty() {
                0.0
            } else {
                slice.iter().copied().sum::<f32>() / slice.len() as f32
            }
        };
        let bass = avg_slice(&self.bands[0..5]).max(self.bands[1].max(self.bands[2]) * 0.88);
        let mid = avg_slice(&self.bands[8..20]);
        let high = avg_slice(&self.bands[22..32]);

        let bass_flux = (bass - self.bass_avg).max(0.0);
        let high_flux = (high - self.high_avg).max(0.0);

        self.bass_avg = theme::damp(self.bass_avg, bass, 2.4, dt);
        self.high_avg = theme::damp(self.high_avg, high, 3.0, dt);
        self.mid_energy = theme::damp(self.mid_energy, mid, 14.0, dt);

        let flux_kick = bass > 0.24 && bass_flux > 0.085;
        let kick_strength = if flux_kick {
            (bass_flux * 3.8 + bass * 0.45).clamp(0.50, 1.0)
        } else if beat_triggered && (bass > 0.14 || rms > 0.01) {
            (0.55 + bass * 0.45).clamp(0.55, 1.0)
        } else {
            0.0
        };

        if kick_strength > 0.0 && self.kick_cooldown <= 0.0 {
            self.kick_cooldown = 0.085;
            self.trigger_kick(kick_strength);
        }

        if high > 0.20 && high_flux > 0.075 && self.sparkle_cooldown <= 0.0 && bulb_count > 0 {
            self.sparkle_cooldown = 0.075;
            let amp = (0.55 + high_flux * 2.8).clamp(0.55, 1.0);
            self.trigger_snare(amp, bulb_count);
        }

        self.step_wire_spring(dt);
    }

    fn step_wire_spring(&mut self, dt: f32) {
        let clamped_dt = if dt.is_finite() {
            dt.clamp(0.0, 0.05)
        } else {
            0.0
        };
        // Critically-underdamped spring for crisp tactile bass cord thump (max 2.2px sag)
        let stiffness = 210.0;
        let damping = 18.0;
        let accel = -stiffness * self.wire_bounce - damping * self.wire_vel;
        self.wire_vel += accel * clamped_dt;
        self.wire_bounce = (self.wire_bounce + self.wire_vel * clamped_dt).clamp(0.0, 2.2);
        if self.wire_bounce < 0.01 && self.wire_vel.abs() < 0.05 {
            self.wire_bounce = 0.0;
            self.wire_vel = 0.0;
        }
    }

    /// Sample mirrored local spectral excess above rolling floor at normalized wire position `u`.
    fn band_excess_at(&self, u: f32) -> f32 {
        let center_dist = ((u - 0.5).abs() * 2.0).clamp(0.0, 1.0);
        let pos = center_dist * 26.0;
        let lo = (pos.floor() as usize).min(30);
        let frac = pos - lo as f32;
        self.band_excess[lo] * (1.0 - frac) + self.band_excess[lo + 1] * frac
    }

    /// Sample mirrored linear 3-band dynamic energy squared (center = bass, mid = vocals, edge = highs).
    fn linear_band_at(&self, u: f32) -> f32 {
        let d = ((u - 0.5).abs() * 2.0).clamp(0.0, 1.0);
        let raw = if d < 0.5 {
            let t = d * 2.0;
            self.dyn_bands[0] * (1.0 - t) + self.dyn_bands[1] * t
        } else {
            let t = (d - 0.5) * 2.0;
            self.dyn_bands[1] * (1.0 - t) + self.dyn_bands[2] * t
        };
        raw * raw
    }

    fn has_active_energy(&self) -> bool {
        self.kick_flash > 0.01
            || self.snare_flash > 0.01
            || self.bass_hit > 0.01
            || self.wire_bounce > 0.01
            || self.sparkles.iter().any(|&s| s > 0.01)
    }
}

#[derive(Default)]
pub(crate) struct Garland {
    blink: Blink,
    audio: AudioReact,
    bulbs: Vec<Bulb>,
    cat: RepairCat,
    hovered: Option<usize>,
    level: f32,
    color: Option<Hsla>,
    power: f32,
    clock: f32,
    using_audio_beats: bool,
    burnout_heat: f32,
    burnout_cooldown: f32,
    burnout_rng: u64,
    scare_count: u32,
    pending_scare_event: Option<u32>,
    rage: CatRage,
}

pub(crate) struct GarlandInput<'a> {
    pub(crate) width: f32,
    pub(crate) right_reserved: f32,
    pub(crate) dt: f32,
    pub(crate) ambient: Option<Hsla>,
    pub(crate) rms: Option<f32>,
    pub(crate) spectrum: Option<&'a [f32; 32]>,
    pub(crate) beat: Option<AudioBeatSnapshot>,
    pub(crate) beat_phase: Option<f64>,
    pub(crate) bpm: Option<f32>,
    pub(crate) cat_enabled: bool,
}

#[derive(Clone, Copy)]
struct BulbGlow {
    power: f32,
    flare: f32,
    pop: f32,
}

impl Garland {
    pub(crate) fn set_cat_coat(&mut self, mode: CatCoat) {
        if mode != self.cat.coat_mode {
            self.cat.coat_mode = mode;
            if self.cat.visible() {
                self.cat.choose_coat();
            }
        }
    }

    /// Test convenience wrapper for scalar-only ticks.
    #[cfg(test)]
    pub(crate) fn step(
        &mut self,
        width: f32,
        dt: f32,
        ambient: Option<Hsla>,
        rms: Option<f32>,
        beat_phase: Option<f64>,
        cat_enabled: bool,
    ) -> bool {
        self.step_audio(GarlandInput {
            width,
            right_reserved: 0.0,
            dt,
            ambient,
            rms,
            spectrum: None,
            beat: None,
            beat_phase,
            bpm: None,
            cat_enabled,
        })
    }

    pub(crate) fn click_bulb(&mut self, index: usize) -> bool {
        let Some(bulb) = self.bulbs.get_mut(index) else {
            return false;
        };
        if bulb.broken {
            if !self.cat.enabled {
                bulb.repair();
                return true;
            }
            return false;
        }
        bulb.pop();
        true
    }

    fn next_burnout_unit(&mut self) -> f32 {
        if self.burnout_rng == 0 {
            self.burnout_rng = 0xd1b5_4a32_d192_ed03;
        }
        let mut x = self.burnout_rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.burnout_rng = x;
        ((x >> 40) as f32) / ((1u32 << 24) as f32)
    }

    fn step_burnout(
        &mut self,
        dt: f32,
        wire: Wire,
        rms: Option<f32>,
        bpm: Option<f32>,
        right_reserved: f32,
    ) {
        self.burnout_cooldown = (self.burnout_cooldown - dt).max(0.0);
        let Some(level) = rms else {
            self.burnout_heat = (self.burnout_heat - dt * 0.45).max(0.0);
            return;
        };
        let eff_bpm = bpm
            .filter(|b| b.is_finite() && *b > 1.0)
            .unwrap_or(self.audio.estimated_bpm);
        let bpm_stress = if eff_bpm >= 136.0 && level >= 0.08 {
            ((eff_bpm - 136.0) / 48.0).clamp(0.15, 1.4)
        } else {
            0.0
        };
        let peak_stress = if level >= 0.27 && (self.audio.bass_hit >= 0.70 || self.audio.snare_flash >= 0.85) {
            ((level - 0.24) * 3.5).clamp(0.20, 1.3)
        } else {
            0.0
        };
        let stress = bpm_stress.max(peak_stress);
        if stress > 0.0 {
            self.burnout_heat = (self.burnout_heat + dt * stress * 0.38).min(2.5);
        } else {
            self.burnout_heat = (self.burnout_heat - dt * 0.28).max(0.0);
        }

        // Edge-triggered on both kick & snare so burnout probability is refresh-rate independent.
        let peak_hit = self.audio.kick_fired_this_step || self.audio.snare_fired_this_step;
        if self.burnout_cooldown > 0.0 || self.burnout_heat < 1.0 || !peak_hit {
            return;
        }
        let intact: Vec<usize> = self
            .bulbs
            .iter()
            .enumerate()
            .filter_map(|(i, b)| {
                (!b.broken
                    && b.age.is_none()
                    && is_bulb_interactive_at(wire.socket(i).0, wire.width, right_reserved))
                .then_some(i)
            })
            .collect();
        // Keep at least 2 interactive bulbs glowing so the strip never goes completely dark by itself.
        if intact.len() <= 2 {
            return;
        }
        let chance = (0.16 + (self.burnout_heat - 1.0) * 0.22 + bpm_stress * 0.12).clamp(0.16, 0.52);
        let roll = self.next_burnout_unit();
        if roll < chance {
            let pick = ((self.next_burnout_unit() * intact.len() as f32) as usize)
                .min(intact.len() - 1);
            let idx = intact[pick];
            self.bulbs[idx].pop();
            self.burnout_heat *= 0.35;
            self.burnout_cooldown = 5.5 + self.next_burnout_unit() * 4.0;
        }
    }

    pub(crate) fn cat_rage(&self) -> CatRage {
        self.rage
    }

    #[cfg(test)]
    pub(crate) fn is_cat_enraged(&self) -> bool {
        !matches!(self.rage, CatRage::Calm)
    }

    pub(crate) fn cat_scare_count(&self) -> u32 {
        self.scare_count
    }

    pub(crate) fn take_scare_event(&mut self) -> Option<u32> {
        self.pending_scare_event.take()
    }

    pub(crate) fn appease_cat(&mut self) {
        self.rage = CatRage::Calm;
        self.scare_count = 0;
        self.pending_scare_event = None;
        self.cat.scared = false;
        for bulb in &mut self.bulbs {
            if bulb.broken {
                bulb.repair();
            }
        }
    }

    /// Live 32-band spectral + audio-thread onset step locked to monitor VSync while audio plays.
    pub(crate) fn step_audio(&mut self, input: GarlandInput<'_>) -> bool {
        let GarlandInput {
            width,
            right_reserved,
            dt,
            ambient,
            rms,
            spectrum,
            beat,
            beat_phase,
            bpm,
            cat_enabled,
        } = input;
        let width = sanitize_non_negative(width);
        let right_reserved = sanitize_non_negative(right_reserved);
        let dt = sanitize_non_negative(dt);
        let rms = rms.map(sanitize_non_negative);
        let playing = rms.is_some();
        let fading = theme::advance(
            &mut self.power,
            playing,
            dt,
            if playing { 0.36 } else { 0.52 },
        );
        let count = (width / 49.0).round().clamp(6.0, 120.0) as usize;
        self.bulbs.resize(count, Bulb::default());
        self.using_audio_beats = beat.is_some() && beat_phase.is_none();
        if let Some(level) = rms {
            let prev_group = self.blink.group;
            let prev_age = self.blink.age;
            self.blink.step(dt, level, beat_phase);
            let beat_fired = self.blink.group != prev_group
                || (prev_age.is_none() && self.blink.age.is_some());
            self.audio
                .step(dt, count, spectrum, beat, beat_fired, level);
            // Travelling light wave glides gently on verses and speeds up on kicks & choruses.
            let tempo_boost = 1.0 + self.audio.mid_energy * 0.90 + self.audio.kick_flash * 1.15;
            self.clock = (self.clock + dt * tempo_boost) % 12.;
        } else if self.power == 0. {
            self.blink = Blink::default();
            self.audio.reset();
        } else {
            self.audio.step(dt, count, None, None, false, 0.0);
        }
        let wire = Wire::with_bounce(width, count, self.audio.wire_bounce * self.power);
        if let Some(h) = self.hovered
            && (h >= count || !is_bulb_interactive_at(wire.socket(h).0, width, right_reserved))
        {
            self.hovered = None;
        }
        let target = ambient
            .filter(|c| c.s > 0.09)
            .unwrap_or_else(theme::accent_gold);
        let target = gpui::hsla(target.h, 0.91, 0.62, 1.0);
        let current = self.color.unwrap_or(target);
        let changing = self.power > 0.0 && theme::color_dist(current, target) > 0.002;
        self.color = Some(if changing {
            let delta = (target.h - current.h + 0.5).rem_euclid(1.0) - 0.5;
            let hue = current.h + delta * (1.0 - (-2.8 * dt).exp());
            gpui::hsla(hue.rem_euclid(1.0), target.s, target.l, 1.0)
        } else {
            target
        });
        let level = (rms.unwrap_or_default() * 4.2).clamp(0.0, 1.0);
        let speed = if level > self.level { 24.0 } else { 6.0 };
        self.level = theme::damp(self.level, level, speed, dt);
        self.step_burnout(dt, wire, rms, bpm, right_reserved);
        let mut rage_moving = false;
        match &mut self.rage {
            CatRage::Calm => {}
            CatRage::Slashing { elapsed, seed } => {
                *elapsed += dt;
                rage_moving = true;
                if *elapsed >= CAT_SLASH_DURATION {
                    self.rage = CatRage::Shattered {
                        elapsed: 0.0,
                        seed: *seed,
                    };
                }
            }
            CatRage::Shattered { elapsed, .. } => {
                *elapsed += dt;
                rage_moving = true;
            }
        }
        let mut moving = fading
            || changing
            || rage_moving
            || (self.power > 0.0 && (self.level - level).abs() > 0.002)
            || (self.power > 0.0 && self.audio.has_active_energy());
        for (i, bulb) in self.bulbs.iter_mut().enumerate() {
            moving |= bulb.step(dt, self.hovered == Some(i));
        }
        let (cat_visible, repaired) =
            self.cat
                .step(width, dt, wire, &mut self.bulbs, cat_enabled, right_reserved);
        if repaired && matches!(self.rage, CatRage::Calm) {
            // A calm completed repair breaks the consecutive scare streak ("подряд").
            self.scare_count = 0;
        }
        moving |= cat_visible;
        moving
    }

    /// Compute per-bulb intensity, bloom flare, white-hot tint, scale pop, and hue shift.
    /// Instantaneous symmetrical beat-locked groove (no lagging directional snakes):
    /// moody resting glow (`~0.16..0.28`) slams straight to `1.00` right on every kick and snare.
    fn bulb_visual(&self, index: usize, bulb: Bulb, master: f32, beat: f32) -> (f32, f32, f32, f32, f32) {
        let count_f = self.bulbs.len().max(1) as f32;
        let u = (index as f32 + 0.5) / count_f;
        let edge_dist = ((u - 0.5).abs() * 2.0).clamp(0.0, 1.0);
        let spec_excess = self.audio.band_excess_at(u);
        let dyn_band = self.audio.linear_band_at(u);
        let sparkle = self.audio.sparkles.get(index).copied().unwrap_or(0.0);
        let wave = 0.5 + 0.5 * (self.clock * TAU / 3.0 - index as f32 * 0.83).cos();

        let is_kick_group = index % 2 == self.audio.kick_parity;
        let kick_group = if is_kick_group {
            0.86 - 0.14 * edge_dist
        } else {
            0.24
        };
        let snare_group = if !is_kick_group {
            0.76 + 0.12 * edge_dist
        } else {
            0.20
        };

        let kick_punch = self.audio.kick_flash * kick_group;
        let snare_punch = self.audio.snare_flash * snare_group + sparkle * 0.78;

        // Resting idle between beats stays moody (~0.15..0.28) so every hit pops cleanly.
        let rest_floor = 0.11 + 0.08 * wave + spec_excess * 0.28 + dyn_band * 0.18;
        let intensity = (rest_floor
            + kick_punch
            + snare_punch
            + if self.using_audio_beats { 0.0 } else { 0.18 * beat }
            + bulb.hover * 0.22)
            .clamp(0.0, 1.0);

        let flare = (kick_punch * 0.95 + snare_punch * 0.98 + spec_excess * 0.28).clamp(0.0, 1.0);
        let white_mix = (snare_punch * 0.50 + kick_punch * 0.18).clamp(0.0, 0.60);
        let beat_hue = self.audio.kick_flash * 0.035 - self.audio.snare_flash * 0.025;
        let audio_pop = if bulb.broken {
            0.0
        } else {
            (kick_punch * 0.20 + snare_punch * 0.15 + spec_excess * 0.06).min(0.25) * master
        };
        (intensity, flare, white_mix, audio_pop, beat_hue)
    }

    #[cfg(test)]
    fn bulb_intensity_at(&self, index: usize) -> f32 {
        let master = theme::smoothstep(self.power);
        let bulb = self.bulbs.get(index).copied().unwrap_or_default();
        self.bulb_visual(index, bulb, master, 0.0).0 * master
    }

    pub(crate) fn has_audio_motion(&self) -> bool {
        self.power > 0.001 && self.audio.has_active_energy()
    }

    pub(crate) fn has_interactive_motion(&self) -> bool {
        (self.power > 0.001 && self.power < 0.999)
            || !matches!(self.rage, CatRage::Calm)
            || self.bulbs.iter().enumerate().any(|(i, b)| {
                let target_hover = if self.hovered == Some(i) { 1.0 } else { 0.0 };
                b.age.is_some() || (b.hover - target_hover).abs() > 0.001
            })
            || self.cat.visible()
    }

    fn scare_cat(&mut self, width: f32, right_reserved: f32) {
        if self.cat.scare() {
            self.scare_count = self.scare_count.saturating_add(1);
            self.pending_scare_event = Some(self.scare_count);
            if self.scare_count >= CAT_RAGE_SCARES && matches!(self.rage, CatRage::Calm) {
                let seed = self
                    .burnout_rng
                    .wrapping_add(0x9e37_79b9_7f4a_7c15)
                    .wrapping_mul(self.scare_count as u64 + 1);
                self.rage = CatRage::Slashing {
                    elapsed: 0.0,
                    seed: if seed == 0 { 0x517c_c1b7_2722_0a95 } else { seed },
                };
                let width = sanitize_non_negative(width);
                let right_reserved = sanitize_non_negative(right_reserved);
                let wire = Wire::with_bounce(
                    width,
                    self.bulbs.len(),
                    self.audio.wire_bounce * theme::smoothstep(self.power),
                );
                for (i, bulb) in self.bulbs.iter_mut().enumerate() {
                    if i % 2 == 0
                        && is_bulb_interactive_at(wire.socket(i).0, width, right_reserved)
                    {
                        bulb.pop();
                    }
                }
            }
        }
    }

    pub(crate) fn render<T: 'static>(
        &self,
        width: f32,
        right_reserved: f32,
        state: fn(&mut T) -> &mut Self,
        cx: &mut Context<T>,
    ) -> impl IntoElement {
        let width = sanitize_non_negative(width);
        let right_reserved = sanitize_non_negative(right_reserved);
        let master = theme::smoothstep(self.power);
        let wire = Wire::with_bounce(width, self.bulbs.len(), self.audio.wire_bounce * master);
        let clock = self.clock;
        let beat = self
            .blink
            .age
            .map_or(0., |age| 1. - theme::smoothstep(age / 0.20));
        let bass_hit = self.audio.bass_hit * master;
        let mut strip = div()
            .absolute()
            .top_0()
            .left_0()
            .w(px(width))
            .h(px(HEIGHT))
            // Let the bulb shadows fade naturally below the fixed-height header.
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| wire.paint(bounds, window),
                )
                .size_full(),
            );
        let base = self.color.unwrap_or_else(theme::accent_gold);
        for (i, &bulb) in self.bulbs.iter().enumerate() {
            let (x, y) = wire.socket(i);
            let interactive = is_bulb_interactive_at(x, width, right_reserved);
            let blink_mask = if self.using_audio_beats {
                1.0
            } else {
                self.blink.power(i)
            };
            let power = master * blink_mask * if bulb.broken { 0.12 } else { 1.0 };
            let shape = Shape::at(i);
            let (intensity, raw_flare, white_mix, audio_pop, pulse_hue) =
                self.bulb_visual(i, bulb, master, beat);
            let flare = raw_flare * power;
            let raw_color = light_color(base.h + pulse_hue, i, clock, intensity);
            let vivid_color = if white_mix > 0.05 {
                theme::lerp_hsla(raw_color, theme::white(), white_mix)
            } else {
                raw_color
            };
            let color = theme::lerp_hsla(rgb(0x282932).into(), vivid_color, power);
            let bulb_el = div()
                .id(("holiday-light", i))
                .absolute()
                .left(px(x - 15.0))
                .top(px(y - 2.0))
                .w(px(30.))
                .h(px(28.))
                .when(interactive, |d| {
                    d.occlude()
                        .cursor_pointer()
                        .on_hover(cx.listener(move |this, &inside: &bool, _, cx| {
                            let lights = state(this);
                            if inside {
                                lights.hovered = Some(i);
                            } else if lights.hovered == Some(i) {
                                lights.hovered = None;
                            }
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            state(this).click_bulb(i);
                            cx.stop_propagation();
                            cx.notify();
                        }))
                })
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, _| {
                            let glow = BulbGlow {
                                power: intensity * power,
                                flare,
                                pop: audio_pop,
                            };
                            paint_bulb(window, bounds, bulb, shape, color, glow);
                        },
                    )
                    .size_full(),
                );
            strip = strip.child(bulb_el);
        }
        let cat = self.cat;
        if cat.can_lure() || matches!(cat.phase, CatPhase::FetchingFish | CatPhase::Eating) {
            let ready = cat.can_lure();
            let remaining = if cat.phase == CatPhase::Eating {
                1. - theme::smoothstep((cat.elapsed / MEAL - 0.1) / 0.75)
            } else { 1. };
            let fish = div().id("holiday-cat-fish").absolute()
                .left(px(cat.fish_x(wire, right_reserved) - FISH_HALF_WIDTH))
                .top(px(18.)).w(px(34.)).h(px(28.))
                .rounded_full()
                .when(ready, |d| d.occlude().cursor_pointer()
                    .bg(rgb(0x133846))
                    .hover(|style| style.bg(rgb(0x20556a)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        state(this).cat.lure(width);
                        cx.stop_propagation();
                        cx.notify();
                    })))
                .child(canvas(|_, _, _| (), move |bounds, _, window, _| {
                    paint_fish(window, bounds, remaining, cat.fish_left);
                }).size_full());
            strip = strip.child(fish);
        }
        if cat.visible() {
            let socket_y = cat.target.filter(|&i| i < wire.bulbs)
                .map_or(16., |i| wire.socket(i).1 + 8.);
            strip = strip.child(
                div()
                    .id("holiday-repair-cat")
                    .absolute()
                    .left(px(cat.x - 30.))
                    .top_0()
                    .w(px(60.))
                    .h(px(HEIGHT))
                    .occlude()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        state(this).scare_cat(width, right_reserved);
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| {
                                paint_cat(window, bounds, cat, socket_y, bass_hit)
                            },
                        )
                        .size_full(),
                    ),
            );
        }
        strip
    }
}

fn paint_bulb(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    bulb: Bulb,
    shape: Shape,
    color: Hsla,
    glow: BulbGlow,
) {
    let BulbGlow {
        power,
        flare,
        pop: audio_pop,
    } = glow;
    let rect = |x, y, w, h| Bounds::new(bounds.origin + point(px(x), px(y)), size(px(w), px(h)));
    let dot = |x: f32, y: f32, r: f32, c: Hsla| {
        fill(rect(x - r, y - r, 2. * r, 2. * r), c).corner_radii(px(r))
    };
    let white = theme::white();
    window.paint_quad(fill(rect(11.5, 1., 7., 6.), rgb(0x434349)).corner_radii(px(2.)));
    window.paint_quad(fill(rect(12., 4., 6., 1.), rgb(0xb9a684)));
    if let Some(age) = bulb.age.filter(|&age| age < BURST) {
        let t = age / BURST;
        for j in 0..12 {
            let angle = j as f32 * TAU / 12.0;
            let reach = (14.0 + 8.0 * (j % 2) as f32) * theme::ease_out_cubic(t);
            let spark = if j % 3 == 0 { white } else { color };
            window.paint_quad(dot(
                15. + reach * angle.cos(),
                11. + reach * angle.sin() * 0.65 + t * t * 8.,
                1.65 - t,
                theme::with_alpha(spark, 1.0 - t),
            ));
        }
    }
    let scale = (bulb.scale() * (0.94 + audio_pop)).min(1.24);
    if scale < 0.01 {
        return;
    }
    let (width, height) = shape.dimensions();
    let half = 0.5 * width * scale;
    let glass = rect(15. - half, 6., 2. * half, height * scale);
    let radius = px(half);
    let halo = |blur: f32, spread: f32, alpha: f32| BoxShadow {
        color: theme::with_alpha(color, (alpha * (power * 0.72 + flare * 0.68) * scale).min(0.98)),
        offset: point(px(0.), px(1.)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: false,
    };
    if power > 0.0 && !bulb.broken {
        let outer_blur = 12.0 + flare * 24.0;
        let outer_spread = 2.0 + flare * 10.0;
        let inner_blur = 5.0 + flare * 7.0;
        window.paint_drop_shadows(
            glass,
            radius.into(),
            &[
                halo(outer_blur, outer_spread, 0.36 + flare * 0.46),
                halo(inner_blur, 0.5 + flare * 3.0, 0.85),
            ],
        );
    }
    let color = if bulb.broken {
        theme::lerp_hsla(rgb(0x484650).into(), color, 0.12)
    } else {
        color
    };
    let shine = theme::lerp_hsla(color, white, (0.10 + 0.58 * power + 0.28 * flare).min(0.96));
    let gradient = linear_gradient(
        155.,
        linear_color_stop(color, 0.),
        linear_color_stop(shine, 1.),
    );
    match shape {
        Shape::Globe | Shape::Capsule => {
            window.paint_quad(fill(glass, gradient).corner_radii(radius));
        }
        Shape::Icicle | Shape::Diamond => {
            let at = |x: f32, y: f32| {
                bounds.origin + point(px(15. + x * half), px(6. + y * height * scale))
            };
            let mut path = PathBuilder::fill();
            path.move_to(at(-0.45, 0.));
            if shape == Shape::Icicle {
                path.curve_to(at(-1., 0.26), at(-1., 0.05));
                path.curve_to(at(0., 1.), at(-1., 0.55));
                path.curve_to(at(1., 0.26), at(1., 0.55));
                path.curve_to(at(0.45, 0.), at(1., 0.05));
            } else {
                path.line_to(at(-1., 0.4));
                path.line_to(at(0., 1.));
                path.line_to(at(1., 0.4));
                path.line_to(at(0.45, 0.));
            }
            path.close();
            if let Ok(glass) = path.build() {
                window.paint_path(glass, gradient);
            }
        }
    }
    // Hot incandescent filament core that ignites on beats and chorus peaks
    if !bulb.broken && power > 0.35 {
        let core_alpha = ((power - 0.35) * 0.95 + flare * 0.55).clamp(0.0, 0.92);
        let core_r = (1.6 + flare * 1.4) * scale;
        window.paint_quad(dot(
            15.0,
            6.0 + height * scale * 0.42,
            core_r,
            theme::with_alpha(white, core_alpha),
        ));
    }
    let reflection = theme::with_alpha(white, (0.25 + 1.5 * power).min(1.0));
    window.paint_quad(dot(
        15. - half * 0.33,
        6. + 4. * scale,
        1.35 * scale,
        reflection,
    ));
    // Crisp 4-point optical star-glint cross on kick shockwaves & hi-hat sparkles
    if !bulb.broken && flare > 0.42 {
        let glint_t = ((flare - 0.42) / 0.58).clamp(0.0, 1.0);
        let arm = (3.5 + glint_t * 6.5) * scale;
        let thick = 1.2;
        let cy = 6.0 + height * scale * 0.42;
        let glint_col = theme::with_alpha(white, glint_t * 0.88);
        window.paint_quad(
            fill(rect(15.0 - arm, cy - thick * 0.5, arm * 2.0, thick), glint_col)
                .corner_radii(px(thick * 0.5)),
        );
        window.paint_quad(
            fill(rect(15.0 - thick * 0.5, cy - arm * 0.85, thick, arm * 1.7), glint_col)
                .corner_radii(px(thick * 0.5)),
        );
    }
    if bulb.broken {
        let at = |x: f32, y: f32| bounds.origin + point(px(x), px(y));
        let mut crack = PathBuilder::stroke(px(1.1));
        crack.move_to(at(15.0, 8.0));
        crack.line_to(at(13.2, 10.2));
        crack.line_to(at(15.7, 11.6));
        crack.line_to(at(13.5, 14.0));
        if let Ok(path) = crack.build() {
            window.paint_path(path, rgb(0x24232a));
        }
    }
}

fn paint_fish(window: &mut Window, bounds: Bounds<Pixels>, remaining: f32, from_left: bool) {
    if remaining < 0.02 { return; }
    let scale = remaining.sqrt();
    let dir = if from_left { 1. } else { -1. };
    let center = bounds.origin + point(px(17. - dir * (1. - scale) * 3.), px(14. + (1. - scale) * 5.));
    let at = |x: f32, y: f32| center + point(px(dir * x * scale), px(y * scale));
    let mut fish = PathBuilder::fill();
    fish.move_to(at(-12., 0.));
    fish.curve_to(at(6., -1.6), at(-4., -10.));
    fish.line_to(at(12., -6.));
    fish.line_to(at(10., 0.));
    fish.line_to(at(12., 6.));
    fish.line_to(at(6., 1.6));
    fish.curve_to(at(-12., 0.), at(-4., 10.));
    fish.close();
    if let Ok(path) = fish.build() {
        window.paint_path(path, rgb(0x69ddf1));
    }
    let dot = |x, y, r: f32, color| {
        let r = px(r * scale);
        fill(Bounds::new(at(x, y) - point(r, r), size(r + r, r + r)), rgb(color)).corner_radii(r)
    };
    window.paint_quad(dot(-7., -0.5, 1.35, 0x11283a));
    window.paint_quad(dot(-2., -2., 1., 0xc3f8ff));
    window.paint_quad(dot(1., -1., 0.8, 0xc3f8ff));
}

fn paint_cat(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    cat: RepairCat,
    socket_y: f32,
    bass_hit: f32,
) {
    // All coordinates are local to the cat, facing right, with its feet at y=44.
    let at = |x: f32, y: f32| bounds.origin + point(px(30. + cat.facing * x), px(y));
    let oval = |x: f32, y: f32, w: f32, h: f32, color| {
        let origin = at(x, y) - point(px(w * 0.5), px(h * 0.5));
        fill(Bounds::new(origin, size(px(w), px(h))), rgb(color))
            .corner_radii(px(w.min(h) * 0.5))
    };
    let run = (cat.speed / 150.).clamp(0., 1.);
    let fixing = cat.phase == CatPhase::Repairing;
    let startled = cat.phase == CatPhase::Startled;
    let t = cat.elapsed;
    let leap = if startled { (t / 0.32 * TAU * 0.5).sin().max(0.) } else { 0. };
    let lift = if fixing {
        theme::smoothstep(t / 0.28) * theme::smoothstep((FIX_TIME - t) / 0.19)
    } else { 0. };
    let taps = ((t - 0.32) * TAU / 0.32).cos() * 0.5 + 0.5;
    let reach = lift * (0.65 + 0.35 * taps);
    let stride = cat.stride;
    let bounce = run * (stride * 2.).cos() * 1.15;
    let y = 33. + bounce - 9. * leap - lift * 1.7;
    let bite = cat.bite();
    let head_y = y - 6. - lift * 2.5 + run * (stride * 2. - 0.55).sin() * 0.6 + bite * 6. + bass_hit * 1.8;
    let [fur, cream, stripe, tail_color, paw, eye] = match cat.coat {
        CatCoat::Grey => [0x9caec9, 0xe9f3ff, 0x586783, 0x7f91ae, 0xb9c9df, 0x202137],
        CatCoat::White => [0xfaf5eb, 0xffffff, 0xcabfd4, 0xe1dced, 0xe7dfea, 0x354c6a],
        CatCoat::Black => [0x48475a, 0xeee6da, 0x252431, 0x56556a, 0xaaa7bb, 0xffd752],
        CatCoat::Ginger | CatCoat::Random => [0xf49a48, 0xffe6ba, 0xbc592b, 0xdf7935, 0xe7aa71, 0x392234],
    };
    let swing = 3.8 * (stride - 0.8).sin() * run + 2. * lift * taps + 3. * bite;
    let tip = (-22. + swing, y - 13. + 2. * run * stride.cos() + 4. * leap);
    let mut tail = PathBuilder::stroke(px(5.));
    tail.move_to(at(-9., y + 1.));
    tail.curve_to(at(-21., y - 5.), at(-19., y + 2.));
    tail.curve_to(at(tip.0, tip.1), at(-21. + swing * 0.4, y - 13.));
    if let Ok(path) = tail.build() {
        window.paint_path(path, rgb(tail_color));
    }
    window.paint_quad(oval(tip.0, tip.1, 5.3, 5.3, cream));

    // Diagonal paws swing together. The planted pair travels backwards under the body.
    for (offset, phase, far) in [(-8., 0., true), (7., 0.5, true), (-8., 0.5, false), (7., 0., false)] {
        if !far && offset > 0. && lift > 0. {
            continue;
        }
        let angle = stride + phase * TAU;
        let x = offset + angle.cos() * run * 4.8 + leap * offset * 0.4;
        let foot = 42. - (-angle.sin()).max(0.) * 4. * run - leap * 11.;
        window.paint_quad(oval(x, (foot + y) * 0.5, 4.5, (foot - y).max(3.) + 2., if far { stripe } else { fur }));
        window.paint_quad(oval(x + 0.6, foot, 5.8, 4., if far { paw } else { cream }));
    }
    window.paint_quad(oval(-1., y, 27. + run * 1.5, 14. + leap * 2., fur));
    for x in [-8., -3.] {
        window.paint_quad(oval(x, y - 4.8, 2.4, 4.6, stripe));
    }
    window.paint_quad(oval(3., y + 3.6, 13., 6., cream));
    window.paint_quad(oval(8., y - 0.5, 13., 4.3, 0xd62947));
    window.paint_quad(oval(11., y + 2., 3., 3., 0xffdb53));

    // Ears flatten at the top of the startled jump.
    for side in [-1., 1.] {
        let x = 11. + side * 6.;
        let mut ear = PathBuilder::fill();
        ear.move_to(at(x - 4., head_y - 3.));
        ear.line_to(at(x + side * (2. + 3. * leap), head_y - 12. + 4. * leap));
        ear.line_to(at(x + 4., head_y - 3.));
        ear.close();
        if let Ok(path) = ear.build() { window.paint_path(path, rgb(fur)); }
        window.paint_quad(oval(x + side, head_y - 6. + leap * 2., 2.6, 4., 0xf47868));
    }
    window.paint_quad(oval(11., head_y, 20., 15., fur));
    window.paint_quad(oval(11., head_y - 5.6, 2.3, 4., stripe));
    window.paint_quad(oval(13., head_y + 3.5, 11., 6., cream));
    let blink = if fixing { theme::smoothstep((taps - 0.78) / 0.22) * lift } else { bite };
    for x in [9., 17.] {
        let eye_y = head_y - 0.6 - lift * 1.3;
        window.paint_quad(oval(x, eye_y, 2.6 + leap, 3.6 + leap * 1.8 - blink * 2.7, eye));
        if blink < 0.5 { window.paint_quad(oval(x + 0.35, eye_y - 0.8, 0.95, 0.95, 0xffffff)); }
    }
    window.paint_quad(oval(13., head_y + 2., 2.7, 1.8, 0x392234));

    if lift > 0. {
        let paw_x = 8. + (REACH - 8.) * reach;
        let paw_y = 42. + (socket_y - 42.) * reach;
        let mut arm = PathBuilder::stroke(px(4.6));
        arm.move_to(at(7., y + 2.));
        arm.curve_to(at(paw_x, paw_y), at(paw_x, y + 8.));
        if let Ok(path) = arm.build() { window.paint_path(path, rgb(tail_color)); }
        window.paint_quad(oval(paw_x, paw_y, 6., 5.6, cream));
        if reach > 0.91 {
            let r = 3.5 * (reach - 0.91) / 0.09;
            window.paint_quad(oval(REACH, socket_y - 4., 1.8, 2. * r, 0xffdd65));
            window.paint_quad(oval(REACH, socket_y - 4., 2. * r, 1.8, 0xfff1ab));
        }
    }
    if startled {
        window.paint_quad(oval(25., head_y - 6., 2.6, 7., 0xffdc5b));
        window.paint_quad(oval(25., head_y, 2.6, 2.6, 0xffdc5b));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_beats_black_out_alternating_groups_then_restore_them() {
        let mut blink = Blink::default();
        for frame in 0..=120 {
            let phase = frame as f64 / 60.;
            blink.step(1. / 120., 0.10, Some(phase));
            let dark = (0..20)
                .filter(|&i| blink.power(i) == 0.)
                .collect::<Vec<_>>();
            match frame {
                60..=70 => assert_eq!(dark, [2, 6, 10, 14, 18]),
                80..=119 => assert!((0..20).all(|i| blink.power(i) == 1.)),
                120 => assert_eq!(dark, [0, 4, 8, 12, 16]),
                _ => {}
            }
        }
    }

    #[test]
    fn level_spikes_work_without_dj_and_sustained_audio_does_not_strobe() {
        let mut blink = Blink::default();
        for _ in 0..60 {
            blink.step(1. / 60., 0.05, None);
            assert!(blink.age.is_none());
        }
        blink.step(1. / 60., 0.22, None);
        assert_eq!(blink.power(2), 0.);
        for _ in 0..60 {
            blink.step(1. / 60., 0.22, None);
            assert_eq!(blink.power(0), 1.);
        }
        assert!(blink.age.is_none());
        blink.step(1. / 60., 0.4, None);
        assert_eq!(blink.power(0), 0.);
    }

    #[test]
    fn each_bulb_changes_hue_even_at_constant_volume() {
        for i in 0..40 {
            let start = light_color(0.9, i, 0.0, 0.5);
            assert!(theme::color_dist(start, light_color(0.9, i, 6.0, 0.5)) > 0.5);
            assert!(theme::color_dist(start, light_color(0.9, i, 12.0, 0.5)) < 0.001);
        }
    }

    #[test]
    fn draped_bulbs_follow_the_cord_and_clear_the_controls() {
        for count in 6..=120 {
            let width = count as f32 * 49.;
            let wire = Wire::new(width, count);
            assert_eq!(wire.pin_x(0), 0.);
            assert_eq!(wire.pin_x(wire.spans), width);
            for span in 0..wire.spans {
                let left = wire.pin_x(span);
                let right = wire.pin_x(span + 1);
                let mut lowest = PIN_Y;
                for i in span * count / wire.spans..(span + 1) * count / wire.spans {
                    let (x, y) = wire.socket(i);
                    assert!(left + 15. < x && x < right - 15.);
                    let t = (x - left) / (right - left);
                    let control = PIN_Y + 2. * wire.sag(span);
                    let expected =
                        (1. - t).powi(2) * PIN_Y + 2. * (1. - t) * t * control + t * t * PIN_Y;
                    assert!((expected - y).abs() < 0.001);
                    lowest = lowest.max(y);
                    let shape = Shape::at(i);
                    assert!(shape != Shape::at(i + 1));
                    assert!(y + 4. + shape.dimensions().1 * 1.22 <= HEIGHT);
                }
                assert!(lowest > PIN_Y + 9.);
            }
        }
    }

    #[test]
    fn music_changes_color_and_brightness_without_a_jump() {
        let mut lights = Garland::default();
        let blue = rgb(0x3377ee).into();
        let red = rgb(0xee3344).into();
        lights.step(1000., 0.0, Some(blue), Some(0.0), None, false);
        let before = lights.color.unwrap();
        assert!(lights.step(1000., 0.016, Some(red), Some(0.22), None, false));
        let first = lights.color.unwrap();
        assert!(theme::color_dist(before, first) < 0.1);
        assert!(lights.level > 0.0 && lights.level < 0.92);
        for _ in 0..180 {
            lights.step(1000., 1.0 / 60.0, Some(red), Some(0.0), None, false);
        }
        assert!(theme::color_dist(first, lights.color.unwrap()) > 0.5);
        assert!(lights.level < 0.001);
        assert!(!lights.step(1000., 0.016, Some(red), Some(0.0), None, false));
    }

    #[test]
    fn lamps_fade_on_pause_and_resume_without_flickering_in_quiet_passages() {
        let mut lights = Garland::default();
        assert!(!lights.step(1000., 0., None, None, None, false));
        assert_eq!(lights.power, 0.);
        lights.step(1000., 0.4, None, Some(0.), None, false);
        assert_eq!(lights.power, 1.);
        let phase = lights.clock;
        assert!(lights.step(1000., 0.26, None, None, None, false));
        assert_eq!(lights.power, 0.5);
        assert!(!lights.step(1000., 0.3, None, None, None, false));
        assert_eq!(lights.power, 0.);
        assert_eq!(lights.clock, phase);
        assert!(lights.step(1000., 0.18, None, Some(0.2), None, false));
        assert_eq!(lights.power, 0.5);
    }

    #[test]
    fn broken_bulbs_stay_dark_until_the_cat_repairs_them() {
        let mut lights = Garland::default();
        let width = 300.0;
        lights.step(width, 0.0, None, None, None, true);
        lights.bulbs[0].pop();
        for _ in 0..360 {
            lights.step(width, 1. / 60., None, None, None, true);
        }
        assert!(!lights.bulbs[0].broken);
        assert!(lights.bulbs[0].age.is_none());
        assert_eq!(lights.bulbs[0].scale(), 1.0);
    }

    #[test]
    fn a_popped_bulb_stays_broken_after_its_burst_animation() {
        let mut bulb = Bulb::default();
        bulb.pop();
        for _ in 0..60 {
            bulb.step(1. / 60., false);
        }
        assert!(bulb.broken);
        assert!(bulb.age.is_none());
        assert!(bulb.scale() < 1.0);
        bulb.repair();
        for _ in 0..60 {
            bulb.step(1. / 60., false);
        }
        assert!(!bulb.broken);
        assert_eq!(bulb.scale(), 1.0);
    }

    #[test]
    fn fish_brings_cat_back_from_either_edge_before_repairing() {
        let width = 980.;
        let wire = Wire::new(width, 20);
        for i in [0, 19] {
            let mut lights = Garland::default();
            lights.set_cat_coat(CatCoat::Random);
            let tick = |g: &mut Garland| g.step(width, 1. / 60., None, None, None, true);
            tick(&mut lights);
            lights.bulbs[i].pop();
            let broken_size = lights.bulbs[i].scale();
            assert!(broken_size > 0. && broken_size < 1.);
            tick(&mut lights);
            assert_eq!(lights.cat.x < 0., i == 0);
            for _ in 0..30 { tick(&mut lights); }
            assert_eq!(lights.bulbs[i].scale(), broken_size);
            lights.scare_cat(width, 0.0);
            for _ in 0..100 { tick(&mut lights); }
            assert!(lights.cat.can_lure());
            assert!(lights.bulbs[i].broken);
            lights.cat.lure(width);
            let coat = lights.cat.coat;
            assert!(coat != CatCoat::Random);
            let mut ate = false;
            let mut touched = false;
            for _ in 0..300 {
                tick(&mut lights);
                assert_eq!(lights.cat.coat, coat);
                if lights.cat.phase == CatPhase::Eating {
                    let mouth = lights.cat.x + lights.cat.facing * 16.;
                    assert!((mouth - lights.cat.fish_x(wire, 0.0)).abs() < 1.);
                    assert!(lights.bulbs[i].broken);
                    ate |= lights.cat.bite() > 0.9;
                }
                if lights.cat.phase == CatPhase::Repairing {
                    assert!(ate);
                    let paw = lights.cat.x + lights.cat.facing * REACH;
                    assert!((paw - wire.socket(i).0).abs() < 1.);
                    touched = true;
                }
            }
            assert!(touched && !lights.bulbs[i].broken && !lights.cat.visible());
        }
    }

    #[test]
    fn scaring_the_cat_leaves_broken_bulbs_unrepaired_until_reenabled() {
        let mut lights = Garland::default();
        let width = 300.0;
        lights.step(width, 0.0, None, None, None, true);
        lights.bulbs[0].pop();
        for _ in 0..4 {
            lights.step(width, 1. / 60., None, None, None, true);
        }
        lights.scare_cat(width, 0.0);
        for _ in 0..300 {
            lights.step(width, 1. / 60., None, None, None, true);
        }
        assert!(lights.bulbs[0].broken);
        assert!(lights.cat.scared);
        lights.step(width, 1. / 60., None, None, None, false);
        for _ in 0..360 {
            lights.step(width, 1. / 60., None, None, None, true);
        }
        assert!(!lights.bulbs[0].broken);
    }

    #[test]
    fn spectral_kick_triggers_instant_beat_punch_sparkles_and_cord_bounce() {
        let mut lights = Garland::default();
        let quiet = [0.04f32; 32];
        for _ in 0..30 {
            lights.step_audio(GarlandInput {
                width: 1000.0,
                right_reserved: 0.0,
                dt: 1.0 / 60.0,
                ambient: None,
                rms: Some(0.05),
                spectrum: Some(&quiet),
                beat: None,
                beat_phase: None,
                bpm: None,
                cat_enabled: false,
            });
        }
        assert!(lights.audio.kick_flash < 0.01);

        let mut kick = [0.08f32; 32];
        for b in &mut kick[0..5] {
            *b = 0.92;
        }
        for b in &mut kick[24..32] {
            *b = 0.85;
        }
        lights.step_audio(GarlandInput {
            width: 1000.0,
            right_reserved: 0.0,
            dt: 1.0 / 60.0,
            ambient: None,
            rms: Some(0.32),
            spectrum: Some(&kick),
            beat: None,
            beat_phase: None,
            bpm: None,
            cat_enabled: false,
        });
        assert!(lights.audio.kick_flash > 0.5, "kick should trigger instant punch");
        assert!(lights.audio.bass_hit > 0.5);
        // A beat must not promote the entire window to continuous monitor-rate redraw.
        assert!(lights.has_audio_motion());
        assert!(!lights.has_interactive_motion());
        assert!(lights.audio.wire_bounce > 0.0 && lights.audio.wire_bounce <= 2.2);
        assert!(
            lights.audio.sparkles.iter().any(|&s| s > 0.4),
            "high-frequency burst should spawn sparkles"
        );
        // After playback stops and fades out, interactive motion settles to false (0% CPU idle)
        for _ in 0..120 {
            lights.step_audio(GarlandInput {
                width: 1000.0,
                right_reserved: 0.0,
                dt: 1.0 / 60.0,
                ambient: None,
                rms: None,
                spectrum: None,
                beat: None,
                beat_phase: None,
                bpm: None,
                cat_enabled: false,
            });
        }
        assert!(!lights.has_interactive_motion());
    }

    #[test]
    fn mastered_pcm_pipeline_captures_every_beat_with_high_visual_contrast() {
        use std::f32::consts::PI;
        use noctune_audio::sink::OutputShared;
        use noctune_audio::OUTPUT_SAMPLE_RATE;

        let sr = OUTPUT_SAMPLE_RATE as f32;
        let shared = OutputShared::new(1.0);
        let mut lights = Garland::default();

        // Warm up Garland power to 1.0 with continuous loud 808 + synth pad
        let kick_times = [0.50f32, 0.96, 1.12, 1.58, 2.04];
        let snare_times = [0.73f32, 1.35, 1.81];
        let total_secs = 2.40f32;
        let frame_dt = 1.0 / 60.0;
        let frames_per_ui = (sr * frame_dt).round() as usize;
        let mut noise_state = 0x9e37_79b9u32;

        let mut sample_idx = 0usize;
        let mut kick_peaks = vec![0.0f32; kick_times.len()];
        let mut snare_peaks = vec![0.0f32; snare_times.len()];
        let mut between_beat_samples = Vec::new();

        let ui_steps = (total_secs / frame_dt).round() as usize;
        for step in 0..ui_steps {
            let mut pcm = Vec::with_capacity(frames_per_ui * 2);
            let mut power_sum = 0.0f32;
            for _ in 0..frames_per_ui {
                let t = sample_idx as f32 / sr;
                let mut s = 0.24 * (2.0 * PI * 60.0 * t).sin()
                    + 0.11 * (2.0 * PI * 330.0 * t).sin();
                for &kt in &kick_times {
                    let dt = t - kt;
                    if (0.0..0.085).contains(&dt) {
                        let env = (-dt * 34.0).exp();
                        let freq = 52.0 + 110.0 * (-dt * 45.0).exp();
                        s += 0.68 * env * (2.0 * PI * freq * dt).sin();
                    }
                }
                for &st in &snare_times {
                    let dt = t - st;
                    if (0.0..0.075).contains(&dt) {
                        noise_state = noise_state.wrapping_mul(1664525).wrapping_add(1013904223);
                        let white = ((noise_state >> 9) as f32 / (1u32 << 23) as f32) * 2.0 - 1.0;
                        s += 0.55 * (-dt * 42.0).exp() * white;
                    }
                }
                let limited = (s * 1.35).tanh() * 0.92;
                power_sum += limited * limited;
                pcm.push(limited);
                pcm.push(limited);
                sample_idx += 1;
            }
            shared.update_spectrum(&pcm);
            let rms = (power_sum / frames_per_ui as f32).sqrt();
            let spec = shared.spectrum();
            let beat = shared.audio_beat();

            lights.step_audio(GarlandInput {
                width: 1000.0,
                right_reserved: 0.0,
                dt: frame_dt,
                ambient: None,
                rms: Some(rms),
                spectrum: Some(&spec),
                beat: Some(beat),
                beat_phase: None,
                bpm: None,
                cat_enabled: false,
            });

            let t_now = (step + 1) as f32 * frame_dt;
            let max_bulb = (0..lights.bulbs.len())
                .map(|i| lights.bulb_intensity_at(i))
                .fold(0.0f32, f32::max);
            let avg_bulb = (0..lights.bulbs.len())
                .map(|i| lights.bulb_intensity_at(i))
                .sum::<f32>()
                / lights.bulbs.len().max(1) as f32;

            for (idx, &kt) in kick_times.iter().enumerate() {
                if t_now >= kt && t_now <= kt + 0.08 {
                    kick_peaks[idx] = kick_peaks[idx].max(max_bulb);
                }
            }
            for (idx, &st) in snare_times.iter().enumerate() {
                if t_now >= st && t_now <= st + 0.08 {
                    snare_peaks[idx] = snare_peaks[idx].max(max_bulb);
                }
            }
            // Measure resting floor between beats (e.g. 0.36..0.46s before first kick,
            // and mid-groove gaps at least 140ms away from any beat)
            if t_now > 0.36
                && kick_times.iter().all(|&kt| (t_now - kt).abs() > 0.14)
                && snare_times.iter().all(|&st| (t_now - st).abs() > 0.14)
            {
                between_beat_samples.push(avg_bulb);
            }
        }

        let rest_avg = between_beat_samples.iter().sum::<f32>()
            / between_beat_samples.len().max(1) as f32;
        for (idx, &peak) in kick_peaks.iter().enumerate() {
            assert!(
                peak > 0.85,
                "kick #{idx} at {:.2}s was swallowed! peak={peak:.3}, rest={rest_avg:.3}",
                kick_times[idx]
            );
            assert!(
                peak - rest_avg > 0.55,
                "kick #{idx} contrast too flat! peak={peak:.3}, rest={rest_avg:.3}"
            );
        }
        for (idx, &peak) in snare_peaks.iter().enumerate() {
            assert!(
                peak > 0.85,
                "snare #{idx} at {:.2}s was swallowed! peak={peak:.3}, rest={rest_avg:.3}",
                snare_times[idx]
            );
        }
    }

    #[test]
    fn high_bpm_overload_eventually_burns_out_a_bulb_while_calm_music_never_does() {
        let mut calm = Garland::default();
        let mut kick_seq = 1u32;
        for step in 0..900 {
            if step % 45 == 0 {
                kick_seq += 1;
            }
            let beat = AudioBeatSnapshot {
                kick_seq,
                kick_strength: 0.65,
                bands: [0.3, 0.25, 0.2],
                ..Default::default()
            };
            calm.step_audio(GarlandInput {
                width: 980.0,
                right_reserved: 0.0,
                dt: 1.0 / 60.0,
                ambient: None,
                rms: Some(0.12),
                spectrum: None,
                beat: Some(beat),
                beat_phase: None,
                bpm: Some(92.0),
                cat_enabled: false,
            });
        }
        assert!(
            calm.bulbs.iter().all(|b| !b.broken),
            "calm 92 BPM track should never burn out bulbs"
        );

        let mut fast = Garland::default();
        let mut fast_kick = 1u32;
        for step in 0..1200 {
            // ~180 BPM kicks (every ~20 frames at 60Hz)
            if step % 20 == 0 {
                fast_kick += 1;
            }
            let beat = AudioBeatSnapshot {
                kick_seq: fast_kick,
                kick_strength: 0.95,
                bands: [0.9, 0.7, 0.6],
                ..Default::default()
            };
            fast.step_audio(GarlandInput {
                width: 980.0,
                right_reserved: 0.0,
                dt: 1.0 / 60.0,
                ambient: None,
                rms: Some(0.32),
                spectrum: None,
                beat: Some(beat),
                beat_phase: None,
                bpm: Some(180.0),
                cat_enabled: false,
            });
        }
        let broken = fast.bulbs.iter().filter(|b| b.broken).count();
        let intact = fast.bulbs.iter().filter(|b| !b.broken).count();
        assert!(broken >= 1, "180 BPM heavy track should burn out at least one bulb");
        assert!(intact >= 2, "burnout must always leave at least 2 bulbs intact");
    }

    #[test]
    fn scaring_the_cat_repeatedly_triggers_rage_shatter_and_appease_restores_calm() {
        let mut lights = Garland::default();
        let width = 600.0;
        lights.step(width, 0.0, None, None, None, true);
        lights.bulbs[0].pop();

        for expected in 1..CAT_RAGE_SCARES {
            // Let cat enter from edge so it is visible
            for _ in 0..6 {
                lights.step(width, 1.0 / 60.0, None, None, None, true);
            }
            assert!(lights.cat.visible(), "cat should be visible before scare #{expected}");
            lights.scare_cat(width, 0.0);
            assert_eq!(lights.cat_scare_count(), expected);
            assert_eq!(lights.take_scare_event(), Some(expected));
            assert!(!lights.is_cat_enraged());
            // Let cat flee off-screen, then lure it back with fish
            for _ in 0..160 {
                lights.step(width, 1.0 / 60.0, None, None, None, true);
            }
            assert!(lights.cat.can_lure(), "cat should be lureable after scare #{expected}");
            lights.cat.lure(width);
        }

        // Final scare pushes the cat over the edge!
        for _ in 0..6 {
            lights.step(width, 1.0 / 60.0, None, None, None, true);
        }
        lights.scare_cat(width, 0.0);
        assert_eq!(lights.cat_scare_count(), CAT_RAGE_SCARES);
        assert!(matches!(lights.cat_rage(), CatRage::Slashing { .. }));
        assert!(lights.bulbs.iter().filter(|b| b.broken).count() >= 3);

        // Advance past slash duration -> Shattered ("каша") state
        for _ in 0..100 {
            lights.step(width, 1.0 / 60.0, None, None, None, true);
        }
        assert!(matches!(lights.cat_rage(), CatRage::Shattered { .. }));

        // Appeasing with fish restores calm and repairs the bulbs
        lights.appease_cat();
        assert_eq!(lights.cat_rage(), CatRage::Calm);
        assert_eq!(lights.cat_scare_count(), 0);
        assert!(lights.bulbs.iter().all(|b| !b.broken));
    }

    #[test]
    fn windows_controls_reserve_shifts_right_fish_and_excludes_rightmost_bulbs() {
        const WIN_CONTROLS: f32 = 138.0;
        let cat_right = RepairCat {
            fish_left: false,
            ..Default::default()
        };
        let cat_left = RepairCat {
            fish_left: true,
            ..Default::default()
        };

        for width in [640.0f32, 1000.0, 1440.0, 1920.0] {
            let count = (width / 49.0).round().clamp(6.0, 120.0) as usize;
            let wire = Wire::new(width, count);
            let fx_right = cat_right.fish_x(wire, WIN_CONTROLS);
            assert!(
                fx_right + FISH_HALF_WIDTH <= width - WIN_CONTROLS - FISH_CONTROLS_GAP + 0.001,
                "right fish collided with Windows controls at width={width}: fish_x={fx_right}"
            );
            assert!(
                fx_right - FISH_HALF_WIDTH >= 0.0,
                "right fish went off left edge at width={width}: fish_x={fx_right}"
            );
            // Left fish remains unchanged near left edge.
            let fx_left = cat_left.fish_x(wire, WIN_CONTROLS);
            assert!((fx_left - wire.width * 2.0 / count as f32).abs() < 0.01);

            // Rightmost bulbs whose 30px hitbox overlaps Min/Max/Close are non-interactive.
            let non_interactive: Vec<usize> = (0..count)
                .filter(|&i| !is_bulb_interactive_at(wire.socket(i).0, width, WIN_CONTROLS))
                .collect();
            assert!(
                !non_interactive.is_empty(),
                "expected rightmost bulbs under controls at width={width}"
            );
            for &i in &non_interactive {
                assert!(wire.socket(i).0 + BULB_HITBOX_HALF_W > width - WIN_CONTROLS);
            }
            for i in 0..count {
                if is_bulb_interactive_at(wire.socket(i).0, width, WIN_CONTROLS) {
                    assert!(wire.socket(i).0 + BULB_HITBOX_HALF_W <= width - WIN_CONTROLS);
                }
            }
        }

        // Verify neither auto-burnout nor repair cat touches bulbs in the reserved zone.
        let width = 1000.0;
        let mut lights = Garland::default();
        let mut kick_seq = 1u32;
        for step in 0..1200 {
            if step % 20 == 0 {
                kick_seq += 1;
            }
            let beat = AudioBeatSnapshot {
                kick_seq,
                kick_strength: 0.96,
                bands: [0.95, 0.75, 0.65],
                ..Default::default()
            };
            lights.step_audio(GarlandInput {
                width,
                right_reserved: WIN_CONTROLS,
                dt: 1.0 / 60.0,
                ambient: None,
                rms: Some(0.35),
                spectrum: None,
                beat: Some(beat),
                beat_phase: None,
                bpm: Some(180.0),
                cat_enabled: false,
            });
        }
        let wire = Wire::new(width, lights.bulbs.len());
        let mut any_interactive_broken = false;
        for (i, b) in lights.bulbs.iter().enumerate() {
            if !is_bulb_interactive_at(wire.socket(i).0, width, WIN_CONTROLS) {
                assert!(
                    !b.broken,
                    "bulb #{i} under Windows controls (x={}) must never burn out",
                    wire.socket(i).0
                );
            } else if b.broken {
                any_interactive_broken = true;
            }
        }
        assert!(any_interactive_broken, "interactive bulbs should still burn out under overload");

        // Even if a bulb under controls were manually broken, the cat ignores it.
        let mut cat_test = Garland::default();
        cat_test.step_audio(GarlandInput {
            width,
            right_reserved: WIN_CONTROLS,
            dt: 0.0,
            ambient: None,
            rms: None,
            spectrum: None,
            beat: None,
            beat_phase: None,
            bpm: None,
            cat_enabled: true,
        });
        let last = cat_test.bulbs.len() - 1;
        cat_test.bulbs[last].pop();
        for _ in 0..60 {
            cat_test.step_audio(GarlandInput {
                width,
                right_reserved: WIN_CONTROLS,
                dt: 1.0 / 60.0,
                ambient: None,
                rms: None,
                spectrum: None,
                beat: None,
                beat_phase: None,
                bpm: None,
                cat_enabled: true,
            });
        }
        assert!(
            !cat_test.cat.visible(),
            "cat must not enter to repair non-interactive bulbs under Windows controls"
        );
    }

    #[test]
    fn snare_burnout_trigger_is_edge_triggered_across_refresh_rates() {
        let mut g60 = Garland::default();
        let mut g240 = Garland::default();

        // Single snare hit (snare_seq 0 -> 1) should trigger snare_fired_this_step ONCE,
        // NOT on subsequent frames while snare_flash decays from 0.98 > 0.86.
        let init_beat = AudioBeatSnapshot {
            snare_seq: 0,
            snare_strength: 0.0,
            bands: [0.2, 0.2, 0.2],
            ..Default::default()
        };
        g60.step_audio(GarlandInput {
            width: 1000.0,
            right_reserved: 0.0,
            dt: 1.0 / 60.0,
            ambient: None,
            rms: Some(0.32),
            spectrum: None,
            beat: Some(init_beat),
            beat_phase: None,
            bpm: Some(170.0),
            cat_enabled: false,
        });
        g240.step_audio(GarlandInput {
            width: 1000.0,
            right_reserved: 0.0,
            dt: 1.0 / 240.0,
            ambient: None,
            rms: Some(0.32),
            spectrum: None,
            beat: Some(init_beat),
            beat_phase: None,
            bpm: Some(170.0),
            cat_enabled: false,
        });

        let snare_beat = AudioBeatSnapshot {
            snare_seq: 1,
            snare_strength: 1.0,
            bands: [0.3, 0.7, 0.95],
            ..Default::default()
        };
        let mut fires_60 = 0usize;
        let mut fires_240 = 0usize;
        for _ in 0..8 {
            g60.step_audio(GarlandInput {
                width: 1000.0,
                right_reserved: 0.0,
                dt: 1.0 / 60.0,
                ambient: None,
                rms: Some(0.32),
                spectrum: None,
                beat: Some(snare_beat),
                beat_phase: None,
                bpm: Some(170.0),
                cat_enabled: false,
            });
            if g60.audio.snare_fired_this_step {
                fires_60 += 1;
            }
        }
        for _ in 0..32 {
            g240.step_audio(GarlandInput {
                width: 1000.0,
                right_reserved: 0.0,
                dt: 1.0 / 240.0,
                ambient: None,
                rms: Some(0.32),
                spectrum: None,
                beat: Some(snare_beat),
                beat_phase: None,
                bpm: Some(170.0),
                cat_enabled: false,
            });
            if g240.audio.snare_fired_this_step {
                fires_240 += 1;
            }
        }
        assert_eq!(fires_60, 1);
        assert_eq!(fires_240, 1);
    }

    #[test]
    fn clicking_broken_bulb_repairs_when_cat_disabled_only() {
        let mut lights = Garland::default();
        lights.step(600.0, 0.0, None, None, None, false);
        assert!(!lights.bulbs[0].broken);
        assert!(lights.click_bulb(0));
        assert!(lights.bulbs[0].broken);
        // With cat disabled, clicking again repairs the broken bulb.
        assert!(lights.click_bulb(0));
        assert!(!lights.bulbs[0].broken);

        // With cat enabled, clicking a broken bulb leaves it broken for the cat to repair.
        lights.step(600.0, 0.0, None, None, None, true);
        assert!(lights.click_bulb(1));
        assert!(lights.bulbs[1].broken);
        assert!(!lights.click_bulb(1));
        assert!(lights.bulbs[1].broken);
    }

    #[test]
    fn calm_repair_resets_consecutive_cat_scare_count() {
        let mut lights = Garland::default();
        let width = 600.0;
        lights.step(width, 0.0, None, None, None, true);
        lights.bulbs[0].pop();

        for expected in 1..=3 {
            for _ in 0..6 {
                lights.step(width, 1.0 / 60.0, None, None, None, true);
            }
            lights.scare_cat(width, 0.0);
            assert_eq!(lights.cat_scare_count(), expected);
            for _ in 0..160 {
                lights.step(width, 1.0 / 60.0, None, None, None, true);
            }
            lights.cat.lure(width);
        }

        // Now let the cat calmly finish repairing the broken bulb without scaring it.
        for _ in 0..360 {
            lights.step(width, 1.0 / 60.0, None, None, None, true);
        }
        assert!(!lights.bulbs[0].broken);
        assert_eq!(
            lights.cat_scare_count(),
            0,
            "calm completed repair must reset the consecutive scare streak"
        );
    }

    #[test]
    fn scare_cat_respects_windows_controls_reserved_zone() {
        const WIN_CONTROLS: f32 = 138.0;
        let width = 1000.0;
        let mut lights = Garland::default();
        lights.step_audio(GarlandInput {
            width,
            right_reserved: WIN_CONTROLS,
            dt: 0.0,
            ambient: None,
            rms: None,
            spectrum: None,
            beat: None,
            beat_phase: None,
            bpm: None,
            cat_enabled: true,
        });
        lights.bulbs[0].pop();
        for scare in 1..=CAT_RAGE_SCARES {
            for _ in 0..6 {
                lights.step_audio(GarlandInput {
                    width,
                    right_reserved: WIN_CONTROLS,
                    dt: 1.0 / 60.0,
                    ambient: None,
                    rms: None,
                    spectrum: None,
                    beat: None,
                    beat_phase: None,
                    bpm: None,
                    cat_enabled: true,
                });
            }
            lights.scare_cat(width, WIN_CONTROLS);
            if scare == CAT_RAGE_SCARES {
                break;
            }
            for _ in 0..160 {
                lights.step_audio(GarlandInput {
                    width,
                    right_reserved: WIN_CONTROLS,
                    dt: 1.0 / 60.0,
                    ambient: None,
                    rms: None,
                    spectrum: None,
                    beat: None,
                    beat_phase: None,
                    bpm: None,
                    cat_enabled: true,
                });
            }
            lights.cat.lure(width);
        }
        assert!(matches!(lights.cat_rage(), CatRage::Slashing { .. }));
        let wire = Wire::new(width, lights.bulbs.len());
        let mut saw_reserved = false;
        let mut saw_broken_interactive = false;
        for (i, b) in lights.bulbs.iter().enumerate() {
            if !is_bulb_interactive_at(wire.socket(i).0, width, WIN_CONTROLS) {
                saw_reserved = true;
                assert!(
                    !b.broken,
                    "bulb #{i} under Windows controls (x={}) must not be popped by scare_cat",
                    wire.socket(i).0
                );
            } else if i % 2 == 0 {
                assert!(b.broken);
                saw_broken_interactive = true;
            }
        }
        assert!(saw_reserved && saw_broken_interactive);
    }

    #[test]
    fn wire_and_audio_sanitize_degenerate_and_non_finite_inputs() {
        for bulbs in 0..=3 {
            let wire = Wire::with_bounce(0.0, bulbs, f32::NAN);
            assert!(wire.spans >= 1);
            assert!(wire.pin_x(0).is_finite());
            assert!(wire.pin_x(wire.spans).is_finite());
            let (x, y) = wire.socket(0);
            assert!(x.is_finite() && y.is_finite());
        }
        let wire_zero = Wire::with_bounce(0.0, 6, 1.0);
        for i in 0..6 {
            let (x, y) = wire_zero.socket(i);
            assert!(x.is_finite() && y.is_finite());
        }

        let mut audio = AudioReact::default();
        audio.step(f32::NAN, 6, None, None, false, f32::NAN);
        audio.trigger_kick(f32::NAN);
        audio.trigger_snare(f32::NAN, 6);
        audio.step_wire_spring(f32::NAN);
        assert!(audio.kick_flash.is_finite() && audio.kick_flash == 0.0);
        assert!(audio.snare_flash.is_finite() && audio.snare_flash == 0.0);
        assert!(audio.bass_hit.is_finite() && audio.bass_hit == 0.0);
        assert!(audio.wire_vel.is_finite() && audio.wire_bounce.is_finite());
        assert!(audio.sparkles.iter().all(|s| s.is_finite() && *s == 0.0));

        let mut lights = Garland::default();
        lights.step_audio(GarlandInput {
            width: f32::NAN,
            right_reserved: f32::NAN,
            dt: f32::NAN,
            ambient: None,
            rms: Some(f32::NAN),
            spectrum: None,
            beat: Some(AudioBeatSnapshot {
                kick_seq: 1,
                snare_seq: 1,
                kick_strength: f32::NAN,
                snare_strength: f32::NAN,
                bands: [f32::NAN; 3],
            }),
            beat_phase: None,
            bpm: Some(f32::NAN),
            cat_enabled: false,
        });
        assert!(lights.bulbs.len() >= 6);
        assert!(lights.level.is_finite());
        assert!(lights.power.is_finite());
        assert!(lights.clock.is_finite());
        assert!(lights.audio.kick_flash.is_finite());
        assert!(lights.audio.wire_bounce.is_finite());
    }
}
