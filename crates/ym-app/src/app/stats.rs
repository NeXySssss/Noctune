use super::types::{Page, SearchTab};
use super::YmApp;
use crate::icons::{icon, Icon};
use crate::theme;
use gpui::{
    div, prelude::*, px, relative, rgba, Context, FontWeight, Hsla, SharedString,
};
use ym_core::{ListeningStatsReport, TopArtistStat, TopTrackStat};

fn format_listening_duration(hours: f64) -> String {
    if !hours.is_finite() || hours <= 0.0 {
        return "0 мин".to_string();
    }
    if hours < 1.0 {
        let mins = hours * 60.0;
        if mins < 1.0 {
            "< 1 мин".to_string()
        } else {
            format!("{:.0} мин", mins)
        }
    } else {
        format!("{:.1} ч", hours)
    }
}

fn format_minutes(total_secs: f64) -> String {
    if !total_secs.is_finite() || total_secs <= 0.0 {
        return "0 мин".to_string();
    }
    if total_secs < 60.0 {
        "< 1 мин".to_string()
    } else {
        format!("{:.0} мин", total_secs / 60.0)
    }
}

fn period_subtitle(days: Option<i64>) -> &'static str {
    match days {
        Some(7) => "За последние 7 дней",
        Some(30) => "За последние 30 дней",
        Some(_) => "За выбранный период",
        None => "За всё время",
    }
}

impl YmApp {
    pub(super) fn render_stats_page(&self, cx: &mut Context<Self>) -> gpui::Div {
        let header = self.render_stats_header(cx);

        let body: gpui::Div = match (&self.stats_report, self.stats_loading) {
            (None, true) => self.render_stats_loading(),
            (None, false) => self.render_stats_empty(false, cx),
            (Some(rep), _) if rep.total_plays == 0 && rep.total_skips == 0 => {
                self.render_stats_empty(true, cx)
            }
            (Some(rep), _) => self.render_stats_body(rep, cx),
        };

        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_5()
            .px_6()
            .pb_8()
            .child(header)
            .child(body)
    }

    fn render_stats_header(&self, cx: &mut Context<Self>) -> gpui::Div {
        let ranges: [(&'static str, &'static str, Option<i64>); 3] = [
            ("stats_rng_7", "7 дней", Some(7)),
            ("stats_rng_30", "30 дней", Some(30)),
            ("stats_rng_all", "Всё время", None),
        ];

        let mut segmented = div()
            .p_1()
            .rounded_full()
            .bg(rgba(0xffffff06))
            .border_1()
            .border_color(theme::hairline())
            .flex()
            .items_center()
            .gap_1();

        for (id, label, days) in ranges {
            let active = self.stats_days == days;
            segmented = segmented.child(
                div()
                    .id(id)
                    .px_3()
                    .py_1p5()
                    .rounded_full()
                    .cursor_pointer()
                    .text_xs()
                    .whitespace_nowrap()
                    .font_weight(if active {
                        FontWeight::BOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .bg(if active {
                        theme::white()
                    } else {
                        rgba(0x00000000).into()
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
                            s.bg(theme::bg_chip()).text_color(theme::white())
                        }
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.stats_days = days;
                        this.stats_loading = true;
                        this.core.load_listening_stats(days);
                        cx.notify();
                    }))
                    .child(label),
            );
        }

        let refresh_btn = div()
            .id("stats_refresh_btn")
            .px_3()
            .py_1p5()
            .rounded_full()
            .bg(theme::bg_chip())
            .border_1()
            .border_color(theme::hairline())
            .hover(|s| s.bg(theme::bg_chip_hover()))
            .cursor_pointer()
            .flex()
            .items_center()
            .gap_1p5()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::white())
            .whitespace_nowrap()
            .on_click(cx.listener(|this, _, _, cx| {
                let days = this.stats_days;
                this.stats_loading = true;
                this.core.load_listening_stats(days);
                cx.notify();
            }))
            .child(icon(Icon::Repeat, 13.0, theme::text_secondary()))
            .child(if self.stats_loading {
                "Обновление…"
            } else {
                "Обновить"
            });

        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(theme::white())
                            .child("Статистика прослушиваний"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child("Локальная история прослушиваний Noctune (SQLite)"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(segmented)
                    .child(refresh_btn),
            )
    }

