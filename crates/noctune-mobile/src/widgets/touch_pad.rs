//! Gesture-safe touch surface with velocity tracking, SDF press feedback, and Makepad gesture claiming.

use crate::gestures::{classify_motion, Axis, Contact, VelocityTracker};
use crate::state::render_snapshot;
use makepad_widgets::makepad_platform::event::DigitId;
use makepad_widgets::*;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum TouchAction {
    #[default]
    None,
    Tap,
    LongPress,
    Left,
    Right,
    Up,
    Down,
    DragX {
        dx: i32,
        vx: f64,
    },
    DropX {
        dx: i32,
        vx: f64,
    },
    Pull {
        dy: i32,
        vy: f64,
    },
    Release {
        dy: i32,
        vy: f64,
    },
}

impl TouchAction {
    pub fn as_contact(self) -> Contact {
        match self {
            Self::None => Contact::None,
            Self::Tap => Contact::Tap,
            Self::LongPress => Contact::LongPress,
            Self::Left => Contact::Left,
            Self::Right => Contact::Right,
            Self::Up => Contact::Up,
            Self::Down => Contact::Down,
            Self::DragX { dx, .. } => Contact::DragX(dx),
            Self::DropX { dx, .. } => Contact::DropX(dx),
            Self::Pull { dy, .. } => Contact::Pull(dy),
            Self::Release { dy, .. } => Contact::Release(dy),
        }
    }

    pub fn from_contact(contact: Contact) -> Self {
        match contact {
            Contact::None => Self::None,
            Contact::Tap => Self::Tap,
            Contact::LongPress => Self::LongPress,
            Contact::Left => Self::Left,
            Contact::Right => Self::Right,
            Contact::Up => Self::Up,
            Contact::Down => Self::Down,
            Contact::DragX(dx) => Self::DragX { dx, vx: 0.0 },
            Contact::DropX(dx) => Self::DropX { dx, vx: 0.0 },
            Contact::Pull(dy) => Self::Pull { dy, vy: 0.0 },
            Contact::Release(dy) => Self::Release { dy, vy: 0.0 },
        }
    }

    pub fn velocity(self) -> (f64, f64) {
        match self {
            Self::DragX { vx, .. } | Self::DropX { vx, .. } => (vx, 0.0),
            Self::Pull { vy, .. } | Self::Release { vy, .. } => (0.0, vy),
            _ => (0.0, 0.0),
        }
    }
}

pub fn touch_action(target: WidgetRef, actions: &Actions) -> TouchAction {
    let uid = target.widget_uid();
    let act: TouchAction = actions.find_widget_action_cast(uid);
    if act != TouchAction::None {
        return act;
    }
    let contact: Contact = actions.find_widget_action_cast(uid);
    TouchAction::from_contact(contact)
}

pub fn contact(target: WidgetRef, actions: &Actions) -> Contact {
    touch_action(target, actions).as_contact()
}

pub fn tapped(target: WidgetRef, actions: &Actions, cx: &mut Cx) -> bool {
    match contact(target.widget(cx, ids!(press_pad)), actions) {
        Contact::Tap => true,
        Contact::None => target
            .as_view()
            .finger_up(actions)
            .is_some_and(|fe| fe.is_over && fe.was_tap()),
        _ => false,
    }
}

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    set_type_default() do #(DrawPress::script_shader(vm)){
        ..mod.draw.DrawQuad
        amount: 0.0
        radius: 8.0
        pixel: fn() {
            let sdf = Sdf2d.viewport(self.pos * self.rect_size)
            sdf.box(0.0, 0.0, self.rect_size.x, self.rect_size.y, self.radius)
            let a = self.amount * 0.14
            sdf.fill_premul(vec4(a, a, a, a))
            return sdf.result
        }
    }

    mod.widgets.TouchPadBase = #(TouchPad::register_widget(vm))
    mod.widgets.TouchPad = set_type_default() do mod.widgets.TouchPadBase{
        width: Fill
        height: Fill
        radius: 8.0
        press_feedback: false
        a11y_is_switch: false
        a11y_is_tab: false
    }
}

#[derive(Script, ScriptHook)]
#[repr(C)]
pub struct DrawPress {
    #[deref]
    draw_super: DrawQuad,
    #[live]
    pub amount: f32,
    #[live]
    pub radius: f32,
}

