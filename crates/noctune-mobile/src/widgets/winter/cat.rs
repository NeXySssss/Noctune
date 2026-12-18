//! The desktop repair animation adapted to the mobile strip and its broken-bulb bit mask.

use super::{bulb_count, sag, srgb, Winter};
use makepad_widgets::{Cx2d, Rect};
use noctune_cache::settings::CatCoat;
use std::f32::consts::TAU;

#[derive(Clone, Copy)]
struct Strip {
    width: f32,
    bulbs: usize,
}

impl Strip {
    fn new(width: f32) -> Self {
        Self {
            width: width.max(1.0),
            bulbs: bulb_count(width as f64),
        }
    }

    fn socket(self, index: usize) -> f32 {
        (index as f32 + 0.5) * self.width / self.bulbs as f32
    }
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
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
pub(super) struct RepairCat {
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
            Random => [Ginger, Grey, White, Black]
                [(chrono::Utc::now().timestamp_subsec_nanos() as usize >> 10) % 4],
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

    fn fish_x(&self, wire: Strip) -> f32 {
        // Two bulb spacings from the edge puts the fish between two sockets.
        let inset = wire.width * 2. / wire.bulbs as f32;
        if self.fish_left {
            inset
        } else {
            wire.width - inset
        }
    }

    fn bite(&self) -> f32 {
        if self.phase != CatPhase::Eating {
            return 0.;
        }
        let t = self.elapsed / MEAL;
        let nod = 0.5 - 0.5 * (TAU * 3. * t).cos();
        smoothstep(t * 6.) * smoothstep((1. - t) * 6.) * (0.50 + 0.50 * nod)
    }

    pub(super) fn visible(&self) -> bool {
        self.phase != CatPhase::Hidden
    }

    fn transition(&mut self, phase: CatPhase) {
        self.phase = phase;
        self.elapsed = 0.;
    }

    fn scare(&mut self) {
        if self.visible() && !self.scared {
            self.scared = true;
            self.target = None;
            self.speed = 0.;
            self.transition(CatPhase::Startled);
        }
    }

    fn next_job(&mut self, wire: Strip, broken: u32) {
        self.target = (0..wire.bulbs)
            .filter(|i| broken & (1 << i) != 0)
            .min_by(|a, b| {
                let distance = |i| (wire.socket(i) - self.x).abs();
                distance(*a).total_cmp(&distance(*b))
            });
        if let Some(i) = self.target {
            let socket = wire.socket(i);
            // Keep the cat inside the strip even at the outermost sockets.
            self.work_side = if socket < 2. * REACH {
                -1.
            } else if socket > wire.width - 2. * REACH {
                1.
            } else if socket < self.x {
                -1.
            } else {
                1.
            };
            self.facing = self.work_side;
            self.transition(CatPhase::Walking);
        } else {
            self.transition(CatPhase::Leaving);
        }
    }

    fn walk(&mut self, dx: f32, speed: f32, dt: f32) {
        self.speed += (speed - self.speed) * (1.0 - (-14.0 * dt).exp());
        let travel = (dt * self.speed).min(dx.abs());
        self.x += travel * dx.signum();
        self.stride = (self.stride + travel * TAU / 45.) % TAU;
        if dx.abs() > 0.1 {
            self.facing = dx.signum();
        }
    }

