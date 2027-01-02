//! Interactive iOS-style horizontal navigation container (`RouteStage`) with
//! left-edge (and full-width) swipe-back, Android predictive back, `-28%` parallax,
//! dimming scrim, opaque backing, and an 18dp GPU drop shadow.

use crate::gestures::VelocityTracker;
use crate::motion::{
    RouteSlideKind, RouteSlideMotion, BACK_EDGE_ZONE_DP, ROUTE_EDGE_SHADOW_WIDTH,
    ROUTE_STALE_RELEASE_SECS,
};
use crate::state::render_snapshot;
use makepad_widgets::event::{
    BackGestureEvent, BackGestureState, DigitDevice, FingerCancelEvent, TouchPoint, TouchState,
    TouchUpdateEvent,
};
use makepad_widgets::*;
use std::cell::Cell;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    set_type_default() do #(DrawRouteTint::script_shader(vm)){
        ..mod.draw.DrawQuad
        color: #x00000000
        pixel: fn() {
            return vec4(self.color.rgb * self.color.a, self.color.a)
        }
    }

    set_type_default() do #(DrawEdgeShadow::script_shader(vm)){
        ..mod.draw.DrawQuad
        alpha: 0.0
        vertex: fn() {
            let p = self.geom.pos * self.rect_size + self.rect_pos
            self.pos = self.geom.pos
            self.world = self.draw_list.view_transform * vec4(
                p.x
                p.y
                self.draw_depth + self.draw_call.zbias
                1.0
            )
            self.vertex_pos = self.draw_pass.camera_projection * (self.draw_pass.camera_view * self.world)
        }
        pixel: fn() {
            let x = clamp(self.pos.x, 0.0, 1.0)
            let a = self.alpha * x * x * x
            return vec4(0.0, 0.0, 0.0, a)
        }
    }

    mod.widgets.RouteStageBase = #(RouteStage::register_widget(vm))
    mod.widgets.RouteStage = set_type_default() do mod.widgets.RouteStageBase{
        width: Fill
        height: Fill
        flow: Overlay
        clip_x: true
        clip_y: true
        edge_zone_dp: 0.0
        allow_full_width_swipe: true
    }
}

#[derive(Script, ScriptHook)]
#[repr(C)]
pub struct DrawRouteTint {
    #[deref]
    draw_super: DrawQuad,
    #[live]
    pub color: Vec4f,
}

