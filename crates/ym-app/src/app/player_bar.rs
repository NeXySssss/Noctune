use super::types::*;
use super::YmApp;
use crate::icons::{icon, Icon};
use crate::theme::{self, format_mmss};
use crate::widgets::{
    bar_slider, eq_bars,
};
use gpui::{
    div, linear_color_stop, linear_gradient, prelude::*, px, relative, rgb, rgba,
    Context, FontWeight, MouseButton, SharedString,
};
use ym_cache::RepeatMode;

impl YmApp {
    // ─────────────────────────── Bottom Player Bar (Spotify Pure Black) ───────────────────────────

    pub(super) fn render_player_bar(
        &self,
        id_prefix: &'static str,
        translucent: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cur = self.ui.current_track.as_ref();
        let eid = |name: &str| SharedString::from(format!("{id_prefix}_{name}"));
        let compact = self.viewport_w < 960.0;
        let left_w = (self.viewport_w * 0.25).clamp(160.0, self.s(300.0));

        let dj_next = if self.ui.dj_mixing {
            self.ui
                .dj_next_track
                .as_ref()
                .or_else(|| self.ui.queue.get(self.ui.queue_index + 1))
        } else {
            None
        };
        let swap_ease = theme::smoothstep(self.track_swap_anim);
        let swap_opacity = 0.42 + 0.58 * swap_ease;

        let left = if let (Some(tr_a), Some(tr_b)) = (cur, dj_next) {
            // ── Smooth Zero-Jitter Live AI DJ Morph: [Трек A] ››› [Трек B] ──
            // Strictly FIXED geometry (covers 36px, fixed height 54px, fixed width) — ZERO pixel jumping!
            // Only pure GPU-composited opacity, color glow, and relative progress fill animate.
            let p = self.dj_mix_visual_prog.clamp(0.0, 1.0);
            let pe = theme::ease_in_out_cubic(p);
            let op_a = (1.0 - 0.55 * pe).clamp(0.42, 1.0);
            let op_b = (0.45 + 0.55 * pe).clamp(0.45, 1.0);
            let cover_sz = if compact { 32.0 } else { 36.0 };
            // Smooth continuous sinusoidal pulse across 3 chevrons (no wrap-around snap!)
            let wave = self.anim_clock * 3.8;
            let chev_op = |idx: f32| -> f32 {
                let v = 0.5 + 0.5 * (wave - idx * 1.15).cos();
                0.28 + 0.72 * v
            };
            let accent = theme::accent_gold();
            let accent2 = theme::accent_secondary();

            div()
                .w(px(left_w))
                .h(self.spx(54.))
                .flex_shrink_0()
                .min_w_0()
                .px_2()
                .rounded(px(10.))
                .bg(linear_gradient(
                    90.0,
                    linear_color_stop(theme::with_alpha(accent, 0.11), 0.0),
                    linear_color_stop(theme::with_alpha(accent2, 0.14), 1.0),
                ))
                .border_1()
                .border_color(theme::with_alpha(accent, 0.35))
                .flex()
                .items_center()
                .gap_2()
                // Outgoing Track A (cover_img handles ui_scale cleanly — zero overlap!)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .opacity(op_a)
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_shrink_0()
                                .child(self.cover_img(tr_a.cover_url(100), cover_sz, 5.0)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::white())
                                        .child(tr_a.display_title()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(10.0))
                                        .text_color(theme::text_secondary())
                                        .child(tr_a.artist_names()),
                                ),
                        ),
                )
                // Smooth glowing ››› connector + fixed-width progress capsule
                .child(
                    div()
                        .w(px(30.))
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_0p5()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(1.))
                                .text_xs()
                                .font_weight(FontWeight::EXTRA_BOLD)
                                .child(
                                    div()
                                        .text_color(accent)
                                        .opacity(chev_op(0.0))
                                        .child("›"),
                                )
                                .child(
                                    div()
                                        .text_color(theme::lerp_hsla(accent, accent2, 0.5))
                                        .opacity(chev_op(1.0))
                                        .child("›"),
                                )
                                .child(
                                    div()
                                        .text_color(accent2)
                                        .opacity(chev_op(2.0))
                                        .child("›"),
                                ),
                        )
                        .child(
                            div()
                                .w(px(26.))
                                .h(px(3.))
                                .rounded_full()
                                .bg(rgba(0xffffff22))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(p.clamp(0.04, 1.0)))
                                        .rounded_full()
                                        .bg(linear_gradient(
                                            90.0,
                                            linear_color_stop(accent, 0.0),
                                            linear_color_stop(accent2, 1.0),
                                        )),
                                ),
                        ),
                )
                // Incoming Track B (border wraps scaled cover_img cleanly — zero overlap!)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .opacity(op_b)
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_shrink_0()
                                .p(px(1.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(theme::with_alpha(accent, 0.70))
                                .child(self.cover_img(tr_b.cover_url(100), cover_sz, 5.0)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(accent)
                                        .child(tr_b.display_title()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(10.0))
                                        .text_color(theme::white())
                                        .child(tr_b.artist_names()),
                                ),
                        ),
                )
        } else if let Some(tr) = cur {
            let liked = self.ui.liked_ids.contains(&tr.id);
            let tr_like = tr.clone();
            let tr_dis = tr.clone();
            let first_art = tr.artists.first().map(|a| a.id.clone()).filter(|s| !s.is_empty());
            let first_alb = tr.albums.first().map(|a| a.id.clone()).filter(|s| !s.is_empty());

            div()
                .w(px(left_w))
                .h(self.spx(54.))
                .flex_shrink_0()
                .min_w_0()
                .opacity(swap_opacity)
                .flex()
                .items_center()
                .gap_2p5()
                .child(
                    div()
                        .id(eid("pb_cover_fs"))
                        .flex_shrink_0()
                        .cursor_pointer()
                        .hover(|s| s.opacity(0.88))
                        .active(|s| s.opacity(0.75))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.fullscreen = !this.fullscreen;
                            if this.fullscreen {
                                this.ensure_lyrics_for_current();
                            }
                            cx.notify();
                        }))
                        .child(self.cover_img(
                            tr.cover_url(200),
                            if compact { 44.0 } else { 54.0 },
                            6.0,
                        )),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .min_w_0()
                                .child(
                                    div()
                                        .id(eid("pb_title"))
                                        .min_w_0()
                                        .truncate()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::white())
                                        .when_some(first_alb, |d, aid| {
                                            d.cursor_pointer()
                                                .hover(|s| s.underline())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.fullscreen = false;
                                                    this.navigate(Page::Album(aid.clone()), cx);
                                                }))
                                        })
                                        .child(tr.display_title()),
                                )
                                .when_some(
                                    self.ui
                                        .current_track_uncensor_badge
                                        .clone()
                                        .filter(|b| !b.is_empty()),
                                    |d, badge| {
                                        let is_local = badge.eq_ignore_ascii_case("LOCAL");
                                        let pill_col = if is_local {
                                            theme::badge_green()
                                        } else {
                                            theme::accent_gold()
                                        };
                                        d.child(
                                            div()
                                                .flex_shrink_0()
                                                .whitespace_nowrap()
                                                .px_1p5()
                                                .py(px(1.))
                                                .rounded(px(4.))
                                                .bg(theme::with_alpha(pill_col, 0.16))
                                                .border_1()
                                                .border_color(theme::with_alpha(pill_col, 0.34))
                                                .text_size(px(9.0))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(pill_col)
                                                .child(badge),
                                        )
                                    },
                                ),
                        )
                        .child(
                            div()
                                .id(eid("pb_artist"))
                                .truncate()
                                .text_xs()
                                .text_color(theme::text_secondary())
                                .when_some(first_art, |d, aid| {
                                    d.cursor_pointer()
                                        .hover(|s| s.text_color(theme::white()).underline())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.fullscreen = false;
                                            this.navigate(Page::Artist(aid.clone()), cx);
                                        }))
                                })
                                .child(tr.artist_names()),
                        ),
                )
                .child(
                    div()
                        .id(eid("pb_like"))
                        .flex_shrink_0()
                        .p_1p5()
                        .rounded_full()
                        .hover(|s| s.bg(theme::bg_row_hover()))
                        .active(|s| s.opacity(0.7))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, _| {
                            let c = this.core.clone();
                            let t = tr_like.clone();
                            this.rt.spawn(async move { c.toggle_like_track(t).await });
                        }))
                        .child(icon(
                            if liked {
                                Icon::HeartFilled
                            } else {
                                Icon::HeartOutline
                            },
                            16.0,
                            if liked {
                                theme::heart_red()
                            } else {
                                theme::text_secondary()
                            },
                        )),
                )
                .when(!compact, |d| {
                    let is_wave = self.ui.wave_active && !self.ui.wave_generative_active;
                    let is_gen = self.ui.wave_generative_active;
                    d.child(
                        div()
                            .id(eid("pb_dislike"))
                            .flex_shrink_0()
                            .p_1p5()
                            .rounded_full()
                            .hover(|s| s.bg(theme::bg_row_hover()))
                            .active(|s| s.opacity(0.7))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, _| {
                                let c = this.core.clone();
                                let t = tr_dis.clone();
                                this.rt.spawn(async move { c.dislike_track(t).await });
                            }))
                            .child(icon(Icon::Dislike, 15.0, theme::text_muted())),
                    )
                    .when(is_wave, |d2| {
                        d2.child(
                            div()
                                .id(eid("pb_save_wave"))
                                .flex_shrink_0()
                                .p_1p5()
                                .rounded_full()
                                .bg(rgba(0xffcc001c))
                                .hover(|s| s.bg(rgba(0xffcc0036)))
                                .active(|s| s.opacity(0.75))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_save_current_wave_modal(window, cx);
                                }))
                                .child(icon(Icon::StarFilled, 14.0, theme::accent_gold())),
                        )
                    })
                    .when(!is_wave && !is_gen, |d2| {
                        d2.child(
                            div()
                                .id(eid("pb_continue_wave"))
                                .flex_shrink_0()
                                .p_1p5()
                                .rounded_full()
                                .hover(|s| s.bg(theme::bg_row_hover()))
                                .active(|s| s.opacity(0.75))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let c = this.core.clone();
                                    this.rt.spawn(async move {
                                        c.continue_wave_from_current_track().await;
                                    });
                                    cx.notify();
                                }))
                                .child(icon(Icon::Wave, 15.0, theme::text_secondary())),
                        )
                    })
                })
        } else {
            div()
                .w(px(left_w))
                .flex_shrink_0()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2p5()
                .child(self.cover_img(None, if compact { 44.0 } else { 54.0 }, 6.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .truncate()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_secondary())
                                .child("Ничего не играет"),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_xs()
                                .text_color(theme::text_muted())
                                .child("Нажми Play для Моей волны"),
                        ),
                )
        };

        let cat_jam_bpm = cur.and_then(|tr| {
            if self.ui.settings.modules.cat_jam {
                Some(
                    self.ui
                        .dj_analyses
                        .get(&tr.id)
                        .map(|a| a.bpm)
                        .filter(|b| *b > 0.0)
                        .unwrap_or(120.0),
                )
            } else {
                None
            }
        });

        let left_slot = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_2()
            .child(left)
            .when_some(cat_jam_bpm, |d, bpm| {
                d.child(crate::cat_jam::render_cat_jam(
                    self.anim_clock,
                    bpm,
                    self.ui.is_playing,
                    theme::accent_gold(),
                    28.0,
                ))
            });

        let repeat_ic = match self.ui.repeat {
            RepeatMode::Track => Icon::RepeatOne,
            _ => Icon::Repeat,
        };
        let dur = self.ui.duration_secs.max(0.001);
        let prog = (self.live_pos_secs / dur) as f32;
        let has_track = cur.is_some();
        let ab_enabled = self.ui.settings.modules.ab_loop;
        let (ab_label, ab_active, ab_pending) = match (self.ui.ab_loop_a, self.ui.ab_loop_b) {
            (Some(_), Some(_)) => ("A↔B", true, false),
            (Some(_), None) => ("A…", false, true),
            _ => ("A–B", false, false),
        };

        let center = div()
            .flex_1()
            .max_w(px(620.))
            .flex()
            .flex_col()
            .items_center()
            .gap_1p5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(
                        div()
                            .id(eid("pb_shuf"))
                            .relative()
                            .p_1p5()
                            .rounded_full()
                            .when(self.ui.smart_shuffle, |d| d.bg(rgba(0xb794f422)))
                            .hover(|s| s.bg(theme::bg_row_hover()))
                            .active(|s| s.opacity(0.7))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_0p5()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let c = this.core.clone();
                                this.rt.spawn(async move { c.cycle_shuffle_mode(None).await });
                                cx.notify();
                            }))
                            .child(icon(
                                Icon::Shuffle,
                                16.0,
                                if self.ui.smart_shuffle {
                                    rgb(0xd6bcfa).into()
                                } else if self.ui.shuffle {
                                    theme::accent_gold()
                                } else {
                                    theme::text_secondary()
                                },
                            ))
                            .when(self.ui.smart_shuffle, |d| {
                                d.child(icon(Icon::StarFilled, 9.0, rgb(0xd6bcfa).into()))
                            }),
                    )
                    .child(
                        div()
                            .id(eid("pb_prev"))
                            .p_1p5()
                            .rounded_full()
                            .hover(|s| s.bg(theme::bg_row_hover()))
                            .active(|s| s.opacity(0.7))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, _| {
                                let c = this.core.clone();
                                this.rt.spawn(async move { c.prev_track().await });
                            }))
                            .child(icon(Icon::Prev, 18.0, theme::white())),
                    )
                    .child(
                        div()
                            .id(eid("pb_play"))
                            .size(px(36.))
                            .rounded_full()
                            .bg(theme::white())
                            .hover(|s| s.bg(rgb(0xe8e8e8)))
                            .active(|s| s.opacity(0.78))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if has_track {
                                    this.core.toggle_play_pause();
                                    cx.notify();
                                } else {
                                    this.start_default_wave(cx);
                                }
                            }))
                            .child(icon(
                                if self.ui.is_playing {
                                    Icon::Pause
                                } else {
                                    Icon::Play
                                },
                                16.0,
                                theme::text_dark(),
                            )),
                    )
                    .child(
                        div()
                            .id(eid("pb_next"))
                            .p_1p5()
                            .rounded_full()
                            .hover(|s| s.bg(theme::bg_row_hover()))
                            .active(|s| s.opacity(0.7))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, _| {
                                let c = this.core.clone();
                                this.rt.spawn(async move { c.next_track().await });
                            }))
                            .child(icon(Icon::Next, 18.0, theme::white())),
                    )
                    .child(
                        div()
                            .id(eid("pb_rep"))
                            .p_1p5()
                            .rounded_full()
                            .hover(|s| s.bg(theme::bg_row_hover()))
                            .active(|s| s.opacity(0.7))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let next = this.ui.repeat.cycle();
                                this.core.set_repeat(next);
                                this.ui.repeat = next;
                                cx.notify();
                            }))
                            .child(icon(
                                repeat_ic,
                                16.0,
                                if self.ui.repeat != RepeatMode::None {
                                    theme::accent_gold()
                                } else {
                                    theme::text_secondary()
                                },
                            )),
                    )
                    .when(ab_enabled, |d| {
                        d.child(
                            div()
                                .id(eid("pb_ab_loop"))
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(5.))
                                .bg(if ab_active {
                                    theme::with_alpha(theme::accent_gold(), 0.22)
                                } else if ab_pending {
                                    theme::with_alpha(theme::accent_gold(), 0.12)
                                } else {
                                    rgba(0x00000000).into()
                                })
                                .border_1()
                                .border_color(if ab_active {
                                    theme::accent_gold()
                                } else if ab_pending {
                                    theme::with_alpha(theme::accent_gold(), 0.55)
                                } else {
                                    rgba(0xffffff1a).into()
                                })
                                .hover(|s| s.bg(theme::bg_row_hover()))
                                .active(|s| s.opacity(0.75))
                                .cursor_pointer()
                                .text_size(px(10.5))
                                .font_weight(FontWeight::BOLD)
                                .text_color(if ab_active || ab_pending {
                                    theme::accent_gold()
                                } else {
                                    theme::text_secondary()
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.core.cycle_ab_loop();
                                    let snap = this.core.state.read();
                                    this.ui.ab_loop_a = snap.ab_loop_a;
                                    this.ui.ab_loop_b = snap.ab_loop_b;
                                    drop(snap);
                                    cx.notify();
                                }))
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.core.clear_ab_loop();
                                        this.ui.ab_loop_a = None;
                                        this.ui.ab_loop_b = None;
                                        cx.notify();
                                    }),
                                )
                                .child(ab_label),
                        )
                    }),
            )
            .child(if self.ui.dj_mixing {
                let p = self.dj_mix_visual_prog.clamp(0.0, 1.0);
                let pct = (p * 100.0).round() as u32;
                let mix_caption = match (cur, dj_next) {
                    (Some(a), Some(b)) => format!("{}  →  {}", a.display_title(), b.display_title()),
                    _ => self.ui.dj_active_fx.clone(),
                };
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .child(
                        div()
                            .flex_shrink_0()
                            .px_1p5()
                            .py(px(1.))
                            .rounded_full()
                            .bg(rgba(0xffcc0028))
                            .text_size(px(10.0))
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(theme::accent_gold())
                            .whitespace_nowrap()
                            .child("⚡ AI DJ"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(
                                div()
                                    .w_full()
                                    .h(px(6.))
                                    .rounded_full()
                                    .bg(rgba(0xffffff1e))
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(relative(p.clamp(0.02, 1.0)))
                                            .rounded_full()
                                            .bg(linear_gradient(
                                                90.0,
                                                linear_color_stop(theme::accent_gold(), 0.0),
                                                linear_color_stop(theme::accent_secondary(), 1.0),
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text_secondary())
                                    .child(mix_caption),
                            ),
                    )
                    .child(
                        div()
                            .w(self.spx(38.))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::accent_gold())
                            .child(format!("{pct}%")),
                    )
            } else {
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .child(
                        div()
                            .w(self.spx(38.))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child(format_mmss(self.live_pos_secs)),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w(px(40.))
                            .flex()
                            .items_center()
                            .child(bar_slider(
                                eid("seek_bar"),
                                prog,
                                16.0,
                                theme::white(),
                                rgba(0xffffff28).into(),
                                None,
                                cx.listener(move |this, &ratio: &f32, _, cx| {
                                    let target = ratio as f64 * this.ui.duration_secs;
                                    this.ui.position_secs = target;
                                    this.live_pos_secs = target;
                                    this.lyrics_user_cooldown = 0.0;
                                    let c = this.core.clone();
                                    this.rt.spawn(async move { c.seek_secs(target).await });
                                    cx.notify();
                                }),
                            ))
                            .when(
                                ab_enabled && self.ui.duration_secs > 0.0 && self.ui.ab_loop_a.is_some(),
                                |wrap| {
                                    let a = self.ui.ab_loop_a.unwrap_or(0.0);
                                    let a_frac = (a / self.ui.duration_secs).clamp(0.0, 1.0) as f32;
                                    if let Some(b) = self.ui.ab_loop_b {
                                        let b_frac = (b / self.ui.duration_secs).clamp(0.0, 1.0) as f32;
                                        let lo = a_frac.min(b_frac);
                                        let hi = a_frac.max(b_frac);
                                        let span = (hi - lo).max(0.008);
                                        wrap.child(
                                            div()
                                                .absolute()
                                                .top(px(5.))
                                                .left(relative(lo))
                                                .w(relative(span))
                                                .h(px(6.))
                                                .rounded_full()
                                                .bg(theme::with_alpha(theme::accent_gold(), 0.34))
                                                .border_1()
                                                .border_color(theme::with_alpha(
                                                    theme::accent_gold(),
                                                    0.72,
                                                )),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .top(px(3.))
                                                .left(relative(lo))
                                                .w(px(2.))
                                                .h(px(10.))
                                                .rounded_full()
                                                .bg(theme::accent_gold()),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .top(px(3.))
                                                .left(relative(hi))
                                                .ml(px(-2.))
                                                .w(px(2.))
                                                .h(px(10.))
                                                .rounded_full()
                                                .bg(theme::accent_gold()),
                                        )
                                    } else {
                                        wrap.child(
                                            div()
                                                .absolute()
                                                .top(px(2.))
                                                .left(relative(a_frac))
                                                .ml(px(-1.))
                                                .w(px(2.))
                                                .h(px(12.))
                                                .rounded_full()
                                                .bg(theme::accent_gold()),
                                        )
                                    }
                                },
                            ),
                    )
                    .child(
                        div()
                            .w(self.spx(38.))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child(format_mmss(self.ui.duration_secs)),
                    )
            });

        let vol_val = if self.ui.muted { 0.0 } else { self.ui.volume };
        let vol_pct = (vol_val * 100.0).round() as u32;
        let vol_ic = if self.ui.muted || vol_pct == 0 {
            Icon::VolMute
        } else if vol_pct < 40 {
            Icon::VolLow
        } else {
            Icon::VolHigh
        };

        let toggle_rt = |tab: RightTab, this: &mut Self, cx: &mut Context<Self>| {
            if this.right_tab != tab && !(this.fullscreen && tab == RightTab::Lyrics) {
                this.right_tab_anim = 0.0;
                this.right_scroll.reset();
            }
            if this.fullscreen {
                if tab == RightTab::Lyrics {
                    this.karaoke_focus = !this.karaoke_focus;
                    this.lyrics_user_cooldown = 0.0;
                } else {
                    this.fullscreen = false;
                    this.right_open = true;
                    this.right_tab = tab;
                }
            } else if this.right_open && this.right_tab == tab {
                this.right_open = false;
            } else {
                this.right_open = true;
                this.right_tab = tab;
                if tab == RightTab::Lyrics {
                    this.ensure_lyrics_for_current();
                }
            }
            cx.notify();
        };

        let sleep_label: Option<String> = if self.ui.settings.modules.sleep_timer {
            if let Some(end_ts) = self.ui.sleep_timer_end_ts {
                let rem = (end_ts - chrono::Utc::now().timestamp()).max(0) as f64;
                Some(format!("☾ {}", format_mmss(rem)))
            } else if self.ui.sleep_after_current {
                Some("☾ После трека".to_string())
            } else {
                None
            }
        } else {
            None
        };
        let show_visualizer =
            self.ui.settings.modules.visualizer && !compact && self.ui.is_playing;
        let show_bookmark = self.ui.settings.modules.bookmarks_enabled && has_track;
        let show_pip = self.ui.settings.modules.pip_lyrics;
        let pip_active = self.pip_window.is_some();

        let right = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(if compact { 4.0 } else { 8.0 }))
            .when(show_visualizer, |d| {
                d.child(
                    div()
                        .w(px(76.))
                        .h(px(24.))
                        .flex_shrink_0()
                        .rounded(px(5.))
                        .bg(rgba(0xffffff08))
                        .border_1()
                        .border_color(rgba(0xffffff12))
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .child(crate::visualizer::render_visualizer(
                            self.core.spectrum(),
                            &self.ui.settings.modules.visualizer_style,
                            theme::accent_gold(),
                            22.0,
                        )),
                )
            })
            .when(self.ui.is_playing && !compact && !show_visualizer, |d| {
                d.child(
                    div()
                        .pr_0p5()
                        .child(eq_bars(self.anim_clock, true, theme::accent_gold(), 13.0)),
                )
            })
            .when_some(sleep_label, |d, label| {
                d.child(
                    div()
                        .id(eid("pb_sleep"))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .bg(theme::with_alpha(theme::accent_gold(), 0.16))
                        .border_1()
                        .border_color(theme::with_alpha(theme::accent_gold(), 0.40))
                        .hover(|s| s.bg(theme::with_alpha(theme::accent_gold(), 0.28)))
                        .active(|s| s.opacity(0.75))
                        .cursor_pointer()
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::accent_gold())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.navigate(Page::Modules, cx);
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.core.set_sleep_timer_mins(None);
                                this.ui.sleep_timer_end_ts = None;
                                this.ui.sleep_after_current = false;
                                this.show_toast("Таймер сна отменён");
                                cx.notify();
                            }),
                        )
                        .child(label),
                )
            })
            .when(!compact, |d| {
                let dj_on = self.ui.dj_enabled;
                let dj_mixing = self.ui.dj_mixing;
                let dj_label = if dj_mixing {
                    let fx = if self.ui.dj_active_fx.is_empty() {
                        "MIX"
                    } else {
                        self.ui.dj_active_fx.as_str()
                    };
                    format!("⚡ {fx} {}%", (self.ui.dj_mix_progress * 100.0).round() as u32)
                } else if dj_on {
                    if let Some(a) = self
                        .ui
                        .current_track
                        .as_ref()
                        .and_then(|t| self.ui.dj_analyses.get(&t.id))
                        .filter(|a| a.bpm > 0.0)
                    {
                        format!("DJ {:.0} {}", a.bpm, a.camelot)
                    } else {
                        "DJ".to_string()
                    }
                } else {
                    "DJ".to_string()
                };
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .id(eid("pb_dj_btn"))
                                .px_2()
                                .py_0p5()
                                .rounded(px(5.))
                                .bg(if dj_mixing {
                                    theme::accent_gold()
                                } else if dj_on {
                                    rgba(0xffcc0028).into()
                                } else {
                                    theme::bg_chip()
                                })
                                .hover(|s| s.bg(theme::bg_chip_hover()))
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(if dj_mixing {
                                    theme::text_dark()
                                } else if dj_on {
                                    theme::accent_gold()
                                } else {
                                    theme::text_muted()
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let next = !this.ui.dj_enabled;
                                    this.ui.dj_enabled = next;
                                    let c = this.core.clone();
                                    let st = this.ui.dj_style;
                                    let sm = this.ui.dj_set_mode;
                                    let sc = this.ui.dj_transition_secs;
                                    let bm = this.ui.dj_beatmatch;
                                    if next {
                                        this.right_open = true;
                                        this.right_tab = RightTab::Queue;
                                    }
                                    this.rt.spawn(async move {
                                        c.set_dj_config(next, st, sm, sc, bm).await;
                                    });
                                    this.show_toast(if next {
                                        format!(
                                            "Club AI DJ включён ({} • {})",
                                            sm.label(),
                                            st.label()
                                        )
                                    } else {
                                        "Club AI DJ выключен".to_string()
                                    });
                                    cx.notify();
                                }))
                                .child(dj_label),
                        )
                        .when(dj_on && !dj_mixing, |row| {
                            row.child(
                                div()
                                    .id(eid("pb_dj_now"))
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(5.))
                                    .bg(rgba(0xffcc0026))
                                    .hover(|s| s.bg(theme::accent_gold()))
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::EXTRA_BOLD)
                                    .text_color(theme::accent_gold())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let c = this.core.clone();
                                        this.rt.spawn(async move { c.trigger_dj_mix_now().await });
                                        cx.notify();
                                    }))
                                    .child("⚡"),
                            )
                        }),
                )
            })
            .when(!self.ui.quality_badge.is_empty() && !compact, |d| {
                d.child(
                    div()
                        .px_2()
                        .py_0p5()
                        .rounded(px(4.))
                        .bg(theme::bg_chip())
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::accent_gold())
                        .child(self.ui.quality_badge.clone()),
                )
            })
            .when(show_bookmark, |d| {
                d.child(
                    div()
                        .id(eid("pb_bookmark"))
                        .flex_shrink_0()
                        .p_1p5()
                        .rounded_full()
                        .hover(|s| s.bg(theme::bg_row_hover()))
                        .active(|s| s.opacity(0.7))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_input_modal(
                                InputModal::AddBookmark,
                                String::new(),
                                window,
                                cx,
                            );
                        }))
                        .child(icon(Icon::Pin, 15.0, theme::text_secondary())),
                )
            })
            .when(show_pip, |d| {
                d.child(
                    div()
                        .id(eid("pb_pip"))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px_1p5()
                        .py_0p5()
                        .rounded(px(5.))
                        .bg(if pip_active {
                            theme::with_alpha(theme::accent_gold(), 0.22)
                        } else {
                            theme::bg_chip()
                        })
                        .border_1()
                        .border_color(if pip_active {
                            theme::accent_gold()
                        } else {
                            rgba(0x00000000).into()
                        })
                        .hover(|s| s.bg(theme::bg_chip_hover()))
                        .active(|s| s.opacity(0.75))
                        .cursor_pointer()
                        .text_size(px(10.5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(if pip_active {
                            theme::accent_gold()
                        } else {
                            theme::text_secondary()
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle_pip_lyrics(cx);
                        }))
                        .child("PiP"),
                )
            })
            .child(
                div()
                    .id(eid("pb_lyr"))
                    .p_1p5()
                    .rounded_full()
                    .hover(|s| s.bg(theme::bg_row_hover()))
                    .active(|s| s.opacity(0.7))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| toggle_rt(RightTab::Lyrics, this, cx)))
                    .child(icon(
                        Icon::Lyrics,
                        16.0,
                        if (self.fullscreen && self.karaoke_focus)
                            || (!self.fullscreen && self.right_open && self.right_tab == RightTab::Lyrics)
                        {
                            theme::accent_gold()
                        } else {
                            theme::text_secondary()
                        },
                    )),
            )
            .child(
                div()
                    .id(eid("pb_q"))
                    .p_1p5()
                    .rounded_full()
                    .hover(|s| s.bg(theme::bg_row_hover()))
                    .active(|s| s.opacity(0.7))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| toggle_rt(RightTab::Queue, this, cx)))
                    .child(icon(
                        Icon::Queue,
                        16.0,
                        if !self.fullscreen && self.right_open && self.right_tab == RightTab::Queue {
                            theme::accent_gold()
                        } else {
                            theme::text_secondary()
                        },
                    )),
            )
            .child(
                div()
                    .id(eid("pb_eq"))
                    .p_1p5()
                    .rounded_full()
                    .hover(|s| s.bg(theme::bg_row_hover()))
                    .active(|s| s.opacity(0.7))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| toggle_rt(RightTab::Eq, this, cx)))
                    .child(icon(
                        Icon::Eq,
                        16.0,
                        if (!self.fullscreen && self.right_open && self.right_tab == RightTab::Eq)
                            || self.ui.settings.eq.enabled
                        {
                            theme::accent_gold()
                        } else {
                            theme::text_secondary()
                        },
                    )),
            )
            .child(
                div()
                    .id(eid("pb_fs"))
                    .p_1p5()
                    .rounded_full()
                    .hover(|s| s.bg(theme::bg_row_hover()))
                    .active(|s| s.opacity(0.7))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.fullscreen = !this.fullscreen;
                        if this.fullscreen {
                            this.ensure_lyrics_for_current();
                        }
                        cx.notify();
                    }))
                    .child(icon(
                        Icon::Fullscreen,
                        15.0,
                        if self.fullscreen {
                            theme::accent_gold()
                        } else {
                            theme::text_secondary()
                        },
                    )),
            )
            .child(
                div()
                    .id(eid("pb_mute"))
                    .p_1p5()
                    .rounded_full()
                    .hover(|s| s.bg(theme::bg_row_hover()))
                    .active(|s| s.opacity(0.7))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.core.toggle_mute();
                        cx.notify();
                    }))
                    .child(icon(vol_ic, 16.0, theme::white())),
            )
            .child(
                div()
                    .id(eid("vol_wheel_wrap"))
                    .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                        let dy = match ev.delta {
                            gpui::ScrollDelta::Lines(d) => d.y,
                            gpui::ScrollDelta::Pixels(p) => f32::from(p.y) / 36.0,
                        };
                        if dy.abs() > 0.01 {
                            cx.stop_propagation();
                            let step = if this.ui.volume <= 0.12 { 0.01 } else { 0.03 };
                            let next = (this.ui.volume + dy.signum() * step).clamp(0.0, 1.0);
                            this.core.set_volume(next);
                            this.ui.volume = next;
                            this.ui.muted = false;
                            cx.notify();
                        }
                    }))
                    .child(bar_slider(
                        eid("vol_bar"),
                        self.vol_visual.clamp(0.0, 1.0),
                        16.0,
                        theme::white(),
                        rgba(0xffffff28).into(),
                        Some(if compact { self.s(64.0) } else { self.s(88.0) }),
                        cx.listener(|this, &ratio: &f32, _, cx| {
                            this.core.set_volume(ratio);
                            this.ui.volume = ratio;
                            this.vol_visual = ratio;
                            cx.notify();
                        }),
                    )),
            )
            .when(!compact, |d| {
                d.child(
                    div()
                        .w(self.spx(40.))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .flex()
                        .justify_end()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child(format!("{vol_pct}%")),
                )
            });

        div()
            .relative()
            .h(self.spx(76.))
            .w_full()
            .flex_shrink_0()
            .px_4()
            .bg(if translucent {
                rgba(0x0000005c).into()
            } else {
                theme::bg_outer()
            })
            .when(translucent, |d| d.border_t_1().border_color(rgba(0xffffff10)))
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .when(self.ui.settings.snow_effect, |d| {
                d.child(crate::snow::render_snow_cap(23, 10.5, 12.0))
            })
            .child(left_slot)
            .child(center)
            .child(right)
    }

}
