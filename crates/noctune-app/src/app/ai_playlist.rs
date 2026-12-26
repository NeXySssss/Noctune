use super::liquid_glass_views::{lg_secondary_ink, lg_tabular_nums, LgViewTokens};
use super::types::*;
use super::NoctuneApp;
use crate::icons::{icon, Icon};
use crate::theme::{self};
use crate::widgets::compact_toggle;
use gpui::{
    canvas, div, fill, linear_color_stop, linear_gradient, point, prelude::*, px, rgba, size,
    Bounds, Context, FontWeight, MouseButton, SharedString,
};
use noctune_api::Track;
use noctune_core::{AiPlaylistRequest, BpmBand, EnergyArc};

impl NoctuneApp {
    pub(super) fn trigger_ai_playlist_generate(&mut self, cx: &mut Context<Self>) {
        if self.ai_pl_generating {
            return;
        }
        self.ai_pl_generating = true;
        self.ai_pl_error = None;
        self.active_field = ActiveField::None;

        let mut extra_seeds: Vec<String> = self
            .ai_pl_pinned_seeds
            .iter()
            .map(|(seed, _)| seed.clone())
            .collect();
        if self.ai_pl_anchor_current
            && let Some(ref cur) = self.ui.current_track
                && !cur.id.starts_with("generative:") {
                    let s = format!("track:{}", cur.id);
                    if !extra_seeds.contains(&s) {
                        extra_seeds.push(s);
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
        let ink = theme::text_on_accent();
        let surface = theme::bg_card();
        let surface_2 = theme::bg_chip();
        let recessed = theme::bg_recessed();

        let prompt_focused = self.active_field == ActiveField::AiPlaylistPrompt;
        let genre_search_focused = self.active_field == ActiveField::AiPlaylistGenreSearch;
        let title_focused = self.active_field == ActiveField::AiPlaylistTitle;

        // Live autocomplete suggestions extracted from words typed in the prompt!
        let mut prompt_suggestions: Vec<(String, String, &'static str)> = Vec::new();
        if !self.ai_pl_prompt.trim().is_empty() && !self.rotor_stations.is_empty() {
            let words: Vec<String> = self
                .ai_pl_prompt
                .to_lowercase()
                .split(|c: char| !c.is_alphanumeric() && c != '-')
                .filter(|w| w.chars().count() >= 3)
                .map(str::to_string)
                .collect();
            let mut seen_s: std::collections::HashSet<String> = self
                .ai_pl_pinned_seeds
                .iter()
                .map(|(s, _)| s.clone())
                .collect();
            // First pass: exact name/tag matches across all prompt words (e.g. "рок", "гиперпоп")
            for w in &words {
                for st in &self.rotor_stations {
                    let seed = st.seed();
                    if seen_s.contains(&seed) {
                        continue;
                    }
                    let nlow = st.station.name.to_lowercase();
                    let tlow = st.station.id.tag.to_lowercase();
                    if nlow == *w || tlow == *w || tlow == format!("{w}genre") {
                        seen_s.insert(seed.clone());
                        let kind_lbl = match st.station.id.item_type.as_str() {
                            "genre" => "Жанр",
                            "micro-genre" => "Микрожанр",
                            "epoch" => "Эпоха",
                            "mood" => "Настроение",
                            "activity" => "Занятие",
                            _ => "Тег",
                        };
                        prompt_suggestions.push((seed, st.station.name.clone(), kind_lbl));
                    }
                }
            }
            // Second pass: prefix/contains matches for remaining room (up to 8 suggestions)
            for w in &words {
                if prompt_suggestions.len() >= 8 {
                    break;
                }
                for st in &self.rotor_stations {
                    if prompt_suggestions.len() >= 8 {
                        break;
                    }
                    let seed = st.seed();
                    if seen_s.contains(&seed) {
                        continue;
                    }
                    if !matches!(
                        st.station.id.item_type.as_str(),
                        "genre" | "micro-genre" | "mood" | "epoch" | "activity"
                    ) {
                        continue;
                    }
                    let nlow = st.station.name.to_lowercase();
                    let tlow = st.station.id.tag.to_lowercase();
                    if nlow.contains(w.as_str()) || tlow.contains(w.as_str()) {
                        seen_s.insert(seed.clone());
                        let kind_lbl = match st.station.id.item_type.as_str() {
                            "genre" => "Жанр",
                            "micro-genre" => "Микрожанр",
                            "epoch" => "Эпоха",
                            "mood" => "Настроение",
                            "activity" => "Занятие",
                            _ => "Тег",
                        };
                        prompt_suggestions.push((seed, st.station.name.clone(), kind_lbl));
                    }
                }
            }
        }

        let is_yt_only = self.is_youtube_only();
        let is_lg = self.is_liquid_glass();
        let card_r = self.lg_card_radius(12.0);
        let row_r = if is_lg {
            LgViewTokens::TRACK_ROW_RADIUS
        } else {
            8.0
        };
        let row_cover_r = if is_lg {
            LgViewTokens::TRACK_ROW_COVER_RADIUS
        } else {
            5.0
        };

        // ── 01. Full-bleed atmospheric header (matches clean Wave Studio language) ──
        let hero = div()
            .w_full()
            .px_7()
            .when(is_lg, |d| d.pt_2())
            .when(!is_lg, |d| d.pt_6())
            .pb_5()
            .when(!is_lg, |d| {
                d.bg(linear_gradient(
                    180.0,
                    linear_color_stop(theme::with_alpha(accent, 0.13), 0.0),
                    linear_color_stop(rgba(0x00000000), 1.0),
                ))
            })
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
                    .text_color(if is_lg {
                        lg_secondary_ink()
                    } else {
                        theme::text_secondary()
                    })
                    .child(if is_yt_only {
                        "Сборка по описанию через YouTube Music: твои лайки, история, жанры и настроение"
                    } else {
                        "Сборка по описанию из данных Яндекса: твои лайки, история, 700 станций и реальные BPM / энергия"
                    }),
            );

        // ── 02. Prompt & Parameters Studio Card ──
        let prompt_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2p5()
            .child(
                div()
                    .id("ai_pl_prompt_input")
                    .flex_1()
                    .min_w(px(220.))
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
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            this.active_field = ActiveField::AiPlaylistPrompt;
                            this.input_select_all = false;
                            this.focus_handle.focus(window, cx);
                            cx.notify();
                        }),
                    )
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
                                    if self.is_youtube_only() {
                                        "Например: ночной драйв, чилл лоу-фай, инди-рок...|".to_string()
                                    } else {
                                        "Например: ночной драйв, шугейз 90-х 120-140 bpm...|".to_string()
                                    }
                                } else if self.is_youtube_only() {
                                    "Опиши настроение, жанр или артиста (похоже на ...)".to_string()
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
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.ai_pl_prompt.clear();
                                    this.input_select_all = false;
                                    if this.ai_pl_result.is_some() {
                                        this.ai_pl_params_dirty = true;
                                        this.ai_pl_saved_playlist = None;
                                    }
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
                    .when(!self.ai_pl_generating, |d| d.cursor_pointer())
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
        let starters: &[(&str, &str)] = if self.is_youtube_only() {
            &[
                ("Ночной драйв 90-х", "ночной драйв в тачке, шугейз и постпанк 90-е"),
                ("Фокус без слов", "работа и кодинг без слов, спокойная электроника"),
                ("Свежие открытия", "свежие незнакомые треки под мой вкус"),
                ("Тренировка", "качалка энергичный драйв для тренировки"),
                ("Грустный инди", "меланхоличный инди-рок и дрим-поп на вечер"),
            ]
        } else {
            &[
                ("Ночной драйв 90-х", "ночной драйв в тачке, шугейз и постпанк 90-е"),
                ("Фокус без слов", "работа и кодинг без слов, спокойная электроника"),
                ("Свежие открытия", "свежие незнакомые треки под мой вкус"),
                ("Тренировка 130+", "качалка энергичный драйв 130-160 bpm"),
                ("Грустный инди", "меланхоличный инди-рок и дрим-поп на вечер"),
            ]
        };
        let busy = self.ai_pl_generating;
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
                    .when(busy, |d| d.opacity(0.5))
                    .when(!busy, |d| {
                        d.hover(|s| s.bg(theme::bg_chip_hover())).cursor_pointer()
                    })
                    .whitespace_nowrap()
                    .text_xs()
                    .text_color(theme::text_secondary())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.ai_pl_generating {
                            return;
                        }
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
                .child(seg_el.flex_1().min_w_0())
        };

