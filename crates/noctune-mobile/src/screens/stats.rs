//! Listening Stats screen: high-contrast hero card, 24h chart, and preserved static `rank_*` rows.

use crate::runtime;
use crate::state::{MobileState, NavRoute, UiAction, render_snapshot};
use crate::theme::{ThemePalette, mix_hex, srgb};
use crate::widgets::{set_seg_active, tapped, tint_with_border};
use makepad_widgets::*;
use noctune_core::{ListeningStatsReport, PlayerCore};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.StatsPage = ScrollYView{
        visible: false
        width: Fill height: Fill
        flow: Down
        View{
            width: Fill height: Fit
            padding: Inset{left: 18 right: 18 top: 12 bottom: 32}
            flow: Down spacing: 14

            btn_stats_back := GlassPill{
                height: 48
                content.label.text: "Назад"
            }

            stats_heading := Label{
                width: Fill padding: 0 text: "Статистика"
                max_lines: 1 text_overflow: Ellipsis
                draw_text.color: #xfafafa
                draw_text.text_style: theme.font_bold{font_size: 31.0}
            }

            View{
                width: Fill height: 48
                flow: Right spacing: 5
                range_0 := SegBtn{ height: 48 idle.lbl.text: "7 дней" active.lbl.text: "7 дней" }
                range_1 := SegBtn{ height: 48 idle.lbl.text: "30 дней" active.lbl.text: "30 дней" }
                range_2 := SegBtn{ height: 48 idle.lbl.text: "Всё время" active.lbl.text: "Всё время" }
            }

            stats_hero_card := RoundedView{
                width: Fill height: Fit
                padding: Inset{left: 16 right: 16 top: 16 bottom: 16}
                draw_bg.color: #xffcc00
                draw_bg.border_radius: 8.0
                draw_bg.border_size: 1.0
                draw_bg.border_color: #xffe270
                flow: Down spacing: 10

                stats_hours := Label{
                    width: Fill padding: 0 text: "Загрузка…"
                    max_lines: 1 text_overflow: Ellipsis
                    draw_text.color: #x08080a
                    draw_text.text_style: theme.font_bold{font_size: 42.0}
                }
                stats_counts := Label{
                    width: Fill padding: 0 text: ""
                    max_lines: 3 text_overflow: Ellipsis
                    draw_text.color: #x121216
                    draw_text.text_style: theme.font_bold{font_size: 14.0}
                }
                stats_hour_chart := HourChart{}
                View{
                    width: Fill height: Fit flow: Right
                    stats_h00 := Label{ padding: 0 text: "00" draw_text.color: #x221d08 }
                    Filler{}
                    stats_h06 := Label{ padding: 0 text: "06" draw_text.color: #x221d08 }
                    Filler{}
                    stats_h12 := Label{ padding: 0 text: "12" draw_text.color: #x221d08 }
                    Filler{}
                    stats_h18 := Label{ padding: 0 text: "18" draw_text.color: #x221d08 }
                    Filler{}
                    stats_h23 := Label{ padding: 0 text: "23" draw_text.color: #x221d08 }
                }
                stats_details := Label{
                    width: Fill padding: 0 text: ""
                    max_lines: 3 text_overflow: Ellipsis
                    draw_text.color: #x2a2104
                    draw_text.text_style: theme.font_bold{font_size: 13.0}
                }
            }

            stats_rankings := View{
                visible: false width: Fill height: Fit
                flow: Down spacing: 14

                heading_tracks := Label{
                    width: Fill padding: 0 text: "Топ треков"
                    max_lines: 1 text_overflow: Ellipsis
                    draw_text.color: #xfafafa
                    draw_text.text_style: theme.font_bold{font_size: 19.0}
                }
                stats_card_tracks := RoundedView{
                    width: Fill height: Fit
                    padding: Inset{left: 16 right: 16 top: 16 bottom: 16}
                    draw_bg.color: #x161618
                    draw_bg.border_radius: 7.0
                    draw_bg.border_size: 1.0
                    draw_bg.border_color: #x22222c
                    flow: Down spacing: 10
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

                heading_artists := Label{
                    width: Fill padding: 0 text: "Топ артистов"
                    max_lines: 1 text_overflow: Ellipsis
                    draw_text.color: #xfafafa
                    draw_text.text_style: theme.font_bold{font_size: 19.0}
                }
                stats_card_artists := RoundedView{
                    width: Fill height: Fit
                    padding: Inset{left: 16 right: 16 top: 16 bottom: 16}
                    draw_bg.color: #x161618
                    draw_bg.border_radius: 7.0
                    draw_bg.border_size: 1.0
                    draw_bg.border_color: #x22222c
                    flow: Down spacing: 10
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

                heading_skips := Label{
                    width: Fill padding: 0 text: "Часто пропускаете"
                    max_lines: 1 text_overflow: Ellipsis
                    draw_text.color: #xfafafa
                    draw_text.text_style: theme.font_bold{font_size: 19.0}
                }
                stats_card_skips := RoundedView{
                    width: Fill height: Fit
                    padding: Inset{left: 16 right: 16 top: 16 bottom: 16}
                    draw_bg.color: #x161618
                    draw_bg.border_radius: 7.0
                    draw_bg.border_size: 1.0
                    draw_bg.border_color: #x22222c
                    flow: Down spacing: 10
                    rank_skips_0 := RankingRow{}
                    rank_skips_1 := RankingRow{}
                    rank_skips_2 := RankingRow{}
                    rank_skips_3 := RankingRow{}
                    rank_skips_4 := RankingRow{}
                    rank_skips_5 := RankingRow{}
                    rank_skips_6 := RankingRow{}
                    rank_skips_7 := RankingRow{}
                }

                heading_hours := Label{
                    width: Fill padding: 0 text: "По часам"
                    max_lines: 1 text_overflow: Ellipsis
                    draw_text.color: #xfafafa
                    draw_text.text_style: theme.font_bold{font_size: 19.0}
                }
                stats_card_hours := RoundedView{
                    width: Fill height: Fit
                    padding: Inset{left: 16 right: 16 top: 16 bottom: 16}
                    draw_bg.color: #x161618
                    draw_bg.border_radius: 7.0
                    draw_bg.border_size: 1.0
                    draw_bg.border_color: #x22222c
                    flow: Down spacing: 10
                    rank_hours_0 := Label{
                        width: Fill padding: 0 text: ""
                        max_lines: 2 text_overflow: Ellipsis
                        draw_text.color: #xf5f5f5
                        draw_text.text_style: theme.font_bold{font_size: 13.0}
                    }
                    rank_hours_1 := Label{
                        width: Fill padding: 0 text: ""
                        max_lines: 2 text_overflow: Ellipsis
                        draw_text.color: #xf5f5f5
                        draw_text.text_style: theme.font_bold{font_size: 13.0}
                    }
                    rank_hours_2 := Label{
                        width: Fill padding: 0 text: ""
                        max_lines: 2 text_overflow: Ellipsis
                        draw_text.color: #xf5f5f5
                        draw_text.text_style: theme.font_bold{font_size: 13.0}
                    }
                    rank_hours_3 := Label{
                        width: Fill padding: 0 text: ""
                        max_lines: 2 text_overflow: Ellipsis
                        draw_text.color: #xf5f5f5
                        draw_text.text_style: theme.font_bold{font_size: 13.0}
                    }
                    rank_hours_4 := Label{
                        width: Fill padding: 0 text: ""
                        max_lines: 2 text_overflow: Ellipsis
                        draw_text.color: #xf5f5f5
                        draw_text.text_style: theme.font_bold{font_size: 13.0}
                    }
                    rank_hours_5 := Label{
                        width: Fill padding: 0 text: ""
                        max_lines: 2 text_overflow: Ellipsis
                        draw_text.color: #xf5f5f5
                        draw_text.text_style: theme.font_bold{font_size: 13.0}
                    }
                    rank_hours_6 := Label{
                        width: Fill padding: 0 text: ""
                        max_lines: 2 text_overflow: Ellipsis
                        draw_text.color: #xf5f5f5
                        draw_text.text_style: theme.font_bold{font_size: 13.0}
                    }
                    rank_hours_7 := Label{
                        width: Fill padding: 0 text: ""
                        max_lines: 2 text_overflow: Ellipsis
                        draw_text.color: #xf5f5f5
                        draw_text.text_style: theme.font_bold{font_size: 13.0}
                    }
                }
            }

            btn_tracking := SubtleBtn{
                width: Fill height: 48
                content.label.text: "Сбор статистики"
            }
            stats_note := Label{
                width: Fill padding: 0 text: "Только на этом устройстве"
                max_lines: 1 text_overflow: Ellipsis
                draw_text.color: #x8e8e9a
                draw_text.text_style: theme.font_bold{font_size: 12.0}
            }
        }
    }
}

pub(crate) fn set_loading(ui: &WidgetRef, cx: &mut Cx, days: Option<i64>) {
    set_seg_active(ui, cx, ids!(range_0), days == Some(7));
    set_seg_active(ui, cx, ids!(range_1), days == Some(30));
    set_seg_active(ui, cx, ids!(range_2), days.is_none());
    ui.label(cx, ids!(stats_hours)).set_text(cx, "…");
    ui.label(cx, ids!(stats_counts))
        .set_text(cx, "Обновляем статистику…");
    ui.label(cx, ids!(stats_details)).set_text(cx, "");
    render_snapshot().write().hourly_counts = [0; 24];
    ui.view(cx, ids!(stats_rankings)).set_visible(cx, false);
    ui.widget(cx, ids!(stats_hour_chart)).redraw(cx);
}

pub(crate) fn render_report(ui: &WidgetRef, cx: &mut Cx, report: &ListeningStatsReport) {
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
    let counts = if report.total_plays == 0 && report.total_skips == 0 {
        "Пока нет прослушиваний за этот период".to_owned()
    } else {
        format!(
            "Прослушиваний: {}   ·   Пропусков: {}",
            report.total_plays, report.total_skips
        )
    };
    ui.label(cx, ids!(stats_counts)).set_text(cx, &counts);
    ui.label(cx, ids!(stats_details)).set_text(
        cx,
        &format!(
            "В среднем прослушано {}%   ·   {}",
            report.completion_pct, bpm
        ),
    );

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
                .map(|(j, n)| format!("{:02}ч  {}", 3 * i + j, n))
                .collect::<Vec<_>>()
                .join("    ·    ")
        })
        .collect::<Vec<_>>();

    let mut rows = |row_ids: &[&[LiveId]], values: &[(String, u32)]| {
        for (i, id) in row_ids.iter().enumerate() {
            let row = ui.view(cx, *id);
            row.set_visible(cx, i == 0 || i < values.len());
            if let Some((title, count)) = values.get(i) {
                row.label(cx, ids!(place))
                    .set_text(cx, &(i + 1).to_string());
                row.label(cx, ids!(caption)).set_text(cx, title);
                row.label(cx, ids!(count)).set_text(cx, &count.to_string());
            } else if i == 0 {
                row.label(cx, ids!(place)).set_text(cx, "");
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
    );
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
    );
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
    set_seg_active(ui, cx, ids!(range_0), state.stats_days == Some(7));
    set_seg_active(ui, cx, ids!(range_1), state.stats_days == Some(30));
    set_seg_active(ui, cx, ids!(range_2), state.stats_days.is_none());

    let tracking = core
        .map(|c| c.state.read().settings.modules.listening_stats)
        .unwrap_or(true);
    ui.label(cx, ids!(btn_tracking.label)).set_text(
        cx,
        if tracking {
            "Приостановить сбор статистики"
        } else {
            "Включить сбор статистики"
        },
    );
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_stats_back)),
        palette.bg_hover,
        palette.border_subtle,
    );
    ui.label(cx, ids!(btn_stats_back.label))
        .set_text_color(cx, palette.text_primary);

    for lbl_id in [
        ids!(stats_heading),
        ids!(heading_tracks),
        ids!(heading_artists),
        ids!(heading_skips),
        ids!(heading_hours),
    ] {
        ui.label(cx, lbl_id)
            .set_text_color(cx, palette.text_primary);
    }
    ui.label(cx, ids!(stats_note))
        .set_text_color(cx, palette.text_muted);

    let text_idle = srgb(0xb8b8c4);
    for seg_id in [ids!(range_0), ids!(range_1), ids!(range_2)] {
        let seg = ui.view(cx, seg_id);
        tint_with_border(
            cx,
            seg.widget(cx, ids!(idle)),
            palette.bg_card,
            palette.border_subtle,
        );
        seg.label(cx, ids!(idle.lbl)).set_text_color(cx, text_idle);
        tint_with_border(
            cx,
            seg.widget(cx, ids!(active)),
            palette.accent_surface,
            palette.accent_primary,
        );
        seg.label(cx, ids!(active.lbl))
            .set_text_color(cx, palette.text_primary);
    }

    tint_with_border(
        cx,
        ui.widget(cx, ids!(stats_hero_card)),
        palette.accent_primary,
        palette.accent_hover,
    );
    let hero_sub_ink = srgb(mix_hex(palette.on_accent_hex, palette.accent_hex, 0.14));
    ui.label(cx, ids!(stats_hours))
        .set_text_color(cx, palette.on_accent);
    ui.label(cx, ids!(stats_counts))
        .set_text_color(cx, palette.on_accent);
    ui.label(cx, ids!(stats_details))
        .set_text_color(cx, hero_sub_ink);
    for axis_id in [
        ids!(stats_h00),
        ids!(stats_h06),
        ids!(stats_h12),
        ids!(stats_h18),
        ids!(stats_h23),
    ] {
        ui.label(cx, axis_id).set_text_color(cx, hero_sub_ink);
    }
    ui.widget(cx, ids!(stats_hour_chart)).redraw(cx);

    for card_id in [
        ids!(stats_card_tracks),
        ids!(stats_card_artists),
        ids!(stats_card_skips),
        ids!(stats_card_hours),
    ] {
        tint_with_border(
            cx,
            ui.widget(cx, card_id),
            palette.bg_card,
            palette.border_subtle,
        );
    }

    for rank_id in [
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
    ] {
        let row = ui.view(cx, rank_id);
        row.label(cx, ids!(place))
            .set_text_color(cx, palette.text_muted);
        row.label(cx, ids!(caption))
            .set_text_color(cx, palette.text_primary);
        row.label(cx, ids!(count))
            .set_text_color(cx, palette.accent_primary);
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
            .set_text_color(cx, palette.text_primary);
    }

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_tracking)),
        palette.bg_hover,
        palette.border_subtle,
    );
    ui.label(cx, ids!(btn_tracking.label))
        .set_text_color(cx, palette.text_primary);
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
