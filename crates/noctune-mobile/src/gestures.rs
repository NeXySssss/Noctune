#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Contact {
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
pub(crate) enum Axis {
    #[default]
    Pending,
    Horizontal,
    Vertical,
}

impl Axis {
    pub(crate) fn update(&mut self, dx: f64, dy: f64) {
        if *self == Self::Pending && dx.hypot(dy) > 12.0 {
            if dy.abs() > dx.abs() * 1.5 {
                *self = Self::Vertical;
            } else if dx.abs() > dy.abs() * 1.5 {
                *self = Self::Horizontal;
            }
        }
    }
}

pub(crate) fn pull_offset(open: bool, dy: f64, height: f64) -> f64 {
    let start = if open { 0.0 } else { height };
    (start + dy).clamp(0.0, height)
}

pub(crate) fn pull_destination(open: bool, dy: f64, height: f64) -> bool {
    let threshold = (height * 0.15).clamp(56.0, 112.0);
    if open { dy < threshold } else { dy <= -threshold }
}

pub(crate) fn classify_motion(dx: f64, dy: f64, travel: f64, over: bool) -> Contact {
    if travel <= 12.0 && over {
        Contact::Tap
    } else if dx.abs() >= 48.0 && dx.abs() > dy.abs() * 1.5 {
        if dx < 0.0 { Contact::Left } else { Contact::Right }
    } else if dy.abs() >= 56.0 && dy.abs() > dx.abs() * 1.5 {
        if dy < 0.0 { Contact::Up } else { Contact::Down }
    } else {
        Contact::None
    }
}

#[cfg(test)]
mod contact_tests {
    use super::{classify_motion as motion, Contact::*};
    #[test]
    fn sheet_tracks_finger_and_cancels_short_pulls() {
        use super::{pull_destination, pull_offset};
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
    fn drag_locks_only_after_clear_direction() {
        use super::Axis;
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
    }

    #[test]
    fn drag_is_never_a_tap() {
        assert_eq!(motion(1., 1., 2., true), Tap);
        assert_eq!(motion(0., 0., 40., true), None);
        assert_eq!(motion(1., 0., 1., false), None);
        assert_eq!(motion(60., 55., 82., true), None);
        assert_eq!(motion(-70., 5., 71., false), Left);
        assert_eq!(motion(63., 5., 64., true), Right);
        assert_eq!(motion(3., -65., 66., false), Up);
        assert_eq!(motion(2., 75., 76., true), Down);
    }
}