    fn step(&mut self, width: f32, dt: f32, wire: Strip, broken: &mut u32, enabled: bool) -> bool {
        if width <= 0.0 {
            return false;
        }
        if enabled && !self.enabled {
            self.scared = false;
        }
        self.enabled = enabled;
        self.elapsed += dt;
        if !enabled
            && matches!(
                self.phase,
                CatPhase::Walking | CatPhase::Repairing | CatPhase::FetchingFish | CatPhase::Eating
            )
        {
            self.transition(CatPhase::Leaving);
        }
        match self.phase {
            CatPhase::Hidden => {
                if enabled
                    && !self.scared
                    && let Some(i) = (0..wire.bulbs).find(|i| *broken & (1 << i) != 0)
                {
                    self.enter(width, wire.socket(i) < width * 0.5);
                    self.next_job(wire, *broken);
                }
            }
            CatPhase::FetchingFish | CatPhase::Eating => {
                let direction = if self.fish_left { 1. } else { -1. };
                let stop = self.fish_x(wire) - 16. * direction;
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
                    self.next_job(wire, *broken);
                }
            }
            CatPhase::Walking | CatPhase::Repairing => {
                let Some(i) = self
                    .target
                    .filter(|&i| i < wire.bulbs && *broken & (1 << i) != 0)
                else {
                    self.next_job(wire, *broken);
                    return true;
                };
                let socket = wire.socket(i);
                let side = if socket < 2. * REACH {
                    -1.
                } else if socket > width - 2. * REACH {
                    1.
                } else {
                    self.work_side
                };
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
                    *broken &= !(1 << i);
                    self.next_job(wire, *broken);
                }
            }
            CatPhase::Startled => {
                if self.elapsed >= 0.32 {
                    self.transition(CatPhase::Leaving);
                }
            }
            CatPhase::Leaving => {
                let dest = if self.x < width * 0.5 {
                    -34.
                } else {
                    width + 34.
                };
                self.walk(dest - self.x, if self.scared { 440. } else { 210. }, dt);
                if (dest - self.x).abs() < 0.1 {
                    self.fish_left = dest < 0.;
                    self.transition(CatPhase::Hidden);
                    self.target = None;
                }
            }
        }
        self.visible()
    }
}

impl RepairCat {
    pub(super) fn configure(&mut self, enabled: bool, mode: CatCoat) {
        if !enabled {
            *self = Self::default();
        } else if self.coat_mode != mode {
            self.coat_mode = mode;
            self.choose_coat();
        }
        self.enabled = enabled;
    }

    pub(super) fn active(&self, broken: u32) -> bool {
        self.visible() || self.enabled && !self.scared && broken != 0
    }

    pub(super) fn advance(&mut self, width: f32, dt: f32, broken: &mut u32) {
        if width <= 0.0 {
            return;
        }
        let wire = Strip::new(width);
        *broken &= (1 << wire.bulbs) - 1;
        self.step(width, dt, wire, broken, self.enabled);
    }

    pub(super) fn tap(&mut self, width: f32, x: f32, y: f32) -> bool {
        if width <= 0.0 {
            return false;
        }
        if self.visible() && (x - self.x).abs() < 26.0 && y > 5.0 {
            self.scare();
            return true;
        }
        if self.can_lure() && (self.fish_x(Strip::new(width)) - x).abs() < 22.0 {
            self.lure(width);
            return true;
        }
        false
    }
}

impl Winter {
    fn draw_pet_shape(
        &mut self,
        cx: &mut Cx2d,
        mut rect: Rect,
        bounds: [f32; 4],
        color: u32,
        mode: f32,
    ) {
        let [x, y, w, h] = bounds;
        rect.pos.x += (x - w * 0.5) as f64;
        rect.pos.y += (y - h * 0.5) as f64;
        rect.size.x = w as f64;
        rect.size.y = h as f64;
        self.draw_bg.mode = mode;
        self.draw_bg.tint = srgb(color);
        self.draw_bg.draw_abs(cx, rect);
    }