#[derive(Script, ScriptHook)]
#[repr(C)]
pub struct DrawEdgeShadow {
    #[deref]
    draw_super: DrawQuad,
    #[live]
    pub alpha: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RouteStageAction {
    #[default]
    None,
    /// User started interactively dragging the active page to the right.
    InteractiveBackStarted { under_page: Option<LiveId> },
    /// Interactive back gesture was cancelled and the active page snapped back to rest.
    InteractiveBackCancelled,
    /// Interactive back gesture committed and finished sliding off the right edge.
    InteractiveBackCommitted { intra_page: bool },
    /// A non-interactive animated route transition (`Push`, `Pop`, or `IntraPopReveal`) completed.
    TransitionFinished,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SwipeDecision {
    Pending,
    Claim,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SwipeBackPolicy {
    edge_zone_dp: f64,
    allow_full_width_swipe: bool,
    edge_min_dx: f64,
    edge_claim_ratio: f64,
    edge_cancel_ratio: f64,
    full_min_dx: f64,
    full_claim_ratio: f64,
    full_early_cancel_dy: Option<f64>,
}

impl SwipeBackPolicy {
    /// Restores soft iOS swipe-back geometry & thresholds from `9e518eb`.
    #[allow(dead_code)]
    const IOS: Self = Self {
        edge_zone_dp: 52.0,
        allow_full_width_swipe: true,
        edge_min_dx: 6.0,
        edge_claim_ratio: 1.25,
        edge_cancel_ratio: 1.25,
        full_min_dx: 12.0,
        full_claim_ratio: 1.6,
        full_early_cancel_dy: None,
    };

    /// Android uses system predictive `Event::BackGesture` + narrow 28dp left edge;
    /// full-width touch swipe is disabled so diagonal scrolling is never hijacked.
    #[allow(dead_code)]
    const ANDROID: Self = Self {
        edge_zone_dp: 28.0,
        allow_full_width_swipe: false,
        edge_min_dx: 10.0,
        edge_claim_ratio: 1.5,
        edge_cancel_ratio: 1.15,
        full_min_dx: 24.0,
        full_claim_ratio: 2.2,
        full_early_cancel_dy: Some(10.0),
    };

    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    const DESKTOP_TEST: Self = Self {
        allow_full_width_swipe: true,
        ..Self::ANDROID
    };

    const fn platform() -> Self {
        #[cfg(target_os = "ios")]
        {
            Self::IOS
        }
        #[cfg(target_os = "android")]
        {
            Self::ANDROID
        }
        #[cfg(not(any(target_os = "ios", target_os = "android")))]
        {
            Self::DESKTOP_TEST
        }
    }

    fn should_cancel_edge(self, delta: Vec2d) -> bool {
        (delta.y.abs() >= 10.0 && delta.y.abs() > delta.x.abs() * self.edge_cancel_ratio)
            || delta.x <= -8.0
    }

    fn should_claim_edge(self, delta: Vec2d) -> bool {
        delta.x >= self.edge_min_dx && delta.x >= delta.y.abs() * self.edge_claim_ratio
    }

    fn evaluate_full_width(self, delta: Vec2d) -> SwipeDecision {
        if self
            .full_early_cancel_dy
            .is_some_and(|max_dy| delta.y.abs() >= max_dy)
            || (self.full_early_cancel_dy.is_some() && delta.x <= -8.0)
        {
            return SwipeDecision::Cancel;
        }
        if delta.length() < self.full_min_dx {
            return SwipeDecision::Pending;
        }
        if delta.x >= self.full_min_dx && delta.x >= delta.y.abs() * self.full_claim_ratio {
            SwipeDecision::Claim
        } else {
            SwipeDecision::Cancel
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct SwipeCandidate {
    uid: u64,
    start_abs: Vec2d,
    from_edge: bool,
}

#[derive(Clone, Debug)]
enum DragDriver {
    Touch {
        uid: u64,
        origin_x: f64,
        velocity: VelocityTracker,
        last_move_time: f64,
    },
    BackGesture {
        velocity: VelocityTracker,
    },
}

#[cfg(test)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct DebugGpuState {
    pub under_recording_gen: u64,
    pub under_uniforms_gen: u64,
    pub under_tx: f32,
    pub top_recording_gen: u64,
    pub top_uniforms_gen: u64,
    pub top_tx: f32,
    pub hard_clip: Option<Rect>,
}

struct StageGpuLayers {
    clip_list: DrawList2d,
    under_list: DrawList2d,
    scrim_list: DrawList2d,
    top_list: DrawList2d,
}

impl StageGpuLayers {
    fn new(cx: &mut Cx) -> Self {
        Self {
            clip_list: DrawList2d::new(cx),
            under_list: DrawList2d::new(cx),
            scrim_list: DrawList2d::new(cx),
            top_list: DrawList2d::new(cx),
        }
    }
}

#[derive(Clone, Debug)]
struct ActiveStageTransition {
    motion: RouteSlideMotion,
    top_page: LiveId,
    under_page: Option<LiveId>,
    /// True during interactive back transitions whose state change commits when the slide finishes.
    defer_commit_action: bool,
    drag_driver: Option<DragDriver>,
    next_frame: NextFrame,
    last_time: Option<f64>,
    layers_recorded: bool,
    recorded_rect: Rect,
}

fn translate_x_mat(dx: f64) -> Mat4f {
    let mut m = Mat4f::identity();
    m.v[12] = dx as f32;
    m
}

fn gpu_params(motion: &RouteSlideMotion, has_under: bool, width: f64) -> (f64, f64, f32, f32) {
    match motion.kind {
        RouteSlideKind::IntraPopReveal => (
            0.0,
            motion.top_offset_x(width),
            motion.under_scrim_alpha(),
            0.0,
        ),
        RouteSlideKind::Push | RouteSlideKind::Pop => {
            let under_x = if has_under {
                motion.under_offset_x(width)
            } else {
                0.0
            };
            let top_x = motion.top_offset_x(width);
            let scrim_a = if has_under {
                motion.under_scrim_alpha()
            } else {
                0.0
            };
            let shadow_a = if top_x > 0.5 && top_x < width + ROUTE_EDGE_SHADOW_WIDTH {
                motion.edge_shadow_alpha()
            } else {
                0.0
            };
            (under_x, top_x, scrim_a, shadow_a)
        }
    }
}

fn transition_target_page(tr: &ActiveStageTransition) -> Option<LiveId> {
    if tr.motion.is_dragging() {
        return None;
    }
    match tr.motion.kind {
        RouteSlideKind::Push | RouteSlideKind::IntraPopReveal => Some(tr.top_page),
        RouteSlideKind::Pop => tr.under_page,
    }
}

fn child_in_view(view: &View, id: LiveId) -> Option<WidgetRef> {
    view.children
        .iter()
        .find(|(cid, _)| *cid == id)
        .map(|(_, w)| w.clone())
}

#[derive(Script, ScriptHook, WidgetRef, WidgetSet, WidgetRegister)]
pub struct RouteStage {
    #[source]
    source: ScriptObjectRef,
    #[deref]
    view: View,
    #[live]
    draw_bg_fill: DrawRouteTint,
    #[live]
    draw_tint: DrawRouteTint,
    #[live]
    draw_shadow: DrawEdgeShadow,
    #[live(0.0)]
    pub edge_zone_dp: f64,
    #[live(true)]
    pub allow_full_width_swipe: bool,
    #[rust]
    gpu_layers: Option<StageGpuLayers>,
    #[rust]
    stage_area: Area,
    #[rust]
    last_rect: Rect,
    #[rust]
    active_page: Option<LiveId>,
    #[rust]
    back_enabled: bool,
    #[rust]
    back_preview_page: Option<LiveId>,
    #[rust]
    input_blocked: bool,
    #[rust]
    candidate: Option<SwipeCandidate>,
    #[rust]
    transition: Option<ActiveStageTransition>,
}

impl RouteStage {
    fn stage_rect(&self, cx: &Cx) -> Rect {
        let r = self.view.area().rect(cx);
        if r.size.x > 1.0 && r.size.y > 1.0 {
            return r;
        }
        let s = self.stage_area.rect(cx);
        if s.size.x > 1.0 && s.size.y > 1.0 {
            return s;
        }
        self.last_rect
    }

    fn stage_width(&self, cx: &Cx) -> f64 {
        self.stage_rect(cx).size.x
    }

    fn effective_edge_zone_dp(&self) -> f64 {
        if self.edge_zone_dp > 0.0 {
            self.edge_zone_dp
        } else {
            BACK_EDGE_ZONE_DP
        }
    }

    fn full_width_swipe_enabled(&self) -> bool {
        SwipeBackPolicy::platform().allow_full_width_swipe && self.allow_full_width_swipe
    }

    fn child_widget(&self, id: LiveId) -> Option<WidgetRef> {
        self.view
            .children
            .iter()
            .find(|(cid, _)| *cid == id)
            .map(|(_, w)| w.clone())
    }

    fn set_child_visible(&self, cx: &mut Cx, id: LiveId, visible: bool) {
        if let Some(child) = self.child_widget(id) {
            child.set_visible(cx, visible);
        }
    }

    #[cfg(test)]
    pub(crate) fn debug_state_for_test(
        &self,
        cx: &Cx,
    ) -> (bool, bool, Option<LiveId>, Option<LiveId>, Rect) {
        (
            self.back_enabled,
            self.input_blocked,
            self.active_page,
            self.back_preview_page,
            self.stage_rect(cx),
        )
    }

    #[cfg(test)]
    pub(crate) fn active_next_frame_for_test(&self) -> Option<NextFrame> {
        self.transition.as_ref().map(|tr| tr.next_frame)
    }

    #[cfg(test)]
    pub(crate) fn debug_gpu_state_for_test(&self, cx: &Cx) -> Option<DebugGpuState> {
        let layers = self.gpu_layers.as_ref()?;
        let under = &cx.draw_lists[layers.under_list.id()];
        let top = &cx.draw_lists[layers.top_list.id()];
        let clip = &cx.draw_lists[layers.clip_list.id()];
        Some(DebugGpuState {
            under_recording_gen: under.recording_gen,
            under_uniforms_gen: under.uniforms_gen,
            under_tx: under.draw_list_uniforms.view_transform.v[12],
            top_recording_gen: top.recording_gen,
            top_uniforms_gen: top.uniforms_gen,
            top_tx: top.draw_list_uniforms.view_transform.v[12],
            hard_clip: clip.hard_clip,
        })
    }

    fn reset_gpu_layers(&self, cx: &mut Cx) {
        if let Some(layers) = self.gpu_layers.as_ref() {
            let id = Mat4f::identity();
            layers.under_list.set_view_transform(cx, &id);
            layers.top_list.set_view_transform(cx, &id);
            layers.scrim_list.set_view_transform(cx, &id);
            layers.clip_list.set_view_transform_self_only(cx, &id);
            layers.clip_list.set_hard_clip(cx, None);
        }
    }

    fn apply_gpu_uniforms(&mut self, cx: &mut Cx) {
        let (Some(tr), Some(layers)) = (self.transition.as_ref(), self.gpu_layers.as_ref()) else {
            return;
        };
        let width = tr.recorded_rect.size.x.max(1.0);
        let (under_x, top_x, scrim_a, shadow_a) =
            gpu_params(&tr.motion, tr.under_page.is_some(), width);
        layers
            .under_list
            .set_view_transform(cx, &translate_x_mat(under_x));
        layers
            .top_list
            .set_view_transform(cx, &translate_x_mat(top_x));
        self.draw_tint
            .draw_vars
            .set_instance_on_area(cx, live_id!(color), &[0.0, 0.0, 0.0, scrim_a]);
        if tr.motion.kind != RouteSlideKind::IntraPopReveal {
            self.draw_shadow
                .draw_vars
                .set_instance_on_area(cx, live_id!(alpha), &[shadow_a]);
        }
    }

    fn apply_gpu_frame(&mut self, cx: &mut Cx) {
        let ready = self
            .transition
            .as_ref()
            .is_some_and(|tr| tr.layers_recorded);
        if !ready || self.gpu_layers.is_none() {
            self.redraw(cx);
            return;
        }
        self.apply_gpu_uniforms(cx);
        let pass_id = self
            .gpu_layers
            .as_ref()
            .and_then(|l| cx.draw_lists[l.clip_list.id()].draw_pass_id);
        if let Some(pass_id) = pass_id {
            cx.repaint_pass(pass_id);
        } else {
            self.redraw(cx);
        }
    }

    fn is_dragging(&self) -> bool {
        self.transition
            .as_ref()
            .is_some_and(|t| t.drag_driver.is_some() && t.motion.is_dragging())
    }

    fn begin_interactive_drag(&mut self, cx: &mut Cx, driver: DragDriver) {
        let Some(top_page) = self.active_page else {
            return;
        };
        let under_page = self.back_preview_page.filter(|&id| id != top_page);
        let reduce_motion = render_snapshot().read().reduce_motion;
        self.candidate = None;

        self.set_child_visible(cx, top_page, true);
        if let Some(under) = under_page {
            self.set_child_visible(cx, under, true);
        }

        self.reset_gpu_layers(cx);
        self.transition = Some(ActiveStageTransition {
            motion: RouteSlideMotion::start_drag(reduce_motion),
            top_page,
            under_page,
            defer_commit_action: true,
            drag_driver: Some(driver),
            next_frame: NextFrame::default(),
            last_time: None,
            layers_recorded: false,
            recorded_rect: Rect::default(),
        });
        cx.widget_action(
            self.view.widget_uid(),
            RouteStageAction::InteractiveBackStarted { under_page },
        );
        self.redraw(cx);
    }

    fn release_interactive_drag(&mut self, cx: &mut Cx, vx_px_s: f64, explicit_commit: Option<bool>) {
        let width = self.stage_width(cx).max(1.0);
        let reduce_motion = render_snapshot().read().reduce_motion;
        let Some(tr) = self.transition.as_mut() else {
            return;
        };
        tr.drag_driver = None;
        let commit = match explicit_commit {
            Some(c) => {
                let vel_norm = (vx_px_s / width).clamp(-20.0, 20.0);
                tr.motion.release_with_decision(c, vel_norm, reduce_motion);
                c
            }
            None => tr.motion.release(vx_px_s, width, reduce_motion),
        };
        if tr.motion.is_finished() {
            let _ = commit;
            self.finish_transition_now(cx);
        } else {
            tr.last_time = None;
            tr.next_frame = cx.new_next_frame();
            self.apply_gpu_frame(cx);
        }
    }

    fn finish_transition_now(&mut self, cx: &mut Cx) {
        self.finish_transition_inner(cx, true);
    }

    fn finish_transition_inner(&mut self, cx: &mut Cx, emit_finished: bool) {
        let Some(tr) = self.transition.take() else {
            return;
        };
        self.candidate = None;
        self.reset_gpu_layers(cx);

        if tr.defer_commit_action {
            let committed = tr.motion.is_committed_pop();
            if committed && emit_finished {
                let intra_page = tr.under_page.is_none();
                if let Some(under) = tr.under_page {
                    self.set_child_visible(cx, tr.top_page, false);
                    self.set_child_visible(cx, under, true);
                    self.active_page = Some(under);
                } else {
                    self.set_child_visible(cx, tr.top_page, true);
                }
                cx.widget_action(
                    self.view.widget_uid(),
                    RouteStageAction::InteractiveBackCommitted { intra_page },
                );
            } else {
                if let Some(under) = tr.under_page {
                    self.set_child_visible(cx, under, false);
                }
                self.set_child_visible(cx, tr.top_page, true);
                if emit_finished {
                    cx.widget_action(
                        self.view.widget_uid(),
                        RouteStageAction::InteractiveBackCancelled,
                    );
                }
            }
            self.redraw(cx);
            return;
        }

        match tr.motion.kind {
            RouteSlideKind::Push => {
                if let Some(under) = tr.under_page {
                    self.set_child_visible(cx, under, false);
                }
                self.set_child_visible(cx, tr.top_page, true);
                self.active_page = Some(tr.top_page);
            }
            RouteSlideKind::Pop => {
                if let Some(under) = tr.under_page {
                    self.set_child_visible(cx, tr.top_page, false);
                    self.set_child_visible(cx, under, true);
                    self.active_page = Some(under);
                } else {
                    self.set_child_visible(cx, tr.top_page, true);
                }
            }
            RouteSlideKind::IntraPopReveal => {
                self.set_child_visible(cx, tr.top_page, true);
                self.active_page = Some(tr.top_page);
            }
        }
        if emit_finished {
            cx.widget_action(
                self.view.widget_uid(),
                RouteStageAction::TransitionFinished,
            );
        }
        self.redraw(cx);
    }

    fn start_push(
        &mut self,
        cx: &mut Cx,
        incoming: LiveId,
        outgoing: Option<LiveId>,
        reduce_motion: bool,
    ) {
        self.finish_transition_inner(cx, false);
        self.active_page = Some(incoming);
        let under = outgoing.filter(|&id| id != incoming);
        let width = self.stage_width(cx);
        if reduce_motion || width <= 1.0 {
            if let Some(u) = under {
                self.set_child_visible(cx, u, false);
            }
            self.set_child_visible(cx, incoming, true);
            self.redraw(cx);
            return;
        }
        if let Some(u) = under {
            self.set_child_visible(cx, u, true);
        }
        self.set_child_visible(cx, incoming, true);
        self.transition = Some(ActiveStageTransition {
            motion: RouteSlideMotion::push(false),
            top_page: incoming,
            under_page: under,
            defer_commit_action: false,
            drag_driver: None,
            next_frame: cx.new_next_frame(),
            last_time: None,
            layers_recorded: false,
            recorded_rect: Rect::default(),
        });
        self.redraw(cx);
    }

    fn start_pop(
        &mut self,
        cx: &mut Cx,
        outgoing: LiveId,
        incoming: Option<LiveId>,
        reduce_motion: bool,
    ) {
        self.finish_transition_inner(cx, false);
        let under = incoming.filter(|&id| id != outgoing);
        if let Some(u) = under {
            self.active_page = Some(u);
        } else {
            self.active_page = Some(outgoing);
        }
        let width = self.stage_width(cx);
        if reduce_motion || width <= 1.0 {
            if let Some(u) = under {
                self.set_child_visible(cx, outgoing, false);
                self.set_child_visible(cx, u, true);
            } else {
                self.set_child_visible(cx, outgoing, true);
            }
            self.redraw(cx);
            return;
        }
        if let Some(u) = under {
            self.set_child_visible(cx, u, true);
        }
        self.set_child_visible(cx, outgoing, true);
        self.transition = Some(ActiveStageTransition {
            motion: RouteSlideMotion::pop(false),
            top_page: outgoing,
            under_page: under,
            defer_commit_action: false,
            drag_driver: None,
            next_frame: cx.new_next_frame(),
            last_time: None,
            layers_recorded: false,
            recorded_rect: Rect::default(),
        });
        self.redraw(cx);
    }

    fn start_intra_pop_reveal(&mut self, cx: &mut Cx, page: LiveId, reduce_motion: bool) {
        self.finish_transition_inner(cx, false);
        self.active_page = Some(page);
        let width = self.stage_width(cx);
        self.set_child_visible(cx, page, true);
        if reduce_motion || width <= 1.0 {
            self.redraw(cx);
            return;
        }
        self.transition = Some(ActiveStageTransition {
            motion: RouteSlideMotion::intra_pop_reveal(false),
            top_page: page,
            under_page: None,
            defer_commit_action: false,
            drag_driver: None,
            next_frame: cx.new_next_frame(),
            last_time: None,
            layers_recorded: false,
            recorded_rect: Rect::default(),
        });
        self.redraw(cx);
    }

    fn step_animation(&mut self, cx: &mut Cx, event: &Event) {
        let Some(tr) = self.transition.as_mut() else {
            return;
        };
        if tr.drag_driver.is_some() {
            return;
        }
        let Some(ne) = tr.next_frame.is_event(event) else {
            return;
        };
        let dt = match tr.last_time {
            Some(prev) => (ne.time - prev).clamp(0.0, 0.05),
            None => 0.0,
        };
        tr.last_time = Some(ne.time);
        let width = self.stage_width(cx).max(1.0);
        let Some(tr) = self.transition.as_mut() else {
            return;
        };
        if tr.motion.advance(dt, width) {
            tr.next_frame = cx.new_next_frame();
            self.apply_gpu_frame(cx);
        } else {
            self.finish_transition_now(cx);
        }
    }

    fn forward_to_active_or_view(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if event.requires_visibility()
            && let Some(tr) = &self.transition
        {
            // During a transition, block input while dragging; otherwise route only to the destination page.
            if let Some(target_id) = transition_target_page(tr)
                && let Some(target) = self.child_widget(target_id)
            {
                target.handle_event(cx, event, scope);
            }
            return;
        }
        self.view.handle_event(cx, event, scope);
    }

    fn claim_touch_drag(&mut self, cx: &mut Cx, e: &TouchUpdateEvent, touch: &TouchPoint, scope: &mut Scope) {
        cancel_touches(cx, e, &[touch], |cx, ce| {
            self.view.handle_event(cx, ce, scope);
        });
        cx.release_touch_captures(touch.uid);
        cx.set_key_focus(Area::Empty);
        cx.hide_text_ime();
        let mut velocity = VelocityTracker::new();
        velocity.push(touch.abs.x, touch.abs.y, touch.time);
        self.begin_interactive_drag(
            cx,
            DragDriver::Touch {
                uid: touch.uid,
                origin_x: touch.abs.x,
                velocity,
                last_move_time: touch.time,
            },
        );
    }

    fn handle_active_drag_touch(
        &mut self,
        cx: &mut Cx,
        e: &TouchUpdateEvent,
        uid: u64,
        scope: &mut Scope,
    ) {
        if e.touches
            .iter()
            .any(|t| t.uid != uid && matches!(t.state, TouchState::Stop | TouchState::Cancel))
        {
            let ended: Vec<&TouchPoint> = e
                .touches
                .iter()
                .filter(|t| t.uid != uid && matches!(t.state, TouchState::Stop | TouchState::Cancel))
                .collect();
            cancel_touches(cx, e, &ended, |cx, ce| {
                self.view.handle_event(cx, ce, scope);
            });
        }

        let width = self.stage_width(cx).max(1.0);
        match e.touches.iter().find(|t| t.uid == uid) {
            Some(touch) if matches!(touch.state, TouchState::Move) => {
                if let Some(tr) = self.transition.as_mut()
                    && let Some(DragDriver::Touch {
                        origin_x,
                        velocity,
                        last_move_time,
                        ..
                    }) = tr.drag_driver.as_mut()
                {
                    velocity.push(touch.abs.x, touch.abs.y, touch.time);
                    *last_move_time = touch.time;
                    tr.motion.drag(touch.abs.x - *origin_x, width);
                }
                self.apply_gpu_frame(cx);
            }
            // iOS re-sends stationary touches with their last move timestamp; ignore to keep velocity clean.
            Some(touch) if matches!(touch.state, TouchState::Stable) => {}
            Some(touch) if matches!(touch.state, TouchState::Stop) => {
                let vx = if let Some(tr) = self.transition.as_mut()
                    && let Some(DragDriver::Touch {
                        origin_x,
                        velocity,
                        last_move_time,
                        ..
                    }) = tr.drag_driver.as_mut()
                {
                    let paused = touch.time - *last_move_time > ROUTE_STALE_RELEASE_SECS;
                    if !paused {
                        velocity.push(touch.abs.x, touch.abs.y, touch.time);
                    }
                    tr.motion.drag(touch.abs.x - *origin_x, width);
                    if paused { 0.0 } else { velocity.vx() }
                } else {
                    0.0
                };
                self.release_interactive_drag(cx, vx, None);
            }
            _ => {
                self.release_interactive_drag(cx, 0.0, Some(false));
            }
        }
    }

    fn handle_candidate_touch(
        &mut self,
        cx: &mut Cx,
        event: &Event,
        e: &TouchUpdateEvent,
        scope: &mut Scope,
    ) {
        if self
            .transition
            .as_ref()
            .is_some_and(|tr| tr.drag_driver.is_none())
            && e.touches.iter().any(|t| matches!(t.state, TouchState::Start))
        {
            self.finish_transition_now(cx);
        }

        let [touch] = e.touches.as_slice() else {
            self.candidate = None;
            self.forward_to_active_or_view(cx, event, scope);
            return;
        };

        let rect = self.stage_rect(cx);
        let policy = SwipeBackPolicy::platform();
        let edge_zone = self.effective_edge_zone_dp();

        match touch.state {
            TouchState::Start => {
                self.candidate = None;
                if self.back_enabled
                    && self.active_page.is_some()
                    && self.transition.is_none()
                    && cx.sweep_lock_area().is_none()
                    && rect.pos.x.is_finite()
                    && rect.pos.y.is_finite()
                    && rect.size.x.is_finite()
                    && rect.size.y.is_finite()
                    && rect.size.x > 1.0
                    && rect.size.y > 1.0
                    && touch.abs.y >= rect.pos.y
                    && touch.abs.y <= rect.pos.y + rect.size.y
                {
                    let from_edge =
                        touch.abs.x >= rect.pos.x - 2.0 && touch.abs.x <= rect.pos.x + edge_zone;
                    let inside =
                        touch.abs.x >= rect.pos.x && touch.abs.x <= rect.pos.x + rect.size.x;
                    if from_edge || (self.full_width_swipe_enabled() && inside) {
                        self.candidate = Some(SwipeCandidate {
                            uid: touch.uid,
                            start_abs: touch.abs,
                            from_edge,
                        });
                    }
                }
                self.forward_to_active_or_view(cx, event, scope);
            }
            TouchState::Move | TouchState::Stable => {
                let Some(cand) = self.candidate else {
                    self.forward_to_active_or_view(cx, event, scope);
                    return;
                };
                if cand.uid != touch.uid || !self.back_enabled {
                    self.candidate = None;
                    self.forward_to_active_or_view(cx, event, scope);
                    return;
                }
                let delta = touch.abs - cand.start_abs;
                if cand.from_edge {
                    // Priority left-edge zone beats track-row horizontal swipes,
                    // while still yielding to sliders (`SeekBar`/`EqSlider`), sweep locks,
                    // vertical scrolling, or horizontal carousels.
                    // Never check `scroll_drag_owner(_, Vec2Index::Y)` here: Makepad's
                    // `ScrollBar` registers Y ownership on `FingerDown` before movement.
                    let digit_id = live_id_num!(touch, touch.uid).into();
                    if cx.fingers.is_drag_claimed(digit_id)
                        || cx.sweep_lock_area().is_some()
                        || cx.fingers.scroll_drag_owner(digit_id, Vec2Index::X).is_some()
                        || policy.should_cancel_edge(delta)
                    {
                        self.candidate = None;
                        self.forward_to_active_or_view(cx, event, scope);
                        return;
                    }
                    if policy.should_claim_edge(delta) {
                        self.claim_touch_drag(cx, e, touch, scope);
                        return;
                    }
                    self.forward_to_active_or_view(cx, event, scope);
                } else {
                    // Non-edge: let horizontal carousels, sliders, and vertical scrolls claim first.
                    if is_swipe_taken(cx, touch.uid) || cx.sweep_lock_area().is_some() {
                        self.candidate = None;
                        self.forward_to_active_or_view(cx, event, scope);
                        return;
                    }
                    if policy.evaluate_full_width(delta) == SwipeDecision::Cancel {
                        self.candidate = None;
                        self.forward_to_active_or_view(cx, event, scope);
                        return;
                    }
                    self.forward_to_active_or_view(cx, event, scope);
                    if is_swipe_taken(cx, touch.uid) || cx.sweep_lock_area().is_some() {
                        self.candidate = None;
                        return;
                    }
                    if policy.evaluate_full_width(delta) == SwipeDecision::Claim {
                        self.claim_touch_drag(cx, e, touch, scope);
                    }
                }
            }
            TouchState::Stop | TouchState::Cancel => {
                self.candidate = None;
                self.forward_to_active_or_view(cx, event, scope);
            }
        }
    }

    fn back_gesture_velocity(&self) -> f64 {
        self.transition
            .as_ref()
            .and_then(|tr| match &tr.drag_driver {
                Some(DragDriver::BackGesture { velocity }) => Some(velocity.vx()),
                _ => None,
            })
            .unwrap_or(0.0)
    }

    fn handle_back_gesture(&mut self, cx: &mut Cx, bg: &BackGestureEvent, active: bool) -> bool {
        match bg.state {
            BackGestureState::Start if bg.abs.is_some() && self.back_enabled => {
                if self.transition.is_some() {
                    self.finish_transition_now(cx);
                }
                if cx.sweep_lock_area().is_none() && self.active_page.is_some() {
                    cx.set_key_focus(Area::Empty);
                    cx.hide_text_ime();
                    self.begin_interactive_drag(
                        cx,
                        DragDriver::BackGesture {
                            velocity: VelocityTracker::new(),
                        },
                    );
                    return true;
                }
            }
            BackGestureState::Move if active => {
                let width = self.stage_width(cx).max(1.0);
                let dist = bg.progress * width;
                if let Some(tr) = self.transition.as_mut() {
                    if let Some(DragDriver::BackGesture { velocity }) = tr.drag_driver.as_mut() {
                        velocity.push(dist, 0.0, bg.time);
                    }
                    tr.motion.drag(dist, width);
                }
                self.apply_gpu_frame(cx);
                return true;
            }
            BackGestureState::Cancel if active => {
                let vx = self.back_gesture_velocity();
                self.release_interactive_drag(cx, vx, Some(false));
                return true;
            }
            _ => {}
        }
        false
    }
}

impl WidgetNode for RouteStage {
    fn widget_uid(&self) -> WidgetUid {
        self.view.widget_uid()
    }

    fn walk(&mut self, cx: &mut Cx) -> Walk {
        self.view.walk(cx)
    }

    fn area(&self) -> Area {
        let a = self.view.area();
        if a != Area::Empty {
            a
        } else {
            self.stage_area
        }
    }

    fn children(&self, visit: &mut dyn FnMut(LiveId, WidgetRef)) {
        self.view.children(visit);
    }

    fn find_widgets_from_point(&self, cx: &Cx, point: DVec2, found: &mut dyn FnMut(&WidgetRef)) {
        if let Some(tr) = &self.transition {
            if let Some(target_id) = transition_target_page(tr)
                && let Some(target) = self.child_widget(target_id)
            {
                target.find_widgets_from_point(cx, point, found);
            }
        } else {
            self.view.find_widgets_from_point(cx, point, found);
        }
    }

    fn redraw(&mut self, cx: &mut Cx) {
        self.stage_area.redraw(cx);
        self.view.redraw(cx);
    }
}

impl Widget for RouteStage {
    fn semantics(&self, cx: &Cx, node: &mut a11y_tree::Node) {
        self.view.semantics(cx, node);
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.step_animation(cx, event);

        if self.input_blocked {
            if self.is_dragging() {
                self.release_interactive_drag(cx, 0.0, Some(false));
            }
            self.candidate = None;
            self.forward_to_active_or_view(cx, event, scope);
            return;
        }

        let active_drag_uid = self.transition.as_ref().and_then(|tr| match tr.drag_driver {
            Some(DragDriver::Touch { uid, .. }) => Some(uid),
            _ => None,
        });
        let active_back_gesture = self
            .transition
            .as_ref()
            .is_some_and(|tr| matches!(tr.drag_driver, Some(DragDriver::BackGesture { .. })));

        match event {
            Event::TouchUpdate(e) if active_drag_uid.is_some() => {
                self.handle_active_drag_touch(cx, e, active_drag_uid.unwrap_or(0), scope);
                return;
            }
            Event::FingerCancel(fe) if active_drag_uid.is_some() => {
                let uid = active_drag_uid.unwrap_or(0);
                if fe.digit_id == live_id_num!(touch, uid).into() {
                    self.view.handle_event(cx, event, scope);
                    self.release_interactive_drag(cx, 0.0, Some(false));
                    return;
                }
            }
            Event::LongPress(_) if active_drag_uid.is_some() || active_back_gesture => {
                return;
            }
            Event::TouchUpdate(_) if active_back_gesture => {
                return;
            }
            Event::TouchUpdate(e) => {
                self.handle_candidate_touch(cx, event, e, scope);
                return;
            }
            Event::LongPress(_) => {
                self.candidate = None;
            }
            Event::FingerCancel(fe) => {
                if self
                    .candidate
                    .is_some_and(|c| fe.digit_id == live_id_num!(touch, c.uid).into())
                {
                    self.candidate = None;
                }
            }
            Event::BackGesture(bg) if self.handle_back_gesture(cx, bg, active_back_gesture) => {
                return;
            }
            Event::BackPressed { handled } if active_back_gesture && !handled.get() => {
                handled.set(true);
                let vx = self.back_gesture_velocity();
                self.release_interactive_drag(cx, vx, Some(true));
                return;
            }
            _ => {}
        }

        self.forward_to_active_or_view(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let Some((kind, top_page, under_page, prev_recorded, prev_rect, motion)) =
            self.transition.as_ref().map(|tr| {
                (
                    tr.motion.kind,
                    tr.top_page,
                    tr.under_page,
                    tr.layers_recorded,
                    tr.recorded_rect,
                    tr.motion.clone(),
                )
            })
        else {
            let step = self.view.draw_walk(cx, scope, walk);
            let r = self.view.area().rect(cx);
            if r.pos.x.is_finite()
                && r.pos.y.is_finite()
                && r.size.x.is_finite()
                && r.size.y.is_finite()
                && r.size.x > 1.0
                && r.size.y > 1.0
            {
                self.last_rect = r;
            }
            return step;
        };

        // Hardware scissor lives on `clip_list.set_hard_clip`; leave the outer turtle
        // unclipped so `DrawEdgeShadow` at `rect.pos.x - 18.0` is never clamped before GPU transform.
        let stage_layout = Layout {
            flow: Flow::Overlay,
            ..Layout::default()
        };
        cx.begin_turtle(walk, stage_layout);
        let rect = cx.turtle().rect();
        if !rect.pos.x.is_finite()
            || !rect.pos.y.is_finite()
            || !rect.size.x.is_finite()
            || !rect.size.y.is_finite()
            || rect.size.x <= 0.0
            || rect.size.y <= 0.0
        {
            cx.end_turtle_with_area(&mut self.stage_area);
            return DrawStep::done();
        }
        if rect.size.x > 1.0 && rect.size.y > 1.0 {
            self.last_rect = rect;
        }
        let width = rect.size.x.max(1.0);
        let height = rect.size.y.max(1.0);
        let stage_walk = Walk::fixed(width, height);
        let bg = render_snapshot().read().palette.bg_outer;
        let force_record = !prev_recorded || prev_rect != rect;
        let (_, _, scrim_a, shadow_a) = gpu_params(&motion, under_page.is_some(), width);

        let layers = self
            .gpu_layers
            .get_or_insert_with(|| StageGpuLayers::new(cx.cx));
        layers.clip_list.set_hard_clip(cx.cx, Some(rect));
        layers
            .clip_list
            .set_view_transform_self_only(cx.cx, &Mat4f::identity());

        let under_bg_rect = Rect {
            pos: dvec2(rect.pos.x - 2.0, rect.pos.y),
            size: dvec2(width + 4.0, height),
        };
        let shadow_rect = Rect {
            pos: dvec2(rect.pos.x - ROUTE_EDGE_SHADOW_WIDTH, rect.pos.y),
            size: dvec2(ROUTE_EDGE_SHADOW_WIDTH, height),
        };

        layers.clip_list.begin_always(cx);
        match kind {
            RouteSlideKind::IntraPopReveal => {
                if layers.under_list.begin_maybe(cx, force_record).is_redrawing() {
                    self.draw_bg_fill.color = bg;
                    self.draw_bg_fill.draw_abs(cx, rect);
                    layers.under_list.end(cx);
                }
                if layers.top_list.begin_maybe(cx, force_record).is_redrawing() {
                    self.draw_bg_fill.color = bg;
                    self.draw_bg_fill.draw_abs(cx, rect);
                    if let Some(top_widget) = child_in_view(&self.view, top_page) {
                        let _ =
                            top_widget.draw_walk(cx, scope, stage_walk.with_abs_pos(rect.pos));
                    }
                    layers.top_list.end(cx);
                }
                if layers.scrim_list.begin_maybe(cx, force_record).is_redrawing() {
                    self.draw_tint.color = vec4f(0.0, 0.0, 0.0, scrim_a);
                    self.draw_tint.draw_abs(cx, rect);
                    layers.scrim_list.end(cx);
                }
            }
            RouteSlideKind::Push | RouteSlideKind::Pop => {
                if layers.under_list.begin_maybe(cx, force_record).is_redrawing() {
                    self.draw_bg_fill.color = bg;
                    self.draw_bg_fill.draw_abs(cx, under_bg_rect);
                    if let Some(under_id) = under_page
                        && let Some(under_widget) = child_in_view(&self.view, under_id)
                    {
                        let suppress_a11y = kind == RouteSlideKind::Push || motion.is_dragging();
                        let prev_a11y = cx.cx.a11y.on;
                        if suppress_a11y {
                            cx.cx.a11y.on = false;
                        }
                        let _ =
                            under_widget.draw_walk(cx, scope, stage_walk.with_abs_pos(rect.pos));
                        cx.cx.a11y.on = prev_a11y;
                    }
                    layers.under_list.end(cx);
                }
                if layers.scrim_list.begin_maybe(cx, force_record).is_redrawing() {
                    self.draw_tint.color = vec4f(0.0, 0.0, 0.0, scrim_a);
                    self.draw_tint.draw_abs(cx, rect);
                    layers.scrim_list.end(cx);
                }
                if layers.top_list.begin_maybe(cx, force_record).is_redrawing() {
                    self.draw_shadow.alpha = shadow_a;
                    self.draw_shadow.draw_abs(cx, shadow_rect);
                    self.draw_bg_fill.color = bg;
                    self.draw_bg_fill.draw_abs(cx, rect);
                    if let Some(top_widget) = child_in_view(&self.view, top_page) {
                        let suppress_a11y = kind == RouteSlideKind::Pop
                            && !motion.is_dragging()
                            && under_page.is_some();
                        let prev_a11y = cx.cx.a11y.on;
                        if suppress_a11y {
                            cx.cx.a11y.on = false;
                        }
                        let _ =
                            top_widget.draw_walk(cx, scope, stage_walk.with_abs_pos(rect.pos));
                        cx.cx.a11y.on = prev_a11y;
                    }
                    layers.top_list.end(cx);
                }
            }
        }
        layers.clip_list.end(cx);

        if let Some(tr) = self.transition.as_mut() {
            tr.layers_recorded = true;
            tr.recorded_rect = rect;
        }
        self.apply_gpu_uniforms(cx.cx);

        cx.end_turtle_with_area(&mut self.stage_area);
        DrawStep::done()
    }
}

impl RouteStageRef {
    pub fn set_active_page(&self, active: LiveId) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.active_page = Some(active);
        }
    }

    pub fn set_back_config(&self, enabled: bool, preview_page: Option<LiveId>) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.back_enabled = enabled;
            inner.back_preview_page = preview_page;
            if !enabled {
                inner.candidate = None;
            }
        }
    }

    pub fn set_input_blocked(&self, blocked: bool) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.input_blocked = blocked;
            if blocked {
                inner.candidate = None;
            }
        }
    }