#[derive(Script, ScriptHook, Widget)]
pub struct TouchPad {
    #[redraw]
    #[live]
    feedback: DrawPress,
    #[rust]
    fade: Option<(NextFrame, std::time::Instant)>,
    #[uid]
    uid: WidgetUid,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[live]
    pub pull_player: bool,
    #[live]
    pub swipe_tracks: bool,
    #[live]
    pub swipe_row: bool,
    #[live]
    pub long_press_menu: bool,
    #[live]
    pub press_feedback: bool,
    #[live]
    pub radius: f32,
    #[live]
    pub a11y_name: makepad_platform::ArcStringMut,
    #[live]
    pub a11y_is_switch: bool,
    #[live]
    pub a11y_is_tab: bool,
    #[rust]
    a11y_checked: bool,
    #[rust]
    a11y_selected: bool,
    #[rust]
    axis: Axis,
    #[area]
    #[redraw]
    #[rust]
    area: Area,
    #[rust]
    origin: Option<(f64, f64)>,
    #[rust]
    active_digit: Option<DigitId>,
    #[rust]
    claimed: bool,
    #[rust]
    travel: f64,
    #[rust]
    velocity: VelocityTracker,
}

impl TouchPad {
    pub fn set_press_feedback(&mut self, cx: &mut Cx, enabled: bool) {
        self.press_feedback = enabled;
        if !enabled && self.feedback.amount > 0.0 {
            self.feedback.amount = 0.0;
            self.fade = None;
            self.area.redraw(cx);
        }
    }

    pub fn set_switch_state(&mut self, checked: bool) {
        self.a11y_is_switch = true;
        self.a11y_checked = checked;
    }

    pub fn set_selected_state(&mut self, selected: bool) {
        self.a11y_selected = selected;
    }

    fn stand_down(&mut self, cx: &mut Cx) {
        self.origin = None;
        self.active_digit = None;
        self.axis = Axis::Pending;
        self.travel = 0.0;
        self.claimed = false;
        self.velocity.reset();
        self.fade = None;
        if self.feedback.amount > 0.0 {
            self.feedback.amount = 0.0;
            self.area.redraw(cx);
        }
    }

    fn cancel_active_gesture(&mut self, cx: &mut Cx) {
        let prev_axis = self.axis;
        let was_claimed = self.claimed;
        self.stand_down(cx);
        if was_claimed {
            match prev_axis {
                Axis::Vertical if self.pull_player => {
                    cx.widget_action(self.uid, TouchAction::Release { dy: 0, vy: 0.0 });
                }
                Axis::Horizontal if self.swipe_tracks => {
                    cx.widget_action(self.uid, TouchAction::DropX { dx: 0, vx: 0.0 });
                }
                _ => {}
            }
        }
    }
}

impl TouchPadRef {
    pub fn set_press_feedback(&self, cx: &mut Cx, enabled: bool) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set_press_feedback(cx, enabled);
        }
    }

    pub fn set_switch_state(&self, checked: bool) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set_switch_state(checked);
        }
    }

    pub fn set_selected_state(&self, selected: bool) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set_selected_state(selected);
        }
    }
}

impl Widget for TouchPad {
    fn semantics(&self, _cx: &Cx, node: &mut makepad_platform::a11y_tree::Node) {
        use makepad_platform::a11y_tree::{Actions, Role, States, Toggle};
        let name: &str = self.a11y_name.as_ref();
        if self.a11y_is_switch {
            node.role = Role::Switch;
            node.toggle = if self.a11y_checked {
                Toggle::On
            } else {
                Toggle::Off
            };
            node.actions = Actions::PRESS | Actions::TOGGLE;
            node.states = States::FOCUSABLE;
        } else if self.a11y_is_tab {
            node.role = Role::Tab;
            node.actions = Actions::PRESS | Actions::SELECT;
            node.states = States::FOCUSABLE | States::SELECTABLE;
            if self.a11y_selected {
                node.states.insert(States::SELECTED);
            }
        } else {
            node.role = Role::Button;
            node.actions = Actions::PRESS;
            node.states = States::FOCUSABLE;
        }
        if !name.is_empty() {
            makepad_platform::a11y::set_string(&mut node.name, name);
        }
    }

