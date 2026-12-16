use super::types::*;
use super::YmApp;
use crate::icons::{icon, Icon};
use crate::theme::{self};
use gpui::{
    div, linear_color_stop, linear_gradient, prelude::*, px, rgb, rgba, Context, FontWeight,
    SharedString,
};
use ym_api::RotorStationItem;

impl YmApp {
    /// Assemble the final multi-seed vector from base anchor + selected chips.
    fn collect_constructor_seeds(&self) -> Vec<String> {
        let mut seeds = Vec::new();
        if let Some((ref base_seed, _)) = self.wave_base_seed {
            seeds.push(base_seed.clone());
        } else {
            // Only prepend user:onyourwave if no standalone station/micro-genre/epoch/activity/etc.
            // seed is already chosen, OR if only setting* modifiers are chosen.
            let has_primary_seed = self.selected_wave_seeds.iter().any(|s| {
                !s.starts_with("setting")
                    && !s.starts_with("moodEnergy:")
                    && !s.starts_with("diversity:")
                    && !s.starts_with("language:")
            });
            if !has_primary_seed {
                seeds.push("user:onyourwave".to_string());
            }
        }
        let mut sorted: Vec<String> = self.selected_wave_seeds.iter().cloned().collect();
        sorted.sort();
        for s in sorted {
            if !seeds.contains(&s) {
                seeds.push(s);
            }
        }
        seeds
    }

    // ─────────────────────────── Wave Studio 999% View ───────────────────────────

