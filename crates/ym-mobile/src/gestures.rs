#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Contact {
    #[default]
    None,
    Tap,
    Left,
    Right,
    Up,
    Down,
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
