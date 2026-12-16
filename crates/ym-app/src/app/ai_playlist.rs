use super::types::*;
use super::YmApp;
use crate::icons::{icon, Icon};
use crate::theme::{self};
use crate::widgets::compact_toggle;
use gpui::{
    canvas, div, fill, linear_color_stop, linear_gradient, point, prelude::*, px, rgba, size,
    Bounds, Context, FontWeight, Hsla, SharedString,
};
use ym_api::Track;
use ym_core::{AiPlaylistRequest, BpmBand, EnergyArc};

fn accent_ink(accent: Hsla) -> Hsla {
    if accent.l > 0.58 {
        theme::text_dark()
    } else {
        theme::white()
    }
}

impl YmApp {
    pub(super) fn trigger_ai_playlist_generate(&mut self, cx: &mut Context<Self>) {
        if self.ai_pl_generating {
            return;
        }
        self.ai_pl_generating = true;
        self.ai_pl_error = None;
        self.active_field = ActiveField::None;

        let mut extra_seeds = Vec::new();
        if self.ai_pl_anchor_current {
            if let Some(ref cur) = self.ui.current_track {
                if !cur.id.starts_with("generative:") {
                    extra_seeds.push(format!("track:{}", cur.id));
                }
            }
        }

        let req = AiPlaylistRequest {
            prompt: self.ai_pl_prompt.clone(),
            extra_seeds,
            track_count: self.ai_pl_count,
            familiarity_pct: self.ai_pl_familiarity,
            bpm_band: self.ai_pl_bpm,
            energy_arc: self.ai_pl_arc,
            ai_content_reduced: self.ai_pl_ai_reduced,
            allow_explicit: self.ai_pl_allow_explicit,
        };
        let stations = self.rotor_stations.clone();
        let c = self.core.clone();
        self.rt.spawn(async move {
            c.generate_ai_playlist(req, stations).await;
        });
        cx.notify();
    }