    pub(super) fn draw_cat(&mut self, cx: &mut Cx2d, mut rect: Rect) {
        if rect.size.x <= 0.0 || rect.size.y <= 0.0 {
            return;
        }
        // Keep the paws on the bottom edge of the compact strip and the
        // repair target at the true height of the bulb.
        let lift = (44.0 - rect.size.y).max(0.0);
        rect.pos.y -= lift;
        let cat = self.cat;
        let wire = Strip::new(rect.size.x as f32);
        if cat.can_lure() || matches!(cat.phase, CatPhase::FetchingFish | CatPhase::Eating) {
            let k = if cat.phase == CatPhase::Eating {
                (1.0 - cat.elapsed / MEAL).max(0.).sqrt()
            } else {
                1.0
            };
            let x = cat.fish_x(wire);
            let d = if cat.fish_left { 1.0 } else { -1.0 };
            let y = 31.0 + (self.clock as f32 * 4.0).sin();
            self.draw_pet_shape(cx, rect, [x + 9. * k * d, y, 9. * k, 12. * k], 0x41b8e3, 7.);
            self.draw_pet_shape(cx, rect, [x, y, 19. * k, 10. * k], 0x64e2f5, 6.);
            self.draw_pet_shape(
                cx,
                rect,
                [x - 5. * k * d, y - 0.8, 2.4 * k, 2.4 * k],
                0x182444,
                6.,
            );
            self.draw_pet_shape(cx, rect, [x, y - 2., 4. * k, 1.5 * k], 0xe8feff, 6.);
        }
        if !cat.visible() {
            return;
        }
        let socket_y = cat
            .target
            .map(|i| sag((i as f64 + 0.5) / wire.bulbs as f64) as f32 + 9.)
            .unwrap_or(12.) + lift as f32;
        let bass_hit = self.rhythm.energy[0] * self.intensity;
        let mut oval = |x: f32, y: f32, w: f32, h: f32, color| {
            self.draw_pet_shape(cx, rect, [cat.x + cat.facing * x, y - 1., w, h], color, 6.);
        };
        let run = (cat.speed / 150.).clamp(0., 1.);
        let fixing = cat.phase == CatPhase::Repairing;
        let startled = cat.phase == CatPhase::Startled;
        let t = cat.elapsed;
        let leap = if startled {
            (t / 0.32 * TAU * 0.5).sin().max(0.)
        } else {
            0.
        };
        let lift = if fixing {
            smoothstep(t / 0.28) * smoothstep((FIX_TIME - t) / 0.19)
        } else {
            0.
        };
        let taps = ((t - 0.32) * TAU / 0.32).cos() * 0.5 + 0.5;
        let reach = lift * (0.65 + 0.35 * taps);
        let stride = cat.stride;
        let bounce = run * (stride * 2.).cos() * 1.15;
        let y = 33. + bounce - 9. * leap - lift * 1.7;
        let bite = cat.bite();
        let head_y = y - 6. - lift * 2.5
            + run * (stride * 2. - 0.55).sin() * 0.6
            + bite * 6.
            + bass_hit * 1.8;
        let [fur, cream, stripe, tail_color, paw, eye] = match cat.coat {
            CatCoat::Grey => [0x9caec9, 0xe9f3ff, 0x586783, 0x7f91ae, 0xb9c9df, 0x202137],
            CatCoat::White => [0xfaf5eb, 0xffffff, 0xcabfd4, 0xe1dced, 0xe7dfea, 0x354c6a],
            CatCoat::Black => [0x48475a, 0xeee6da, 0x252431, 0x56556a, 0xaaa7bb, 0xffd752],
            CatCoat::Ginger | CatCoat::Random => {
                [0xf49a48, 0xffe6ba, 0xbc592b, 0xdf7935, 0xe7aa71, 0x392234]
            }
        };
        let swing = 3.8 * (stride - 0.8).sin() * run + 2. * lift * taps + 3. * bite;
        let tip = (-22. + swing, y - 13. + 2. * run * stride.cos() + 4. * leap);

        for i in 0..10 {
            let u = i as f32 / 9.;
            oval(
                -10. + (tip.0 + 10.) * (2. * u - u * u),
                y + 1. + (tip.1 - y - 1.) * u * u,
                5.4,
                5.4,
                tail_color,
            );
        }
        oval(tip.0, tip.1, 5.5, 5.5, cream);
        for (offset, phase, far) in [
            (-8., 0., true),
            (7., 0.5, true),
            (-8., 0.5, false),
            (7., 0., false),
        ] {
            if !far && offset > 0. && lift > 0. {
                continue;
            }
            let angle = stride + phase * TAU;
            let x = offset + angle.cos() * run * 4.8 + leap * offset * 0.4;
            let foot = 42. - (-angle.sin()).max(0.) * 4. * run - leap * 11.;
            oval(
                x,
                (foot + y) * 0.5,
                4.5,
                (foot - y).max(3.) + 2.,
                if far { stripe } else { fur },
            );
            oval(x + 0.6, foot, 5.8, 4., if far { paw } else { cream });
        }
        oval(-1., y, 27. + run * 1.5, 14. + leap * 2., fur);
        for x in [-8., -3.] {
            oval(x, y - 4.8, 2.4, 4.6, stripe);
        }
        oval(3., y + 3.6, 13., 6., cream);
        oval(8., y - 0.5, 13., 4.3, 0xd62947);
        oval(11., y + 2., 3., 3., 0xffdb53);

        for side in [-1., 1.] {
            let x = 11. + side * 6.;
            for i in 0..5 {
                let u = i as f32 / 4.;
                oval(
                    x + side * (2. + 3. * leap) * u,
                    head_y - 3. - u * (7. - leap * 3.),
                    8. - 6. * u,
                    3.,
                    fur,
                );
            }
            oval(x + side, head_y - 6. + leap * 2., 2.6, 4., 0xf47868);
        }
        oval(11., head_y, 20., 15., fur);
        oval(11., head_y - 5.6, 2.3, 4., stripe);
        oval(13., head_y + 3.5, 11., 6., cream);
        let blink = if fixing {
            smoothstep((taps - 0.78) / 0.22) * lift
        } else {
            bite
        };
        for x in [9., 17.] {
            let eye_y = head_y - 0.6 - lift * 1.3;
            oval(x, eye_y, 2.6 + leap, 3.6 + leap * 1.8 - blink * 2.7, eye);
            if blink < 0.5 {
                oval(x + 0.35, eye_y - 0.8, 0.95, 0.95, 0xffffff);
            }
        }
        oval(13., head_y + 2., 2.7, 1.8, 0x392234);

        if lift > 0. {
            let paw_x = 8. + (REACH - 8.) * reach;
            let paw_y = 42. + (socket_y - 42.) * reach;
            for i in 0..8 {
                let u = i as f32 / 7.;
                oval(
                    7. + (paw_x - 7.) * u,
                    y + 2. + (paw_y - y - 2.) * u,
                    4.8,
                    4.8,
                    tail_color,
                );
            }
            oval(paw_x, paw_y, 6., 5.6, cream);
            if reach > 0.91 {
                let r = 3.5 * (reach - 0.91) / 0.09;
                oval(REACH, socket_y - 4., 1.8, 2. * r, 0xffdd65);
                oval(REACH, socket_y - 4., 2. * r, 1.8, 0xfff1ab);
            }
        }
        if startled {
            oval(25., head_y - 6., 2.6, 7., 0xffdc5b);
            oval(25., head_y, 2.6, 2.6, 0xffdc5b);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_sides_repair_multiple_bulbs_even_when_paused() {
        for first in [0, 10] {
            let mut cat = RepairCat::default();
            cat.configure(true, CatCoat::Grey);
            let mut broken = 1 << first;
            cat.advance(360., 0.016, &mut broken);
            assert_eq!(cat.x < 0., first == 0);
            broken |= 1 << 5;
            for _ in 0..420 {
                cat.advance(360., 0.016, &mut broken);
            }
            assert_eq!(broken, 0);
            assert!(!cat.active(broken));
        }
    }

    #[test]
    fn scare_then_feed_and_resume() {
        let mut cat = RepairCat::default();
        cat.configure(true, CatCoat::Black);
        let mut broken = 1 << 4;
        for _ in 0..48 {
            cat.advance(360., 0.016, &mut broken);
        }
        assert!(cat.tap(360., cat.x, 24.));
        for _ in 0..200 {
            cat.advance(360., 0.016, &mut broken);
        }
        assert!(cat.can_lure());
        assert_ne!(broken, 0);
        assert!(cat.tap(360., cat.fish_x(Strip::new(360.)), 30.));
        for _ in 0..360 {
            cat.advance(360., 0.016, &mut broken);
        }
        assert_eq!(broken, 0);
        assert!(!cat.visible());
    }

    #[test]
    fn zero_width_strip_guards_against_division_or_panics() {
        let mut cat = RepairCat::default();
        cat.configure(true, CatCoat::Ginger);
        let mut broken = 0b101;
        cat.advance(0.0, 0.016, &mut broken);
        assert!(!cat.tap(0.0, 10.0, 20.0));
        assert!(!cat.visible());
    }

    #[test]
    fn mid_repair_zero_width_and_narrow_resize_recovers_cleanly() {
        let mut cat = RepairCat::default();
        cat.configure(true, CatCoat::White);
        let mut broken = 1 << 10;
        for _ in 0..20 {
            cat.advance(412.0, 0.016, &mut broken);
        }
        assert!(cat.visible());

        // Collapse to zero width mid-walk: must guard cleanly and keep finite state.
        cat.advance(0.0, 0.016, &mut broken);
        assert!(!cat.tap(0.0, 10.0, 20.0));
        assert!(cat.x.is_finite() && cat.speed.is_finite());

        // Narrow resize prunes out-of-range bulb bits and lets cat leave cleanly.
        for _ in 0..240 {
            cat.advance(180.0, 0.016, &mut broken);
        }
        assert_eq!(broken, 0);
        assert!(!cat.visible());
    }
}
