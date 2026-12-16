use super::types::*;
use super::YmApp;
use crate::icons::{icon, Icon};
use crate::theme::{self};
use gpui::{
    div, linear_color_stop, linear_gradient, prelude::*, px, rgb, rgba,
    Context, FontWeight, SharedString,
};

impl YmApp {
    // ─────────────────────────── Wave View ───────────────────────────

    pub(super) fn render_wave(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let wave_playing = self.ui.wave_active && self.ui.is_playing;
        let has_filters = !self.selected_wave_seeds.is_empty();
        let has_saveable_active = self.ui.wave_active
            && !self.active_wave_seeds.is_empty()
            && !(self.active_wave_seeds.len() == 1
                && self.active_wave_seeds[0] == "user:onyourwave");
        let can_save_preset = has_filters || has_saveable_active;

        let active_label = if self.ui.wave_active && !self.active_wave_title.is_empty() {
            format!("Сейчас играет: {} • {}", self.active_wave_title, self.active_wave_subtitle)
        } else {
            "Бесконечный поток — включай сразу, сохраняй пресеты или комбинируй фильтры ниже"
                .to_string()
        };

        let mut col = div()
            .flex()
            .flex_col()
            .gap_6()
            .px_6()
            .pb_8()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_6()
                    .rounded(px(12.))
                    .bg(linear_gradient(
                        135.0,
                        linear_color_stop(rgb(0x4a3408), 0.0),
                        linear_color_stop(rgb(0x181818), 1.0),
                    ))
                    .child(
                        div()
                            .text_3xl()
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(theme::white())
                            .child("Моя волна"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme::text_secondary())
                            .child(active_label),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_3()
                            .pt_2()
                            .child(
                                div()
                                    .id("wave_big_go")
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px_6()
                                    .h(px(44.))
                                    .rounded_full()
                                    .bg(theme::accent_gold())
                                    .hover(|s| s.bg(theme::accent_gold_hover()))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.selected_wave_seeds.is_empty() {
                                            let mut seeds = vec!["user:onyourwave".to_string()];
                                            let mut sorted: Vec<String> =
                                                this.selected_wave_seeds.iter().cloned().collect();
                                            sorted.sort();
                                            seeds.extend(sorted);
                                            let sub = this.describe_wave_seeds(&seeds);
                                            let title = format!("Волна: {sub}");
                                            this.start_wave_full(seeds, title, Some(sub), None, cx);
                                        } else {
                                            this.start_default_wave(cx);
                                        }
                                    }))
                                    .child(icon(
                                        if wave_playing && !has_filters {
                                            Icon::Pause
                                        } else {
                                            Icon::Play
                                        },
                                        17.0,
                                        theme::text_dark(),
                                    ))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::text_dark())
                                            .child(if has_filters {
                                                format!("Запустить ({})", self.selected_wave_seeds.len())
                                            } else if wave_playing {
                                                "Пауза".into()
                                            } else {
                                                "Включить Мою волну".into()
                                            }),
                                    ),
                            )
                            .when(can_save_preset, |d| {
                                d.child(
                                    div()
                                        .id("wave_save_preset_btn")
                                        .px_4()
                                        .h(px(44.))
                                        .rounded_full()
                                        .bg(rgba(0xffcc0022))
                                        .border_1()
                                        .border_color(rgba(0xffcc0066))
                                        .hover(|s| s.bg(rgba(0xffcc0036)))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::accent_gold())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let (seeds, sub, default_name, cover) =
                                                if !this.selected_wave_seeds.is_empty() {
                                                    let mut seeds =
                                                        vec!["user:onyourwave".to_string()];
                                                    let mut sorted: Vec<String> = this
                                                        .selected_wave_seeds
                                                        .iter()
                                                        .cloned()
                                                        .collect();
                                                    sorted.sort();
                                                    seeds.extend(sorted);
                                                    let sub = this.describe_wave_seeds(&seeds);
                                                    (seeds, sub.clone(), sub, None)
                                                } else {
                                                    (
                                                        this.active_wave_seeds.clone(),
                                                        this.active_wave_subtitle.clone(),
                                                        this.active_wave_title.clone(),
                                                        this.active_wave_cover.clone(),
                                                    )
                                                };
                                            this.open_input_modal(
                                                InputModal::SaveWavePreset {
                                                    seeds,
                                                    subtitle: sub,
                                                    cover_url: cover,
                                                },
                                                default_name,
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child(icon(Icon::StarFilled, 15.0, theme::accent_gold()))
                                        .child("Сохранить пресет"),
                                )
                            })
                            .when(has_filters, |d| {
                                d.child(
                                    div()
                                        .id("wave_clear_btn")
                                        .px_4()
                                        .h(px(44.))
                                        .rounded_full()
                                        .bg(theme::bg_chip())
                                        .hover(|s| s.bg(theme::bg_chip_hover()))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .text_sm()
                                        .text_color(theme::white())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.selected_wave_seeds.clear();
                                            cx.notify();
                                        }))
                                        .child("Сбросить"),
                                )
                            }),
                    ),
            );

        // 1. User's saved Wave Presets
        {
            let mut grid = div().flex().flex_wrap().gap_3();
            for (pi, pr) in self.ui.settings.wave_presets.iter().enumerate() {
                let seeds = pr.seeds.clone();
                let name = pr.name.clone();
                let sub = pr.subtitle.clone();
                let cov = pr.cover_url.clone();
                let pid_ren = pr.id.clone();
                let name_ren = pr.name.clone();
                let pid_del = pr.id.clone();
                let name_del = pr.name.clone();
                let active_now = self.ui.wave_active && self.active_wave_seeds == pr.seeds;

                grid = grid.child(
                    div()
                        .id(SharedString::from(format!("wp_card_{pi}")))
                        .w(self.spx(248.))
                        .flex_shrink_0()
                        .p_3()
                        .rounded(px(10.))
                        .bg(if active_now {
                            rgba(0xffcc001e)
                        } else {
                            theme::bg_card().into()
                        })
                        .border_1()
                        .border_color(if active_now {
                            theme::accent_gold()
                        } else {
                            rgba(0xffffff12).into()
                        })
                        .hover(|s| s.bg(theme::bg_card_hover()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_3()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.start_wave_full(
                                seeds.clone(),
                                name.clone(),
                                Some(sub.clone()),
                                cov.clone(),
                                cx,
                            );
                        }))
                        .child(if let Some(ref url) = pr.cover_url {
                            self.cover_img(Some(url.clone()), 46.0, 8.0)
                        } else {
                            div()
                                .size(self.spx(46.))
                                .flex_shrink_0()
                                .rounded(px(8.))
                                .bg(rgba(0xffcc0022))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(Icon::StarFilled, self.s(20.0), theme::accent_gold()))
                        })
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
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(if active_now {
                                            theme::accent_gold()
                                        } else {
                                            theme::white()
                                        })
                                        .child(pr.name.clone()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .child(pr.subtitle.clone()),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_0p5()
                                .child(
                                    div()
                                        .id(SharedString::from(format!("wp_ren_{pi}")))
                                        .p_1p5()
                                        .rounded_full()
                                        .hover(|s| s.bg(rgba(0xffffff1e)))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.open_input_modal(
                                                InputModal::RenameWavePreset {
                                                    preset_id: pid_ren.clone(),
                                                },
                                                name_ren.clone(),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child(icon(Icon::Edit, self.s(13.0), theme::text_muted())),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("wp_del_{pi}")))
                                        .p_1p5()
                                        .rounded_full()
                                        .hover(|s| s.bg(rgba(0xffffff1e)))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            let id = pid_del.clone();
                                            this.core.mutate_settings(|s| {
                                                s.wave_presets.retain(|p| p.id != id);
                                            });
                                            this.show_toast(format!("Пресет «{name_del}» удалён"));
                                            cx.notify();
                                        }))
                                        .child(icon(Icon::Trash, self.s(13.0), theme::text_muted())),
                                ),
                        ),
                );
            }

            if !self.ui.settings.wave_presets.is_empty() {
                col = col.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .child(
                            div()
                                .text_base()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::white())
                                .child("Мои пресеты волны"),
                        )
                        .child(grid),
                );
            }
        }

        // 2. Auto-remembered recent waves (from tracks, artists, albums, playlists, or filters!)
        if !self.ui.settings.recent_waves.is_empty() {
            let mut rec_grid = div().flex().flex_wrap().gap_2p5();
            for (ri, rw) in self.ui.settings.recent_waves.iter().enumerate() {
                let already_saved = self
                    .ui
                    .settings
                    .wave_presets
                    .iter()
                    .any(|p| p.seeds == rw.seeds);
                let seeds = rw.seeds.clone();
                let name = rw.name.clone();
                let sub = rw.subtitle.clone();
                let cov = rw.cover_url.clone();

                let save_seeds = rw.seeds.clone();
                let save_name = rw.name.clone();
                let save_sub = rw.subtitle.clone();
                let save_cov = rw.cover_url.clone();

                rec_grid = rec_grid.child(
                    div()
                        .id(SharedString::from(format!("rw_card_{ri}")))
                        .w(self.spx(248.))
                        .flex_shrink_0()
                        .p_2p5()
                        .rounded(px(9.))
                        .bg(theme::bg_card())
                        .hover(|s| s.bg(theme::bg_card_hover()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_2p5()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.start_wave_full(
                                seeds.clone(),
                                name.clone(),
                                Some(sub.clone()),
                                cov.clone(),
                                cx,
                            );
                        }))
                        .child(if let Some(ref url) = rw.cover_url {
                            self.cover_img(Some(url.clone()), 40.0, 6.0)
                        } else {
                            div()
                                .size(self.spx(40.))
                                .flex_shrink_0()
                                .rounded(px(6.))
                                .bg(theme::bg_chip())
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(Icon::Wave, self.s(17.0), theme::accent_gold()))
                        })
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
                                        .child(rw.name.clone()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .child(rw.subtitle.clone()),
                                ),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("rw_save_{ri}")))
                                .p_1p5()
                                .rounded_full()
                                .hover(|s| s.bg(rgba(0xffcc0026)))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.open_input_modal(
                                        InputModal::SaveWavePreset {
                                            seeds: save_seeds.clone(),
                                            subtitle: save_sub.clone(),
                                            cover_url: save_cov.clone(),
                                        },
                                        save_name.clone(),
                                        window,
                                        cx,
                                    );
                                }))
                                .child(icon(
                                    if already_saved {
                                        Icon::StarFilled
                                    } else {
                                        Icon::Star
                                    },
                                    self.s(14.0),
                                    if already_saved {
                                        theme::accent_gold()
                                    } else {
                                        theme::text_secondary()
                                    },
                                )),
                        ),
                );
            }

            col = col.child(
                div()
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
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::white())
                                    .child("Недавние волны"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_muted())
                                    .child("Нажми ★ чтобы сохранить как постоянный пресет"),
                            ),
                    )
                    .child(rec_grid),
            );
        }

        // 3. Curated quick presets
        {
            let quick_presets: &[(&str, &str, &[&str])] = &[
                (
                    "Энергия и драйв",
                    "Бодрое • Популярное",
                    &["user:onyourwave", "moodEnergy:active", "diversity:popular"],
                ),
                (
                    "Ночной чилл",
                    "Спокойное • Незнакомое",
                    &["user:onyourwave", "moodEnergy:calm", "diversity:discover"],
                ),
                (
                    "Свежие открытия",
                    "Незнакомое",
                    &["user:onyourwave", "diversity:discover"],
                ),
                (
                    "Только любимое",
                    "Любимое",
                    &["user:onyourwave", "diversity:favorite"],
                ),
                (
                    "Фокус без слов",
                    "Спокойное • Без слов",
                    &[
                        "user:onyourwave",
                        "moodEnergy:calm",
                        "language:without-words",
                    ],
                ),
            ];
            let mut qp_row = div().flex().flex_wrap().gap_2();
            for (qi, (title, sub, seeds)) in quick_presets.iter().enumerate() {
                let svec: Vec<String> = seeds.iter().map(|s| s.to_string()).collect();
                let t = (*title).to_string();
                let su = (*sub).to_string();
                qp_row = qp_row.child(
                    div()
                        .id(SharedString::from(format!("wqp_{qi}")))
                        .px_3p5()
                        .py_2()
                        .rounded(px(9.))
                        .bg(theme::bg_chip())
                        .hover(|s| s.bg(theme::bg_chip_hover()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_2()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.start_wave_full(
                                svec.clone(),
                                t.clone(),
                                Some(su.clone()),
                                None,
                                cx,
                            );
                        }))
                        .child(icon(Icon::Wave, self.s(13.0), theme::accent_gold()))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::white())
                                .child(*title),
                        ),
                );
            }
            col = col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::white())
                            .child("Готовые пресеты"),
                    )
                    .child(qp_row),
            );
        }

        let builtin: &[(&str, &[(&str, &str)])] = &[
            (
                "Настроение",
                &[
                    ("Бодрое", "moodEnergy:active"),
                    ("Весёлое", "moodEnergy:fun"),
                    ("Спокойное", "moodEnergy:calm"),
                    ("Грустное", "moodEnergy:sad"),
                ],
            ),
            (
                "Характер",
                &[
                    ("Любимое", "diversity:favorite"),
                    ("Незнакомое", "diversity:discover"),
                    ("Популярное", "diversity:popular"),
                ],
            ),
            (
                "Язык",
                &[
                    ("Русский", "language:russian"),
                    ("Иностранный", "language:not-russian"),
                    ("Без слов", "language:without-words"),
                ],
            ),
        ];

        for (gi, (title, items)) in builtin.iter().enumerate() {
            let mut chips = div().flex().flex_wrap().gap_2();
            for (ii, (label, seed)) in items.iter().enumerate() {
                let active = self.selected_wave_seeds.contains(*seed);
                let s = (*seed).to_string();
                chips = chips.child(
                    div()
                        .id(SharedString::from(format!("wb_{gi}_{ii}")))
                        .px_4()
                        .py_2()
                        .rounded_full()
                        .cursor_pointer()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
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
                        .hover(|st| {
                            st.bg(if active {
                                theme::white()
                            } else {
                                theme::bg_chip_hover()
                            })
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.selected_wave_seeds.remove(&s) {
                                this.selected_wave_seeds.insert(s.clone());
                            }
                            cx.notify();
                        }))
                        .child(*label),
                );
            }
            col = col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::white())
                            .child(*title),
                    )
                    .child(chips),
            );
        }

        if let Some(ref ws) = self.wave_settings {
            for (bi, block) in ws.blocks.iter().enumerate() {
                if block.items.is_empty() {
                    continue;
                }
                let bname = match block.block_type.as_str() {
                    "contexts" => "Под занятие",
                    "moods" => "Оттенки настроения",
                    "genres" => "Жанры",
                    other => other,
                };
                let mut chips = div().flex().flex_wrap().gap_2();
                for (ii, item) in block.items.iter().enumerate() {
                    let seed = item.id.seed_str();
                    let active = self.selected_wave_seeds.contains(&seed);
                    chips = chips.child(
                        div()
                            .id(SharedString::from(format!("ws_{bi}_{ii}")))
                            .px_4()
                            .py_2()
                            .rounded_full()
                            .cursor_pointer()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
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
                            .hover(|st| {
                                st.bg(if active {
                                    theme::white()
                                } else {
                                    theme::bg_chip_hover()
                                })
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.selected_wave_seeds.remove(&seed) {
                                    this.selected_wave_seeds.insert(seed.clone());
                                }
                                cx.notify();
                            }))
                            .child(item.name.clone()),
                    );
                }
                col = col.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_base()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::white())
                                .child(bname.to_string()),
                        )
                        .child(chips),
                );
            }
        }

        col
    }

}
