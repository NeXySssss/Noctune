use std::time::{Duration, Instant};

const SLIDE_DURATION: Duration = Duration::from_millis(220);

/// The highlight's rectangle in track-local coordinates (not window coordinates).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct SelectionRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl SelectionRect {
    fn interpolate(self, to: Self, t: f32) -> Self {
        let lerp = |a: f32, b: f32| a + (b - a) * t;
        Self {
            x: lerp(self.x, to.x),
            y: lerp(self.y, to.y),
            width: lerp(self.width, to.width),
            height: lerp(self.height, to.height),
        }
    }
}

/// A single contiguous selection highlight. Retarget from its live position so a
/// quick sequence of clicks, including across grid rows, never teleports.
pub(super) struct SelectionSlide {
    key: String,
    from: SelectionRect,
    to: SelectionRect,
    started: Instant,
}

impl SelectionSlide {
    pub fn new(key: &str, target: SelectionRect, now: Instant) -> Self {
        Self {
            key: key.to_owned(),
            from: target,
            to: target,
            started: now,
        }
    }

    fn sample(&self, now: Instant) -> (SelectionRect, bool) {
        let elapsed = now.saturating_duration_since(self.started);
        if self.from == self.to || elapsed >= SLIDE_DURATION {
            return (self.to, false);
        }
        let t = elapsed.as_secs_f32() / SLIDE_DURATION.as_secs_f32();
        let eased = t * t * (3.0 - 2.0 * t);
        (self.from.interpolate(self.to, eased), true)
    }

    pub fn update(
        &mut self,
        key: &str,
        target: SelectionRect,
        now: Instant,
        reduce_motion: bool,
    ) -> (SelectionRect, bool) {
        let (current, moving) = self.sample(now);
        if reduce_motion {
            *self = Self::new(key, target, now);
            return (target, false);
        }
        if self.key != key || self.to != target {
            // Keep an idle highlight attached to its selected button during
            // scroll/resize; a new selection always starts at the old highlight.
            if self.key == key && !moving {
                *self = Self::new(key, target, now);
                return (target, false);
            }
            self.key = key.to_owned();
            self.from = current;
            self.to = target;
            self.started = now;
            return (current, current != target);
        }
        (current, moving)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn rect(x: f32, y: f32, width: f32, height: f32) -> SelectionRect {
        SelectionRect { x, y, width, height }
    }

    #[test]
    fn first_frame_is_already_selected_and_idle() {
        let now = Instant::now();
        let mono = rect(3.0, 3.0, 100.0, 30.0);
        let mut state = SelectionSlide::new("monolith", mono, now);
        assert_eq!(state.update("monolith", mono, now, false), (mono, false));
    }

    #[test]
    fn highlight_slides_to_new_preset_and_stops() {
        let now = Instant::now();
        let mono = rect(3.0, 3.0, 100.0, 30.0);
        let midnight = rect(315.0, 3.0, 90.0, 30.0);
        let mut state = SelectionSlide::new("monolith", mono, now);
        assert_eq!(state.update("midnight", midnight, now, false), (mono, true));
        let (half, moving) = state.update(
            "midnight", midnight, now + Duration::from_millis(110), false,
        );
        assert!(moving);
        assert!((half.x - 159.0).abs() < 0.001);
        assert!((half.width - 95.0).abs() < 0.001);
        assert_eq!(
            state.update("midnight", midnight, now + Duration::from_millis(220), false),
            (midnight, false),
        );
    }

    #[test]
    fn rapid_retargeting_does_not_jump_when_crossing_grid_rows() {
        let now = Instant::now();
        let mono = rect(3.0, 3.0, 100.0, 30.0);
        let midnight = rect(315.0, 3.0, 90.0, 30.0);
        let forest = rect(3.0, 36.0, 110.0, 30.0);
        let mut state = SelectionSlide::new("monolith", mono, now);
        state.update("midnight", midnight, now, false);
        let t = now + Duration::from_millis(90);
        let before = state.update("midnight", midnight, t, false).0;
        assert_eq!(state.update("forest", forest, t, false), (before, true));
        assert_eq!(
            state.update("forest", forest, t + Duration::from_millis(220), false),
            (forest, false),
        );
    }

    #[test]
    fn reduced_motion_and_resizing_do_not_animate_existing_selection() {
        let now = Instant::now();
        let first = rect(3.0, 3.0, 100.0, 30.0);
        let resized = rect(3.0, 3.0, 95.0, 30.0);
        let next = rect(110.0, 3.0, 90.0, 30.0);
        let mut state = SelectionSlide::new("first", first, now);
        assert_eq!(state.update("first", resized, now, false), (resized, false));
        assert_eq!(state.update("next", next, now, true), (next, false));
    }
}
