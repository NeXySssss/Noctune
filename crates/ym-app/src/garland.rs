//! Holiday lights along the top of the player. Geometry is shared by paint and hit testing.
use crate::theme;
use gpui::{
    Bounds, BoxShadow, Context, Hsla, PathBuilder, Pixels, Window, canvas, div, fill,
    linear_color_stop, linear_gradient, point, prelude::*, px, rgb, size,
};
use std::f32::consts::TAU;

pub(crate) const HEIGHT: f32 = 48.0;
const PIN_Y: f32 = 3.0;
const BURST: f32 = 0.48;
const RELIGHT: f32 = 1.65;
const RESTORED: f32 = RELIGHT + 0.42;

/// Keep the hooks in the gaps between bulbs, even when the window is resized.
#[derive(Clone, Copy)]
struct Wire {
    width: f32,
    bulbs: usize,
    spans: usize,
}

impl Wire {
    fn new(width: f32, bulbs: usize) -> Self {
        Self {
            width,
            bulbs,
            spans: (bulbs + 2) / 5,
        }
    }

    fn pin_x(self, pin: usize) -> f32 {
        let gap = pin * self.bulbs / self.spans;
        self.width * gap as f32 / self.bulbs as f32
    }

    fn sag(self, span: usize) -> f32 {
        let length = self.pin_x(span + 1) - self.pin_x(span);
        let slack = [0.061, 0.072, 0.057, 0.068][span % 4];
        (length * slack).min(16.)
    }

    fn socket(self, index: usize) -> (f32, f32) {
        let x = self.width * (index as f32 + 0.5) / self.bulbs as f32;
        let span = ((index + 1) * self.spans - 1) / self.bulbs;
        let left = self.pin_x(span);
        let t = (x - left) / (self.pin_x(span + 1) - left);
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
        0.90,
        0.55 + intensity * 0.13,
        1.0,
    )
}

#[derive(Default, Clone, Copy)]
struct Bulb {
    age: Option<f32>,
    hover: f32,
}

impl Bulb {
    fn scale(self) -> f32 {
        let growth = self.age.map_or(1.0, |age| {
            let t = ((age - RELIGHT) / (RESTORED - RELIGHT)).clamp(0.0, 1.0);
            1.0 + 2.4 * (t - 1.0).powi(3) + 1.4 * (t - 1.0).powi(2)
        });
        growth * (1.0 + self.hover * 0.22)
    }

    fn pop(&mut self) {
        if self.age.is_none() {
            self.age = Some(0.0);
        }
    }

