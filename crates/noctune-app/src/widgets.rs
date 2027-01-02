use gpui::{
    div, prelude::*, px, relative, Bounds, BoxShadow, DispatchPhase, Hsla, MouseButton,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString,
};
use std::cell::RefCell;

use crate::theme;

#[derive(Clone)]
struct EqDragState {
    origin_id: SharedString,
    swiping: bool,
}

thread_local! {
    static ACTIVE_BAR_SLIDER: RefCell<Option<SharedString>> = const { RefCell::new(None) };
    static ACTIVE_EQ_DRAG: RefCell<Option<EqDragState>> = const { RefCell::new(None) };
}

#[inline]
fn sanitize_unit(v: f32, default: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        default
    }
}

#[inline]
fn horizontal_ratio(x: Pixels, bounds: Bounds<Pixels>) -> Option<f32> {
    if bounds.size.width > px(1.0) {
        let raw = (x - bounds.origin.x) / bounds.size.width;
        if raw.is_finite() {
            return Some(raw.clamp(0.0, 1.0));
        }
    }
    None
}

#[inline]
fn vertical_ratio(y: Pixels, bounds: Bounds<Pixels>) -> Option<f32> {
    if bounds.size.height > px(1.0) {
        let raw = 1.0 - ((y - bounds.origin.y) / bounds.size.height);
        if raw.is_finite() {
            return Some(raw.clamp(0.0, 1.0));
        }
    }
    None
}

/// Render a clean macOS-style interactive progress/volume bar.
/// Captures drag origin per slider ID so panel resizes never corrupt sliders, and scrubbing
/// keeps tracking smoothly even when the pointer drifts vertically outside the 16px hit bar.
pub fn bar_slider<F>(
    id: impl Into<SharedString>,
    fraction: f32,
    height_px: f32,
    fill_color: Hsla,
    track_color: Hsla,
    width_px: Option<f32>,
    on_change: F,
) -> impl IntoElement
where
    F: Fn(&f32, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let frac = sanitize_unit(fraction, 0.0);
    let bar_h = if height_px.is_finite() {
        height_px.max(16.0)
    } else {
        16.0
    };
    let id_str: SharedString = id.into();
    let bounds_holder = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
    let bounds_paint = bounds_holder.clone();
    let on_change = std::rc::Rc::new(on_change);
    let on_down = on_change.clone();
    let bounds_down = bounds_holder;
    let id_down = id_str.clone();
    let id_paint = id_str.clone();

    let grp_name = SharedString::from(format!("sl_grp_{id_str}"));

    let mut root = div()
        .id(id_str)
        .group(grp_name.clone())
        .relative()
        .flex()
        .items_center()
        .h(px(bar_h))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
            cx.stop_propagation();
            ACTIVE_BAR_SLIDER.with(|active| *active.borrow_mut() = Some(id_down.clone()));
            if let Some(ratio) = horizontal_ratio(ev.position.x, bounds_down.get()) {
                on_down(&ratio, window, cx);
            }
        });

    if let Some(w) = width_px.filter(|w| w.is_finite() && *w > 0.0) {
        root = root.w(px(w)).flex_shrink_0();
    } else {
        root = root.flex_1().min_w(px(40.0));
    }

    // Track bounds & register window-scoped drag continuation strictly for the originating slider.
    let bounds_tracker = gpui::canvas(
        move |bounds, _window, _cx| {
            bounds_paint.set(bounds);
            bounds
        },
        move |bounds, _, window, _| {
            let id_move = id_paint.clone();
            let on_move = on_change.clone();
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                let is_active = ACTIVE_BAR_SLIDER.with(|a| a.borrow().as_ref() == Some(&id_move));
                if !is_active {
                    return;
                }
                if ev.pressed_button == Some(MouseButton::Left) {
                    if let Some(ratio) = horizontal_ratio(ev.position.x, bounds) {
                        on_move(&ratio, window, cx);
                    }
                } else {
                    ACTIVE_BAR_SLIDER.with(|a| *a.borrow_mut() = None);
                }
            });
            let id_up = id_paint.clone();
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, _| {
                if phase == DispatchPhase::Capture && ev.button == MouseButton::Left {
                    ACTIVE_BAR_SLIDER.with(|a| {
                        let mut guard = a.borrow_mut();
                        if guard.as_ref() == Some(&id_up) {
                            *guard = None;
                        }
                    });
                }
            });
        },
    )
    .absolute()
    .size_full();

    let hover_fill = if fill_color == theme::white() {
        theme::accent_gold()
    } else if fill_color == theme::accent_gold() {
        theme::accent_gold_hover()
    } else {
        theme::lerp_hsla(fill_color, theme::white(), 0.22)
    };

    root.child(bounds_tracker)
        .child(
            div()
                .relative()
                .w_full()
                .h(px(4.0))
                .group_hover(grp_name.clone(), |s| s.h(px(6.0)))
                .rounded_full()
                .bg(track_color)
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(relative(frac))
                        .rounded_full()
                        .bg(fill_color)
                        .group_hover(grp_name.clone(), |s| s.bg(hover_fill)),
                ),
        )
        .child(
            // Crisp Spotify/Apple-style circular white thumb that pops in on hover
            div()
                .absolute()
                .left(relative(frac))
                .ml(px(-6.0))
                .size(px(12.0))
                .rounded_full()
                .bg(theme::white())
                .shadow(vec![BoxShadow {
                    color: gpui::rgba(0x00000090).into(),
                    offset: Point {
                        x: px(0.),
                        y: px(2.),
                    },
                    blur_radius: px(6.),
                    spread_radius: px(0.),
                    inset: false,
                }])
                .opacity(0.0)
                .group_hover(grp_name, |s| s.opacity(1.0)),
        )
}

