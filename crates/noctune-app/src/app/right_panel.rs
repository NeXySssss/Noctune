use super::liquid_glass_views::lg_secondary_ink;
use super::types::*;
use super::NoctuneApp;
use crate::icons::{icon, Icon};
use crate::theme::{self, format_mmss};
use crate::widgets::{
    bar_slider, eq_bars, macos_toggle, soft_card_shadow,
};
use gpui::{
    div, prelude::*, px, relative, rgb, rgba,
    Context, FontWeight, MouseButton, SharedString,
};
use noctune_audio::{DjSetMode, DjTransitionStyle, EqSettings, EQ_BANDS_HZ, EQ_BAND_LABELS};
use noctune_cache::RepeatMode;
use noctune_core::TrackPlaceholderExt;

thread_local! {
    static DJ_SETTINGS_OPEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

const QUEUE_BPM_COL_W: f32 = 30.0;
const QUEUE_CAMELOT_COL_W: f32 = 24.0;
const QUEUE_CAMELOT_GAP_W: f32 = 4.0;
const QUEUE_BPM_TO_TRAILING_GAP_W: f32 = 6.0;
const QUEUE_TRAILING_SLOT_W: f32 = 22.0;
const QUEUE_ROW_PX_W: f32 = 6.0; // matches `.px_1p5()` (0.375rem = 6px * ui_scale)
const QUEUE_REORD_GAP_W: f32 = 4.0;
const MAX_QUEUE_REM_SECS: f64 = 365.0 * 86_400.0;

fn format_deck_summary(
    cur_dj: Option<&noctune_audio::TrackDjAnalysis>,
    next_dj: Option<&noctune_audio::TrackDjAnalysis>,
) -> String {
    let valid = |a: &noctune_audio::TrackDjAnalysis| {
        a.bpm.is_finite() && a.bpm > 0.0 && a.bpm.round() >= 1.0
    };
    match (cur_dj.filter(|a| valid(a)), next_dj.filter(|b| valid(b))) {
        (Some(a), Some(b)) => format!(
            "{:.0} BPM {}  →  {:.0} BPM {}",
            a.bpm, a.camelot, b.bpm, b.camelot
        ),
        (Some(a), None) => format!("Сейчас: {:.0} BPM {}", a.bpm, a.camelot),
        (None, Some(b)) => format!("Далее: {:.0} BPM {}", b.bpm, b.camelot),
        (None, None) => "Плавное сведение с разделением вокала".to_string(),
    }
}

fn format_queue_remaining_and_finish(
    cur_rem: f64,
    upcoming_secs: f64,
    playback_speed: f32,
    now: chrono::DateTime<chrono::Local>,
) -> Option<(String, String)> {
    let cur = if cur_rem.is_finite() && cur_rem > 0.0 {
        cur_rem.min(MAX_QUEUE_REM_SECS)
    } else {
        0.0
    };
    let up = if upcoming_secs.is_finite() && upcoming_secs > 0.0 {
        upcoming_secs.min(MAX_QUEUE_REM_SECS)
    } else {
        0.0
    };
    let speed = if playback_speed.is_finite() && playback_speed > 0.0 {
        (playback_speed as f64).max(0.5)
    } else {
        1.0
    };
    let raw_rem = (cur + up) / speed;
    if !raw_rem.is_finite() || raw_rem < 0.0 {
        return None;
    }
    let rem_secs = raw_rem.min(MAX_QUEUE_REM_SECS);
    let total_secs = rem_secs.round() as u64;
    let total_secs_i64 = i64::try_from(total_secs).ok()?;
    let delta = chrono::Duration::try_seconds(total_secs_i64)?;
    let finish_dt = now.checked_add_signed(delta)?;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    let dur_text = if hours > 0 {
        format!("{hours} ч {mins:02} мин")
    } else if mins > 0 {
        format!("{mins} мин {secs:02} с")
    } else {
        format!("{secs} с")
    };
    let finish_at = finish_dt.format("%H:%M").to_string();
    Some((dur_text, finish_at))
}

fn estimate_queue_header_height(
    dj_on: bool,
    dj_settings_open: bool,
    has_neural_status: bool,
    has_dj_mixing_bar: bool,
    has_queue_time: bool,
    panel_w: f32,
    scale: f32,
) -> f32 {
    let s = if scale.is_finite() && scale > 0.1 {
        scale
    } else {
        1.0
    };
    let mut h = if dj_on && dj_settings_open {
        355.0
    } else if dj_on {
        200.0
    } else {
        145.0
    };
    if has_neural_status {
        h += 26.0;
    }
    if has_dj_mixing_bar {
        h += 12.0;
    }
    if has_queue_time {
        h += 20.0;
    }
    if panel_w.is_finite() && panel_w > 0.0 && panel_w < 360.0 * s {
        h += 30.0;
    }
    h * s
}

fn queue_virtual_window(
    q_total: usize,
    scroll_y: f32,
    header_est: f32,
    vp_h: f32,
    q_row_h: f32,
    overscan: usize,
) -> (usize, usize) {
    if q_total == 0 {
        return (0, 0);
    }
    let row_h = if q_row_h.is_finite() && q_row_h >= 1.0 {
        q_row_h
    } else {
        54.0
    };
    let safe_vp = if vp_h.is_finite() && vp_h > 0.0 {
        vp_h
    } else {
        700.0
    };
    let safe_scroll = if scroll_y.is_finite() && scroll_y > 0.0 {
        scroll_y
    } else {
        0.0
    };
    let safe_header = if header_est.is_finite() && header_est > 0.0 {
        header_est
    } else {
        0.0
    };
    let max_list_scroll = (q_total as f32 * row_h - safe_vp).max(0.0);
    let list_scroll = (safe_scroll - safe_header).max(0.0).min(max_list_scroll);
    let q_start = ((list_scroll / row_h).floor() as usize)
        .saturating_sub(overscan)
        .min(q_total);
    let q_vis = ((safe_vp / row_h).ceil() as usize)
        .saturating_add(overscan.saturating_mul(2))
        .saturating_add(4);
    let q_end = q_start.saturating_add(q_vis).min(q_total);
    (q_start, q_end)
}

fn compute_eq_group_delta(gains: &[f32], start: usize, end: usize, target_db: f32) -> Option<f32> {
    if !target_db.is_finite() || start >= end || end > gains.len() {
        return None;
    }
    let slice = &gains[start..end];
    let mut sum = 0.0f32;
    let mut min_g = f32::INFINITY;
    let mut max_g = f32::NEG_INFINITY;
    for &g in slice {
        let safe = if g.is_finite() { g.clamp(-12.0, 12.0) } else { 0.0 };
        sum += safe;
        min_g = min_g.min(safe);
        max_g = max_g.max(safe);
    }
    let live_avg = sum / slice.len() as f32;
    let min_delta = -12.0 - min_g;
    let max_delta = (12.0 - max_g).max(min_delta);
    Some((target_db - live_avg).clamp(min_delta, max_delta))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct QueueDjCells {
    bpm: String,
    camelot: Option<String>,
}

fn parse_queue_dj_cells(bpm: f32, camelot: &str) -> Option<QueueDjCells> {
    if !bpm.is_finite() || bpm <= 0.0 {
        return None;
    }
    let bpm_int = bpm.round() as u32;
    if bpm_int == 0 {
        return None;
    }
    let cam = camelot.trim();
    Some(QueueDjCells {
        bpm: bpm_int.to_string(),
        camelot: (!cam.is_empty()).then(|| cam.to_string()),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct QueueDjColumns {
    show_bpm: bool,
    show_camelot: bool,
}

impl QueueDjColumns {
    fn from_queue(
        queue: &[noctune_api::Track],
        analyses: &std::collections::HashMap<String, noctune_audio::TrackDjAnalysis>,
    ) -> Self {
        let mut show_bpm = false;
        let mut show_camelot = false;
        for tr in queue {
            if let Some(a) = analyses.get(&tr.id)
                && let Some(cells) = parse_queue_dj_cells(a.bpm, &a.camelot)
            {
                show_bpm = true;
                if cells.camelot.is_some() {
                    show_camelot = true;
                    break;
                }
            }
        }
        Self {
            show_bpm,
            show_camelot,
        }
    }

    /// Total unscaled width of the fixed right cluster (`BPM [+ Camelot] + trailing slot`).
    fn right_cluster_width(self) -> f32 {
        let mut w = QUEUE_TRAILING_SLOT_W;
        if self.show_bpm {
            w += QUEUE_BPM_COL_W + QUEUE_BPM_TO_TRAILING_GAP_W;
            if self.show_camelot {
                w += QUEUE_CAMELOT_GAP_W + QUEUE_CAMELOT_COL_W;
            }
        }
        w
    }

    /// Unscaled right offset (inside `qrow_{i}`'s padding box) where the floating hover
    /// `↑`/`↓` pill docks cleanly to the left of `right_cluster`.
    fn reorder_overlay_right_offset(self) -> f32 {
        QUEUE_ROW_PX_W + self.right_cluster_width() + QUEUE_REORD_GAP_W
    }
}

impl NoctuneApp {
    // ─────────────────────────── Right Island (Spotify Now Playing / Queue / Lyrics / EQ) ───────────────────────────

    pub(super) fn render_right_island(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mode = self.layout_mode();
        let effective_tab = if mode != noctune_cache::LayoutMode::MobileHub
            && matches!(self.right_tab, RightTab::Library | RightTab::Menu)
        {
            RightTab::NowPlaying
        } else {
            self.right_tab
        };
        let header = self.render_right_panel_header(effective_tab, mode, cx);
        let body = self.render_right_panel_body(effective_tab, mode, cx);

        let slide = theme::smoothstep(self.right_width_anim);
        let (_, _, width) = self.effective_pane_widths();

        let show_mini_player = matches!(
            mode,
            noctune_cache::LayoutMode::RightPlayer | noctune_cache::LayoutMode::MobileHub
        ) && effective_tab != RightTab::NowPlaying;
        let show_mobile_tabs = mode == noctune_cache::LayoutMode::MobileHub;

        let snow = self.snow_visible;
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
                    .when_some(header, |d, h| d.child(h))
                    .child(body)
                    .when(show_mini_player, |d| {
                        d.child(self.render_mobile_mini_player(cx))
                    })
                    .when(show_mobile_tabs, |d| {
                        d.child(self.render_mobile_bottom_tabs(cx))
                    }),
            )
            .when(snow && slide > 0.15, |d| {
                d.child(crate::snow::render_snow_cap(71, 8.5, 10.0))
            })
    }

    pub(super) fn render_right_panel_header(
        &self,
        effective_tab: RightTab,
        mode: noctune_cache::LayoutMode,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let tab_btn = |id: &'static str, label: &'static str, t: RightTab, seg: bool, cx: &mut Context<Self>| {
            let active = effective_tab == t;
            div()
                .id(id)
                .when(seg, |d| d.flex_1().min_w_0().px_1().h(self.spx(28.)).rounded(px(7.)))
                .when(!seg, |d| d.px_2p5().py_1().rounded_full())
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .bg(if active {
                    theme::white()
                } else if seg {
                    rgba(0x00000000).into()
                } else {
                    theme::bg_chip()
                })
                .text_color(if active {
                    theme::text_dark()
                } else {
                    theme::text_secondary()
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.switch_right_tab(t, cx);
                }))
                .child(div().min_w_0().max_w_full().truncate().child(label))
        };

        match mode {
            noctune_cache::LayoutMode::Classic => Some(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_4()
                    .pt_4()
                    .pb_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .child(tab_btn("rt_np", "Трек", RightTab::NowPlaying, false, cx))
                            .child(tab_btn("rt_q", "Очередь", RightTab::Queue, false, cx))
                            .child(tab_btn("rt_l", "Текст", RightTab::Lyrics, false, cx))
                            .child(tab_btn("rt_eq", "EQ", RightTab::Eq, false, cx)),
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
                            .child(icon(Icon::Close, self.s(14.0), theme::text_secondary())),
                    ),
            ),
            noctune_cache::LayoutMode::LiquidGlass => {
                let glass_tab = |id: &'static str, label: &'static str, t: RightTab, cx: &mut Context<Self>| {
                    let active = effective_tab == t;
                    div()
                        .id(id)
                        .flex_1()
                        .min_w_0()
                        .h(self.spx(28.))
                        .px_1p5()
                        .rounded(px(11.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_xs()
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
                        .hover(move |s| {
                            if active {
                                s.bg(theme::white())
                            } else {
                                s.bg(rgba(0xffffff14)).text_color(theme::white())
                            }
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.switch_right_tab(t, cx);
                        }))
                        .child(div().min_w_0().max_w_full().truncate().child(label))
                };
                Some(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .px_3()
                        .pt_3()
                        .pb_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .p(px(3.))
                                .rounded(px(14.))
                                .bg(rgba(0x00000038))
                                .flex()
                                .items_center()
                                .gap_0p5()
                                .child(glass_tab("rt_np", "Сейчас", RightTab::NowPlaying, cx))
                                .child(glass_tab("rt_q", "Очередь", RightTab::Queue, cx))
                                .child(glass_tab("rt_l", "Текст", RightTab::Lyrics, cx))
                                .child(glass_tab("rt_eq", "EQ", RightTab::Eq, cx)),
                        )
                        .child(
                            div()
                                .id("rt_close")
                                .size(self.spx(28.))
                                .flex_shrink_0()
                                .rounded_full()
                                .bg(rgba(0xffffff12))
                                .hover(|s| s.bg(rgba(0xffffff22)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.right_open = false;
                                    cx.notify();
                                }))
                                .child(icon(Icon::Close, self.s(13.0), theme::text_secondary())),
                        ),
                )
            }
            noctune_cache::LayoutMode::RightPlayer => Some(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .pt_3()
                    .pb_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .p(px(3.))
                            .rounded(px(9.))
                            .bg(theme::bg_recessed())
                            .border_1()
                            .border_color(theme::hairline())
                            .flex()
                            .items_center()
                            .gap_0p5()
                            .child(tab_btn("rt_np", "Плеер", RightTab::NowPlaying, true, cx))
                            .child(tab_btn("rt_q", "Очередь", RightTab::Queue, true, cx))
                            .child(tab_btn("rt_l", "Текст", RightTab::Lyrics, true, cx))
                            .child(tab_btn("rt_eq", "EQ", RightTab::Eq, true, cx)),
                    ),
            ),
            noctune_cache::LayoutMode::MobileHub => match self.right_tab {
                RightTab::Menu | RightTab::Library | RightTab::NowPlaying => None,
                RightTab::Queue => Some(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .px_4()
                        .pt_4()
                        .pb_2()
                        .child(
                            div()
                                .text_base()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::white())
                                .child("Очередь"),
                        ),
                ),
                RightTab::Lyrics | RightTab::Eq => Some(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .px_3()
                        .pt_3()
                        .pb_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .p(px(3.))
                                .rounded(px(9.))
                                .bg(theme::bg_recessed())
                                .border_1()
                                .border_color(theme::hairline())
                                .flex()
                                .items_center()
                                .gap_0p5()
                                .child(tab_btn("rt_l", "Текст", RightTab::Lyrics, true, cx))
                                .child(tab_btn("rt_eq", "Эквалайзер", RightTab::Eq, true, cx)),
                        ),
                ),
            },
        }
    }

    pub(super) fn render_right_panel_body(
        &self,
        effective_tab: RightTab,
        mode: noctune_cache::LayoutMode,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let muted_ink = if self.is_liquid_glass() {
            lg_secondary_ink()
        } else {
            theme::text_muted()
        };
        let is_jam_guest = self.ui.jam.role == noctune_core::JamRole::Guest;

        let content: gpui::Div = match effective_tab {
            RightTab::Menu => self.render_mobile_menu_tab(cx),
            RightTab::Library => div(),
            RightTab::NowPlaying => {
                let speed_pitch_card = if self.ui.settings.modules.speed_pitch {
                    let cur_speed = if self.ui.playback_speed > 0.0 {
                        self.ui.playback_speed
                    } else {
                        1.0
                    };
                    let cur_pitch = self.ui.pitch_semitones;
                    let modified = (cur_speed - 1.0).abs() > 0.01 || cur_pitch.abs() > 0.05;
                    let expanded = self.np_speed_expanded;
                    let summary = if cur_pitch.abs() > 0.05 {
                        format!("{:.2}× · {:+.0} пт", cur_speed, cur_pitch)
                    } else {
                        format!("{:.2}×", cur_speed)
                    };

                    let mut section = div()
                        .pt_3()
                        .border_t_1()
                        .border_color(theme::hairline())
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .child(
                            div()
                                .id("np_speed_toggle")
                                .h(self.spx(32.))
                                .px_1()
                                .rounded(self.spx(6.))
                                .hover(|s| s.bg(theme::bg_row_hover()))
                                .active(|s| s.opacity(0.75))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.np_speed_expanded = !this.np_speed_expanded;
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::white())
                                        .child("Скорость и тон"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .whitespace_nowrap()
                                        .text_size(self.spx(11.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if modified {
                                            theme::accent_gold()
                                        } else {
                                            muted_ink
                                        })
                                        .child(summary)
                                        .child(
                                            div()
                                                .text_color(muted_ink)
                                                .child(if expanded { "▴" } else { "▾" }),
                                        ),
                                ),
                        );

                    if expanded {
                        let presets: [(&'static str, f32, f32); 3] = [
                            ("Slowed 0.85×", 0.85, 0.0),
                            ("Норма 1.0×", 1.0, 0.0),
                            ("Nightcore 1.2× +2 пт", 1.2, 2.0),
                        ];
                        let mut preset_row = div().flex().flex_wrap().items_center().gap_1p5();
                        for (pi, (label, p_spd, p_pitch)) in presets.into_iter().enumerate() {
                            let sel = (cur_speed - p_spd).abs() < 0.01
                                && (cur_pitch - p_pitch).abs() < 0.1;
                            preset_row = preset_row.child(
                                div()
                                    .id(SharedString::from(format!("np_sp_pre_{pi}")))
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(5.))
                                    .whitespace_nowrap()
                                    .bg(if sel {
                                        theme::with_alpha(theme::accent_gold(), 0.18)
                                    } else {
                                        rgba(0xffffff0e).into()
                                    })
                                    .hover(|s| s.bg(theme::bg_chip_hover()))
                                    .active(|s| s.opacity(0.75))
                                    .cursor_pointer()
                                    .text_size(self.spx(10.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if sel {
                                        theme::accent_gold()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.core.set_speed_pitch(p_spd, p_pitch);
                                        this.ui.playback_speed = p_spd;
                                        this.ui.pitch_semitones = p_pitch;
                                        cx.notify();
                                    }))
                                    .child(label),
                            );
                        }

                        let ui_scale = self.ui_scale;
                        fn sp_step_btn(
                            id: &'static str,
                            text: &'static str,
                            scale: f32,
                            on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App)
                                + 'static,
                        ) -> impl IntoElement {
                            div()
                                .id(id)
                                .w(px(24. * scale))
                                .h(px(22. * scale))
                                .rounded(px(6. * scale))
                                .bg(theme::bg_chip())
                                .hover(|s| s.bg(theme::bg_chip_hover()))
                                .active(|s| s.opacity(0.75))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::white())
                                .on_click(on_click)
                                .child(text)
                        }

                        section = section.child(preset_row).child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_size(self.spx(11.0))
                                                .text_color(theme::text_secondary())
                                                .whitespace_nowrap()
                                                .child("Скорость"),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1p5()
                                                .child(sp_step_btn(
                                                    "np_spd_dec",
                                                    "−",
                                                    ui_scale,
                                                    cx.listener(|this, _, _, cx| {
                                                        let cur = if this.ui.playback_speed > 0.0 {
                                                            this.ui.playback_speed
                                                        } else {
                                                            1.0
                                                        };
                                                        let next = (((cur - 0.05) * 20.0).round()
                                                            / 20.0)
                                                            .clamp(0.5, 2.0);
                                                        let pitch = this.ui.pitch_semitones;
                                                        this.core.set_speed_pitch(next, pitch);
                                                        this.ui.playback_speed = next;
                                                        cx.notify();
                                                    }),
                                                ))
                                                .child(
                                                    div()
                                                        .min_w(self.spx(42.))
                                                        .text_center()
                                                        .whitespace_nowrap()
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(theme::white())
                                                        .child(format!("{:.2}×", cur_speed)),
                                                )
                                                .child(sp_step_btn(
                                                    "np_spd_inc",
                                                    "+",
                                                    ui_scale,
                                                    cx.listener(|this, _, _, cx| {
                                                        let cur = if this.ui.playback_speed > 0.0 {
                                                            this.ui.playback_speed
                                                        } else {
                                                            1.0
                                                        };
                                                        let next = (((cur + 0.05) * 20.0).round()
                                                            / 20.0)
                                                            .clamp(0.5, 2.0);
                                                        let pitch = this.ui.pitch_semitones;
                                                        this.core.set_speed_pitch(next, pitch);
                                                        this.ui.playback_speed = next;
                                                        cx.notify();
                                                    }),
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_size(self.spx(11.0))
                                                .text_color(theme::text_secondary())
                                                .whitespace_nowrap()
                                                .child("Тон"),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1p5()
                                                .child(sp_step_btn(
                                                    "np_pit_dec",
                                                    "−",
                                                    ui_scale,
                                                    cx.listener(|this, _, _, cx| {
                                                        let spd = if this.ui.playback_speed > 0.0 {
                                                            this.ui.playback_speed
                                                        } else {
                                                            1.0
                                                        };
                                                        let next = (this.ui.pitch_semitones - 1.0)
                                                            .round()
                                                            .clamp(-6.0, 6.0);
                                                        this.core.set_speed_pitch(spd, next);
                                                        this.ui.pitch_semitones = next;
                                                        cx.notify();
                                                    }),
                                                ))
                                                .child(
                                                    div()
                                                        .min_w(self.spx(42.))
                                                        .text_center()
                                                        .whitespace_nowrap()
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(theme::white())
                                                         .child(format!("{:+.0} пт", cur_pitch)),
                                                )
                                                .child(sp_step_btn(
                                                    "np_pit_inc",
                                                    "+",
                                                    ui_scale,
                                                    cx.listener(|this, _, _, cx| {
                                                        let spd = if this.ui.playback_speed > 0.0 {
                                                            this.ui.playback_speed
                                                        } else {
                                                            1.0
                                                        };
                                                        let next = (this.ui.pitch_semitones + 1.0)
                                                            .round()
                                                            .clamp(-6.0, 6.0);
                                                        this.core.set_speed_pitch(spd, next);
                                                        this.ui.pitch_semitones = next;
                                                        cx.notify();
                                                    }),
                                                )),
                                        ),
                                ),
                        );
                    }

                    Some(section)
                } else {
                    None
                };

                let mut col = div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .px_4()
                    .when(mode == noctune_cache::LayoutMode::MobileHub, |d| d.pt_3())
                    .pb_4();
                if matches!(
                    mode,
                    noctune_cache::LayoutMode::RightPlayer | noctune_cache::LayoutMode::MobileHub
                ) {
                    col = col.child(self.render_mobile_player_section(
                        mode == noctune_cache::LayoutMode::MobileHub,
                        cx,
                    ));
                }
                if let Some(ref cur) = self.ui.current_track {
                    if matches!(
                        mode,
                        noctune_cache::LayoutMode::Classic | noctune_cache::LayoutMode::LiquidGlass
                    ) {
                        let liked = self.ui.liked_ids.contains(&cur.id);
                        let tr_like = cur.clone();
                        let eff_rp_w = if mode == noctune_cache::LayoutMode::LiquidGlass {
                            self.liquid_glass_geometry().right_w
                        } else {
                            self.effective_pane_widths().2
                        };
                        let np_cover =
                            compute_right_panel_cover_unscaled(eff_rp_w, self.ui_scale);
                        let inner_w_px = np_cover * self.ui_scale;
                        let np_cover_url = self.best_right_panel_cover_url(cur, inner_w_px);
                        let np_origin_pill = self.track_origin_badge(cur, Some(cur.id.as_str()));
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
                                    .w_full()
                                    .flex()
                                    .justify_center()
                                    .child(
                                        div()
                                            .id("np_cover_fs")
                                            .rounded(self.spx(10.))
                                            .cursor_pointer()
                                            .shadow(soft_card_shadow())
                                            .on_mouse_down(
                                                MouseButton::Right,
                                                cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                                                    cx.stop_propagation();
                                                    this.open_current_track_menu(ev.position, cx);
                                                }),
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.fullscreen = true;
                                                this.ensure_lyrics_for_current();
                                                cx.notify();
                                            }))
                                            .child(self.cover_img(np_cover_url, np_cover, 10.0)),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("np_track_meta")
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .flex()
                                            .flex_col()
                                            .gap_0p5()
                                            .on_mouse_down(
                                                MouseButton::Right,
                                                cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                                                    cx.stop_propagation();
                                                    this.open_current_track_menu(ev.position, cx);
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .flex()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .child(
                                                        div()
                                                            .id("np_track_title")
                                                            .min_w_0()
                                                            .truncate()
                                                            .text_lg()
                                                            .font_weight(FontWeight::BOLD)
                                                            .text_color(theme::white())
                                                            .when_some(np_album_id, |d, aid| {
                                                                d.cursor_pointer()
                                                                    .hover(|s| s.underline())
                                                                    .on_click(cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            this.navigate(
                                                                                Page::Album(aid.clone()),
                                                                                cx,
                                                                            );
                                                                        },
                                                                    ))
                                                            })
                                                            .child(cur.display_title()),
                                                    )
                                                    .when_some(np_origin_pill, |d, (lbl, is_yt)| {
                                                        d.child(self.render_source_pill(
                                                            lbl,
                                                            is_yt,
                                                            lbl == "FLAC",
                                                        ))
                                                    }),
                                            )
                                            .child(np_artists_row),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .flex()
                                            .items_center()
                                            .gap_1()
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
                                                        this.rt.spawn(async move {
                                                            c.toggle_like_track(t).await
                                                        });
                                                    }))
                                                    .child(icon(
                                                        if liked {
                                                            Icon::HeartFilled
                                                        } else {
                                                            Icon::HeartOutline
                                                        },
                                                        18.0 * self.ui_scale,
                                                        if liked {
                                                            if self.is_liquid_glass() {
                                                                theme::lg_heart_ink()
                                                            } else {
                                                                theme::heart_red()
                                                            }
                                                        } else {
                                                            theme::text_secondary()
                                                        },
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .id("np_more")
                                                    .p_2()
                                                    .rounded_full()
                                                    .hover(|s| s.bg(theme::bg_row_hover()))
                                                    .active(|s| s.opacity(0.72))
                                                    .cursor_pointer()
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(
                                                            |this,
                                                             ev: &gpui::MouseDownEvent,
                                                             _,
                                                             cx| {
                                                                cx.stop_propagation();
                                                                this.open_current_track_menu(
                                                                    ev.position,
                                                                    cx,
                                                                );
                                                            },
                                                        ),
                                                    )
                                                    .child(icon(
                                                        Icon::More,
                                                        self.s(17.0),
                                                        theme::text_secondary(),
                                                    )),
                                            ),
                                    ),
                            );
                    }

                    // Live Wave 999% control card right in Now Playing (Save warm session / Clone / Seamless continue)
                    if self.ui.wave_active && !self.ui.wave_generative_active {
                        let w_title = if !self.ui.wave_title.is_empty() {
                            self.ui.wave_title.clone()
                        } else if !self.active_wave_title.is_empty() {
                            self.active_wave_title.clone()
                        } else {
                            self.wave_label().to_string()
                        };
                        let mut meta_parts = Vec::new();
                        if self.ui.wave_feedback_count > 0 {
                            meta_parts.push(format!("{} сигналов", self.ui.wave_feedback_count));
                        }
                        if !self.is_youtube_only() {
                            if self.ui.wave_ai_reduced {
                                meta_parts.push("Без AI".to_string());
                            }
                            if self.ui.wave_incognito {
                                meta_parts.push("Инкогнито".to_string());
                            }
                        }
                        let meta_line = if meta_parts.is_empty() {
                            "Персональный поток Волны".to_string()
                        } else {
                            meta_parts.join(" · ")
                        };
                        let classic_wave_btns = matches!(
                            mode,
                            noctune_cache::LayoutMode::Classic
                                | noctune_cache::LayoutMode::LiquidGlass
                        );
                        let show_clone_btn = !self.is_youtube_only();
                        col = col.child(
                            div()
                                .p_3()
                                .rounded(px(10.))
                                .bg(theme::with_alpha(theme::accent_gold(), 0.08))
                                .border_1()
                                .border_color(theme::with_alpha(theme::accent_gold(), 0.24))
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(icon(Icon::Wave, self.s(14.0), theme::accent_gold()))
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
                                                        .text_size(self.spx(10.5))
                                                        .text_color(theme::text_secondary())
                                                        .child(meta_line),
                                                ),
                                        ),
                                )
                                .when(classic_wave_btns || show_clone_btn, |d| {
                                    d.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .when(classic_wave_btns, |d| {
                                                d.child(
                                                    div()
                                                        .id("np_wave_save_btn")
                                                        .flex_1()
                                                        .py_1()
                                                        .px_2()
                                                        .rounded(px(7.))
                                                        .bg(theme::with_alpha(
                                                            theme::accent_gold(),
                                                            0.16,
                                                        ))
                                                        .hover(|s| {
                                                            s.bg(theme::with_alpha(
                                                                theme::accent_gold(),
                                                                0.25,
                                                            ))
                                                        })
                                                        .cursor_pointer()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .gap_1()
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(theme::accent_gold())
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                this.open_save_current_wave_modal(
                                                                    window, cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(icon(
                                                            Icon::StarFilled,
                                                            self.s(12.0),
                                                            theme::accent_gold(),
                                                        ))
                                                        .child("Сохранить"),
                                                )
                                            })
                                            .when(show_clone_btn, |d| {
                                                d.child(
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
                                                )
                                            }),
                                    )
                                }),
                        );
                    } else if !self.ui.wave_generative_active
                        && matches!(
                            mode,
                            noctune_cache::LayoutMode::Classic
                                | noctune_cache::LayoutMode::LiquidGlass
                        )
                    {
                        let is_lg = mode == noctune_cache::LayoutMode::LiquidGlass;
                        col = col.child(
                            div()
                                .id("np_seamless_wave_btn")
                                .w_full()
                                .py_1p5()
                                .px_3()
                                .rounded(px(8.))
                                .bg(if is_lg {
                                    rgba(0xffffff0d).into()
                                } else {
                                    theme::bg_card()
                                })
                                .border_1()
                                .border_color(rgba(0xffffff14))
                                .hover(move |s| {
                                    s.bg(if is_lg {
                                        rgba(0xffffff18).into()
                                    } else {
                                        theme::bg_card_hover()
                                    })
                                })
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
                                .child(icon(Icon::Wave, self.s(13.0), theme::accent_gold()))
                                .child("Бесшовно продолжить волной"),
                        );
                    }

                    // Inline Rating, Tags & Bookmark section
                    if self.ui.settings.modules.tagify || self.ui.settings.modules.bookmarks_enabled
                    {
                        let cur_id = cur.id.clone();
                        let cur_title = cur.display_title();
                        let tagify_on = self.ui.settings.modules.tagify;
                        let bookmarks_on = self.ui.settings.modules.bookmarks_enabled;
                        let rating = self.ui.track_ratings.get(&cur.id).copied().unwrap_or(0);
                        let tags = if tagify_on {
                            self.ui.track_tags.get(&cur.id).cloned().unwrap_or_default()
                        } else {
                            Vec::new()
                        };

                        let mut stars_row = div().flex().items_center().gap_0p5();
                        if tagify_on {
                            for star in 1u8..=5 {
                                let filled = star <= rating;
                                let tid = cur_id.clone();
                                stars_row = stars_row.child(
                                    div()
                                        .id(SharedString::from(format!("np_star_{star}")))
                                        .p_0p5()
                                        .rounded(px(4.))
                                        .hover(|s| s.bg(theme::bg_row_hover()))
                                        .active(|s| s.opacity(0.7))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let cur_r = this
                                                .ui
                                                .track_ratings
                                                .get(&tid)
                                                .copied()
                                                .unwrap_or(0);
                                            let next_r = if cur_r == star { 0 } else { star };
                                            this.core.set_track_rating(&tid, next_r);
                                            if next_r == 0 {
                                                this.ui.track_ratings.remove(&tid);
                                            } else {
                                                this.ui.track_ratings.insert(tid.clone(), next_r);
                                            }
                                            cx.notify();
                                        }))
                                        .child(icon(
                                            if filled { Icon::StarFilled } else { Icon::Star },
                                            self.s(14.0),
                                            if filled {
                                                theme::accent_gold()
                                            } else {
                                                muted_ink
                                            },
                                        )),
                                );
                            }
                        }

                        let mut tags_wrap = div().flex().flex_wrap().items_center().gap_1p5();
                        for (ti, tag) in tags.iter().enumerate() {
                            let tid = cur_id.clone();
                            let t_val = tag.clone();
                            tags_wrap = tags_wrap.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(5.))
                                    .bg(rgba(0xffffff0e))
                                    .text_size(self.spx(11.0))
                                    .text_color(theme::white())
                                    .child(div().whitespace_nowrap().child(format!("#{tag}")))
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("np_tag_rm_{ti}")))
                                            .px_0p5()
                                            .rounded(px(4.))
                                            .hover(|s| {
                                                s.bg(rgba(0xffffff1a)).text_color(theme::white())
                                            })
                                            .cursor_pointer()
                                            .text_color(muted_ink)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.core.remove_track_tag(&tid, &t_val);
                                                if let Some(list) =
                                                    this.ui.track_tags.get_mut(&tid)
                                                {
                                                    list.retain(|x| x != &t_val);
                                                    if list.is_empty() {
                                                        this.ui.track_tags.remove(&tid);
                                                    }
                                                }
                                                cx.notify();
                                            }))
                                            .child("×"),
                                    ),
                            );
                        }

                        let track_bookmarks: Vec<noctune_cache::TrackBookmark> = if bookmarks_on {
                            self.ui
                                .settings
                                .modules
                                .bookmarks
                                .iter()
                                .filter(|b| b.track.id == cur_id)
                                .cloned()
                                .collect()
                        } else {
                            Vec::new()
                        };
                        let mut bm_list = div().flex().flex_col().gap_1();
                        for (bi, bm) in track_bookmarks.iter().enumerate() {
                            let pos = bm.position_secs;
                            let bm_id = bm.id.clone();
                            let note_lbl = if bm.note.trim().is_empty() {
                                "Закладка".to_string()
                            } else {
                                bm.note.clone()
                            };
                            bm_list = bm_list.child(
                                div()
                                    .id(SharedString::from(format!("np_bm_row_{bi}")))
                                    .w_full()
                                    .px_2()
                                    .py_1()
                                    .rounded(px(6.))
                                    .bg(rgba(0xffffff0a))
                                    .hover(|s| s.bg(theme::bg_row_hover()))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.live_pos_secs = pos;
                                        this.ui.position_secs = pos;
                                        this.lyrics_user_cooldown = 0.0;
                                        let c = this.core.clone();
                                        this.rt.spawn(async move { c.seek_secs(pos).await });
                                        cx.notify();
                                    }))
                                    .child(icon(Icon::Bookmark, self.s(11.5), theme::accent_gold()))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .text_size(self.spx(11.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::accent_gold())
                                            .child(format_mmss(pos)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(self.spx(11.0))
                                            .text_color(theme::text_secondary())
                                            .child(note_lbl),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("np_bm_del_{bi}")))
                                            .p_0p5()
                                            .rounded(px(4.))
                                            .hover(|s| {
                                                s.bg(rgba(0xffffff1a)).text_color(theme::white())
                                            })
                                            .cursor_pointer()
                                            .text_xs()
                                            .text_color(muted_ink)
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.core.remove_bookmark(&bm_id);
                                                this.ui
                                                    .settings
                                                    .modules
                                                    .bookmarks
                                                    .retain(|b| b.id != bm_id);
                                                this.show_toast("Закладка удалена");
                                                cx.notify();
                                            }))
                                            .child("×"),
                                    ),
                            );
                        }

                        let tid_add = cur_id.clone();
                        let ttitle_add = cur_title.clone();
                        col = col.child(
                            div()
                                .pt_3()
                                .border_t_1()
                                .border_color(theme::hairline())
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(stars_row)
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .when(tagify_on, |d| {
                                                    d.child(
                                                        div()
                                                            .id("np_add_tag_btn")
                                                            .px_1()
                                                            .py_0p5()
                                                            .cursor_pointer()
                                                            .whitespace_nowrap()
                                                            .text_xs()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(muted_ink)
                                                            .hover(|s| {
                                                                s.text_color(theme::accent_gold())
                                                            })
                                                            .active(|s| s.opacity(0.75))
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.open_input_modal(
                                                                        InputModal::AddTrackTag {
                                                                            track_id: tid_add
                                                                                .clone(),
                                                                            track_title: ttitle_add
                                                                                .clone(),
                                                                        },
                                                                        String::new(),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child("+ Тег"),
                                                    )
                                                })
                                                .when(bookmarks_on, |d| {
                                                    d.child(
                                                        div()
                                                            .id("np_bookmark_btn")
                                                            .group("np_bm")
                                                            .p_1()
                                                            .rounded(px(5.))
                                                            .hover(|s| s.bg(theme::bg_row_hover()))
                                                            .active(|s| s.opacity(0.7))
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(
                                                                |this, _, window, cx| {
                                                                    this.open_input_modal(
                                                                        InputModal::AddBookmark,
                                                                        String::new(),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(
                                                                icon(
                                                                    Icon::Bookmark,
                                                                    self.s(13.5),
                                                                    muted_ink,
                                                                )
                                                                .group_hover("np_bm", |s| {
                                                                    s.text_color(
                                                                        theme::accent_gold(),
                                                                    )
                                                                }),
                                                            ),
                                                    )
                                                }),
                                        ),
                                )
                                .when(!tags.is_empty(), |d| d.child(tags_wrap))
                                .when(!track_bookmarks.is_empty(), |d| d.child(bm_list)),
                        );
                    }

                    // Speed & Pitch section
                    if let Some(sp_card) = speed_pitch_card {
                        col = col.child(sp_card);
                    }

                    // DJ Info & Track Credits section
                    if self.ui.settings.modules.dj_info_credits {
                        let dj_text = self
                            .ui
                            .dj_analyses
                            .get(&cur.id)
                            .filter(|a| a.bpm.is_finite() && a.bpm > 0.0)
                            .map(|a| {
                                if a.camelot.is_empty() {
                                    format!("{:.0} BPM", a.bpm)
                                } else {
                                    format!("{:.0} BPM · {}", a.bpm, a.camelot)
                                }
                            });
                        let is_yt_track = cur.is_youtube();
                        if !is_yt_track || dj_text.is_some() {
                            let credits_loaded =
                                self.track_credits_id.as_deref() == Some(cur.id.as_str());

                            let mut credits_section = div()
                                .pt_3()
                                .border_t_1()
                                .border_color(theme::hairline())
                                .flex()
                                .flex_col()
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
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme::white())
                                                .child(if is_yt_track {
                                                    "DJ-инфо"
                                                } else {
                                                    "Об авторах"
                                                }),
                                        )
                                        .when_some(dj_text, |d, txt| {
                                            d.child(
                                                div()
                                                    .whitespace_nowrap()
                                                    .text_size(self.spx(11.0))
                                                    .text_color(muted_ink)
                                                    .child(txt),
                                            )
                                        }),
                                );

                            if !is_yt_track {
                                if self.track_credits_loading {
                                    credits_section = credits_section.child(
                                        div()
                                            .text_xs()
                                            .text_color(muted_ink)
                                            .child("Загружаю сведения…"),
                                    );
                                } else if credits_loaded {
                                    if self.track_credits.is_empty() {
                                        credits_section = credits_section.child(
                                            div()
                                                .text_xs()
                                                .text_color(muted_ink)
                                                .child("Сведения об авторах отсутствуют"),
                                        );
                                    } else {
                                        let mut list = div().flex().flex_col().gap_1p5();
                                        for item in &self.track_credits {
                                            if item.title.is_empty() && item.value.is_empty() {
                                                continue;
                                            }
                                            list = list.child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(1.))
                                                    .child(
                                                        div()
                                                            .text_size(self.spx(10.5))
                                                            .text_color(muted_ink)
                                                            .child(item.title.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(theme::white())
                                                            .child(item.value.clone()),
                                                    ),
                                            );
                                        }
                                        credits_section = credits_section.child(list);
                                    }
                                } else {
                                    credits_section = credits_section.child(
                                        div()
                                            .id("np_load_credits_btn")
                                            .cursor_pointer()
                                            .whitespace_nowrap()
                                            .text_xs()
                                            .text_color(muted_ink)
                                            .hover(|s| s.text_color(theme::white()))
                                            .active(|s| s.opacity(0.75))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ensure_credits_for_current();
                                                cx.notify();
                                            }))
                                            .child("Показать авторов"),
                                    );
                                }
                            }

                            col = col.child(credits_section);
                        }
                    }

                    // "Далее в очереди" card (respects RepeatMode::Track & RepeatMode::Playlist wrap-around)
                    let next_q_idx = self.ui.queue_index.saturating_add(1);
                    let next_entry: Option<(usize, &noctune_api::Track, &'static str)> =
                        match self.ui.repeat {
                            RepeatMode::Track => Some((self.ui.queue_index, cur, "Повтор трека")),
                            RepeatMode::Playlist => self
                                .ui
                                .queue
                                .get(next_q_idx)
                                .map(|t| (next_q_idx, t, "Далее в очереди"))
                                .or_else(|| {
                                    self.ui
                                        .queue
                                        .first()
                                        .map(|t| (0, t, "Далее (по кругу)"))
                                }),
                            RepeatMode::None => self
                                .ui
                                .queue
                                .get(next_q_idx)
                                .map(|t| (next_q_idx, t, "Далее в очереди")),
                        };
                    if let Some((next_idx, next_tr, next_heading)) = next_entry {
                        let is_lg = mode == noctune_cache::LayoutMode::LiquidGlass;
                        let next_tr_rmb = next_tr.clone();
                        let next_origin_pill =
                            self.track_origin_badge(next_tr, Some(cur.id.as_str()));
                        col = col.child(
                            div()
                                .p_3()
                                .rounded(px(10.))
                                .bg(if is_lg {
                                    rgba(0xffffff0d).into()
                                } else {
                                    theme::bg_card()
                                })
                                .when(is_lg, |d| d.border_1().border_color(rgba(0xffffff12)))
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
                                                .child(next_heading),
                                        )
                                        .child(
                                            div()
                                                .id("np_open_q")
                                                .text_xs()
                                                .text_color(theme::text_secondary())
                                                .cursor_pointer()
                                                .hover(|s| s.text_color(theme::white()))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.switch_right_tab(RightTab::Queue, cx);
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
                                        .when(!is_jam_guest, |d| {
                                            d.hover(|s| s.bg(theme::bg_row_hover()))
                                                .cursor_pointer()
                                        })
                                        .on_mouse_down(
                                            MouseButton::Right,
                                            cx.listener(
                                                move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                                    cx.stop_propagation();
                                                    this.open_track_context_menu(
                                                        next_tr_rmb.clone(),
                                                        next_idx,
                                                        None,
                                                        ev.position,
                                                        cx,
                                                    );
                                                },
                                            ),
                                        )
                                        .when(!is_jam_guest, |d| {
                                            d.on_click(cx.listener(move |this, _, _, cx| {
                                                if this.ui.jam.role == noctune_core::JamRole::Guest {
                                                    this.show_toast(
                                                        "В режиме Jam гостя переключение треков доступно хосту",
                                                    );
                                                    cx.notify();
                                                    return;
                                                }
                                                let c = this.core.clone();
                                                this.rt.spawn(async move {
                                                    c.jump_to_queue_index(next_idx).await
                                                });
                                            }))
                                        })
                                        .child(self.cover_img(next_tr.cover_url(100), 42.0, 5.0))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .flex()
                                                .flex_col()
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .min_w_0()
                                                        .flex()
                                                        .items_center()
                                                        .gap_1()
                                                        .child(
                                                            div()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_xs()
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(theme::white())
                                                                .child(next_tr.display_title()),
                                                        )
                                                        .when_some(
                                                            next_origin_pill,
                                                            |d, (lbl, is_yt)| {
                                                                d.child(self.render_source_pill(
                                                                    lbl,
                                                                    is_yt,
                                                                    lbl == "FLAC",
                                                                ))
                                                            },
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_xs()
                                                        .text_color(theme::text_secondary())
                                                        .child(next_tr.artist_names()),
                                                ),
                                        ),
                                ),
                        );
                    }
                } else {
                    if matches!(
                        mode,
                        noctune_cache::LayoutMode::Classic | noctune_cache::LayoutMode::LiquidGlass
                    ) {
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
                                    format!("Включить {}", self.wave_label_acc()),
                                    cx.listener(|this, _, _, cx| this.start_default_wave(cx)),
                                )),
                        );
                    }
                    if let Some(sp_card) = speed_pitch_card {
                        col = col.child(sp_card);
                    }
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
                    .get(self.ui.queue_index.saturating_add(1))
                    .and_then(|t| self.ui.dj_analyses.get(&t.id));

                let deck_summary = format_deck_summary(cur_dj, next_dj);
                let dj_settings_open = DJ_SETTINGS_OPEN.with(std::cell::Cell::get);
                let has_neural_status =
                    dj_on && !self.ui.dj_neural_status.is_empty() && !self.ui.dj_mixing;
                let has_dj_mixing_bar = self.ui.dj_mixing;

                let is_lg = mode == noctune_cache::LayoutMode::LiquidGlass;
                let mut dj_card = div()
                    .mb_2()
                    .p_3()
                    .rounded(px(10.))
                    .bg(if dj_on {
                        theme::with_alpha(theme::accent_gold(), 0.08)
                    } else if is_lg {
                        rgba(0xffffff0d).into()
                    } else {
                        theme::bg_card()
                    })
                    .border_1()
                    .border_color(if self.ui.dj_mixing {
                        theme::accent_gold()
                    } else if dj_on {
                        theme::with_alpha(theme::accent_gold(), 0.28)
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
                                        Icon::Sparkles,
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
                                                let mix_pct = if self.ui.dj_mix_progress.is_finite() {
                                                    (self.ui.dj_mix_progress.clamp(0.0, 1.0)
                                                        * 100.0)
                                                        .round()
                                                        as u32
                                                } else {
                                                    0
                                                };
                                                format!("⚡ {fx} {mix_pct}%")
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
                                        theme::text_on_accent()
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

                if has_neural_status {
                    let is_ready = self.ui.dj_neural_status.starts_with('✓');
                    dj_card = dj_card.child(
                        div()
                            .px_2()
                            .py_0p5()
                            .rounded(px(6.))
                            .bg(if is_ready {
                                theme::with_alpha(theme::badge_green(), 0.14)
                            } else {
                                theme::with_alpha(theme::accent_secondary(), 0.14)
                            })
                            .text_size(self.spx(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if is_ready {
                                rgb(0x4ade80).into()
                            } else {
                                theme::accent_secondary()
                            })
                            .child(self.ui.dj_neural_status.clone()),
                    );
                }

                if has_dj_mixing_bar {
                    let mix_w = if self.ui.dj_mix_progress.is_finite() {
                        self.ui.dj_mix_progress.clamp(0.02, 1.0)
                    } else {
                        0.02
                    };
                    dj_card = dj_card.child(
                        div()
                            .w_full()
                            .h(self.spx(4.))
                            .rounded_full()
                            .bg(rgba(0xffffff1a))
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(mix_w))
                                    .rounded_full()
                                    .bg(theme::accent_gold()),
                            ),
                    );
                }

                if dj_on {
                    // Instant Pioneer CDJ "Drop / Mix Now!" button
                    if !is_jam_guest {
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
                                .text_color(theme::text_on_accent())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.ui.jam.role == noctune_core::JamRole::Guest {
                                        return;
                                    }
                                    let c = this.core.clone();
                                    this.rt.spawn(async move { c.trigger_dj_mix_now().await });
                                    cx.notify();
                                }))
                                .child("⚡ Свести сейчас в следующий трек"),
                        );
                    }

                    // Toggleable advanced DJ settings row so queue tracks stay visible above the fold
                    let dj_cfg_summary = format!(
                        "{} · {} · {}с",
                        dj_set_mode.label(),
                        dj_style.label(),
                        dj_secs as u32
                    );
                    dj_card = dj_card.child(
                        div()
                            .id("dj_settings_toggle")
                            .w_full()
                            .px_2()
                            .py_1()
                            .rounded(px(6.))
                            .bg(rgba(0xffffff0a))
                            .hover(|s| s.bg(rgba(0xffffff14)))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .on_click(cx.listener(|_, _, _, cx| {
                                DJ_SETTINGS_OPEN.with(|open| open.set(!open.get()));
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .text_size(self.spx(11.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::white())
                                    .child(if dj_settings_open {
                                        "Настройки DJ ▴"
                                    } else {
                                        "Настройки DJ ▾"
                                    }),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(self.spx(10.5))
                                    .text_color(muted_ink)
                                    .child(dj_cfg_summary),
                            ),
                    );

                    if dj_settings_open {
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
                                            theme::with_alpha(theme::accent_gold(), 0.18)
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
                                                theme::with_alpha(theme::accent_gold(), 0.20)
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
                                    theme::with_alpha(theme::accent_gold(), 0.16)
                                } else {
                                    theme::bg_chip()
                                })
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if dj_bm {
                                    theme::accent_gold()
                                } else {
                                    muted_ink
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
                            .when(!is_jam_guest, |d| {
                                d.child(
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
                                            if this.ui.jam.role == noctune_core::JamRole::Guest {
                                                return;
                                            }
                                            let c = this.core.clone();
                                            this.rt.spawn(async move {
                                                c.sort_queue_for_dj_mix().await
                                            });
                                            cx.notify();
                                        }))
                                        .child(if self.ui.dj_sorting {
                                            "Анализирую треки..."
                                        } else {
                                            "Упорядочить по темпу и гармонии"
                                        }),
                                )
                            });
                    }
                }

                let q_rev = self.ui.queue_revision;
                let q_idx = self.ui.queue_index;
                let queue_time_banner =
                    if self.ui.settings.modules.queue_time && !self.ui.queue.is_empty() {
                        let cur_rem = if self.ui.duration_secs.is_finite()
                            && self.live_pos_secs.is_finite()
                        {
                            (self.ui.duration_secs - self.live_pos_secs).max(0.0)
                        } else {
                            0.0
                        };
                        let upcoming = self
                            .ui
                            .queue
                            .get(q_idx.saturating_add(1)..)
                            .unwrap_or(&[]);
                        let upcoming_secs: f64 = upcoming
                            .iter()
                            .filter(|t| {
                                !noctune_core::PlayerCore::is_track_blocked_in_state(&self.ui, t)
                            })
                            .map(|t| t.duration_secs())
                            .filter(|&s| s.is_finite() && s > 0.0 && s <= MAX_QUEUE_REM_SECS)
                            .fold(0.0f64, |acc, s| (acc + s).min(MAX_QUEUE_REM_SECS));
                        format_queue_remaining_and_finish(
                            cur_rem,
                            upcoming_secs,
                            self.ui.playback_speed,
                            chrono::Local::now(),
                        )
                    } else {
                        None
                    };
                let has_queue_time = queue_time_banner.is_some();

                let q_total = self.ui.queue.len();
                let q_row_h: f32 = self.s(54.0).max(1.0);
                let eff_rp_w = if mode == noctune_cache::LayoutMode::LiquidGlass {
                    self.liquid_glass_geometry().right_w
                } else {
                    self.effective_pane_widths().2
                };
                let header_est: f32 = estimate_queue_header_height(
                    dj_on,
                    dj_settings_open,
                    has_neural_status,
                    has_dj_mixing_bar,
                    has_queue_time,
                    eff_rp_w,
                    self.ui_scale,
                );

                let mut col = div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px_3()
                    .pb_4()
                    .child(dj_card)
                    .when_some(queue_time_banner, |d, (dur_text, finish_at)| {
                        d.child(
                            div()
                                .px_1()
                                .pb_0p5()
                                .truncate()
                                .text_size(self.spx(11.0))
                                .text_color(muted_ink)
                                .child(format!("Осталось {dur_text} · до {finish_at}")),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_1p5()
                            .px_1()
                            .pb_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::text_secondary())
                                            .child(format!("В очереди: {q_total}")),
                                    )
                                    .when(q_total > 8, |d| {
                                        d.child(
                                            div()
                                                .id("q_jump_cur")
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded(px(5.))
                                                .bg(theme::with_alpha(theme::accent_gold(), 0.14))
                                                .hover(|s| {
                                                    s.bg(theme::with_alpha(
                                                        theme::accent_gold(),
                                                        0.24,
                                                    ))
                                                })
                                                .active(|s| s.opacity(0.75))
                                                .cursor_pointer()
                                                .whitespace_nowrap()
                                                .text_size(self.spx(10.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme::accent_gold())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let target = if this.ui.queue_index == 0 {
                                                        0.0
                                                    } else {
                                                        -(header_est
                                                            + (this.ui.queue_index.saturating_sub(1))
                                                                as f32
                                                                * q_row_h)
                                                    };
                                                    this.right_scroll.scroll_to_smooth(target);
                                                    cx.notify();
                                                }))
                                                .child("К текущему"),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_1()
                                    .when(!is_jam_guest, |d| {
                                        d.child(self.action_chip(
                                            "q_smart_add",
                                            "✦ +AI",
                                            cx.listener(|this, _, _, cx| {
                                                if this.ui.jam.role == noctune_core::JamRole::Guest {
                                                    return;
                                                }
                                                let c = this.core.clone();
                                                this.rt.spawn(async move {
                                                    c.inject_smart_shuffle_tracks(None).await;
                                                });
                                                cx.notify();
                                            }),
                                        ))
                                    })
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
                                    .when(!is_jam_guest, |d| {
                                        d.child(self.action_chip(
                                            "q_clear",
                                            "Очистить",
                                            cx.listener(move |this, _, _, cx| {
                                                if this.ui.jam.role == noctune_core::JamRole::Guest {
                                                    return;
                                                }
                                                if let Some(removed) = this
                                                    .core
                                                    .clear_upcoming_queue_at(q_rev, q_idx)
                                                    && !removed.is_empty()
                                                {
                                                    let count = removed.len();
                                                    let snap = this.core.state.read();
                                                    this.ui.queue = snap.queue.clone();
                                                    this.ui.queue_index = snap.queue_index;
                                                    this.ui.queue_revision = snap.queue_revision;
                                                    this.ui.wave_active = snap.wave_active;
                                                    this.ui.wave_generative_active =
                                                        snap.wave_generative_active;
                                                    drop(snap);
                                                    this.show_toast_with_undo(
                                                        format!("Очередь очищена ({count} треков)"),
                                                        ToastUndoAction::ClearQueue {
                                                            upcoming: removed,
                                                        },
                                                    );
                                                }
                                                cx.notify();
                                            }),
                                        ))
                                    }),
                            ),
                    );
                // Dynamically virtualize Queue list so even 1,000+ tracks only render ~22 visible rows
                // (prevents decoding hundreds of off-screen cover textures into RAM!)
                let scroll_y = (-f32::from(self.right_scroll.offset().y)).max(0.0);
                let vp_h = f32::from(self.right_scroll.bounds().size.height).max(700.0);
                let overscan = 6usize;
                let (q_start, q_end) = queue_virtual_window(
                    q_total,
                    scroll_y,
                    header_est,
                    vp_h,
                    q_row_h,
                    overscan,
                );
                if q_start < q_end
                    && self.ui.queue[q_start..q_end]
                        .iter()
                        .any(TrackPlaceholderExt::is_placeholder)
                {
                    self.core.hydrate_queue_range(q_start..q_end);
                }
                let q_top_pad = q_start as f32 * q_row_h;
                let q_bot_pad = q_total.saturating_sub(q_end) as f32 * q_row_h;

                // Dedicated gap_0 container keeps total virtualized height invariant across q_start transitions
                let dj_cols = QueueDjColumns::from_queue(
                    &self.ui.queue[q_start..q_end],
                    &self.ui.dj_analyses,
                );
                let mut q_list = div().w_full().flex().flex_col().gap_0();
                if q_top_pad > 0.5 {
                    q_list = q_list.child(div().h(px(q_top_pad)).flex_shrink_0());
                }
                for i in q_start..q_end {
                    let tr = &self.ui.queue[i];
                    let played = i < self.ui.queue_index;
                    let cur = i == self.ui.queue_index;
                    let upcoming = i > self.ui.queue_index;
                    let can_up = upcoming && i > self.ui.queue_index.saturating_add(1);
                    let can_down = upcoming && i.saturating_add(1) < q_total;
                    let is_blocked_ym = self.is_track_blocked_by_ym(tr);
                    let is_blocked = !cur && noctune_core::PlayerCore::is_track_blocked_in_state(&self.ui, tr);
                    let is_ai = self.ui.ai_injected_ids.contains(&tr.id);
                    let q_source_pill = self.track_origin_badge(
                        tr,
                        self.ui.current_track.as_ref().map(|t| t.id.as_str()),
                    );
                    let row_grp = SharedString::from(format!("qrow_g_{i}"));
                    let dj_cells = self
                        .ui
                        .dj_analyses
                        .get(&tr.id)
                        .and_then(|a| parse_queue_dj_cells(a.bpm, &a.camelot));

                    let trailing_slot = div()
                        .size(self.spx(QUEUE_TRAILING_SLOT_W))
                        .flex_shrink_0()
                        .when(dj_cols.show_bpm, |d| {
                            d.ml(self.spx(QUEUE_BPM_TO_TRAILING_GAP_W))
                        })
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(cur && self.ui.is_playing, |d| {
                            d.child(eq_bars(
                                true,
                                theme::accent_gold(),
                                self.s(14.0),
                            ))
                        })
                        .when(!cur && !is_jam_guest, |d| {
                            d.child(
                                div()
                                    .id(SharedString::from(format!("qrm_{i}")))
                                    .size(self.spx(QUEUE_TRAILING_SLOT_W))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .hover(|s| s.bg(theme::bg_chip()))
                                    .cursor_pointer()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        if this.ui.jam.role == noctune_core::JamRole::Guest {
                                            return;
                                        }
                                        if let Some(removed) =
                                            this.core.remove_at_revision(i, q_rev)
                                        {
                                            let title = removed.display_title();
                                            let snap = this.core.state.read();
                                            this.ui.queue = snap.queue.clone();
                                            this.ui.queue_index = snap.queue_index;
                                            this.ui.queue_revision = snap.queue_revision;
                                            drop(snap);
                                            this.show_toast_with_undo(
                                                format!("Убрано из очереди: {title}"),
                                                ToastUndoAction::RemoveQueueTrack {
                                                    track: removed,
                                                },
                                            );
                                            cx.notify();
                                        }
                                    }))
                                    .child(icon(Icon::Close, self.s(12.0), muted_ink)),
                            )
                        });

                    let right_cluster = div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .when(dj_cols.show_bpm, |d| {
                            let bpm_text = dj_cells.as_ref().map(|c| c.bpm.clone());
                            let cam_text = dj_cells.as_ref().and_then(|c| c.camelot.clone());
                            d.child(
                                div()
                                    .w(self.spx(QUEUE_BPM_COL_W))
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_end()
                                    .overflow_hidden()
                                    .when_some(bpm_text, |b, bpm| {
                                        b.child(
                                            div()
                                                .whitespace_nowrap()
                                                .text_size(self.spx(10.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme::accent_gold())
                                                .child(bpm),
                                        )
                                    }),
                            )
                            .when(dj_cols.show_camelot, |d| {
                                d.child(
                                    div()
                                        .w(self.spx(QUEUE_CAMELOT_COL_W))
                                        .ml(self.spx(QUEUE_CAMELOT_GAP_W))
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .justify_end()
                                        .overflow_hidden()
                                        .when_some(cam_text, |b, cam| {
                                            b.child(
                                                div()
                                                    .whitespace_nowrap()
                                                    .text_size(self.spx(9.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(theme::accent_gold())
                                                    .child(cam),
                                            )
                                        }),
                                )
                            })
                        })
                        .child(trailing_slot);

                    // Floating hover-only reorder pill: positioned outside flex flow so BPM and
                    // track titles never shift on hover, and `.invisible().group_hover(...visible())`
                    // evaluates GroupHitboxes live on every paint frame (including wheel scroll).
                    let reorder_overlay = if !is_jam_guest && upcoming && (can_up || can_down) {
                        Some(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .right(self.spx(dj_cols.reorder_overlay_right_offset()))
                                .flex()
                                .items_center()
                                .invisible()
                                .group_hover(row_grp.clone(), |s| s.visible())
                                .child(
                                    div()
                                        .px_0p5()
                                        .py_0p5()
                                        .rounded(px(6.))
                                        .bg(theme::bg_popover())
                                        .border_1()
                                        .border_color(theme::hairline())
                                        .flex()
                                        .items_center()
                                        .gap_0p5()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .when(can_up, |r| {
                                            r.child(
                                                div()
                                                    .id(SharedString::from(format!("qup_{i}")))
                                                    .size(self.spx(20.))
                                                    .flex_shrink_0()
                                                    .rounded(px(5.))
                                                    .hover(|s| {
                                                        s.bg(theme::bg_chip())
                                                            .text_color(theme::white())
                                                    })
                                                    .active(|s| s.opacity(0.7))
                                                    .cursor_pointer()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_xs()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(muted_ink)
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        |_, _, cx| cx.stop_propagation(),
                                                    )
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            if this.ui.jam.role
                                                                == noctune_core::JamRole::Guest
                                                            {
                                                                return;
                                                            }
                                                            let cur_rev =
                                                                this.core.state.read().queue_revision;
                                                            if cur_rev != q_rev {
                                                                return;
                                                            }
                                                            let Some(to) = i.checked_sub(1) else {
                                                                return;
                                                            };
                                                            if this.core.move_queue_item(i, to) {
                                                                let snap = this.core.state.read();
                                                                this.ui.queue = snap.queue.clone();
                                                                this.ui.queue_index =
                                                                    snap.queue_index;
                                                                this.ui.queue_revision =
                                                                    snap.queue_revision;
                                                                drop(snap);
                                                                cx.notify();
                                                            }
                                                        },
                                                    ))
                                                    .child("↑"),
                                            )
                                        })
                                        .when(can_down, |r| {
                                            r.child(
                                                div()
                                                    .id(SharedString::from(format!("qdn_{i}")))
                                                    .size(self.spx(20.))
                                                    .flex_shrink_0()
                                                    .rounded(px(5.))
                                                    .hover(|s| {
                                                        s.bg(theme::bg_chip())
                                                            .text_color(theme::white())
                                                    })
                                                    .active(|s| s.opacity(0.7))
                                                    .cursor_pointer()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_xs()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(muted_ink)
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        |_, _, cx| cx.stop_propagation(),
                                                    )
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            if this.ui.jam.role
                                                                == noctune_core::JamRole::Guest
                                                            {
                                                                return;
                                                            }
                                                            let cur_rev =
                                                                this.core.state.read().queue_revision;
                                                            if cur_rev != q_rev {
                                                                return;
                                                            }
                                                            let Some(to) = i.checked_add(1) else {
                                                                return;
                                                            };
                                                            if this.core.move_queue_item(i, to) {
                                                                let snap = this.core.state.read();
                                                                this.ui.queue = snap.queue.clone();
                                                                this.ui.queue_index =
                                                                    snap.queue_index;
                                                                this.ui.queue_revision =
                                                                    snap.queue_revision;
                                                                drop(snap);
                                                                cx.notify();
                                                            }
                                                        },
                                                    ))
                                                    .child("↓"),
                                            )
                                        }),
                                ),
                        )
                    } else {
                        None
                    };

                    q_list = q_list.child(
                        div()
                            .w_full()
                            .h(px(q_row_h))
                            .flex_shrink_0()
                            .py_0p5()
                            .child(
                                div()
                                    .id(SharedString::from(format!("qrow_{i}")))
                                    .group(row_grp.clone())
                                    .relative()
                                    .h_full()
                                    .w_full()
                                    .overflow_hidden()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px_1p5()
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(if is_blocked_ym {
                                        theme::with_alpha(theme::danger_red(), 0.36)
                                    } else {
                                        rgba(0x00000000).into()
                                    })
                                    .when(is_blocked_ym, |d| {
                                        d.bg(theme::with_alpha(theme::danger_red(), 0.11))
                                    })
                                    .when(!is_blocked_ym && cur, |d| {
                                        d.bg(theme::bg_row_active())
                                    })
                                    .when(is_blocked, |d| d.opacity(0.45))
                                    .when(!is_blocked && played, |d| d.opacity(0.55))
                                    .when(!is_jam_guest, |d| {
                                        d.hover(|s| s.bg(theme::bg_row_hover()))
                                            .cursor_pointer()
                                    })
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            if let Some(t) = this.ui.queue.get(i).cloned() {
                                                this.open_queue_track_context_menu(
                                                    t,
                                                    i,
                                                    q_rev,
                                                    ev.position,
                                                    cx,
                                                );
                                            }
                                        }),
                                    )
                                    .when(!is_jam_guest, |d| {
                                        d.on_click(cx.listener(move |this, _, _, cx| {
                                            if this.ui.jam.role == noctune_core::JamRole::Guest {
                                                this.show_toast(
                                                    "В режиме Jam гостя переключение треков доступно хосту",
                                                );
                                                cx.notify();
                                                return;
                                            }
                                            let c = this.core.clone();
                                            this.rt.spawn(async move {
                                                c.jump_to_queue_index(i).await
                                            });
                                        }))
                                    })
                                    .child(self.cover_img(tr.cover_url(100), 38.0, 5.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .flex()
                                            .flex_col()
                                            .justify_center()
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .flex()
                                                    .items_center()
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .truncate()
                                                            .text_xs()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(if is_blocked_ym {
                                                                if self.is_liquid_glass() {
                                                                    theme::lg_danger_ink()
                                                                } else {
                                                                    theme::danger_red()
                                                                }
                                                            } else if cur {
                                                                theme::accent_gold()
                                                            } else {
                                                                theme::white()
                                                            })
                                                            .child(tr.display_title()),
                                                    )
                                                    .when_some(q_source_pill, |d, (lbl, is_yt)| {
                                                        d.child(self.render_source_pill(
                                                            lbl,
                                                            is_yt,
                                                            lbl == "FLAC",
                                                        ))
                                                    })
                                                    .when(is_blocked_ym, |d| {
                                                        d.child(self.blocked_track_badge())
                                                    })
                                                    .when(is_ai, |d| {
                                                        d.child(
                                                            div()
                                                                .flex_shrink_0()
                                                                .px_1()
                                                                .rounded(px(4.))
                                                                .bg(theme::with_alpha(
                                                                    theme::accent_secondary(),
                                                                    0.16,
                                                                ))
                                                                .text_size(self.spx(9.5))
                                                                .font_weight(FontWeight::BOLD)
                                                                .text_color(theme::accent_secondary())
                                                                .child("✦ AI"),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_xs()
                                                    .text_color(theme::text_secondary())
                                                    .child(tr.artist_names()),
                                            ),
                                    )
                                    .child(right_cluster)
                                    .when_some(reorder_overlay, |d, pill| d.child(pill)),
                            ),
                    );
                }
                if q_bot_pad > 0.5 {
                    q_list = q_list.child(div().h(px(q_bot_pad)).flex_shrink_0());
                }
                col = col.child(q_list);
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
                                this.confirm_reset_eq = false;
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

                // Mini 32-band frequency curve + live RTA spectrum backdrop right inside the side panel
                let is_lg = mode == noctune_cache::LayoutMode::LiquidGlass;
                let mut curve_bars = div()
                    .relative()
                    .h(self.spx(52.))
                    .px_2()
                    .py_1p5()
                    .rounded(px(8.))
                    .bg(if is_lg {
                        rgba(0x0000002c).into()
                    } else {
                        theme::bg_card()
                    })
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .when(self.ui.settings.modules.visualizer, |d| {
                        d.child(crate::visualizer::render_eq_rta(
                            &self.visualizer_state,
                            theme::accent_gold(),
                        ))
                    });
                for &db in &gains_norm {
                    let safe_db = if db.is_finite() {
                        db.clamp(-12.0, 12.0)
                    } else {
                        0.0
                    };
                    let n = ((safe_db + 12.0) / 24.0).clamp(0.0, 1.0);
                    let (top_f, h_f, col) = if safe_db.abs() < 0.05 {
                        (0.48, 0.04, muted_ink)
                    } else if safe_db > 0.0 {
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
                                        muted_ink
                                    }),
                            ),
                    );
                }

                // Preamp ("Усиление") control (-12 .. +6 dB)
                let preamp_norm = ((eq.preamp_db + 12.0) / 18.0).clamp(0.0, 1.0);
                let preamp_row = div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(self.spx(60.))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_secondary())
                            .child("Усиление"),
                    )
                    .child(bar_slider(
                        "eq_preamp_sl",
                        preamp_norm,
                        16.0,
                        theme::white(),
                        theme::bg_chip(),
                        None,
                        cx.listener(|this, &ratio: &f32, _, cx| {
                            if !ratio.is_finite() {
                                return;
                            }
                            this.confirm_reset_eq = false;
                            let mut next = this.ui.settings.eq.clone();
                            next.ensure_32();
                            next.preamp_db =
                                (((ratio.clamp(0.0, 1.0) * 18.0 - 12.0) * 2.0).round() / 2.0)
                                    .clamp(-12.0, 6.0);
                            next.enabled = true;
                            next.preset_name = "Свой".into();
                            this.core.set_eq(next.clone());
                            this.ui.settings.eq = next;
                            cx.notify();
                        }),
                    ))
                    .child(
                        div()
                            .id("eq_preamp_rst")
                            .w(self.spx(38.))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_xs()
                            .cursor_pointer()
                            .text_color(if eq.preamp_db.abs() > 0.1 {
                                theme::white()
                            } else {
                                muted_ink
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.confirm_reset_eq = false;
                                if this.ui.settings.eq.preamp_db.is_finite()
                                    && this.ui.settings.eq.preamp_db.abs() < 0.05
                                {
                                    return;
                                }
                                let mut next = this.ui.settings.eq.clone();
                                next.ensure_32();
                                next.preamp_db = 0.0;
                                next.preset_name = "Свой".into();
                                this.core.set_eq(next.clone());
                                this.ui.settings.eq = next;
                                cx.notify();
                            }))
                            .child(format!(
                                "{:+.1}",
                                if eq.preamp_db.is_finite() && eq.preamp_db.abs() >= 0.05 {
                                    eq.preamp_db
                                } else {
                                    0.0
                                }
                            )),
                    );

                let mut bands = div().flex().flex_col().gap_1p5();
                let expanded = self.eq_expanded;
                let ranges: Vec<_> = if expanded {
                    (0..EQ_BANDS_HZ.len()).map(|i| (i, i + 1, EQ_BAND_LABELS[i])).collect()
                } else {
                    vec![(0, 9, "63"), (9, 13, "160"), (13, 16, "400"),
                         (16, 21, "1k"), (21, 26, "4k"), (26, 32, "12.5k")]
                };
                for (i, end, label) in ranges {
                    let db = gains_norm[i..end].iter().sum::<f32>() / (end - i) as f32;
                    let norm = ((db + 12.0) / 24.0).clamp(0.0, 1.0);
                    bands = bands.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .w(self.spx(36.))
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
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
                                    if !ratio.is_finite() {
                                        return;
                                    }
                                    this.confirm_reset_eq = false;
                                    let v =
                                        ((ratio.clamp(0.0, 1.0) * 24.0 - 12.0) * 2.0).round() / 2.0;
                                    let live_gains = this.ui.settings.eq.normalized_gains();
                                    let Some(delta) =
                                        compute_eq_group_delta(&live_gains, i, end, v)
                                    else {
                                        return;
                                    };
                                    if this.ui.settings.eq.enabled && delta.abs() < 0.05 {
                                        return;
                                    }
                                    let mut next = this.ui.settings.eq.clone();
                                    next.ensure_32();
                                    for (band, &gain) in live_gains.iter().enumerate().take(end).skip(i)
                                    {
                                        next.set_gain(band, (gain + delta).clamp(-12.0, 12.0));
                                    }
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
                                    .w(self.spx(36.))
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .text_xs()
                                    .cursor_pointer()
                                    .text_color(if db > 0.1 {
                                        theme::accent_gold()
                                    } else if db < -0.1 {
                                        rgb(0x4ea8ff).into()
                                    } else {
                                        muted_ink
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.confirm_reset_eq = false;
                                        let gains = this.ui.settings.eq.normalized_gains();
                                        let needs_reset = (i..end).any(|band| {
                                            let raw = this
                                                .ui
                                                .settings
                                                .eq
                                                .gains_db
                                                .get(band)
                                                .copied()
                                                .unwrap_or(0.0);
                                            !raw.is_finite()
                                                || gains.get(band).is_some_and(|g| g.abs() >= 0.05)
                                        });
                                        if !needs_reset {
                                            return;
                                        }
                                        let mut next = this.ui.settings.eq.clone();
                                        for band in i..end {
                                            next.set_gain(band, 0.0);
                                        }
                                        next.preset_name = "Свой".into();
                                        this.core.set_eq(next.clone());
                                        this.ui.settings.eq = next;
                                        cx.notify();
                                    }))
                                    .child(format!(
                                        "{:+.1}",
                                        if db.is_finite() && db.abs() >= 0.05 {
                                            db
                                        } else {
                                            0.0
                                        }
                                    )),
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
                            .child(macos_toggle("rp_eq_toggle", eq.enabled)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(self.action_chip(
                                "eq_open_studio",
                                "Консоль 32 полос ↗",
                                cx.listener(|this, _, _, cx| {
                                    this.navigate(Page::Eq, cx);
                                }),
                            ))
                            .child({
                                let confirming = self.confirm_reset_eq;
                                div()
                                    .id("eq_reset_all")
                                    .px_3()
                                    .py_1()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .whitespace_nowrap()
                                    .bg(if confirming {
                                        theme::danger_red()
                                    } else {
                                        theme::bg_chip()
                                    })
                                    .text_color(theme::white())
                                    .hover(move |s| {
                                        if confirming {
                                            s.opacity(0.88)
                                        } else {
                                            s.bg(theme::bg_chip_hover())
                                        }
                                    })
                                    .active(|s| s.opacity(0.75))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.confirm_reset_eq {
                                            this.confirm_reset_eq = false;
                                            let mut next = EqSettings::flat();
                                            next.enabled = this.ui.settings.eq.enabled;
                                            this.core.set_eq(next.clone());
                                            this.ui.settings.eq = next;
                                            this.show_toast("Эквалайзер сброшен в 0");
                                        } else {
                                            this.confirm_reset_eq = true;
                                            this.show_toast(
                                                "Нажми «Точно сбросить?» ещё раз, чтобы обнулить EQ",
                                            );
                                        }
                                        cx.notify();
                                    }))
                                    .child(if confirming {
                                        "Точно сбросить?"
                                    } else {
                                        "Сбросить в 0"
                                    })
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(self.spx(10.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(muted_ink)
                                    .child("Кривая EQ"),
                            )
                            .child(curve_bars),
                    )
                    .child(preamp_row)
                    .child(presets)
                    .child(bands)
                    .child(self.action_chip(
                        "eq_expand",
                        if expanded { "Свернуть до 6 полос" } else { "Расширить до 32 полос" },
                        cx.listener(|this, _, _, cx| {
                            this.eq_expanded = !this.eq_expanded;
                            cx.notify();
                        }),
                    ))
            }
        };

        let tab_fade = 0.45 + 0.55 * theme::smoothstep(self.right_tab_anim);

        if mode == noctune_cache::LayoutMode::MobileHub && effective_tab == RightTab::Library {
            self.render_library_panel(true, cx).into_any_element()
        } else if effective_tab == RightTab::Lyrics {
            let show_translate = self.ui.settings.modules.lyrics_plus && !self.is_youtube_only();
            let show_pip = self.ui.settings.modules.pip_lyrics;
            let translate_active = self.lyrics_translate_enabled || self.lyrics_translating;
            let translate_label = if self.lyrics_translating {
                "Перевожу…"
            } else {
                "Перевод"
            };
            let pip_active = self.pip_window.is_some();
            let has_lyrics_text = self
                .lyrics
                .as_ref()
                .is_some_and(|l| l.lines.iter().any(|x| !x.text.trim().is_empty()));

            let lyrics_view = self.render_lyrics_scroll(
                "right_lyrics_scroll",
                &self.lyrics_scroll,
                false,
                false,
                cx,
            );

            div()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex_shrink_0()
                        .px_3()
                        .py_1p5()
                        .border_b_1()
                        .border_color(theme::hairline())
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .when(has_lyrics_text, |d| {
                                    d.child(
                                        div()
                                            .id("lyr_copy_btn")
                                            .px_2()
                                            .py_0p5()
                                            .rounded(px(6.))
                                            .bg(theme::bg_chip())
                                            .hover(|s| {
                                                s.bg(theme::bg_chip_hover())
                                                    .text_color(theme::white())
                                            })
                                            .active(|s| s.opacity(0.75))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .whitespace_nowrap()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme::text_secondary())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Some(ref lyr) = this.lyrics {
                                                    let text: String = lyr
                                                        .lines
                                                        .iter()
                                                        .map(|l| l.text.trim())
                                                        .filter(|s| !s.is_empty())
                                                        .collect::<Vec<_>>()
                                                        .join("\n");
                                                    if !text.is_empty() {
                                                        cx.write_to_clipboard(
                                                            gpui::ClipboardItem::new_string(text),
                                                        );
                                                        this.show_toast("Текст скопирован");
                                                        cx.notify();
                                                    }
                                                }
                                            }))
                                            .child(icon(Icon::Copy, self.s(12.0), theme::text_secondary()))
                                            .child("Копировать"),
                                    )
                                })
                                .child(
                                    div()
                                        .id("lyr_fs_btn")
                                        .px_2()
                                        .py_0p5()
                                        .rounded(px(6.))
                                        .bg(theme::bg_chip())
                                        .hover(|s| {
                                            s.bg(theme::bg_chip_hover())
                                                .text_color(theme::white())
                                        })
                                        .active(|s| s.opacity(0.75))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .whitespace_nowrap()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::text_secondary())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.fullscreen = true;
                                            this.karaoke_focus = true;
                                            this.lyrics_user_cooldown = 0.0;
                                            this.ensure_lyrics_for_current();
                                            cx.notify();
                                        }))
                                        .child(icon(Icon::Fullscreen, self.s(12.0), theme::text_secondary()))
                                        .child("Во весь экран"),
                                ),
                        )
                        .when(show_translate || show_pip, |d| {
                            d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2p5()
                                    .when(show_translate, |r| {
                                        r.child(
                                            div()
                                                .id("lyr_translate_btn")
                                                .whitespace_nowrap()
                                                .py_0p5()
                                                .cursor_pointer()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(if translate_active {
                                                    theme::accent_gold()
                                                } else {
                                                    muted_ink
                                                })
                                                .when(translate_active, |d| d.underline())
                                                .hover(|s| {
                                                    if translate_active {
                                                        s
                                                    } else {
                                                        s.text_color(theme::white())
                                                    }
                                                })
                                                .active(|s| s.opacity(0.75))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.request_lyrics_translation(cx);
                                                }))
                                                .child(translate_label),
                                        )
                                    })
                                    .when(show_pip, |r| {
                                        r.child(
                                            div()
                                                .id("lyr_pip_btn")
                                                .whitespace_nowrap()
                                                .py_0p5()
                                                .cursor_pointer()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(if pip_active {
                                                    theme::accent_gold()
                                                } else {
                                                    muted_ink
                                                })
                                                .when(pip_active, |d| d.underline())
                                                .hover(|s| {
                                                    if pip_active {
                                                        s
                                                    } else {
                                                        s.text_color(theme::white())
                                                    }
                                                })
                                                .active(|s| s.opacity(0.75))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.toggle_pip_lyrics(cx);
                                                }))
                                                .child("PiP"),
                                        )
                                    }),
                            )
                        }),
                )
                .child(lyrics_view)
                .into_any_element()
        } else {
            div()
                .id("right_panel_scroll")
                .track_scroll(&self.right_scroll)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(
                    div()
                        .w_full()
                        .min_h_full()
                        .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                            if this.right_scroll.on_wheel(ev) {
                                cx.stop_propagation();
                                cx.notify();
                            }
                        }))
                        .opacity(tab_fade)
                        .child(content),
                )
                .into_any_element()
        }
    }

    /// Picks a crisp 600px cover when the right-panel artwork exceeds 300px wide, seamlessly
    /// displaying the already-cached 300/400px image while the 600px image fetches so widening
    /// the right panel never flashes blank.
    pub(super) fn best_right_panel_cover_url(
        &self,
        track: &noctune_api::Track,
        rendered_px: f32,
    ) -> Option<String> {
        if rendered_px > 300.0
            && let Some(u600) = track.cover_url(600)
        {
            if self.cover_paths.contains_key(&u600) {
                return Some(u600);
            }
            if self.requested_covers.borrow_mut().insert(u600.clone()) {
                self.pending_covers.borrow_mut().push(u600);
            }
        }
        track
            .cover_url(400)
            .filter(|u| self.cover_paths.contains_key(u))
            .or_else(|| track.cover_url(300))
            .or_else(|| track.cover_url(400))
    }
}