    pub fn start_push(
        &self,
        cx: &mut Cx,
        incoming: LiveId,
        outgoing: Option<LiveId>,
        reduce_motion: bool,
    ) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.start_push(cx, incoming, outgoing, reduce_motion);
        }
    }

    pub fn start_pop(
        &self,
        cx: &mut Cx,
        outgoing: LiveId,
        incoming: Option<LiveId>,
        reduce_motion: bool,
    ) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.start_pop(cx, outgoing, incoming, reduce_motion);
        }
    }

    pub fn start_intra_pop_reveal(&self, cx: &mut Cx, page: LiveId, reduce_motion: bool) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.start_intra_pop_reveal(cx, page, reduce_motion);
        }
    }

    pub fn finish_immediately(&self, cx: &mut Cx) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.finish_transition_inner(cx, false);
        }
    }

    pub fn is_transitioning(&self) -> bool {
        self.borrow().is_some_and(|inner| inner.transition.is_some())
    }

    pub fn is_pop_transition(&self) -> bool {
        self.borrow().is_some_and(|inner| {
            inner
                .transition
                .as_ref()
                .is_some_and(|t| t.motion.kind == RouteSlideKind::Pop)
        })
    }

    pub fn is_back_gesture_active(&self) -> bool {
        self.borrow().is_some_and(|inner| {
            inner
                .transition
                .as_ref()
                .is_some_and(|t| matches!(t.drag_driver, Some(DragDriver::BackGesture { .. })))
        })
    }

    pub fn transition_pages(&self) -> (Option<LiveId>, Option<LiveId>) {
        self.borrow()
            .and_then(|inner| {
                inner
                    .transition
                    .as_ref()
                    .map(|t| (Some(t.top_page), t.under_page))
            })
            .unwrap_or((None, None))
    }

    pub fn action(&self, actions: &Actions) -> RouteStageAction {
        let uid = self.widget_uid();
        if uid == WidgetUid(0) {
            return RouteStageAction::None;
        }
        actions.find_widget_action_cast(uid)
    }
}