/// GPUI advances these sprites at presentation time, even while the rest
/// of the player is cached between playback updates.
pub fn eq_bars(playing: bool, color: Hsla, height_px: f32) -> gpui::Div {
    use gpui::{Easing, TimedTransformation, Transformation, point, size, svg};
    use std::time::Duration;

    const BAR: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16">
        <rect x="6.5" width="3" height="16" rx="1.5" fill="white"/>
    </svg>"#;
    // Scale around the sprite's center and compensate by half the difference
    // so the baseline stays fixed, including between frames and at high DPI.
    let pose = |fraction: f32| {
        let height = (height_px * fraction).max(3.0);
        Transformation::scale(size(1.0, height / 16.0))
            .with_translation(point(px(0.), px((16.0 - height) * 0.5)))
    };
    let bar = |x: f32, from, to, period_ms, rest| {
        let sprite = svg()
            .data(BAR)
            .absolute()
            .left(px(x - 8.0))
            .bottom_0()
            .size(px(16.0))
            .text_color(color);
        if playing {
            sprite.with_timed_transformation(
                TimedTransformation::new(Duration::from_millis(period_ms))
                    .from(pose(from))
                    .to(pose(to))
                    .alternate()
                    .with_easing(Easing::EaseInOut)
                    .with_max_fps(60.0),
            )
        } else {
            sprite.with_transformation(pose(rest))
        }
    };
    div()
        .relative()
        .flex_none()
        .w(px(14.0))
        .h(px(height_px))
        .child(bar(2.0, 0.30, 0.91, 920, 0.28))
        .child(bar(7.0, 1.00, 0.26, 740, 0.44))
        .child(bar(12.0, 0.23, 0.84, 1070, 0.24))
}

/// Apple Music-style 3 pulsing dots for instrumental intros / pauses in Karaoke mode.
pub fn karaoke_dots(phase: f32, progress: f32, large: bool) -> gpui::Div {
    let base = if large { 11.0 } else { 7.5 };
    let gap_px = if large { 10.0 } else { 6.0 };
    let mut row = div().flex().items_center().gap(px(gap_px)).py_2();
    for i in 0..3 {
        let idx_f = i as f32;
        let pulse = 0.5 + 0.5 * (phase * 3.6 - idx_f * 0.85).sin();
        let stage = ((progress * 3.0) - idx_f).clamp(0.0, 1.0);
        let sz = base * (0.86 + 0.28 * pulse);
        let alpha = (0.30 + 0.45 * pulse + 0.25 * stage).clamp(0.25, 1.0);
        row = row.child(
            div()
                .size(px(sz))
                .rounded_full()
                .bg(theme::with_alpha(theme::accent_gold(), alpha)),
        );
    }
    row
}

