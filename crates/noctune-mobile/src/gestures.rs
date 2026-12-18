pub const FLICK_VELOCITY_PX_S: f64 = 420.0;
pub const VELOCITY_WINDOW_SECS: f64 = 0.080;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Contact {
    #[default]
    None,
    Tap,
    LongPress,
    Left,
    Right,
    Up,
    Down,
    DragX(i32),
    DropX(i32),
    Pull(i32),
    Release(i32),
}

/// Decide once, before the sheet starts moving. A horizontal skip must never become a pull.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Axis {
    #[default]
    Pending,
    Horizontal,
    Vertical,
}

impl Axis {
    pub fn update(&mut self, dx: f64, dy: f64) {
        if *self != Self::Pending {
            return;
        }
        let dist = dx.hypot(dy);
        if dist > 10.0 {
            let ax = dx.abs();
            let ay = dy.abs();
            if ay > ax * 1.25 {
                *self = Self::Vertical;
            } else if ax > ay * 1.25 {
                *self = Self::Horizontal;
            } else if dist > 24.0 {
                // Force-resolve ambiguous diagonal drags so 45-degree gestures never deadlock.
                *self = if ay >= ax {
                    Self::Vertical
                } else {
                    Self::Horizontal
                };
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct VelocitySample {
    x: f64,
    y: f64,
    time: f64,
}

/// Fixed-size ring buffer of the last 6 touch samples for release flick detection.
#[derive(Clone, Debug, Default)]
pub struct VelocityTracker {
    samples: [VelocitySample; 6],
    head: usize,
    len: usize,
}

impl VelocityTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.head = 0;
        self.len = 0;
    }

    /// Record a touch position in logical pixels and timestamp in seconds.
    /// Ignores zero-dt or out-of-order duplicate timestamps.
    pub fn push(&mut self, x: f64, y: f64, time: f64) {
        if !time.is_finite() || !x.is_finite() || !y.is_finite() {
            return;
        }
        if self.len > 0 {
            let newest_idx = (self.head + self.len - 1) % self.samples.len();
            if time <= self.samples[newest_idx].time {
                return;
            }
        }
        let slot = (self.head + self.len) % self.samples.len();
        self.samples[slot] = VelocitySample { x, y, time };
        if self.len < self.samples.len() {
            self.len += 1;
        } else {
            self.head = (self.head + 1) % self.samples.len();
        }
    }

    /// Compute `(vx, vy)` in logical pixels per second across the last 80ms window.
    pub fn velocity(&self) -> (f64, f64) {
        if self.len < 2 {
            return (0.0, 0.0);
        }
        let newest_idx = (self.head + self.len - 1) % self.samples.len();
        let newest = self.samples[newest_idx];
        let mut oldest_in_window: Option<VelocitySample> = None;

        for offset in 0..self.len - 1 {
            let idx = (self.head + offset) % self.samples.len();
            let sample = self.samples[idx];
            let dt = newest.time - sample.time;
            if dt <= VELOCITY_WINDOW_SECS + 1e-9 && dt > 1e-5 {
                oldest_in_window = Some(sample);
                break;
            }
        }

        let Some(oldest) = oldest_in_window else {
            return (0.0, 0.0);
        };
        let dt = newest.time - oldest.time;
        ((newest.x - oldest.x) / dt, (newest.y - oldest.y) / dt)
    }

    pub fn vx(&self) -> f64 {
        self.velocity().0
    }

    pub fn vy(&self) -> f64 {
        self.velocity().1
    }
}

pub fn pull_offset(open: bool, dy: f64, height: f64) -> f64 {
    let max_h = height.max(0.0);
    let start = if open { 0.0 } else { max_h };
    (start + dy).clamp(0.0, max_h)
}

pub fn pull_destination(open: bool, dy: f64, height: f64) -> bool {
    pull_destination_with_velocity(open, dy, 0.0, height)
}

pub fn pull_destination_with_velocity(open: bool, dy: f64, vy: f64, height: f64) -> bool {
    const MIN_FLICK_TRAVEL: f64 = 16.0;
    let threshold = (height * 0.15).clamp(56.0, 112.0);
    if open {
        let flick_close = dy >= MIN_FLICK_TRAVEL && vy >= FLICK_VELOCITY_PX_S;
        dy < threshold && !flick_close
    } else {
        let flick_open = dy <= -MIN_FLICK_TRAVEL && vy <= -FLICK_VELOCITY_PX_S;
        dy <= -threshold || flick_open
    }
}

pub fn carousel_commit(dx: f64, vx: f64, width: f64) -> bool {
    const MIN_FLICK_TRAVEL: f64 = 18.0;
    let threshold = (width * 0.15).clamp(48.0, 96.0);
    if dx.abs() >= threshold {
        return true;
    }
    dx.abs() >= MIN_FLICK_TRAVEL
        && vx.abs() >= FLICK_VELOCITY_PX_S
        && dx.signum() == vx.signum()
}

pub fn classify_motion(dx: f64, dy: f64, travel: f64, over: bool) -> Contact {
    if travel <= 12.0 && over {
        Contact::Tap
    } else if dx.abs() >= 48.0 && dx.abs() > dy.abs() * 1.5 {
        if dx < 0.0 {
            Contact::Left
        } else {
            Contact::Right
        }
    } else if dy.abs() >= 56.0 && dy.abs() > dx.abs() * 1.5 {
        if dy < 0.0 {
            Contact::Up
        } else {
            Contact::Down
        }
    } else {
        Contact::None
    }
}

#[cfg(test)]
mod contact_tests {
    use super::{
        Axis, Contact::*, VelocityTracker, carousel_commit, classify_motion as motion,
        pull_destination, pull_destination_with_velocity, pull_offset,
    };

    #[test]
    fn sheet_tracks_finger_and_cancels_short_pulls() {
        assert_eq!(pull_offset(false, -180., 640.), 460.);
        assert_eq!(pull_offset(true, 180., 640.), 180.);
        assert_eq!(pull_offset(false, 80., 640.), 640.);
        assert_eq!(pull_offset(true, -80., 640.), 0.);
        assert!(!pull_destination(false, -45., 640.));
        assert!(pull_destination(false, -160., 640.));
        assert!(pull_destination(true, 40., 640.));
        assert!(!pull_destination(true, 160., 640.));
    }

    #[test]
    fn flick_velocity_commits_short_pulls_and_carousel_swipes() {
        // Fast upward flick from closed with >= 16px travel opens player.
        assert!(pull_destination_with_velocity(false, -24.0, -520.0, 640.0));
        // Too little travel (< 16px) does not trigger even with high velocity.
        assert!(!pull_destination_with_velocity(false, -8.0, -900.0, 640.0));
        // Fast downward flick from open closes player.
        assert!(!pull_destination_with_velocity(true, 22.0, 480.0, 640.0));
        // Slow drag below distance threshold stays open.
        assert!(pull_destination_with_velocity(true, 22.0, 120.0, 640.0));

        // Carousel: slow short drag bounces back, fast flick >= 420 px/s commits.
        assert!(!carousel_commit(-28.0, -100.0, 360.0));
        assert!(carousel_commit(-28.0, -450.0, 360.0));
        assert!(carousel_commit(64.0, 0.0, 360.0));
        // Opposing flick cancels commit.
        assert!(!carousel_commit(-28.0, 500.0, 360.0));
        // Tiny jitter < 18px never commits.
        assert!(!carousel_commit(12.0, 800.0, 360.0));
    }

    #[test]
    fn drag_locks_only_after_clear_direction_and_resolves_diagonals() {
        let mut axis = Axis::default();
        axis.update(0., 8.);
        axis.update(16., 16.);
        assert_eq!(axis, Axis::Pending);
        axis.update(30., 5.);
        axis.update(30., 90.);
        assert_eq!(axis, Axis::Horizontal);

        let mut axis = Axis::default();
        axis.update(0., -40.);
        axis.update(100., -25.);
        assert_eq!(axis, Axis::Vertical);

        // 45-degree diagonal past 24px resolves cleanly instead of staying Pending forever.
        let mut diag_eq = Axis::default();
        diag_eq.update(20.0, 20.0);
        assert_eq!(diag_eq, Axis::Vertical);

        let mut diag_horiz = Axis::default();
        diag_horiz.update(21.0, 19.0);
        assert_eq!(diag_horiz, Axis::Horizontal);
    }

    #[test]
    fn velocity_tracker_handles_ring_buffer_window_and_zero_dt() {
        let mut vt = VelocityTracker::new();
        assert_eq!(vt.velocity(), (0.0, 0.0));

        vt.push(0.0, 0.0, 1.000);
        // Zero-dt duplicate must be ignored.
        vt.push(999.0, 999.0, 1.000);
        assert_eq!(vt.velocity(), (0.0, 0.0));

        // Push 8 samples so the 6-sample ring buffer wraps around.
        for i in 1..=8 {
            let t = 1.000 + f64::from(i) * 0.016;
            vt.push(f64::from(i) * 10.0, -f64::from(i) * 5.0, t);
        }
        // 10px per 16ms = 625 px/s, -5px per 16ms = -312.5 px/s.
        assert!((vt.vx() - 625.0).abs() < 1e-6);
        assert!((vt.vy() + 312.5).abs() < 1e-6);

        // A stale sample >80ms before the latest sample yields zero velocity.
        vt.push(80.0, -40.0, 1.500);
        assert_eq!(vt.velocity(), (0.0, 0.0));

        vt.reset();
        assert_eq!(vt.velocity(), (0.0, 0.0));
    }

    #[test]
    fn drag_is_never_a_tap_and_all_contact_variants_are_covered() {
        assert_eq!(motion(1., 1., 2., true), Tap);
        assert_eq!(motion(0., 0., 40., true), None);
        assert_eq!(motion(1., 0., 1., false), None);
        assert_eq!(motion(60., 55., 82., true), None);
        assert_eq!(motion(-70., 5., 71., false), Left);
        assert_eq!(motion(63., 5., 64., true), Right);
        assert_eq!(motion(3., -65., 66., false), Up);
        assert_eq!(motion(2., 75., 76., true), Down);

        let all = [
            None,
            Tap,
            LongPress,
            Left,
            Right,
            Up,
            Down,
            DragX(-24),
            DropX(64),
            Pull(-120),
            Release(96),
        ];
        let mut seen = 0usize;
        for c in all {
            match c {
                None => seen += 1,
                Tap => seen += 1,
                LongPress => seen += 1,
                Left => seen += 1,
                Right => seen += 1,
                Up => seen += 1,
                Down => seen += 1,
                DragX(dx) => {
                    assert_eq!(dx, -24);
                    seen += 1;
                }
                DropX(dx) => {
                    assert_eq!(dx, 64);
                    seen += 1;
                }
                Pull(dy) => {
                    assert_eq!(dy, -120);
                    seen += 1;
                }
                Release(dy) => {
                    assert_eq!(dy, 96);
                    seen += 1;
                }
            }
        }
        assert_eq!(seen, 11);
    }

    #[test]
    fn diagonal_non_monotonic_extreme_flick_and_zero_viewport_boundaries() {
        for (dx, dy) in [(20.0, 20.0), (-20.0, 20.0), (20.0, -20.0), (-20.0, -20.0)] {
            let mut axis = Axis::Pending;
            axis.update(dx, dy);
            assert_eq!(axis, Axis::Vertical);
        }

        let mut vt = VelocityTracker::new();
        vt.push(10.0, 20.0, 5.0);
        vt.push(500.0, 500.0, 5.0); // t == prev_t
        vt.push(900.0, 900.0, 4.9); // backward timestamp
        vt.push(900.0, 900.0, 5.000005); // sub-10us jitter
        assert_eq!(vt.velocity(), (0.0, 0.0));

        vt.reset();
        vt.push(0.0, 0.0, 1.000);
        vt.push(1000.0, -2000.0, 1.016);
        let (vx, vy) = vt.velocity();
        assert!(vx.is_finite() && vy.is_finite());
        assert!((vx - 62_500.0).abs() < 1e-3);
        assert!((vy + 125_000.0).abs() < 1e-3);

        assert_eq!(pull_offset(false, -100.0, 0.0), 0.0);
        assert_eq!(pull_offset(true, 100.0, 0.0), 0.0);
        assert_eq!(pull_offset(false, -10.0, -50.0), 0.0);
        assert_eq!(pull_offset(true, 10.0, -50.0), 0.0);

        vt.reset();
        vt.push(0.0, 0.0, f64::NAN);
        vt.push(f64::NAN, 0.0, 1.0);
        vt.push(0.0, f64::INFINITY, 2.0);
        assert_eq!(vt.velocity(), (0.0, 0.0));
        vt.push(0.0, 0.0, 1.0);
        vt.push(20.0, 0.0, 1.020);
        assert!((vt.vx() - 1000.0).abs() < 1e-6);

        assert!(!pull_destination_with_velocity(false, -55.0, 0.0, 0.0));
        assert!(pull_destination_with_velocity(false, -56.0, 0.0, 0.0));
        assert!(!carousel_commit(47.0, 0.0, 0.0));
        assert!(carousel_commit(48.0, 0.0, 0.0));
        assert!(carousel_commit(-20.0, -10_000.0, 0.0));
        assert!(!carousel_commit(-17.9, -10_000.0, 0.0));
    }
}