    fn handle_action(
        &mut self,
        cx: &mut Cx,
        action: &makepad_platform::a11y_tree::ActionRequest,
        _scope: &mut Scope,
    ) -> makepad_platform::a11y_tree::ActionResult {
        use makepad_platform::a11y_tree::{ActionResult, Actions};
        let accepted = action.action == Actions::PRESS
            || (self.a11y_is_switch && action.action == Actions::TOGGLE)
            || (self.a11y_is_tab && action.action == Actions::SELECT);
        if accepted {
            cx.widget_action(self.uid, TouchAction::Tap);
            return ActionResult::Handled;
        }
        ActionResult::Unhandled
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _scope: &mut Scope) {
        if let (Event::NextFrame(ne), Some((frame, start))) = (event, &self.fade) {
            if ne.set.contains(frame) {
                let t = (start.elapsed().as_secs_f32() / 0.16).min(1.0);
                self.feedback.amount = (1.0 - t).powi(2);
                self.fade = (t < 1.0).then(|| (cx.new_next_frame(), *start));
                self.area.redraw(cx);
            }
        }

        if let Event::FingerCancel(ce) = event {
            if self.active_digit == Some(ce.digit_id)
                && cx.fingers.press_taken_away(ce.digit_id)
            {
                self.cancel_active_gesture(cx);
                return;
            }
        }

        let reduce_motion = render_snapshot().read().reduce_motion;

        match event.hits(cx, self.area) {
            Hit::FingerDown(fe) => {
                if self.active_digit.is_some() || self.origin.is_some() {
                    return;
                }
                if self.pull_player {
                    cx.claim_finger_drag(fe.digit_id);
                }
                self.fade = None;
                let size = self.area.rect(cx).size;
                if self.press_feedback
                    && !self.pull_player
                    && size.x.is_finite()
                    && size.y.is_finite()
                    && size.x >= 24.0
                    && size.y >= 24.0
                    && size.y < 240.0
                {
                    self.feedback.amount = 1.0;
                    self.area.redraw(cx);
                }
                self.axis = Axis::Pending;
                self.origin = Some((fe.abs.x, fe.abs.y));
                self.active_digit = Some(fe.digit_id);
                self.claimed = false;
                self.travel = 0.0;
                self.velocity.reset();
                self.velocity.push(fe.abs.x, fe.abs.y, fe.time);
            }
            Hit::FingerMove(fe) => {
                if self.active_digit.is_some_and(|d| d != fe.digit_id) {
                    return;
                }
                if cx.fingers.press_taken_away(fe.digit_id) {
                    self.cancel_active_gesture(cx);
                    return;
                }
                let Some((x, y)) = self.origin else {
                    return;
                };
                self.velocity.push(fe.abs.x, fe.abs.y, fe.time);
                let (dx, dy) = (fe.abs.x - x, fe.abs.y - y);
                self.travel = self.travel.max(dx.hypot(dy));
                if self.travel > 12.0 && self.feedback.amount > 0.0 {
                    self.feedback.amount = 0.0;
                    self.area.redraw(cx);
                }

                let directional = self.pull_player || self.swipe_tracks || self.swipe_row;
                if directional && !reduce_motion {
                    let prev_axis = self.axis;
                    self.axis.update(dx, dy);
                    if prev_axis == Axis::Pending && self.axis != Axis::Pending {
                        let should_claim = match self.axis {
                            Axis::Vertical => self.pull_player,
                            // Track rows (`swipe_row`) only claim leftward swipes so rightward
                            // drags anywhere across a list trigger iOS swipe-back without friction.
                            Axis::Horizontal => self.swipe_tracks || (self.swipe_row && dx < 0.0),
                            Axis::Pending => false,
                        };
                        if should_claim {
                            if !cx.claim_finger_gesture(fe.digit_id, self.area) {
                                self.stand_down(cx);
                                return;
                            }
                            self.claimed = true;
                        }
                    }
                    if self.axis == Axis::Vertical && self.pull_player {
                        cx.widget_action(
                            self.uid,
                            TouchAction::Pull {
                                dy: dy.round() as i32,
                                vy: self.velocity.vy(),
                            },
                        );
                    } else if self.axis == Axis::Horizontal && self.swipe_tracks {
                        cx.widget_action(
                            self.uid,
                            TouchAction::DragX {
                                dx: dx.round() as i32,
                                vx: self.velocity.vx(),
                            },
                        );
                    }
                }
            }
            Hit::FingerLongPress(fe) => {
                if self.active_digit.is_some_and(|d| d != fe.digit_id) {
                    return;
                }
                if self.long_press_menu
                    && self.origin.is_some()
                    && self.travel <= 12.0
                    && !cx.fingers.press_taken_away(fe.digit_id)
                {
                    self.stand_down(cx);
                    cx.widget_action(self.uid, TouchAction::LongPress);
                }
            }
            Hit::FingerUp(fe) => {
                if self.active_digit.is_some_and(|d| d != fe.digit_id) {
                    return;
                }
                let cancelled = fe.cancelled || fe.is_sweep || cx.fingers.press_taken_away(fe.digit_id);
                if self.feedback.amount > 0.0 {
                    if cancelled || reduce_motion {
                        self.feedback.amount = 0.0;
                        self.fade = None;
                    } else {
                        self.fade = Some((cx.new_next_frame(), std::time::Instant::now()));
                    }
                    self.area.redraw(cx);
                }
                if cancelled {
                    self.cancel_active_gesture(cx);
                    return;
                }
                let Some((x, y)) = self.origin.take() else {
                    self.active_digit = None;
                    return;
                };
                self.velocity.push(fe.abs.x, fe.abs.y, fe.time);
                let (vx, vy) = self.velocity.velocity();
                let dx = fe.abs.x - x;
                let dy = fe.abs.y - y;
                let axis = self.axis;
                let was_claimed = self.claimed;
                let travel = self.travel.max(dx.hypot(dy));
                self.active_digit = None;
                self.axis = Axis::Pending;
                self.travel = 0.0;
                self.claimed = false;
                self.velocity.reset();

                let action = match axis {
                    Axis::Vertical if self.pull_player && (was_claimed || !reduce_motion) => {
                        TouchAction::Release {
                            dy: dy.round() as i32,
                            vy,
                        }
                    }
                    Axis::Horizontal if self.swipe_tracks && (was_claimed || !reduce_motion) => {
                        let drop_dx = if dx.abs() > dy.abs() * 1.5 {
                            dx.round() as i32
                        } else {
                            0
                        };
                        TouchAction::DropX {
                            dx: drop_dx,
                            vx: if drop_dx != 0 { vx } else { 0.0 },
                        }
                    }
                    Axis::Horizontal if !self.swipe_row && dx.abs() <= dy.abs() * 1.5 => {
                        TouchAction::None
                    }
                    Axis::Horizontal if self.swipe_row && !self.swipe_tracks && dx > 0.0 => {
                        TouchAction::None
                    }
                    _ => {
                        let classified = classify_motion(dx, dy, travel, fe.is_over);
                        if classified == Contact::Tap && !fe.was_tap() {
                            TouchAction::None
                        } else {
                            TouchAction::from_contact(classified)
                        }
                    }
                };
                if action != TouchAction::None {
                    cx.widget_action(self.uid, action);
                }
            }
            _ => {}
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        cx.begin_turtle(walk, self.layout);
        if self.press_feedback && !self.pull_player && self.feedback.amount > 0.0 {
            let rect = cx.turtle().rect();
            if rect.pos.x.is_finite()
                && rect.pos.y.is_finite()
                && rect.size.x.is_finite()
                && rect.size.y.is_finite()
                && rect.size.x >= 1.0
                && rect.size.y >= 1.0
                && rect.size.y < 240.0
            {
                let max_r = (rect.size.x.min(rect.size.y) as f32) * 0.5;
                let desired_r = if self.radius >= 0.0 { self.radius } else { 8.0 };
                self.feedback.radius = desired_r.min(max_r);
                self.feedback.draw_abs(cx, rect);
            }
        }
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touch_action_round_trips_contact_and_preserves_velocity() {
        let drop = TouchAction::DropX { dx: -72, vx: -640.0 };
        assert_eq!(drop.as_contact(), Contact::DropX(-72));
        assert_eq!(drop.velocity(), (-640.0, 0.0));

        let release = TouchAction::Release { dy: 96, vy: 510.0 };
        assert_eq!(release.as_contact(), Contact::Release(96));
        assert_eq!(release.velocity(), (0.0, 510.0));

        for c in [
            Contact::None,
            Contact::Tap,
            Contact::LongPress,
            Contact::Left,
            Contact::Right,
            Contact::Up,
            Contact::Down,
        ] {
            assert_eq!(TouchAction::from_contact(c).as_contact(), c);
        }
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn pull_player_touch_pad_always_emits_release_on_cancel_or_sweep() {
        let _guard = crate::state::snapshot_test_guard();
        render_snapshot().write().reduce_motion = false;
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        let mut pad = cx.with_vm(|vm| {
            makepad_widgets::script_mod(vm);
            super::script_mod(vm);
            let value = script_eval!(vm, { mod.widgets.TouchPad{ pull_player: true } });
            TouchPad::script_from_value(vm, value)
        });
        let uid = pad.uid;
        pad.origin = Some((100.0, 700.0));
        pad.axis = Axis::Vertical;
        pad.claimed = true;

        let actions = cx.capture_actions(|cx| {
            pad.cancel_active_gesture(cx);
        });
        let emitted: TouchAction = actions.find_widget_action_cast(uid);
        assert_eq!(emitted, TouchAction::Release { dy: 0, vy: 0.0 });
        assert!(!pad.claimed);
        assert_eq!(pad.axis, Axis::Pending);
        assert!(pad.origin.is_none());
    }
}
