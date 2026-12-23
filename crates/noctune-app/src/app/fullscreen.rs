use super::liquid_glass_views::lg_secondary_ink;
use super::types::*;
use super::NoctuneApp;
use crate::icons::{icon, Icon};
use crate::theme::{self};
use crate::widgets::{
    cover_glow_shadow, eq_bars,
};
use gpui::{
    div, linear_color_stop, linear_gradient, prelude::*, px, rgba,
    Context, FontWeight, MouseButton, SharedString,
};
use noctune_glass::{glass_group, glass_surface};

impl NoctuneApp {
    pub(super) fn render_fullscreen(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ease = theme::smoothstep(self.fs_anim);
        let inset_pad = (1.0 - ease) * 16.0;

        // Living breathing ambient backdrop derived from track artwork + dynamic mesh layer
        let top_col_base = theme::breathe_color(self.cur_fs_ambient, self.anim_clock * 0.55, 0.14);
        let top_col = theme::with_alpha(top_col_base, ease);
        let mid_col = theme::with_alpha(theme::lerp_hsla(top_col_base, theme::bg_outer(), 0.52), ease);
        let angle = 175.0 + (self.anim_clock * 0.35).sin() * 14.0;

        // Secondary drifting editorial mesh accent layer (soft counter-angled depth, zero garish neon)
        let mesh_mix = 0.28 + 0.12 * (self.anim_clock * 0.27).sin();
        let mesh_base = theme::lerp_hsla(self.cur_fs_ambient, theme::accent_secondary(), mesh_mix);
        let mesh_alpha = (0.15 + 0.045 * (self.anim_clock * 0.42).cos()) * ease;
        let mesh_col = theme::with_alpha(mesh_base, mesh_alpha);
        let mesh_tail = theme::with_alpha(
            theme::lerp_hsla(theme::accent_secondary(), theme::bg_outer(), 0.72),
            (0.05 + 0.02 * (self.anim_clock * 0.31).sin()) * ease,
        );
        let mesh_angle = 312.0 + (self.anim_clock * 0.21).cos() * 26.0;

        let viz_on = self.ui.settings.modules.visualizer;
        let viz_style = self.ui.settings.modules.visualizer_style.clone();
        let viz_radial_behind_cover = viz_on && viz_style == "radial";

        // Responsive animated cover size clamped in effective pixels against viewport height and width
        let cover_scale = theme::smoothstep(self.cover_play_scale);
        let viz_dock_h = if viz_on && !viz_radial_behind_cover {
            100.0
        } else {
            0.0
        };
        let chrome_h = self.top_inset()
            + self.s(68.0)
            + viz_dock_h
            + self.s(80.0)
            + self.s(190.0);
        let avail_stage_h = (self.viewport_h - chrome_h).max(120.0);
        let avail_w = (self.viewport_w * 0.34).max(120.0);
        let max_cover_raw = if viz_radial_behind_cover {
            (avail_stage_h / 1.48).min(avail_w / 1.48)
        } else {
            (avail_stage_h - 18.0).min(avail_w)
        };
        let max_cover_eff = max_cover_raw.clamp(112.0, self.s(348.0).min(380.0));
        let shrink_delta = (max_cover_eff * 0.12).min(42.0);
        let cover_eff = (max_cover_eff - shrink_delta) + shrink_delta * cover_scale;
        // `cover_img` applies `self.s(...)`, so divide out `ui_scale` to avoid double-scaling
        let cover_unscaled = cover_eff / self.ui_scale;

        let mode_pill = |id: &'static str, label: &'static str, karaoke: bool, cx: &mut Context<Self>| {
            let active = self.karaoke_focus == karaoke;
            div()
                .id(id)
                .px_3p5()
                .py_1p5()
                .rounded_full()
                .cursor_pointer()
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .whitespace_nowrap()
                .bg(if active {
                    theme::white()
                } else {
                    rgba(0xffffff00).into()
                })
                .text_color(if active {
                    theme::text_dark()
                } else {
                    theme::text_secondary()
                })
                .hover(|s| {
                    if active {
                        s.bg(theme::white())
                    } else {
                        s.bg(rgba(0xffffff18)).text_color(theme::white())
                    }
                })
                .active(|s| s.opacity(0.75))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.karaoke_focus = karaoke;
                    this.lyrics_user_cooldown = 0.0;
                    this.ensure_lyrics_for_current();
                    cx.notify();
                }))
                .child(label)
        };

        let fs_center_w = (self.viewport_w * 0.36)
            .clamp(300.0, 560.0)
            .min((self.viewport_w - 280.0).max(240.0));
        let fs_eff_side =
            ((self.viewport_w - fs_center_w - self.s(56.0)) * 0.5).max(110.0) / self.ui_scale;
        let show_top_quality = !self.ui.quality_badge.is_empty() && fs_eff_side < 310.0;
        let has_lyrics_text = self
            .lyrics
            .as_ref()
            .is_some_and(|l| l.lines.iter().any(|x| !x.text.trim().is_empty()));

        let is_lg = self.is_liquid_glass();
        let glass_profile = self.lg_view_glass_profile();
        let dark = self.glass_dark_mode();

        let topbar_status: gpui::AnyElement = {
            let inner = div()
                .flex()
                .items_center()
                .gap_2p5()
                .child(eq_bars(
                    self.ui.is_playing,
                    theme::accent_gold(),
                    14.0,
                ))
                .child(
                    div()
                        .whitespace_nowrap()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(if is_lg {
                            lg_secondary_ink()
                        } else {
                            theme::text_secondary()
                        })
                        .child(if self.karaoke_focus {
                            "РЕЖИМ КАРАОКЕ"
                        } else {
                            "СЕЙЧАС ИГРАЕТ"
                        }),
                )
                .when(show_top_quality, |d| {
                    let badge_col = self.quality_badge_color();
                    d.child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(4.))
                            .bg(theme::with_alpha(badge_col, 0.16))
                            .border_1()
                            .border_color(theme::with_alpha(badge_col, 0.40))
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(badge_col)
                            .child(self.ui.quality_badge.clone()),
                    )
                });
            if is_lg {
                glass_surface()
                    .id("fs_lg_status_glass")
                    .profile(glass_profile)
                    .corner_radius(px(20.))
                    .dark_mode(dark)
                    .elevated(true)
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .px_3p5()
                    .py_1p5()
                    .child(inner)
                    .into_any_element()
            } else {
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .px_3()
                    .py_1p5()
                    .rounded_full()
                    .bg(rgba(0x00000045))
                    .child(inner)
                    .into_any_element()
            }
        };

        let topbar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .px_7()
            .pt(px(self.top_inset() + 14.0))
            .pb_3()
            .flex_shrink_0()
            .child(topbar_status)
            .child({
                let mut right_controls = div()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .when(viz_on, |d| {
                        let viz_pill = |id: &'static str, key: &'static str, label: &'static str| {
                            let active = viz_style == key;
                            div()
                                .id(id)
                                .px_2p5()
                                .py_1()
                                .rounded_full()
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .whitespace_nowrap()
                                .bg(if active {
                                    theme::accent_gold()
                                } else {
                                    rgba(0xffffff00).into()
                                })
                                .text_color(if active {
                                    theme::text_on_accent()
                                } else if is_lg {
                                    lg_secondary_ink()
                                } else {
                                    theme::text_secondary()
                                })
                                .hover(|s| {
                                    if active {
                                        s.bg(theme::accent_gold_hover())
                                    } else {
                                        s.bg(rgba(0xffffff18)).text_color(theme::white())
                                    }
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.ui.settings.modules.visualizer_style = key.into();
                                    this.core.mutate_settings(|s| {
                                        s.modules.visualizer_style = key.into();
                                    });
                                    cx.notify();
                                }))
                                .child(label)
                        };
                        if is_lg {
                            d.child(
                                glass_group()
                                    .id("fs_lg_viz_group")
                                    .profile(glass_profile)
                                    .corner_radius(px(20.))
                                    .spacing(px(2.))
                                    .members(3)
                                    .dark_mode(dark)
                                    .elevated(true)
                                    .button(true)
                                    .items_center()
                                    .p_0p5()
                                    .child(viz_pill("fs_viz_bars", "bars", "Спектр"))
                                    .child(viz_pill("fs_viz_wave", "wave", "Волна"))
                                    .child(viz_pill("fs_viz_radial", "radial", "Кольцо")),
                            )
                        } else {
                            d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .p_0p5()
                                    .rounded_full()
                                    .bg(rgba(0x00000055))
                                    .border_1()
                                    .border_color(rgba(0xffffff14))
                                    .child(viz_pill("fs_viz_bars", "bars", "Спектр"))
                                    .child(viz_pill("fs_viz_wave", "wave", "Волна"))
                                    .child(viz_pill("fs_viz_radial", "radial", "Кольцо")),
                            )
                        }
                    });

                if is_lg {
                    let mut actions_cap = glass_surface()
                        .id("fs_lg_actions_glass")
                        .profile(glass_profile)
                        .corner_radius(px(20.))
                        .dark_mode(dark)
                        .elevated(true)
                        .flex()
                        .items_center()
                        .gap_1()
                        .p_0p5()
                        .child(
                            div()
                                .id("fs_queue_btn")
                                .px_2p5()
                                .py_1()
                                .rounded_full()
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .whitespace_nowrap()
                                .text_color(lg_secondary_ink())
                                .hover(|s| s.bg(rgba(0xffffff1a)).text_color(theme::white()))
                                .active(|s| s.opacity(0.75))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.fullscreen = false;
                                    this.switch_right_tab(RightTab::Queue, cx);
                                }))
                                .child(icon(Icon::Queue, 13.0, lg_secondary_ink()))
                                .child("Очередь"),
                        );
                    if has_lyrics_text {
                        actions_cap = actions_cap.child(
                            div()
                                .id("fs_copy_lyrics_btn")
                                .px_2p5()
                                .py_1()
                                .rounded_full()
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .whitespace_nowrap()
                                .text_color(lg_secondary_ink())
                                .hover(|s| s.bg(rgba(0xffffff1a)).text_color(theme::white()))
                                .active(|s| s.opacity(0.75))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(ref lyr) = this.lyrics {
                                        let text: String = lyr
                                            .lines
                                            .iter()
                                            .map(|l| l.text.trim())
                                            .filter(|s| !s.is_empty())
                                            .collect::<Vec<_>>()
                                            .join("\n");
                                        if !text.is_empty() {
                                            cx.write_to_clipboard(
                                                gpui::ClipboardItem::new_string(text),
                                            );
                                            this.show_toast("Текст скопирован");
                                            cx.notify();
                                        }
                                    }
                                }))
                                .child(icon(Icon::Copy, 13.0, lg_secondary_ink()))
                                .child("Копировать"),
                        );
                    }
                    if self.ui.settings.modules.lyrics_plus && !self.is_youtube_only() {
                        let active = self.lyrics_translate_enabled;
                        let busy = self.lyrics_translating;
                        actions_cap = actions_cap.child(
                            div()
                                .id("fs_translate_btn")
                                .px_2p5()
                                .py_1()
                                .rounded_full()
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .whitespace_nowrap()
                                .bg(if active {
                                    theme::with_alpha(theme::accent_gold(), 0.20)
                                } else {
                                    rgba(0x00000000).into()
                                })
                                .text_color(if active {
                                    theme::accent_gold()
                                } else {
                                    lg_secondary_ink()
                                })
                                .hover(move |s| {
                                    if active {
                                        s.bg(theme::with_alpha(theme::accent_gold(), 0.28))
                                    } else {
                                        s.bg(rgba(0xffffff1a)).text_color(theme::white())
                                    }
                                })
                                .active(|s| s.opacity(0.75))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.request_lyrics_translation(cx);
                                }))
                                .child(if busy { "Текст+…" } else { "Текст+" }),
                        );
                    }
                    if self.ui.settings.modules.pip_lyrics {
                        let active = self.pip_window.is_some();
                        actions_cap = actions_cap.child(
                            div()
                                .id("fs_pip_btn")
                                .px_2p5()
                                .py_1()
                                .rounded_full()
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .whitespace_nowrap()
                                .bg(if active {
                                    theme::with_alpha(theme::accent_gold(), 0.20)
                                } else {
                                    rgba(0x00000000).into()
                                })
                                .text_color(if active {
                                    theme::accent_gold()
                                } else {
                                    lg_secondary_ink()
                                })
                                .hover(move |s| {
                                    if active {
                                        s.bg(theme::with_alpha(theme::accent_gold(), 0.28))
                                    } else {
                                        s.bg(rgba(0xffffff1a)).text_color(theme::white())
                                    }
                                })
                                .active(|s| s.opacity(0.75))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_pip_lyrics(cx);
                                }))
                                .child("PiP"),
                        );
                    }
                    actions_cap = actions_cap.child(
                        div()
                            .id("fs_close")
                            .px_3()
                            .py_1()
                            .rounded_full()
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .whitespace_nowrap()
                            .bg(rgba(0xffffff14))
                            .text_color(theme::white())
                            .hover(|s| s.bg(rgba(0xffffff24)))
                            .active(|s| s.opacity(0.75))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.fullscreen = false;
                                cx.notify();
                            }))
                            .child(icon(Icon::Close, 12.0, theme::white()))
                            .child("Закрыть"),
                    );

                    right_controls = right_controls
                        .child(
                            glass_group()
                                .id("fs_lg_mode_group")
                                .profile(glass_profile)
                                .corner_radius(px(20.))
                                .spacing(px(2.))
                                .members(2)
                                .dark_mode(dark)
                                .elevated(true)
                                .button(true)
                                .items_center()
                                .p_1()
                                .child(mode_pill("fs_mode_split", "Разделённый", false, cx))
                                .child(mode_pill("fs_mode_karaoke", "Караоке (K)", true, cx)),
                        )
                        .child(actions_cap);
                } else {
                    right_controls = right_controls
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .p_1()
                                .rounded_full()
                                .bg(rgba(0x00000055))
                                .child(mode_pill("fs_mode_split", "Разделённый", false, cx))
                                .child(mode_pill("fs_mode_karaoke", "Караоке (K)", true, cx)),
                        )
                        .when(has_lyrics_text, |d| {
                            d.child(
                                div()
                                    .id("fs_copy_lyrics_btn")
                                    .px_3()
                                    .py_1p5()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .whitespace_nowrap()
                                    .border_1()
                                    .border_color(rgba(0xffffff16))
                                    .bg(rgba(0x00000055))
                                    .text_color(theme::text_secondary())
                                    .hover(|s| s.bg(rgba(0xffffff1a)).text_color(theme::white()))
                                    .active(|s| s.opacity(0.75))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(ref lyr) = this.lyrics {
                                            let text: String = lyr
                                                .lines
                                                .iter()
                                                .map(|l| l.text.trim())
                                                .filter(|s| !s.is_empty())
                                                .collect::<Vec<_>>()
                                                .join("\n");
                                            if !text.is_empty() {
                                                cx.write_to_clipboard(
                                                    gpui::ClipboardItem::new_string(text),
                                                );
                                                this.show_toast("Текст скопирован");
                                                cx.notify();
                                            }
                                        }
                                    }))
                                    .child(icon(Icon::Copy, 13.0, theme::text_secondary()))
                                    .child("Копировать"),
                            )
                        })
                        .when(
                            self.ui.settings.modules.lyrics_plus && !self.is_youtube_only(),
                            |d| {
                            let active = self.lyrics_translate_enabled;
                            let busy = self.lyrics_translating;
                            d.child(
                                div()
                                    .id("fs_translate_btn")
                                    .px_3()
                                    .py_1p5()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .whitespace_nowrap()
                                    .border_1()
                                    .border_color(if active {
                                        theme::with_alpha(theme::accent_gold(), 0.55)
                                    } else {
                                        rgba(0xffffff16).into()
                                    })
                                    .bg(if active {
                                        theme::with_alpha(theme::accent_gold(), 0.16)
                                    } else {
                                        rgba(0x00000055).into()
                                    })
                                    .text_color(if active {
                                        theme::accent_gold()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .hover(|s| {
                                        if active {
                                            s.bg(theme::with_alpha(theme::accent_gold(), 0.24))
                                        } else {
                                            s.bg(rgba(0xffffff1a)).text_color(theme::white())
                                        }
                                    })
                                    .active(|s| s.opacity(0.75))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.request_lyrics_translation(cx);
                                    }))
                                    .child(if busy { "Перевод…" } else { "Перевод" }),
                            )
                        })
                        .when(self.ui.settings.modules.pip_lyrics, |d| {
                            let active = self.pip_window.is_some();
                            d.child(
                                div()
                                    .id("fs_pip_btn")
                                    .px_3()
                                    .py_1p5()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .whitespace_nowrap()
                                    .border_1()
                                    .border_color(if active {
                                        theme::with_alpha(theme::accent_gold(), 0.55)
                                    } else {
                                        rgba(0xffffff16).into()
                                    })
                                    .bg(if active {
                                        theme::with_alpha(theme::accent_gold(), 0.16)
                                    } else {
                                        rgba(0x00000055).into()
                                    })
                                    .text_color(if active {
                                        theme::accent_gold()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .hover(|s| {
                                        if active {
                                            s.bg(theme::with_alpha(theme::accent_gold(), 0.24))
                                        } else {
                                            s.bg(rgba(0xffffff1a)).text_color(theme::white())
                                        }
                                    })
                                    .active(|s| s.opacity(0.75))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_pip_lyrics(cx);
                                    }))
                                    .child("PiP"),
                            )
                        })
                        .child(self.action_chip(
                            "fs_close",
                            "Свернуть (Esc)",
                            cx.listener(|this, _, _, cx| {
                                this.fullscreen = false;
                                cx.notify();
                            }),
                        ));
                }
                right_controls
            });

        let main_stage: gpui::AnyElement = if self.karaoke_anim >= 0.5 {
            // Pure Center-Stage Karaoke Mode!
            let header_pill = if let Some(ref tr) = self.ui.current_track {
                let liked = self.ui.liked_ids.contains(&tr.id);
                let tr_like = tr.clone();
                let fs_k_alb = tr.albums.first().map(|a| a.id.clone()).filter(|s| !s.is_empty());
                let mut k_artists_row = div()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .text_xs()
                    .text_color(theme::text_secondary());
                if tr.artists.is_empty() {
                    k_artists_row =
                        k_artists_row.child(div().min_w_0().truncate().child(tr.artist_names()));
                } else if tr.artists.len() == 1 {
                    let art = &tr.artists[0];
                    let aid = art.id.clone();
                    k_artists_row = k_artists_row.child(
                        div()
                            .id("fs_k_art_0")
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
                            k_artists_row =
                                k_artists_row.child(div().flex_shrink_0().mr_1().child(","));
                        }
                        let aid = art.id.clone();
                        k_artists_row = k_artists_row.child(
                            div()
                                .id(SharedString::from(format!("fs_k_art_{ai}")))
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
                let pill_body = div()
                    .flex()
                    .items_center()
                    .gap_3p5()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.open_current_track_menu(ev.position, cx);
                        }),
                    )
                    .child(self.cover_img(tr.cover_url(100), 42.0, 8.0))
                    .child(
                        div()
                            .min_w_0()
                            .max_w(px(360.))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .id("fs_k_title")
                                    .truncate()
                                    .whitespace_nowrap()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::white())
                                    .when_some(fs_k_alb, |d, aid| {
                                        d.cursor_pointer()
                                            .hover(|s| s.underline())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.fullscreen = false;
                                                this.navigate(Page::Album(aid.clone()), cx);
                                            }))
                                    })
                                    .child(tr.display_title()),
                            )
                            .child(k_artists_row),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .id("fs_k_like")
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
                                        17.0,
                                        if liked {
                                            theme::heart_red()
                                        } else {
                                            theme::text_secondary()
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .id("fs_k_more")
                                    .p_1p5()
                                    .rounded_full()
                                    .hover(|s| s.bg(theme::bg_row_hover()))
                                    .active(|s| s.opacity(0.7))
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            this.open_current_track_menu(ev.position, cx);
                                        }),
                                    )
                                    .child(icon(Icon::More, 17.0, theme::text_secondary())),
                            ),
                    );
                if is_lg {
                    glass_surface()
                        .id("fs_lg_karaoke_hdr")
                        .profile(glass_profile)
                        .corner_radius(px(26.))
                        .dark_mode(dark)
                        .elevated(true)
                        .px_4()
                        .py_2()
                        .child(pill_body)
                        .into_any_element()
                } else {
                    pill_body
                        .px_4()
                        .py_2()
                        .rounded_full()
                        .bg(rgba(0x00000052))
                        .border_1()
                        .border_color(rgba(0xffffff16))
                        .into_any_element()
                }
            } else {
                div().into_any_element()
            };

            div()
                .flex_1()
                .w_full()
                .overflow_hidden()
                .flex()
                .flex_col()
                .items_center()
                .gap_2()
                .px_8()
                .child(header_pill)
                .child(
                    div()
                        .flex_1()
                        .w_full()
                        .max_w(px(920.))
                        .overflow_hidden()
                        .flex()
                        .child(self.render_lyrics_scroll(
                            "fs_lyr_scroll",
                            &self.fs_lyrics_scroll,
                            true,
                            true,
                            cx,
                        )),
                )
                .into_any_element()
        } else {
            // Split Fullscreen Mode: Animated Cover & Quick Actions + Live Karaoke Lyrics
            let left = if let Some(ref tr) = self.ui.current_track {
                let liked = self.ui.liked_ids.contains(&tr.id);
                let disliked = self.ui.disliked_ids.contains(&tr.id);
                let offline = self.ui.offline_ids.contains(&tr.id);
                let tr_like = tr.clone();
                let tr_dis = tr.clone();
                let tr_wave = tr.clone();
                let tr_dl = tr.clone();
                let tr_url = tr.track_url();
                let album_str = tr.album_title();
                let fs_alb_id = tr.albums.first().map(|a| a.id.clone()).filter(|s| !s.is_empty());
                let fs_alb_id2 = fs_alb_id.clone();

                let mut split_artists_row = div()
                    .max_w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .text_base()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text_secondary());
                if tr.artists.is_empty() {
                    split_artists_row = split_artists_row.child(tr.artist_names());
                } else {
                    for (ai, art) in tr.artists.iter().enumerate() {
                        if ai > 0 {
                            split_artists_row =
                                split_artists_row.child(div().mr_1().child(","));
                        }
                        let aid = art.id.clone();
                        split_artists_row = split_artists_row.child(
                            div()
                                .id(SharedString::from(format!("fs_s_art_{ai}")))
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

                let frame_h = if viz_radial_behind_cover {
                    max_cover_eff * 1.48
                } else {
                    max_cover_eff + 18.0
                };
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .px_6()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.open_current_track_menu(ev.position, cx);
                        }),
                    )
                    .child(
                        // Relative artwork stage; when radial style is active, concentric rays hug the cover cleanly
                        div()
                            .relative()
                            .size(px(frame_h))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(viz_radial_behind_cover, |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(crate::visualizer::render_visualizer(
                                            &self.visualizer_state,
                                            "radial",
                                            theme::accent_gold(),
                                            theme::accent_secondary(),
                                            frame_h,
                                            true,
                                        )),
                                )
                            })
                            .child(
                                div()
                                    .rounded(self.spx(16.))
                                    .shadow(cover_glow_shadow(self.cur_fs_ambient, cover_scale))
                                    .child(self.cover_img(tr.cover_url(400), cover_unscaled, 16.0)),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .max_w(px(460.))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .id("fs_split_title")
                                    .pt_1()
                                    .max_w_full()
                                    .truncate()
                                    .whitespace_nowrap()
                                    .text_2xl()
                                    .font_weight(FontWeight::EXTRA_BOLD)
                                    .text_color(theme::white())
                                    .when_some(fs_alb_id, |d, aid| {
                                        d.cursor_pointer()
                                            .hover(|s| s.underline())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.fullscreen = false;
                                                this.navigate(Page::Album(aid.clone()), cx);
                                            }))
                                    })
                                    .child(tr.display_title()),
                            )
                            .child(split_artists_row)
                            .when(!album_str.is_empty(), |d| {
                                d.child(
                                    div()
                                        .id("fs_split_album")
                                        .max_w_full()
                                        .truncate()
                                        .whitespace_nowrap()
                                        .text_xs()
                                        .text_color(theme::text_muted())
                                        .when_some(fs_alb_id2, |d, aid| {
                                            d.cursor_pointer()
                                                .hover(|s| s.text_color(theme::white()).underline())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.fullscreen = false;
                                                    this.navigate(Page::Album(aid.clone()), cx);
                                                }))
                                        })
                                        .child(album_str),
                                )
                            }),
                    )
                    .child(
                        div()
                            .pt_3()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .child(
                                div()
                                    .id("fs_like_btn")
                                    .size(px(40.))
                                    .rounded_full()
                                    .bg(rgba(0xffffff14))
                                    .hover(|s| s.bg(rgba(0xffffff24)))
                                    .active(|s| s.opacity(0.72))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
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
                                        18.0,
                                        if liked {
                                            theme::heart_red()
                                        } else {
                                            theme::white()
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .id("fs_dis_btn")
                                    .size(px(40.))
                                    .rounded_full()
                                    .bg(if disliked {
                                        theme::with_alpha(theme::danger_red(), 0.22)
                                    } else {
                                        rgba(0xffffff14).into()
                                    })
                                    .border_1()
                                    .border_color(if disliked {
                                        theme::with_alpha(theme::danger_red(), 0.48)
                                    } else {
                                        rgba(0x00000000).into()
                                    })
                                    .hover(move |s| {
                                        if disliked {
                                            s.bg(theme::with_alpha(theme::danger_red(), 0.32))
                                        } else {
                                            s.bg(rgba(0xffffff24))
                                        }
                                    })
                                    .active(|s| s.opacity(0.72))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_click(cx.listener(move |this, _, _, _| {
                                        let c = this.core.clone();
                                        let t = tr_dis.clone();
                                        this.rt.spawn(async move { c.dislike_track(t).await });
                                    }))
                                    .child(icon(
                                        Icon::Dislike,
                                        17.0,
                                        if disliked {
                                            theme::danger_red()
                                        } else {
                                            theme::text_secondary()
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .id("fs_wave_btn")
                                    .size(px(40.))
                                    .rounded_full()
                                    .bg(rgba(0xffffff14))
                                    .hover(|s| s.bg(rgba(0xffffff24)))
                                    .active(|s| s.opacity(0.72))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.start_wave_full(
                                            vec![format!("track:{}", tr_wave.id)],
                                            format!("Похоже на {}", tr_wave.title),
                                            Some(format!("По треку • {}", tr_wave.artist_names())),
                                            tr_wave.cover_url(300),
                                            cx,
                                        );
                                    }))
                                    .child(icon(Icon::Wave, 17.0, theme::accent_gold())),
                            )
                            .child(
                                div()
                                    .id("fs_link_btn")
                                    .size(px(40.))
                                    .rounded_full()
                                    .bg(rgba(0xffffff14))
                                    .hover(|s| s.bg(rgba(0xffffff24)))
                                    .active(|s| s.opacity(0.72))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                            tr_url.clone(),
                                        ));
                                        this.show_toast("Ссылка на трек скопирована");
                                        cx.notify();
                                    }))
                                    .child(icon(Icon::Link, 17.0, theme::text_secondary())),
                            )
                            .child(
                                div()
                                    .id("fs_dl_btn")
                                    .size(px(40.))
                                    .rounded_full()
                                    .bg(if offline {
                                        theme::with_alpha(theme::badge_green(), 0.20)
                                    } else {
                                        rgba(0xffffff14).into()
                                    })
                                    .border_1()
                                    .border_color(if offline {
                                        theme::with_alpha(theme::badge_green(), 0.44)
                                    } else {
                                        rgba(0x00000000).into()
                                    })
                                    .hover(move |s| {
                                        if offline {
                                            s.bg(theme::with_alpha(theme::badge_green(), 0.30))
                                        } else {
                                            s.bg(rgba(0xffffff24))
                                        }
                                    })
                                    .active(|s| s.opacity(0.72))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if offline {
                                            let tid = tr_dl.id.clone();
                                            this.core.remove_offline_track(&tid);
                                            this.ui.offline_ids.remove(&tid);
                                            this.ui.offline_tracks.retain(|(t, _)| t.id != tid);
                                        } else {
                                            this.show_toast(format!(
                                                "Скачиваю «{}»...",
                                                tr_dl.title
                                            ));
                                            let c = this.core.clone();
                                            let t = tr_dl.clone();
                                            this.rt.spawn(async move {
                                                c.download_offline_track(t).await
                                            });
                                        }
                                        cx.notify();
                                    }))
                                    .child(icon(
                                        Icon::Offline,
                                        17.0,
                                        if offline {
                                            theme::badge_green()
                                        } else {
                                            theme::text_secondary()
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .id("fs_more_btn")
                                    .size(px(40.))
                                    .rounded_full()
                                    .bg(rgba(0xffffff14))
                                    .hover(|s| s.bg(rgba(0xffffff24)))
                                    .active(|s| s.opacity(0.72))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            this.open_current_track_menu(ev.position, cx);
                                        }),
                                    )
                                    .child(icon(Icon::More, 17.0, theme::text_secondary())),
                            ),
                    )
            } else {
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_4()
                    .child(self.cover_img(None, cover_unscaled.min(240.0), 16.0))
                    .child(
                        div()
                            .text_lg()
                            .text_color(theme::text_muted())
                            .child("Ничего не играет"),
                    )
                    .child(self.action_chip(
                        "fs_wave_go",
                        format!("Включить {}", self.wave_label_acc()),
                        cx.listener(|this, _, _, cx| this.start_default_wave(cx)),
                    ))
            };

            div()
                .flex_1()
                .flex()
                .overflow_hidden()
                .px_8()
                .gap_6()
                .child(left)
                .child(self.render_lyrics_scroll(
                    "fs_lyr_scroll",
                    &self.fs_lyrics_scroll,
                    true,
                    false,
                    cx,
                ))
                .into_any_element()
        };

        div()
            .absolute()
            .inset_0()
            .p(px(inset_pad))
            .bg(top_col)
            .child(
                div()
                    .relative()
                    .size_full()
                    .rounded(px(inset_pad * 0.8))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .bg(linear_gradient(
                        angle,
                        linear_color_stop(top_col, 0.0),
                        linear_color_stop(mid_col, 0.45),
                    ))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(px(inset_pad * 0.8))
                            .bg(linear_gradient(
                                mesh_angle,
                                linear_color_stop(mesh_col, 0.0),
                                linear_color_stop(mesh_tail, 0.65),
                            )),
                    )
                    .child(topbar)
                    .child(main_stage)
                    .when(
                        viz_on && (!viz_radial_behind_cover || self.karaoke_anim >= 0.5),
                        |d| {
                            d.child(
                                div()
                                    .w_full()
                                    .flex_shrink_0()
                                    .px_8()
                                    .pb_2()
                                    .child(crate::visualizer::render_visualizer(
                                        &self.visualizer_state,
                                        &viz_style,
                                        theme::accent_gold(),
                                        theme::accent_secondary(),
                                        92.0,
                                        true,
                                    )),
                            )
                        },
                    )
                    .child(if is_lg {
                        div()
                            .w_full()
                            .flex_shrink_0()
                            .px_6()
                            .pb_4()
                            .child(
                                glass_surface()
                                    .id("fs_lg_transport_glass")
                                    .profile(glass_profile)
                                    .corner_radius(px(24.))
                                    .dark_mode(dark)
                                    .elevated(true)
                                    .w_full()
                                    .overflow_hidden()
                                    .child(self.render_player_bar("fs", true, cx)),
                            )
                            .into_any_element()
                    } else {
                        self.render_player_bar("fs", true, cx).into_any_element()
                    }),
            )
    }

}
