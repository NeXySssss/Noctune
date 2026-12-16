use super::types::*;
use super::YmApp;
use crate::icons::{icon, Icon};
use crate::theme::{self};
use crate::widgets::{
    bar_slider, eq_bars, macos_toggle, soft_card_shadow,
};
use gpui::{
    div, prelude::*, px, relative, rgb, rgba,
    Context, FontWeight, MouseButton, SharedString,
};
use ym_audio::{DjSetMode, DjTransitionStyle, EqSettings, EQ_BANDS_HZ, EQ_BAND_LABELS};

impl YmApp {
    // ─────────────────────────── Right Island (Spotify Now Playing / Queue / Lyrics / EQ) ───────────────────────────

    pub(super) fn render_right_island(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab_btn = |id: &'static str, label: &'static str, t: RightTab, cx: &mut Context<Self>| {
            let active = self.right_tab == t;
            div()
                .id(id)
                .px_2p5()
                .py_1()
                .rounded_full()
                .cursor_pointer()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .bg(if active {
                    theme::white()
                } else {
                    theme::bg_chip()
                })
                .text_color(if active {
                    theme::text_dark()
                } else {
                    theme::text_secondary()
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.right_tab != t {
                        this.right_tab = t;
                        this.right_tab_anim = 0.0;
                        this.right_scroll.reset();
                    }
                    if t == RightTab::Lyrics {
                        this.ensure_lyrics_for_current();
                    }
                    cx.notify();
                }))
                .child(label)
        };

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .px_4()
            .pt_4()
            .pb_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(tab_btn("rt_np", "Трек", RightTab::NowPlaying, cx))
                    .child(tab_btn("rt_q", "Очередь", RightTab::Queue, cx))
                    .child(tab_btn("rt_l", "Текст", RightTab::Lyrics, cx))
                    .child(tab_btn("rt_eq", "EQ", RightTab::Eq, cx)),
            )
            .child(
                div()
                    .id("rt_close")
                    .p_1()
                    .rounded_full()
                    .hover(|s| s.bg(theme::bg_row_hover()))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.right_open = false;
                        cx.notify();
                    }))
                    .child(icon(Icon::Close, 14.0, theme::text_secondary())),
            );

        let content: gpui::Div = match self.right_tab {
            RightTab::NowPlaying => {
                let mut col = div().flex().flex_col().gap_4().px_4().pb_4();
                if let Some(ref cur) = self.ui.current_track {
                    let liked = self.ui.liked_ids.contains(&cur.id);
                    let tr_like = cur.clone();
                    let (_, _, eff_rp_w) = self.effective_pane_widths();
                    let np_cover = ((eff_rp_w / self.ui_scale) - 34.0).clamp(140.0, 480.0);
                    let np_album_id = cur
                        .albums
                        .first()
                        .map(|a| a.id.clone())
                        .filter(|s| !s.is_empty());
                    let mut np_artists_row = div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .text_sm()
                        .text_color(theme::text_secondary());
                    if cur.artists.is_empty() {
                        np_artists_row = np_artists_row.child(cur.artist_names());
                    } else {
                        for (ai, art) in cur.artists.iter().enumerate() {
                            if ai > 0 {
                                np_artists_row = np_artists_row.child(div().mr_1().child(","));
                            }
                            let aid = art.id.clone();
                            np_artists_row = np_artists_row.child(
                                div()
                                    .id(SharedString::from(format!("np_art_{ai}")))
                                    .when(!aid.is_empty(), |d| {
                                        d.cursor_pointer()
                                            .hover(|s| s.text_color(theme::white()).underline())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.navigate(Page::Artist(aid.clone()), cx);
                                            }))
                                    })
                                    .child(art.name.clone()),
                            );
                        }
                    }
                    col = col
                        .child(
                            div()
                                .id("np_cover_fs")
                                .cursor_pointer()
                                .shadow(soft_card_shadow())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.fullscreen = true;
                                    this.ensure_lyrics_for_current();
                                    cx.notify();
                                }))
                                .child(self.cover_img(cur.cover_url(600), np_cover, 10.0)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .id("np_track_title")
                                                .truncate()
                                                .text_lg()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(theme::white())
                                                .when_some(np_album_id, |d, aid| {
                                                    d.cursor_pointer()
                                                        .hover(|s| s.underline())
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.navigate(
                                                                Page::Album(aid.clone()),
                                                                cx,
                                                            );
                                                        }))
                                                })
                                                .child(cur.display_title()),
                                        )
                                        .child(np_artists_row),
                                )
                                .child(
                                    div()
                                        .id("np_like")
                                        .p_2()
                                        .rounded_full()
                                        .hover(|s| s.bg(theme::bg_row_hover()))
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
                                            18.0,
                                            if liked {
                                                theme::heart_red()
                                            } else {
                                                theme::text_secondary()
                                            },
                                        )),
                                ),
                        );

                    // Live Wave 999% control card right in Now Playing (Save warm session / Clone / Seamless continue)
                    if self.ui.wave_active && !self.ui.wave_generative_active {
                        let w_title = if !self.ui.wave_title.is_empty() {
                            self.ui.wave_title.clone()
                        } else if !self.active_wave_title.is_empty() {
                            self.active_wave_title.clone()
                        } else {
                            "Моя волна".to_string()
                        };
                        let mut meta_parts = Vec::new();
                        if self.ui.wave_feedback_count > 0 {
                            meta_parts.push(format!("{} сигналов", self.ui.wave_feedback_count));
                        }
                        if self.ui.wave_ai_reduced {
                            meta_parts.push("Без AI".to_string());
                        }
                        if self.ui.wave_incognito {
                            meta_parts.push("Инкогнито".to_string());
                        }
                        let meta_line = if meta_parts.is_empty() {
                            "Активная сессия Rotor v2".to_string()
                        } else {
                            meta_parts.join(" · ")
                        };
                        col = col.child(
                            div()
                                .p_3()
                                .rounded(px(10.))
                                .bg(rgba(0xffcc0012))
                                .border_1()
                                .border_color(rgba(0xffcc0038))
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(icon(Icon::Wave, 14.0, theme::accent_gold()))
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
                                                        .text_color(theme::accent_gold())
                                                        .child(w_title),
                                                )
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .text_size(px(10.5))
                                                        .text_color(theme::text_secondary())
                                                        .child(meta_line),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .id("np_wave_save_btn")
                                                .flex_1()
                                                .py_1()
                                                .px_2()
                                                .rounded(px(7.))
                                                .bg(rgba(0xffcc0026))
                                                .hover(|s| s.bg(rgba(0xffcc003d)))
                                                .cursor_pointer()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .gap_1()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme::accent_gold())
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.open_save_current_wave_modal(window, cx);
                                                }))
                                                .child(icon(Icon::StarFilled, 12.0, theme::accent_gold()))
                                                .child("Сохранить"),
                                        )
                                        .child(
                                            div()
                                                .id("np_wave_clone_btn")
                                                .flex_1()
                                                .py_1()
                                                .px_2()
                                                .rounded(px(7.))
                                                .bg(theme::bg_chip())
                                                .hover(|s| s.bg(theme::bg_chip_hover()))
                                                .cursor_pointer()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme::white())
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    let c = this.core.clone();
                                                    this.rt.spawn(async move {
                                                        c.clone_current_wave().await;
                                                    });
                                                    cx.notify();
                                                }))
                                                .child("⟳ Клон"),
                                        ),
                                ),
                        );
                    } else if !self.ui.wave_generative_active {
                        col = col.child(
                            div()
                                .id("np_seamless_wave_btn")
                                .w_full()
                                .py_1p5()
                                .px_3()
                                .rounded(px(8.))
                                .bg(theme::bg_card())
                                .border_1()
                                .border_color(rgba(0xffffff14))
                                .hover(|s| s.bg(theme::bg_card_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap_1p5()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_secondary())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let c = this.core.clone();
                                    this.rt.spawn(async move {
                                        c.continue_wave_from_current_track().await;
                                    });
                                    cx.notify();
                                }))
                                .child(icon(Icon::Wave, 13.0, theme::accent_gold()))
                                .child("Бесшовно продолжить волной"),
                        );
                    }

                    // "Далее в очереди" card (just like Spotify right sidebar!)
                    if let Some(next_tr) = self.ui.queue.get(self.ui.queue_index + 1) {
                        let next_idx = self.ui.queue_index + 1;
                        col = col.child(
                            div()
                                .p_3()
                                .rounded(px(10.))
                                .bg(theme::bg_card())
                                .flex()
                                .flex_col()
                                .gap_2p5()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(theme::white())
                                                .child("Далее в очереди"),
                                        )
                                        .child(
                                            div()
                                                .id("np_open_q")
                                                .text_xs()
                                                .text_color(theme::text_secondary())
                                                .cursor_pointer()
                                                .hover(|s| s.text_color(theme::white()))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.right_tab = RightTab::Queue;
                                                    cx.notify();
                                                }))
                                                .child("Открыть"),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("np_next_item")
                                        .flex()
                                        .items_center()
                                        .gap_2p5()
                                        .p_1p5()
                                        .rounded(px(6.))
                                        .hover(|s| s.bg(theme::bg_row_hover()))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, _| {
                                            let c = this.core.clone();
                                            this.rt
                                                .spawn(async move { c.jump_to_queue_index(next_idx).await });
                                        }))
                                        .child(self.cover_img(next_tr.cover_url(100), 42.0, 5.0))
                                        .child(
                                            div()
                                                .flex_1()
                                                .overflow_hidden()
                                                .flex()
                                                .flex_col()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(theme::white())
                                                        .child(truncate(&next_tr.display_title(), 24)),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(theme::text_secondary())
                                                        .child(truncate(&next_tr.artist_names(), 26)),
                                                ),
                                        ),
                                ),
                        );
                    }
                } else {
                    col = col.child(
                        div()
                            .py_12()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_3()
                            .child(self.cover_img(None, 160.0, 12.0))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme::text_secondary())
                                    .child("Ничего не играет"),
                            )
                            .child(self.action_chip(
                                "np_wave_go",
                                "Включить Мою волну",
                                cx.listener(|this, _, _, cx| this.start_default_wave(cx)),
                            )),
                    );
                }
                col
            }
            RightTab::Queue => {
                let dj_on = self.ui.dj_enabled;
                let dj_style = self.ui.dj_style;
                let dj_set_mode = self.ui.dj_set_mode;
                let dj_secs = self.ui.dj_transition_secs;
                let dj_bm = self.ui.dj_beatmatch;

                let cur_dj = self
                    .ui
                    .current_track
                    .as_ref()
                    .and_then(|t| self.ui.dj_analyses.get(&t.id));
                let next_dj = self
                    .ui
                    .queue
                    .get(self.ui.queue_index + 1)
                    .and_then(|t| self.ui.dj_analyses.get(&t.id));

                let deck_summary = match (cur_dj, next_dj) {
                    (Some(a), Some(b)) => format!(
                        "{:.0} BPM {}  →  {:.0} BPM {}",
                        a.bpm, a.camelot, b.bpm, b.camelot
                    ),
                    (Some(a), None) if a.bpm > 0.0 => {
                        format!("Сейчас: {:.0} BPM {}", a.bpm, a.camelot)
                    }
                    _ => "AI 4-Stem HTDemucs + Pitch-Free Beatmatch".to_string(),
                };

                let mut dj_card = div()
                    .mb_2()
                    .p_3()
                    .rounded(px(10.))
                    .bg(if dj_on {
                        rgba(0xffcc0014)
                    } else {
                        theme::bg_card().into()
                    })
                    .border_1()
                    .border_color(if self.ui.dj_mixing {
                        theme::accent_gold()
                    } else if dj_on {
                        rgba(0xffcc0044).into()
                    } else {
                        rgba(0xffffff12).into()
                    })
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(icon(
                                        Icon::Eq,
                                        self.s(14.0),
                                        if dj_on {
                                            theme::accent_gold()
                                        } else {
                                            theme::text_secondary()
                                        },
                                    ))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(if dj_on {
                                                theme::accent_gold()
                                            } else {
                                                theme::white()
                                            })
                                            .child(if self.ui.dj_mixing {
                                                let fx = if self.ui.dj_active_fx.is_empty() {
                                                    "СВЕДЕНИЕ"
                                                } else {
                                                    self.ui.dj_active_fx.as_str()
                                                };
                                                format!(
                                                    "⚡ {fx} {}%",
                                                    (self.ui.dj_mix_progress * 100.0).round() as u32
                                                )
                                            } else {
                                                "Club AI DJ".to_string()
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .id("dj_hud_toggle")
                                    .px_2p5()
                                    .py_0p5()
                                    .rounded_full()
                                    .bg(if dj_on {
                                        theme::accent_gold()
                                    } else {
                                        theme::bg_chip()
                                    })
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(if dj_on {
                                        theme::text_dark()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let next = !this.ui.dj_enabled;
                                        this.ui.dj_enabled = next;
                                        let c = this.core.clone();
                                        let st = this.ui.dj_style;
                                        let sm = this.ui.dj_set_mode;
                                        let sc = this.ui.dj_transition_secs;
                                        let bm = this.ui.dj_beatmatch;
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
                                    .child(if dj_on { "ВКЛ" } else { "ВЫКЛ" }),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child(deck_summary),
                    );

                if dj_on && !self.ui.dj_neural_status.is_empty() && !self.ui.dj_mixing {
                    let is_ready = self.ui.dj_neural_status.starts_with('✓');
                    dj_card = dj_card.child(
                        div()
                            .px_2()
                            .py_0p5()
                            .rounded(px(6.))
                            .bg(if is_ready {
                                rgba(0x1ed76022)
                            } else {
                                rgba(0xb794f422)
                            })
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if is_ready {
                                rgb(0x4ade80)
                            } else {
                                rgb(0xd6bcfa)
                            })
                            .child(self.ui.dj_neural_status.clone()),
                    );
                }

                if self.ui.dj_mixing {
                    dj_card = dj_card.child(
                        div()
                            .w_full()
                            .h(px(4.))
                            .rounded_full()
                            .bg(rgba(0xffffff1a))
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(self.ui.dj_mix_progress.clamp(0.02, 1.0)))
                                    .rounded_full()
                                    .bg(theme::accent_gold()),
                            ),
                    );
                }

                if dj_on {
                    // Instant Pioneer CDJ "Drop / Mix Now!" button
                    dj_card = dj_card.child(
                        div()
                            .id("dj_mix_now_btn")
                            .w_full()
                            .py_1p5()
                            .rounded(px(8.))
                            .bg(theme::accent_gold())
                            .hover(|s| s.bg(theme::accent_gold_hover()))
                            .active(|s| s.opacity(0.8))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_1p5()
                            .text_xs()
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(theme::text_dark())
                            .on_click(cx.listener(|this, _, _, cx| {
                                let c = this.core.clone();
                                this.rt.spawn(async move { c.trigger_dj_mix_now().await });
                                cx.notify();
                            }))
                            .child("⚡ Свести сейчас в следующий трек"),
                    );

                    // Set pacing mode: Party (mid-track!) vs Full Track
                    let mode_row = div().flex().items_center().gap_1().children(
                        [DjSetMode::Party, DjSetMode::FullTrack]
                            .into_iter()
                            .enumerate()
                            .map(|(mi, mode)| {
                                let sel = dj_set_mode == mode;
                                div()
                                    .id(SharedString::from(format!("dj_mode_{mi}")))
                                    .flex_1()
                                    .py_1()
                                    .rounded(px(6.))
                                    .bg(if sel {
                                        rgba(0xffcc002e).into()
                                    } else {
                                        theme::bg_chip()
                                    })
                                    .border_1()
                                    .border_color(if sel {
                                        theme::accent_gold()
                                    } else {
                                        rgba(0x00000000).into()
                                    })
                                    .cursor_pointer()
                                    .text_center()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if sel {
                                        theme::accent_gold()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.ui.dj_enabled = true;
                                        this.ui.dj_set_mode = mode;
                                        let c = this.core.clone();
                                        let st = this.ui.dj_style;
                                        let sc = this.ui.dj_transition_secs;
                                        let bm = this.ui.dj_beatmatch;
                                        this.rt.spawn(async move {
                                            c.set_dj_config(true, st, mode, sc, bm).await;
                                        });
                                        cx.notify();
                                    }))
                                    .child(mode.label())
                            }),
                    );

                    let styles = [
                        DjTransitionStyle::Auto,
                        DjTransitionStyle::RollDrop,
                        DjTransitionStyle::EchoDrop,
                        DjTransitionStyle::ClubPhrase,
                        DjTransitionStyle::FilterSweep,
                    ];
                    let mut st_row = div().flex().flex_wrap().gap_1();
                    for (si, s_opt) in styles.into_iter().enumerate() {
                        let sel = dj_style == s_opt;
                        st_row = st_row.child(
                            div()
                                .id(SharedString::from(format!("dj_st_{si}")))
                                .px_2()
                                .py_0p5()
                                .rounded(px(6.))
                                .bg(if sel { theme::white() } else { theme::bg_chip() })
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if sel {
                                    theme::text_dark()
                                } else {
                                    theme::text_secondary()
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.ui.dj_enabled = true;
                                    this.ui.dj_style = s_opt;
                                    let c = this.core.clone();
                                    let sm = this.ui.dj_set_mode;
                                    let sc = this.ui.dj_transition_secs;
                                    let bm = this.ui.dj_beatmatch;
                                    this.rt.spawn(async move {
                                        c.set_dj_config(true, s_opt, sm, sc, bm).await;
                                    });
                                    cx.notify();
                                }))
                                .child(s_opt.label()),
                        );
                    }

                    let mut len_row = div().flex().items_center().justify_between().gap_1().child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .children([6.0f32, 8.0, 12.0].into_iter().enumerate().map(
                                |(li, sec)| {
                                    let sel = (dj_secs - sec).abs() < 1.5;
                                    div()
                                        .id(SharedString::from(format!("dj_len_{li}")))
                                        .px_2()
                                        .py_0p5()
                                        .rounded(px(6.))
                                        .bg(if sel {
                                            rgba(0xffcc0030).into()
                                        } else {
                                            theme::bg_chip()
                                        })
                                        .cursor_pointer()
                                        .text_xs()
                                        .text_color(if sel {
                                            theme::accent_gold()
                                        } else {
                                            theme::text_secondary()
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.ui.dj_enabled = true;
                                            this.ui.dj_transition_secs = sec;
                                            let c = this.core.clone();
                                            let st = this.ui.dj_style;
                                            let sm = this.ui.dj_set_mode;
                                            let bm = this.ui.dj_beatmatch;
                                            this.rt.spawn(async move {
                                                c.set_dj_config(true, st, sm, sec, bm).await;
                                            });
                                            cx.notify();
                                        }))
                                        .child(format!("{}с", sec as u32))
                                },
                            )),
                    );

                    len_row = len_row.child(
                        div()
                            .id("dj_bm_btn")
                            .px_2()
                            .py_0p5()
                            .rounded(px(6.))
                            .bg(if dj_bm {
                                rgba(0xffcc0028).into()
                            } else {
                                theme::bg_chip()
                            })
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if dj_bm {
                                theme::accent_gold()
                            } else {
                                theme::text_muted()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next_bm = !this.ui.dj_beatmatch;
                                this.ui.dj_enabled = true;
                                this.ui.dj_beatmatch = next_bm;
                                let c = this.core.clone();
                                let st = this.ui.dj_style;
                                let sm = this.ui.dj_set_mode;
                                let sc = this.ui.dj_transition_secs;
                                this.rt.spawn(async move {
                                    c.set_dj_config(true, st, sm, sc, next_bm).await;
                                });
                                cx.notify();
                            }))
                            .child(if dj_bm { "BPM Sync ✓" } else { "BPM Sync" }),
                    );

                    dj_card = dj_card
                        .child(mode_row)
                        .child(st_row)
                        .child(len_row)
                        .child(
                            div()
                                .id("dj_sort_btn")
                                .w_full()
                                .py_1p5()
                                .rounded(px(7.))
                                .bg(rgba(0xffffff12))
                                .hover(|s| s.bg(rgba(0xffffff20)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap_1p5()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::white())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let c = this.core.clone();
                                    this.rt.spawn(async move { c.sort_queue_for_dj_mix().await });
                                    cx.notify();
                                }))
                                .child(if self.ui.dj_sorting {
                                    "Анализирую треки..."
                                } else {
                                    "Упорядочить сет (BPM + Camelot)"
                                }),
                        );
                }

                let mut col = div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px_3()
                    .pb_4()
                    .child(dj_card)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_1()
                            .pb_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::text_secondary())
                                    .child(format!("В очереди: {}", self.ui.queue.len())),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(self.action_chip(
                                        "q_smart_add",
                                        "✦ +AI",
                                        cx.listener(|this, _, _, cx| {
                                            let c = this.core.clone();
                                            this.rt.spawn(async move {
                                                c.inject_smart_shuffle_tracks(None).await;
                                            });
                                            cx.notify();
                                        }),
                                    ))
                                    .child(self.action_chip(
                                        "q_to_playlist",
                                        "+ Плейлист",
                                        cx.listener(|this, _, window, cx| {
                                            let def = if this.ui.wave_active
                                                && !this.ui.wave_title.is_empty()
                                            {
                                                this.ui.wave_title.clone()
                                            } else {
                                                "Мой микс Noctune".to_string()
                                            };
                                            this.open_input_modal(
                                                InputModal::SaveQueueAsPlaylist,
                                                def,
                                                window,
                                                cx,
                                            );
                                        }),
                                    ))
                                    .child(self.action_chip(
                                        "q_clear",
                                        "Очистить",
                                        cx.listener(|this, _, _, cx| {
                                            this.core.clear_upcoming_queue();
                                            cx.notify();
                                        }),
                                    )),
                            ),
                    );
                // Dynamically virtualize Queue list so even 1,000+ tracks only render ~22 visible rows
                // (prevents decoding hundreds of off-screen cover textures into RAM!)
                let q_total = self.ui.queue.len();
                let q_row_h: f32 = 50.0;
                let header_est: f32 = if dj_on { 330.0 } else { 145.0 };
                let scroll_y = (-f32::from(self.right_scroll.offset().y)).max(0.0);
                let vp_h = f32::from(self.right_scroll.bounds().size.height).max(700.0);
                let list_scroll = (scroll_y - header_est).max(0.0);
                let overscan = 6usize;
                let q_start = ((list_scroll / q_row_h).floor() as usize)
                    .saturating_sub(overscan)
                    .min(q_total);
                let q_vis = ((vp_h / q_row_h).ceil() as usize) + overscan * 2 + 4;
                let q_end = (q_start + q_vis).min(q_total);
                let q_top_pad = q_start as f32 * q_row_h;
                let q_bot_pad = (q_total - q_end) as f32 * q_row_h;

                if q_top_pad > 0.5 {
                    col = col.child(div().h(px(q_top_pad)).flex_shrink_0());
                }
                for i in q_start..q_end {
                    let tr = &self.ui.queue[i];
                    let cur = i == self.ui.queue_index;
                    let is_ai = self.ui.ai_injected_ids.contains(&tr.id);
                    let dj_tag = self.ui.dj_analyses.get(&tr.id).and_then(|a| {
                        if a.bpm > 0.0 {
                            Some(format!("{:.0} {}", a.bpm, a.camelot))
                        } else {
                            None
                        }
                    });
                    col = col.child(
                        div()
                            .id(SharedString::from(format!("qrow_{i}")))
                            .h(px(q_row_h))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .px_1p5()
                            .rounded(px(6.))
                            .when(cur, |d| d.bg(theme::bg_row_active()))
                            .hover(|s| s.bg(theme::bg_row_hover()))
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    if let Some(t) = this.ui.queue.get(i).cloned() {
                                        this.context_menu = Some(TrackContextMenu {
                                            track: t,
                                            index: i,
                                            removable_playlist_kind: None,
                                            x: f32::from(ev.position.x),
                                            y: f32::from(ev.position.y),
                                        });
                                        cx.notify();
                                    }
                                }),
                            )
                            .on_click(cx.listener(move |this, _, _, _| {
                                let c = this.core.clone();
                                this.rt.spawn(async move { c.jump_to_queue_index(i).await });
                            }))
                            .child(self.cover_img(tr.cover_url(100), 38.0, 5.0))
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
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(if cur {
                                                        theme::accent_gold()
                                                    } else {
                                                        theme::white()
                                                    })
                                                    .child(tr.display_title()),
                                            )
                                            .when(is_ai, |d| {
                                                d.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .px_1()
                                                        .rounded(px(4.))
                                                        .bg(rgba(0xb794f428))
                                                        .text_size(px(9.5))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(rgb(0xd6bcfa))
                                                        .child("✦ AI"),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_xs()
                                                    .text_color(theme::text_secondary())
                                                    .child(tr.artist_names()),
                                            )
                                            .when_some(dj_tag, |d, tag| {
                                                d.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .text_size(px(9.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(theme::accent_gold())
                                                        .child(tag),
                                                )
                                            }),
                                    ),
                            )
                            .when(cur && self.ui.is_playing, |d| {
                                d.child(
                                    div()
                                        .pr_1()
                                        .child(eq_bars(
                                            self.anim_clock,
                                            true,
                                            theme::accent_gold(),
                                            14.0,
                                        )),
                                )
                            })
                            .when(!cur, |d| {
                                d.child(
                                    div()
                                        .id(SharedString::from(format!("qrm_{i}")))
                                        .p_1()
                                        .rounded_full()
                                        .hover(|s| s.bg(theme::bg_chip()))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.core.remove_from_queue(i);
                                            cx.notify();
                                        }))
                                        .child(icon(Icon::Close, 12.0, theme::text_muted())),
                                )
                            }),
                    );
                }
                if q_bot_pad > 0.5 {
                    col = col.child(div().h(px(q_bot_pad)).flex_shrink_0());
                }
                col
            }
            RightTab::Lyrics => div(),
            RightTab::Eq => {
                let eq = &self.ui.settings.eq;
                let gains_norm = eq.normalized_gains();

                // 9 Studio 32-band presets
                let mut presets = div().flex().flex_wrap().gap_1p5();
                for (pi, (name, preamp, gains)) in EqSettings::presets().into_iter().enumerate() {
                    let active = eq.preset_name == name;
                    let nm = name.to_string();
                    presets = presets.child(
                        div()
                            .id(SharedString::from(format!("eqp_{pi}")))
                            .px_2p5()
                            .py_1()
                            .rounded_full()
                            .cursor_pointer()
                            .text_xs()
                            .bg(if active {
                                theme::white()
                            } else {
                                theme::bg_chip()
                            })
                            .text_color(if active {
                                theme::text_dark()
                            } else {
                                theme::white()
                            })
                            .hover(|s| {
                                if active {
                                    s.bg(theme::white())
                                } else {
                                    s.bg(theme::bg_chip_hover())
                                }
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next = EqSettings {
                                    enabled: nm != "Плоский",
                                    preamp_db: preamp,
                                    gains_db: gains.to_vec(),
                                    preset_name: nm.clone(),
                                };
                                this.core.set_eq(next.clone());
                                this.ui.settings.eq = next;
                                cx.notify();
                            }))
                            .child(name),
                    );
                }

                // Mini 32-band frequency curve visualizer right inside the side panel
                let mut curve_bars = div()
                    .h(px(46.))
                    .px_2()
                    .py_1p5()
                    .rounded(px(8.))
                    .bg(theme::bg_card())
                    .flex()
                    .items_center()
                    .gap(px(2.0));
                for &db in &gains_norm {
                    let n = ((db + 12.0) / 24.0).clamp(0.0, 1.0);
                    let (top_f, h_f, col) = if n >= 0.5 {
                        let h = (n - 0.5).max(0.05);
                        (0.5 - h, h, theme::accent_gold())
                    } else {
                        let h = (0.5 - n).max(0.05);
                        (0.5, h, rgb(0x4ea8ff).into())
                    };
                    curve_bars = curve_bars.child(
                        div()
                            .flex_1()
                            .h_full()
                            .relative()
                            .child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .right_0()
                                    .top(relative(top_f))
                                    .h(relative(h_f))
                                    .rounded_full()
                                    .bg(if eq.enabled {
                                        col
                                    } else {
                                        theme::text_muted()
                                    }),
                            ),
                    );
                }

                // Preamp control (-12 .. +6 dB)
                let preamp_norm = ((eq.preamp_db + 12.0) / 18.0).clamp(0.0, 1.0);
                let preamp_row = div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(44.))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_secondary())
                            .child("Preamp"),
                    )
                    .child(bar_slider(
                        "eq_preamp_sl",
                        preamp_norm,
                        16.0,
                        theme::white(),
                        theme::bg_chip(),
                        None,
                        cx.listener(|this, &ratio: &f32, _, cx| {
                            let mut next = this.ui.settings.eq.clone();
                            next.ensure_32();
                            next.preamp_db = ((ratio * 18.0 - 12.0) * 2.0).round() / 2.0;
                            this.core.set_eq(next.clone());
                            this.ui.settings.eq = next;
                            cx.notify();
                        }),
                    ))
                    .child(
                        div()
                            .id("eq_preamp_rst")
                            .w(px(38.))
                            .text_xs()
                            .cursor_pointer()
                            .text_color(if eq.preamp_db.abs() > 0.1 {
                                theme::white()
                            } else {
                                theme::text_muted()
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                let mut next = this.ui.settings.eq.clone();
                                next.preamp_db = 0.0;
                                this.core.set_eq(next.clone());
                                this.ui.settings.eq = next;
                                cx.notify();
                            }))
                            .child(format!("{:+.1}", eq.preamp_db)),
                    );

                // All 32 ISO 1/3-octave bands (16 Hz .. 20 kHz)
                let mut bands = div().flex().flex_col().gap_1p5();
                for i in 0..EQ_BANDS_HZ.len() {
                    let label = EQ_BAND_LABELS[i];
                    let db = gains_norm[i];
                    let norm = ((db + 12.0) / 24.0).clamp(0.0, 1.0);
                    bands = bands.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(36.))
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child(label),
                            )
                            .child(bar_slider(
                                SharedString::from(format!("eq_b_{i}")),
                                norm,
                                16.0,
                                if db < -0.05 {
                                    rgb(0x4ea8ff).into()
                                } else {
                                    theme::accent_gold()
                                },
                                theme::bg_chip(),
                                None,
                                cx.listener(move |this, &ratio: &f32, _, cx| {
                                    let mut next = this.ui.settings.eq.clone();
                                    let v = ((ratio * 24.0 - 12.0) * 2.0).round() / 2.0;
                                    next.set_gain(i, v);
                                    next.enabled = true;
                                    next.preset_name = "Свой".into();
                                    this.core.set_eq(next.clone());
                                    this.ui.settings.eq = next;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .id(SharedString::from(format!("eq_rst_{i}")))
                                    .w(px(36.))
                                    .text_xs()
                                    .cursor_pointer()
                                    .text_color(if db > 0.1 {
                                        theme::accent_gold()
                                    } else if db < -0.1 {
                                        rgb(0x4ea8ff).into()
                                    } else {
                                        theme::text_muted()
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let mut next = this.ui.settings.eq.clone();
                                        next.set_gain(i, 0.0);
                                        next.preset_name = "Свой".into();
                                        this.core.set_eq(next.clone());
                                        this.ui.settings.eq = next;
                                        cx.notify();
                                    }))
                                    .child(format!("{:+.1}", db)),
                            ),
                    );
                }

                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .px_4()
                    .pb_6()
                    .child(
                        div()
                            .id("eq_toggle_row")
                            .flex()
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let mut next = this.ui.settings.eq.clone();
                                next.ensure_32();
                                next.enabled = !next.enabled;
                                this.core.set_eq(next.clone());
                                this.ui.settings.eq = next;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .child("32-полосный EQ"),
                            )
                            .child(macos_toggle(eq.enabled)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(self.action_chip(
                                "eq_open_studio",
                                "Консоль 32 полос ↗",
                                cx.listener(|this, _, _, cx| {
                                    this.navigate(Page::Eq, cx);
                                }),
                            ))
                            .child(self.action_chip(
                                "eq_reset_all",
                                "Сброс в 0",
                                cx.listener(|this, _, _, cx| {
                                    let mut next = EqSettings::flat();
                                    next.enabled = this.ui.settings.eq.enabled;
                                    this.core.set_eq(next.clone());
                                    this.ui.settings.eq = next;
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(curve_bars)
                    .child(preamp_row)
                    .child(presets)
                    .child(bands)
            }
        };

        let slide = theme::smoothstep(self.right_width_anim);
        let tab_fade = 0.45 + 0.55 * theme::smoothstep(self.right_tab_anim);
        let (_, _, width) = self.effective_pane_widths();

        let body: gpui::AnyElement = if self.right_tab == RightTab::Lyrics {
            self.render_lyrics_scroll(
                "right_lyrics_scroll",
                &self.lyrics_scroll,
                false,
                false,
                cx,
            )
            .into_any_element()
        } else {
            div()
                .id("right_panel_scroll")
                .track_scroll(&self.right_scroll)
                .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                    if this.right_scroll.on_wheel(ev) {
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .flex_1()
                .overflow_y_scroll()
                .child(div().opacity(tab_fade).child(content))
                .into_any_element()
        };

        let snow = self.ui.settings.snow_effect;
        div()
            .relative()
            .w(px(width))
            .flex_shrink_0()
            .h_full()
            .opacity(slide)
            .child(
                div()
                    .size_full()
                    .rounded(px(10.))
                    .bg(theme::bg_island())
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(header)
                    .child(body),
            )
            .when(snow && slide > 0.15, |d| {
                d.child(crate::snow::render_snow_cap(71, 8.5, 10.0))
            })
    }

}
