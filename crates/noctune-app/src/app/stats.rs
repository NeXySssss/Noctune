use super::liquid_glass_views::lg_tabular_nums;
use super::types::{Page, SearchTab};
use super::NoctuneApp;
use crate::icons::{Icon, icon};
use crate::theme;
use gpui::{
    Context, FontWeight, Hsla, MouseButton, SharedString, div, prelude::*, px, relative, rgba,
};
use noctune_core::{ListeningStatsReport, TopArtistStat, TopTrackStat};

fn format_listening_duration(hours: f64) -> String {
    if !hours.is_finite() || hours <= 0.0 {
        return "0 мин".to_string();
    }
    if hours < 1.0 {
        let mins = hours * 60.0;
        if mins < 1.0 { "< 1 мин".into() } else { format!("{mins:.0} мин") }
    } else {
        format!("{hours:.1} ч")
    }
}

fn format_minutes(total_secs: f64) -> String {
    if !total_secs.is_finite() || total_secs <= 0.0 {
        "0 мин".into()
    } else if total_secs < 60.0 {
        "< 1 мин".into()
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

fn non_empty_or(s: &str, fallback: &str) -> String {
    if s.trim().is_empty() { fallback.into() } else { s.into() }
}

fn rank_style(rank: usize) -> (Hsla, Hsla) {
    match rank {
        1 => (theme::accent_gold(), theme::accent_gold()),
        2 | 3 => (theme::white(), theme::with_alpha(theme::accent_gold(), 0.55)),
        _ => (theme::text_muted(), rgba(0xffffff36).into()),
    }
}

fn card_shell(card_r: f32) -> gpui::Div {
    div().w_full().min_w_0().rounded(px(card_r)).bg(theme::bg_card()).border_1().border_color(theme::hairline())
}

fn progress_bar(frac: f32, height: f32, bg_alpha: u32, fill: Hsla) -> gpui::Div {
    div().w_full().h(px(height)).rounded_full().bg(rgba(bg_alpha)).overflow_hidden()
        .child(div().h_full().w(relative(frac)).rounded_full().bg(fill))
}

fn stats_section_card(
    ic: Icon,
    icon_color: Hsla,
    title: &'static str,
    right_label: Option<String>,
    card_r: f32,
    is_lg: bool,
    body: gpui::Div,
) -> gpui::Div {
    let header = div().flex().flex_wrap().items_center().justify_between().gap_2()
        .child(
            div().flex().items_center().gap_2()
                .child(icon(ic, 15.0, icon_color))
                .child(div().text_base().font_weight(FontWeight::BOLD).text_color(theme::white()).child(title)),
        )
        .when_some(right_label, |d, lbl| {
            d.child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .whitespace_nowrap()
                    .when(is_lg, |d| d.font_features(lg_tabular_nums()))
                    .child(lbl),
            )
        });
    card_shell(card_r).p_5().flex().flex_col().gap_3().child(header).child(body)
}

struct RankedRowArgs {
    id: String,
    rank: usize,
    title: String,
    subtitle: Option<String>,
    total_secs: f64,
    plays: u32,
    share: f32,
}

impl NoctuneApp {
    pub(super) fn reload_stats(&mut self, days: Option<i64>, cx: &mut Context<Self>) {
        if self.stats_days != days {
            self.stats_report = None;
        }
        self.stats_days = days;
        self.stats_loading = true;
        self.core.load_listening_stats(days);
        cx.notify();
    }

    pub(super) fn render_stats_page(&self, cx: &mut Context<Self>) -> gpui::Div {
        let body = match (&self.stats_report, self.stats_loading) {
            (None, true) => self.render_stats_loading(),
            (Some(rep), true) if rep.total_plays == 0 && rep.total_skips == 0 => {
                self.render_stats_loading()
            }
            (None, false) => self.render_stats_empty(false, cx),
            (Some(rep), false) if rep.total_plays == 0 && rep.total_skips == 0 => {
                self.render_stats_empty(true, cx)
            }
            (Some(rep), _) => self.render_stats_body(rep, cx),
        };
        div().w_full().min_w_0().flex().flex_col().gap_5().px_6().pb_8()
            .child(self.render_stats_header(cx))
            .child(body)
    }

    fn render_stats_header(&self, cx: &mut Context<Self>) -> gpui::Div {
        let ranges = [("stats_rng_7", "7 дней", Some(7)), ("stats_rng_30", "30 дней", Some(30)), ("stats_rng_all", "Всё время", None)];
        let mut segmented = div().p_1().rounded(px(8.)).bg(theme::bg_recessed()).flex().items_center().gap_1();

        for (id, label, days) in ranges {
            let active = self.stats_days == days;
            segmented = segmented.child(
                div().id(id).px_3().py_1p5().rounded(px(6.)).cursor_pointer().text_xs().whitespace_nowrap()
                    .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                    .bg(if active { theme::bg_chip_hover() } else { rgba(0x00000000).into() })
                    .text_color(if active { theme::white() } else { theme::text_muted() })
                    .when(!active, |d| d.hover(|s| s.text_color(theme::white())))
                    .on_click(cx.listener(move |this, _, _, cx| this.reload_stats(days, cx)))
                    .child(label),
            );
        }

        let refresh_btn = div().id("stats_refresh_btn").px_2p5().py_1p5().rounded(px(8.)).cursor_pointer()
            .flex().items_center().gap_1p5().text_xs().font_weight(FontWeight::MEDIUM)
            .text_color(theme::text_secondary()).whitespace_nowrap()
            .hover(|s| s.bg(theme::bg_chip()).text_color(theme::white()))
            .on_click(cx.listener(|this, _, _, cx| this.reload_stats(this.stats_days, cx)))
            .child(icon(Icon::Repeat, 13.0, theme::text_secondary()))
            .child(if self.stats_loading { "Обновление…" } else { "Обновить" });

        let sync = &self.ui.cloud_sync;
        let sync_sub = if sync.configured {
            let time_txt = sync
                .last_sync_ts
                .and_then(|ts| chrono::DateTime::from_timestamp(ts, 0))
                .map(|dt| dt.with_timezone(&chrono::Local).format("%H:%M").to_string());
            if sync.syncing {
                format!("Синхронизация ({})…", sync.backend.label())
            } else if let Some(ref err) = sync.last_error {
                format!("Ошибка синхронизации: {err}")
            } else if !sync.last_summary.is_empty() {
                match time_txt {
                    Some(t) => format!("{} ({t}): {}", sync.backend.label(), sync.last_summary),
                    None => format!("{}: {}", sync.backend.label(), sync.last_summary),
                }
            } else {
                format!("Синхронизация: {}", sync.backend.label())
            }
        } else {
            "Локальная история прослушиваний Noctune".to_string()
        };

        let sync_btn = if sync.configured {
            let busy = sync.syncing;
            div()
                .id("stats_cloud_sync_btn")
                .px_2p5()
                .py_1p5()
                .rounded(px(8.))
                .bg(theme::with_alpha(theme::accent_gold(), 0.14))
                .border_1()
                .border_color(theme::with_alpha(theme::accent_gold(), 0.32))
                .hover(|s| s.bg(theme::with_alpha(theme::accent_gold(), 0.24)))
                .cursor_pointer()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::accent_gold())
                .whitespace_nowrap()
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.ui.cloud_sync.syncing {
                        return;
                    }
                    let c = this.core.clone();
                    this.rt.spawn(async move { c.run_cloud_sync(false).await });
                    cx.notify();
                }))
                .child(if busy { "Синхронизация…" } else { "Синхронизировать" })
        } else {
            div()
                .id("stats_setup_sync_btn")
                .px_2p5()
                .py_1p5()
                .rounded(px(8.))
                .bg(theme::bg_chip())
                .hover(|s| s.bg(theme::bg_chip_hover()))
                .cursor_pointer()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::text_secondary())
                .whitespace_nowrap()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.navigate(Page::Settings, cx);
                }))
                .child("Настроить синк")
        };

        div().w_full().min_w_0().flex().flex_wrap().items_center().justify_between().gap_3()
            .child(
                div().min_w_0().flex().flex_col().gap_1()
                    .child(div().text_2xl().font_weight(FontWeight::EXTRA_BOLD).text_color(theme::white()).child("Статистика прослушиваний"))
                    .child(div().text_xs().text_color(theme::text_secondary()).child(sync_sub)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(segmented)
                    .child(sync_btn)
                    .child(refresh_btn),
            )
    }

    fn render_stats_loading(&self) -> gpui::Div {
        card_shell(self.lg_card_radius(10.0)).p_8().flex().flex_col().items_center().justify_center().gap_2p5()
            .child(icon(Icon::ChartBar, 22.0, theme::accent_gold()))
            .child(div().text_base().font_weight(FontWeight::BOLD).text_color(theme::white()).child("Загрузка статистики…"))
            .child(div().text_xs().text_color(theme::text_secondary()).child("Чтение локальной истории прослушиваний"))
    }

    fn render_stats_empty(&self, has_report: bool, cx: &mut Context<Self>) -> gpui::Div {
        let stats_enabled = self.ui.settings.modules.listening_stats;
        let btn_label = if has_report { "Обновить" } else { "Загрузить" };

        card_shell(self.lg_card_radius(10.0)).p_8().flex().flex_col().items_center().justify_center().gap_3()
            .child(icon(Icon::Eq, 22.0, theme::text_secondary()))
            .child(div().text_base().font_weight(FontWeight::BOLD).text_color(theme::white()).child("Нет данных за выбранный период"))
            .child(
                div().max_w(self.spx(460.)).text_xs().text_color(theme::text_secondary()).text_center()
                    .child("Noctune автоматически записывает каждый трек, проигранный 5 секунд и дольше, пока включён модуль «Статистика»."),
            )
            .when(!stats_enabled, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(theme::accent_gold())
                        .text_center()
                        .child("Модуль «Статистика» сейчас отключён — включи его, чтобы записывать историю."),
                )
            })
            .child(
                div()
                    .mt_1()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .when(!stats_enabled, |d| {
                        d.child(
                            div()
                                .id("stats_enable_mod_btn")
                                .px_4()
                                .py_2()
                                .rounded(px(8.))
                                .bg(theme::accent_gold())
                                .hover(|s| s.bg(theme::accent_gold_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::text_on_accent())
                                .whitespace_nowrap()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ui.settings.modules.listening_stats = true;
                                    this.core.mutate_modules(|m| m.listening_stats = true);
                                    this.show_toast("Модуль «Статистика» включён");
                                    this.reload_stats(this.stats_days, cx);
                                }))
                                .child(icon(Icon::Check, 13.0, theme::text_on_accent()))
                                .child("Включить статистику"),
                        )
                    })
                    .child(
                        div()
                            .id("stats_empty_reload_btn")
                            .px_4()
                            .py_2()
                            .rounded(px(8.))
                            .bg(if stats_enabled {
                                theme::accent_gold()
                            } else {
                                theme::bg_chip()
                            })
                            .hover(|s| {
                                if stats_enabled {
                                    s.bg(theme::accent_gold_hover())
                                } else {
                                    s.bg(theme::bg_chip_hover())
                                }
                            })
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(if stats_enabled {
                                theme::text_on_accent()
                            } else {
                                theme::white()
                            })
                            .whitespace_nowrap()
                            .on_click(cx.listener(|this, _, _, cx| this.reload_stats(this.stats_days, cx)))
                            .child(icon(
                                Icon::Repeat,
                                13.0,
                                if stats_enabled {
                                    theme::text_on_accent()
                                } else {
                                    theme::white()
                                },
                            ))
                            .child(btn_label),
                    ),
            )
    }

    fn render_stats_body(&self, rep: &ListeningStatsReport, cx: &mut Context<Self>) -> gpui::Div {
        let stats_enabled = self.ui.settings.modules.listening_stats;
        let rankings = div().w_full().min_w_0().flex().flex_wrap().gap_4()
            .child(self.render_stats_top_tracks(&rep.top_tracks, cx))
            .child(self.render_stats_top_artists(&rep.top_artists, cx));

        div().w_full().min_w_0().flex().flex_col().gap_4()
            .when(self.stats_loading, |d| d.opacity(0.68))
            .when(!stats_enabled, |d| {
                d.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .px_4()
                        .py_3()
                        .rounded(px(10.))
                        .bg(theme::with_alpha(theme::accent_gold(), 0.12))
                        .border_1()
                        .border_color(theme::with_alpha(theme::accent_gold(), 0.35))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(icon(Icon::ChartBar, 15.0, theme::accent_gold()).flex_shrink_0())
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::white())
                                        .child("Запись статистики сейчас выключена — показана старая история"),
                                ),
                        )
                        .child(
                            div()
                                .id("stats_body_enable_btn")
                                .flex_shrink_0()
                                .px_3p5()
                                .py_1p5()
                                .rounded_full()
                                .bg(theme::accent_gold())
                                .hover(|s| s.bg(theme::accent_gold_hover()))
                                .active(|s| s.opacity(0.75))
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::text_on_accent())
                                .whitespace_nowrap()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ui.settings.modules.listening_stats = true;
                                    this.core.mutate_modules(|m| m.listening_stats = true);
                                    this.show_toast("Запись статистики включена");
                                    this.reload_stats(this.stats_days, cx);
                                }))
                                .child("Включить запись"),
                        ),
                )
            })
            .child(self.render_stats_kpi_strip(rep))
            .child(self.render_stats_hourly_chart(rep))
            .child(rankings)
            .when(!rep.most_skipped.is_empty(), |d| d.child(self.render_stats_most_skipped(&rep.most_skipped, cx)))
    }

    fn render_stats_kpi_strip(&self, rep: &ListeningStatsReport) -> gpui::Div {
        let completion_frac = (rep.completion_pct as f32 / 100.0).clamp(0.0, 1.0);
        let bpm_value = rep.avg_bpm.map(|b| format!("{b:.0}")).unwrap_or_else(|| "—".into());
        let bpm_sub = if rep.avg_bpm.is_some() { "Средний темп треков" } else { "Нет данных анализа BPM" };

        let metrics = [
            ("Часы прослушивания", format_listening_duration(rep.total_hours), period_subtitle(self.stats_days).into(), Icon::History, theme::accent_gold(), None),
            ("Прослушиваний", rep.total_plays.to_string(), format!("{} пропусков", rep.total_skips), Icon::Play, theme::text_secondary(), None),
            ("Дослушиваемость", format!("{}%", rep.completion_pct), "Средняя доля трека".into(), Icon::Check, theme::text_secondary(), Some(completion_frac)),
            ("Средний BPM", bpm_value, bpm_sub.into(), Icon::Wave, theme::text_secondary(), None),
        ];

        let avail_w = (self.center_w() - 56.0).max(200.0);
        let wide_strip = avail_w >= self.s(640.0);
        let two_col = !wide_strip && avail_w >= self.s(310.0);
        let cell_min_w = if wide_strip {
            self.s(150.0)
        } else if two_col {
            (avail_w * 0.46).max(self.s(150.0))
        } else {
            avail_w
        };

        let is_lg = self.is_liquid_glass();
        let mut strip = card_shell(self.lg_card_radius(10.0)).flex().flex_wrap().items_stretch().overflow_hidden();
        for (i, (label, value, sub, ic, ic_color, progress)) in metrics.into_iter().enumerate() {
            if wide_strip && i > 0 {
                strip = strip.child(div().w(px(1.)).flex_shrink_0().bg(theme::hairline()));
            }
            strip = strip.child(
                div()
                    .flex_1()
                    .min_w(px(cell_min_w))
                    .when(two_col && i >= 2, |d| d.border_t_1().border_color(theme::hairline()))
                    .when(two_col && !i.is_multiple_of(2), |d| d.border_l_1().border_color(theme::hairline()))
                    .when(!wide_strip && !two_col && i > 0, |d| {
                        d.border_t_1().border_color(theme::hairline())
                    })
                    .px_4()
                    .py_3p5()
                    .flex()
                    .flex_col()
                    .justify_between()
                    .gap_1p5()
                    .child(
                        div().flex().items_center().justify_between().gap_2()
                            .child(div().truncate().text_xs().font_weight(FontWeight::MEDIUM).text_color(theme::text_secondary()).child(label))
                            .child(icon(ic, 13.0, ic_color).flex_shrink_0()),
                    )
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(theme::white())
                            .whitespace_nowrap()
                            .when(is_lg, |d| d.font_features(lg_tabular_nums()))
                            .child(value),
                    )
                    .child(
                        div().flex().flex_col().gap_1()
                            .when_some(progress, |d, frac| d.child(progress_bar(frac, 3.0, 0xffffff12, theme::accent_gold())))
                            .child(div().truncate().text_xs().text_color(theme::text_muted()).child(sub)),
                    ),
            );
        }
        strip
    }

    fn render_stats_hourly_chart(&self, rep: &ListeningStatsReport) -> gpui::Div {
        let max_bucket = rep.hourly_plays.iter().copied().max().unwrap_or(0);
        let peak_hour = rep.hourly_plays.iter().enumerate().max_by_key(|&(_, count)| count).map(|(h, _)| h).unwrap_or(0);
        let chart_h = self.s(112.0);
        let bar_max_h = (chart_h - self.s(18.0)).max(32.0);
        let max_f = max_bucket.max(1) as f32;

        let is_lg = self.is_liquid_glass();
        let compact_hours = self.center_w() < self.s(640.0);
        let mut bars_row = div().w_full().flex().items_end().gap(px(4.0));
        for (hour, &count) in rep.hourly_plays.iter().enumerate() {
            let ratio = count as f32 / max_f;
            let is_peak = max_bucket > 0 && count > 0 && ratio >= 0.72;
            let is_top_peak = max_bucket > 0 && hour == peak_hour;
            let bar_h = if count == 0 { 3.0 } else { (ratio * bar_max_h).max(6.0) };
            let bar_color: Hsla = if is_peak { theme::accent_gold() } else if count > 0 { rgba(0xffffff2c).into() } else { rgba(0xffffff0c).into() };
            let show_hour_label = if compact_hours {
                matches!(hour, 0 | 6 | 12 | 18 | 23)
            } else {
                matches!(hour, 0 | 4 | 8 | 12 | 16 | 20 | 23)
            };

            bars_row = bars_row.child(
                div().flex_1().min_w(px(6.0)).flex().flex_col().items_center().gap_1p5()
                    .child(
                        div().w_full().h(px(chart_h)).flex().flex_col().justify_end().items_center().gap_1()
                            .when(is_top_peak, |d| {
                                d.child(
                                    div()
                                        .text_size(self.spx(9.5))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::accent_gold())
                                        .whitespace_nowrap()
                                        .when(is_lg, |d| d.font_features(lg_tabular_nums()))
                                        .child(count.to_string()),
                                )
                            })
                            .child(div().w_full().max_w(self.spx(22.0)).h(px(bar_h)).rounded(px(3.0)).bg(bar_color)),
                    )
                    .child(
                        div().h(self.spx(14.0)).flex().items_center().justify_center()
                            .when(show_hour_label, |d| {
                                d.child(
                                    div().text_size(self.spx(10.0))
                                        .font_weight(if is_peak { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                                        .text_color(if is_peak { theme::accent_gold() } else { theme::text_muted() })
                                        .whitespace_nowrap()
                                        .when(is_lg, |d| d.font_features(lg_tabular_nums()))
                                        .child(format!("{hour:02}")),
                                )
                            }),
                    ),
            );
        }

        let peak_lbl = (max_bucket > 0).then(|| format!("Пик: {peak_hour:02}:00 · {max_bucket}×"));
        let plot = div()
            .w_full()
            .p_3()
            .rounded(px(self.lg_card_cover_radius(8.0)))
            .bg(theme::bg_recessed())
            .child(bars_row);
        stats_section_card(
            Icon::Wave,
            theme::accent_gold(),
            "Активность по часам суток",
            peak_lbl,
            self.lg_card_radius(10.0),
            is_lg,
            plot,
        )
    }

    fn render_ranked_row(&self, row: RankedRowArgs) -> gpui::Stateful<gpui::Div> {
        let RankedRowArgs {
            id,
            rank,
            title,
            subtitle,
            total_secs,
            plays,
            share,
        } = row;
        let is_lg = self.is_liquid_glass();
        let (rank_color, bar_color) = rank_style(rank);

        div().id(SharedString::from(id)).w_full().min_w_0().px_3().py_2().rounded(px(self.lg_card_cover_radius(8.0)))
            .hover(|s| s.bg(theme::bg_row_hover())).cursor_pointer().flex().flex_col().gap_1p5()
            .child(
                div().w_full().min_w_0().flex().items_center().gap_2p5()
                    .child(
                        div()
                            .w(self.spx(26.))
                            .flex_shrink_0()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rank_color)
                            .whitespace_nowrap()
                            .when(is_lg, |d| d.font_features(lg_tabular_nums()))
                            .child(format!("#{rank}")),
                    )
                    .child(
                        div().flex_1().min_w_0().flex().flex_col()
                            .child(div().truncate().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(theme::text_primary()).child(title))
                            .when_some(subtitle, |d, sub| d.child(div().truncate().text_xs().text_color(theme::text_secondary()).child(sub))),
                    )
                    .child(
                        div().flex_shrink_0().flex().items_center().gap_2p5()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_muted())
                                    .whitespace_nowrap()
                                    .when(is_lg, |d| d.font_features(lg_tabular_nums()))
                                    .child(format_minutes(total_secs)),
                            )
                            .child(
                                div().text_xs().font_weight(FontWeight::BOLD)
                                    .text_color(if rank == 1 { theme::accent_gold() } else { theme::text_secondary() })
                                    .whitespace_nowrap()
                                    .when(is_lg, |d| d.font_features(lg_tabular_nums()))
                                    .child(format!("{plays}×")),
                            ),
                    ),
            )
            .child(progress_bar(share, 2.5, 0xffffff0c, bar_color))
    }

    fn render_stats_top_tracks(&self, tracks: &[TopTrackStat], cx: &mut Context<Self>) -> gpui::Div {
        let max_plays = tracks.first().map(|t| t.plays).unwrap_or(1).max(1) as f32;
        let mut list = div().w_full().min_w_0().flex().flex_col().gap_1();

        if tracks.is_empty() {
            list = list.child(div().py_6().text_xs().text_color(theme::text_muted()).text_center().child("Нет завершённых прослушиваний за выбранный период"));
        } else {
            for (i, t) in tracks.iter().take(10).enumerate() {
                let share = (t.plays as f32 / max_plays).clamp(0.06, 1.0);
                let (tid, tid_rmb, title_q, artist_q) = (
                    t.track_id.clone(),
                    t.track_id.clone(),
                    t.title.clone(),
                    t.artist.clone(),
                );
                list = list.child(
                    self.render_ranked_row(RankedRowArgs {
                        id: format!("stats_top_track_{i}"),
                        rank: i + 1,
                        title: non_empty_or(&t.title, "Без названия"),
                        subtitle: Some(non_empty_or(&t.artist, "Неизвестный артист")),
                        total_secs: t.total_secs,
                        plays: t.plays,
                        share,
                    })
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                            if let Some(track) = this.find_local_track(&tid_rmb) {
                                cx.stop_propagation();
                                this.open_track_context_menu(track, i, None, ev.position, cx);
                            }
                        }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.play_or_search_stat_track(&tid, &title_q, &artist_q, false, cx)
                    })),
                );
            }
        }

        let card_min_w = self.s(260.0).min((self.center_w() - 56.0).max(200.0));
        stats_section_card(
            Icon::Note,
            theme::accent_gold(),
            "Топ треков",
            Some(format!("Топ {}", tracks.len().min(10))),
            self.lg_card_radius(10.0),
            self.is_liquid_glass(),
            list,
        )
            .flex_1().min_w(px(card_min_w))
    }

    fn render_stats_top_artists(&self, artists: &[TopArtistStat], cx: &mut Context<Self>) -> gpui::Div {
        let max_plays = artists.first().map(|a| a.plays).unwrap_or(1).max(1) as f32;
        let mut list = div().w_full().min_w_0().flex().flex_col().gap_1();

        if artists.is_empty() {
            list = list.child(div().py_6().text_xs().text_color(theme::text_muted()).text_center().child("Нет данных по артистам за выбранный период"));
        } else {
            for (i, a) in artists.iter().take(10).enumerate() {
                let share = (a.plays as f32 / max_plays).clamp(0.06, 1.0);
                let artist_click = a.artist.clone();
                list = list.child(
                    self.render_ranked_row(RankedRowArgs {
                        id: format!("stats_top_artist_{i}"),
                        rank: i + 1,
                        title: a.artist.clone(),
                        subtitle: None,
                        total_secs: a.total_secs,
                        plays: a.plays,
                        share,
                    })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let q = artist_click.trim().to_string();
                            if !q.is_empty() {
                                if let Some(artist_id) = this.find_local_artist_id(&q) {
                                    this.navigate(Page::Artist(artist_id), cx);
                                } else {
                                    this.search_query = q;
                                    this.search_tab = SearchTab::Artists;
                                    this.navigate(Page::Search, cx);
                                    this.submit_search(cx);
                                }
                            }
                        })),
                );
            }
        }

        let card_min_w = self.s(260.0).min((self.center_w() - 56.0).max(200.0));
        stats_section_card(
            Icon::Artist,
            theme::accent_gold(),
            "Топ артистов",
            Some(format!("Топ {}", artists.len().min(10))),
            self.lg_card_radius(10.0),
            self.is_liquid_glass(),
            list,
        )
            .flex_1().min_w(px(card_min_w))
    }

    fn render_stats_most_skipped(&self, skipped: &[TopTrackStat], cx: &mut Context<Self>) -> gpui::Div {
        let is_lg = self.is_liquid_glass();
        let skipped_row_r = self.lg_card_cover_radius(8.0);
        let trashbin_enabled = self.ui.settings.modules.trashbin;
        let blocked = &self.ui.settings.modules.blocked_tracks;
        let mut list = div().w_full().min_w_0().flex().flex_col().gap_1();

        for (i, t) in skipped.iter().enumerate() {
            let (tid_row, tid_rmb, title_q, artist_q, tid_block) = (
                t.track_id.clone(),
                t.track_id.clone(),
                t.title.clone(),
                t.artist.clone(),
                t.track_id.clone(),
            );
            let block_label = format!("{} — {}", t.artist, t.title);
            let can_block = trashbin_enabled && !t.track_id.is_empty();
            let already_blocked = blocked.iter().any(|id| id == &t.track_id);

            list = list.child(
                div().id(SharedString::from(format!("stats_skipped_{i}")))
                    .w_full().min_w_0().px_3().py_2().rounded(px(skipped_row_r))
                    .hover(|s| s.bg(theme::bg_row_hover())).cursor_pointer().flex().items_center().gap_3()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                            if let Some(track) = this.find_local_track(&tid_rmb) {
                                cx.stop_propagation();
                                this.open_track_context_menu(track, i, None, ev.position, cx);
                            }
                        }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.play_or_search_stat_track(&tid_row, &title_q, &artist_q, true, cx)
                    }))
                    .child(
                        div()
                            .w(self.spx(24.))
                            .flex_shrink_0()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text_muted())
                            .whitespace_nowrap()
                            .when(is_lg, |d| d.font_features(lg_tabular_nums()))
                            .child(format!("#{}", i + 1)),
                    )
                    .child(
                        div().flex_1().min_w_0().flex().flex_col()
                            .child(div().truncate().text_sm().font_weight(FontWeight::MEDIUM).text_color(theme::text_primary()).child(non_empty_or(&t.title, "Без названия")))
                            .child(div().truncate().text_xs().text_color(theme::text_secondary()).child(non_empty_or(&t.artist, "Неизвестный артист"))),
                    )
                    .child(
                        div().flex_shrink_0().flex().items_center().gap_3()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::danger_red())
                                    .whitespace_nowrap()
                                    .when(is_lg, |d| d.font_features(lg_tabular_nums()))
                                    .child(format!("{}×", t.plays)),
                            )
                            .when(can_block, |d| {
                                if already_blocked {
                                    d.child(
                                        div().flex().items_center().gap_1().text_xs().text_color(theme::text_muted()).whitespace_nowrap()
                                            .child(icon(Icon::Check, 12.0, theme::text_muted())).child("В чёрном списке"),
                                    )
                                } else {
                                    d.child(
                                        div().id(SharedString::from(format!("stats_block_{i}")))
                                            .px_2p5().py_1().rounded(px(6.)).bg(theme::bg_chip())
                                            .hover(|s| s.bg(theme::with_alpha(theme::danger_red(), 0.22)).text_color(theme::white()))
                                            .cursor_pointer().flex().items_center().gap_1p5()
                                            .text_xs().font_weight(FontWeight::MEDIUM).text_color(theme::text_secondary()).whitespace_nowrap()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.core.block_track(
                                                    tid_block.clone(),
                                                    Some(block_label.clone()),
                                                );
                                                if !this.ui.settings.modules.blocked_tracks.iter().any(|id| id == &tid_block) {
                                                    this.ui.settings.modules.blocked_tracks.push(tid_block.clone());
                                                }
                                                cx.notify();
                                            }))
                                            .child(icon(Icon::Trash, 12.0, theme::danger_red())).child("В чёрный список"),
                                    )
                                }
                            }),
                    ),
            );
        }

        stats_section_card(
            Icon::Next,
            theme::danger_red(),
            "Чаще всего пропускаемые",
            Some(format!("{} треков", skipped.len())),
            self.lg_card_radius(10.0),
            is_lg,
            list,
        )
    }

    fn find_local_track(&self, track_id: &str) -> Option<noctune_api::Track> {
        if track_id.is_empty() {
            return None;
        }
        if let Some(tr) = self.stats_resolved_tracks.get(track_id) {
            return Some(tr.clone());
        }
        self.ui
            .liked_tracks
            .iter()
            .chain(self.ui.history_tracks.iter())
            .chain(self.ui.queue.iter())
            .chain(self.ui.offline_tracks.iter().map(|(tr, _)| tr))
            .find(|tr| tr.id == track_id)
            .cloned()
    }

    fn find_local_artist_id(&self, artist_name: &str) -> Option<String> {
        let target = artist_name.trim().to_lowercase();
        if target.is_empty() {
            return None;
        }
        if let Some(artist) = self
            .ui
            .liked_artists
            .iter()
            .find(|a| !a.id.is_empty() && a.name.trim().to_lowercase() == target)
        {
            return Some(artist.id.clone());
        }
        self.stats_resolved_tracks
            .values()
            .chain(self.ui.liked_tracks.iter())
            .chain(self.ui.history_tracks.iter())
            .flat_map(|t| t.artists.iter())
            .find(|a| !a.id.is_empty() && a.name.trim().to_lowercase() == target)
            .map(|a| a.id.clone())
    }

    fn play_or_search_stat_track(
        &mut self,
        track_id: &str,
        title: &str,
        artist: &str,
        from_skipped: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(clicked_track) = self.find_local_track(track_id) {
            let mut resolved_list: Vec<noctune_api::Track> = Vec::new();
            let mut clicked_pos: Option<usize> = None;
            if let Some(ref rep) = self.stats_report {
                let source = if from_skipped {
                    &rep.most_skipped[..]
                } else {
                    &rep.top_tracks[..]
                };
                for stat in source {
                    if let Some(tr) = self.find_local_track(&stat.track_id) {
                        if tr.id == clicked_track.id && clicked_pos.is_none() {
                            clicked_pos = Some(resolved_list.len());
                        }
                        if !resolved_list.iter().any(|existing| existing.id == tr.id) {
                            resolved_list.push(tr);
                        }
                    }
                }
            }
            if let Some(pos) = clicked_pos {
                self.play_list(resolved_list, pos, cx);
            } else {
                self.play_list(vec![clicked_track], 0, cx);
            }
        } else {
            let query = format!("{} {}", title.trim(), artist.trim()).trim().to_string();
            if !query.is_empty() {
                self.search_query = query;
                self.search_tab = SearchTab::All;
                self.navigate(Page::Search, cx);
                self.submit_search(cx);
            }
        }
    }
}