fn is_swipe_taken(cx: &Cx, uid: u64) -> bool {
    let digit_id = live_id_num!(touch, uid).into();
    let key_focus = cx.key_focus();
    cx.fingers.is_touch_drag_claimed(uid)
        || cx.fingers.scroll_drag_owner(digit_id, Vec2Index::X).is_some()
        || (!key_focus.is_empty()
            && cx.fingers.is_press_keeping_key_focus(digit_id)
            && cx.fingers.find_digit_for_captured_area(key_focus) == Some(digit_id))
}

/// Forward synthetic `Cancel` + `FingerCancel` to child widgets when `RouteStage` claims a swipe-back,
/// preventing stale press highlights, track-row swipe triggers, or scroll jumps.
fn cancel_touches(
    cx: &mut Cx,
    e: &TouchUpdateEvent,
    touches: &[&TouchPoint],
    mut dispatch: impl FnMut(&mut Cx, &Event),
) {
    if touches.is_empty() {
        return;
    }
    let taken: Vec<&TouchPoint> = touches
        .iter()
        .copied()
        .filter(|t| t.state != TouchState::Cancel)
        .collect();
    for touch in &taken {
        cx.fingers
            .take_away_digit(live_id_num!(touch, touch.uid).into());
    }
    let cancelled = touches
        .iter()
        .map(|&touch| TouchPoint {
            state: TouchState::Cancel,
            handled: Cell::new(Area::Empty),
            sweep_lock: Cell::new(Area::Empty),
            ..touch.clone()
        })
        .collect();
    dispatch(
        cx,
        &Event::TouchUpdate(TouchUpdateEvent {
            touches: cancelled,
            ..e.clone()
        }),
    );
    for touch in taken {
        let digit_id = live_id_num!(touch, touch.uid).into();
        cx.fingers.cancel_digit(digit_id);
        dispatch(
            cx,
            &Event::FingerCancel(FingerCancelEvent {
                window_id: e.window_id,
                digit_id,
                device: DigitDevice::Touch { uid: touch.uid },
                abs: touch.abs,
                time: e.time,
                modifiers: e.modifiers,
            }),
        );
    }
}

