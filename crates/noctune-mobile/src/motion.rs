//! Pure-Rust animation and scroll-following state machines for mobile UI transitions.

use noctune_api::LyricLine;

pub const PLAYER_SLIDE_DURATION_SECS: f64 = 0.24;
pub const PLAYER_SCRIM_MAX_ALPHA: f32 = 0.55;
pub const SHEET_OPEN_DURATION_SECS: f64 = 0.21;
pub const SHEET_CLOSE_DURATION_SECS: f64 = 0.14;
pub const SHEET_SCRIM_MAX_ALPHA: f32 = 0.65;
pub const CAROUSEL_WAIT_TIMEOUT_SECS: f64 = 1.5;
pub const KARAOKE_MANUAL_TIMEOUT_SECS: f64 = 5.0;

pub fn cubic_ease_out(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

pub fn slide_offset(progress: f64, height: f64) -> f64 {
    let t = progress.clamp(0.0, 1.0);
    height.max(0.0) * (1.0 - t * t * (3.0 - 2.0 * t))
}

/// Invert smoothstep so releasing a direct drag never jumps to a new position.
pub fn slide_progress(offset: f64, height: f64) -> f64 {
    if height <= 0.0 {
        return 0.0;
    }
    0.5 - (((2.0 * offset / height - 1.0).clamp(-1.0, 1.0)).asin() / 3.0).sin()
}

/// Animation state for the Now Playing sheet vertical slide and backdrop scrim (`0.0..=0.55`).
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerSlideMotion {
    pub opening: bool,
    pub from_progress: f64,
    pub height: f64,
    pub elapsed_secs: f64,
    pub reduce_motion: bool,
}

impl PlayerSlideMotion {
    pub fn start(opening: bool, from_progress: f64, height: f64, reduce_motion: bool) -> Self {
        Self {
            opening,
            from_progress: from_progress.clamp(0.0, 1.0),
            height: height.max(0.0),
            elapsed_secs: 0.0,
            reduce_motion,
        }
    }

    pub fn from_drag(offset: f64, height: f64, target_open: bool, reduce_motion: bool) -> Self {
        let from_progress = slide_progress(offset, height);
        Self::start(target_open, from_progress, height, reduce_motion)
    }

    /// Reverse or retarget an in-flight slide without dropping input or jumping visually.
    pub fn interrupt(&mut self, opening: bool, height: f64, reduce_motion: bool) {
        let current = self.progress();
        self.opening = opening;
        self.from_progress = current;
        self.height = height.max(0.0);
        self.elapsed_secs = 0.0;
        self.reduce_motion = reduce_motion;
    }

    pub fn advance(&mut self, dt_secs: f64) -> bool {
        if self.reduce_motion || self.height <= 1.0 {
            self.elapsed_secs = PLAYER_SLIDE_DURATION_SECS;
            return false;
        }
        self.elapsed_secs += dt_secs.max(0.0);
        !self.is_finished()
    }

    pub fn progress(&self) -> f64 {
        if self.reduce_motion || self.height <= 1.0 {
            return if self.opening { 1.0 } else { 0.0 };
        }
        let delta = (self.elapsed_secs / PLAYER_SLIDE_DURATION_SECS).clamp(0.0, 1.0);
        (self.from_progress + if self.opening { delta } else { -delta }).clamp(0.0, 1.0)
    }

    pub fn offset(&self) -> f64 {
        slide_offset(self.progress(), self.height)
    }

    pub fn scrim_alpha_at(progress: f64) -> f32 {
        (progress.clamp(0.0, 1.0) as f32) * PLAYER_SCRIM_MAX_ALPHA
    }

    pub fn scrim_alpha(&self) -> f32 {
        Self::scrim_alpha_at(self.progress())
    }

    pub fn is_finished(&self) -> bool {
        let target = if self.opening { 1.0 } else { 0.0 };
        (self.progress() - target).abs() <= 1e-6
    }
}

pub fn carousel_neighbor(
    len: usize,
    current: usize,
    next: bool,
    wrap: bool,
    allowed: impl Fn(usize) -> bool,
) -> Option<usize> {
    if current >= len {
        return None;
    }
    let before = 0..current;
    let after = current + 1..len;
    if next {
        after
            .chain(before.take(if wrap { current } else { 0 }))
            .find(|&i| allowed(i))
    } else {
        before
            .rev()
            .chain(after.rev().take(if wrap { len } else { 0 }))
            .find(|&i| allowed(i))
    }
}

pub fn carousel_progress(dx: f64, width: f64, available: bool) -> f64 {
    if width <= 0.0 {
        return 0.0;
    }
    let fraction = (dx / width).clamp(-1.0, 1.0);
    if available {
        fraction
    } else {
        0.14 * (2.4 * fraction).tanh()
    }
}

pub fn carousel_ease(from: f64, to: f64, elapsed_secs: f64) -> f64 {
    let duration = 0.15 + 0.15 * (to - from).abs();
    let t = (elapsed_secs / duration).clamp(0.0, 1.0);
    to + (from - to) * (1.0 - t).powi(3)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CarouselPhase {
    Dragging,
    Settling { from: f64, to: f64, elapsed_secs: f64 },
    WaitingForCore { elapsed_secs: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CarouselStep {
    Active,
    Clear,
    CommitSkip { to_next: bool },
}

/// State machine for horizontal track-swipe carousel on Now Playing and MiniPlayer.
#[derive(Clone, Debug, PartialEq)]
pub struct CarouselMotion {
    pub full: bool,
    pub dir: f64,
    pub width: f64,
    pub caption_width: f64,
    pub offset: f64,
    pub source_revision: u64,
    pub source_index: usize,
    pub source_track_id: String,
    pub target_index: Option<usize>,
    pub phase: CarouselPhase,
}

impl CarouselMotion {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        full: bool,
        next: bool,
        width: f64,
        caption_width: f64,
        source_revision: u64,
        source_index: usize,
        source_track_id: String,
        target_index: Option<usize>,
    ) -> Self {
        Self {
            full,
            dir: if next { -1.0 } else { 1.0 },
            width: width.max(1.0),
            caption_width: caption_width.max(0.0),
            offset: 0.0,
            source_revision,
            source_index,
            source_track_id,
            target_index,
            phase: CarouselPhase::Dragging,
        }
    }

    pub fn is_locked(&self) -> bool {
        !matches!(self.phase, CarouselPhase::Dragging)
    }

    pub fn drag(&mut self, dx: f64) {
        if matches!(self.phase, CarouselPhase::Dragging) {
            self.offset = carousel_progress(dx, self.width, self.target_index.is_some());
        }
    }

    pub fn begin_settle(&mut self, commit: bool, reduce_motion: bool) -> CarouselStep {
        let to = if commit && self.target_index.is_some() {
            self.dir
        } else {
            0.0
        };
        if reduce_motion || self.target_index.is_none() {
            if commit && self.target_index.is_some() {
                return CarouselStep::CommitSkip {
                    to_next: self.dir < 0.0,
                };
            }
            if self.offset == 0.0 || self.target_index.is_some() {
                return CarouselStep::Clear;
            }
        }
        self.phase = CarouselPhase::Settling {
            from: self.offset,
            to,
            elapsed_secs: 0.0,
        };
        CarouselStep::Active
    }

    pub fn advance(&mut self, dt_secs: f64) -> CarouselStep {
        let dt = dt_secs.max(0.0);
        match &mut self.phase {
            CarouselPhase::Dragging => CarouselStep::Active,
            CarouselPhase::Settling {
                from,
                to,
                elapsed_secs,
            } => {
                *elapsed_secs += dt;
                let x = carousel_ease(*from, *to, *elapsed_secs);
                self.offset = x;
                if (x - *to).abs() > 0.0005 {
                    CarouselStep::Active
                } else if *to == 0.0 {
                    CarouselStep::Clear
                } else {
                    let to_next = *to < 0.0;
                    self.offset = *to;
                    self.phase = CarouselPhase::WaitingForCore { elapsed_secs: 0.0 };
                    CarouselStep::CommitSkip { to_next }
                }
            }
            CarouselPhase::WaitingForCore { elapsed_secs } => {
                *elapsed_secs += dt;
                if *elapsed_secs > CAROUSEL_WAIT_TIMEOUT_SECS {
                    CarouselStep::Clear
                } else {
                    CarouselStep::Active
                }
            }
        }
    }

    /// Clear immediately once `PlayerCore` advances, including duplicate track IDs at a new
    /// `(queue_revision, queue_index)`.
    pub fn should_clear(
        &self,
        current_revision: u64,
        current_index: usize,
        current_track_id: Option<&str>,
        is_guest: bool,
    ) -> bool {
        let timed_out = matches!(
            self.phase,
            CarouselPhase::WaitingForCore { elapsed_secs } if elapsed_secs > CAROUSEL_WAIT_TIMEOUT_SECS
        );
        is_guest
            || timed_out
            || current_track_id != Some(self.source_track_id.as_str())
            || current_revision != self.source_revision
            || current_index != self.source_index
    }
}

pub fn sheet_target_height(item_count: usize, has_hint: bool, available_height: f64) -> f64 {
    let base = if has_hint { 192.0 } else { 144.0 };
    let wanted = base + 56.0 * item_count as f64;
    wanted.min((available_height - 24.0).max(190.0)).min(590.0)
}

/// Animation state for bottom choice sheets (`choice_panel` offset + `choice_scrim` alpha `0.0..=0.65`).
#[derive(Clone, Debug, PartialEq)]
pub struct SheetMotion {
    pub from_offset: f64,
    pub height: f64,
    pub closing: bool,
    pub elapsed_secs: f64,
    pub reduce_motion: bool,
    pub dragging: bool,
    pub current_offset: f64,
}

impl SheetMotion {
    pub fn open(height: f64, reduce_motion: bool) -> Self {
        let h = height.max(0.0);
        let initial = if reduce_motion { 0.0 } else { h };
        Self {
            from_offset: h,
            height: h,
            closing: false,
            elapsed_secs: if reduce_motion {
                SHEET_OPEN_DURATION_SECS
            } else {
                0.0
            },
            reduce_motion,
            dragging: false,
            current_offset: initial,
        }
    }

    pub fn close(from_offset: f64, height: f64, reduce_motion: bool) -> Self {
        let h = height.max(0.0);
        let clamped_from = from_offset.clamp(0.0, h);
        Self {
            from_offset: clamped_from,
            height: h,
            closing: true,
            elapsed_secs: if reduce_motion {
                SHEET_CLOSE_DURATION_SECS
            } else {
                0.0
            },
            reduce_motion,
            dragging: false,
            current_offset: if reduce_motion { h } else { clamped_from },
        }
    }

    pub fn set_drag_offset(&mut self, dy: f64) {
        self.dragging = true;
        self.current_offset = dy.clamp(0.0, self.height);
    }

    pub fn release_drag(&mut self, dy: f64, reduce_motion: bool) {
        let threshold = (self.height * 0.24).clamp(48.0, 90.0);
        let closing = dy > threshold;
        let from = dy.clamp(0.0, self.height);
        *self = if closing {
            Self::close(from, self.height, reduce_motion)
        } else {
            Self {
                from_offset: from,
                height: self.height,
                closing: false,
                elapsed_secs: if reduce_motion {
                    SHEET_OPEN_DURATION_SECS
                } else {
                    0.0
                },
                reduce_motion,
                dragging: false,
                current_offset: if reduce_motion { 0.0 } else { from },
            }
        };
    }

    pub fn advance(&mut self, dt_secs: f64) -> bool {
        if self.dragging {
            return true;
        }
        let duration = if self.closing {
            SHEET_CLOSE_DURATION_SECS
        } else {
            SHEET_OPEN_DURATION_SECS
        };
        if self.reduce_motion || self.height <= 1.0 {
            self.elapsed_secs = duration;
            self.current_offset = if self.closing { self.height } else { 0.0 };
            return false;
        }
        self.elapsed_secs += dt_secs.max(0.0);
        let t = (self.elapsed_secs / duration).clamp(0.0, 1.0);
        let end = if self.closing { self.height } else { 0.0 };
        self.current_offset = self.from_offset + (end - self.from_offset) * cubic_ease_out(t);
        t < 1.0
    }

    pub fn offset(&self) -> f64 {
        self.current_offset
    }

    pub fn scrim_alpha(&self) -> f32 {
        if self.height <= 0.0 {
            return 0.0;
        }
        let open_frac = (1.0 - self.current_offset / self.height).clamp(0.0, 1.0);
        (open_frac as f32) * SHEET_SCRIM_MAX_ALPHA
    }

    pub fn is_finished(&self) -> bool {
        if self.dragging {
            return false;
        }
        let duration = if self.closing {
            SHEET_CLOSE_DURATION_SECS
        } else {
            SHEET_OPEN_DURATION_SECS
        };
        self.reduce_motion || self.height <= 1.0 || self.elapsed_secs >= duration
    }
}

/// Tracks lyrics auto-scroll state while anchoring `baseline_travel` to `PortalList::user_scroll_travel()`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KaraokeFollower {
    pub baseline_travel: f64,
    pub manual_elapsed_secs: Option<f64>,
    pub follow_enabled: bool,
    pub auto_scrolling: bool,
    pub remaining_center_secs: f64,
    pub offset_secs: f64,
}

impl KaraokeFollower {
    pub fn reset(&mut self, baseline_travel: f64) {
        self.baseline_travel = baseline_travel;
        self.manual_elapsed_secs = None;
        self.auto_scrolling = self.follow_enabled;
        self.remaining_center_secs = 0.0;
    }

    pub fn follow_now(&mut self, baseline_travel: f64) {
        self.baseline_travel = baseline_travel;
        self.manual_elapsed_secs = None;
        self.auto_scrolling = true;
        self.remaining_center_secs = 0.5;
    }

    /// Observe `list.user_scroll_travel()`. Returns `true` if user scroll triggered manual pause.
    pub fn observe_scroll_travel(&mut self, current_travel: f64) -> bool {
        if (current_travel - self.baseline_travel).abs() > 0.5 {
            self.baseline_travel = current_travel;
            self.manual_elapsed_secs = Some(0.0);
            self.auto_scrolling = false;
            true
        } else {
            false
        }
    }

    /// Advance manual-scroll countdown. Returns `true` if follow auto-re-engaged.
    pub fn tick(&mut self, dt_secs: f64) -> bool {
        let dt = dt_secs.max(0.0);
        if let Some(elapsed) = &mut self.manual_elapsed_secs {
            *elapsed += dt;
            if self.follow_enabled && *elapsed >= KARAOKE_MANUAL_TIMEOUT_SECS {
                self.manual_elapsed_secs = None;
                self.auto_scrolling = true;
                self.remaining_center_secs = 0.5;
                return true;
            }
        }
        false
    }

    pub fn is_manual(&self) -> bool {
        self.manual_elapsed_secs.is_some()
    }

    /// LRC gives us line times. Use the same character weights as the desktop
    /// karaoke view, returning byte offsets so Unicode and wrapping stay intact.
    pub fn word_at(lines: &[LyricLine], index: usize, time: f64) -> Option<(usize, usize)> {
        let line = lines.get(index)?;
        let duration = lines.get(index + 1).map_or(5.0, |next| next.time_secs - line.time_secs);
        let elapsed = time - line.time_secs;
        if !(0.0..duration).contains(&elapsed) {
            return None;
        }
        let weight = |word: &str| word.chars().count() as f64 + 1.4;
        let mut left = line.text.split_whitespace().map(weight).sum::<f64>() * elapsed / duration;
        let mut cursor = 0;
        for word in line.text.split_whitespace() {
            let start = cursor + line.text.get(cursor..)?.find(word)?;
            cursor = start + word.len();
            left -= weight(word);
            if left < 0.0 {
                return Some((start, cursor));
            }
        }
        None
    }

    pub fn active_line_at(lines: &[LyricLine], position_secs: f64, offset_secs: f64) -> Option<usize> {
        let adjusted = position_secs + offset_secs;
        lines
            .partition_point(|line| line.time_secs <= adjusted)
            .checked_sub(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_ranges_preserve_utf8_spaces_duplicates_and_seeks() {
        let lines = [
            LyricLine { time_secs: 1.0, text: "  всё  всё\nмир".into() },
            LyricLine { time_secs: 4.0, text: "  ".into() },
            LyricLine { time_secs: 4.0, text: "финал".into() },
        ];
        let word = |time| KaraokeFollower::word_at(&lines, 0, time);
        assert_eq!(word(0.9), None);
        assert_eq!(word(1.0), Some((2, 8)));
        assert_eq!(word(2.5), Some((10, 16)));
        assert_eq!(word(3.9), Some((17, 23)));
        assert_eq!(word(1.2), word(1.0));
        assert_eq!(word(4.0), None);
        assert_eq!(KaraokeFollower::word_at(&lines, 1, 4.0), None);
        assert_eq!(KaraokeFollower::word_at(&lines, 2, 9.0), None);
    }

    #[test]
    fn slide_is_bounded_reversible_and_interruptible_mid_flight() {
        assert_eq!(slide_offset(-0.2, 600.0), 600.0);
        assert_eq!(slide_offset(1.2, 600.0), 0.0);
        for i in 0..100 {
            let t = f64::from(i) / 100.0;
            assert!((slide_progress(slide_offset(t, 600.0), 600.0) - t).abs() < 1e-8);
            assert!(slide_offset(t, 600.0) >= slide_offset(t + 0.01, 600.0));
            assert!((slide_offset(t, 600.0) + slide_offset(1.0 - t, 600.0) - 600.0).abs() < 1e-8);
        }

        let mut motion = PlayerSlideMotion::start(true, 0.0, 800.0, false);
        assert_eq!(motion.scrim_alpha(), 0.0);
        assert!(motion.advance(0.12));
        let mid_offset = motion.offset();
        let mid_scrim = motion.scrim_alpha();
        assert!(mid_offset > 0.0 && mid_offset < 800.0);
        assert!(mid_scrim > 0.0 && mid_scrim < PLAYER_SCRIM_MAX_ALPHA);

        // Mid-flight interruption must keep exact continuity without jump.
        motion.interrupt(false, 800.0, false);
        assert!((motion.offset() - mid_offset).abs() < 1e-6);
        assert!((motion.scrim_alpha() - mid_scrim).abs() < 1e-6);

        assert!(!motion.advance(0.24));
        assert_eq!(motion.offset(), 800.0);
        assert_eq!(motion.scrim_alpha(), 0.0);
    }

    #[test]
    fn carousel_handles_neighbors_easing_and_duplicate_track_clearing() {
        assert_eq!(carousel_neighbor(0, 0, true, true, |_| true), None);
        assert_eq!(carousel_neighbor(1, 0, true, true, |_| true), None);
        assert_eq!(carousel_neighbor(5, 1, true, false, |i| i != 2), Some(3));
        assert_eq!(carousel_neighbor(5, 4, true, true, |i| i != 0), Some(1));
        assert_eq!(carousel_neighbor(5, 0, false, false, |_| true), None);
        assert_eq!(carousel_neighbor(5, 0, false, true, |i| i != 4), Some(3));

        for dir in [-1.0, 1.0] {
            let from = carousel_progress(dir * 120.0, 320.0, true);
            assert_eq!(from, dir * 0.375);
            assert!(carousel_progress(dir * 120.0, 320.0, false).abs() < 0.14);
            for to in [0.0, dir] {
                assert!((carousel_ease(from, to, 0.0) - from).abs() < 1e-8);
                let mut last = from;
                for ms in 1..=310 {
                    let x = carousel_ease(from, to, f64::from(ms) / 1000.0);
                    assert!((x - to).abs() <= (last - to).abs() + 1e-8);
                    last = x;
                }
                assert_eq!(last, to);
            }
        }

        let mut cm = CarouselMotion::new(true, true, 360.0, 328.0, 7, 2, "dup-id".into(), Some(3));
        cm.drag(-120.0);
        assert_eq!(cm.begin_settle(true, false), CarouselStep::Active);
        let mut committed = false;
        for _ in 0..40 {
            if cm.advance(0.016) == (CarouselStep::CommitSkip { to_next: true }) {
                committed = true;
                break;
            }
        }
        assert!(committed);
        assert!(matches!(cm.phase, CarouselPhase::WaitingForCore { .. }));

        // Even if the next track has the identical track ID, advancing queue_index or revision clears immediately!
        assert!(!cm.should_clear(7, 2, Some("dup-id"), false));
        assert!(cm.should_clear(7, 3, Some("dup-id"), false));
        assert!(cm.should_clear(8, 2, Some("dup-id"), false));
        assert!(cm.should_clear(7, 2, Some("dup-id"), true));
    }

    #[test]
    fn sheet_motion_bounds_offset_and_scrim_alpha() {
        let h = sheet_target_height(4, true, 780.0);
        assert!((h - 416.0).abs() < 1e-6);
        let mut sheet = SheetMotion::open(h, false);
        assert!((sheet.offset() - h).abs() < 1e-6);
        assert_eq!(sheet.scrim_alpha(), 0.0);

        while sheet.advance(0.016) {}
        assert!(sheet.is_finished());
        assert_eq!(sheet.offset(), 0.0);
        assert!((sheet.scrim_alpha() - SHEET_SCRIM_MAX_ALPHA).abs() < 1e-6);

        sheet.set_drag_offset(120.0);
        assert_eq!(sheet.offset(), 120.0);
        assert!(sheet.scrim_alpha() > 0.0 && sheet.scrim_alpha() < SHEET_SCRIM_MAX_ALPHA);

        sheet.release_drag(120.0, false);
        assert!(sheet.closing);
        while sheet.advance(0.016) {}
        assert_eq!(sheet.offset(), h);
        assert_eq!(sheet.scrim_alpha(), 0.0);
    }

    #[test]
    fn karaoke_follower_anchors_cumulative_travel_across_tracks() {
        let mut kf = KaraokeFollower {
            follow_enabled: true,
            ..Default::default()
        };
        // Previous track left PortalList::user_scroll_travel() at 420.0px.
        kf.reset(420.0);
        assert!(!kf.observe_scroll_travel(420.0));
        assert!(!kf.is_manual());

        // Real user scroll adds 12px.
        assert!(kf.observe_scroll_travel(432.0));
        assert!(kf.is_manual());
        assert!(!kf.auto_scrolling);

        // After 5 seconds, follow mode resumes automatically.
        assert!(!kf.tick(4.0));
        assert!(kf.tick(1.1));
        assert!(!kf.is_manual());
        assert!(kf.auto_scrolling);

        let lines = [1.0, 2.0, 2.0, 4.0].map(|time_secs| LyricLine {
            time_secs,
            text: String::new(),
        });
        assert_eq!(KaraokeFollower::active_line_at(&lines, 0.2, 0.0), None);
        assert_eq!(KaraokeFollower::active_line_at(&lines, 2.0, 0.0), Some(2));
        assert_eq!(KaraokeFollower::active_line_at(&lines, 1.8, 0.2), Some(2));
    }

    #[test]
    fn motion_boundary_heights_multi_reversal_and_multi_track_karaoke() {
        for step_ms in (10..=230).step_by(10) {
            let mut m = PlayerSlideMotion::start(true, 0.0, 800.0, false);
            m.advance(f64::from(step_ms) / 1000.0);
            let off_before = m.offset();
            let scrim_before = m.scrim_alpha();
            m.interrupt(false, 800.0, false);
            assert!((m.offset() - off_before).abs() < 1e-9);
            assert!((m.scrim_alpha() - scrim_before).abs() < 1e-6);

            m.advance(0.032);
            let off2 = m.offset();
            m.interrupt(true, 800.0, false);
            assert!((m.offset() - off2).abs() < 1e-9);
        }

        let mut cm = CarouselMotion::new(true, true, 0.0, 0.0, 10, 4, "same".into(), Some(5));
        assert_eq!(cm.width, 1.0);
        cm.drag(-120.0);
        assert_eq!(cm.begin_settle(true, false), CarouselStep::Active);
        while matches!(cm.advance(0.016), CarouselStep::Active) {}
        assert!(!cm.should_clear(10, 4, Some("same"), false));
        assert!(cm.should_clear(10, 5, Some("same"), false));
        assert!(cm.should_clear(11, 4, Some("same"), false));

        assert_eq!(sheet_target_height(0, false, 0.0), 144.0);
        assert_eq!(sheet_target_height(100, true, 2000.0), 590.0);
        let mut s0 = SheetMotion::open(0.0, false);
        assert_eq!(s0.scrim_alpha(), 0.0);
        assert!(!s0.advance(0.016));
        assert_eq!(s0.offset(), 0.0);
        let s_neg = SheetMotion::open(-20.0, false);
        assert_eq!(s_neg.offset(), 0.0);
        assert_eq!(s_neg.scrim_alpha(), 0.0);

        let mut kf = KaraokeFollower {
            follow_enabled: true,
            ..Default::default()
        };
        kf.reset(0.0);
        assert!(!kf.observe_scroll_travel(0.4));
        assert!(kf.observe_scroll_travel(150.0));
        kf.reset(150.0);
        assert!(!kf.is_manual());
        assert!(!kf.observe_scroll_travel(150.0));
        assert!(kf.observe_scroll_travel(250.0));
        assert!(!kf.tick(-5.0));
        assert!(kf.is_manual());
        kf.follow_now(250.0);
        assert!(!kf.observe_scroll_travel(250.0));
        kf.reset(250.0);
        assert!(!kf.observe_scroll_travel(250.0));
        assert_eq!(KaraokeFollower::active_line_at(&[], 5.0, 0.0), None);
    }
}
