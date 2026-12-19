//! Listening Stats screen (M13): matte 24h hero card, frameless rankings, and local tracking toggle.

#[path = "classic/stats.rs"]
pub(crate) mod classic;

use crate::runtime;
use crate::state::{render_snapshot, MobileState, NavRoute, UiAction};
use crate::theme::ThemePalette;
use crate::widgets::{set_seg_active, set_switch_visual, tapped, tint, tint_with_border};
use makepad_widgets::*;
use noctune_core::{ListeningStatsReport, PlayerCore};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.StatsPage = ScrollYView{
        visible: false
        width: Fill height: Fill
        flow: Down
        show_bg: true
        draw_bg.color: #x08080a

        View{
            width: Fill height: Fit
            padding: Inset{top: 8 bottom: 32}
            flow: Down spacing: 14

            View{
                width: Fill height: 52
                padding: Inset{left: 12 right: 24}
                flow: Right spacing: 4 align: Align{y: 0.5}

                btn_stats_back := HeaderIcon{
                    IconBack{}
                    press_pad.a11y_name: "Назад"
                }

                stats_heading := Label{
                    width: Fill padding: 0 text: "Статистика"
                    max_lines: 1 text_overflow: Ellipsis
                    draw_text.color: #xf3efe8
                    draw_text.text_style: theme.font_bold{font_size: 16.5}
                }
            }

            View{
                width: Fill height: 48
                padding: Inset{left: 24 right: 24}
                flow: Right spacing: 0
                range_0 := SegBtn{ height: 48 idle.lbl.text: "7 дней" active.lbl.text: "7 дней" }
                range_1 := SegBtn{ height: 48 idle.lbl.text: "30 дней" active.lbl.text: "30 дней" }
                range_2 := SegBtn{ height: 48 idle.lbl.text: "Всё время" active.lbl.text: "Всё время" }
            }

            stats_hero_card := RoundedView{
                width: Fill height: Fit
                margin: Inset{left: 24 right: 24}
                padding: Inset{left: 18 right: 18 top: 16 bottom: 16}
                draw_bg.color: #x111114
                draw_bg.border_radius: 8.0
                draw_bg.border_size: 0.0
                draw_bg.border_color: #x00000000
                flow: Down spacing: 8

                View{
                    width: Fill height: Fit flow: Right spacing: 0 align: Align{y: 0.5}
                    stats_hours := Label{
                        width: Fit padding: 0 text: "…"
                        max_lines: 1 text_overflow: Ellipsis
                        draw_text.color: #xf3efe8
                        draw_text.text_style: theme.font_code{font_size: 20.25}
                    }
                    Filler{}
                    stats_details_top := Label{
                        width: Fit padding: 0 text: ""
                        max_lines: 1 text_overflow: Ellipsis
                        align: Align{x: 1.0}
                        draw_text.color: #xff6b2c
                        draw_text.text_style: theme.font_code{font_size: 8.25}
                    }
                }

                stats_counts := Label{
                    width: Fill padding: 0 text: ""
                    max_lines: 2 text_overflow: Ellipsis
                    draw_text.color: #x9c9891
                    draw_text.text_style: theme.font_regular{font_size: 8.75}
                }

                stats_hour_chart := HourChart{ height: 64 }

                View{
                    width: Fill height: Fit flow: Right
                    stats_h00 := Label{ padding: 0 text: "00" draw_text.color: #x8a8680 draw_text.text_style: theme.font_code{font_size: 8.25} }
                    Filler{}
                    stats_h06 := Label{ padding: 0 text: "06" draw_text.color: #x8a8680 draw_text.text_style: theme.font_code{font_size: 8.25} }
                    Filler{}
                    stats_h12 := Label{ padding: 0 text: "12" draw_text.color: #x8a8680 draw_text.text_style: theme.font_code{font_size: 8.25} }
                    Filler{}
                    stats_h18 := Label{ padding: 0 text: "18" draw_text.color: #x8a8680 draw_text.text_style: theme.font_code{font_size: 8.25} }
                    Filler{}
                    stats_h23 := Label{ padding: 0 text: "23" draw_text.color: #x8a8680 draw_text.text_style: theme.font_code{font_size: 8.25} }
                }
            }

            stats_rankings := View{
                visible: false width: Fill height: Fit
                padding: Inset{left: 24 right: 24}
                flow: Down spacing: 4

                heading_tracks := SectionTitle{ text: "ТОП ТРЕКОВ" }
                stats_card_tracks := View{
                    width: Fill height: Fit
                    flow: Down spacing: 0
                    rank_tracks_0 := RankingRow{}
                    rank_tracks_1 := RankingRow{}
                    rank_tracks_2 := RankingRow{}
                    rank_tracks_3 := RankingRow{}
                    rank_tracks_4 := RankingRow{}
                    rank_tracks_5 := RankingRow{}
                    rank_tracks_6 := RankingRow{}
                    rank_tracks_7 := RankingRow{}
                    rank_tracks_8 := RankingRow{}
                    rank_tracks_9 := RankingRow{}
                }

                heading_artists := SectionTitle{ text: "ТОП АРТИСТОВ" }
                stats_card_artists := View{
                    width: Fill height: Fit
                    flow: Down spacing: 0
                    rank_artists_0 := RankingRow{}
                    rank_artists_1 := RankingRow{}
                    rank_artists_2 := RankingRow{}
                    rank_artists_3 := RankingRow{}
                    rank_artists_4 := RankingRow{}
                    rank_artists_5 := RankingRow{}
                    rank_artists_6 := RankingRow{}
                    rank_artists_7 := RankingRow{}
                    rank_artists_8 := RankingRow{}
                    rank_artists_9 := RankingRow{}
                }

                heading_skips := SectionTitle{ visible: false text: "ЧАСТО ПРОПУСКАЕТЕ" }
                stats_card_skips := View{
                    visible: false
                    width: Fill height: Fit
                    flow: Down spacing: 0
                    rank_skips_0 := RankingRow{}
                    rank_skips_1 := RankingRow{}
                    rank_skips_2 := RankingRow{}
                    rank_skips_3 := RankingRow{}
                    rank_skips_4 := RankingRow{}
                    rank_skips_5 := RankingRow{}
                    rank_skips_6 := RankingRow{}
                    rank_skips_7 := RankingRow{}
                }

                heading_hours := SectionTitle{ visible: false text: "ПО ЧАСАМ" }
                stats_card_hours := View{
                    visible: false
                    width: Fill height: Fit
                    flow: Down spacing: 4
                    rank_hours_0 := Label{
                        width: Fill padding: Inset{top: 3 bottom: 3} text: ""
                        max_lines: 2 text_overflow: Ellipsis
                        draw_text.color: #x9c9891
                        draw_text.text_style: theme.font_code{font_size: 8.25}
                    }
                    rank_hours_1 := Label{
                        width: Fill padding: Inset{top: 3 bottom: 3} text: ""
                        max_lines: 2 text_overflow: Ellipsis
                        draw_text.color: #x9c9891
                        draw_text.text_style: theme.font_code{font_size: 8.25}
                    }
                    rank_hours_2 := Label{
                        width: Fill padding: Inset{top: 3 bottom: 3} text: ""
                        max_lines: 2 text_overflow: Ellipsis
                        draw_text.color: #x9c9891
                        draw_text.text_style: theme.font_code{font_size: 8.25}
                    }
                    rank_hours_3 := Label{
                        width: Fill padding: Inset{top: 3 bottom: 3} text: ""
                        max_lines: 2 text_overflow: Ellipsis
                        draw_text.color: #x9c9891
                        draw_text.text_style: theme.font_code{font_size: 8.25}
                    }
                    rank_hours_4 := Label{
                        width: Fill padding: Inset{top: 3 bottom: 3} text: ""
                        max_lines: 2 text_overflow: Ellipsis
                        draw_text.color: #x9c9891
                        draw_text.text_style: theme.font_code{font_size: 8.25}
                    }
                    rank_hours_5 := Label{
                        width: Fill padding: Inset{top: 3 bottom: 3} text: ""
                        max_lines: 2 text_overflow: Ellipsis
                        draw_text.color: #x9c9891
                        draw_text.text_style: theme.font_code{font_size: 8.25}
                    }
                    rank_hours_6 := Label{
                        width: Fill padding: Inset{top: 3 bottom: 3} text: ""
                        max_lines: 2 text_overflow: Ellipsis
                        draw_text.color: #x9c9891
                        draw_text.text_style: theme.font_code{font_size: 8.25}
                    }
                    rank_hours_7 := Label{
                        width: Fill padding: Inset{top: 3 bottom: 3} text: ""
                        max_lines: 2 text_overflow: Ellipsis
                        draw_text.color: #x9c9891
                        draw_text.text_style: theme.font_code{font_size: 8.25}
                    }
                }
            }

            stats_bottom_div := SolidView{
                width: Fill height: 1
                margin: Inset{left: 24 right: 24 top: 4}
                draw_bg.color: #xffffff1c
            }

            View{
                width: Fill height: Fit
                padding: Inset{left: 24 right: 24}
                btn_tracking := TogglePreference{
                    pref_col.row.title_col.name.text: "Сбор статистики"
                    pref_col.row.title_col.sub.visible: true
                    pref_col.row.title_col.sub.text: "Только на этом устройстве"
                    pref_col.pref_div.visible: false
                    press_pad.a11y_name: "Сбор статистики"
                }
            }
        }
    }
}

pub(crate) fn set_loading(ui: &WidgetRef, cx: &mut Cx, days: Option<i64>) {
    if crate::screens::is_classic(ui, cx) {
        classic::set_loading(ui, cx, days);
        return;
    }
    set_seg_active(ui, cx, ids!(range_0), days == Some(7));
    set_seg_active(ui, cx, ids!(range_1), days == Some(30));
    set_seg_active(ui, cx, ids!(range_2), days.is_none());
    ui.label(cx, ids!(stats_hours)).set_text(cx, "…");
    ui.label(cx, ids!(stats_counts))
        .set_text(cx, "Обновляем статистику…");
    ui.label(cx, ids!(stats_details_top)).set_text(cx, "");
    render_snapshot().write().hourly_counts = [0; 24];
    ui.view(cx, ids!(stats_rankings)).set_visible(cx, false);
    ui.widget(cx, ids!(stats_hour_chart)).redraw(cx);
}

pub(crate) fn render_report(ui: &WidgetRef, cx: &mut Cx, report: &ListeningStatsReport) {
    if crate::screens::is_classic(ui, cx) {
        classic::render_report(ui, cx, report);
        return;
    }
    let palette = render_snapshot().read().palette;
    ui.view(cx, ids!(stats_rankings)).set_visible(cx, true);
    render_snapshot().write().hourly_counts = report.hourly_plays;
    ui.widget(cx, ids!(stats_hour_chart)).redraw(cx);

    let bpm = report
        .avg_bpm
        .map(|v| format!("{v:.0} BPM"))
        .unwrap_or_else(|| "BPM —".into());
    ui.label(cx, ids!(stats_hours)).set_text(
        cx,
        &format!("{:.1} ч", report.total_hours).replace('.', ","),
    );
    ui.label(cx, ids!(stats_details_top))
        .set_text(cx, &format!("{bpm} · {}%", report.completion_pct));

    let counts = if report.total_plays == 0 && report.total_skips == 0 {
        "Пока нет прослушиваний за этот период".to_owned()
    } else {
        format!(
            "Прослушиваний: {} · Пропусков: {}",
            report.total_plays, report.total_skips
        )
    };
    ui.label(cx, ids!(stats_counts)).set_text(cx, &counts);

    let tracks = report
        .top_tracks
        .iter()
        .map(|t| (format!("{} — {}", t.title, t.artist), t.plays))
        .collect::<Vec<_>>();
    let artists = report
        .top_artists
        .iter()
        .map(|a| (a.artist.clone(), a.plays))
        .collect::<Vec<_>>();
    let skips = report
        .most_skipped
        .iter()
        .map(|t| (format!("{} — {}", t.title, t.artist), t.plays))
        .collect::<Vec<_>>();
    let hours = report
        .hourly_plays
        .chunks_exact(3)
        .enumerate()
        .map(|(i, chunk)| {
            chunk
                .iter()
                .enumerate()
                .map(|(j, n)| format!("{:02}ч {:>3}", 3 * i + j, n))
                .collect::<Vec<_>>()
                .join("  ·  ")
        })
        .collect::<Vec<_>>();

    let mut rows = |row_ids: &[&[LiveId]], values: &[(String, u32)], show_empty_placeholder: bool| {
        let visible_count = if values.is_empty() && show_empty_placeholder {
            1
        } else {
            values.len().min(row_ids.len())
        };
        for (i, id) in row_ids.iter().enumerate() {
            let row = ui.view(cx, *id);
            let vis = i < visible_count;
            row.set_visible(cx, vis);
            if !vis {
                continue;
            }
            row.view(cx, ids!(row_div))
                .set_visible(cx, i + 1 < visible_count);
            let place_lbl = row.label(cx, ids!(place));
            if let Some((title, count)) = values.get(i) {
                place_lbl.set_text(cx, &format!("{:02}", i + 1));
                place_lbl.set_text_color(
                    cx,
                    if i == 0 {
                        palette.accent_primary
                    } else {
                        palette.text_muted
                    },
                );
                row.label(cx, ids!(caption)).set_text(cx, title);
                row.label(cx, ids!(count)).set_text(cx, &count.to_string());
            } else if i == 0 {
                place_lbl.set_text(cx, "");
                row.label(cx, ids!(caption)).set_text(cx, "Пока нет данных");
                row.label(cx, ids!(count)).set_text(cx, "");
            }
        }
    };

    rows(
        &[
            ids!(rank_tracks_0),
            ids!(rank_tracks_1),
            ids!(rank_tracks_2),
            ids!(rank_tracks_3),
            ids!(rank_tracks_4),
            ids!(rank_tracks_5),
            ids!(rank_tracks_6),
            ids!(rank_tracks_7),
            ids!(rank_tracks_8),
            ids!(rank_tracks_9),
        ],
        &tracks,
        true,
    );
    rows(
        &[
            ids!(rank_artists_0),
            ids!(rank_artists_1),
            ids!(rank_artists_2),
            ids!(rank_artists_3),
            ids!(rank_artists_4),
            ids!(rank_artists_5),
            ids!(rank_artists_6),
            ids!(rank_artists_7),
            ids!(rank_artists_8),
            ids!(rank_artists_9),
        ],
        &artists,
        true,
    );

    let has_skips = !skips.is_empty();
    rows(
        &[
            ids!(rank_skips_0),
            ids!(rank_skips_1),
            ids!(rank_skips_2),
            ids!(rank_skips_3),
            ids!(rank_skips_4),
            ids!(rank_skips_5),
            ids!(rank_skips_6),
            ids!(rank_skips_7),
        ],
        &skips,
        false,
    );
    ui.label(cx, ids!(heading_skips)).set_visible(cx, has_skips);
    ui.view(cx, ids!(stats_card_skips)).set_visible(cx, has_skips);

    let has_hours = report.hourly_plays.iter().any(|&c| c > 0);
    ui.label(cx, ids!(heading_hours)).set_visible(cx, has_hours);
    ui.view(cx, ids!(stats_card_hours)).set_visible(cx, has_hours);
    let hour_labels = [
        ids!(rank_hours_0),
        ids!(rank_hours_1),
        ids!(rank_hours_2),
        ids!(rank_hours_3),
        ids!(rank_hours_4),
        ids!(rank_hours_5),
        ids!(rank_hours_6),
        ids!(rank_hours_7),
    ];
    for (id, value) in hour_labels.into_iter().zip(hours) {
        ui.label(cx, id).set_text(cx, &value);
    }
}

pub(crate) fn sync(ui: &WidgetRef, cx: &mut Cx, state: &MobileState, core: Option<&PlayerCore>) {
    if state.interface == crate::state::MobileInterface::Classic {
        classic::sync(ui, cx, state, core);
        return;
    }
    set_seg_active(ui, cx, ids!(range_0), state.stats_days == Some(7));
    set_seg_active(ui, cx, ids!(range_1), state.stats_days == Some(30));
    set_seg_active(ui, cx, ids!(range_2), state.stats_days.is_none());

    let tracking = core
        .map(|c| c.state.read().settings.modules.listening_stats)
        .unwrap_or(true);
    set_switch_visual(ui, cx, ids!(btn_tracking), tracking);
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    if crate::screens::is_classic(ui, cx) {
        classic::apply_palette(ui, cx, palette);
        return;
    }
    tint(cx, ui.widget(cx, ids!(page_stats)), palette.bg_outer);
    ui.label(cx, ids!(stats_heading))
        .set_text_color(cx, palette.ivory);
    for lbl_id in [
        ids!(heading_tracks),
        ids!(heading_artists),
        ids!(heading_skips),
        ids!(heading_hours),
    ] {
        ui.label(cx, lbl_id)
            .set_text_color(cx, palette.text_muted);
    }

    for seg_id in [ids!(range_0), ids!(range_1), ids!(range_2)] {
        let seg = ui.view(cx, seg_id);
        tint_with_border(cx, seg.widget(cx, ids!(idle)), Vec4f::default(), Vec4f::default());
        seg.label(cx, ids!(idle.lbl))
            .set_text_color(cx, palette.text_muted);
        tint(cx, seg.widget(cx, ids!(idle.base_line)), palette.hairline);

        tint_with_border(
            cx,
            seg.widget(cx, ids!(active)),
            Vec4f::default(),
            Vec4f::default(),
        );
        seg.label(cx, ids!(active.lbl))
            .set_text_color(cx, palette.ivory);
        tint(cx, seg.widget(cx, ids!(active.base_line)), palette.hairline);
        tint(
            cx,
            seg.widget(cx, ids!(active.indicator)),
            palette.accent_primary,
        );
    }

    tint_with_border(
        cx,
        ui.widget(cx, ids!(stats_hero_card)),
        palette.bg_card,
        Vec4f::default(),
    );
    ui.label(cx, ids!(stats_hours))
        .set_text_color(cx, palette.ivory);
    ui.label(cx, ids!(stats_counts))
        .set_text_color(cx, palette.text_secondary);
    ui.label(cx, ids!(stats_details_top))
        .set_text_color(cx, palette.accent_primary);
    for axis_id in [
        ids!(stats_h00),
        ids!(stats_h06),
        ids!(stats_h12),
        ids!(stats_h18),
        ids!(stats_h23),
    ] {
        ui.label(cx, axis_id)
            .set_text_color(cx, palette.text_muted);
    }
    ui.widget(cx, ids!(stats_hour_chart)).redraw(cx);

    for card_id in [
        ids!(stats_card_tracks),
        ids!(stats_card_artists),
        ids!(stats_card_skips),
        ids!(stats_card_hours),
    ] {
        let _ = ui.widget(cx, card_id);
    }

    for (idx, rank_id) in [
        ids!(rank_tracks_0),
        ids!(rank_tracks_1),
        ids!(rank_tracks_2),
        ids!(rank_tracks_3),
        ids!(rank_tracks_4),
        ids!(rank_tracks_5),
        ids!(rank_tracks_6),
        ids!(rank_tracks_7),
        ids!(rank_tracks_8),
        ids!(rank_tracks_9),
        ids!(rank_artists_0),
        ids!(rank_artists_1),
        ids!(rank_artists_2),
        ids!(rank_artists_3),
        ids!(rank_artists_4),
        ids!(rank_artists_5),
        ids!(rank_artists_6),
        ids!(rank_artists_7),
        ids!(rank_artists_8),
        ids!(rank_artists_9),
        ids!(rank_skips_0),
        ids!(rank_skips_1),
        ids!(rank_skips_2),
        ids!(rank_skips_3),
        ids!(rank_skips_4),
        ids!(rank_skips_5),
        ids!(rank_skips_6),
        ids!(rank_skips_7),
    ]
    .into_iter()
    .enumerate()
    {
        let row = ui.view(cx, rank_id);
        let is_first = matches!(idx, 0 | 10 | 20);
        row.label(cx, ids!(place)).set_text_color(
            cx,
            if is_first {
                palette.accent_primary
            } else {
                palette.text_muted
            },
        );
        row.label(cx, ids!(caption))
            .set_text_color(cx, palette.ivory);
        row.label(cx, ids!(count))
            .set_text_color(cx, palette.text_secondary);
    }

    for hour_id in [
        ids!(rank_hours_0),
        ids!(rank_hours_1),
        ids!(rank_hours_2),
        ids!(rank_hours_3),
        ids!(rank_hours_4),
        ids!(rank_hours_5),
        ids!(rank_hours_6),
        ids!(rank_hours_7),
    ] {
        ui.label(cx, hour_id)
            .set_text_color(cx, palette.text_secondary);
    }

    tint(cx, ui.widget(cx, ids!(stats_bottom_div)), palette.hairline_hi);
    crate::screens::apply_switch_palette(ui, cx, ids!(btn_tracking), palette);
    let track_row = ui.widget(cx, ids!(btn_tracking));
    track_row
        .label(cx, ids!(pref_col.row.title_col.name))
        .set_text_color(cx, palette.ivory);
    track_row
        .label(cx, ids!(pref_col.row.title_col.sub))
        .set_text_color(cx, palette.text_secondary);
}

pub(crate) fn handle_actions(
    ui: &WidgetRef,
    cx: &mut Cx,
    actions: &Actions,
    _state: &mut MobileState,
) -> Vec<UiAction> {
    let mut out = Vec::new();

    if tapped(ui.widget(cx, ids!(btn_stats_back)), actions, cx) {
        out.push(UiAction::Navigate(NavRoute::Home));
        return out;
    }

    for (id, days) in [
        (ids!(range_0), Some(7)),
        (ids!(range_1), Some(30)),
        (ids!(range_2), None),
    ] {
        if tapped(ui.widget(cx, id), actions, cx) {
            out.push(UiAction::RequestStats(days));
            return out;
        }
    }

    if tapped(ui.widget(cx, ids!(btn_tracking)), actions, cx) {
        if let Some(core) = runtime::get_core() {
            core.mutate_modules(|m| m.listening_stats = !m.listening_stats);
            out.push(UiAction::SyncUi);
        }
    }

    out
}