/// Soft ambient drop shadow for Apple-style artwork cards and floating dock
pub fn soft_card_shadow() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: gpui::rgba(0x00000058).into(),
        offset: Point {
            x: px(0.),
            y: px(8.),
        },
        blur_radius: px(20.),
        spread_radius: px(0.),
        inset: false,
    }]
}

/// Deeper glowing shadow for Fullscreen cover art.
pub fn cover_glow_shadow(ambient: Hsla, playing_scale: f32) -> Vec<BoxShadow> {
    let blur = 28.0 + playing_scale * 24.0;
    let y = 10.0 + playing_scale * 10.0;
    vec![
        BoxShadow {
            color: gpui::rgba(0x00000088).into(),
            offset: Point {
                x: px(0.),
                y: px(y),
            },
            blur_radius: px(blur),
            spread_radius: px(0.),
            inset: false,
        },
        BoxShadow {
            color: theme::with_alpha(ambient, 0.35 + playing_scale * 0.20),
            offset: Point {
                x: px(0.),
                y: px(0.),
            },
            blur_radius: px(42.0 + playing_scale * 18.0),
            spread_radius: px(2.0),
            inset: false,
        },
    ]
}

fn spring_toggle(
    id: gpui::ElementId,
    enabled: bool,
    w: f32,
    h: f32,
    inset: f32,
    duration: f32,
) -> impl IntoElement {
    use gpui::{canvas, fill, point, size};
    use std::time::Instant;

    let radius = h * 0.5;
    let knob_d = h - inset * 2.0;
    let travel = (w - h).max(0.0);

    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let now = Instant::now();
            let t = window.with_global_id(id.clone(), |gid, window| {
                window.with_element_state(gid, |previous: Option<(f32, bool, Instant)>, window| {
                    let (mut value, was_on, last) =
                        previous.unwrap_or((if enabled { 1.0 } else { 0.0 }, enabled, now));
                    let dt = if was_on == enabled {
                        (now - last).as_secs_f32()
                    } else {
                        0.0
                    };
                    if theme::advance(&mut value, enabled, dt, duration) {
                        window.request_animation_frame();
                    }
                    (theme::smoothstep(value), (value, enabled, now))
                })
            });
            let color = theme::lerp_hsla(theme::bg_chip_hover(), theme::accent_gold(), t);
            window.paint_quad(fill(bounds, color).corner_radii(px(radius)));
            let origin = bounds.origin + point(px(inset + travel * t), px(inset));
            let knob = Bounds::new(origin, size(px(knob_d), px(knob_d)));
            // Keep knob crisp white on all normal accents; darken only on very bright accents (e.g. Mono).
            let on_knob = if theme::accent_gold().l > 0.72 {
                theme::text_dark()
            } else {
                theme::white()
            };
            let knob_col = theme::lerp_hsla(theme::white(), on_knob, t);
            window.paint_quad(
                fill(knob, knob_col)
                    .corner_radii(px(knob_d * 0.5))
                    .border_widths(px(0.5))
                    .border_color(gpui::rgba(0x00000030)),
            );
        },
    )
    .w(px(w))
    .h(px(h))
    .flex_shrink_0()
}

/// Animate only the knob and the track color, keeping the hit area fixed.
pub fn macos_toggle(id: impl Into<gpui::ElementId>, enabled: bool) -> impl IntoElement {
    spring_toggle(id.into(), enabled, 40.0, 22.0, 2.0, 0.16)
}

/// Compact 32x18 macOS-style switch with independent per-ID VSync spring motion.
pub fn compact_toggle(id: impl Into<gpui::ElementId>, enabled: bool) -> impl IntoElement {
    spring_toggle(id.into(), enabled, 32.0, 18.0, 2.0, 0.14)
}

