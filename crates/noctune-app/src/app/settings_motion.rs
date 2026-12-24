/// Reversible linear progress, with the same timing as the news reveal.
pub(super) struct SettingsMotion<T> {
    pub main: f32,
    pub overlay: f32,
    pub visible_overlay: Option<T>,
}

impl<T> Default for SettingsMotion<T> {
    fn default() -> Self {
        Self {
            main: 0.0,
            overlay: 0.0,
            visible_overlay: None,
        }
    }
}

fn advance(progress: &mut f32, opening: bool, dt: f32) -> bool {
    if opening {
        *progress = (*progress + dt / 0.36).min(1.0);
        *progress < 1.0
    } else {
        *progress = (*progress - dt / 0.24).max(0.0);
        *progress > 0.0
    }
}

impl<T: Copy + Eq> SettingsMotion<T> {
    pub fn step(&mut self, open: bool, requested: Option<T>, dt: f32) -> bool {
        let moving_main = advance(&mut self.main, open, dt);
        let target = if open { requested } else { None };
        if self.visible_overlay.is_none() {
            self.visible_overlay = target;
        }
        let opening = target.is_some() && self.visible_overlay == target;
        let moving_overlay = advance(&mut self.overlay, opening, dt);
        if !opening && self.overlay == 0.0 {
            self.visible_overlay = target;
            return moving_main || target.is_some();
        }
        moving_main || moving_overlay
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_and_closing_stop_at_endpoints() {
        let mut m = SettingsMotion::<u8>::default();
        assert!(m.step(true, None, 0.0));
        assert!(m.step(true, None, 0.18));
        assert!((m.main - 0.5).abs() < 0.001);
        assert!(!m.step(true, None, 0.18));
        assert_eq!(m.main, 1.0);
        assert!(m.step(false, None, 0.12));
        assert!((m.main - 0.5).abs() < 0.001);
        assert!(!m.step(false, None, 0.12));
        assert_eq!(m.main, 0.0);
    }

    #[test]
    fn rapid_reversal_preserves_current_progress() {
        let mut m = SettingsMotion::<u8>::default();
        m.step(true, None, 0.18);
        let before = m.main;
        m.step(false, None, 0.0);
        assert_eq!(before, m.main);
        m.step(true, None, 0.0);
        assert_eq!(before, m.main);
    }

    #[test]
    fn old_nested_overlay_stays_until_closed_then_new_opens() {
        let mut m = SettingsMotion::<u8>::default();
        m.step(true, Some(1), 0.36);
        assert_eq!(m.visible_overlay, Some(1));
        assert_eq!(m.overlay, 1.0);
        assert!(m.step(true, Some(2), 0.12));
        assert_eq!(m.visible_overlay, Some(1));
        assert!(m.step(true, Some(2), 0.12));
        assert_eq!(m.visible_overlay, Some(2));
        assert_eq!(m.overlay, 0.0);
        assert!(!m.step(true, Some(2), 0.36));
        assert_eq!(m.overlay, 1.0);
    }

    #[test]
    fn closing_settings_cannot_leave_an_orphan_overlay() {
        let mut m = SettingsMotion::<u8>::default();
        m.step(true, Some(1), 0.36);
        m.step(false, None, 0.12);
        assert_eq!(m.visible_overlay, Some(1));
        assert!(!m.step(false, None, 0.12));
        assert_eq!(m.visible_overlay, None);
        assert_eq!(m.overlay, 0.0);
    }
}