#[cfg(all(test, not(any(target_os = "android", target_os = "ios"))))]
mod tests {
    use super::*;
    use makepad_widgets::event::BackGestureEdge;
    use std::collections::HashSet;

    fn touch_event(uid: u64, state: TouchState, x: f64, y: f64, time: f64) -> Event {
        Event::TouchUpdate(TouchUpdateEvent {
            time,
            window_id: WindowId(0, 0),
            modifiers: KeyModifiers::default(),
            touches: vec![TouchPoint {
                state,
                abs: dvec2(x, y),
                time,
                uid,
                rotation_angle: 0.0,
                force: 0.0,
                radius: dvec2(10.0, 10.0),
                handled: Cell::new(Area::Empty),
                sweep_lock: Cell::new(Area::Empty),
            }],
        })
    }

    fn make_stage(cx: &mut Cx) -> RouteStage {
        let mut stage = cx.with_vm(|vm| {
            crate::makepad_widgets::script_mod(vm);
            crate::widgets::script_mod(vm);
            let value = script_eval!(vm, {
                mod.widgets.RouteStage{
                    page_home := View{ width: Fill height: Fill }
                    page_studio := View{ width: Fill height: Fill }
                }
            });
            RouteStage::script_from_value(vm, value)
        });
        stage.last_rect = Rect {
            pos: dvec2(0.0, 0.0),
            size: dvec2(390.0, 844.0),
        };
        stage.active_page = Some(live_id!(page_studio));
        stage.back_enabled = true;
        stage.back_preview_page = Some(live_id!(page_home));
        stage
    }