    pub(super) fn render_wave(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let wave_playing = self.ui.wave_active && self.ui.is_playing;
        let has_mix = !self.selected_wave_seeds.is_empty() || self.wave_base_seed.is_some();
        let can_save_preset =
            has_mix || (self.ui.wave_active && !self.ui.wave_generative_active);
        let can_clone_live =
            self.ui.wave_active && !self.ui.wave_generative_active && self.ui.wave_session_id.is_some();
        let has_cur_non_gen = self
            .ui
            .current_track
            .as_ref()
            .map(|t| !t.id.starts_with("generative:"))
            .unwrap_or(false);

        let cur_wave_title = if !self.ui.wave_title.is_empty() {
            self.ui.wave_title.clone()
        } else if !self.active_wave_title.is_empty() {
            self.active_wave_title.clone()
        } else {
            "Моя волна".to_string()
        };

        let active_label = if self.ui.wave_generative_active {
            format!("Нейромузыка в эфире: {cur_wave_title} · бесконечный процедурный поток")
        } else if self.ui.wave_active {
            let sub = if !self.active_wave_subtitle.is_empty() {
                self.active_wave_subtitle.clone()
            } else {
                self.describe_wave_seeds(&self.ui.wave_seeds)
            };
            format!("Сейчас играет: {cur_wave_title} · {sub}")
        } else {
            "Мульти-сид микшер из 700 станций, 2D-матрица энергии, клонирование сессий, Инкогнито, Анти-AI и Нейромузыка"
                .to_string()
        };

        // ── 0. Hero Banner ──
        let mut telemetry_row = div().flex().flex_wrap().items_center().gap_1p5();
        if self.ui.wave_active {
            if self.ui.wave_generative_active {
                telemetry_row = telemetry_row.child(self.wave_badge_pill("NEURO LIVE", true));
            } else {
                telemetry_row = telemetry_row.child(self.wave_badge_pill(
                    &format!("🎯 {} сигналов", self.ui.wave_feedback_count),
                    true,
                ));
            }
            if self.ui.wave_ai_reduced {
                telemetry_row = telemetry_row.child(self.wave_badge_pill("🛡 Без AI-шлака", false));
            }
            if self.ui.wave_incognito {
                telemetry_row = telemetry_row.child(self.wave_badge_pill("🕶 Инкогнито", false));
            }
        }

        let mut col = div()
            .flex()
            .flex_col()
            .gap_5()
            .px_6()
            .pb_8()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_6()
                    .rounded(px(14.))
                    .bg(linear_gradient(
                        135.0,
                        linear_color_stop(rgb(0x4a3408), 0.0),
                        linear_color_stop(rgb(0x161618), 1.0),
                    ))
                    .border_1()
                    .border_color(rgba(0xffcc0024))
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
                                            .text_3xl()
                                            .font_weight(FontWeight::EXTRA_BOLD)
                                            .text_color(theme::white())
                                            .child("Волна Studio"),
                                    )
                                    .child(
                                        div()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_full()
                                            .bg(rgba(0xffcc0022))
                                            .text_size(px(10.5))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::accent_gold())
                                            .child("ROTOR v2"),
                                    ),
                            )
                            .child(telemetry_row),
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
                            .gap_2p5()
                            .pt_1()
                            .child(
                                div()
                                    .id("wave_big_go")
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px_5()
                                    .h(px(42.))
                                    .rounded_full()
                                    .bg(theme::accent_gold())
                                    .hover(|s| s.bg(theme::accent_gold_hover()))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.selected_wave_seeds.is_empty()
                                            || this.wave_base_seed.is_some()
                                        {
                                            let seeds = this.collect_constructor_seeds();
                                            let sub = this.describe_wave_seeds(&seeds);
                                            let title = if let Some((_, ref base_name)) =
                                                this.wave_base_seed
                                            {
                                                format!("{base_name} · {sub}")
                                            } else {
                                                format!("Волна: {sub}")
                                            };
                                            this.start_wave_full(seeds, title, Some(sub), None, cx);
                                        } else {
                                            this.start_default_wave(cx);
                                        }
                                    }))
                                    .child(icon(
                                        if wave_playing && !has_mix {
                                            Icon::Pause
                                        } else {
                                            Icon::Play
                                        },
                                        16.0,
                                        theme::text_dark(),
                                    ))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::text_dark())
                                            .child(if has_mix {
                                                let n = self.selected_wave_seeds.len()
                                                    + usize::from(self.wave_base_seed.is_some());
                                                format!("Запустить микс ({n})")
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
                                        .h(px(42.))
                                        .rounded_full()
                                        .bg(rgba(0xffcc0022))
                                        .border_1()
                                        .border_color(rgba(0xffcc0066))
                                        .hover(|s| s.bg(rgba(0xffcc0036)))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::accent_gold())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            if !this.selected_wave_seeds.is_empty()
                                                || this.wave_base_seed.is_some()
                                            {
                                                let seeds = this.collect_constructor_seeds();
                                                let sub = this.describe_wave_seeds(&seeds);
                                                this.open_input_modal(
                                                    InputModal::SaveWavePreset {
                                                        seeds,
                                                        subtitle: sub.clone(),
                                                        cover_url: None,
                                                        capture_live_session: false,
                                                    },
                                                    sub,
                                                    window,
                                                    cx,
                                                );
                                            } else {
                                                this.open_save_current_wave_modal(window, cx);
                                            }
                                        }))
                                        .child(icon(Icon::StarFilled, 14.0, theme::accent_gold()))
                                        .child(if has_mix {
                                            "Сохранить микс"
                                        } else {
                                            "Сохранить текущую волну"
                                        }),
                                )
                            })
                            .when(can_clone_live, |d| {
                                d.child(
                                    div()
                                        .id("wave_clone_live_btn")
                                        .px_3p5()
                                        .h(px(42.))
                                        .rounded_full()
                                        .bg(theme::bg_chip())
                                        .border_1()
                                        .border_color(rgba(0xffffff1a))
                                        .hover(|s| s.bg(theme::bg_chip_hover()))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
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
                                        .child("⟳ Клонировать разогретую"),
                                )
                            })
                            .when(has_cur_non_gen, |d| {
                                d.child(
                                    div()
                                        .id("wave_seamless_cur_btn")
                                        .px_3p5()
                                        .h(px(42.))
                                        .rounded_full()
                                        .bg(theme::bg_chip())
                                        .hover(|s| s.bg(theme::bg_chip_hover()))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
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
                                        .child("∞ Продолжить с текущего трека"),
                                )
                            })
                            .when(has_mix, |d| {
                                d.child(
                                    div()
                                        .id("wave_clear_btn")
                                        .px_3p5()
                                        .h(px(42.))
                                        .rounded_full()
                                        .bg(rgba(0xffffff10))
                                        .hover(|s| s.bg(rgba(0xffffff20)))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .text_xs()
                                        .text_color(theme::white())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.selected_wave_seeds.clear();
                                            this.wave_base_seed = None;
                                            cx.notify();
                                        }))
                                        .child("Сбросить микс"),
                                )
                            }),
                    ),
            );

        // ── 1. Cross-Device Last Wave Banner (`GET /rotor/wave/last`) ──
        if let Some(ref lw) = self.rotor_last_wave {
            let lw_seeds = lw.seeds.clone();
            let lw_name = if lw.name.is_empty() {
                self.describe_wave_seeds(&lw.seeds)
            } else {
                lw.name.clone()
            };
            let lw_desc = lw
                .description
                .clone()
                .filter(|d| !d.is_empty())
                .unwrap_or_else(|| self.describe_wave_seeds(&lw.seeds));
            let lw_name_click = lw_name.clone();
            let lw_desc_click = lw_desc.clone();

            col = col.child(
                div()
                    .px_4()
                    .py_3()
                    .rounded(px(10.))
                    .bg(rgba(0xffcc0010))
                    .border_1()
                    .border_color(rgba(0xffcc0030))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .child(icon(Icon::Wave, 16.0, theme::accent_gold()))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::white())
                                            .child(format!(
                                                "Последняя волна на других устройствах: {lw_name}"
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_secondary())
                                            .child(lw_desc),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .id("wave_last_resume")
                                    .px_3()
                                    .py_1p5()
                                    .rounded_full()
                                    .bg(theme::accent_gold())
                                    .hover(|s| s.bg(theme::accent_gold_hover()))
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::text_dark())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.start_wave_full(
                                            lw_seeds.clone(),
                                            lw_name_click.clone(),
                                            Some(lw_desc_click.clone()),
                                            None,
                                            cx,
                                        );
                                    }))
                                    .child("▶ Продолжить"),
                            )
                            .child(
                                div()
                                    .id("wave_last_reset")
                                    .px_2p5()
                                    .py_1p5()
                                    .rounded_full()
                                    .bg(theme::bg_chip())
                                    .hover(|s| s.bg(theme::bg_chip_hover()))
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let c = this.core.clone();
                                        this.rt.spawn(async move { c.reset_last_wave().await });
                                        cx.notify();
                                    }))
                                    .child("Сбросить"),
                            ),
                    ),
            );
        }

        // ── 2. Engine Controls Strip (Anti-AI-Slop, Incognito, Explicit, Child) ──
        {
            let ai_red = self.ui.settings.wave_ai_reduced;
            let incog = self.ui.settings.wave_incognito;
            let no_explicit = !self.ui.settings.wave_allow_explicit;
            let child = self.ui.settings.wave_child_safe;

            let toggle_pill = |id: &'static str,
                               label: &'static str,
                               active: bool,
                               hint: &'static str,
                               on_tap: Box<dyn Fn(&mut Self, &mut Context<Self>)>| {
                div()
                    .id(id)
                    .px_3()
                    .py_2()
                    .rounded(px(9.))
                    .bg(if active {
                        rgba(0xffcc0022).into()
                    } else {
                        theme::bg_card()
                    })
                    .border_1()
                    .border_color(if active {
                        theme::accent_gold()
                    } else {
                        rgba(0xffffff14).into()
                    })
                    .hover(|s| s.bg(theme::bg_card_hover()))
                    .cursor_pointer()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        on_tap(this, cx);
                    }))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(if active {
                                theme::accent_gold()
                            } else {
                                theme::white()
                            })
                            .child(label),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(theme::text_secondary())
                            .child(hint),
                    )
            };

            let engine_row = div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(toggle_pill(
                    "wt_ai_reduced",
                    "🛡 Без AI-шлака",
                    ai_red,
                    "X-Yandex-Music-AI-Content-Rate: reduced",
                    Box::new(move |this, cx| {
                        let next = !this.ui.settings.wave_ai_reduced;
                        let inc = this.ui.settings.wave_incognito;
                        let exp = this.ui.settings.wave_allow_explicit;
                        let ch = this.ui.settings.wave_child_safe;
                        this.ui.settings.wave_ai_reduced = next;
                        this.ui.wave_ai_reduced = next;
                        this.core.set_wave_options(next, inc, exp, ch);
                        this.show_toast(if next {
                            "Анти-AI-шлак включён"
                        } else {
                            "Анти-AI-шлак выключен"
                        });
                        cx.notify();
                    }),
                ))
                .child(toggle_pill(
                    "wt_incognito",
                    "🕶 Инкогнито",
                    incog,
                    "Не влияет на рекомендации и профиль вкусов",
                    Box::new(move |this, cx| {
                        let ai = this.ui.settings.wave_ai_reduced;
                        let next = !this.ui.settings.wave_incognito;
                        let exp = this.ui.settings.wave_allow_explicit;
                        let ch = this.ui.settings.wave_child_safe;
                        this.ui.settings.wave_incognito = next;
                        this.ui.wave_incognito = next;
                        this.core.set_wave_options(ai, next, exp, ch);
                        this.show_toast(if next {
                            "Волна в режиме Инкогнито"
                        } else {
                            "Обычный режим Волны"
                        });
                        cx.notify();
                    }),
                ))
                .child(toggle_pill(
                    "wt_no_explicit",
                    "🔞 Без мата",
                    no_explicit,
                    "allowExplicit: false",
                    Box::new(move |this, cx| {
                        let ai = this.ui.settings.wave_ai_reduced;
                        let inc = this.ui.settings.wave_incognito;
                        let next_allow = !this.ui.settings.wave_allow_explicit;
                        let ch = this.ui.settings.wave_child_safe;
                        this.ui.settings.wave_allow_explicit = next_allow;
                        this.core.set_wave_options(ai, inc, next_allow, ch);
                        cx.notify();
                    }),
                ))
                .child(toggle_pill(
                    "wt_child",
                    "👶 Детский режим",
                    child,
                    "child: true (безопасный каталог)",
                    Box::new(move |this, cx| {
                        let ai = this.ui.settings.wave_ai_reduced;
                        let inc = this.ui.settings.wave_incognito;
                        let exp = this.ui.settings.wave_allow_explicit;
                        let next = !this.ui.settings.wave_child_safe;
                        this.ui.settings.wave_child_safe = next;
                        this.core.set_wave_options(ai, inc, exp, next);
                        cx.notify();
                    }),
                ));

            col = col.child(engine_row);
        }

        // ── 3. Multi-Seed Mashup Constructor Bar ──
        {
            let mut tray = div()
                .p_3p5()
                .rounded(px(11.))
                .bg(theme::bg_card())
                .border_1()
                .border_color(if has_mix {
                    rgba(0xffcc0050)
                } else {
                    rgba(0xffffff12)
                })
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
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::white())
                                .child("Конструктор мульти-сид микса"),
                        )
                        .when_some(
                            self.ui
                                .current_track
                                .as_ref()
                                .filter(|t| !t.id.starts_with("generative:")),
                            |d, cur| {
                                let seed_str = format!("track:{}", cur.id);
                                let label = cur.title.clone();
                                let anchored = self
                                    .wave_base_seed
                                    .as_ref()
                                    .map(|(s, _)| s == &seed_str)
                                    .unwrap_or(false);
                                d.child(
                                    div()
                                        .id("wave_anchor_cur_track")
                                        .px_2p5()
                                        .py_1()
                                        .rounded_full()
                                        .bg(if anchored {
                                            rgba(0xffcc0026).into()
                                        } else {
                                            theme::bg_chip()
                                        })
                                        .border_1()
                                        .border_color(if anchored {
                                            theme::accent_gold()
                                        } else {
                                            rgba(0xffffff14).into()
                                        })
                                        .hover(|s| s.bg(theme::bg_chip_hover()))
                                        .cursor_pointer()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if anchored {
                                            theme::accent_gold()
                                        } else {
                                            theme::text_secondary()
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if this
                                                .wave_base_seed
                                                .as_ref()
                                                .map(|(s, _)| s == &seed_str)
                                                .unwrap_or(false)
                                            {
                                                this.wave_base_seed = None;
                                            } else {
                                                this.wave_base_seed = Some((
                                                    seed_str.clone(),
                                                    format!("Трек: {label}"),
                                                ));
                                            }
                                            cx.notify();
                                        }))
                                        .child(if anchored {
                                            format!("✓ База: {}", cur.title)
                                        } else {
                                            format!("+ База из трека «{}»", cur.title)
                                        }),
                                )
                            },
                        ),
                );

            let mut pills = div().flex().flex_wrap().items_center().gap_1p5();
            if let Some((_, ref base_label)) = self.wave_base_seed {
                pills = pills.child(
                    div()
                        .id("wm_base_chip")
                        .px_2p5()
                        .py_1()
                        .rounded_full()
                        .bg(theme::accent_gold())
                        .cursor_pointer()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::text_dark())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.wave_base_seed = None;
                            cx.notify();
                        }))
                        .child(format!("{base_label}  ×")),
                );
            }
            let mut sel_sorted: Vec<String> = self.selected_wave_seeds.iter().cloned().collect();
            sel_sorted.sort();
            if sel_sorted.is_empty() && self.wave_base_seed.is_none() {
                pills = pills.child(
                    div()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child("Комбинируй любые фильтры ниже + жми «+» на любой из 700 станций (например: Шугейз + 1990-е + Незнакомое + Бодрое)"),
                );
            } else {
                for (si, seed) in sel_sorted.into_iter().enumerate() {
                    let pretty = self.describe_wave_seeds(std::slice::from_ref(&seed));
                    let s_rm = seed.clone();
                    pills = pills.child(
                        div()
                            .id(SharedString::from(format!("wm_sel_{si}")))
                            .px_2p5()
                            .py_1()
                            .rounded_full()
                            .bg(rgba(0xffcc0022))
                            .border_1()
                            .border_color(rgba(0xffcc0055))
                            .hover(|s| s.bg(rgba(0xffcc0038)))
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::accent_gold())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected_wave_seeds.remove(&s_rm);
                                cx.notify();
                            }))
                            .child(format!("{pretty}  ×")),
                    );
                }
            }
            tray = tray.child(pills);
            col = col.child(tray);
        }

        // ── 4. User's Saved Wave Presets (supports warmed-up session cloning!) ──
        if !self.ui.settings.wave_presets.is_empty() {
            let mut grid = div().flex().flex_wrap().gap_3();
            for (pi, pr) in self.ui.settings.wave_presets.iter().enumerate() {
                let pr_launch = pr.clone();
                let pid_ren = pr.id.clone();
                let name_ren = pr.name.clone();
                let pid_del = pr.id.clone();
                let name_del = pr.name.clone();
                let active_now = self.ui.wave_active
                    && (self.ui.wave_session_id.is_some()
                        && self.ui.wave_session_id == pr.session_id
                        || self.active_wave_seeds == pr.seeds);
                let warm_count = pr.saved_feedbacks.len();
                let has_warm = pr.session_id.is_some() || warm_count > 0;
                let sub_text = if has_warm {
                    format!(
                        "{} · 🔥 {} сигн.{}",
                        pr.subtitle,
                        warm_count.max(1),
                        if pr.incognito { " · 🕶" } else { "" }
                    )
                } else {
                    pr.subtitle.clone()
                };

                grid = grid.child(
                    div()
                        .id(SharedString::from(format!("wp_card_{pi}")))
                        .w(self.spx(262.))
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
                            this.close_all_popovers();
                            this.active_wave_seeds = pr_launch.seeds.clone();
                            this.active_wave_title = pr_launch.name.clone();
                            this.active_wave_subtitle = pr_launch.subtitle.clone();
                            this.active_wave_cover = pr_launch.cover_url.clone();
                            this.show_toast(format!("Запускаю «{}»...", pr_launch.name));
                            let c = this.core.clone();
                            let p = pr_launch.clone();
                            this.rt.spawn(async move { c.start_wave_preset(p).await });
                            cx.notify();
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
                                        .child(sub_text),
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
                                        .child(icon(
                                            Icon::Trash,
                                            self.s(13.0),
                                            theme::text_muted(),
                                        )),
                                ),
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
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::white())
                            .child("Мои пресеты волны"),
                    )
                    .child(grid),
            );
        }

        // ── 5. 2D XY-Matrix: Mood (1..4) × Energy (1..4) (`POST /rotor/station/user:onyourwave/settings`) ──
        {
            let cur_m = self.ui.settings.wave_mood_level.clamp(1, 4);
            let cur_e = self.ui.settings.wave_energy_level.clamp(1, 4);
            let mood_cols = ["Грустнее", "Меланхолия", "Позитив", "Веселее"];
            let energy_rows = [(4u8, "Бодрее"), (3, "Драйв"), (2, "Умеренно"), (1, "Спокойнее")];

            let mut matrix = div()
                .p_4()
                .rounded(px(12.))
                .bg(theme::bg_card())
                .border_1()
                .border_color(rgba(0xffffff12))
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
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::white())
                                .child("2D-матрица Настроение × Энергия (Моя волна)"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::accent_gold())
                                .child(format!("Настроение {cur_m}/4 · Энергия {cur_e}/4")),
                        ),
                );

            for (e_val, e_label) in energy_rows {
                let mut row = div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .w(px(76.))
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child(e_label),
                    );
                for (mi, m_label) in mood_cols.iter().enumerate() {
                    let m_val = (mi + 1) as u8;
                    let selected = cur_m == m_val && cur_e == e_val;
                    row = row.child(
                        div()
                            .id(SharedString::from(format!("wxy_{e_val}_{m_val}")))
                            .flex_1()
                            .py_1p5()
                            .px_2()
                            .rounded(px(7.))
                            .bg(if selected {
                                theme::accent_gold()
                            } else {
                                theme::bg_chip()
                            })
                            .hover(|s| {
                                s.bg(if selected {
                                    theme::accent_gold_hover()
                                } else {
                                    theme::bg_chip_hover()
                                })
                            })
                            .cursor_pointer()
                            .text_center()
                            .text_xs()
                            .font_weight(if selected {
                                FontWeight::BOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if selected {
                                theme::text_dark()
                            } else {
                                theme::text_secondary()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.ui.settings.wave_mood_level = m_val;
                                this.ui.settings.wave_energy_level = e_val;
                                let c = this.core.clone();
                                this.rt.spawn(async move {
                                    c.set_wave_mood_energy_grid(m_val, e_val).await;
                                });
                                cx.notify();
                            }))
                            .child(if e_val == 4 { *m_label } else { "●" }),
                    );
                }
                matrix = matrix.child(row);
            }
            col = col.child(matrix);
        }

        // ── 6. Restrictions2 Modifiers (official `setting*:` seeds that combine with ANY station/track!) ──
        let builtin: &[(&str, &[(&str, &str)])] = &[
            (
                "Настроение",
                &[
                    ("Бодрое", "settingMoodEnergy:active"),
                    ("Весёлое", "settingMoodEnergy:fun"),
                    ("Спокойное", "settingMoodEnergy:calm"),
                    ("Грустное", "settingMoodEnergy:sad"),
                ],
            ),
            (
                "Характер",
                &[
                    ("Любимое", "settingDiversity:favorite"),
                    ("Незнакомое", "settingDiversity:discover"),
                    ("Популярное", "settingDiversity:popular"),
                ],
            ),
            (
                "Язык",
                &[
                    ("Русский", "settingLanguage:russian"),
                    ("Иностранный", "settingLanguage:not-russian"),
                    ("Без слов", "settingLanguage:without-words"),
                ],
            ),
        ];

        for (gi, (title, items)) in builtin.iter().enumerate() {
            let mut chips = div().flex().flex_wrap().gap_2();
            for (ii, (label, seed)) in items.iter().enumerate() {
                let active = self.selected_wave_seeds.contains(*seed);
                let s = (*seed).to_string();
                let prefix = s.split(':').next().unwrap_or("").to_string();
                chips = chips.child(
                    div()
                        .id(SharedString::from(format!("wb_{gi}_{ii}")))
                        .px_3p5()
                        .py_1p5()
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
                                // Only one modifier per restriction group (e.g. settingDiversity:*)
                                this.selected_wave_seeds
                                    .retain(|x| !x.starts_with(&format!("{prefix}:")));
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
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::white())
                            .child(*title),
                    )
                    .child(chips),
            );
        }

        // ── 7. 700 Official Stations + Generative Neuromusic Explorer ──
        col = col.child(self.render_wave_catalog_explorer(cx));

        // ── 8. Recent Waves (auto-remembered) ──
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
                                            capture_live_session: false,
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

        col
    }

    fn wave_badge_pill(&self, text: &str, gold: bool) -> gpui::Div {
        div()
            .px_2p5()
            .py_0p5()
            .rounded_full()
            .bg(if gold {
                rgba(0xffcc0024)
            } else {
                rgba(0xffffff14)
            })
            .text_size(px(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if gold {
                theme::accent_gold()
            } else {
                theme::text_secondary()
            })
            .child(text.to_string())
    }

    fn render_wave_catalog_explorer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let total = self.rotor_stations.len();
        let search_focused = self.active_field == ActiveField::WaveStationSearch;
        let query = self.wave_station_search.trim().to_lowercase();

        let tabs: &[(&str, WaveCatalogTab)] = &[
            ("Для тебя", WaveCatalogTab::Dashboard),
            ("Нейромузыка", WaveCatalogTab::Generative),
            ("Микрожанры", WaveCatalogTab::MicroGenres),
            ("Жанры", WaveCatalogTab::Genres),
            ("Настроение", WaveCatalogTab::Moods),
            ("Занятия", WaveCatalogTab::Activities),
            ("Эпохи", WaveCatalogTab::Epochs),
            ("Языки", WaveCatalogTab::Languages),
            ("Личное", WaveCatalogTab::Personal),
            ("Миксы & Темп", WaveCatalogTab::Mixes),
        ];

        let mut tab_row = div().flex().flex_wrap().gap_1p5();
        for (ti, (label, tab)) in tabs.iter().enumerate() {
            let active = query.is_empty() && self.wave_catalog_tab == *tab;
            let t = *tab;
            tab_row = tab_row.child(
                div()
                    .id(SharedString::from(format!("wcat_tab_{ti}")))
                    .px_3()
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
                    .hover(|s| {
                        s.bg(if active {
                            theme::white()
                        } else {
                            theme::bg_chip_hover()
                        })
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.wave_catalog_tab = t;
                        this.wave_station_search.clear();
                        if this.active_field == ActiveField::WaveStationSearch {
                            this.active_field = ActiveField::None;
                        }
                        cx.notify();
                    }))
                    .child(*label),
            );
        }

        let search_bar = div()
            .id("wave_station_search_box")
            .w(px(320.))
            .max_w_full()
            .px_3()
            .py_1p5()
            .rounded_full()
            .bg(theme::bg_chip())
            .border_1()
            .border_color(if search_focused {
                theme::accent_gold()
            } else {
                rgba(0xffffff18).into()
            })
            .cursor_text()
            .flex()
            .items_center()
            .gap_2()
            .on_click(cx.listener(|this, _, window, cx| {
                this.active_field = ActiveField::WaveStationSearch;
                this.focus_handle.focus(window, cx);
                cx.notify();
            }))
            .child(icon(Icon::Search, 14.0, theme::text_muted()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(if self.wave_station_search.is_empty() {
                        theme::text_muted()
                    } else {
                        theme::white()
                    })
                    .child(if self.wave_station_search.is_empty() {
                        if search_focused {
                            "Вводи микрожанр, эпоху, настроение...|".to_string()
                        } else {
                            format!(
                                "Поиск среди {} станций (шугейз, 90-е, постпанк...)",
                                total.max(700)
                            )
                        }
                    } else if search_focused {
                        format!("{}|", self.wave_station_search)
                    } else {
                        self.wave_station_search.clone()
                    }),
            )
            .when(!self.wave_station_search.is_empty(), |d| {
                d.child(
                    div()
                        .id("wave_station_search_clear")
                        .p_0p5()
                        .rounded_full()
                        .hover(|s| s.bg(rgba(0xffffff22)))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.wave_station_search.clear();
                            cx.notify();
                        }))
                        .child(icon(Icon::Close, 12.0, theme::text_secondary())),
                )
            });

        let body: gpui::Div = if query.is_empty() && self.wave_catalog_tab == WaveCatalogTab::Generative
        {
            // ── Generative Neuromusic Streams (`GET /rotor/station/generative:*/stream`) ──
            let gen_cards: &[(&str, &str, &str, u32)] = &[
                (
                    "generative:focus",
                    "Вдохновение",
                    "Бесконечный процедурный поток для фокуса, кода и глубокой работы",
                    0x5c3e1a,
                ),
                (
                    "generative:relax",
                    "Спокойствие",
                    "Мягкая генеративная эмбиент-ткань без слов и резких перепадов",
                    0x1b3a59,
                ),
                (
                    "generative:energy",
                    "Бодрость",
                    "Ритмичная процедурная электроника для тонуса и движения",
                    0x4a2263,
                ),
                (
                    "generative:lucky",
                    "Мне повезёт!",
                    "Непредсказуемый генеративный поток, подстраивающийся на лету",
                    0x61162c,
                ),
            ];
            let mut grid = div().flex().flex_wrap().gap_3();
            for (gi, (sid, title, desc, bg_hex)) in gen_cards.iter().enumerate() {
                let sid_s = (*sid).to_string();
                let active = self.ui.wave_generative_active
                    && self.ui.wave_seeds.first().map(|s| s.as_str()) == Some(*sid);
                grid = grid.child(
                    div()
                        .id(SharedString::from(format!("wgen_{gi}")))
                        .w(self.spx(270.))
                        .p_4()
                        .rounded(px(12.))
                        .bg(linear_gradient(
                            135.0,
                            linear_color_stop(rgb(*bg_hex), 0.0),
                            linear_color_stop(rgb(0x18181b), 1.0),
                        ))
                        .border_1()
                        .border_color(if active {
                            theme::accent_gold()
                        } else {
                            rgba(0xffffff1a).into()
                        })
                        .hover(|s| s.border_color(theme::accent_gold()))
                        .cursor_pointer()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let c = this.core.clone();
                            let s = sid_s.clone();
                            this.show_toast(format!("Подключаю поток «{title}»..."));
                            this.rt
                                .spawn(async move { c.start_generative_stream(s).await });
                            cx.notify();
                        }))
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
                                        .child(*title),
                                )
                                .child(
                                    div()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_full()
                                        .bg(rgba(0xffffff1a))
                                        .text_size(px(10.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(if active {
                                            theme::accent_gold()
                                        } else {
                                            theme::white()
                                        })
                                        .child(if active { "В ЭФИРЕ" } else { "LIVE HLS" }),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::text_secondary())
                                .child(*desc),
                        ),
                );
            }
            grid
        } else {
            let filtered: Vec<&RotorStationItem> = if !query.is_empty() {
                self.rotor_stations
                    .iter()
                    .filter(|it| {
                        it.station.name.to_lowercase().contains(&query)
                            || it.station.id.tag.to_lowercase().contains(&query)
                            || it.station.id.item_type.to_lowercase().contains(&query)
                    })
                    .take(80)
                    .collect()
            } else {
                match self.wave_catalog_tab {
                    WaveCatalogTab::Dashboard => {
                        if !self.rotor_dashboard.is_empty() {
                            self.rotor_dashboard.iter().collect()
                        } else {
                            self.rotor_stations
                                .iter()
                                .filter(|s| s.station.id.item_type == "personal")
                                .collect()
                        }
                    }
                    WaveCatalogTab::MicroGenres => self
                        .rotor_stations
                        .iter()
                        .filter(|s| s.station.id.item_type == "micro-genre")
                        .take(84)
                        .collect(),
                    WaveCatalogTab::Genres => self
                        .rotor_stations
                        .iter()
                        .filter(|s| s.station.id.item_type == "genre")
                        .take(84)
                        .collect(),
                    WaveCatalogTab::Moods => self
                        .rotor_stations
                        .iter()
                        .filter(|s| s.station.id.item_type == "mood")
                        .collect(),
                    WaveCatalogTab::Activities => self
                        .rotor_stations
                        .iter()
                        .filter(|s| s.station.id.item_type == "activity")
                        .collect(),
                    WaveCatalogTab::Epochs => self
                        .rotor_stations
                        .iter()
                        .filter(|s| s.station.id.item_type == "epoch")
                        .collect(),
                    WaveCatalogTab::Languages => self
                        .rotor_stations
                        .iter()
                        .filter(|s| s.station.id.item_type == "local-language")
                        .collect(),
                    WaveCatalogTab::Personal => self
                        .rotor_stations
                        .iter()
                        .filter(|s| s.station.id.item_type == "personal")
                        .collect(),
                    WaveCatalogTab::Mixes => self
                        .rotor_stations
                        .iter()
                        .filter(|s| {
                            s.station.id.item_type.starts_with("mix-by-")
                                || s.station.id.item_type == "tempo"
                                || s.station.id.item_type == "editorial"
                                || s.station.id.item_type == "author"
                        })
                        .take(84)
                        .collect(),
                    WaveCatalogTab::Generative => Vec::new(),
                }
            };

            if filtered.is_empty() {
                div().py_4().text_xs().text_color(theme::text_muted()).child(
                    if !self.rotor_catalog_loaded {
                        "Загружаю 700 станций Rotor v2..."
                    } else {
                        "Ничего не найдено — попробуй другой запрос"
                    },
                )
            } else {
                let mut chips = div().flex().flex_wrap().gap_2();
                for (si, st) in filtered.into_iter().enumerate() {
                    let seed = st.seed();
                    let name = st.station.name.clone();
                    let in_mix = self.selected_wave_seeds.contains(&seed);
                    let dot_hex = st
                        .station
                        .icon
                        .as_ref()
                        .and_then(|ic| ic.background_color.as_deref())
                        .and_then(|h| u32::from_str_radix(h.trim_start_matches('#'), 16).ok())
                        .unwrap_or(0xd99b26);
                    let seed_play = seed.clone();
                    let name_play = name.clone();
                    let seed_add = seed.clone();

                    chips = chips.child(
                        div()
                            .id(SharedString::from(format!("wst_{si}")))
                            .pl_3()
                            .pr_1p5()
                            .py_1p5()
                            .rounded_full()
                            .bg(if in_mix {
                                rgba(0xffcc0022).into()
                            } else {
                                theme::bg_card()
                            })
                            .border_1()
                            .border_color(if in_mix {
                                theme::accent_gold()
                            } else {
                                rgba(0xffffff14).into()
                            })
                            .hover(|s| s.bg(theme::bg_card_hover()))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_2()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.start_wave_full(
                                    vec![seed_play.clone()],
                                    name_play.clone(),
                                    Some(name_play.clone()),
                                    None,
                                    cx,
                                );
                            }))
                            .child(
                                div()
                                    .size(px(8.))
                                    .rounded_full()
                                    .flex_shrink_0()
                                    .bg(rgb(dot_hex)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if in_mix {
                                        theme::accent_gold()
                                    } else {
                                        theme::white()
                                    })
                                    .child(name),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("wst_add_{si}")))
                                    .size(px(20.))
                                    .rounded_full()
                                    .bg(if in_mix {
                                        theme::accent_gold()
                                    } else {
                                        rgba(0xffffff14).into()
                                    })
                                    .hover(|s| s.bg(theme::accent_gold()))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(if in_mix {
                                        theme::text_dark()
                                    } else {
                                        theme::white()
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        if !this.selected_wave_seeds.remove(&seed_add) {
                                            this.selected_wave_seeds.insert(seed_add.clone());
                                        }
                                        cx.notify();
                                    }))
                                    .child(if in_mix { "✓" } else { "+" }),
                            ),
                    );
                }
                chips
            }
        };

        div()
            .flex()
            .flex_col()
            .gap_3()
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
                            .gap_2()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::white())
                                    .child("Каталог станций и Нейромузыка"),
                            )
                            .when(total > 0, |d| {
                                d.child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::text_muted())
                                        .child(format!("{total} станций · клик = запуск, «+» = в микс")),
                                )
                            }),
                    )
                    .child(search_bar),
            )
            .child(tab_row)
            .child(body)
    }
}
