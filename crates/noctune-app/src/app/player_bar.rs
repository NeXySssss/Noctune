use super::types::*;
use super::NoctuneApp;
use crate::icons::{icon, Icon};
use crate::theme::{self, format_mmss};
use crate::widgets::bar_slider;
use gpui::{
    div, linear_color_stop, linear_gradient, prelude::*, px, relative, rgb, rgba, Context,
    FontFeatures, FontWeight, Hsla, MouseButton, SharedString,
};
use std::sync::{Arc, LazyLock};

fn player_tabular_nums() -> FontFeatures {
    static TNUM: LazyLock<FontFeatures> =
        LazyLock::new(|| FontFeatures(Arc::new(vec![("tnum".into(), 1)])));
    TNUM.clone()
}
use noctune_cache::RepeatMode;

impl NoctuneApp {
    // Clip the two metadata rows together. Transport controls stay outside this layer.
    pub(super) fn track_slide(
        &self, current: impl IntoElement, size: f32, radius: f32,
    ) -> gpui::Div {
        let frame = div().relative().flex_1().min_w_0().h(self.spx(size)).overflow_hidden();
        let row = div().size_full().flex().items_center().child(current);
        let Some(old) = &self.departing_track else {
            return frame.child(row);
        };
        let t = theme::smoothstep(self.track_swap_anim);
        let shift = self.s(32.0) * self.track_direction;
        frame.child(
            div().absolute().top_0().left(px(-shift * t)).size_full()
                .flex().items_center().gap_2p5().opacity(1.0 - t)
                .child(self.cover_img(old.cover_url(100), size, radius))
                .child(div().flex_1().min_w_0().flex().flex_col()
                    .child(div().truncate().text_sm().font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::white()).child(old.display_title()))
                    .child(div().truncate().text_xs().text_color(theme::text_secondary())
                        .child(old.artist_names()))),
        ).child(row.relative().left(px(shift * (1.0 - t))).opacity(t))
    }

    // ─────────────────────────── Bottom Player Bar (Symmetric 3-Column) ───────────────────────────

    pub(super) fn render_player_bar(
        &self,
        id_prefix: &'static str,
        translucent: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cur = self.ui.current_track.as_ref();
        let eid = |name: &str| SharedString::from(format!("{id_prefix}_{name}"));
        let ui_scale = if self.ui_scale.is_finite() {
            self.ui_scale.clamp(0.75, 1.50)
        } else {
            1.0
        };
        let center_w = (self.viewport_w * 0.36)
            .clamp(300.0, 560.0)
            .min((self.viewport_w - 280.0).max(240.0));
        let side_budget = ((self.viewport_w - center_w - self.s(56.0)) * 0.5).max(110.0);
        let eff_side = side_budget / ui_scale;
        let compact = eff_side < 245.0;

        let jam_active = self.ui.jam.role != noctune_core::jam::JamRole::Off;
        let sleep_label: Option<String> = if self.ui.settings.modules.sleep_timer {
            if let Some(end_ts) = self.ui.sleep_timer_end_ts {
                let rem = (end_ts - chrono::Utc::now().timestamp()).max(0) as f64;
                Some(format_mmss(rem))
            } else if self.ui.sleep_after_current {
                Some("После трека".to_string())
            } else {
                None
            }
        } else {
            None
        };

        let gap_base = if compact { 3.0 } else { 6.0 };
        let gap_px = self.s(gap_base);
        let vol_base = if eff_side < 200.0 {
            54.0
        } else if eff_side < 290.0 {
            70.0
        } else {
            86.0
        };
        let vol_w = self.s(vol_base);
        // Right-cluster budget is computed in unscaled logical units (`eff_side`) and every
        // rendered right-cluster control scales uniformly via `self.s` / `self.spx` (plus GPUI rem).
        let mut show_lyr_btn = true;
        let mut show_q_btn = true;
        let mut show_fs_btn = true;
        let mut show_devices_btn = true;
        let mut show_vol_bar = true;
        let mut used_w = super::connect_ui::classic_base_controls_width(vol_base, gap_base);
        if used_w > eff_side {
            if id_prefix == "fs" {
                show_q_btn = false;
            } else {
                show_fs_btn = false;
            }
            used_w -= 28.0 + gap_base;
        }
        if used_w > eff_side {
            if show_q_btn {
                show_q_btn = false;
            } else {
                show_fs_btn = false;
            }
            used_w -= 28.0 + gap_base;
        }
        if used_w > eff_side {
            show_lyr_btn = false;
            used_w -= 28.0 + gap_base;
        }
        if used_w > eff_side {
            show_vol_bar = false;
            used_w -= vol_base + gap_base;
        }
        if used_w > eff_side {
            show_devices_btn = false;
            used_w -= 28.0 + gap_base;
        }
        if jam_active {
            used_w += 110.0 + gap_base;
        }
        if let Some(ref lbl) = sleep_label {
            let sleep_w = if lbl.chars().count() > 6 { 98.0 } else { 62.0 } + gap_base;
            used_w += sleep_w;
        }
        let dj_active = self.ui.dj_enabled || self.ui.dj_mixing;
        let dj_est_w = if self.ui.dj_mixing {
            100.0
        } else if self.ui.dj_enabled {
            118.0
        } else {
            52.0
        };
        let show_eq_btn = if eff_side >= 210.0 && used_w + 28.0 + gap_base <= eff_side {
            used_w += 28.0 + gap_base;
            true
        } else {
            false
        };
        // Keep active DJ status prioritized over secondary pills while still fitting inside eff_side
        let mut show_dj = false;
        if dj_active && eff_side >= 280.0 && used_w + dj_est_w + gap_base <= eff_side {
            used_w += dj_est_w + gap_base;
            show_dj = true;
        }
        let show_viz_btn = if self.ui.settings.modules.visualizer
            && id_prefix == "main"
            && eff_side >= 235.0
            && used_w + 28.0 + gap_base <= eff_side
        {
            used_w += 28.0 + gap_base;
            true
        } else {
            false
        };
        let show_sleep_quick = if self.ui.settings.modules.sleep_timer
            && sleep_label.is_none()
            && eff_side >= 245.0
            && used_w + 54.0 + gap_base <= eff_side
        {
            used_w += 54.0 + gap_base;
            true
        } else {
            false
        };
        let badge_est_w = if self.ui.quality_badge.chars().count() > 6 {
            84.0
        } else {
            52.0
        };
        let show_badge = if !self.ui.quality_badge.is_empty()
            && eff_side >= 310.0
            && used_w + badge_est_w + gap_base <= eff_side
        {
            used_w += badge_est_w + gap_base;
            true
        } else {
            false
        };
        let show_vol_pct = if show_vol_bar
            && eff_side >= 310.0
            && used_w + 36.0 + gap_base <= eff_side
        {
            used_w += 36.0 + gap_base;
            true
        } else {
            false
        };
        if !dj_active && eff_side >= 370.0 && used_w + dj_est_w + gap_base <= eff_side {
            show_dj = true;
        }

        let dj_next = if self.ui.dj_mixing {
            self.ui
                .dj_next_track
                .as_ref()
                .or_else(|| self.ui.queue.get(self.ui.queue_index + 1))
        } else {
            None
        };
        let btn_sz = if compact { 24.0 } else { 26.0 };
        let cover_box_h = if compact { 46.0 } else { 52.0 };
        let btn_radius = if compact { 6.0 } else { 7.0 };
        let ic_sz = if compact { 12.5 } else { 13.5 };
        let show_wave_btn = eff_side >= 215.0;
        let show_more_btn = eff_side >= 260.0;
        let rail_btn = |id: SharedString,
                        bg: Hsla,
                        hover_bg: Hsla,
                        border: Hsla,
                        ic: Icon,
                        ic_col: Hsla| {
            div()
                .id(id)
                .size(self.spx(btn_sz))
                .flex_shrink_0()
                .rounded(self.spx(btn_radius))
                .bg(bg)
                .border_1()
                .border_color(border)
                .hover(move |s| s.bg(hover_bg))
                .active(|s| s.opacity(0.72))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .child(icon(ic, self.s(ic_sz), ic_col))
        };
        let icon_btn = |id: SharedString, ic: Icon, ic_col: Hsla| {
            div()
                .id(id)
                .size(self.spx(28.))
                .flex_shrink_0()
                .rounded(self.spx(7.))
                .flex()
                .items_center()
                .justify_center()
                .hover(|s| s.bg(theme::bg_row_hover()))
                .active(|s| s.opacity(0.72))
                .cursor_pointer()
                .child(icon(ic, self.s(16.0), ic_col))
        };

        let action_rail = cur.map(|tr| {
            let liked = self.ui.liked_ids.contains(&tr.id);
            let disliked = self.ui.disliked_ids.contains(&tr.id);
            let tr_like = tr.clone();
            let tr_dis = tr.clone();
            let is_wave = self.ui.wave_active && !self.ui.wave_generative_active;
            let is_gen = self.ui.wave_generative_active;
            let (like_bg, like_hv, like_bc, like_ic, like_col) = if liked {
                (
                    theme::with_alpha(theme::heart_red(), 0.16),
                    theme::with_alpha(theme::heart_red(), 0.26),
                    theme::with_alpha(theme::heart_red(), 0.36),
                    Icon::HeartFilled,
                    theme::heart_red(),
                )
            } else {
                (
                    theme::bg_chip(),
                    theme::bg_chip_hover(),
                    theme::hairline(),
                    Icon::HeartOutline,
                    theme::text_secondary(),
                )
            };
            let (dis_bg, dis_hv, dis_bc, dis_col) = if disliked {
                (
                    theme::with_alpha(theme::danger_red(), 0.18),
                    theme::with_alpha(theme::danger_red(), 0.28),
                    theme::with_alpha(theme::danger_red(), 0.42),
                    theme::danger_red(),
                )
            } else {
                (
                    theme::bg_chip(),
                    theme::with_alpha(theme::danger_red(), 0.18),
                    theme::hairline(),
                    theme::text_secondary(),
                )
            };

            let wave_btn = if is_wave {
                rail_btn(
                    eid("pb_save_wave"),
                    theme::with_alpha(theme::accent_gold(), 0.16),
                    theme::with_alpha(theme::accent_gold(), 0.26),
                    theme::with_alpha(theme::accent_gold(), 0.36),
                    Icon::StarFilled,
                    theme::accent_gold(),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_save_current_wave_modal(window, cx);
                }))
            } else {
                rail_btn(
                    eid("pb_continue_wave"),
                    theme::bg_chip(),
                    theme::with_alpha(theme::accent_gold(), 0.18),
                    theme::hairline(),
                    Icon::Wave,
                    if is_gen {
                        theme::accent_gold()
                    } else {
                        theme::text_secondary()
                    },
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if is_gen {
                        this.fullscreen = false;
                        this.navigate(Page::Wave, cx);
                    } else {
                        let c = this.core.clone();
                        this.rt.spawn(async move {
                            c.continue_wave_from_current_track().await;
                        });
                        cx.notify();
                    }
                }))
            };

            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    rail_btn(
                        eid("pb_like"),
                        like_bg,
                        like_hv,
                        like_bc,
                        like_ic,
                        like_col,
                    )
                    .on_click(cx.listener(move |this, _, _, _| {
                        let c = this.core.clone();
                        let t = tr_like.clone();
                        this.rt.spawn(async move { c.toggle_like_track(t).await });
                    })),
                )
                .child(
                    rail_btn(
                        eid("pb_dislike"),
                        dis_bg,
                        dis_hv,
                        dis_bc,
                        Icon::Dislike,
                        dis_col,
                    )
                    .on_click(cx.listener(move |this, _, _, _| {
                        let c = this.core.clone();
                        let t = tr_dis.clone();
                        this.rt.spawn(async move { c.dislike_track(t).await });
                    })),
                )
                .when(show_wave_btn, |d| d.child(wave_btn))
                .when(show_more_btn, |d| {
                    d.child(
                        rail_btn(
                            eid("pb_more"),
                            theme::bg_chip(),
                            theme::bg_chip_hover(),
                            theme::hairline(),
                            Icon::More,
                            theme::text_secondary(),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.open_current_track_menu(ev.position, cx);
                            }),
                        ),
                    )
                })
        });

        let left = if let (Some(tr_a), Some(tr_b)) = (cur, dj_next) {
            // Smooth Zero-Jitter Live AI DJ Morph: [Трек A] ››› [Трек B]
            let p = if self.dj_mix_visual_prog.is_finite() {
                self.dj_mix_visual_prog.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let pe = theme::ease_in_out_cubic(p);
            let op_a = (1.0 - 0.55 * pe).clamp(0.42, 1.0);
            let op_b = (0.45 + 0.55 * pe).clamp(0.45, 1.0);
            let cover_sz = if compact { 34.0 } else { 38.0 };
            let wave = self.anim_clock * 3.8;
            let chev_op = |idx: f32| -> f32 {
                let v = 0.5 + 0.5 * (wave - idx * 1.15).cos();
                0.28 + 0.72 * v
            };
            let accent = theme::accent_gold();
            let accent2 = theme::accent_secondary();
            let alb_a = tr_a.albums.first().map(|a| a.id.clone()).filter(|s| !s.is_empty());
            let art_a = tr_a.artists.first().map(|a| a.id.clone()).filter(|s| !s.is_empty());
            let alb_b = tr_b.albums.first().map(|a| a.id.clone()).filter(|s| !s.is_empty());
            let art_b = tr_b.artists.first().map(|a| a.id.clone()).filter(|s| !s.is_empty());
            let tr_b_rmb = tr_b.clone();
            let next_q_idx = self.ui.queue_index + 1;
            let origin_a = self.track_origin_badge(tr_a, Some(tr_a.id.as_str()));
            let origin_b = self.track_origin_badge(tr_b, Some(tr_a.id.as_str()));

            div()
                .flex_1()
                .h(self.spx(cover_box_h))
                .min_w_0()
                .overflow_hidden()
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
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.open_current_track_menu(ev.position, cx);
                    }),
                )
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
                                .id(eid("pb_dj_a_cov"))
                                .flex_shrink_0()
                                .cursor_pointer()
                                .hover(|s| s.opacity(0.88))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.fullscreen = !this.fullscreen;
                                    if this.fullscreen {
                                        this.ensure_lyrics_for_current();
                                    }
                                    cx.notify();
                                }))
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
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .id(eid("pb_dj_a_title"))
                                                .min_w_0()
                                                .truncate()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme::white())
                                                .when_some(alb_a, |d, aid| {
                                                    d.cursor_pointer()
                                                        .hover(|s| s.underline())
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.fullscreen = false;
                                                            this.navigate(Page::Album(aid.clone()), cx);
                                                        }))
                                                })
                                                .child(tr_a.display_title()),
                                        )
                                        .when_some(origin_a, |d, (lbl, is_yt)| {
                                            d.child(self.render_source_pill(lbl, is_yt, lbl == "FLAC"))
                                        }),
                                )
                                .child(
                                    div()
                                        .id(eid("pb_dj_a_art"))
                                        .truncate()
                                        .text_size(px(10.0))
                                        .text_color(theme::text_secondary())
                                        .when_some(art_a, |d, aid| {
                                            d.cursor_pointer()
                                                .hover(|s| s.text_color(theme::white()).underline())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.fullscreen = false;
                                                    this.navigate(Page::Artist(aid.clone()), cx);
                                                }))
                                        })
                                        .child(tr_a.artist_names()),
                                ),
                        ),
                )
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
                                .child(div().text_color(accent).opacity(chev_op(0.0)).child("›"))
                                .child(
                                    div()
                                        .text_color(theme::lerp_hsla(accent, accent2, 0.5))
                                        .opacity(chev_op(1.0))
                                        .child("›"),
                                )
                                .child(div().text_color(accent2).opacity(chev_op(2.0)).child("›")),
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
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .opacity(op_b)
                        .flex()
                        .items_center()
                        .gap_2()
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.open_track_context_menu(
                                    tr_b_rmb.clone(),
                                    next_q_idx,
                                    None,
                                    ev.position,
                                    cx,
                                );
                            }),
                        )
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
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .id(eid("pb_dj_b_title"))
                                                .min_w_0()
                                                .truncate()
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(accent)
                                                .when_some(alb_b, |d, aid| {
                                                    d.cursor_pointer()
                                                        .hover(|s| s.underline())
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.fullscreen = false;
                                                            this.navigate(Page::Album(aid.clone()), cx);
                                                        }))
                                                })
                                                .child(tr_b.display_title()),
                                        )
                                        .when_some(origin_b, |d, (lbl, is_yt)| {
                                            d.child(self.render_source_pill(lbl, is_yt, lbl == "FLAC"))
                                        }),
                                )
                                .child(
                                    div()
                                        .id(eid("pb_dj_b_art"))
                                        .truncate()
                                        .text_size(px(10.0))
                                        .text_color(theme::white())
                                        .when_some(art_b, |d, aid| {
                                            d.cursor_pointer()
                                                .hover(|s| s.underline())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.fullscreen = false;
                                                    this.navigate(Page::Artist(aid.clone()), cx);
                                                }))
                                        })
                                        .child(tr_b.artist_names()),
                                ),
                        ),
                )
        } else if let Some(tr) = cur {
            let first_alb = tr.albums.first().map(|a| a.id.clone()).filter(|s| !s.is_empty());
            let mut artists_row = div()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .items_center()
                .text_xs()
                .text_color(theme::text_secondary());
            if tr.artists.is_empty() {
                artists_row = artists_row.child(div().min_w_0().truncate().child(tr.artist_names()));
            } else if tr.artists.len() == 1 {
                let art = &tr.artists[0];
                let aid = art.id.clone();
                artists_row = artists_row.child(
                    div()
                        .id(eid("pb_art_0"))
                        .min_w_0()
                        .truncate()
                        .when(!aid.is_empty(), |d| {
                            d.cursor_pointer()
                                .hover(|s| s.text_color(theme::white()).underline())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.fullscreen = false;
                                    this.navigate(Page::Artist(aid.clone()), cx);
                                }))
                        })
                        .child(art.name.clone()),
                );
            } else {
                for (ai, art) in tr.artists.iter().enumerate() {
                    if ai > 0 {
                        artists_row = artists_row.child(
                            div().flex_shrink_0().mr_1().child(","),
                        );
                    }
                    let aid = art.id.clone();
                    artists_row = artists_row.child(
                        div()
                            .id(eid(&format!("pb_art_{ai}")))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .when(!aid.is_empty(), |d| {
                                d.cursor_pointer()
                                    .hover(|s| s.text_color(theme::white()).underline())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.fullscreen = false;
                                        this.navigate(Page::Artist(aid.clone()), cx);
                                    }))
                            })
                            .child(art.name.clone()),
                    );
                }
            }

            // Suppress redundant non-YT codec pill (`[FLAC]`, `[AAC]`, `[MP3]`, ...) when the
            // right side already displays the full honest quality badge. Keep YT origin pills.
            let origin_pill = self
                .track_origin_badge(tr, Some(tr.id.as_str()))
                .filter(|(_, is_yt)| *is_yt || !show_badge);
            let extra_uncensor_badge = self
                .ui
                .current_track_uncensor_badge
                .clone()
                .filter(|b| {
                    !b.is_empty()
                        && !matches!(
                            b.as_str(),
                            "YT" | "ТОЛЬКО YT" | "YT FALLBACK" | "ЯМ → YT" | "YT UNCUT" | "ЯМ · UNCUT"
                        )
                });
            // Keep short track titles uncrushed: put origin/uncensor badges on the artist row
            // whenever uncensor is present or the left cluster is tight.
            let badges_on_artist_row =
                extra_uncensor_badge.is_some() || compact || eff_side < 380.0;
            let title_origin_pill = (!badges_on_artist_row).then_some(origin_pill).flatten();
            let artist_origin_pill = badges_on_artist_row.then_some(origin_pill).flatten();
            let metadata = div()
                .flex_1()
                .h(self.spx(cover_box_h))
                .min_w_0()
                .overflow_hidden()
                .flex()
                .items_center()
                .gap_2p5()
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.open_current_track_menu(ev.position, cx);
                    }),
                )
                .child(
                    div()
                        .id(eid("pb_cover_fs"))
                        .size(self.spx(cover_box_h))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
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
                            tr.cover_url(100),
                            cover_box_h,
                            if compact { 6.0 } else { 7.0 },
                        )),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .justify_center()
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
                                .when_some(title_origin_pill, |d, (lbl, is_yt)| {
                                    d.child(self.render_source_pill(lbl, is_yt, lbl == "FLAC"))
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .min_w_0()
                                .child(artists_row.min_w_0())
                                .when_some(artist_origin_pill, |d, (lbl, is_yt)| {
                                    d.child(self.render_source_pill(lbl, is_yt, lbl == "FLAC"))
                                })
                                .when_some(extra_uncensor_badge, |d, badge| {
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
                                            .bg(theme::with_alpha(pill_col, 0.14))
                                            .text_size(px(9.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(pill_col)
                                            .child(badge),
                                    )
                                }),
                        ),
                );
            self.track_slide(metadata, cover_box_h, if compact { 6.0 } else { 7.0 })
        } else {
            div()
                .flex_1()
                .h(self.spx(cover_box_h))
                .min_w_0()
                .overflow_hidden()
                .flex()
                .items_center()
                .gap_2p5()
                .child(self.cover_img(None, cover_box_h, if compact { 6.0 } else { 7.0 }))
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
                                .child(format!("Нажми Play для {}", self.wave_label_gen())),
                        ),
                )
        };

        let cat_jam_bpm = cur.and_then(|tr| {
            if self.ui.settings.modules.cat_jam && eff_side >= 340.0 {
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
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .gap_2p5()
            .child(left)
            .when_some(action_rail, |d, rail| d.child(rail))
            .when_some(cat_jam_bpm, |d, bpm| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(crate::cat_jam::render_cat_jam(
                            self.anim_clock,
                            bpm,
                            self.ui.is_playing,
                            theme::accent_gold(),
                            26.0,
                        )),
                )
            });

        let repeat_ic = match self.ui.repeat {
            RepeatMode::Track => Icon::RepeatOne,
            _ => Icon::Repeat,
        };
        let prog = self.seek_progress();
        let has_track = cur.is_some();
        let ab_enabled = self.ui.settings.modules.ab_loop;
        let (ab_label, ab_active, ab_pending) = match (self.ui.ab_loop_a, self.ui.ab_loop_b) {
            (Some(_), Some(_)) => ("A↔B", true, false),
            (Some(_), None) => ("A…", false, true),
            _ => ("A–B", false, false),
        };

        let is_jam_guest = self.ui.jam.role == noctune_core::jam::JamRole::Guest;
        let center = div()
            .w(px(center_w))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .items_center()
            .gap_1p5()
            .child(
                div()
                    .w_full()
                    .when(is_jam_guest, |d| d.opacity(0.72))
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(
                                div()
                                    .id(eid("pb_shuf"))
                                    .relative()
                                    .h(px(28.))
                                    .min_w(px(28.))
                                    .px_1p5()
                                    .rounded(px(7.))
                                    .when(self.ui.smart_shuffle, |d| {
                                        d.bg(theme::with_alpha(theme::accent_secondary(), 0.14))
                                    })
                                    .hover(|s| s.bg(theme::bg_row_hover()))
                                    .active(|s| s.opacity(0.72))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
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
                                            theme::accent_secondary()
                                        } else if self.ui.shuffle {
                                            theme::accent_gold()
                                        } else {
                                            theme::text_secondary()
                                        },
                                    ))
                                    .when(self.ui.smart_shuffle, |d| {
                                        d.child(icon(
                                            Icon::StarFilled,
                                            9.0,
                                            theme::accent_secondary(),
                                        ))
                                    }),
                            )
                            .child(icon_btn(eid("pb_prev"), Icon::Prev, theme::white()).on_click(
                                cx.listener(|this, _, _, _| {
                                    let c = this.core.clone();
                                    this.rt.spawn(async move { c.prev_track().await });
                                }),
                            )),
                    )
                    .child(
                        div()
                            .id(eid("pb_play"))
                            .size(px(36.))
                            .flex_shrink_0()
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
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .justify_start()
                            .gap_2()
                            .child(icon_btn(eid("pb_next"), Icon::Next, theme::white()).on_click(
                                cx.listener(|this, _, _, _| {
                                    let c = this.core.clone();
                                    this.rt.spawn(async move { c.next_track().await });
                                }),
                            ))
                            .child(
                                icon_btn(
                                    eid("pb_rep"),
                                    repeat_ic,
                                    if self.ui.repeat != RepeatMode::None {
                                        theme::accent_gold()
                                    } else {
                                        theme::text_secondary()
                                    },
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let next = this.ui.repeat.cycle();
                                    this.core.set_repeat(next);
                                    this.ui.repeat = next;
                                    cx.notify();
                                })),
                            )
                            .when(ab_enabled, |d| {
                                d.child(
                                    div()
                                        .id(eid("pb_ab_loop"))
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .h(px(22.))
                                        .px_1p5()
                                        .rounded(px(5.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .bg(if ab_active || ab_pending {
                                            theme::with_alpha(theme::accent_gold(), 0.14)
                                        } else {
                                            rgba(0x00000000).into()
                                        })
                                        .hover(|s| {
                                            if ab_active || ab_pending {
                                                s.bg(theme::with_alpha(theme::accent_gold(), 0.24))
                                            } else {
                                                s.text_color(theme::white())
                                            }
                                        })
                                        .active(|s| s.opacity(0.75))
                                        .cursor_pointer()
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(if ab_active || ab_pending {
                                            theme::accent_gold()
                                        } else {
                                            theme::text_muted()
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
                    ),
            )
            .child(if self.ui.dj_mixing {
                let p = if self.dj_mix_visual_prog.is_finite() {
                    self.dj_mix_visual_prog.clamp(0.0, 1.0)
                } else {
                    0.0
                };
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
                            .bg(theme::with_alpha(theme::accent_gold(), 0.16))
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_size(px(10.0))
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(theme::accent_gold())
                            .whitespace_nowrap()
                            .child(icon(Icon::Sparkles, 10.5, theme::accent_gold()))
                            .child("AI DJ"),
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
                            .h(self.spx(16.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_end()
                            .whitespace_nowrap()
                            .font_features(player_tabular_nums())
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
                                self.s(16.0),
                                theme::white(),
                                rgba(0xffffff28).into(),
                                None,
                                cx.listener(move |this, &ratio: &f32, _, cx| {
                                    this.request_seek_ratio(ratio, cx);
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
                                                .top(px(6.))
                                                .left(relative(lo))
                                                .w(relative(span))
                                                .h(px(4.))
                                                .rounded_full()
                                                .bg(theme::with_alpha(theme::accent_gold(), 0.34)),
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
                            .h(self.spx(16.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_start()
                            .whitespace_nowrap()
                            .font_features(player_tabular_nums())
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child(format_mmss(self.ui.duration_secs)),
                    )
            });

        let is_remote = self.ui.connect.target.is_remote();
        let (vol_visual_eff, vol_muted_eff, vol_pct) =
            super::connect_ui::connect_active_volume_state(
                is_remote,
                self.ui.connect.active_device_volume,
                self.ui.connect.active_device_muted,
                self.vol_visual,
                self.ui.muted,
            );
        let vol_ic = if vol_muted_eff || vol_pct == 0 {
            Icon::VolMute
        } else if vol_pct < 40 {
            Icon::VolLow
        } else {
            Icon::VolHigh
        };

        let toggle_rt = |tab: RightTab, this: &mut Self, cx: &mut Context<Self>| {
            if this.fullscreen {
                if tab == RightTab::Lyrics {
                    this.karaoke_focus = !this.karaoke_focus;
                    this.lyrics_user_cooldown = 0.0;
                    cx.notify();
                } else {
                    this.fullscreen = false;
                    this.right_open = true;
                    this.switch_right_tab(tab, cx);
                }
            } else if this.right_open && this.right_tab == tab {
                this.right_open = false;
                cx.notify();
            } else {
                this.right_open = true;
                if tab == RightTab::Lyrics {
                    this.ensure_lyrics_for_current();
                }
                this.switch_right_tab(tab, cx);
            }
        };

        let right = div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(gap_px))
            .when(jam_active, |d| {
                let role = self.ui.jam.role;
                let peers = self.ui.jam.peer_count;
                let role_lbl = match role {
                    noctune_core::jam::JamRole::Host => {
                        if peers > 0 {
                            format!("Jam Хост · {peers}")
                        } else {
                            "Jam Хост".to_string()
                        }
                    }
                    noctune_core::jam::JamRole::Guest => {
                        if peers > 0 {
                            format!("Jam Гость · {peers}")
                        } else {
                            "Jam Гость".to_string()
                        }
                    }
                    noctune_core::jam::JamRole::Off => String::new(),
                };
                let jam_col = if role == noctune_core::jam::JamRole::Host {
                    theme::accent_gold()
                } else {
                    theme::badge_green()
                };
                let share_code = if !self.ui.jam.room_url.is_empty() {
                    self.ui.jam.room_url.clone()
                } else {
                    self.ui.jam.room_code.clone()
                };
                d.child(
                    div()
                        .id(eid("pb_jam"))
                        .flex_shrink_0()
                        .h(self.spx(24.))
                        .pl_2()
                        .pr_1()
                        .rounded(self.spx(6.))
                        .bg(theme::with_alpha(jam_col, 0.14))
                        .border_1()
                        .border_color(theme::with_alpha(jam_col, 0.34))
                        .hover(move |s| s.bg(theme::with_alpha(jam_col, 0.24)))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_1()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if role == noctune_core::jam::JamRole::Guest {
                                this.fullscreen = false;
                                this.navigate(Page::Wave, cx);
                            } else if !share_code.is_empty() {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    share_code.clone(),
                                ));
                                this.show_toast("Код комнаты Jam скопирован");
                                cx.notify();
                            } else {
                                this.fullscreen = false;
                                this.modules_tab = ModulesTab::Sync;
                                this.expanded_module = Some("jam");
                                this.navigate(Page::Modules, cx);
                            }
                        }))
                        .child(icon(Icon::Link, self.s(11.0), jam_col))
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_size(self.spx(10.5))
                                .font_weight(FontWeight::BOLD)
                                .text_color(jam_col)
                                .child(role_lbl),
                        )
                        .child(
                            div()
                                .id(eid("pb_jam_stop"))
                                .size(self.spx(16.))
                                .rounded_full()
                                .hover(|s| s.bg(rgba(0xffffff22)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.core.stop_jam();
                                    this.show_toast("Jam-комната отключена");
                                    cx.notify();
                                }))
                                .child(icon(Icon::Close, self.s(9.5), jam_col)),
                        ),
                )
            })
            .when_some(sleep_label, |d, label| {
                d.child(
                    div()
                        .id(eid("pb_sleep"))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_1()
                        .h(self.spx(24.))
                        .px_2()
                        .rounded(self.spx(6.))
                        .bg(theme::with_alpha(theme::accent_gold(), 0.14))
                        .hover(|s| s.bg(theme::with_alpha(theme::accent_gold(), 0.24)))
                        .active(|s| s.opacity(0.75))
                        .cursor_pointer()
                        .text_size(self.spx(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::accent_gold())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.fullscreen = false;
                            this.modules_tab = ModulesTab::Audio;
                            this.expanded_module = Some("sleep_timer");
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
                        .child(icon(Icon::History, self.s(11.0), theme::accent_gold()))
                        .child(label),
                )
            })
            .when(show_sleep_quick, |d| {
                d.child(
                    div()
                        .id(eid("pb_sleep_quick"))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_1()
                        .h(self.spx(24.))
                        .px_2()
                        .rounded(self.spx(6.))
                        .bg(theme::bg_chip())
                        .hover(|s| s.bg(theme::bg_chip_hover()).text_color(theme::white()))
                        .active(|s| s.opacity(0.75))
                        .cursor_pointer()
                        .text_size(self.spx(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_secondary())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.fullscreen = false;
                            this.modules_tab = ModulesTab::Audio;
                            this.expanded_module = Some("sleep_timer");
                            this.navigate(Page::Modules, cx);
                        }))
                        .child(icon(Icon::History, self.s(11.0), theme::text_secondary()))
                        .child("Сон"),
                )
            })
            .when(show_dj, |d| {
                let dj_on = self.ui.dj_enabled;
                let dj_mixing = self.ui.dj_mixing;
                let dj_label = if dj_mixing {
                    let fx = if self.ui.dj_active_fx.is_empty() {
                        "MIX"
                    } else {
                        self.ui.dj_active_fx.as_str()
                    };
                    let p = if self.dj_mix_visual_prog.is_finite() {
                        self.dj_mix_visual_prog.clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    format!("{fx} {}%", (p * 100.0).round() as u32)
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
                let dj_fg = if dj_mixing {
                    theme::text_on_accent()
                } else if dj_on {
                    theme::accent_gold()
                } else {
                    theme::text_muted()
                };
                d.child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .id(eid("pb_dj_btn"))
                                .h(self.spx(24.))
                                .px_2()
                                .rounded(self.spx(6.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap_1()
                                .bg(if dj_mixing {
                                    theme::accent_gold()
                                } else if dj_on {
                                    theme::with_alpha(theme::accent_gold(), 0.16)
                                } else {
                                    theme::bg_chip()
                                })
                                .hover(|s| {
                                    if dj_mixing {
                                        s.bg(theme::accent_gold_hover())
                                    } else {
                                        s.bg(theme::bg_chip_hover())
                                    }
                                })
                                .cursor_pointer()
                                .whitespace_nowrap()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(dj_fg)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let next = !this.ui.dj_enabled;
                                    this.ui.dj_enabled = next;
                                    let c = this.core.clone();
                                    let st = this.ui.dj_style;
                                    let sm = this.ui.dj_set_mode;
                                    let sc = this.ui.dj_transition_secs;
                                    let bm = this.ui.dj_beatmatch;
                                    if next {
                                        this.fullscreen = false;
                                        this.right_open = true;
                                        this.switch_right_tab(RightTab::Queue, cx);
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
                                .child(icon(Icon::Sparkles, self.s(11.5), dj_fg))
                                .child(dj_label),
                        )
                        .when(dj_on && !dj_mixing, |row| {
                            row.child(
                                div()
                                    .id(eid("pb_dj_now"))
                                    .h(self.spx(24.))
                                    .px_1p5()
                                    .rounded(self.spx(6.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(theme::with_alpha(theme::accent_gold(), 0.16))
                                    .hover(|s| {
                                        s.bg(theme::accent_gold())
                                            .text_color(theme::text_on_accent())
                                    })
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
            .when(show_badge, |d| {
                let badge_col = self.quality_badge_color();
                d.child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .h(self.spx(24.))
                        .px_2()
                        .rounded(self.spx(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(theme::with_alpha(badge_col, 0.16))
                        .border_1()
                        .border_color(theme::with_alpha(badge_col, 0.40))
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(badge_col)
                        .child(self.ui.quality_badge.clone()),
                )
            })
            .when(show_viz_btn && id_prefix == "main", |d| {
                let viz_open = self.visualizer_dock_open;
                d.child(
                    icon_btn(
                        eid("pb_viz"),
                        Icon::Visualizer,
                        if viz_open {
                            theme::accent_gold()
                        } else {
                            theme::text_secondary()
                        },
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.visualizer_dock_open = !this.visualizer_dock_open;
                        cx.notify();
                    })),
                )
            })
            .when(show_lyr_btn, |d| {
                d.child(
                    icon_btn(
                        eid("pb_lyr"),
                        Icon::Lyrics,
                        if (self.fullscreen && self.karaoke_focus)
                            || (!self.fullscreen
                                && self.right_open
                                && self.right_tab == RightTab::Lyrics)
                        {
                            theme::accent_gold()
                        } else {
                            theme::text_secondary()
                        },
                    )
                    .on_click(
                        cx.listener(move |this, _, _, cx| toggle_rt(RightTab::Lyrics, this, cx)),
                    ),
                )
            })
            .when(show_q_btn, |d| {
                d.child(
                    icon_btn(
                        eid("pb_q"),
                        Icon::Queue,
                        if !self.fullscreen
                            && self.right_open
                            && self.right_tab == RightTab::Queue
                        {
                            theme::accent_gold()
                        } else {
                            theme::text_secondary()
                        },
                    )
                    .on_click(
                        cx.listener(move |this, _, _, cx| toggle_rt(RightTab::Queue, this, cx)),
                    ),
                )
            })
            .when(show_eq_btn, |d| {
                d.child(
                    icon_btn(
                        eid("pb_eq"),
                        Icon::Eq,
                        if (!self.fullscreen && self.right_open && self.right_tab == RightTab::Eq)
                            || self.ui.settings.eq.enabled
                        {
                            theme::accent_gold()
                        } else {
                            theme::text_secondary()
                        },
                    )
                    .on_click(cx.listener(move |this, _, _, cx| toggle_rt(RightTab::Eq, this, cx))),
                )
            })
            .when(show_fs_btn, |d| {
                d.child(
                    icon_btn(
                        eid("pb_fs"),
                        Icon::Fullscreen,
                        if self.fullscreen {
                            theme::accent_gold()
                        } else {
                            theme::text_secondary()
                        },
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.fullscreen = !this.fullscreen;
                        if this.fullscreen {
                            this.ensure_lyrics_for_current();
                        }
                        cx.notify();
                    })),
                )
            })
            .when(show_devices_btn, |d| {
                d.child(self.render_devices_button(
                    eid("pb_devices"),
                    self.s(28.0),
                    self.s(16.0),
                    self.s(7.0),
                    false,
                    cx,
                ))
            })
            .child(icon_btn(eid("pb_mute"), vol_ic, theme::white()).on_click(
                cx.listener(|this, _, _, cx| {
                    this.core.toggle_mute();
                    cx.notify();
                }),
            ))
            .when(show_vol_bar, |d| {
                d.child(
                    div()
                        .id(eid("vol_wheel_wrap"))
                        .h(self.spx(28.))
                        .flex()
                        .items_center()
                        .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                            this.adjust_volume_on_scroll(ev, cx);
                        }))
                        .child(bar_slider(
                            eid("vol_bar"),
                            vol_visual_eff.clamp(0.0, 1.0),
                            self.s(16.0),
                            theme::white(),
                            rgba(0xffffff28).into(),
                            Some(vol_w),
                            cx.listener(|this, &ratio: &f32, _, cx| {
                                this.core.set_volume(ratio);
                                if this.ui.connect.target.is_remote() {
                                    this.ui.connect.active_device_volume = ratio;
                                    if ratio > 0.0 {
                                        this.ui.connect.active_device_muted = false;
                                    }
                                } else {
                                    this.ui.volume = ratio;
                                    if ratio > 0.0 {
                                        this.ui.muted = false;
                                    }
                                    this.vol_visual = ratio;
                                }
                                cx.notify();
                            }),
                        )),
                )
            })
            .when(show_vol_pct, |d| {
                d.child(
                    div()
                        .w(self.spx(36.))
                        .h(self.spx(28.))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .flex()
                        .items_center()
                        .justify_end()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child(format!("{vol_pct}%")),
                )
            });

        let skip_opaque_bg = translucent && self.is_liquid_glass();
        let bar = div()
            .relative()
            .h(self.spx(80.))
            .w_full()
            .flex_shrink_0()
            .px_4()
            .when(!skip_opaque_bg, |d| {
                d.bg(if translucent {
                    rgba(0x0000005c).into()
                } else {
                    theme::bg_outer()
                })
                .when(translucent, |d| d.border_t_1().border_color(rgba(0xffffff10)))
            })
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .when(self.snow_visible, |d| {
                d.child(crate::snow::render_snow_cap(23, 10.5, 12.0))
            })
            .child(left_slot)
            .child(center)
            .child(right);

        div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .when_some(self.render_remote_banner(id_prefix, false, cx), |d, banner| {
                d.child(banner)
            })
            .child(bar)
    }

}