    fn drive_frames(cx: &mut Cx, stage: &mut RouteStage, start_time: f64) -> Vec<RouteStageAction> {
        let mut out = Vec::new();
        let uid = stage.widget_uid();
        for step in 0..90 {
            let Some(nf) = stage.transition.as_ref().map(|t| t.next_frame) else {
                break;
            };
            let mut set = HashSet::new();
            set.insert(nf);
            let ev = Event::NextFrame(NextFrameEvent {
                set,
                time: start_time + f64::from(step) * 0.016,
                frame: step as u64,
            });
            let actions = cx.capture_actions(|cx| {
                stage.handle_event(cx, &ev, &mut Scope::empty());
            });
            let act: RouteStageAction = actions.find_widget_action_cast(uid);
            if act != RouteStageAction::None {
                out.push(act);
            }
        }
        out
    }

    #[test]
    fn ios_left_edge_swipe_commits_cancels_yields_to_vertical_and_child_drag() {
        let _guard = crate::state::snapshot_test_guard();
        render_snapshot().write().reduce_motion = false;
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        let mut stage = make_stage(&mut cx);
        let uid = stage.widget_uid();

        // 1. Left-edge swipe right past threshold -> Started -> drag -> fast flick release -> Committed.
        let a0 = cx.capture_actions(|cx| {
            stage.handle_event(cx, &touch_event(1, TouchState::Start, 8.0, 300.0, 1.00), &mut Scope::empty());
            stage.handle_event(cx, &touch_event(1, TouchState::Move, 22.0, 301.0, 1.016), &mut Scope::empty());
        });
        assert_eq!(
            a0.find_widget_action_cast::<RouteStageAction>(uid),
            RouteStageAction::InteractiveBackStarted {
                under_page: Some(live_id!(page_home)),
            }
        );
        assert!(stage.is_dragging());

        // Move across the screen and release cleanly.
        stage.handle_event(&mut cx, &touch_event(1, TouchState::Move, 140.0, 302.0, 1.032), &mut Scope::empty());
        stage.handle_event(&mut cx, &touch_event(1, TouchState::Stable, 140.0, 302.0, 1.032), &mut Scope::empty());
        stage.handle_event(&mut cx, &touch_event(1, TouchState::Move, 220.0, 303.0, 1.048), &mut Scope::empty());
        stage.handle_event(&mut cx, &touch_event(1, TouchState::Stop, 235.0, 303.0, 1.055), &mut Scope::empty());
        let acts = drive_frames(&mut cx, &mut stage, 1.07);
        assert!(
            acts.contains(&RouteStageAction::InteractiveBackCommitted { intra_page: false }),
            "expected InteractiveBackCommitted, got {acts:?}"
        );
        assert!(stage.transition.is_none());

        // 2. Short left-edge drag with stale pause before release -> Cancelled (snaps back).
        stage.active_page = Some(live_id!(page_studio));
        stage.back_preview_page = Some(live_id!(page_home));
        stage.handle_event(&mut cx, &touch_event(2, TouchState::Start, 6.0, 300.0, 2.00), &mut Scope::empty());
        stage.handle_event(&mut cx, &touch_event(2, TouchState::Move, 20.0, 300.0, 2.016), &mut Scope::empty());
        stage.handle_event(&mut cx, &touch_event(2, TouchState::Move, 65.0, 300.0, 2.040), &mut Scope::empty());
        // Pause > 45ms so velocity zeroes out cleanly.
        stage.handle_event(&mut cx, &touch_event(2, TouchState::Stop, 65.0, 300.0, 2.150), &mut Scope::empty());
        let acts = drive_frames(&mut cx, &mut stage, 2.166);
        assert!(
            acts.contains(&RouteStageAction::InteractiveBackCancelled),
            "expected InteractiveBackCancelled, got {acts:?}"
        );
        assert_eq!(stage.active_page, Some(live_id!(page_studio)));

        // 3. Vertical scroll starting at left edge must NOT trigger horizontal back-swipe.
        stage.handle_event(&mut cx, &touch_event(3, TouchState::Start, 10.0, 300.0, 3.00), &mut Scope::empty());
        stage.handle_event(&mut cx, &touch_event(3, TouchState::Move, 11.0, 325.0, 3.016), &mut Scope::empty());
        stage.handle_event(&mut cx, &touch_event(3, TouchState::Move, 40.0, 330.0, 3.032), &mut Scope::empty());
        assert!(stage.transition.is_none());
        stage.handle_event(&mut cx, &touch_event(3, TouchState::Stop, 40.0, 330.0, 3.048), &mut Scope::empty());

        // 4. Non-edge horizontal drag when a child (slider/row-swipe) claimed the digit must yield.
        let claimed_uid = 4u64;
        stage.handle_event(&mut cx, &touch_event(claimed_uid, TouchState::Start, 140.0, 300.0, 4.00), &mut Scope::empty());
        cx.claim_finger_drag(live_id_num!(touch, claimed_uid).into());
        stage.handle_event(&mut cx, &touch_event(claimed_uid, TouchState::Move, 190.0, 300.0, 4.016), &mut Scope::empty());
        assert!(stage.transition.is_none());
        cx.release_touch_captures(claimed_uid);
        stage.handle_event(&mut cx, &touch_event(claimed_uid, TouchState::Stop, 190.0, 300.0, 4.032), &mut Scope::empty());

        // 5. Diagonal thumb scroll starting near mid-screen (e.g. x=44..180) must NOT hijack into back-swipe.
        stage.handle_event(&mut cx, &touch_event(5, TouchState::Start, 44.0, 420.0, 5.00), &mut Scope::empty());
        stage.handle_event(&mut cx, &touch_event(5, TouchState::Move, 60.0, 405.0, 5.016), &mut Scope::empty());
        stage.handle_event(&mut cx, &touch_event(5, TouchState::Move, 95.0, 395.0, 5.032), &mut Scope::empty());
        assert!(stage.transition.is_none());
        stage.handle_event(&mut cx, &touch_event(5, TouchState::Stop, 95.0, 395.0, 5.048), &mut Scope::empty());

        // 6. Left-edge drag claimed by a slider (`SeekBar` / `EqSlider`) must yield immediately.
        let slider_uid = 6u64;
        stage.handle_event(&mut cx, &touch_event(slider_uid, TouchState::Start, 10.0, 300.0, 6.00), &mut Scope::empty());
        cx.claim_finger_drag(live_id_num!(touch, slider_uid).into());
        stage.handle_event(&mut cx, &touch_event(slider_uid, TouchState::Move, 30.0, 300.0, 6.016), &mut Scope::empty());
        assert!(stage.transition.is_none());
        assert!(stage.candidate.is_none());
        cx.release_touch_captures(slider_uid);
        stage.handle_event(&mut cx, &touch_event(slider_uid, TouchState::Stop, 30.0, 300.0, 6.032), &mut Scope::empty());

        // 7. Left-edge drag while sweep_lock is active must also yield.
        let lock_uid = 7u64;
        stage.handle_event(&mut cx, &touch_event(lock_uid, TouchState::Start, 10.0, 300.0, 7.00), &mut Scope::empty());
        let lock_list = DrawList2d::new(&mut cx);
        let lock_area = Area::Rect(RectArea {
            draw_list_id: lock_list.id(),
            rect_id: 0,
            redraw_id: 1,
        });
        cx.sweep_lock(lock_area);
        stage.handle_event(&mut cx, &touch_event(lock_uid, TouchState::Move, 30.0, 300.0, 7.016), &mut Scope::empty());
        assert!(stage.transition.is_none());
        assert!(stage.candidate.is_none());
        cx.sweep_unlock(lock_area);
        stage.handle_event(&mut cx, &touch_event(lock_uid, TouchState::Stop, 30.0, 300.0, 7.032), &mut Scope::empty());
    }