/// Computes the unscaled square cover size for the right-panel "Сейчас" artwork so it fills
/// the full available inner width (`panel_w - 32px * ui_scale` for `.px_4()`) across all themes
/// without an artificial 300–320px ceiling.
pub(super) fn compute_right_panel_cover_unscaled(panel_w: f32, ui_scale: f32) -> f32 {
    let scale = if ui_scale.is_finite() && ui_scale > 0.1 {
        ui_scale
    } else {
        1.0
    };
    let inner_w = (panel_w - 32.0 * scale).max(96.0);
    inner_w / scale
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn dummy_track(id: &str) -> noctune_api::Track {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "title": format!("Track {id}"),
        }))
        .expect("valid dummy track")
    }

    fn dummy_analysis(bpm: f32, camelot: &str) -> noctune_audio::TrackDjAnalysis {
        let mut a = noctune_audio::TrackDjAnalysis::fallback(180.0);
        a.bpm = bpm;
        a.camelot = camelot.to_string();
        a
    }

    #[test]
    fn parse_queue_dj_cells_splits_bpm_and_camelot_and_rejects_invalid_bpm() {
        assert_eq!(
            parse_queue_dj_cells(115.0, ""),
            Some(QueueDjCells {
                bpm: "115".into(),
                camelot: None,
            })
        );
        assert_eq!(
            parse_queue_dj_cells(115.4, "   "),
            Some(QueueDjCells {
                bpm: "115".into(),
                camelot: None,
            })
        );
        assert_eq!(
            parse_queue_dj_cells(127.6, "8A"),
            Some(QueueDjCells {
                bpm: "128".into(),
                camelot: Some("8A".into()),
            })
        );
        assert_eq!(
            parse_queue_dj_cells(95.0, " 11B "),
            Some(QueueDjCells {
                bpm: "95".into(),
                camelot: Some("11B".into()),
            })
        );
        assert_eq!(parse_queue_dj_cells(0.0, "8A"), None);
        assert_eq!(parse_queue_dj_cells(-120.0, ""), None);
        assert_eq!(parse_queue_dj_cells(0.2, ""), None);
        assert_eq!(parse_queue_dj_cells(f32::NAN, "8A"), None);
        assert_eq!(parse_queue_dj_cells(f32::INFINITY, ""), None);
    }

    #[test]
    fn queue_dj_columns_keep_separate_bpm_and_camelot_slots_and_exact_overlay_offset() {
        let queue = vec![dummy_track("1"), dummy_track("2"), dummy_track("3")];
        let mut analyses = HashMap::new();

        let empty = QueueDjColumns::from_queue(&queue, &analyses);
        assert!(!empty.show_bpm && !empty.show_camelot);
        assert_eq!(empty.right_cluster_width(), QUEUE_TRAILING_SLOT_W);
        assert_eq!(
            empty.reorder_overlay_right_offset(),
            QUEUE_ROW_PX_W + QUEUE_TRAILING_SLOT_W + QUEUE_REORD_GAP_W
        );

        analyses.insert("1".into(), dummy_analysis(0.0, ""));
        analyses.insert("2".into(), dummy_analysis(f32::NAN, "8A"));
        assert_eq!(QueueDjColumns::from_queue(&queue, &analyses), empty);

        // BPM-only queue (e.g. Rotor Wave tracks without Camelot) allocates only BPM column
        analyses.insert("2".into(), dummy_analysis(115.0, ""));
        let bpm_only = QueueDjColumns::from_queue(&queue, &analyses);
        assert!(bpm_only.show_bpm && !bpm_only.show_camelot);
        assert_eq!(
            bpm_only.right_cluster_width(),
            QUEUE_BPM_COL_W + QUEUE_BPM_TO_TRAILING_GAP_W + QUEUE_TRAILING_SLOT_W
        );

        // Mixed queue (BPM-only + Camelot tracks) allocates separate Camelot column so BPM digits
        // stay in one fixed vertical column instead of shifting by Camelot text width.
        analyses.insert("3".into(), dummy_analysis(128.0, "8A"));
        let mixed = QueueDjColumns::from_queue(&queue, &analyses);
        assert!(mixed.show_bpm && mixed.show_camelot);
        assert_eq!(
            mixed.right_cluster_width(),
            QUEUE_BPM_COL_W
                + QUEUE_CAMELOT_GAP_W
                + QUEUE_CAMELOT_COL_W
                + QUEUE_BPM_TO_TRAILING_GAP_W
                + QUEUE_TRAILING_SLOT_W
        );
        assert_eq!(
            mixed.reorder_overlay_right_offset(),
            QUEUE_ROW_PX_W + mixed.right_cluster_width() + QUEUE_REORD_GAP_W
        );
    }

    #[test]
    fn right_panel_cover_scales_to_full_inner_width_without_artificial_cap() {
        // Container padding is `.px_4()` = `32px * ui_scale` total; cover must fill
        // `panel_w - 32px * ui_scale` across narrow, wide, and maximum panel widths (up to 540px).
        assert!((compute_right_panel_cover_unscaled(300.0, 1.0) - 268.0).abs() < 1e-3);
        assert!((compute_right_panel_cover_unscaled(420.0, 1.0) - 388.0).abs() < 1e-3);
        assert!((compute_right_panel_cover_unscaled(540.0, 1.0) - 508.0).abs() < 1e-3);
        assert!((compute_right_panel_cover_unscaled(500.0, 1.25) - 368.0).abs() < 1e-2);
        assert!((compute_right_panel_cover_unscaled(400.0, 1.5) - 234.6667).abs() < 1e-2);
    }

    #[test]
    fn format_deck_summary_rejects_non_positive_and_nan_bpm() {
        let valid_a = dummy_analysis(124.0, "8A");
        let valid_b = dummy_analysis(126.0, "9A");
        let zero = dummy_analysis(0.0, "8A");
        let nan = dummy_analysis(f32::NAN, "9A");
        let tiny = dummy_analysis(0.2, "8A");
        assert_eq!(
            format_deck_summary(Some(&valid_a), Some(&valid_b)),
            "124 BPM 8A  →  126 BPM 9A"
        );
        assert_eq!(
            format_deck_summary(Some(&zero), Some(&nan)),
            "Плавное сведение с разделением вокала"
        );
        assert_eq!(
            format_deck_summary(Some(&tiny), Some(&zero)),
            "Плавное сведение с разделением вокала"
        );
        assert_eq!(
            format_deck_summary(Some(&valid_a), Some(&zero)),
            "Сейчас: 124 BPM 8A"
        );
        assert_eq!(
            format_deck_summary(Some(&nan), Some(&valid_b)),
            "Далее: 126 BPM 9A"
        );
    }

    #[test]
    fn format_queue_remaining_handles_overflow_and_non_finite_durations() {
        let now = chrono::Local::now();
        let (dur, finish) = format_queue_remaining_and_finish(125.0, 240.0, 1.0, now)
            .expect("normal remaining time");
        assert_eq!(dur, "6 мин 05 с");
        assert_eq!(finish.len(), 5);

        assert!(format_queue_remaining_and_finish(f64::NAN, f64::INFINITY, 1.0, now).is_some());
        let (capped, _) = format_queue_remaining_and_finish(u64::MAX as f64, u64::MAX as f64, 0.0, now)
            .expect("clamped remaining time");
        assert_eq!(capped, "8760 ч 00 мин");
    }

    #[test]
    fn queue_virtual_window_clamps_stale_scroll_on_queue_shrink() {
        // Long queue scrolled to bottom shrinks from 500 -> 5 tracks
        let (start, end) = queue_virtual_window(5, 25_000.0, 200.0, 700.0, 54.0, 6);
        assert_eq!((start, end), (0, 5));

        // Shrinks from 500 -> 50 tracks: must cover the bottom viewport, never 0 rows
        let (start, end) = queue_virtual_window(50, 25_000.0, 200.0, 700.0, 54.0, 6);
        assert!(start < end && end == 50);

        // Empty queue returns empty range
        assert_eq!(queue_virtual_window(0, 500.0, 200.0, 700.0, 54.0, 6), (0, 0));

        // Non-finite scroll resets safely
        assert_eq!(queue_virtual_window(20, f32::NAN, 200.0, 700.0, 54.0, 6).0, 0);
    }

    #[test]
    fn compute_eq_group_delta_uses_live_average_and_preserves_offsets() {
        let mut gains = vec![0.0, 4.0];
        let d1 = compute_eq_group_delta(&gains, 0, 2, 5.0).expect("delta 1");
        assert!((d1 - 3.0).abs() < 1e-4);
        for g in &mut gains {
            *g = (*g + d1).clamp(-12.0, 12.0);
        }
        // Repeated event with the same target before re-render must not overshoot.
        let d2 = compute_eq_group_delta(&gains, 0, 2, 5.0).expect("delta 2");
        assert!(d2.abs() < 1e-4);

        // Dragging to ceiling and back must preserve the 4 dB relative offset.
        let d_up = compute_eq_group_delta(&gains, 0, 2, 12.0).expect("delta up");
        for g in &mut gains {
            *g += d_up;
        }
        assert!((gains[0] - 8.0).abs() < 1e-4 && (gains[1] - 12.0).abs() < 1e-4);
        let d_back = compute_eq_group_delta(&gains, 0, 2, 5.0).expect("delta back");
        for g in &mut gains {
            *g += d_back;
        }
        assert!((gains[0] - 3.0).abs() < 1e-4 && (gains[1] - 7.0).abs() < 1e-4);
        assert_eq!(compute_eq_group_delta(&gains, 0, 2, f32::NAN), None);
    }
}
