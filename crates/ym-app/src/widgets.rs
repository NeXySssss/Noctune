use gpui::{
    div, prelude::*, px, relative, Bounds, BoxShadow, Hsla, MouseButton, Pixels, Point, SharedString,
};

use crate::theme;

/// Render a clean macOS-style interactive progress/volume bar.
/// Clicking or dragging computes exact `0.0..=1.0` ratio using the bar's actual rendered bounds.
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
    let frac = fraction.clamp(0.0, 1.0);
    let id_str: SharedString = id.into();
    let bounds_holder = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
    let bounds_paint = bounds_holder.clone();
    let on_change = std::rc::Rc::new(on_change);
    let on_down = on_change.clone();
    let bounds_down = bounds_holder.clone();
    let on_move = on_change;
    let bounds_move = bounds_holder;

    let grp_name = SharedString::from(format!("sl_grp_{id_str}"));

    let mut root = div()
        .id(id_str)
        .group(grp_name.clone())
        .relative()
        .flex()
        .items_center()
        .h(px(height_px.max(16.0)))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
            let b = bounds_down.get();
            if b.size.width > px(1.0) {
                let ratio = ((ev.position.x - b.origin.x) / b.size.width).clamp(0.0, 1.0);
                on_down(&ratio, window, cx);
            }
        })
        .on_mouse_move(move |ev, window, cx| {
            if ev.pressed_button == Some(MouseButton::Left) {
                let b = bounds_move.get();
                if b.size.width > px(1.0) {
                    let ratio = ((ev.position.x - b.origin.x) / b.size.width).clamp(0.0, 1.0);
                    on_move(&ratio, window, cx);
                }
            }
        });

    if let Some(w) = width_px {
        root = root.w(px(w)).flex_shrink_0();
    } else {
        root = root.flex_1().min_w(px(40.0));
    }

    // Track bounds accurately during paint via zero-cost invisible canvas child
    let bounds_tracker = gpui::canvas(
        move |bounds, _window, _cx| {
            bounds_paint.set(bounds);
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full();

    let hover_fill = if fill_color == theme::white() {
        theme::accent_gold()
    } else {
        theme::accent_gold_hover()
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

/// Live animated 3-bar equalizer indicator (dances smoothly at 60 FPS when playing, settles when paused).
pub fn eq_bars(phase: f32, playing: bool, color: Hsla, height_px: f32) -> gpui::Div {
    let (h1, h2, h3) = if playing {
        let a = 0.25 + 0.75 * (0.5 + 0.5 * (phase * 5.4).sin());
        let b = 0.22 + 0.78 * (0.5 + 0.5 * (phase * 7.1 + 1.5).sin());
        let c = 0.25 + 0.75 * (0.5 + 0.5 * (phase * 4.7 + 3.1).sin());
        (a, b, c)
    } else {
        (0.28, 0.44, 0.24)
    };
    let bar = |frac: f32| {
        div()
            .w(px(2.6))
            .h(px((height_px * frac).max(3.0)))
            .rounded_full()
            .bg(color)
    };
    div()
        .h(px(height_px))
        .flex()
        .items_end()
        .gap(px(2.0))
        .child(bar(h1))
        .child(bar(h2))
        .child(bar(h3))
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

/// Animate only the knob and the track color, keeping the hit area fixed.
pub fn macos_toggle(enabled: bool) -> impl IntoElement {
    use gpui::{canvas, fill, point, size};
    use std::time::Instant;

    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let now = Instant::now();
            let t = window.with_global_id("toggle-motion".into(), |id, window| {
                window.with_element_state(id, |previous: Option<(f32, bool, Instant)>, window| {
                    let (mut value, was_on, last) =
                        previous.unwrap_or((if enabled { 1.0 } else { 0.0 }, enabled, now));
                    let dt = if was_on == enabled {
                        (now - last).as_secs_f32()
                    } else {
                        0.0
                    };
                    if theme::advance(&mut value, enabled, dt, 0.16) {
                        window.request_animation_frame();
                    }
                    (theme::smoothstep(value), (value, enabled, now))
                })
            });
            let color = theme::lerp_hsla(theme::bg_chip_hover(), theme::accent_gold(), t);
            window.paint_quad(fill(bounds, color).corner_radii(px(11.)));
            let origin = bounds.origin + point(px(2. + 18. * t), px(2.));
            let knob = Bounds::new(origin, size(px(18.), px(18.)));
            window.paint_quad(fill(knob, theme::white()).corner_radii(px(9.)));
        },
    )
    .w(px(40.))
    .h(px(22.))
    .flex_shrink_0()
}

/// Compact 32x18 macOS-style switch with independent per-ID VSync spring motion.
pub fn compact_toggle(id: &'static str, enabled: bool) -> impl IntoElement {
    use gpui::{canvas, fill, point, size};
    use std::time::Instant;

    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let now = Instant::now();
            let t = window.with_global_id(id.into(), |gid, window| {
                window.with_element_state(gid, |previous: Option<(f32, bool, Instant)>, window| {
                    let (mut value, was_on, last) =
                        previous.unwrap_or((if enabled { 1.0 } else { 0.0 }, enabled, now));
                    let dt = if was_on == enabled {
                        (now - last).as_secs_f32()
                    } else {
                        0.0
                    };
                    if theme::advance(&mut value, enabled, dt, 0.14) {
                        window.request_animation_frame();
                    }
                    (theme::smoothstep(value), (value, enabled, now))
                })
            });
            let color = theme::lerp_hsla(theme::bg_chip_hover(), theme::accent_gold(), t);
            window.paint_quad(fill(bounds, color).corner_radii(px(9.)));
            let origin = bounds.origin + point(px(2. + 14. * t), px(2.));
            let knob = Bounds::new(origin, size(px(14.), px(14.)));
            window.paint_quad(fill(knob, theme::white()).corner_radii(px(7.)));
        },
    )
    .w(px(32.))
    .h(px(18.))
    .flex_shrink_0()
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
    let n = norm.clamp(0.0, 1.0);
    let id_str: SharedString = id.into();
    let grp_name = SharedString::from(format!("veq_grp_{id_str}"));
    let bounds_holder = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
    let bounds_paint = bounds_holder.clone();
    let on_change = std::rc::Rc::new(on_change);
    let on_down = on_change.clone();
    let bounds_down = bounds_holder.clone();
    let on_move = on_change;
    let bounds_move = bounds_holder;

    let bounds_tracker = gpui::canvas(
        move |bounds, _window, _cx| {
            bounds_paint.set(bounds);
        },
        |_, _, _, _| {},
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
        .h(px(height_px))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
            let b = bounds_down.get();
            if b.size.height > px(1.0) {
                let ratio = (1.0 - ((ev.position.y - b.origin.y) / b.size.height)).clamp(0.0, 1.0);
                on_down(&ratio, window, cx);
            }
        })
        .on_mouse_move(move |ev, window, cx| {
            if ev.pressed_button == Some(MouseButton::Left) {
                let b = bounds_move.get();
                if b.size.height > px(1.0) {
                    let ratio =
                        (1.0 - ((ev.position.y - b.origin.y) / b.size.height)).clamp(0.0, 1.0);
                    on_move(&ratio, window, cx);
                }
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
