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
        root = root.w(px(w));
    } else {
        root = root.flex_1();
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

/// Clean macOS toggle switch (pill + crisp white knob)
pub fn macos_toggle(enabled: bool) -> gpui::Div {
    div()
        .w(px(40.))
        .h(px(22.))
        .rounded_full()
        .p(px(2.))
        .flex()
        .items_center()
        .bg(if enabled {
            theme::accent_gold()
        } else {
            theme::bg_chip_hover()
        })
        .when(enabled, |d| d.justify_end())
        .when(!enabled, |d| d.justify_start())
        .child(
            div()
                .size(px(18.))
                .rounded_full()
                .bg(theme::white()),
        )
}
