use std::time::{Duration, Instant};

const LAUNCH_DURATION: Duration = Duration::from_millis(720);
const MAX_FRAME_STEP: Duration = Duration::from_millis(50);

/// The startup fade advances only across visible frames. Initializing GPU glass
/// can take longer than the entire fade, so construction time is not its clock.
#[derive(Default)]
pub(super) struct LaunchMotion {
    elapsed: Duration,
    last_visible_frame: Option<Instant>,
}

impl LaunchMotion {
    pub(super) fn pause(&mut self) {
        self.last_visible_frame = None;
    }

    pub(super) fn sample(&mut self, now: Instant, visible: bool, reduce_motion: bool) -> f32 {
        if reduce_motion {
            self.elapsed = LAUNCH_DURATION;
            self.pause();
        } else if self.elapsed < LAUNCH_DURATION {
            if visible {
                if let Some(last) = self.last_visible_frame.replace(now) {
                    let step = now.saturating_duration_since(last).min(MAX_FRAME_STEP);
                    self.elapsed = (self.elapsed + step).min(LAUNCH_DURATION);
                }
            } else {
                self.pause();
            }
        }
        self.elapsed.as_secs_f32() / LAUNCH_DURATION.as_secs_f32()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delayed_first_visible_frame_starts_at_zero() {
        let t = Instant::now();
        let mut motion = LaunchMotion::default();
        assert_eq!(motion.sample(t + Duration::from_secs(2), true, false), 0.0);
    }

    #[test]
    fn long_render_stall_does_not_skip_the_fade() {
        let t = Instant::now();
        let mut motion = LaunchMotion::default();
        assert_eq!(motion.sample(t, true, false), 0.0);
        let p = motion.sample(t + Duration::from_millis(650), true, false);
        assert!(p > 0.0 && p < 0.1, "unexpected jump to {p}");
    }

    #[test]
    fn regular_frames_finish_the_animation() {
        let t = Instant::now();
        let mut motion = LaunchMotion::default();
        let mut previous = motion.sample(t, true, false);
        for frame in 1..=50 {
            let progress = motion.sample(t + Duration::from_millis(frame * 16), true, false);
            assert!(progress >= previous && progress <= 1.0);
            previous = progress;
        }
        assert_eq!(previous, 1.0);
    }

    #[test]
    fn hidden_time_does_not_advance_the_animation() {
        let t = Instant::now();
        let mut motion = LaunchMotion::default();
        motion.sample(t, true, false);
        let p = motion.sample(t + Duration::from_millis(16), true, false);
        assert_eq!(motion.sample(t + Duration::from_secs(1), false, false), p);
        assert_eq!(motion.sample(t + Duration::from_secs(4), true, false), p);
    }

    #[test]
    fn reduced_motion_skips_splash() {
        let t = Instant::now();
        let mut motion = LaunchMotion::default();
        assert_eq!(motion.sample(t, true, true), 1.0);
        assert_eq!(motion.sample(t + Duration::from_millis(16), true, false), 1.0);
    }
}
