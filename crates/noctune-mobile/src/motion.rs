//! Pure-Rust animation and scroll-following state machines for mobile UI transitions.

use noctune_api::LyricLine;

pub const PLAYER_SLIDE_DURATION_SECS: f64 = 0.24;
pub const PLAYER_SCRIM_MAX_ALPHA: f32 = 0.55;
pub const SHEET_OPEN_DURATION_SECS: f64 = 0.21;
pub const SHEET_CLOSE_DURATION_SECS: f64 = 0.14;
pub const SHEET_SCRIM_MAX_ALPHA: f32 = 0.65;
pub const ROUTE_PUSH_DURATION_SECS: f64 = 0.28;
pub const ROUTE_POP_DURATION_SECS: f64 = 0.24;
pub const ROUTE_INTRA_REVEAL_DURATION_SECS: f64 = 0.18;
pub const ROUTE_PARALLAX_FACTOR: f64 = 0.28;
pub const ROUTE_INTRA_REVEAL_FACTOR: f64 = 0.22;
pub const ROUTE_SCRIM_MAX_ALPHA: f32 = 0.34;
pub const ROUTE_EDGE_SHADOW_WIDTH: f64 = 18.0;
pub const ROUTE_EDGE_SHADOW_MAX_ALPHA: f32 = 0.30;
/// Critically damped iOS UINavigationController / react-navigation spring rate: sqrt(1000 / 3).
pub const ROUTE_SPRING_RATE: f64 = 18.257_418_583_505_537;
pub const ROUTE_RELEASE_PROJECTION_SECS: f64 = 0.24;
pub const ROUTE_COMMIT_THRESHOLD: f64 = 0.45;
pub const ROUTE_LEAVING_OVERSHOOT: f64 = 0.04;
pub const ROUTE_LANDING_PX: f64 = 0.5;
pub const ROUTE_MAX_RELEASE_VELOCITY_PX_S: f64 = 8000.0;
pub const ROUTE_STALE_RELEASE_SECS: f64 = 0.045;
#[cfg(target_os = "ios")]
pub const BACK_EDGE_ZONE_DP: f64 = 52.0;
#[cfg(not(target_os = "ios"))]
pub const BACK_EDGE_ZONE_DP: f64 = 28.0;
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
        if reduce_motion {
            if commit && self.target_index.is_some() {
                return CarouselStep::CommitSkip {
                    to_next: self.dir < 0.0,
                };
            }
            self.offset = 0.0;
            return CarouselStep::Clear;
        }
        let to = if commit && self.target_index.is_some() {
            self.dir
        } else {
            0.0
        };
        if self.target_index.is_none() && self.offset == 0.0 {
            return CarouselStep::Clear;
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
    sheet_target_height_with_item_height(item_count, 56.0, has_hint, available_height)
}