/// Vertical studio bipolar graphic-EQ fader (-12 dB .. +12 dB).
/// Supports click, vertical drag, and sweeping horizontally across multiple faders while holding LMB!
pub fn vertical_eq_slider<F>(
    id: impl Into<SharedString>,
    norm: f32, // 0.0 = -12 dB, 0.5 = 0 dB, 1.0 = +12 dB
    height_px: f32,
    active_boost: bool,
    on_change: F,
) -> impl IntoElement
where
    F: Fn(&f32, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let n = sanitize_unit(norm, 0.5);
    let fader_h = if height_px.is_finite() {
        height_px.max(0.0)
    } else {
        0.0
    };
    let id_str: SharedString = id.into();
    let grp_name = SharedString::from(format!("veq_grp_{id_str}"));
    let bounds_holder = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
    let bounds_paint = bounds_holder.clone();
    let on_change = std::rc::Rc::new(on_change);
    let on_down = on_change.clone();
    let bounds_down = bounds_holder;
    let id_down = id_str.clone();
    let id_paint = id_str.clone();

    let bounds_tracker = gpui::canvas(
        move |bounds, _window, _cx| {
            bounds_paint.set(bounds);
            bounds
        },
        move |bounds, _, window, _| {
            let id_move = id_paint.clone();
            let on_move = on_change.clone();
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                if !ACTIVE_EQ_DRAG.with(|drag| drag.borrow().is_some()) {
                    return;
                }
                if ev.pressed_button != Some(MouseButton::Left) {
                    ACTIVE_EQ_DRAG.with(|drag| *drag.borrow_mut() = None);
                    return;
                }
                let in_bounds = ev.position.x >= bounds.origin.x
                    && ev.position.x <= bounds.origin.x + bounds.size.width
                    && ev.position.y >= bounds.origin.y
                    && ev.position.y <= bounds.origin.y + bounds.size.height;
                let should_update = ACTIVE_EQ_DRAG.with(|drag| {
                    let mut guard = drag.borrow_mut();
                    let Some(state) = guard.as_mut() else {
                        return false;
                    };
                    if state.origin_id == id_move {
                        !state.swiping || in_bounds
                    } else if in_bounds {
                        // Entering a different fader switches from single-fader drag to sweep.
                        state.swiping = true;
                        true
                    } else {
                        false
                    }
                });
                if should_update && let Some(ratio) = vertical_ratio(ev.position.y, bounds) {
                    on_move(&ratio, window, cx);
                }
            });
            window.on_mouse_event(|ev: &MouseUpEvent, phase, _, _| {
                if phase == DispatchPhase::Capture && ev.button == MouseButton::Left {
                    ACTIVE_EQ_DRAG.with(|drag| *drag.borrow_mut() = None);
                }
            });
        },
    )
    .absolute()
    .size_full();

    // Bipolar fill from 0.5 center line
    let (fill_top, fill_h, fill_col) = if n >= 0.5 {
        let h = n - 0.5;
        (0.5 - h, h, theme::accent_gold())
    } else {
        let h = 0.5 - n;
        (0.5, h, gpui::rgb(0x4ea8ff).into())
    };
    let thumb_col = if active_boost {
        theme::white()
    } else {
        theme::text_secondary()
    };

    div()
        .id(id_str)
        .group(grp_name.clone())
        .relative()
        .w(px(22.0))
        .h(px(fader_h))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
            cx.stop_propagation();
            ACTIVE_EQ_DRAG.with(|drag| {
                *drag.borrow_mut() = Some(EqDragState {
                    origin_id: id_down.clone(),
                    swiping: false,
                });
            });
            if let Some(ratio) = vertical_ratio(ev.position.y, bounds_down.get()) {
                on_down(&ratio, window, cx);
            }
        })
        .child(bounds_tracker)
        // Center 0 dB hairline tick
        .child(
            div()
                .absolute()
                .top(relative(0.5))
                .w(px(14.0))
                .h(px(1.0))
                .bg(gpui::rgba(0xffffff28)),
        )
        // Vertical track + bipolar active fill
        .child(
            div()
                .relative()
                .w(px(5.0))
                .h_full()
                .rounded_full()
                .bg(theme::bg_chip())
                .overflow_hidden()
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(relative(fill_top))
                        .h(relative(fill_h))
                        .rounded_full()
                        .bg(fill_col),
                ),
        )
        // Crisp horizontal fader cap
        .child(
            div()
                .absolute()
                .top(relative(1.0 - n))
                .mt(px(-5.0))
                .w(px(14.0))
                .h(px(10.0))
                .rounded(px(3.0))
                .bg(thumb_col)
                .group_hover(grp_name, |s| s.bg(theme::accent_gold()))
                .shadow(vec![BoxShadow {
                    color: gpui::rgba(0x00000090).into(),
                    offset: Point {
                        x: px(0.),
                        y: px(2.),
                    },
                    blur_radius: px(5.),
                    spread_radius: px(0.),
                    inset: false,
                }]),
        )
}