    fn render_stats_loading(&self) -> gpui::Div {
        div()
            .w_full()
            .p_8()
            .rounded(px(12.))
            .bg(theme::bg_card())
            .border_1()
            .border_color(theme::hairline())
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .child(
                div()
                    .size(self.spx(44.))
                    .rounded_full()
                    .bg(rgba(0xffffff08))
                    .border_1()
                    .border_color(theme::hairline())
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(Icon::History, 20.0, theme::accent_gold())),
            )
            .child(
                div()
                    .text_base()
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::white())
                    .child("Загружаем статистику…"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme::text_secondary())
                    .child("Читаем локальную историю прослушиваний из SQLite"),
            )
    }

    fn render_stats_empty(&self, has_report: bool, cx: &mut Context<Self>) -> gpui::Div {
        let stats_enabled = self.ui.settings.modules.listening_stats;
        let btn_label = if has_report {
            "Обновить"
        } else {
            "Загрузить"
        };

        div()
            .w_full()
            .p_8()
            .rounded(px(12.))
            .bg(theme::bg_card())
            .border_1()
            .border_color(theme::hairline())
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .child(
                div()
                    .size(self.spx(48.))
                    .rounded_full()
                    .bg(rgba(0xffffff08))
                    .border_1()
                    .border_color(theme::hairline())
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(Icon::Eq, 20.0, theme::text_secondary())),
            )
            .child(
                div()
                    .text_base()
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::white())
                    .child("Нет данных за выбранный период"),
            )
            .child(
                div()
                    .max_w(self.spx(460.))
                    .text_xs()
                    .text_color(theme::text_secondary())
                    .text_center()
                    .child("Noctune автоматически записывает каждый трек, проигранный 5 секунд и дольше, пока включён модуль «Статистика»."),
            )
            .when(!stats_enabled, |d| {
                d.child(
                    div()
                        .px_3()
                        .py_1p5()
                        .rounded(px(8.))
                        .bg(rgba(0xffffff06))
                        .border_1()
                        .border_color(theme::hairline())
                        .text_xs()
                        .text_color(theme::accent_gold())
                        .child("Модуль «Статистика» сейчас отключён — включи его в разделе «Модули»."),
                )
            })
            .child(
                div()
                    .id("stats_empty_reload_btn")
                    .mt_1()
                    .px_4()
                    .py_2()
                    .rounded_full()
                    .bg(theme::accent_gold())
                    .hover(|s| s.bg(theme::accent_gold_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::text_dark())
                    .whitespace_nowrap()
                    .on_click(cx.listener(|this, _, _, cx| {
                        let days = this.stats_days;
                        this.stats_loading = true;
                        this.core.load_listening_stats(days);
                        cx.notify();
                    }))
                    .child(icon(Icon::Repeat, 13.0, theme::text_dark()))
                    .child(btn_label),
            )
    }

    fn render_stats_body(
        &self,
        rep: &ListeningStatsReport,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut out = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_4()
            .child(self.render_stats_kpi_strip(rep))
            .child(self.render_stats_hourly_chart(rep))
            .child(self.render_stats_rankings_grid(rep, cx));

        if !rep.most_skipped.is_empty() {
            out = out.child(self.render_stats_most_skipped(&rep.most_skipped, cx));
        }
        out
    }

    fn render_stats_kpi_strip(&self, rep: &ListeningStatsReport) -> gpui::Div {
        let hours_value = format_listening_duration(rep.total_hours);
        let plays_value = rep.total_plays.to_string();
        let skips_sub = format!("{} пропусков", rep.total_skips);
        let completion_value = format!("{}%", rep.completion_pct);
        let completion_frac = (rep.completion_pct as f32 / 100.0).clamp(0.0, 1.0);
        let bpm_value = rep
            .avg_bpm
            .map(|b| format!("{:.0}", b))
            .unwrap_or_else(|| "—".to_string());
        let bpm_sub = if rep.avg_bpm.is_some() {
            "Средний темп треков"
        } else {
            "Нет данных анализа BPM"
        };

        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .gap_3()
            .child(self.render_kpi_card(
                "Часы прослушивания",
                hours_value,
                period_subtitle(self.stats_days).to_string(),
                Icon::History,
                theme::accent_gold(),
                None,
            ))
            .child(self.render_kpi_card(
                "Прослушиваний",
                plays_value,
                skips_sub,
                Icon::Play,
                theme::text_secondary(),
                None,
            ))
            .child(self.render_kpi_card(
                "Дослушиваемость",
                completion_value,
                "Средняя доля трека".to_string(),
                Icon::Check,
                theme::text_secondary(),
                Some(completion_frac),
            ))
            .child(self.render_kpi_card(
                "Средний BPM",
                bpm_value,
                bpm_sub.to_string(),
                Icon::Wave,
                theme::text_secondary(),
                None,
            ))
    }

    fn render_kpi_card(
        &self,
        label: &'static str,
        value: String,
        subtitle: String,
        ic: Icon,
        icon_color: Hsla,
        progress: Option<f32>,
    ) -> gpui::Div {
        div()
            .flex_1()
            .min_w(self.spx(155.))
            .p_4()
            .rounded(px(12.))
            .bg(theme::bg_card())
            .border_1()
            .border_color(theme::hairline())
            .flex()
            .flex_col()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_secondary())
                            .whitespace_nowrap()
                            .child(label),
                    )
                    .child(icon(ic, 14.0, icon_color)),
            )
            .child(
                div()
                    .text_2xl()
                    .font_weight(FontWeight::EXTRA_BOLD)
                    .text_color(theme::white())
                    .whitespace_nowrap()
                    .child(value),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .when_some(progress, |d, frac| {
                        d.child(
                            div()
                                .w_full()
                                .h(px(3.0))
                                .rounded_full()
                                .bg(rgba(0xffffff12))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(frac))
                                        .rounded_full()
                                        .bg(theme::accent_gold()),
                                ),
                        )
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .whitespace_nowrap()
                            .child(subtitle),
                    ),
            )
    }

    fn render_stats_hourly_chart(&self, rep: &ListeningStatsReport) -> gpui::Div {
        let max_bucket = rep.hourly_plays.iter().copied().max().unwrap_or(0);
        let peak_hour = rep
            .hourly_plays
            .iter()
            .enumerate()
            .max_by_key(|&(_, count)| count)
            .map(|(h, _)| h)
            .unwrap_or(0);

        let chart_h = self.s(112.0);
        let bar_max_h = (chart_h - self.s(18.0)).max(32.0);
        let max_f = max_bucket.max(1) as f32;

        let mut bars_row = div()
            .w_full()
            .flex()
            .items_end()
            .gap(px(4.0));

        for hour in 0..24usize {
            let count = rep.hourly_plays[hour];
            let ratio = count as f32 / max_f;
            let is_peak = max_bucket > 0 && count > 0 && ratio >= 0.72;
            let is_top_peak = max_bucket > 0 && hour == peak_hour;
            let bar_h = if count == 0 {
                3.0
            } else {
                (ratio * bar_max_h).max(6.0)
            };

            let bar_color: Hsla = if is_peak {
                theme::accent_gold()
            } else if count > 0 {
                rgba(0xffffff2c).into()
            } else {
                rgba(0xffffff0c).into()
            };

            let show_axis_label = matches!(hour, 0 | 4 | 8 | 12 | 16 | 20 | 23);

            bars_row = bars_row.child(
                div()
                    .flex_1()
                    .min_w(px(6.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .w_full()
                            .h(px(chart_h))
                            .flex()
                            .flex_col()
                            .justify_end()
                            .items_center()
                            .gap_1()
                            .when(is_top_peak, |d| {
                                d.child(
                                    div()
                                        .text_size(self.spx(9.5))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::accent_gold())
                                        .whitespace_nowrap()
                                        .child(count.to_string()),
                                )
                            })
                            .child(
                                div()
                                    .w_full()
                                    .max_w(self.spx(22.0))
                                    .h(px(bar_h))
                                    .rounded(px(3.0))
                                    .bg(bar_color),
                            ),
                    )
                    .child(
                        div()
                            .h(self.spx(14.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(show_axis_label, |d| {
                                d.child(
                                    div()
                                        .text_size(self.spx(10.0))
                                        .font_weight(if is_peak {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(if is_peak {
                                            theme::accent_gold()
                                        } else {
                                            theme::text_muted()
                                        })
                                        .whitespace_nowrap()
                                        .child(format!("{hour:02}")),
                                )
                            }),
                    ),
            );
        }

        div()
            .w_full()
            .min_w_0()
            .p_5()
            .rounded(px(12.))
            .bg(theme::bg_card())
            .border_1()
            .border_color(theme::hairline())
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
                            .child(icon(Icon::Wave, 15.0, theme::accent_gold()))
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::white())
                                    .child("Активность по часам суток"),
                            ),
                    )
                    .when(max_bucket > 0, |d| {
                        d.child(
                            div()
                                .px_2p5()
                                .py_1()
                                .rounded_full()
                                .bg(rgba(0xffffff06))
                                .border_1()
                                .border_color(theme::hairline())
                                .text_xs()
                                .text_color(theme::text_secondary())
                                .whitespace_nowrap()
                                .child(format!("Пик: {peak_hour:02}:00 • {max_bucket}×")),
                        )
                    }),
            )
            .child(
                div()
                    .w_full()
                    .p_3()
                    .rounded(px(10.))
                    .bg(rgba(0xffffff06))
                    .border_1()
                    .border_color(theme::hairline())
                    .child(bars_row),
            )
    }

    fn render_stats_rankings_grid(
        &self,
        rep: &ListeningStatsReport,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .gap_4()
            .child(self.render_stats_top_tracks(&rep.top_tracks, cx))
            .child(self.render_stats_top_artists(&rep.top_artists, cx))
    }

    fn render_stats_top_tracks(
        &self,
        tracks: &[TopTrackStat],
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let max_plays = tracks.first().map(|t| t.plays).unwrap_or(1).max(1) as f32;

        let mut list = div().w_full().min_w_0().flex().flex_col().gap_1p5();

        if tracks.is_empty() {
            list = list.child(
                div()
                    .py_6()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .text_center()
                    .child("Нет завершённых прослушиваний за выбранный период"),
            );
        } else {
            for (i, t) in tracks.iter().take(10).enumerate() {
                let rank = i + 1;
                let share = (t.plays as f32 / max_plays).clamp(0.06, 1.0);
                let title_display = if t.title.trim().is_empty() {
                    "Без названия".to_string()
                } else {
                    t.title.clone()
                };
                let artist_display = if t.artist.trim().is_empty() {
                    "Неизвестный артист".to_string()
                } else {
                    t.artist.clone()
                };
                let tid = t.track_id.clone();
                let title_q = t.title.clone();
                let artist_q = t.artist.clone();

                let rank_color = match rank {
                    1 => theme::accent_gold(),
                    2 | 3 => theme::white(),
                    _ => theme::text_muted(),
                };
                let bar_color: Hsla = if rank == 1 {
                    theme::accent_gold()
                } else if rank <= 3 {
                    theme::with_alpha(theme::accent_gold(), 0.55)
                } else {
                    rgba(0xffffff36).into()
                };

                list = list.child(
                    div()
                        .id(SharedString::from(format!("stats_top_track_{i}")))
                        .w_full()
                        .min_w_0()
                        .px_3()
                        .py_2()
                        .rounded(px(8.))
                        .bg(rgba(0xffffff06))
                        .hover(|s| s.bg(theme::bg_row_hover()))
                        .cursor_pointer()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.play_or_search_stat_track(&tid, &title_q, &artist_q, cx);
                        }))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap_2p5()
                                .child(
                                    div()
                                        .w(self.spx(28.))
                                        .flex_shrink_0()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rank_color)
                                        .whitespace_nowrap()
                                        .child(format!("#{rank}")),
                                )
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
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme::text_primary())
                                                .child(title_display),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .text_xs()
                                                .text_color(theme::text_secondary())
                                                .child(artist_display),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::text_muted())
                                                .whitespace_nowrap()
                                                .child(format_minutes(t.total_secs)),
                                        )
                                        .child(
                                            div()
                                                .px_2()
                                                .py_0p5()
                                                .rounded_full()
                                                .bg(rgba(0xffffff0c))
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(if rank == 1 {
                                                    theme::accent_gold()
                                                } else {
                                                    theme::white()
                                                })
                                                .whitespace_nowrap()
                                                .child(format!("{}×", t.plays)),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(2.5))
                                .rounded_full()
                                .bg(rgba(0xffffff0c))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(share))
                                        .rounded_full()
                                        .bg(bar_color),
                                ),
                        ),
                );
            }
        }

        div()
            .flex_1()
            .min_w(self.spx(300.))
            .p_5()
            .rounded(px(12.))
            .bg(theme::bg_card())
            .border_1()
            .border_color(theme::hairline())
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icon(Icon::Note, 15.0, theme::accent_gold()))
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::white())
                                    .child("Топ треков"),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .whitespace_nowrap()
                            .child(format!("Топ {}", tracks.len().min(10))),
                    ),
            )
            .child(list)
    }

    fn render_stats_top_artists(
        &self,
        artists: &[TopArtistStat],
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let max_plays = artists.first().map(|a| a.plays).unwrap_or(1).max(1) as f32;

        let mut list = div().w_full().min_w_0().flex().flex_col().gap_1p5();

        if artists.is_empty() {
            list = list.child(
                div()
                    .py_6()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .text_center()
                    .child("Нет данных по артистам за выбранный период"),
            );
        } else {
            for (i, a) in artists.iter().take(10).enumerate() {
                let rank = i + 1;
                let share = (a.plays as f32 / max_plays).clamp(0.06, 1.0);
                let artist_name = a.artist.clone();
                let artist_click = a.artist.clone();

                let rank_color = match rank {
                    1 => theme::accent_gold(),
                    2 | 3 => theme::white(),
                    _ => theme::text_muted(),
                };
                let bar_color: Hsla = if rank == 1 {
                    theme::accent_gold()
                } else if rank <= 3 {
                    theme::with_alpha(theme::accent_gold(), 0.55)
                } else {
                    rgba(0xffffff36).into()
                };

                list = list.child(
                    div()
                        .id(SharedString::from(format!("stats_top_artist_{i}")))
                        .w_full()
                        .min_w_0()
                        .px_3()
                        .py_2()
                        .rounded(px(8.))
                        .bg(rgba(0xffffff06))
                        .hover(|s| s.bg(theme::bg_row_hover()))
                        .cursor_pointer()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let q = artist_click.trim().to_string();
                            if !q.is_empty() {
                                this.search_query = q;
                                this.search_tab = SearchTab::Artists;
                                this.navigate(Page::Search, cx);
                                this.submit_search(cx);
                            }
                        }))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap_2p5()
                                .child(
                                    div()
                                        .w(self.spx(28.))
                                        .flex_shrink_0()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rank_color)
                                        .whitespace_nowrap()
                                        .child(format!("#{rank}")),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text_primary())
                                        .child(artist_name),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::text_muted())
                                                .whitespace_nowrap()
                                                .child(format_minutes(a.total_secs)),
                                        )
                                        .child(
                                            div()
                                                .px_2()
                                                .py_0p5()
                                                .rounded_full()
                                                .bg(rgba(0xffffff0c))
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(if rank == 1 {
                                                    theme::accent_gold()
                                                } else {
                                                    theme::white()
                                                })
                                                .whitespace_nowrap()
                                                .child(format!("{}×", a.plays)),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(2.5))
                                .rounded_full()
                                .bg(rgba(0xffffff0c))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(share))
                                        .rounded_full()
                                        .bg(bar_color),
                                ),
                        ),
                );
            }
        }

        div()
            .flex_1()
            .min_w(self.spx(300.))
            .p_5()
            .rounded(px(12.))
            .bg(theme::bg_card())
            .border_1()
            .border_color(theme::hairline())
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icon(Icon::Artist, 15.0, theme::accent_gold()))
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::white())
                                    .child("Топ артистов"),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .whitespace_nowrap()
                            .child(format!("Топ {}", artists.len().min(10))),
                    ),
            )
            .child(list)
    }

    fn render_stats_most_skipped(
        &self,
        skipped: &[TopTrackStat],
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let trashbin_enabled = self.ui.settings.modules.trashbin;
        let blocked = &self.ui.settings.modules.blocked_tracks;

        let mut list = div().w_full().min_w_0().flex().flex_col().gap_1p5();

        for (i, t) in skipped.iter().enumerate() {
            let rank = i + 1;
            let title_display = if t.title.trim().is_empty() {
                "Без названия".to_string()
            } else {
                t.title.clone()
            };
            let artist_display = if t.artist.trim().is_empty() {
                "Неизвестный артист".to_string()
            } else {
                t.artist.clone()
            };
            let tid_row = t.track_id.clone();
            let title_q = t.title.clone();
            let artist_q = t.artist.clone();
            let tid_block = t.track_id.clone();
            let can_block = trashbin_enabled && !t.track_id.is_empty();
            let already_blocked = blocked.iter().any(|id| id == &t.track_id);

            list = list.child(
                div()
                    .id(SharedString::from(format!("stats_skipped_{i}")))
                    .w_full()
                    .min_w_0()
                    .px_3()
                    .py_2()
                    .rounded(px(8.))
                    .bg(rgba(0xffffff06))
                    .hover(|s| s.bg(theme::bg_row_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_3()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.play_or_search_stat_track(&tid_row, &title_q, &artist_q, cx);
                    }))
                    .child(
                        div()
                            .w(self.spx(24.))
                            .flex_shrink_0()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text_muted())
                            .whitespace_nowrap()
                            .child(format!("#{rank}")),
                    )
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
                                    .text_color(theme::text_primary())
                                    .child(title_display),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child(artist_display),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_full()
                                    .bg(rgba(0xffffff0a))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::danger_red())
                                    .whitespace_nowrap()
                                    .child(format!("{}×", t.plays)),
                            )
                            .when(can_block, |d| {
                                if already_blocked {
                                    d.child(
                                        div()
                                            .px_2p5()
                                            .py_1()
                                            .rounded_full()
                                            .bg(rgba(0xffffff08))
                                            .border_1()
                                            .border_color(theme::hairline())
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .text_xs()
                                            .text_color(theme::text_muted())
                                            .whitespace_nowrap()
                                            .child(icon(Icon::Check, 12.0, theme::text_muted()))
                                            .child("В чёрном списке"),
                                    )
                                } else {
                                    d.child(
                                        div()
                                            .id(SharedString::from(format!("stats_block_{i}")))
                                            .px_2p5()
                                            .py_1()
                                            .rounded_full()
                                            .bg(theme::bg_chip())
                                            .border_1()
                                            .border_color(theme::hairline())
                                            .hover(|s| {
                                                s.bg(theme::with_alpha(theme::danger_red(), 0.22))
                                                    .border_color(theme::with_alpha(
                                                        theme::danger_red(),
                                                        0.45,
                                                    ))
                                            })
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme::text_primary())
                                            .whitespace_nowrap()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.core.block_track(tid_block.clone());
                                                if !this
                                                    .ui
                                                    .settings
                                                    .modules
                                                    .blocked_tracks
                                                    .iter()
                                                    .any(|id| id == &tid_block)
                                                {
                                                    this.ui
                                                        .settings
                                                        .modules
                                                        .blocked_tracks
                                                        .push(tid_block.clone());
                                                }
                                                cx.notify();
                                            }))
                                            .child(icon(Icon::Trash, 12.0, theme::danger_red()))
                                            .child("В чёрный список"),
                                    )
                                }
                            }),
                    ),
            );
        }

        div()
            .w_full()
            .min_w_0()
            .p_5()
            .rounded(px(12.))
            .bg(theme::bg_card())
            .border_1()
            .border_color(theme::hairline())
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
                            .child(icon(Icon::Next, 15.0, theme::danger_red()))
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::white())
                                    .child("Чаще всего пропускаемые"),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .whitespace_nowrap()
                            .child(format!("{} треков", skipped.len())),
                    ),
            )
            .child(list)
    }

    fn play_or_search_stat_track(
        &mut self,
        track_id: &str,
        title: &str,
        artist: &str,
        cx: &mut Context<Self>,
    ) {
        let found = if !track_id.is_empty() {
            self.ui
                .liked_tracks
                .iter()
                .chain(self.ui.history_tracks.iter())
                .chain(self.ui.queue.iter())
                .chain(self.ui.offline_tracks.iter().map(|(tr, _)| tr))
                .find(|tr| tr.id == track_id)
                .cloned()
        } else {
            None
        };

        if let Some(track) = found {
            self.play_list(vec![track], 0, cx);
        } else {
            let query = format!("{} {}", title.trim(), artist.trim())
                .trim()
                .to_string();
            if !query.is_empty() {
                self.search_query = query;
                self.search_tab = SearchTab::All;
                self.navigate(Page::Search, cx);
                self.submit_search(cx);
            }
        }
    }
}
