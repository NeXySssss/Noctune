use super::types::*;
use super::YmApp;
use crate::icons::{icon, Icon};
use crate::theme::{self};
use crate::widgets::{
    cover_glow_shadow, eq_bars,
};
use gpui::{
    div, linear_color_stop, linear_gradient, prelude::*, px, rgb, rgba,
    Context, FontWeight,
};

impl YmApp {
    pub(super) fn render_fullscreen(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ease = theme::smoothstep(self.fs_anim);
        let inset_pad = (1.0 - ease) * 16.0;

        // Living breathing ambient backdrop derived from track artwork + dynamic mesh layer
        let top_col = theme::breathe_color(self.cur_fs_ambient, self.anim_clock * 0.55, 0.14);
        let mid_col = theme::lerp_hsla(top_col, rgb(0x0b0b0e).into(), 0.52);
        let angle = 175.0 + (self.anim_clock * 0.35).sin() * 14.0;

        // Secondary drifting editorial mesh accent layer (soft counter-angled depth, zero garish neon)
        let mesh_mix = 0.28 + 0.12 * (self.anim_clock * 0.27).sin();
        let mesh_base = theme::lerp_hsla(self.cur_fs_ambient, theme::accent_secondary(), mesh_mix);
        let mesh_alpha = 0.15 + 0.045 * (self.anim_clock * 0.42).cos();
        let mesh_col = theme::with_alpha(mesh_base, mesh_alpha);
        let mesh_tail = theme::with_alpha(
            theme::lerp_hsla(theme::accent_secondary(), rgb(0x08080b).into(), 0.72),
            0.05 + 0.02 * (self.anim_clock * 0.31).sin(),
        );
        let mesh_angle = 312.0 + (self.anim_clock * 0.21).cos() * 26.0;

        // Animated Apple Music-style cover size (grows smoothly on Play, settles down on Pause)
        let cover_scale = theme::smoothstep(self.cover_play_scale);
        let cover_px = 296.0 + 56.0 * cover_scale;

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

        let topbar = div()
            .flex()
            .items_center()
            .justify_between()
            .px_7()
            .pt_5()
            .pb_3()
            .flex_shrink_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_1p5()
                    .rounded_full()
                    .bg(rgba(0x00000045))
                    .child(eq_bars(
                        self.anim_clock,
                        self.ui.is_playing,
                        theme::accent_gold(),
                        14.0,
                    ))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text_secondary())
                            .child(if self.karaoke_focus {
                                "РЕЖИМ КАРАОКЕ"
                            } else {
                                "СЕЙЧАС ИГРАЕТ"
                            }),
                    )
                    .when(!self.ui.quality_badge.is_empty(), |d| {
                        d.child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(4.))
                                .bg(rgba(0xffcc0022))
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::accent_gold())
                                .child(self.ui.quality_badge.clone()),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2p5()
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
                    .when(self.ui.settings.modules.lyrics_plus, |d| {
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
                    )),
            );

        let stage_opacity = theme::smoothstep((self.karaoke_anim * 2.0 - 1.0).abs());
        let main_stage: gpui::AnyElement = if self.karaoke_anim >= 0.5 {
            // Pure Center-Stage Karaoke Mode!
            let header_pill = if let Some(ref tr) = self.ui.current_track {
                let liked = self.ui.liked_ids.contains(&tr.id);
                let tr_like = tr.clone();
                let fs_k_alb = tr.albums.first().map(|a| a.id.clone()).filter(|s| !s.is_empty());
                let fs_k_art = tr.artists.first().map(|a| a.id.clone()).filter(|s| !s.is_empty());
                div()
                    .flex()
                    .items_center()
                    .gap_3p5()
                    .px_4()
                    .py_2()
                    .rounded_full()
                    .bg(rgba(0x00000052))
                    .border_1()
                    .border_color(rgba(0xffffff16))
                    .child(self.cover_img(tr.cover_url(100), 42.0, 8.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .id("fs_k_title")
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
                                    .child(truncate(&tr.display_title(), 42)),
                            )
                            .child(
                                div()
                                    .id("fs_k_artist")
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .when_some(fs_k_art, |d, aid| {
                                        d.cursor_pointer()
                                            .hover(|s| s.text_color(theme::white()).underline())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.fullscreen = false;
                                                this.navigate(Page::Artist(aid.clone()), cx);
                                            }))
                                    })
                                    .child(truncate(&tr.artist_names(), 44)),
                            ),
                    )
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
            } else {
                div()
            };

            div()
                .flex_1()
                .opacity(stage_opacity)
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
                let offline = self.ui.offline_ids.contains(&tr.id);
                let tr_like = tr.clone();
                let tr_dis = tr.clone();
                let tr_dl = tr.clone();
                let tr_url = tr.track_url();
                let album_str = tr.album_title();
                let fs_alb_id = tr.albums.first().map(|a| a.id.clone()).filter(|s| !s.is_empty());
                let fs_alb_id2 = fs_alb_id.clone();
                let fs_art_id = tr.artists.first().map(|a| a.id.clone()).filter(|s| !s.is_empty());

                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .px_6()
                    .child(
                        // Fixed-height frame so cover grows/shrinks smoothly without shifting text below
                        div()
                            .size(self.spx(364.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .rounded(px(16.))
                                    .shadow(cover_glow_shadow(self.cur_fs_ambient, cover_scale))
                                    .child(self.cover_img(tr.cover_url(400), cover_px, 16.0)),
                            ),
                    )
                    .child(
                        div()
                            .id("fs_split_title")
                            .pt_1()
                            .max_w(px(460.))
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
                            .child(truncate(&tr.display_title(), 38)),
                    )
                    .child(
                        div()
                            .id("fs_split_artist")
                            .max_w(px(460.))
                            .text_base()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_secondary())
                            .when_some(fs_art_id, |d, aid| {
                                d.cursor_pointer()
                                    .hover(|s| s.text_color(theme::white()).underline())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.fullscreen = false;
                                        this.navigate(Page::Artist(aid.clone()), cx);
                                    }))
                            })
                            .child(truncate(&tr.artist_names(), 44)),
                    )
                    .when(!album_str.is_empty(), |d| {
                        d.child(
                            div()
                                .id("fs_split_album")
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
                                .child(truncate(&album_str, 46)),
                        )
                    })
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
                                    .bg(rgba(0xffffff14))
                                    .hover(|s| s.bg(rgba(0xffffff24)))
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
                                    .child(icon(Icon::Dislike, 17.0, theme::text_secondary())),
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
                                    .bg(rgba(0xffffff14))
                                    .hover(|s| s.bg(rgba(0xffffff24)))
                                    .active(|s| s.opacity(0.72))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.show_toast(format!("Скачиваю «{}»...", tr_dl.title));
                                        let c = this.core.clone();
                                        let t = tr_dl.clone();
                                        this.rt.spawn(async move { c.download_offline_track(t).await });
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
                    .child(self.cover_img(None, 240.0, 16.0))
                    .child(
                        div()
                            .text_lg()
                            .text_color(theme::text_muted())
                            .child("Ничего не играет"),
                    )
                    .child(self.action_chip(
                        "fs_wave_go",
                        "Включить Мою волну",
                        cx.listener(|this, _, _, cx| this.start_default_wave(cx)),
                    ))
            };

            div()
                .flex_1()
                .opacity(stage_opacity)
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
            .top(px(self.top_inset()))
            .opacity(ease)
            .p(px(inset_pad))
            .bg(theme::bg_outer())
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
                            .bg(linear_gradient(
                                mesh_angle,
                                linear_color_stop(mesh_col, 0.0),
                                linear_color_stop(mesh_tail, 0.65),
                            )),
                    )
                    .child(topbar)
                    .child(main_stage)
                    .when(self.ui.settings.modules.visualizer, |d| {
                        d.child(
                            div()
                                .w_full()
                                .flex_shrink_0()
                                .px_8()
                                .pb_1()
                                .child(crate::visualizer::render_visualizer(
                                    self.core.spectrum(),
                                    &self.ui.settings.modules.visualizer_style,
                                    theme::accent_gold(),
                                    52.0,
                                )),
                        )
                    })
                    .child(self.render_player_bar("fs", true, cx)),
            )
    }

}