    fn step(&mut self, dt: f32, hovered: bool) -> bool {
        let target = if hovered { 1.0 } else { 0.0 };
        self.hover = theme::damp(self.hover, target, 18.0, dt);
        if (self.hover - target).abs() < 0.005 {
            self.hover = target;
        }
        self.age = self.age.map(|age| age + dt).filter(|age| *age < RESTORED);
        self.age.is_some() || self.hover != target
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
pub(crate) struct Garland {
    blink: Blink,
    bulbs: Vec<Bulb>,
    hovered: Option<usize>,
    level: f32,
    color: Option<Hsla>,
    power: f32,
    clock: f32,
}

impl Garland {
    /// None means playback stopped. Quiet portions of a playing song still have power.
    pub(crate) fn step(
        &mut self,
        width: f32,
        dt: f32,
        ambient: Option<Hsla>,
        rms: Option<f32>,
        beat_phase: Option<f64>,
    ) -> bool {
        let playing = rms.is_some();
        let fading = theme::advance(
            &mut self.power,
            playing,
            dt,
            if playing { 0.36 } else { 0.52 },
        );
        if let Some(level) = rms {
            self.clock = (self.clock + dt) % 12.;
            self.blink.step(dt, level, beat_phase);
        } else if self.power == 0. {
            self.blink = Blink::default();
        }
        let count = (width / 49.0).round().clamp(6.0, 120.0) as usize;
        self.bulbs.resize(count, Bulb::default());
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
        let mut moving =
            fading || changing || (self.power > 0.0 && (self.level - level).abs() > 0.002);
        for (i, bulb) in self.bulbs.iter_mut().enumerate() {
            moving |= bulb.step(dt, self.hovered == Some(i));
        }
        moving
    }

    pub(crate) fn has_interactive_motion(&self) -> bool {
        (self.power > 0.001 && self.power < 0.999)
            || self.bulbs.iter().enumerate().any(|(i, b)| {
                let target_hover = if self.hovered == Some(i) { 1.0 } else { 0.0 };
                b.age.is_some() || (b.hover - target_hover).abs() > 0.001
            })
    }

    pub(crate) fn render<T: 'static>(
        &self,
        width: f32,
        state: fn(&mut T) -> &mut Self,
        cx: &mut Context<T>,
    ) -> impl IntoElement {
        let wire = Wire::new(width, self.bulbs.len());
        let clock = self.clock;
        let master = theme::smoothstep(self.power);
        let beat = self
            .blink
            .age
            .map_or(0., |age| 1. - theme::smoothstep(age / 0.20));
        let mut strip = div()
            .absolute()
            .top_0()
            .left_0()
            .w(px(width))
            .h(px(HEIGHT))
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
            let power = master * self.blink.power(i);
            let shape = Shape::at(i);
            let wave = 0.5 + 0.5 * (clock * TAU / 3.0 - i as f32 * 0.83).cos();
            let intensity =
                (0.26 + 0.29 * wave + 0.38 * self.level + 0.16 * beat + bulb.hover * 0.22).min(1.0);
            let color = theme::lerp_hsla(
                rgb(0x282932).into(),
                light_color(base.h, i, clock, intensity),
                power,
            );
            strip = strip.child(
                div()
                    .id(("holiday-light", i))
                    .absolute()
                    .left(px(x - 15.0))
                    .top(px(y - 2.0))
                    .w(px(30.))
                    .h(px(28.))
                    .occlude()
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
                        if let Some(bulb) = state(this).bulbs.get_mut(i) {
                            bulb.pop();
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }))
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| {
                                paint_bulb(window, bounds, bulb, shape, color, intensity * power);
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
    power: f32,
) {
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
    let scale = bulb.scale();
    if scale < 0.01 {
        return;
    }
    let (width, height) = shape.dimensions();
    let half = 0.5 * width * scale;
    let glass = rect(15. - half, 6., 2. * half, height * scale);
    let radius = px(half);
    let halo = |blur, spread, alpha| BoxShadow {
        color: theme::with_alpha(color, alpha * power * scale),
        offset: point(px(0.), px(1.)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: false,
    };
    if power > 0.0 {
        window.paint_drop_shadows(
            glass,
            radius.into(),
            &[halo(18., 6., 0.50), halo(7., 1., 0.92)],
        );
    }
    let shine = theme::lerp_hsla(color, white, 0.10 + 0.64 * power);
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
    let reflection = theme::with_alpha(white, (0.25 + 1.5 * power).min(1.0));
    window.paint_quad(dot(
        15. - half * 0.33,
        6. + 4. * scale,
        1.35 * scale,
        reflection,
    ));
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
        lights.step(1000., 0.0, Some(blue), Some(0.0), None);
        let before = lights.color.unwrap();
        assert!(lights.step(1000., 0.016, Some(red), Some(0.22), None));
        let first = lights.color.unwrap();
        assert!(theme::color_dist(before, first) < 0.1);
        assert!(lights.level > 0.0 && lights.level < 0.92);
        for _ in 0..180 {
            lights.step(1000., 1.0 / 60.0, Some(red), Some(0.0), None);
        }
        assert!(theme::color_dist(first, lights.color.unwrap()) > 0.5);
        assert!(lights.level < 0.001);
        assert!(!lights.step(1000., 0.016, Some(red), Some(0.0), None));
    }

    #[test]
    fn lamps_fade_on_pause_and_resume_without_flickering_in_quiet_passages() {
        let mut lights = Garland::default();
        assert!(!lights.step(1000., 0., None, None, None));
        assert_eq!(lights.power, 0.);
        lights.step(1000., 0.4, None, Some(0.), None);
        assert_eq!(lights.power, 1.);
        let phase = lights.clock;
        assert!(lights.step(1000., 0.26, None, None, None));
        assert_eq!(lights.power, 0.5);
        assert!(!lights.step(1000., 0.3, None, None, None));
        assert_eq!(lights.power, 0.);
        assert_eq!(lights.clock, phase);
        assert!(lights.step(1000., 0.18, None, Some(0.2), None));
        assert_eq!(lights.power, 0.5);
    }

    #[test]
    fn simultaneous_pops_recover_independently() {
        let mut lights = Garland::default();
        lights.step(1000., 0.0, None, None, None);
        lights.bulbs[0].pop();
        assert!(lights.step(1000., 0.6, None, None, None));
        lights.bulbs[0].pop();
        lights.bulbs[1].pop();
        lights.step(1000., 1.5, None, None, None);
        assert_eq!(lights.bulbs[0].scale(), 1.0);
        assert!(lights.bulbs[1].scale() < 0.01);
        assert!(!lights.step(1000., 0.7, None, None, None));
        assert_eq!(lights.bulbs[1].scale(), 1.0);
    }
}