pub fn sheet_target_height_with_item_height(
    item_count: usize,
    item_height: f64,
    has_hint: bool,
    available_height: f64,
) -> f64 {
    let base = if has_hint { 192.0 } else { 144.0 };
    let wanted = base + item_height.max(48.0) * item_count as f64;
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

/// Critically damped spring displacement at time `t` from initial offset `x0` and velocity `v0`.
pub fn critically_damped_spring(x0: f64, v0: f64, omega: f64, t: f64) -> f64 {
    let t = t.max(0.0);
    (x0 + (v0 + omega * x0) * t) * (-omega * t).exp()
}

/// Visual transition flavor for horizontal screen navigation (`RouteStage`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteSlideKind {
    /// Forward push: top page enters from right (`width -> 0`), under page parallax-shifts `0 -> -28%`.
    Push,
    /// Back pop (programmatic or interactive): top page exits to right (`0 -> width`), under page shifts `-28% -> 0`.
    Pop,
    /// Post-pop settle when popping an intra-page view (e.g. Library detail -> Library root): glides `-22% -> 0`.
    IntraPopReveal,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RouteSlidePhase {
    Timed {
        from_p: f64,
        to_p: f64,
        elapsed_secs: f64,
        duration_secs: f64,
    },
    Dragging,
    SpringRelease {
        commit: bool,
        start_p: f64,
        /// Velocity in widths per second (`> 0` toward right edge / commit).
        start_vel: f64,
        elapsed_secs: f64,
    },
}

/// Pure-Rust horizontal screen transition & interactive swipe-back state machine.
///
/// Progress convention (`progress` in `0.0..=1.0`):
/// - For `Push` / `Pop`: `0.0` = top page fully covering the stage, `1.0` = top page completely off the right edge.
/// - For `IntraPopReveal`: `0.0` = newly revealed page offset `-22%` and dimmed, `1.0` = settled cleanly at `0`.
#[derive(Clone, Debug, PartialEq)]
pub struct RouteSlideMotion {
    pub kind: RouteSlideKind,
    pub phase: RouteSlidePhase,
    pub progress: f64,
    pub reduce_motion: bool,
}

impl RouteSlideMotion {
    pub fn push(reduce_motion: bool) -> Self {
        let initial = if reduce_motion { 0.0 } else { 1.0 };
        Self {
            kind: RouteSlideKind::Push,
            phase: RouteSlidePhase::Timed {
                from_p: 1.0,
                to_p: 0.0,
                elapsed_secs: if reduce_motion {
                    ROUTE_PUSH_DURATION_SECS
                } else {
                    0.0
                },
                duration_secs: ROUTE_PUSH_DURATION_SECS,
            },
            progress: initial,
            reduce_motion,
        }
    }

    pub fn pop(reduce_motion: bool) -> Self {
        let initial = if reduce_motion { 1.0 } else { 0.0 };
        Self {
            kind: RouteSlideKind::Pop,
            phase: RouteSlidePhase::Timed {
                from_p: 0.0,
                to_p: 1.0,
                elapsed_secs: if reduce_motion {
                    ROUTE_POP_DURATION_SECS
                } else {
                    0.0
                },
                duration_secs: ROUTE_POP_DURATION_SECS,
            },
            progress: initial,
            reduce_motion,
        }
    }

    pub fn intra_pop_reveal(reduce_motion: bool) -> Self {
        let initial = if reduce_motion { 1.0 } else { 0.0 };
        Self {
            kind: RouteSlideKind::IntraPopReveal,
            phase: RouteSlidePhase::Timed {
                from_p: 0.0,
                to_p: 1.0,
                elapsed_secs: if reduce_motion {
                    ROUTE_INTRA_REVEAL_DURATION_SECS
                } else {
                    0.0
                },
                duration_secs: ROUTE_INTRA_REVEAL_DURATION_SECS,
            },
            progress: initial,
            reduce_motion,
        }
    }

    pub fn start_drag(reduce_motion: bool) -> Self {
        Self {
            kind: RouteSlideKind::Pop,
            phase: RouteSlidePhase::Dragging,
            progress: 0.0,
            reduce_motion,
        }
    }

    pub fn is_dragging(&self) -> bool {
        matches!(self.phase, RouteSlidePhase::Dragging)
    }

    pub fn is_committed_pop(&self) -> bool {
        match (self.kind, self.phase) {
            (RouteSlideKind::Pop, RouteSlidePhase::Timed { to_p, .. }) => to_p >= 0.5,
            (RouteSlideKind::Pop, RouteSlidePhase::SpringRelease { commit, .. }) => commit,
            _ => false,
        }
    }

    /// Update direct 1:1 finger tracking for an interactive back drag (`dx` in logical px).
    pub fn drag(&mut self, dx: f64, width: f64) {
        if !matches!(self.phase, RouteSlidePhase::Dragging) {
            return;
        }
        if width <= 1.0 {
            self.progress = 0.0;
            return;
        }
        self.progress = (dx / width).clamp(0.0, 1.0);
    }

    /// Release an interactive drag with velocity `vx_px_s` (positive = rightward toward pop).
    /// Returns `true` if the pop commits, `false` if it springs back to rest.
    pub fn release(&mut self, vx_px_s: f64, width: f64, reduce_motion: bool) -> bool {
        self.reduce_motion = reduce_motion;
        let w = width.max(1.0);
        let vel_norm = vx_px_s.clamp(-ROUTE_MAX_RELEASE_VELOCITY_PX_S, ROUTE_MAX_RELEASE_VELOCITY_PX_S) / w;
        let projected = self.progress + ROUTE_RELEASE_PROJECTION_SECS * vel_norm;
        let commit = projected >= ROUTE_COMMIT_THRESHOLD;
        self.release_with_decision(commit, vel_norm, reduce_motion);
        commit
    }

    /// Release an interactive drag with an explicit commit/cancel decision and velocity in widths/sec.
    pub fn release_with_decision(&mut self, commit: bool, vel_norm: f64, reduce_motion: bool) {
        self.reduce_motion = reduce_motion;
        if reduce_motion {
            self.progress = if commit { 1.0 } else { 0.0 };
            self.phase = RouteSlidePhase::SpringRelease {
                commit,
                start_p: self.progress,
                start_vel: 0.0,
                elapsed_secs: 1.0,
            };
            return;
        }
        let start_vel = if commit {
            vel_norm.max(0.0)
        } else {
            vel_norm.min(0.0)
        };
        self.phase = RouteSlidePhase::SpringRelease {
            commit,
            start_p: self.progress.clamp(0.0, 1.0),
            start_vel,
            elapsed_secs: 0.0,
        };
    }

    /// Advance animation by `dt_secs`. Returns `true` while still animating, `false` once landed.
    pub fn advance(&mut self, dt_secs: f64, width: f64) -> bool {
        let dt = dt_secs.max(0.0);
        let w = width.max(1.0);
        match &mut self.phase {
            RouteSlidePhase::Dragging => true,
            RouteSlidePhase::Timed {
                from_p,
                to_p,
                elapsed_secs,
                duration_secs,
            } => {
                if self.reduce_motion || w <= 1.0 || *duration_secs <= 0.0 {
                    *elapsed_secs = *duration_secs;
                    self.progress = *to_p;
                    return false;
                }
                *elapsed_secs += dt;
                let t = (*elapsed_secs / *duration_secs).clamp(0.0, 1.0);
                self.progress = *from_p + (*to_p - *from_p) * cubic_ease_out(t);
                if t >= 1.0 {
                    self.progress = *to_p;
                    false
                } else {
                    true
                }
            }
            RouteSlidePhase::SpringRelease {
                commit,
                start_p,
                start_vel,
                elapsed_secs,
            } => {
                if self.reduce_motion || w <= 1.0 {
                    self.progress = if *commit { 1.0 } else { 0.0 };
                    return false;
                }
                *elapsed_secs += dt;
                let target = if *commit {
                    1.0 + ROUTE_LEAVING_OVERSHOOT
                } else {
                    0.0
                };
                let p = target
                    + critically_damped_spring(
                        *start_p - target,
                        *start_vel,
                        ROUTE_SPRING_RATE,
                        *elapsed_secs,
                    );
                let landed = if *commit {
                    p >= 1.0 || *elapsed_secs >= 0.75
                } else {
                    p * w <= ROUTE_LANDING_PX || *elapsed_secs >= 0.75
                };
                if landed {
                    self.progress = if *commit { 1.0 } else { 0.0 };
                    false
                } else {
                    self.progress = p.clamp(0.0, 1.0);
                    true
                }
            }
        }
    }

    pub fn is_finished(&self) -> bool {
        match self.phase {
            RouteSlidePhase::Dragging => false,
            RouteSlidePhase::Timed {
                to_p,
                elapsed_secs,
                duration_secs,
                ..
            } => self.reduce_motion || elapsed_secs >= duration_secs || (self.progress - to_p).abs() <= 1e-6,
            RouteSlidePhase::SpringRelease {
                commit,
                elapsed_secs,
                ..
            } => {
                let target = if commit { 1.0 } else { 0.0 };
                self.reduce_motion || elapsed_secs >= 0.75 || (self.progress - target).abs() <= 1e-6
            }
        }
    }

    /// Horizontal offset (logical px) for the top (active/popping) page.
    pub fn top_offset_x(&self, width: f64) -> f64 {
        let w = width.max(0.0);
        match self.kind {
            RouteSlideKind::Push | RouteSlideKind::Pop => self.progress.clamp(0.0, 1.0) * w,
            RouteSlideKind::IntraPopReveal => {
                -ROUTE_INTRA_REVEAL_FACTOR * (1.0 - self.progress.clamp(0.0, 1.0)) * w
            }
        }
    }

    /// Horizontal parallax offset (logical px) for the underlying (previous) page.
    pub fn under_offset_x(&self, width: f64) -> f64 {
        let w = width.max(0.0);
        match self.kind {
            RouteSlideKind::Push | RouteSlideKind::Pop => {
                -ROUTE_PARALLAX_FACTOR * (1.0 - self.progress.clamp(0.0, 1.0)) * w
            }
            RouteSlideKind::IntraPopReveal => 0.0,
        }
    }

    /// Dimming scrim alpha over the underlying page (`0.0..=ROUTE_SCRIM_MAX_ALPHA`).
    pub fn under_scrim_alpha(&self) -> f32 {
        match self.kind {
            RouteSlideKind::Push | RouteSlideKind::Pop => {
                ((1.0 - self.progress.clamp(0.0, 1.0)) as f32) * ROUTE_SCRIM_MAX_ALPHA
            }
            RouteSlideKind::IntraPopReveal => {
                ((1.0 - self.progress.clamp(0.0, 1.0)) as f32) * 0.24
            }
        }
    }

    /// Leading-edge drop shadow opacity immediately left of the top sliding page.
    pub fn edge_shadow_alpha(&self) -> f32 {
        match self.kind {
            RouteSlideKind::Push | RouteSlideKind::Pop => {
                let p = self.progress.clamp(0.0, 1.0);
                // Smooth fade out as top page leaves the right edge, zero when fully at rest (p == 0).
                if p <= 0.001 || p >= 0.999 {
                    0.0
                } else {
                    ((1.0 - p) as f32) * ROUTE_EDGE_SHADOW_MAX_ALPHA
                }
            }
            RouteSlideKind::IntraPopReveal => 0.0,
        }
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

    #[test]
    fn route_slide_push_pop_parallax_and_interactive_spring_commit_or_cancel() {
        let w = 412.0;

        // Programmatic push: top enters right -> 0, under shifts 0 -> -28%.
        let mut push = RouteSlideMotion::push(false);
        assert!((push.top_offset_x(w) - w).abs() < 1e-6);
        assert!(push.under_offset_x(w).abs() < 1e-6);
        assert_eq!(push.under_scrim_alpha(), 0.0);
        assert!(push.advance(ROUTE_PUSH_DURATION_SECS * 0.5, w));
        assert!(push.top_offset_x(w) > 0.0 && push.top_offset_x(w) < w);
        assert!(push.under_offset_x(w) < 0.0 && push.under_offset_x(w) > -w * ROUTE_PARALLAX_FACTOR);
        assert!(push.edge_shadow_alpha() > 0.0);
        while push.advance(0.016, w) {}
        assert!(push.is_finished());
        assert_eq!(push.top_offset_x(w), 0.0);
        assert!((push.under_offset_x(w) + w * ROUTE_PARALLAX_FACTOR).abs() < 1e-6);
        assert_eq!(push.edge_shadow_alpha(), 0.0);

        // Programmatic pop: top exits 0 -> width, under glides -28% -> 0.
        let mut pop = RouteSlideMotion::pop(false);
        assert_eq!(pop.top_offset_x(w), 0.0);
        assert!((pop.under_offset_x(w) + w * ROUTE_PARALLAX_FACTOR).abs() < 1e-6);
        while pop.advance(0.016, w) {}
        assert!(pop.is_finished());
        assert!(pop.is_committed_pop());
        assert_eq!(pop.top_offset_x(w), w);
        assert_eq!(pop.under_offset_x(w), 0.0);
        assert_eq!(pop.under_scrim_alpha(), 0.0);

        // Interactive drag: slow short pull (< 45%) springs back to 0 (cancel).
        let mut cancel = RouteSlideMotion::start_drag(false);
        cancel.drag(110.0, w); // ~26.7%
        assert!(cancel.is_dragging());
        assert!((cancel.top_offset_x(w) - 110.0).abs() < 1e-6);
        assert!(!cancel.release(60.0, w, false));
        assert!(!cancel.is_committed_pop());
        while cancel.advance(0.016, w) {}
        assert!(cancel.is_finished());
        assert_eq!(cancel.top_offset_x(w), 0.0);

        // Interactive drag: fast flick from 22% commits and exits cleanly to width.
        let mut flick = RouteSlideMotion::start_drag(false);
        flick.drag(90.0, w); // ~21.8%
        assert!(flick.release(620.0, w, false)); // 0.218 + 0.24 * (620/412) = 0.58 >= 0.45
        assert!(flick.is_committed_pop());
        while flick.advance(0.016, w) {}
        assert!(flick.is_finished());
        assert_eq!(flick.top_offset_x(w), w);

        // Intra-pop reveal glides gently from -22% -> 0 and lifts scrim.
        let mut reveal = RouteSlideMotion::intra_pop_reveal(false);
        assert!((reveal.top_offset_x(w) + w * ROUTE_INTRA_REVEAL_FACTOR).abs() < 1e-6);
        assert!(reveal.under_scrim_alpha() > 0.0);
        while reveal.advance(0.016, w) {}
        assert_eq!(reveal.top_offset_x(w), 0.0);
        assert_eq!(reveal.under_scrim_alpha(), 0.0);

        // Reduce motion snaps immediately without frames.
        let mut rm = RouteSlideMotion::push(true);
        assert!(rm.is_finished());
        assert!(!rm.advance(0.016, w));
        assert_eq!(rm.top_offset_x(w), 0.0);
    }

    #[test]
    fn carousel_reduce_motion_clears_boundary_drag_immediately() {
        let mut boundary = CarouselMotion::new(true, true, 360.0, 328.0, 1, 0, "only".into(), None);
        boundary.drag(-140.0);
        assert!(boundary.offset != 0.0);
        assert_eq!(boundary.begin_settle(false, true), CarouselStep::Clear);
        assert_eq!(boundary.offset, 0.0);
        assert_eq!(boundary.phase, CarouselPhase::Dragging);

        boundary.drag(-140.0);
        assert_eq!(boundary.begin_settle(true, true), CarouselStep::Clear);
        assert_eq!(boundary.offset, 0.0);

        let mut neighbor =
            CarouselMotion::new(true, true, 360.0, 328.0, 1, 0, "a".into(), Some(1));
        neighbor.drag(-140.0);
        assert_eq!(
            neighbor.begin_settle(true, true),
            CarouselStep::CommitSkip { to_next: true }
        );
        assert_eq!(neighbor.begin_settle(false, true), CarouselStep::Clear);
        assert_eq!(neighbor.offset, 0.0);

        let mut animated = CarouselMotion::new(true, true, 360.0, 328.0, 1, 0, "only".into(), None);
        animated.drag(-140.0);
        assert_eq!(animated.begin_settle(false, false), CarouselStep::Active);
        assert!(matches!(
            animated.phase,
            CarouselPhase::Settling { to: 0.0, .. }
        ));
    }
}