    pub(super) fn render_ai_playlist(&self, cx: &mut Context<Self>) -> gpui::Div {
        let accent = theme::accent_gold();
        let accent_hover = theme::accent_gold_hover();
        let ink = accent_ink(accent);
        let surface = theme::bg_card();
        let surface_2 = theme::bg_chip();
        let recessed = rgba(0x0c0c0fdd);

        let prompt_focused = self.active_field == ActiveField::AiPlaylistPrompt;
        let title_focused = self.active_field == ActiveField::AiPlaylistTitle;

        // ── 01. Full-bleed atmospheric header (matches clean Wave Studio language) ──
        let hero = div()
            .w_full()
            .px_7()
            .pt_6()
            .pb_5()
            .bg(linear_gradient(
                180.0,
                linear_color_stop(theme::with_alpha(accent, 0.13), 0.0),
                linear_color_stop(rgba(0x00000000), 1.0),
            ))
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .text_3xl()
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::white())
                    .child("AI-плейлист"),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(theme::text_secondary())
                    .child("Сборка по описанию из данных Яндекса: твои лайки, история, 700 станций и реальные BPM / энергия"),
            );

        // ── 02. Prompt & Parameters Studio Card ──
        let prompt_row = div()
            .flex()
            .items_center()
            .gap_2p5()
            .child(
                div()
                    .id("ai_pl_prompt_input")
                    .flex_1()
                    .min_w_0()
                    .h(px(44.))
                    .px_3p5()
                    .rounded(px(9.))
                    .bg(recessed)
                    .when(prompt_focused, |d| {
                        d.border_1().border_color(theme::with_alpha(accent, 0.55))
                    })
                    .cursor_text()
                    .flex()
                    .items_center()
                    .gap_2()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.active_field = ActiveField::AiPlaylistPrompt;
                        this.focus_handle.focus(window, cx);
                        cx.notify();
                    }))
                    .child(icon(Icon::Search, 14.5, theme::text_muted()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .text_color(if self.ai_pl_prompt.is_empty() {
                                theme::text_muted()
                            } else {
                                theme::white()
                            })
                            .child(if self.ai_pl_prompt.is_empty() {
                                if prompt_focused {
                                    "Например: ночной драйв, шугейз 90-х 120-140 bpm...|".to_string()
                                } else {
                                    "Опиши настроение, жанр, эпоху, BPM или артиста (похоже на ...)".to_string()
                                }
                            } else if prompt_focused {
                                format!("{}|", self.ai_pl_prompt)
                            } else {
                                self.ai_pl_prompt.clone()
                            }),
                    )
                    .when(!self.ai_pl_prompt.is_empty(), |d| {
                        d.child(
                            div()
                                .id("ai_pl_prompt_clear")
                                .p_1()
                                .rounded(px(5.))
                                .hover(|s| s.bg(rgba(0xffffff1a)))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.ai_pl_prompt.clear();
                                    cx.notify();
                                }))
                                .child(icon(Icon::Close, 11.5, theme::text_muted())),
                        )
                    }),
            )
            .child(
                div()
                    .id("ai_pl_go_btn")
                    .h(px(44.))
                    .px_5()
                    .rounded(px(9.))
                    .bg(if self.ai_pl_generating {
                        surface_2
                    } else {
                        accent
                    })
                    .hover(move |s| {
                        s.bg(if self.ai_pl_generating {
                            surface_2
                        } else {
                            accent_hover
                        })
                    })
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_2()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.trigger_ai_playlist_generate(cx);
                    }))
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if self.ai_pl_generating {
                                theme::text_secondary()
                            } else {
                                ink
                            })
                            .child(if self.ai_pl_generating {
                                "Собираю..."
                            } else {
                                "Собрать плейлист"
                            }),
                    ),
            );

        // Quick starter prompts
        let starters: &[(&str, &str)] = &[
            ("Ночной драйв 90-х", "ночной драйв в тачке, шугейз и постпанк 90-е"),
            ("Фокус без слов", "работа и кодинг без слов, спокойная электроника"),
            ("Свежие открытия", "свежие незнакомые треки под мой вкус"),
            ("Тренировка 130+", "качалка энергичный драйв 130-160 bpm"),
            ("Грустный инди", "меланхоличный инди-рок и дрим-поп на вечер"),
        ];
        let mut starter_row = div().flex().flex_wrap().items_center().gap_1p5();
        for (si, (label, text)) in starters.iter().enumerate() {
            let p_str = (*text).to_string();
            starter_row = starter_row.child(
                div()
                    .id(SharedString::from(format!("ai_pl_st_{si}")))
                    .px_2p5()
                    .py_1()
                    .rounded(px(6.))
                    .bg(surface_2)
                    .hover(|s| s.bg(theme::bg_chip_hover()))
                    .cursor_pointer()
                    .whitespace_nowrap()
                    .text_xs()
                    .text_color(theme::text_secondary())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ai_pl_prompt = p_str.clone();
                        this.trigger_ai_playlist_generate(cx);
                    }))
                    .child(*label),
            );
        }

        // Helper for segmented parameter row
        let seg_row = |label: &'static str, seg_el: gpui::Div| -> gpui::Div {
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .w(self.spx(96.))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_muted())
                        .child(label),
                )
                .child(seg_el)
        };

        // 1. Track count
        let mut count_seg = div()
            .flex()
            .items_center()
            .gap_0p5()
            .p(px(3.))
            .rounded(px(8.))
            .bg(recessed);
        for (ci, n) in [15usize, 25, 40, 60].into_iter().enumerate() {
            let active = self.ai_pl_count == n;
            count_seg = count_seg.child(
                div()
                    .id(SharedString::from(format!("ai_cnt_{ci}")))
                    .px_3()
                    .py_1()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .bg(if active { theme::white() } else { rgba(0x00000000).into() })
                    .hover(move |s| s.bg(if active { theme::white() } else { rgba(0xffffff0c).into() }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ai_pl_count = n;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_xs()
                            .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                            .text_color(if active { theme::text_dark() } else { theme::text_secondary() })
                            .child(format!("{n}")),
                    ),
            );
        }

        // 2. Familiarity ratio
        let mut fam_seg = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_0p5()
            .p(px(3.))
            .rounded(px(8.))
            .bg(recessed);
        for (fi, (pct, lbl)) in [(0u8, "Только новое"), (35, "35% моё"), (70, "70% моё"), (100, "Только моё")]
            .into_iter()
            .enumerate()
        {
            let active = self.ai_pl_familiarity == pct;
            fam_seg = fam_seg.child(
                div()
                    .id(SharedString::from(format!("ai_fam_{fi}")))
                    .px_3()
                    .py_1()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .bg(if active { theme::white() } else { rgba(0x00000000).into() })
                    .hover(move |s| s.bg(if active { theme::white() } else { rgba(0xffffff0c).into() }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ai_pl_familiarity = pct;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_xs()
                            .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                            .text_color(if active { theme::text_dark() } else { theme::text_secondary() })
                            .child(lbl),
                    ),
            );
        }

        // 3. Energy dramaturgy arc
        let mut arc_seg = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_0p5()
            .p(px(3.))
            .rounded(px(8.))
            .bg(recessed);
        for (ai, arc) in [
            EnergyArc::Wave,
            EnergyArc::BuildUp,
            EnergyArc::Steady,
            EnergyArc::ChillDown,
        ]
        .into_iter()
        .enumerate()
        {
            let active = self.ai_pl_arc == arc;
            arc_seg = arc_seg.child(
                div()
                    .id(SharedString::from(format!("ai_arc_{ai}")))
                    .px_3()
                    .py_1()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .bg(if active { theme::white() } else { rgba(0x00000000).into() })
                    .hover(move |s| s.bg(if active { theme::white() } else { rgba(0xffffff0c).into() }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ai_pl_arc = arc;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_xs()
                            .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                            .text_color(if active { theme::text_dark() } else { theme::text_secondary() })
                            .child(arc.label()),
                    ),
            );
        }

        // 4. BPM band
        let mut bpm_seg = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_0p5()
            .p(px(3.))
            .rounded(px(8.))
            .bg(recessed);
        for (bi, band) in [BpmBand::Any, BpmBand::Slow, BpmBand::Medium, BpmBand::Fast]
            .into_iter()
            .enumerate()
        {
            let active = self.ai_pl_bpm == band;
            bpm_seg = bpm_seg.child(
                div()
                    .id(SharedString::from(format!("ai_bpm_{bi}")))
                    .px_3()
                    .py_1()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .bg(if active { theme::white() } else { rgba(0x00000000).into() })
                    .hover(move |s| s.bg(if active { theme::white() } else { rgba(0xffffff0c).into() }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ai_pl_bpm = band;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_xs()
                            .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                            .text_color(if active { theme::text_dark() } else { theme::text_secondary() })
                            .child(band.label()),
                    ),
            );
        }

        // Switches strip
        let mut switches_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_5()
            .pt_1()
            .child(
                div()
                    .id("ai_sw_noai_row")
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.ai_pl_ai_reduced = !this.ai_pl_ai_reduced;
                        cx.notify();
                    }))
                    .child(compact_toggle("ai_pl_sw_noai", self.ai_pl_ai_reduced))
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_xs()
                            .text_color(if self.ai_pl_ai_reduced {
                                theme::white()
                            } else {
                                theme::text_secondary()
                            })
                            .child("Без AI-треков"),
                    ),
            )
            .child(
                div()
                    .id("ai_sw_exp_row")
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.ai_pl_allow_explicit = !this.ai_pl_allow_explicit;
                        cx.notify();
                    }))
                    .child(compact_toggle("ai_pl_sw_exp", !self.ai_pl_allow_explicit))
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_xs()
                            .text_color(if !self.ai_pl_allow_explicit {
                                theme::white()
                            } else {
                                theme::text_secondary()
                            })
                            .child("Без мата"),
                    ),
            );

        if let Some(ref cur) = self
            .ui
            .current_track
            .as_ref()
            .filter(|t| !t.id.starts_with("generative:"))
        {
            switches_row = switches_row.child(
                div()
                    .id("ai_sw_cur_row")
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.ai_pl_anchor_current = !this.ai_pl_anchor_current;
                        cx.notify();
                    }))
                    .child(compact_toggle("ai_pl_sw_cur", self.ai_pl_anchor_current))
                    .child(
                        div()
                            .max_w(px(240.))
                            .truncate()
                            .text_xs()
                            .text_color(if self.ai_pl_anchor_current {
                                theme::white()
                            } else {
                                theme::text_secondary()
                            })
                            .child(format!("Опереться на «{}»", cur.title)),
                    ),
            );
        }

        let wide = self.center_w() >= 760.0;
        let params_grid = if wide {
            div()
                .flex()
                .gap_6()
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(seg_row("Баланс", fam_seg))
                        .child(seg_row("Драматургия", arc_seg)),
                )
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(seg_row("Длина", count_seg))
                        .child(seg_row("Темп BPM", bpm_seg)),
                )
        } else {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(seg_row("Баланс", fam_seg))
                .child(seg_row("Драматургия", arc_seg))
                .child(seg_row("Длина", count_seg))
                .child(seg_row("Темп BPM", bpm_seg))
        };

        let studio_card = div()
            .p_5()
            .rounded(px(12.))
            .bg(surface)
            .flex()
            .flex_col()
            .gap_3p5()
            .child(prompt_row)
            .child(starter_row)
            .child(div().w_full().h(px(1.)).bg(rgba(0xffffff0c)))
            .child(params_grid)
            .child(switches_row);

        let mut body = div()
            .flex()
            .flex_col()
            .gap_5()
            .px_7()
            .pt_1()
            .child(studio_card);

        if let Some(ref err) = self.ai_pl_error {
            body = body.child(
                div()
                    .p_4()
                    .rounded(px(10.))
                    .bg(rgba(0xf15e6c1a))
                    .text_xs()
                    .text_color(theme::danger_red())
                    .child(err.clone()),
            );
        }

        // ── 03. Generated Playlist Preview + Energy Curve + Save to Yandex Music ──
        if let Some(ref gen_pl) = self.ai_pl_result {
            let energies: Vec<f32> = gen_pl
                .tracks
                .iter()
                .map(|t| {
                    t.energy
                        .or_else(|| t.bpm.map(|b| ((b - 70.0) / 100.0).clamp(0.15, 0.95)))
                        .unwrap_or(0.5)
                        .clamp(0.08, 1.0)
                })
                .collect();

            let total_secs: f64 = gen_pl.tracks.iter().map(|t| t.track.duration_secs()).sum();
            let mins = (total_secs / 60.0).round() as u64;
            let dur_str = if mins >= 60 {
                format!("{} ч {} мин", mins / 60, mins % 60)
            } else {
                format!("{mins} мин")
            };

            let energy_curve = canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    if energies.is_empty() {
                        return;
                    }
                    let w = f32::from(bounds.size.width);
                    let h = f32::from(bounds.size.height);
                    let ox = f32::from(bounds.origin.x);
                    let oy = f32::from(bounds.origin.y);
                    let n = energies.len() as f32;
                    let gap = 2.0f32;
                    let bar_w = ((w - gap * (n - 1.0)) / n).max(2.0);
                    for (i, &en) in energies.iter().enumerate() {
                        let bh = (h * en).max(3.0);
                        let x = ox + i as f32 * (bar_w + gap);
                        let y = oy + (h - bh);
                        let alpha = 0.35 + 0.60 * en;
                        let b = Bounds::new(point(px(x), px(y)), size(px(bar_w), px(bh)));
                        window.paint_quad(
                            fill(b, theme::with_alpha(accent, alpha)).corner_radii(px(2.)),
                        );
                    }
                },
            )
            .w_full()
            .h(px(36.));

            let all_tracks: Vec<Track> = gen_pl.tracks.iter().map(|t| t.track.clone()).collect();
            let play_tracks = all_tracks.clone();
            let save_tracks = all_tracks.clone();

            let mut list = div().flex().flex_col().gap_0p5();
            for (idx, item) in gen_pl.tracks.iter().enumerate() {
                let tr = &item.track;
                let row_tracks = all_tracks.clone();
                let is_cur = self
                    .ui
                    .current_track
                    .as_ref()
                    .map(|c| c.id == tr.id)
                    .unwrap_or(false);
                let bpm_txt = item
                    .bpm
                    .map(|b| format!("{} BPM", b.round() as u32))
                    .unwrap_or_default();

                list = list.child(
                    div()
                        .id(SharedString::from(format!("ai_tr_{idx}")))
                        .px_2p5()
                        .py_1p5()
                        .rounded(px(8.))
                        .bg(if is_cur {
                            theme::bg_row_active()
                        } else {
                            rgba(0x00000000).into()
                        })
                        .hover(|s| s.bg(theme::bg_row_hover()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_3()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let c = this.core.clone();
                            let q = row_tracks.clone();
                            this.rt.spawn(async move { c.play_queue(q, idx, false).await });
                            cx.notify();
                        }))
                        .child(
                            div()
                                .w(px(22.))
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(if is_cur { accent } else { theme::text_muted() })
                                .child(format!("{}", idx + 1)),
                        )
                        .child(self.cover_img(tr.cover_url(100), 38.0, 5.0))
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
                                        .truncate()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if is_cur { accent } else { theme::white() })
                                        .child(tr.display_title()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(11.0))
                                        .text_color(theme::text_secondary())
                                        .child(tr.artist_names()),
                                ),
                        )
                        .when(item.from_library, |d| {
                            d.child(
                                div()
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(5.))
                                    .bg(rgba(0xffffff0c))
                                    .whitespace_nowrap()
                                    .text_size(px(10.0))
                                    .text_color(theme::text_secondary())
                                    .child("Медиатека"),
                            )
                        })
                        .when(!bpm_txt.is_empty(), |d| {
                            d.child(
                                div()
                                    .w(px(58.))
                                    .flex_shrink_0()
                                    .text_size(px(11.0))
                                    .text_color(theme::text_muted())
                                    .child(bpm_txt),
                            )
                        })
                        .child(
                            div()
                                .w(px(38.))
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(theme::text_muted())
                                .child(theme::format_mmss(tr.duration_secs())),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("ai_tr_rm_{idx}")))
                                .p_1()
                                .rounded(px(5.))
                                .hover(|s| s.bg(rgba(0xffffff1a)))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    if let Some(ref mut res) = this.ai_pl_result {
                                        if idx < res.tracks.len() {
                                            res.tracks.remove(idx);
                                        }
                                    }
                                    cx.notify();
                                }))
                                .child(icon(Icon::Close, 11.0, theme::text_muted())),
                        ),
                );
            }

            let preview_card = div()
                .p_5()
                .rounded(px(12.))
                .bg(surface)
                .flex()
                .flex_col()
                .gap_4()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(240.))
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .id("ai_pl_title_edit")
                                        .px_2p5()
                                        .py_1()
                                        .rounded(px(7.))
                                        .bg(if title_focused { recessed } else { rgba(0x00000000) })
                                        .when(title_focused, |d| {
                                            d.border_1()
                                                .border_color(theme::with_alpha(accent, 0.55))
                                        })
                                        .hover(|s| s.bg(rgba(0xffffff0a)))
                                        .cursor_text()
                                        .text_lg()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::white())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.active_field = ActiveField::AiPlaylistTitle;
                                            this.focus_handle.focus(window, cx);
                                            cx.notify();
                                        }))
                                        .child(if title_focused {
                                            format!("{}|", self.ai_pl_title_input)
                                        } else if self.ai_pl_title_input.is_empty() {
                                            gen_pl.title.clone()
                                        } else {
                                            self.ai_pl_title_input.clone()
                                        }),
                                )
                                .child(
                                    div()
                                        .px_2p5()
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .child(format!("{} · {}", gen_pl.summary, dur_str)),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .id("ai_pl_play_all")
                                        .h(px(36.))
                                        .px_4()
                                        .rounded(px(8.))
                                        .bg(accent)
                                        .hover(move |s| s.bg(accent_hover))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let c = this.core.clone();
                                            let q = play_tracks.clone();
                                            this.rt.spawn(async move {
                                                c.play_queue(q, 0, false).await;
                                            });
                                            cx.notify();
                                        }))
                                        .child(icon(Icon::Play, 11.5, ink))
                                        .child(
                                            div()
                                                .whitespace_nowrap()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(ink)
                                                .child("Слушать"),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("ai_pl_save_ym")
                                        .h(px(36.))
                                        .px_3p5()
                                        .rounded(px(8.))
                                        .bg(surface_2)
                                        .hover(|s| s.bg(theme::bg_chip_hover()))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if this.ai_pl_saving {
                                                return;
                                            }
                                            let title = if this.ai_pl_title_input.trim().is_empty() {
                                                this.ai_pl_result
                                                    .as_ref()
                                                    .map(|r| r.title.clone())
                                                    .unwrap_or_else(|| "AI-плейлист".into())
                                            } else {
                                                this.ai_pl_title_input.trim().to_string()
                                            };
                                            this.ai_pl_saving = true;
                                            this.show_toast(format!(
                                                "Сохраняю «{title}» в Яндекс Музыку..."
                                            ));
                                            let c = this.core.clone();
                                            let trs = save_tracks.clone();
                                            this.rt.spawn(async move {
                                                c.save_tracks_as_playlist(title, trs).await;
                                            });
                                            cx.notify();
                                        }))
                                        .child(icon(Icon::Plus, 12.0, accent))
                                        .child(
                                            div()
                                                .whitespace_nowrap()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme::white())
                                                .child(if self.ai_pl_saving {
                                                    "Сохраняю..."
                                                } else {
                                                    "Сохранить в Яндекс Музыку"
                                                }),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("ai_pl_regen")
                                        .h(px(36.))
                                        .px_3()
                                        .rounded(px(8.))
                                        .bg(rgba(0xffffff0a))
                                        .hover(|s| s.bg(rgba(0xffffff16)))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.trigger_ai_playlist_generate(cx);
                                        }))
                                        .child(icon(Icon::Repeat, 12.0, theme::text_secondary()))
                                        .child(
                                            div()
                                                .whitespace_nowrap()
                                                .text_xs()
                                                .text_color(theme::text_secondary())
                                                .child("Обновить"),
                                        ),
                                ),
                        ),
                )
                .child(
                    div()
                        .p_3()
                        .rounded(px(9.))
                        .bg(recessed)
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(theme::text_muted())
                                        .child(format!(
                                            "Кривая энергии · {}",
                                            gen_pl.energy_arc.label()
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(theme::text_muted())
                                        .child("Клик по названию сверху чтобы переименовать перед сохранением"),
                                ),
                        )
                        .child(energy_curve),
                )
                .child(list);

            body = body.child(preview_card);
        }

        div().flex().flex_col().w_full().pb_8().child(hero).child(body)
    }
}