        // 1. Track count
        let mut count_seg = div()
            .flex()
            .flex_wrap()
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
                        if this.ai_pl_count != n {
                            this.ai_pl_count = n;
                            if this.ai_pl_result.is_some() {
                                this.ai_pl_params_dirty = true;
                                this.ai_pl_saved_playlist = None;
                            }
                            cx.notify();
                        }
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
                        if this.ai_pl_familiarity != pct {
                            this.ai_pl_familiarity = pct;
                            if this.ai_pl_result.is_some() {
                                this.ai_pl_params_dirty = true;
                                this.ai_pl_saved_playlist = None;
                            }
                            cx.notify();
                        }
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
                        if this.ai_pl_arc != arc {
                            this.ai_pl_arc = arc;
                            if this.ai_pl_result.is_some() {
                                this.ai_pl_params_dirty = true;
                                this.ai_pl_saved_playlist = None;
                            }
                            cx.notify();
                        }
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
                        if this.ai_pl_bpm != band {
                            this.ai_pl_bpm = band;
                            if this.ai_pl_result.is_some() {
                                this.ai_pl_params_dirty = true;
                                this.ai_pl_saved_playlist = None;
                            }
                            cx.notify();
                        }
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
            .when(!self.is_youtube_only(), |d| {
                d.child(
                    div()
                        .id("ai_sw_noai_row")
                        .flex()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.ai_pl_ai_reduced = !this.ai_pl_ai_reduced;
                            if this.ai_pl_result.is_some() {
                                this.ai_pl_params_dirty = true;
                                this.ai_pl_saved_playlist = None;
                            }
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
            })
            .child(
                div()
                    .id("ai_sw_exp_row")
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.ai_pl_allow_explicit = !this.ai_pl_allow_explicit;
                        if this.ai_pl_result.is_some() {
                            this.ai_pl_params_dirty = true;
                            this.ai_pl_saved_playlist = None;
                        }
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

        if let Some(cur) = self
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
                        if this.ai_pl_result.is_some() {
                            this.ai_pl_params_dirty = true;
                            this.ai_pl_saved_playlist = None;
                        }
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

        let wide = self.center_w() >= self.s(980.0);
        let hide_ym_audio_params = self.is_youtube_only();
        let params_grid = if wide {
            div()
                .flex()
                .gap_6()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(seg_row("Баланс", fam_seg))
                        .when(!hide_ym_audio_params, |d| {
                            d.child(seg_row("Драматургия", arc_seg))
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(seg_row("Длина", count_seg))
                        .when(!hide_ym_audio_params, |d| {
                            d.child(seg_row("Темп BPM", bpm_seg))
                        }),
                )
        } else {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(seg_row("Баланс", fam_seg))
                .when(!hide_ym_audio_params, |d| {
                    d.child(seg_row("Драматургия", arc_seg))
                })
                .child(seg_row("Длина", count_seg))
                .when(!hide_ym_audio_params, |d| {
                    d.child(seg_row("Темп BPM", bpm_seg))
                })
        };

        // Live Yandex tag suggestions based on what's typed in prompt (click to pin exact API seed!)
        let mut suggest_bar: Option<gpui::Div> = None;
        if !prompt_suggestions.is_empty() {
            let mut srow = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .whitespace_nowrap()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child(if is_yt_only {
                            "Закрепить теги:"
                        } else {
                            "Закрепить точные теги Яндекса:"
                        }),
                );
            for (si, (seed, name, kind_lbl)) in prompt_suggestions.into_iter().enumerate() {
                let seed_c = seed.clone();
                let name_c = name.clone();
                srow = srow.child(
                    div()
                        .id(SharedString::from(format!("ai_sug_{si}")))
                        .px_2p5()
                        .py_1()
                        .rounded(px(6.))
                        .bg(surface_2)
                        .hover(|s| s.bg(theme::bg_chip_hover()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.ai_pl_pinned_seeds.iter().any(|(s, _)| s == &seed_c) {
                                this.ai_pl_pinned_seeds
                                    .push((seed_c.clone(), name_c.clone()));
                                if this.ai_pl_result.is_some() {
                                    this.ai_pl_params_dirty = true;
                                    this.ai_pl_saved_playlist = None;
                                }
                            }
                            cx.notify();
                        }))
                        .child(icon(Icon::Plus, 10.0, accent))
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::white())
                                .child(name),
                        )
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_size(px(10.0))
                                .text_color(theme::text_muted())
                                .child(kind_lbl),
                        ),
                );
            }
            suggest_bar = Some(srow);
        }

        // Exact Yandex Genres & Tags Picker (pinned chips + live search across all 700 stations)
        let genre_q = self.ai_pl_genre_query.trim().to_lowercase();
        let curated_genres: &[(&str, &str)] = &[
            ("genre:allrock", "Рок"),
            ("genre:hyperpopgenre", "Гиперпоп"),
            ("genre:postpunk", "Постпанк"),
            ("micro-genre:shoegaze", "Шугейз"),
            ("genre:alternative", "Альтернатива"),
            ("genre:rusrock", "Русский рок"),
            ("genre:indie", "Инди"),
            ("genre:metal", "Метал"),
            ("genre:metalcoregenre", "Металкор"),
            ("genre:rusrap", "Русский рэп"),
            ("genre:rap", "Рэп и хип-хоп"),
            ("genre:phonkgenre", "Фонк"),
            ("genre:electronics", "Электроника"),
            ("micro-genre:synthwave", "Синтвейв"),
            ("micro-genre:breakcore", "Брейккор"),
            ("genre:dnb", "Драм-н-бэйс"),
            ("genre:ambientgenre", "Эмбиент"),
            ("genre:pop", "Поп"),
            ("epoch:nineties", "1990-е"),
            ("epoch:eighties", "1980-е"),
        ];

        let picker_items: Vec<(String, String)> = if !genre_q.is_empty() {
            self.rotor_stations
                .iter()
                .filter(|st| {
                    matches!(
                        st.station.id.item_type.as_str(),
                        "genre" | "micro-genre" | "mood" | "epoch" | "activity" | "local-language"
                    ) && (st.station.name.to_lowercase().contains(&genre_q)
                        || st.station.id.tag.to_lowercase().contains(&genre_q))
                })
                .take(24)
                .map(|st| (st.seed(), st.station.name.clone()))
                .collect()
        } else {
            curated_genres
                .iter()
                .map(|(s, n)| ((*s).to_string(), (*n).to_string()))
                .collect()
        };

        let mut pinned_tray = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1p5();
        for (pi, (seed, label)) in self.ai_pl_pinned_seeds.iter().enumerate() {
            let s_rm = seed.clone();
            pinned_tray = pinned_tray.child(
                div()
                    .id(SharedString::from(format!("ai_pin_{pi}")))
                    .px_2p5()
                    .py_1()
                    .rounded(px(6.))
                    .bg(accent)
                    .hover(move |s| s.bg(accent_hover))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ai_pl_pinned_seeds.retain(|(s, _)| s != &s_rm);
                        if this.ai_pl_result.is_some() {
                            this.ai_pl_params_dirty = true;
                            this.ai_pl_saved_playlist = None;
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(ink)
                            .child(label.clone()),
                    )
                    .child(icon(Icon::Close, 9.0, ink)),
            );
        }

        let mut genre_chips = div().flex().flex_wrap().items_center().gap_1p5();
        for (gi, (seed, label)) in picker_items.into_iter().enumerate() {
            let pinned = self.ai_pl_pinned_seeds.iter().any(|(s, _)| s == &seed);
            let s_tog = seed.clone();
            let l_tog = label.clone();
            genre_chips = genre_chips.child(
                div()
                    .id(SharedString::from(format!("ai_gn_{gi}")))
                    .px_2p5()
                    .py_1()
                    .rounded(px(6.))
                    .bg(if pinned { accent } else { recessed })
                    .hover(move |s| {
                        s.bg(if pinned {
                            accent_hover
                        } else {
                            theme::bg_chip_hover()
                        })
                    })
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(pos) = this
                            .ai_pl_pinned_seeds
                            .iter()
                            .position(|(s, _)| s == &s_tog)
                        {
                            this.ai_pl_pinned_seeds.remove(pos);
                        } else {
                            this.ai_pl_pinned_seeds
                                .push((s_tog.clone(), l_tog.clone()));
                        }
                        if this.ai_pl_result.is_some() {
                            this.ai_pl_params_dirty = true;
                            this.ai_pl_saved_playlist = None;
                        }
                        cx.notify();
                    }))
                    .child(icon(
                        if pinned { Icon::Check } else { Icon::Plus },
                        9.5,
                        if pinned { ink } else { theme::text_muted() },
                    ))
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_xs()
                            .font_weight(if pinned {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if pinned {
                                ink
                            } else {
                                theme::text_secondary()
                            })
                            .child(label),
                    ),
            );
        }

        let genre_picker_block = div()
            .flex()
            .flex_col()
            .gap_2p5()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .child(
                                div()
                                    .whitespace_nowrap()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::white())
                                    .child(if is_yt_only {
                                        "Жанры и теги"
                                    } else {
                                        "Точные жанры и теги Яндекса"
                                    }),
                            )
                            .when(!self.ai_pl_pinned_seeds.is_empty(), |d| {
                                d.child(
                                    div()
                                        .id("ai_pins_clear")
                                        .cursor_pointer()
                                        .text_xs()
                                        .text_color(theme::text_muted())
                                        .hover(|s| s.text_color(theme::white()))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ai_pl_pinned_seeds.clear();
                                            if this.ai_pl_result.is_some() {
                                                this.ai_pl_params_dirty = true;
                                                this.ai_pl_saved_playlist = None;
                                            }
                                            cx.notify();
                                        }))
                                        .child("Сбросить"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id("ai_pl_genre_search")
                            .w(px(260.))
                            .max_w_full()
                            .px_3()
                            .py_1()
                            .rounded(px(7.))
                            .bg(recessed)
                            .when(genre_search_focused, |d| {
                                d.border_1().border_color(theme::with_alpha(accent, 0.55))
                            })
                            .cursor_text()
                            .flex()
                            .items_center()
                            .gap_2()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.active_field = ActiveField::AiPlaylistGenreSearch;
                                    this.input_select_all = false;
                                    this.focus_handle.focus(window, cx);
                                    cx.notify();
                                }),
                            )
                            .child(icon(Icon::Search, 12.0, theme::text_muted()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .text_color(if self.ai_pl_genre_query.is_empty() {
                                        theme::text_muted()
                                    } else {
                                        theme::white()
                                    })
                                    .child(if self.ai_pl_genre_query.is_empty() {
                                        if genre_search_focused {
                                            if self.is_youtube_only() {
                                                "рок, чилл, хип-хоп, фокус...|".to_string()
                                            } else {
                                                "гиперпоп, металкор, шугейз...|".to_string()
                                            }
                                        } else if self.is_youtube_only() {
                                            "Найти жанр или настроение...".to_string()
                                        } else {
                                            "Найти любой из 700 жанров...".to_string()
                                        }
                                    } else if genre_search_focused {
                                        format!("{}|", self.ai_pl_genre_query)
                                    } else {
                                        self.ai_pl_genre_query.clone()
                                    }),
                            )
                            .when(!self.ai_pl_genre_query.is_empty(), |d| {
                                d.child(
                                    div()
                                        .id("ai_pl_genre_search_clear")
                                        .p_0p5()
                                        .rounded(px(4.))
                                        .hover(|s| s.bg(rgba(0xffffff1a)))
                                        .cursor_pointer()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.ai_pl_genre_query.clear();
                                            this.input_select_all = false;
                                            cx.notify();
                                        }))
                                        .child(icon(Icon::Close, 10.5, theme::text_muted())),
                                )
                            }),
                    ),
            )
            .when(!self.ai_pl_pinned_seeds.is_empty(), |d| d.child(pinned_tray))
            .child(genre_chips);

        let studio_card = div()
            .p_5()
            .rounded(px(card_r))
            .bg(surface)
            .flex()
            .flex_col()
            .gap_3p5()
            .child(prompt_row)
            .when_some(suggest_bar, |d, sb| d.child(sb))
            .child(starter_row)
            .child(div().w_full().h(px(1.)).bg(rgba(0xffffff0c)))
            .child(genre_picker_block)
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
                    .rounded(px(self.lg_card_cover_radius(10.0)))
                    .bg(rgba(0xf15e6c1a))
                    .text_xs()
                    .text_color(theme::danger_red())
                    .child(err.clone()),
            );
        }

        if self.ai_pl_generating && self.ai_pl_result.is_none() {
            body = body.child(
                div()
                    .p_6()
                    .rounded(px(card_r))
                    .bg(surface)
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(icon(Icon::Wave, 18.0, accent))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::white())
                                    .child("Собираю плейлист..."),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child("Подбираю треки по твоему описанию, лайкам, станциям и BPM"),
                            ),
                    ),
            );
        }

        // ── 03. Generated Playlist Preview + Energy Curve + Save to Yandex Music ──
        if let Some(ref gen_pl) = self.ai_pl_result {
            let track_count = gen_pl.tracks.len();
            let has_tracks = track_count > 0;
            let can_save = has_tracks && !self.ai_pl_saving;
            let total_secs: f64 = gen_pl.tracks.iter().map(|t| t.track.duration_secs()).sum();
            let mins = (total_secs / 60.0).round() as u64;
            let dur_str = if mins >= 60 {
                format!("{} ч {} мин", mins / 60, mins % 60)
            } else {
                format!("{mins} мин")
            };
            let labels_str = if gen_pl.seed_labels.is_empty() {
                if is_yt_only {
                    "Персональный микс YouTube Music".to_string()
                } else {
                    "Персональный профиль Яндекса".to_string()
                }
            } else {
                gen_pl
                    .seed_labels
                    .iter()
                    .take(4)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" · ")
            };
            let live_summary = if !has_tracks {
                format!("{labels_str} · 0 треков")
            } else {
                let track_word =
                    theme::plural_ru(track_count as i64, "трек", "трека", "треков");
                let lib_cnt = gen_pl.tracks.iter().filter(|t| t.from_library).count();
                let lib_pct = (lib_cnt * 100) / track_count;
                let bpm_vals: Vec<f32> = gen_pl.tracks.iter().filter_map(|t| t.bpm).collect();
                let avg_bpm_str = if bpm_vals.is_empty() {
                    String::new()
                } else {
                    let avg = bpm_vals.iter().sum::<f32>() / bpm_vals.len() as f32;
                    format!(" · ~{} BPM", avg.round() as u32)
                };
                format!(
                    "{labels_str} · {track_count} {track_word} · {lib_pct}% из медиатеки{avg_bpm_str} · {dur_str}"
                )
            };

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

            let mut list = div().flex().flex_col().gap_0p5();
            for (idx, item) in gen_pl.tracks.iter().enumerate() {
                let tr = &item.track;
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

                let is_blocked_ym = self.is_track_blocked_by_ym(tr);
                let red = theme::danger_red();
                let liked = self.ui.liked_ids.contains(&tr.id);
                let pinned_track = self.ai_pl_pinned_track_ids.contains(&tr.id);
                let tr_like = tr.clone();
                let pin_tid = tr.id.clone();

                let mut row_artists = div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .text_size(px(11.0))
                    .text_color(theme::text_secondary());
                if tr.artists.is_empty() {
                    row_artists = row_artists.child(tr.artist_names());
                } else {
                    for (ai, art) in tr.artists.iter().enumerate() {
                        if ai > 0 {
                            row_artists =
                                row_artists.child(div().flex_shrink_0().mr_1().child(","));
                        }
                        let aid = art.id.clone();
                        row_artists = row_artists.child(
                            div()
                                .id(SharedString::from(format!("ai_tr_art_{idx}_{ai}")))
                                .truncate()
                                .when(!aid.is_empty(), |d| {
                                    d.cursor_pointer()
                                        .hover(|s| s.text_color(theme::white()).underline())
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.navigate(Page::Artist(aid.clone()), cx);
                                        }))
                                })
                                .child(art.name.clone()),
                        );
                    }
                }

                list = list.child(
                    div()
                        .id(SharedString::from(format!("ai_tr_{idx}")))
                        .px_2p5()
                        .py_1p5()
                        .rounded(px(row_r))
                        .when(is_blocked_ym, |d| {
                            d.bg(theme::with_alpha(red, 0.11))
                                .border_1()
                                .border_color(theme::with_alpha(red, 0.36))
                        })
                        .when(!is_blocked_ym && is_cur, |d| d.bg(theme::bg_row_active()))
                        .hover(move |s| {
                            if is_blocked_ym {
                                s.bg(theme::with_alpha(red, 0.19))
                            } else {
                                s.bg(theme::bg_row_hover())
                            }
                        })
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_3()
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                if let Some(track) = this
                                    .ai_pl_result
                                    .as_ref()
                                    .and_then(|res| res.tracks.get(idx))
                                    .map(|item| item.track.clone())
                                {
                                    this.open_track_context_menu(track, idx, None, ev.position, cx);
                                }
                            }),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let Some(ref res) = this.ai_pl_result else {
                                return;
                            };
                            let q: Vec<Track> = res.tracks.iter().map(|t| t.track.clone()).collect();
                            let c = this.core.clone();
                            this.rt.spawn(async move { c.play_queue(q, idx, false).await });
                            cx.notify();
                        }))
                        .child(
                            div()
                                .w(self.spx(22.))
                                .flex_shrink_0()
                                .text_xs()
                                .when(is_lg, |d| d.font_features(lg_tabular_nums()))
                                .text_color(if is_blocked_ym {
                                    red
                                } else if is_cur {
                                    accent
                                } else {
                                    theme::text_muted()
                                })
                                .child(if is_blocked_ym {
                                    icon(Icon::Dislike, 13.0, red).into_any_element()
                                } else {
                                    format!("{}", idx + 1).into_any_element()
                                }),
                        )
                        .child(self.cover_img(tr.cover_url(100), 38.0, row_cover_r))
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
                                        .w_full()
                                        .min_w_0()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(if is_blocked_ym {
                                                    red
                                                } else if is_cur {
                                                    accent
                                                } else {
                                                    theme::white()
                                                })
                                                .child(tr.display_title()),
                                        )
                                        .when(is_blocked_ym, |d| {
                                            d.child(self.blocked_track_badge())
                                        }),
                                )
                                .child(row_artists),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("ai_tr_pin_{idx}")))
                                .flex_shrink_0()
                                .p_1()
                                .rounded(px(5.))
                                .bg(if pinned_track {
                                    theme::with_alpha(accent, 0.16)
                                } else {
                                    rgba(0x00000000).into()
                                })
                                .opacity(if pinned_track { 1.0 } else { 0.45 })
                                .hover(move |s| {
                                    s.opacity(1.0).bg(if pinned_track {
                                        theme::with_alpha(accent, 0.28)
                                    } else {
                                        rgba(0xffffff16).into()
                                    })
                                })
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    if !this.ai_pl_pinned_track_ids.remove(&pin_tid) {
                                        this.ai_pl_pinned_track_ids.insert(pin_tid.clone());
                                        this.show_toast(
                                            "Трек закреплён — останется сверху при пересборке",
                                        );
                                    }
                                    cx.notify();
                                }))
                                .child(icon(
                                    Icon::Pin,
                                    self.s(12.0),
                                    if pinned_track {
                                        accent
                                    } else {
                                        theme::text_muted()
                                    },
                                )),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("ai_tr_lk_{idx}")))
                                .flex_shrink_0()
                                .p_1()
                                .rounded_full()
                                .opacity(if liked { 1.0 } else { 0.45 })
                                .hover(|s| s.opacity(1.0).bg(theme::bg_chip()))
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    let c = this.core.clone();
                                    let t = tr_like.clone();
                                    this.rt.spawn(async move { c.toggle_like_track(t).await });
                                    cx.notify();
                                }))
                                .child(icon(
                                    if liked {
                                        Icon::HeartFilled
                                    } else {
                                        Icon::HeartOutline
                                    },
                                    self.s(13.5),
                                    if liked {
                                        theme::heart_red()
                                    } else {
                                        theme::text_muted()
                                    },
                                )),
                        )
                        .when(!bpm_txt.is_empty(), |d| {
                            d.child(
                                div()
                                    .w(self.spx(58.))
                                    .flex_shrink_0()
                                    .text_size(px(11.0))
                                    .when(is_lg, |d| d.font_features(lg_tabular_nums()))
                                    .text_color(theme::text_muted())
                                    .child(bpm_txt),
                            )
                        })
                        .child(
                            div()
                                .w(self.spx(38.))
                                .flex_shrink_0()
                                .text_xs()
                                .when(is_lg, |d| d.font_features(lg_tabular_nums()))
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
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    let removed = this.ai_pl_result.as_mut().and_then(|res| {
                                        (idx < res.tracks.len()).then(|| res.tracks.remove(idx))
                                    });
                                    if let Some(removed) = removed {
                                        this.ai_pl_saved_playlist = None;
                                        let title = removed.track.display_title();
                                        this.show_toast_with_undo(
                                            format!("Убрано: {title}"),
                                            ToastUndoAction::AiPlaylistRemove {
                                                track: removed,
                                                index: idx,
                                            },
                                        );
                                    }
                                    cx.notify();
                                }))
                                .child(icon(Icon::Close, 11.0, theme::text_muted())),
                        ),
                );
            }

            let saved_pl = self.ai_pl_saved_playlist;
            let can_save_btn = saved_pl.is_some() || can_save;
            let regen_dirty = self.ai_pl_params_dirty && !busy;

            let mut preview_card = div()
                .p_5()
                .rounded(px(card_r))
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
                                        .bg(if title_focused {
                                            recessed
                                        } else {
                                            rgba(0x00000000).into()
                                        })
                                        .when(title_focused, |d| {
                                            d.border_1()
                                                .border_color(theme::with_alpha(accent, 0.55))
                                        })
                                        .hover(|s| s.bg(rgba(0xffffff0a)))
                                        .cursor_text()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, window, cx| {
                                                cx.stop_propagation();
                                                this.active_field = ActiveField::AiPlaylistTitle;
                                                this.input_select_all = false;
                                                this.focus_handle.focus(window, cx);
                                                cx.notify();
                                            }),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_lg()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(theme::white())
                                                .child(if title_focused {
                                                    format!("{}|", self.ai_pl_title_input)
                                                } else if self.ai_pl_title_input.is_empty() {
                                                    gen_pl.title.clone()
                                                } else {
                                                    self.ai_pl_title_input.clone()
                                                }),
                                        )
                                        .when(!self.ai_pl_title_input.is_empty(), |d| {
                                            d.child(
                                                div()
                                                    .id("ai_pl_title_clear")
                                                    .p_1()
                                                    .rounded(px(5.))
                                                    .hover(|s| s.bg(rgba(0xffffff1a)))
                                                    .cursor_pointer()
                                                    .flex_shrink_0()
                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation()
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.ai_pl_title_input.clear();
                                                        this.ai_pl_title_dirty = false;
                                                        this.ai_pl_saved_playlist = None;
                                                        this.input_select_all = false;
                                                        cx.notify();
                                                    }))
                                                    .child(icon(
                                                        Icon::Close,
                                                        11.0,
                                                        theme::text_muted(),
                                                    )),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .px_2p5()
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .child(live_summary),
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
                                        .bg(if has_tracks { accent } else { surface_2 })
                                        .when(!has_tracks, |d| d.opacity(0.45))
                                        .when(has_tracks, |d| {
                                            d.hover(move |s| s.bg(accent_hover)).cursor_pointer()
                                        })
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let Some(q) = this.ai_pl_result.as_ref().map(|r| {
                                                r.tracks
                                                    .iter()
                                                    .map(|t| t.track.clone())
                                                    .collect::<Vec<_>>()
                                            }) else {
                                                return;
                                            };
                                            if q.is_empty() {
                                                return;
                                            }
                                            let c = this.core.clone();
                                            this.rt.spawn(async move {
                                                c.play_queue(q, 0, false).await;
                                            });
                                            cx.notify();
                                        }))
                                        .child(icon(
                                            Icon::Play,
                                            11.5,
                                            if has_tracks {
                                                ink
                                            } else {
                                                theme::text_muted()
                                            },
                                        ))
                                        .child(
                                            div()
                                                .whitespace_nowrap()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(if has_tracks {
                                                    ink
                                                } else {
                                                    theme::text_muted()
                                                })
                                                .child("Слушать"),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("ai_pl_save_ym")
                                        .h(px(36.))
                                        .px_3p5()
                                        .rounded(px(8.))
                                        .bg(if saved_pl.is_some() {
                                            theme::with_alpha(theme::badge_green(), 0.16)
                                        } else {
                                            surface_2
                                        })
                                        .when(saved_pl.is_some(), |d| {
                                            d.border_1().border_color(theme::with_alpha(
                                                theme::badge_green(),
                                                0.40,
                                            ))
                                        })
                                        .when(!can_save_btn, |d| d.opacity(0.45))
                                        .when(can_save_btn, |d| {
                                            d.hover(move |s| {
                                                s.bg(if saved_pl.is_some() {
                                                    theme::with_alpha(theme::badge_green(), 0.26)
                                                } else {
                                                    theme::bg_chip_hover()
                                                })
                                            })
                                            .cursor_pointer()
                                        })
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some((owner_uid, kind)) =
                                                this.ai_pl_saved_playlist
                                            {
                                                this.navigate(
                                                    Page::Playlist { owner_uid, kind },
                                                    cx,
                                                );
                                                return;
                                            }
                                            if this.ai_pl_saving {
                                                return;
                                            }
                                            let Some(trs) = this.ai_pl_result.as_ref().map(|r| {
                                                r.tracks
                                                    .iter()
                                                    .map(|t| t.track.clone())
                                                    .collect::<Vec<_>>()
                                            }) else {
                                                return;
                                            };
                                            if trs.is_empty() {
                                                return;
                                            }
                                            let title = if this.ai_pl_title_input.trim().is_empty()
                                            {
                                                this.ai_pl_result
                                                    .as_ref()
                                                    .map(|r| r.title.clone())
                                                    .unwrap_or_else(|| "AI-плейлист".into())
                                            } else {
                                                this.ai_pl_title_input.trim().to_string()
                                            };
                                            this.ai_pl_saving = true;
                                            let dest = if this.is_youtube_only() {
                                                "Медиатеку"
                                            } else {
                                                "Яндекс Музыку"
                                            };
                                            this.show_toast(format!(
                                                "Сохраняю «{title}» в {dest}..."
                                            ));
                                            let c = this.core.clone();
                                            this.rt.spawn(async move {
                                                c.save_tracks_as_playlist(title, trs).await;
                                            });
                                            cx.notify();
                                        }))
                                        .child(icon(
                                            if saved_pl.is_some() {
                                                Icon::Check
                                            } else {
                                                Icon::Plus
                                            },
                                            12.0,
                                            if saved_pl.is_some() {
                                                theme::badge_green()
                                            } else if has_tracks {
                                                accent
                                            } else {
                                                theme::text_muted()
                                            },
                                        ))
                                        .child(
                                            div()
                                                .whitespace_nowrap()
                                                .text_xs()
                                                .font_weight(if saved_pl.is_some() {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::MEDIUM
                                                })
                                                .text_color(if saved_pl.is_some() || has_tracks {
                                                    theme::white()
                                                } else {
                                                    theme::text_muted()
                                                })
                                                .child(if saved_pl.is_some() {
                                                    "Сохранено ✓ · Открыть плейлист"
                                                } else if self.ai_pl_saving {
                                                    "Сохраняю..."
                                                } else if is_yt_only {
                                                    "Сохранить в Медиатеку"
                                                } else {
                                                    "Сохранить в Яндекс Музыку"
                                                }),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("ai_pl_regen")
                                        .h(px(36.))
                                        .px_3p5()
                                        .rounded(px(8.))
                                        .bg(if regen_dirty {
                                            accent
                                        } else {
                                            rgba(0xffffff0a).into()
                                        })
                                        .when(busy, |d| d.opacity(0.5))
                                        .when(!busy, |d| {
                                            d.hover(move |s| {
                                                s.bg(if regen_dirty {
                                                    accent_hover
                                                } else {
                                                    rgba(0xffffff16).into()
                                                })
                                            })
                                            .cursor_pointer()
                                        })
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if this.ai_pl_generating {
                                                return;
                                            }
                                            this.trigger_ai_playlist_generate(cx);
                                        }))
                                        .child(icon(
                                            Icon::Repeat,
                                            12.0,
                                            if regen_dirty {
                                                ink
                                            } else {
                                                theme::text_secondary()
                                            },
                                        ))
                                        .child(
                                            div()
                                                .whitespace_nowrap()
                                                .text_xs()
                                                .font_weight(if regen_dirty {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::NORMAL
                                                })
                                                .text_color(if regen_dirty {
                                                    ink
                                                } else {
                                                    theme::text_secondary()
                                                })
                                                .child(if busy {
                                                    "Пересобираю..."
                                                } else if self.ai_pl_params_dirty {
                                                    "Пересобрать с новыми параметрами"
                                                } else {
                                                    "Пересобрать"
                                                }),
                                        ),
                                ),
                        ),
                );

            if has_tracks {
                preview_card = preview_card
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
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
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
            } else {
                preview_card = preview_card.child(
                    div()
                        .py_6()
                        .px_4()
                        .rounded(px(9.))
                        .bg(recessed)
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_secondary())
                                .child("Все треки удалены из подборки"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::text_muted())
                                .child("Нажми «Пересобрать» выше, чтобы собрать новый список"),
                        ),
                );
            }

            body = body.child(preview_card);
        }

        div().flex().flex_col().w_full().pb_8().child(hero).child(body)
    }
}