    #[test]
    fn swipe_back_policy_separates_ios_and_android_defaults_and_thresholds() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        let mut stage = make_stage(&mut cx);
        assert_eq!(stage.edge_zone_dp, 0.0);
        assert_eq!(stage.effective_edge_zone_dp(), BACK_EDGE_ZONE_DP);
        assert_eq!(SwipeBackPolicy::platform().edge_zone_dp, BACK_EDGE_ZONE_DP);
        stage.edge_zone_dp = 44.0;
        assert_eq!(stage.effective_edge_zone_dp(), 44.0);

        // iOS restores soft 9e518eb thresholds + 52dp edge + full-width swipe.
        let ios = SwipeBackPolicy::IOS;
        assert_eq!(ios.edge_zone_dp, 52.0);
        assert!(ios.allow_full_width_swipe);
        assert!(ios.should_claim_edge(dvec2(6.0, 0.0)));
        assert!(ios.should_claim_edge(dvec2(7.5, 6.0)));
        assert!(!ios.should_claim_edge(dvec2(5.9, 0.0)));
        assert!(!ios.should_claim_edge(dvec2(6.0, 5.0)));
        assert_eq!(ios.evaluate_full_width(dvec2(10.0, 0.0)), SwipeDecision::Pending);
        assert_eq!(ios.evaluate_full_width(dvec2(12.0, 0.0)), SwipeDecision::Claim);
        assert_eq!(ios.evaluate_full_width(dvec2(16.0, 10.0)), SwipeDecision::Claim);
        assert_eq!(ios.evaluate_full_width(dvec2(12.0, 10.0)), SwipeDecision::Cancel);

        // Android keeps narrow 28dp edge, stricter edge thresholds, and disables full-width swipe.
        let android = SwipeBackPolicy::ANDROID;
        assert_eq!(android.edge_zone_dp, 28.0);
        assert!(!android.allow_full_width_swipe);
        assert!(!android.should_claim_edge(dvec2(6.0, 0.0)));
        assert!(!android.should_claim_edge(dvec2(10.0, 7.0)));
        assert!(android.should_claim_edge(dvec2(10.0, 0.0)));
        assert!(android.should_claim_edge(dvec2(12.0, 8.0)));
        assert_eq!(android.evaluate_full_width(dvec2(12.0, 0.0)), SwipeDecision::Pending);
        assert_eq!(android.evaluate_full_width(dvec2(24.0, 0.0)), SwipeDecision::Claim);
        assert_eq!(android.evaluate_full_width(dvec2(15.0, 10.0)), SwipeDecision::Cancel);
    }

    #[test]
    fn android_predictive_back_gesture_tracks_progress_and_commits_on_back_pressed() {
        let _guard = crate::state::snapshot_test_guard();
        render_snapshot().write().reduce_motion = false;
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        let mut stage = make_stage(&mut cx);
        let uid = stage.widget_uid();

        let a_start = cx.capture_actions(|cx| {
            stage.handle_event(
                cx,
                &Event::BackGesture(BackGestureEvent {
                    state: BackGestureState::Start,
                    abs: Some(dvec2(2.0, 400.0)),
                    progress: 0.0,
                    edge: BackGestureEdge::Left,
                    time: 5.00,
                }),
                &mut Scope::empty(),
            );
        });
        assert_eq!(
            a_start.find_widget_action_cast::<RouteStageAction>(uid),
            RouteStageAction::InteractiveBackStarted {
                under_page: Some(live_id!(page_home)),
            }
        );
        stage.handle_event(
            &mut cx,
            &Event::BackGesture(BackGestureEvent {
                state: BackGestureState::Move,
                abs: Some(dvec2(160.0, 400.0)),
                progress: 0.45,
                edge: BackGestureEdge::Left,
                time: 5.05,
            }),
            &mut Scope::empty(),
        );
        let handled = Cell::new(false);
        stage.handle_event(
            &mut cx,
            &Event::BackPressed {
                handled: handled.clone(),
            },
            &mut Scope::empty(),
        );
        let acts = drive_frames(&mut cx, &mut stage, 5.07);
        assert!(
            acts.contains(&RouteStageAction::InteractiveBackCommitted { intra_page: false }),
            "expected predictive BackGesture commit, got {acts:?}"
        );
    }
}
