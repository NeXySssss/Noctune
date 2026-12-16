use super::types::*;
use super::YmApp;
use crate::icons::{icon, Icon};
use crate::theme;
use crate::widgets::compact_toggle;
use gpui::{
    div, linear_color_stop, linear_gradient, prelude::*, px, rgba, ClipboardItem, Context,
    FontWeight, Hsla, SharedString,
};
use std::path::PathBuf;
use ym_cache::ModulesConfig;
use ym_core::{CombineMode, JamRole};

const TOTAL_MODULES: usize = 19;

/// Readable foreground ink (dark on bright accents like Gold/Amber, white on Crimson/Violet).
fn accent_ink(accent: Hsla) -> Hsla {
    if accent.l > 0.58 {
        theme::text_dark()
    } else {
        theme::white()
    }
}

fn count_active_modules(m: &ModulesConfig) -> usize {
    let flags = [
        m.speed_pitch,
        m.ab_loop,
        m.sleep_timer,
        m.prefer_original_tracks,
        m.power_bar,
        m.visualizer,
        m.cat_jam,
        m.pip_lyrics,
        m.lyrics_plus,
        m.listening_stats,
        m.queue_time,
        m.dj_info_credits,
        m.tagify,
        m.playlist_tools,
        m.bookmarks_enabled,
        m.trashbin,
        m.jam_enabled,
        m.dynamic_lights,
    ];
    // +1 for the built-in Backup module (always active)
    flags.into_iter().filter(|&on| on).count() + 1
}

fn format_countdown_secs(secs: i64) -> String {
    let s = secs.max(0) as u64;
    let h = s / 3600;
    let m = (s % 3600) / 60;
    let rem = s % 60;
    if h > 0 {
        format!("{h}:{m:02}:{rem:02}")
    } else {
        format!("{m}:{rem:02}")
    }
}

fn format_pitch_label(pitch: f32) -> String {
    if pitch.abs() < 0.05 {
        "0 st".to_string()
    } else {
        format!("{pitch:+.0} st")
    }
}

fn expand_tilde(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(trimmed)
}

fn section_header(ic: Icon, title: &'static str, active_meta: String) -> gpui::Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(icon(ic, 14.0, theme::text_muted()))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::white())
                                .child(title),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .whitespace_nowrap()
                        .child(active_meta),
                ),
        )
        .child(div().w_full().h(px(1.)).bg(theme::hairline()))
}

fn card_shell() -> gpui::Div {
    div()
        .w_full()
        .p_4()
        .rounded(px(10.))
        .bg(theme::bg_card())
        .border_1()
        .border_color(theme::hairline())
        .flex()
        .flex_col()
        .gap_3()
}

fn two_col(wide: bool, left: gpui::Div, right: gpui::Div) -> gpui::Div {
    if wide {
        div()
            .w_full()
            .flex()
            .items_stretch()
            .gap_2p5()
            .child(div().flex_1().min_w_0().flex().child(left))
            .child(div().flex_1().min_w_0().flex().child(right))
    } else {
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2p5()
            .child(left)
            .child(right)
    }
}

fn status_badge(label: impl Into<SharedString>, active: bool, accent: Hsla) -> gpui::Div {
    div()
        .px_2()
        .h(px(22.))
        .rounded(px(6.))
        .bg(if active {
            theme::with_alpha(accent, 0.14)
        } else {
            rgba(0xffffff0a).into()
        })
        .border_1()
        .border_color(if active {
            theme::with_alpha(accent, 0.34)
        } else {
            theme::hairline()
        })
        .flex()
        .items_center()
        .gap_1p5()
        .flex_shrink_0()
        .child(
            div()
                .size(px(5.))
                .rounded_full()
                .bg(if active { accent } else { theme::text_muted() }),
        )
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(if active {
                    theme::white()
                } else {
                    theme::text_secondary()
                })
                .whitespace_nowrap()
                .child(label.into()),
        )
}

impl YmApp {
    fn resolve_track_label(&self, track_id: &str) -> String {
        if let Some(ref cur) = self.ui.current_track {
            if cur.id == track_id {
                return format!("{} — {}", cur.display_title(), cur.artist_names());
            }
        }
        for list in [
            self.ui.queue.as_slice(),
            self.ui.liked_tracks.as_slice(),
            self.ui.history_tracks.as_slice(),
        ] {
            if let Some(tr) = list.iter().find(|t| t.id == track_id) {
                return format!("{} — {}", tr.display_title(), tr.artist_names());
            }
        }
        format!("ID {track_id}")
    }

    fn resolve_combine_pair(&self) -> (Option<(u64, u64)>, Option<(u64, u64)>) {
        let pls = &self.ui.playlists;
        let has_key = |k: (u64, u64)| pls.iter().any(|p| p.owner_uid() == k.0 && p.kind == k.1);
        let a = self
            .combine_pl_a
            .filter(|&k| has_key(k))
            .or_else(|| pls.first().map(|p| (p.owner_uid(), p.kind)));
        let b = self
            .combine_pl_b
            .filter(|&k| has_key(k))
            .or_else(|| {
                pls.get(1)
                    .or_else(|| pls.first())
                    .map(|p| (p.owner_uid(), p.kind))
            });
        (a, b)
    }

    fn module_toggle_header(
        &self,
        row_id: &'static str,
        toggle_id: &'static str,
        ic: Icon,
        title: &'static str,
        subtitle: impl Into<SharedString>,
        enabled: bool,
        field: fn(&mut ModulesConfig) -> &mut bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let accent = theme::accent_gold();
        div()
            .w_full()
            .flex()
            .items_start()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_start()
                    .gap_2p5()
                    .child(
                        div()
                            .mt(px(1.))
                            .size(px(28.))
                            .rounded(px(7.))
                            .bg(if enabled {
                                theme::with_alpha(accent, 0.12)
                            } else {
                                rgba(0xffffff08).into()
                            })
                            .border_1()
                            .border_color(if enabled {
                                theme::with_alpha(accent, 0.28)
                            } else {
                                theme::hairline()
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .child(icon(
                                ic,
                                14.0,
                                if enabled { accent } else { theme::text_muted() },
                            )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::white())
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child(subtitle.into()),
                            ),
                    ),
            )
            .child(
                div()
                    .id(row_id)
                    .mt(px(2.))
                    .flex_shrink_0()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let next = !*field(&mut this.ui.settings.modules);
                        *field(&mut this.ui.settings.modules) = next;
                        this.core.mutate_modules(move |m| *field(m) = next);
                        cx.notify();
                    }))
                    .child(compact_toggle(toggle_id, enabled)),
            )
    }

    fn render_module_input(
        &self,
        id: &'static str,
        label: &'static str,
        field: ActiveField,
        value: &str,
        placeholder: &'static str,
        secret: bool,
        clear_fn: fn(&mut Self),
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let accent = theme::accent_gold();
        let focused = self.active_field == field;
        let recessed = rgba(0x0c0c0fdd);

        let display_text = if value.is_empty() {
            if focused {
                format!("{placeholder}|")
            } else {
                placeholder.to_string()
            }
        } else if focused {
            format!("{value}|")
        } else if secret {
            let char_count = value.chars().count();
            if char_count > 8 {
                let tail: String = value
                    .chars()
                    .skip(char_count.saturating_sub(4))
                    .collect();
                format!("••••••••••••{tail}")
            } else {
                "••••••••".to_string()
            }
        } else {
            value.to_string()
        };

        let mut wrap = div().flex_1().min_w_0().flex().flex_col().gap_1();
        if !label.is_empty() {
            wrap = wrap.child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text_secondary())
                    .child(label),
            );
        }

        let clear_id = SharedString::from(format!("{id}_clr"));
        wrap.child(
            div()
                .id(id)
                .w_full()
                .h(px(34.))
                .px_3()
                .rounded(px(7.))
                .bg(recessed)
                .border_1()
                .border_color(if focused {
                    theme::with_alpha(accent, 0.55)
                } else {
                    theme::hairline()
                })
                .cursor_text()
                .flex()
                .items_center()
                .gap_2()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.active_field = field;
                    this.focus_handle.focus(window, cx);
                    cx.notify();
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(if value.is_empty() {
                            theme::text_muted()
                        } else {
                            theme::white()
                        })
                        .child(display_text),
                )
                .when(!value.is_empty(), |d| {
                    d.child(
                        div()
                            .id(clear_id)
                            .p_1()
                            .rounded(px(5.))
                            .hover(|s| s.bg(rgba(0xffffff1a)))
                            .cursor_pointer()
                            .flex_shrink_0()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                clear_fn(this);
                                cx.notify();
                            }))
                            .child(icon(Icon::Close, 11.0, theme::text_muted())),
                    )
                }),
        )
    }

    fn render_combine_playlist_picker(
        &self,
        is_a: bool,
        selected: Option<(u64, u64)>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let accent = theme::accent_gold();
        let ink = accent_ink(accent);
        let pls = &self.ui.playlists;
        let tag = if is_a { "Плейлист A" } else { "Плейлист B" };
        let prev_id = if is_a {
            "mod_comb_a_prev"
        } else {
            "mod_comb_b_prev"
        };
        let next_id = if is_a {
            "mod_comb_a_next"
        } else {
            "mod_comb_b_next"
        };

        let cur_idx = selected.and_then(|(o, k)| {
            pls.iter()
                .position(|p| p.owner_uid() == o && p.kind == k)
        });
        let cur_label = cur_idx
            .and_then(|i| pls.get(i))
            .map(|p| format!("{} ({})", truncate(&p.title, 26), p.track_count))
            .unwrap_or_else(|| "Не выбран".to_string());
        let idx_badge = cur_idx
            .map(|i| format!("{}/{}", i + 1, pls.len()))
            .unwrap_or_else(|| "—".to_string());

        let mut box_el = div()
            .flex_1()
            .min_w_0()
            .p_2p5()
            .rounded(px(8.))
            .bg(rgba(0xffffff08))
            .border_1()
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
                            .text_color(theme::text_secondary())
                            .whitespace_nowrap()
                            .child(tag),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .whitespace_nowrap()
                            .child(idx_badge),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .id(prev_id)
                            .size(px(28.))
                            .rounded(px(6.))
                            .bg(theme::bg_chip())
                            .hover(|s| s.bg(theme::bg_chip_hover()))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let len = this.ui.playlists.len();
                                if len == 0 {
                                    return;
                                }
                                let (cur_a, cur_b) = this.resolve_combine_pair();
                                let cur = if is_a { cur_a } else { cur_b };
                                let idx = cur
                                    .and_then(|(o, k)| {
                                        this.ui
                                            .playlists
                                            .iter()
                                            .position(|p| p.owner_uid() == o && p.kind == k)
                                    })
                                    .unwrap_or(0);
                                let prev = if idx == 0 { len - 1 } else { idx - 1 };
                                let p = &this.ui.playlists[prev];
                                let key = Some((p.owner_uid(), p.kind));
                                if is_a {
                                    this.combine_pl_a = key;
                                } else {
                                    this.combine_pl_b = key;
                                }
                                cx.notify();
                            }))
                            .child(icon(Icon::Back, 13.0, theme::white())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(28.))
                            .px_2p5()
                            .rounded(px(6.))
                            .bg(rgba(0x0c0c0fdd))
                            .border_1()
                            .border_color(theme::hairline())
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::white())
                                    .child(cur_label),
                            ),
                    )
                    .child(
                        div()
                            .id(next_id)
                            .size(px(28.))
                            .rounded(px(6.))
                            .bg(theme::bg_chip())
                            .hover(|s| s.bg(theme::bg_chip_hover()))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let len = this.ui.playlists.len();
                                if len == 0 {
                                    return;
                                }
                                let (cur_a, cur_b) = this.resolve_combine_pair();
                                let cur = if is_a { cur_a } else { cur_b };
                                let idx = cur
                                    .and_then(|(o, k)| {
                                        this.ui
                                            .playlists
                                            .iter()
                                            .position(|p| p.owner_uid() == o && p.kind == k)
                                    })
                                    .unwrap_or(0);
                                let next = (idx + 1) % len;
                                let p = &this.ui.playlists[next];
                                let key = Some((p.owner_uid(), p.kind));
                                if is_a {
                                    this.combine_pl_a = key;
                                } else {
                                    this.combine_pl_b = key;
                                }
                                cx.notify();
                            }))
                            .child(icon(Icon::Forward, 13.0, theme::white())),
                    ),
            );

        if !pls.is_empty() {
            let mut chips = div().w_full().flex().flex_wrap().gap_1p5();
            for (idx, pl) in pls.iter().take(12).enumerate() {
                let owner = pl.owner_uid();
                let kind = pl.kind;
                let is_sel = selected == Some((owner, kind));
                let chip_id = SharedString::from(format!(
                    "mod_comb_{}_ch_{idx}",
                    if is_a { "a" } else { "b" }
                ));
                let chip_label = truncate(&pl.title, 18);
                chips = chips.child(
                    div()
                        .id(chip_id)
                        .h(px(24.))
                        .px_2()
                        .rounded(px(6.))
                        .bg(if is_sel { accent } else { theme::bg_chip() })
                        .hover(move |s| {
                            s.bg(if is_sel {
                                theme::accent_gold_hover()
                            } else {
                                theme::bg_chip_hover()
                            })
                        })
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if is_a {
                                this.combine_pl_a = Some((owner, kind));
                            } else {
                                this.combine_pl_b = Some((owner, kind));
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(if is_sel {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(if is_sel { ink } else { theme::text_secondary() })
                                .whitespace_nowrap()
                                .child(chip_label),
                        ),
                );
            }
            box_el = box_el.child(chips);
        }

        box_el
    }

    // ─────────────────────────── Section 1: Audio & Playback ───────────────────────────

    fn render_speed_pitch_card(&self, cx: &mut Context<Self>) -> gpui::Div {
        let m = &self.ui.settings.modules;
        let accent = theme::accent_gold();
        let accent_hover = theme::accent_gold_hover();
        let ink = accent_ink(accent);

        let cur_speed = if self.ui.playback_speed > 0.1 {
            self.ui.playback_speed
        } else {
            1.0
        };
        let cur_pitch = self.ui.pitch_semitones;
        let modified = (cur_speed - 1.0).abs() > 0.01 || cur_pitch.abs() > 0.05;
        let readout = format!("{cur_speed:.2}× · {}", format_pitch_label(cur_pitch));

        let speed_presets: [(&'static str, &'static str, f32); 5] = [
            ("mod_sp_080", "0.8× Slowed", 0.80),
            ("mod_sp_085", "0.85×", 0.85),
            ("mod_sp_100", "1.0× Норма", 1.00),
            ("mod_sp_115", "1.15×", 1.15),
            ("mod_sp_125", "1.25× Nightcore", 1.25),
        ];

        let mut speed_row = div().flex().items_center().flex_wrap().gap_1p5().child(
            div()
                .w(px(74.))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::text_muted())
                .whitespace_nowrap()
                .child("Скорость"),
        );
        for (id, label, val) in speed_presets {
            let active = (cur_speed - val).abs() < 0.015;
            speed_row = speed_row.child(
                div()
                    .id(id)
                    .h(px(28.))
                    .px_2p5()
                    .rounded(px(7.))
                    .bg(if active { accent } else { theme::bg_chip() })
                    .hover(move |s| {
                        s.bg(if active {
                            accent_hover
                        } else {
                            theme::bg_chip_hover()
                        })
                    })
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let pitch = this.ui.pitch_semitones;
                        this.core.set_speed_pitch(val, pitch);
                        this.ui.playback_speed = val;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if active { ink } else { theme::white() })
                            .whitespace_nowrap()
                            .child(label),
                    ),
            );
        }

        let pitch_steps: [(&'static str, &'static str, f32); 5] = [
            ("mod_pt_m2", "-2 st", -2.0),
            ("mod_pt_m1", "-1 st", -1.0),
            ("mod_pt_0", "0", 0.0),
            ("mod_pt_p1", "+1 st", 1.0),
            ("mod_pt_p2", "+2 st", 2.0),
        ];

        let mut pitch_row = div().flex().items_center().flex_wrap().gap_1p5().child(
            div()
                .w(px(74.))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::text_muted())
                .whitespace_nowrap()
                .child("Тональность"),
        );
        for (id, label, st) in pitch_steps {
            let active = (cur_pitch - st).abs() < 0.25;
            pitch_row = pitch_row.child(
                div()
                    .id(id)
                    .h(px(28.))
                    .px_2p5()
                    .rounded(px(7.))
                    .bg(if active { accent } else { theme::bg_chip() })
                    .hover(move |s| {
                        s.bg(if active {
                            accent_hover
                        } else {
                            theme::bg_chip_hover()
                        })
                    })
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let sp = if this.ui.playback_speed > 0.1 {
                            this.ui.playback_speed
                        } else {
                            1.0
                        };
                        this.core.set_speed_pitch(sp, st);
                        this.ui.playback_speed = sp;
                        this.ui.pitch_semitones = st;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if active { ink } else { theme::white() })
                            .whitespace_nowrap()
                            .child(label),
                    ),
            );
        }

        if modified {
            pitch_row = pitch_row.child(
                div()
                    .id("mod_sp_reset")
                    .ml_1()
                    .h(px(28.))
                    .px_2p5()
                    .rounded(px(7.))
                    .bg(rgba(0xffffff0a))
                    .border_1()
                    .border_color(theme::hairline())
                    .hover(|s| s.bg(theme::bg_chip_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.core.set_speed_pitch(1.0, 0.0);
                        this.ui.playback_speed = 1.0;
                        this.ui.pitch_semitones = 0.0;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_secondary())
                            .whitespace_nowrap()
                            .child("Сброс"),
                    ),
            );
        }

        card_shell()
            .child(self.module_toggle_header(
                "mod_tog_speed_pitch",
                "mod_sw_speed_pitch",
                Icon::Sliders,
                "Скорость и тон (Speed & Pitch)",
                "Нативный ресемплинг в реальном времени для Slowed / Nightcore и сдвига тональности.",
                m.speed_pitch,
                |cfg| &mut cfg.speed_pitch,
                cx,
            ))
            .child(
                div()
                    .pt_3()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(speed_row)
                            .child(status_badge(readout, modified, accent)),
                    )
                    .child(pitch_row),
            )
    }

    fn render_ab_loop_card(&self, cx: &mut Context<Self>) -> gpui::Div {
        let m = &self.ui.settings.modules;
        let accent = theme::accent_gold();
        let accent_hover = theme::accent_gold_hover();
        let ink = accent_ink(accent);

        let (ab_status, ab_active) = match (self.ui.ab_loop_a, self.ui.ab_loop_b) {
            (Some(a), Some(b)) => (
                format!("A {} — B {}", theme::format_mmss(a), theme::format_mmss(b)),
                true,
            ),
            (Some(a), None) => (format!("Точка A: {} (ждёт B)", theme::format_mmss(a)), true),
            (None, _) => ("Петля не задана".to_string(), false),
        };

        card_shell()
            .child(self.module_toggle_header(
                "mod_tog_ab_loop",
                "mod_sw_ab_loop",
                Icon::Repeat,
                "A–B петля",
                "Зацикливание выбранного фрагмента трека между точками A и B.",
                m.ab_loop,
                |cfg| &mut cfg.ab_loop,
                cx,
            ))
            .child(
                div()
                    .pt_3()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(status_badge(ab_status, ab_active, accent)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                div()
                                    .id("mod_ab_cycle")
                                    .h(px(30.))
                                    .px_3()
                                    .rounded(px(7.))
                                    .bg(if ab_active { accent } else { theme::bg_chip() })
                                    .hover(move |s| {
                                        s.bg(if ab_active {
                                            accent_hover
                                        } else {
                                            theme::bg_chip_hover()
                                        })
                                    })
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.core.cycle_ab_loop();
                                        let st = this.core.state.read();
                                        this.ui.ab_loop_a = st.ab_loop_a;
                                        this.ui.ab_loop_b = st.ab_loop_b;
                                        drop(st);
                                        cx.notify();
                                    }))
                                    .child(icon(
                                        Icon::Repeat,
                                        13.0,
                                        if ab_active { ink } else { theme::white() },
                                    ))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if ab_active {
                                                ink
                                            } else {
                                                theme::white()
                                            })
                                            .whitespace_nowrap()
                                            .child("Поставить A / B / Сброс"),
                                    ),
                            )
                            .when(self.ui.ab_loop_a.is_some(), |d| {
                                d.child(
                                    div()
                                        .id("mod_ab_clear")
                                        .h(px(30.))
                                        .px_2p5()
                                        .rounded(px(7.))
                                        .bg(rgba(0xffffff0a))
                                        .border_1()
                                        .border_color(theme::hairline())
                                        .hover(|s| s.bg(theme::bg_chip_hover()))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.core.clear_ab_loop();
                                            this.ui.ab_loop_a = None;
                                            this.ui.ab_loop_b = None;
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme::text_secondary())
                                                .whitespace_nowrap()
                                                .child("Очистить"),
                                        ),
                                )
                            }),
                    ),
            )
    }

    fn render_sleep_timer_card(&self, cx: &mut Context<Self>) -> gpui::Div {
        let m = &self.ui.settings.modules;
        let accent = theme::accent_gold();
        let accent_hover = theme::accent_gold_hover();
        let ink = accent_ink(accent);

        let now_ts = chrono::Utc::now().timestamp();
        let (timer_label, timer_active) = if self.ui.sleep_after_current {
            ("Пауза после трека".to_string(), true)
        } else if let Some(end_ts) = self.ui.sleep_timer_end_ts {
            let rem = (end_ts - now_ts).max(0);
            (format!("Осталось {}", format_countdown_secs(rem)), true)
        } else {
            ("Выключен".to_string(), false)
        };

        let is_off = !self.ui.sleep_after_current && self.ui.sleep_timer_end_ts.is_none();
        let mins_presets: [(&'static str, &'static str, u64); 4] = [
            ("mod_slp_15", "15 мин", 15),
            ("mod_slp_30", "30 мин", 30),
            ("mod_slp_45", "45 мин", 45),
            ("mod_slp_60", "60 мин", 60),
        ];

        let mut btns = div().flex().items_center().flex_wrap().gap_1p5().child(
            div()
                .id("mod_slp_off")
                .h(px(28.))
                .px_2p5()
                .rounded(px(7.))
                .bg(if is_off {
                    theme::bg_chip_hover()
                } else {
                    theme::bg_chip()
                })
                .hover(|s| s.bg(theme::bg_chip_hover()))
                .cursor_pointer()
                .flex()
                .items_center()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.core.set_sleep_timer_mins(None);
                    this.ui.sleep_timer_end_ts = None;
                    this.ui.sleep_after_current = false;
                    cx.notify();
                }))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if is_off {
                            theme::white()
                        } else {
                            theme::text_secondary()
                        })
                        .whitespace_nowrap()
                        .child("Выкл"),
                ),
        );

        for (id, label, mins) in mins_presets {
            btns = btns.child(
                div()
                    .id(id)
                    .h(px(28.))
                    .px_2p5()
                    .rounded(px(7.))
                    .bg(theme::bg_chip())
                    .hover(|s| s.bg(theme::bg_chip_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.core.set_sleep_timer_mins(Some(mins));
                        let st = this.core.state.read();
                        this.ui.sleep_timer_end_ts = st.sleep_timer_end_ts;
                        this.ui.sleep_after_current = false;
                        drop(st);
                        this.show_toast(format!("Таймер сна: {mins} мин"));
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::white())
                            .whitespace_nowrap()
                            .child(label),
                    ),
            );
        }

        let after_on = self.ui.sleep_after_current;
        btns = btns.child(
            div()
                .id("mod_slp_after")
                .h(px(28.))
                .px_2p5()
                .rounded(px(7.))
                .bg(if after_on { accent } else { theme::bg_chip() })
                .hover(move |s| {
                    s.bg(if after_on {
                        accent_hover
                    } else {
                        theme::bg_chip_hover()
                    })
                })
                .cursor_pointer()
                .flex()
                .items_center()
                .on_click(cx.listener(|this, _, _, cx| {
                    let next = !this.ui.sleep_after_current;
                    this.core.set_sleep_after_current(next);
                    this.ui.sleep_after_current = next;
                    if next {
                        this.ui.sleep_timer_end_ts = None;
                        this.show_toast("Пауза после текущего трека");
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .text_xs()
                        .font_weight(if after_on {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if after_on { ink } else { theme::white() })
                        .whitespace_nowrap()
                        .child("После трека"),
                ),
        );

        card_shell()
            .child(self.module_toggle_header(
                "mod_tog_sleep_timer",
                "mod_sw_sleep_timer",
                Icon::History,
                "Таймер сна",
                "Плавное затухание громкости и автоматическая пауза по таймеру.",
                m.sleep_timer,
                |cfg| &mut cfg.sleep_timer,
                cx,
            ))
            .child(
                div()
                    .pt_3()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(status_badge(timer_label, timer_active, accent)),
                    )
                    .child(btns),
            )
    }

    fn render_uncensor_card(&self, cx: &mut Context<Self>) -> gpui::Div {
        let m = &self.ui.settings.modules;
        let accent = theme::accent_gold();
        let accent_hover = theme::accent_gold_hover();
        let ink = accent_ink(accent);

        let mut overrides: Vec<(String, String)> = m
            .local_audio_overrides
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        overrides.sort_by(|a, b| a.0.cmp(&b.0));

        let cur_track = self.ui.current_track.clone();
        let uncensor_badge = self.ui.current_track_uncensor_badge.clone();

        let mut list = div().w_full().flex().flex_col().gap_1p5();
        if overrides.is_empty() {
            list = list.child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("Локальные подмены не настроены. Можно привязать свой FLAC/MP3 к любому треку."),
            );
        } else {
            for (idx, (tid, path)) in overrides.into_iter().enumerate() {
                let label = self.resolve_track_label(&tid);
                let del_id = SharedString::from(format!("mod_ov_del_{idx}"));
                let tid_rm = tid.clone();
                list = list.child(
                    div()
                        .w_full()
                        .px_3()
                        .py_2()
                        .rounded(px(7.))
                        .bg(rgba(0xffffff08))
                        .border_1()
                        .border_color(theme::hairline())
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::white())
                                        .child(label),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(theme::text_muted())
                                        .child(format!("#{tid} · {path}")),
                                ),
                        )
                        .child(
                            div()
                                .id(del_id)
                                .h(px(26.))
                                .px_2()
                                .rounded(px(6.))
                                .bg(theme::bg_chip())
                                .hover(|s| s.bg(theme::with_alpha(theme::danger_red(), 0.25)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap_1()
                                .flex_shrink_0()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.core.clear_local_audio_override(&tid_rm);
                                    this.ui
                                        .settings
                                        .modules
                                        .local_audio_overrides
                                        .remove(&tid_rm);
                                    cx.notify();
                                }))
                                .child(icon(Icon::Close, 11.0, theme::text_secondary()))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .whitespace_nowrap()
                                        .child("Удалить"),
                                ),
                        ),
                );
            }
        }

        card_shell()
            .child(self.module_toggle_header(
                "mod_tog_prefer_original",
                "mod_sw_prefer_original",
                Icon::Note,
                "Предпочитать оригинальные / Explicit версии из каталога Яндекса",
                "Проверяет track.substituted и ищет официального Explicit / оригинального двойника в каталоге Яндекса, а также подхватывает локальные аудиофайлы.",
                m.prefer_original_tracks,
                |cfg| &mut cfg.prefer_original_tracks,
                cx,
            ))
            .child(
                div()
                    .pt_3()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::text_secondary())
                                            .whitespace_nowrap()
                                            .child(format!(
                                                "Локальные подмены аудио ({})",
                                                m.local_audio_overrides.len()
                                            )),
                                    )
                                    .when_some(uncensor_badge, |d, badge| {
                                        d.child(status_badge(badge, true, accent))
                                    }),
                            )
                            .when_some(cur_track, |d, tr| {
                                let tid = tr.id.clone();
                                let ttitle = tr.display_title();
                                let existing = m
                                    .local_audio_overrides
                                    .get(&tid)
                                    .cloned()
                                    .unwrap_or_default();
                                d.child(
                                    div()
                                        .id("mod_ov_add_cur")
                                        .h(px(28.))
                                        .px_3()
                                        .rounded(px(7.))
                                        .bg(accent)
                                        .hover(move |s| s.bg(accent_hover))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.open_input_modal(
                                                InputModal::SetLocalAudioOverride {
                                                    track_id: tid.clone(),
                                                    track_title: ttitle.clone(),
                                                },
                                                existing.clone(),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child(icon(Icon::Folder, 12.5, ink))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(ink)
                                                .whitespace_nowrap()
                                                .child("Подменить текущий трек…"),
                                        ),
                                )
                            }),
                    )
                    .child(list),
            )
    }

    // ─────────────────────────── Section 2: Visual & Interface ───────────────────────────

    fn render_power_bar_card(&self, cx: &mut Context<Self>) -> gpui::Div {
        let m = &self.ui.settings.modules;
        card_shell()
            .child(self.module_toggle_header(
                "mod_tog_power_bar",
                "mod_sw_power_bar",
                Icon::Search,
                "Power Bar (Ctrl+K)",
                "Мгновенный поиск треков, плейлистов, страниц и быстрых команд с клавиатуры.",
                m.power_bar,
                |cfg| &mut cfg.power_bar,
                cx,
            ))
            .child(
                div()
                    .pt_2p5()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .whitespace_nowrap()
                            .child("Горячая клавиша: Ctrl+K"),
                    )
                    .child(
                        div()
                            .id("mod_open_powerbar")
                            .h(px(28.))
                            .px_3()
                            .rounded(px(7.))
                            .bg(theme::bg_chip())
                            .hover(|s| s.bg(theme::bg_chip_hover()))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.power_bar_open = true;
                                this.active_field = ActiveField::PowerBar;
                                this.focus_handle.focus(window, cx);
                                cx.notify();
                            }))
                            .child(icon(Icon::Search, 12.5, theme::white()))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::white())
                                    .whitespace_nowrap()
                                    .child("Открыть"),
                            ),
                    ),
            )
    }

    fn render_pip_lyrics_card(&self, cx: &mut Context<Self>) -> gpui::Div {
        let m = &self.ui.settings.modules;
        let accent = theme::accent_gold();
        let is_open = self.pip_window.is_some();

        card_shell()
            .child(self.module_toggle_header(
                "mod_tog_pip_lyrics",
                "mod_sw_pip_lyrics",
                Icon::Lyrics,
                "PiP мини-окно текста",
                "Отдельное компактное окно поверх других окон с синхронным караоке-текстом.",
                m.pip_lyrics,
                |cfg| &mut cfg.pip_lyrics,
                cx,
            ))
            .child(
                div()
                    .pt_2p5()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(status_badge(
                        if is_open { "Окно открыто" } else { "Скрыто" },
                        is_open,
                        accent,
                    ))
                    .child(
                        div()
                            .id("mod_pip_toggle")
                            .h(px(28.))
                            .px_3()
                            .rounded(px(7.))
                            .bg(theme::bg_chip())
                            .hover(|s| s.bg(theme::bg_chip_hover()))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_pip_lyrics(cx);
                            }))
                            .child(icon(Icon::Fullscreen, 12.5, theme::white()))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::white())
                                    .whitespace_nowrap()
                                    .child("Открыть / скрыть окно"),
                            ),
                    ),
            )
    }

    fn render_visualizer_card(&self, cx: &mut Context<Self>) -> gpui::Div {
        let m = &self.ui.settings.modules;
        let accent = theme::accent_gold();
        let accent_hover = theme::accent_gold_hover();
        let ink = accent_ink(accent);

        let styles: [(&'static str, &'static str, &'static str); 3] = [
            ("mod_vis_bars", "bars", "Столбцы"),
            ("mod_vis_wave", "wave", "Волна"),
            ("mod_vis_radial", "radial", "Радиальный"),
        ];

        let mut seg = div()
            .p_1()
            .rounded(px(8.))
            .bg(rgba(0x0c0c0fdd))
            .border_1()
            .border_color(theme::hairline())
            .flex()
            .items_center()
            .gap_1();

        for (id, style_key, label) in styles {
            let active = m.visualizer_style == style_key;
            seg = seg.child(
                div()
                    .id(id)
                    .h(px(26.))
                    .px_2p5()
                    .rounded(px(6.))
                    .bg(if active { accent } else { rgba(0x00000000).into() })
                    .hover(move |s| {
                        s.bg(if active {
                            accent_hover
                        } else {
                            theme::bg_chip()
                        })
                    })
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ui.settings.modules.visualizer_style = style_key.to_string();
                        this.core
                            .mutate_modules(|cfg| cfg.visualizer_style = style_key.to_string());
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if active { ink } else { theme::text_secondary() })
                            .whitespace_nowrap()
                            .child(label),
                    ),
            );
        }

        card_shell()
            .child(self.module_toggle_header(
                "mod_tog_visualizer",
                "mod_sw_visualizer",
                Icon::Wave,
                "Аудио-визуализатор 120 FPS",
                "32-полосный FFT-спектр на GPU в реальном времени без нагрузки на CPU.",
                m.visualizer,
                |cfg| &mut cfg.visualizer,
                cx,
            ))
            .child(
                div()
                    .pt_2p5()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .whitespace_nowrap()
                            .child("Стиль отображения"),
                    )
                    .child(seg),
            )
    }

    fn render_lyrics_plus_card(&self, cx: &mut Context<Self>) -> gpui::Div {
        let m = &self.ui.settings.modules;
        let accent = theme::accent_gold();
        let accent_hover = theme::accent_gold_hover();
        let ink = accent_ink(accent);

        let langs: [(&'static str, &'static str, &'static str); 5] = [
            ("mod_lyr_ru", "ru", "RU"),
            ("mod_lyr_en", "en", "EN"),
            ("mod_lyr_uk", "uk", "UK"),
            ("mod_lyr_de", "de", "DE"),
            ("mod_lyr_es", "es", "ES"),
        ];

        let mut lang_row = div().flex().items_center().flex_wrap().gap_1p5();
        for (id, code, label) in langs {
            let active = m.lyrics_translate_lang.eq_ignore_ascii_case(code);
            lang_row = lang_row.child(
                div()
                    .id(id)
                    .h(px(26.))
                    .px_2p5()
                    .rounded(px(6.))
                    .bg(if active { accent } else { theme::bg_chip() })
                    .hover(move |s| {
                        s.bg(if active {
                            accent_hover
                        } else {
                            theme::bg_chip_hover()
                        })
                    })
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ui.settings.modules.lyrics_translate_lang = code.to_string();
                        this.core
                            .mutate_modules(|cfg| cfg.lyrics_translate_lang = code.to_string());
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if active { ink } else { theme::white() })
                            .whitespace_nowrap()
                            .child(label),
                    ),
            );
        }

        card_shell()
            .child(self.module_toggle_header(
                "mod_tog_lyrics_plus",
                "mod_sw_lyrics_plus",
                Icon::Lyrics,
                "Текст+ и перевод",
                "Построчный перевод текста песни рядом с оригиналом во вкладке текста.",
                m.lyrics_plus,
                |cfg| &mut cfg.lyrics_plus,
                cx,
            ))
            .child(
                div()
                    .pt_2p5()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .whitespace_nowrap()
                            .child("Язык перевода"),
                    )
                    .child(lang_row),
            )
    }

    fn render_cat_jam_card(&self, cx: &mut Context<Self>) -> gpui::Div {
        let m = &self.ui.settings.modules;
        card_shell().child(self.module_toggle_header(
            "mod_tog_cat_jam",
            "mod_sw_cat_jam",
            Icon::Note,
            "Cat Jam (Бит-индикатор)",
            "Синхронизированный с BPM трека анимированный бит-индикатор в нижней панели плеера.",
            m.cat_jam,
            |cfg| &mut cfg.cat_jam,
            cx,
        ))
    }

    // ─────────────────────────── Section 3: Collection, Tags & Tools ───────────────────────────

    fn render_stats_card(&self, cx: &mut Context<Self>) -> gpui::Div {
        let m = &self.ui.settings.modules;
        card_shell()
            .child(self.module_toggle_header(
                "mod_tog_listening_stats",
                "mod_sw_listening_stats",
                Icon::Eq,
                "Статистика прослушиваний",
                "Локальный учёт прослушиваний в SQLite: топ треков, артистов и активность по часам.",
                m.listening_stats,
                |cfg| &mut cfg.listening_stats,
                cx,
            ))
            .child(
                div()
                    .pt_2p5()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .flex()
                    .items_center()
                    .justify_end()
                    .child(
                        div()
                            .id("mod_open_stats")
                            .h(px(28.))
                            .px_3()
                            .rounded(px(7.))
                            .bg(theme::bg_chip())
                            .hover(|s| s.bg(theme::bg_chip_hover()))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.navigate(Page::Stats, cx);
                            }))
                            .child(icon(Icon::Eq, 12.5, theme::white()))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::white())
                                    .whitespace_nowrap()
                                    .child("Открыть статистику"),
                            ),
                    ),
            )
    }

    fn render_tagify_card(&self, cx: &mut Context<Self>) -> gpui::Div {
        let m = &self.ui.settings.modules;
        let accent = theme::accent_gold();
        let tagged_cnt = self.ui.track_tags.len();
        let rated_cnt = self.ui.track_ratings.len();

        card_shell()
            .child(self.module_toggle_header(
                "mod_tog_tagify",
                "mod_sw_tagify",
                Icon::Star,
                "Теги и рейтинг ★ (Tagify)",
                "Пользовательские теги и оценка 1–5 ★ с фильтрацией и сортировкой в коллекции.",
                m.tagify,
                |cfg| &mut cfg.tagify,
                cx,
            ))
            .child(
                div()
                    .pt_2p5()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(status_badge(
                        format!("С тегами: {tagged_cnt}"),
                        tagged_cnt > 0,
                        accent,
                    ))
                    .child(status_badge(
                        format!("С рейтингом: {rated_cnt}"),
                        rated_cnt > 0,
                        accent,
                    )),
            )
    }

    fn render_queue_time_card(&self, cx: &mut Context<Self>) -> gpui::Div {
        let m = &self.ui.settings.modules;
        card_shell().child(self.module_toggle_header(
            "mod_tog_queue_time",
            "mod_sw_queue_time",
            Icon::Queue,
            "Оставшееся время очереди",
            "Точная оставшаяся длительность очереди и расчётное время окончания во вкладке «Очередь».",
            m.queue_time,
            |cfg| &mut cfg.queue_time,
            cx,
        ))
    }

    fn render_dj_credits_card(&self, cx: &mut Context<Self>) -> gpui::Div {
        let m = &self.ui.settings.modules;
        card_shell().child(self.module_toggle_header(
            "mod_tog_dj_info_credits",
            "mod_sw_dj_info_credits",
            Icon::Artist,
            "DJ-инфо и авторы трека",
            "Авторы и продюсеры из Яндекс API (/tracks/{id}/credits), а также тональность Camelot и BPM.",
            m.dj_info_credits,
            |cfg| &mut cfg.dj_info_credits,
            cx,
        ))
    }

    fn render_playlist_combiner_card(&self, wide: bool, cx: &mut Context<Self>) -> gpui::Div {
        let m = &self.ui.settings.modules;
        let accent = theme::accent_gold();
        let accent_hover = theme::accent_gold_hover();
        let ink = accent_ink(accent);

        let (sel_a, sel_b) = self.resolve_combine_pair();

        let modes: [(&'static str, CombineMode, &'static str); 3] = [
            ("mod_comb_union", CombineMode::Union, "Объединить (A ∪ B)"),
            (
                "mod_comb_inter",
                CombineMode::Intersect,
                "Пересечение (A ∩ B)",
            ),
            ("mod_comb_diff", CombineMode::Difference, "Разность (A \\ B)"),
        ];

        let mut mode_seg = div()
            .p_1()
            .rounded(px(8.))
            .bg(rgba(0x0c0c0fdd))
            .border_1()
            .border_color(theme::hairline())
            .flex()
            .items_center()
            .flex_wrap()
            .gap_1();

        for (id, mode, label) in modes {
            let active = self.combine_mode == mode;
            mode_seg = mode_seg.child(
                div()
                    .id(id)
                    .h(px(26.))
                    .px_2p5()
                    .rounded(px(6.))
                    .bg(if active { accent } else { rgba(0x00000000).into() })
                    .hover(move |s| {
                        s.bg(if active {
                            accent_hover
                        } else {
                            theme::bg_chip()
                        })
                    })
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.combine_mode = mode;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if active { ink } else { theme::text_secondary() })
                            .whitespace_nowrap()
                            .child(label),
                    ),
            );
        }

        let pickers_block = if self.ui.playlists.is_empty() {
            div()
                .text_xs()
                .text_color(theme::text_muted())
                .child("Плейлисты ещё не загружены. После синхронизации коллекции здесь появятся твои плейлисты.")
        } else {
            two_col(
                wide,
                self.render_combine_playlist_picker(true, sel_a, cx),
                self.render_combine_playlist_picker(false, sel_b, cx),
            )
        };

        let title_input = self.render_module_input(
            "mod_comb_title_in",
            "",
            ActiveField::ModuleCombineTitle,
            &self.combine_title_input,
            "Название для сохранения (необязательно — иначе только в очередь)",
            false,
            |this| this.combine_title_input.clear(),
            cx,
        );

        let run_btn = div()
            .id("mod_comb_run")
            .h(px(34.))
            .px_4()
            .rounded(px(7.))
            .bg(accent)
            .hover(move |s| s.bg(accent_hover))
            .cursor_pointer()
            .flex()
            .items_center()
            .gap_1p5()
            .flex_shrink_0()
            .on_click(cx.listener(|this, _, _, cx| {
                let (a, b) = this.resolve_combine_pair();
                let (Some((oa, ka)), Some((ob, kb))) = (a, b) else {
                    this.show_toast("Выбери два плейлиста для комбинатора");
                    cx.notify();
                    return;
                };
                let mode = this.combine_mode;
                let save_title = {
                    let t = this.combine_title_input.trim().to_string();
                    if t.is_empty() {
                        None
                    } else {
                        Some(t)
                    }
                };
                this.show_toast("Собираю плейлисты…");
                let c = this.core.clone();
                this.rt.spawn(async move {
                    c.combine_playlists(oa, ka, ob, kb, mode, save_title).await;
                });
                cx.notify();
            }))
            .child(icon(Icon::Play, 12.0, ink))
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(ink)
                    .whitespace_nowrap()
                    .child("Собрать и включить"),
            );

        card_shell()
            .child(self.module_toggle_header(
                "mod_tog_playlist_tools",
                "mod_sw_playlist_tools",
                Icon::Playlist,
                "Инструменты плейлистов и комбинатор",
                "Дедупликация, сортировка и теоретико-множественное объединение любых двух плейлистов.",
                m.playlist_tools,
                |cfg| &mut cfg.playlist_tools,
                cx,
            ))
            .child(
                div()
                    .pt_3()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(pickers_block)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text_muted())
                                    .whitespace_nowrap()
                                    .child("Операция"),
                            )
                            .child(mode_seg),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(title_input)
                            .child(run_btn),
                    ),
            )
    }

    fn render_bookmarks_card(&self, cx: &mut Context<Self>) -> gpui::Div {
        let m = &self.ui.settings.modules;
        let accent = theme::accent_gold();
        let accent_hover = theme::accent_gold_hover();
        let ink = accent_ink(accent);
        let has_cur = self.ui.current_track.is_some();

        let mut list = div().w_full().flex().flex_col().gap_1p5();
        if m.bookmarks.is_empty() {
            list = list.child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("Пока нет сохранённых закладок. Нажми кнопку выше во время прослушивания."),
            );
        } else {
            for (idx, bm) in m.bookmarks.iter().enumerate() {
                let bm_jump = bm.clone();
                let bm_id = bm.id.clone();
                let go_id = SharedString::from(format!("mod_bm_go_{idx}"));
                let del_id = SharedString::from(format!("mod_bm_del_{idx}"));
                let time_str = theme::format_mmss(bm.position_secs);
                let title_line = format!(
                    "{} — {}",
                    bm.track.display_title(),
                    bm.track.artist_names()
                );
                let note = bm.note.clone();

                list = list.child(
                    div()
                        .id(go_id)
                        .w_full()
                        .px_3()
                        .py_2()
                        .rounded(px(7.))
                        .bg(rgba(0xffffff08))
                        .border_1()
                        .border_color(theme::hairline())
                        .hover(|s| s.bg(theme::bg_row_hover()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .on_click(cx.listener(move |this, _, _, _| {
                            let c = this.core.clone();
                            let target = bm_jump.clone();
                            this.rt.spawn(async move {
                                c.jump_to_bookmark(target).await;
                            });
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap_2p5()
                                .child(icon(Icon::Play, 12.0, accent))
                                .child(
                                    div()
                                        .px_1p5()
                                        .h(px(20.))
                                        .rounded(px(5.))
                                        .bg(theme::with_alpha(accent, 0.14))
                                        .flex()
                                        .items_center()
                                        .flex_shrink_0()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(accent)
                                                .whitespace_nowrap()
                                                .child(time_str),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .truncate()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme::white())
                                                .child(title_line),
                                        )
                                        .when(!note.is_empty(), |d| {
                                            d.child(
                                                div()
                                                    .truncate()
                                                    .text_xs()
                                                    .text_color(theme::text_secondary())
                                                    .child(note),
                                            )
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .id(del_id)
                                .size(px(26.))
                                .rounded(px(6.))
                                .bg(theme::bg_chip())
                                .hover(|s| s.bg(theme::with_alpha(theme::danger_red(), 0.25)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .flex_shrink_0()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.core.remove_bookmark(&bm_id);
                                    this.ui
                                        .settings
                                        .modules
                                        .bookmarks
                                        .retain(|b| b.id != bm_id);
                                    cx.notify();
                                }))
                                .child(icon(Icon::Trash, 12.0, theme::text_secondary())),
                        ),
                );
            }
        }

        card_shell()
            .child(self.module_toggle_header(
                "mod_tog_bookmarks",
                "mod_sw_bookmarks",
                Icon::Pin,
                "Закладки таймкодов",
                "Сохранение точных моментов внутри треков с заметками и переходом в один клик.",
                m.bookmarks_enabled,
                |cfg| &mut cfg.bookmarks_enabled,
                cx,
            ))
            .child(
                div()
                    .pt_3()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::text_secondary())
                                    .whitespace_nowrap()
                                    .child(format!("Сохранённые закладки ({})", m.bookmarks.len())),
                            )
                            .child(
                                div()
                                    .id("mod_bm_add")
                                    .h(px(28.))
                                    .px_3()
                                    .rounded(px(7.))
                                    .bg(if has_cur { accent } else { theme::bg_chip() })
                                    .hover(move |s| {
                                        s.bg(if has_cur {
                                            accent_hover
                                        } else {
                                            theme::bg_chip_hover()
                                        })
                                    })
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if this.ui.current_track.is_some() {
                                            this.open_input_modal(
                                                InputModal::AddBookmark,
                                                String::new(),
                                                window,
                                                cx,
                                            );
                                        } else {
                                            this.show_toast("Нет активного трека для закладки");
                                            cx.notify();
                                        }
                                    }))
                                    .child(icon(
                                        Icon::Plus,
                                        12.0,
                                        if has_cur { ink } else { theme::text_muted() },
                                    ))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if has_cur {
                                                ink
                                            } else {
                                                theme::text_muted()
                                            })
                                            .whitespace_nowrap()
                                            .child("Сохранить текущий момент"),
                                    ),
                            ),
                    )
                    .child(list),
            )
    }

    fn render_trashbin_card(&self, cx: &mut Context<Self>) -> gpui::Div {
        let m = &self.ui.settings.modules;

        let mut artists_wrap = div().w_full().flex().flex_wrap().gap_1p5();
        if m.blocked_artists.is_empty() {
            artists_wrap = artists_wrap.child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("Нет заблокированных артистов"),
            );
        } else {
            for (idx, artist) in m.blocked_artists.iter().enumerate() {
                let id = SharedString::from(format!("mod_tb_art_{idx}"));
                let artist_rm = artist.clone();
                artists_wrap = artists_wrap.child(
                    div()
                        .id(id)
                        .h(px(26.))
                        .pl_2p5()
                        .pr_1p5()
                        .rounded(px(6.))
                        .bg(rgba(0xffffff0a))
                        .border_1()
                        .border_color(theme::hairline())
                        .hover(|s| s.bg(theme::with_alpha(theme::danger_red(), 0.22)))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let lower = artist_rm.trim().to_lowercase();
                            this.core.unblock_artist(&artist_rm);
                            this.ui
                                .settings
                                .modules
                                .blocked_artists
                                .retain(|a| a.trim().to_lowercase() != lower);
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::white())
                                .whitespace_nowrap()
                                .child(artist.clone()),
                        )
                        .child(icon(Icon::Close, 11.0, theme::text_muted())),
                );
            }
        }

        let mut tracks_wrap = div().w_full().flex().flex_wrap().gap_1p5();
        if m.blocked_tracks.is_empty() {
            tracks_wrap = tracks_wrap.child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("Нет заблокированных треков"),
            );
        } else {
            for (idx, tid) in m.blocked_tracks.iter().enumerate() {
                let id = SharedString::from(format!("mod_tb_trk_{idx}"));
                let tid_rm = tid.clone();
                let label = truncate(&self.resolve_track_label(tid), 36);
                tracks_wrap = tracks_wrap.child(
                    div()
                        .id(id)
                        .h(px(26.))
                        .pl_2p5()
                        .pr_1p5()
                        .rounded(px(6.))
                        .bg(rgba(0xffffff0a))
                        .border_1()
                        .border_color(theme::hairline())
                        .hover(|s| s.bg(theme::with_alpha(theme::danger_red(), 0.22)))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.core.unblock_track(&tid_rm);
                            this.ui
                                .settings
                                .modules
                                .blocked_tracks
                                .retain(|t| t != &tid_rm);
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::white())
                                .whitespace_nowrap()
                                .child(label),
                        )
                        .child(icon(Icon::Close, 11.0, theme::text_muted())),
                );
            }
        }

        card_shell()
            .child(self.module_toggle_header(
                "mod_tog_trashbin",
                "mod_sw_trashbin",
                Icon::Dislike,
                "Чёрный список (Trashbin)",
                "Автоматический пропуск заблокированных артистов и треков в очереди и Моей волне.",
                m.trashbin,
                |cfg| &mut cfg.trashbin,
                cx,
            ))
            .child(
                div()
                    .pt_3()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::text_secondary())
                                    .child(format!(
                                        "Артисты в чёрном списке ({})",
                                        m.blocked_artists.len()
                                    )),
                            )
                            .child(artists_wrap),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::text_secondary())
                                    .child(format!(
                                        "Треки в чёрном списке ({})",
                                        m.blocked_tracks.len()
                                    )),
                            )
                            .child(tracks_wrap),
                    ),
            )
    }

    // ─────────────────────────── Section 4: Jam, Lights & Backup ───────────────────────────

    fn render_jam_card(&self, cx: &mut Context<Self>) -> gpui::Div {
        let m = &self.ui.settings.modules;
        let jam = &self.ui.jam;
        let accent = theme::accent_gold();
        let accent_hover = theme::accent_gold_hover();
        let ink = accent_ink(accent);

        let (role_label, jam_active) = match jam.role {
            JamRole::Off => ("Отключён", false),
            JamRole::Host => ("Хост комнаты", true),
            JamRole::Guest => ("Гость комнаты", true),
        };

        let mut status_row = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(status_badge(role_label, jam_active, accent));

        if jam_active {
            status_row = status_row.child(status_badge(
                format!("Участников: {}", jam.peer_count),
                jam.peer_count > 0,
                theme::badge_green(),
            ));
        }
        if !jam.status.is_empty() {
            status_row = status_row.child(
                div()
                    .text_xs()
                    .text_color(theme::text_secondary())
                    .child(jam.status.clone()),
            );
        }

        let mut body = div()
            .pt_3()
            .border_t_1()
            .border_color(theme::hairline())
            .flex()
            .flex_col()
            .gap_2p5()
            .child(status_row);

        if !jam.room_url.is_empty() {
            body = body.child(
                div()
                    .w_full()
                    .px_3()
                    .py_2()
                    .rounded(px(7.))
                    .bg(rgba(0x0c0c0fdd))
                    .border_1()
                    .border_color(theme::hairline())
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icon(Icon::Link, 13.0, accent))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::white())
                            .child(jam.room_url.clone()),
                    ),
            );
        }

        match jam.role {
            JamRole::Off => {
                let url_input = self.render_module_input(
                    "mod_jam_url_in",
                    "",
                    ActiveField::ModuleJamUrl,
                    &self.module_jam_url_input,
                    "ws://192.168.1.10:47470 — адрес комнаты друга",
                    false,
                    |this| this.module_jam_url_input.clear(),
                    cx,
                );

                body = body.child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            div()
                                .id("mod_jam_host")
                                .h(px(34.))
                                .px_3p5()
                                .rounded(px(7.))
                                .bg(accent)
                                .hover(move |s| s.bg(accent_hover))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .flex_shrink_0()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.core.start_jam_host();
                                    cx.notify();
                                }))
                                .child(icon(Icon::Wave, 13.0, ink))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(ink)
                                        .whitespace_nowrap()
                                        .child("Создать комнату"),
                                ),
                        )
                        .child(url_input)
                        .child(
                            div()
                                .id("mod_jam_join")
                                .h(px(34.))
                                .px_3p5()
                                .rounded(px(7.))
                                .bg(theme::bg_chip())
                                .hover(|s| s.bg(theme::bg_chip_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .flex_shrink_0()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let url = this.module_jam_url_input.trim().to_string();
                                    this.core.join_jam_room(url);
                                    cx.notify();
                                }))
                                .child(icon(Icon::Link, 13.0, theme::white()))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::white())
                                        .whitespace_nowrap()
                                        .child("Подключиться"),
                                ),
                        ),
                );
            }
            JamRole::Host => {
                let copy_url = jam.room_url.clone();
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            div()
                                .id("mod_jam_copy")
                                .h(px(32.))
                                .px_3p5()
                                .rounded(px(7.))
                                .bg(accent)
                                .hover(move |s| s.bg(accent_hover))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !copy_url.is_empty() {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy_url.clone(),
                                        ));
                                        this.show_toast("Ссылка Jam-комнаты скопирована");
                                        cx.notify();
                                    }
                                }))
                                .child(icon(Icon::Link, 13.0, ink))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(ink)
                                        .whitespace_nowrap()
                                        .child("Копировать ссылку"),
                                ),
                        )
                        .child(
                            div()
                                .id("mod_jam_stop")
                                .h(px(32.))
                                .px_3p5()
                                .rounded(px(7.))
                                .bg(theme::with_alpha(theme::danger_red(), 0.16))
                                .border_1()
                                .border_color(theme::with_alpha(theme::danger_red(), 0.35))
                                .hover(|s| s.bg(theme::with_alpha(theme::danger_red(), 0.28)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.core.stop_jam();
                                    cx.notify();
                                }))
                                .child(icon(Icon::Close, 12.0, theme::white()))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::white())
                                        .whitespace_nowrap()
                                        .child("Остановить"),
                                ),
                        ),
                );
            }
            JamRole::Guest => {
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .id("mod_jam_stop")
                                .h(px(32.))
                                .px_3p5()
                                .rounded(px(7.))
                                .bg(theme::with_alpha(theme::danger_red(), 0.16))
                                .border_1()
                                .border_color(theme::with_alpha(theme::danger_red(), 0.35))
                                .hover(|s| s.bg(theme::with_alpha(theme::danger_red(), 0.28)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.core.stop_jam();
                                    cx.notify();
                                }))
                                .child(icon(Icon::Close, 12.0, theme::white()))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::white())
                                        .whitespace_nowrap()
                                        .child("Отключиться"),
                                ),
                        ),
                );
            }
        }

        card_shell()
            .child(self.module_toggle_header(
                "mod_tog_jam",
                "mod_sw_jam",
                Icon::Link,
                "Noctune Jam (Совместная комната)",
                "Синхронное прослушивание по локальной сети или VPN через встроенный WebSocket-сервер.",
                m.jam_enabled,
                |cfg| &mut cfg.jam_enabled,
                cx,
            ))
            .child(body)
    }

    fn render_dynamic_lights_card(&self, wide: bool, cx: &mut Context<Self>) -> gpui::Div {
        let m = &self.ui.settings.modules;
        let accent = theme::accent_gold();
        let accent_hover = theme::accent_gold_hover();
        let ink = accent_ink(accent);

        let wled_in = self.render_module_input(
            "mod_wled_in",
            "WLED URL",
            ActiveField::ModuleWledUrl,
            &self.module_wled_input,
            "http://192.168.1.50",
            false,
            |this| this.module_wled_input.clear(),
            cx,
        );
        let ha_url_in = self.render_module_input(
            "mod_ha_url_in",
            "Home Assistant URL",
            ActiveField::ModuleHaUrl,
            &self.module_ha_url_input,
            "http://homeassistant.local:8123",
            false,
            |this| this.module_ha_url_input.clear(),
            cx,
        );
        let ha_tok_in = self.render_module_input(
            "mod_ha_tok_in",
            "Home Assistant Token",
            ActiveField::ModuleHaToken,
            &self.module_ha_token_input,
            "Long-Lived Access Token",
            true,
            |this| this.module_ha_token_input.clear(),
            cx,
        );
        let ha_ent_in = self.render_module_input(
            "mod_ha_ent_in",
            "Home Assistant Entity",
            ActiveField::ModuleHaEntity,
            &self.module_ha_entity_input,
            "light.desk_strip",
            false,
            |this| this.module_ha_entity_input.clear(),
            cx,
        );

        card_shell()
            .child(self.module_toggle_header(
                "mod_tog_dynamic_lights",
                "mod_sw_dynamic_lights",
                Icon::StarFilled,
                "Динамическая подсветка (WLED / Home Assistant)",
                "Отправляет доминирующий цвет обложки текущего трека на LED-ленты WLED и светильники Home Assistant.",
                m.dynamic_lights,
                |cfg| &mut cfg.dynamic_lights,
                cx,
            ))
            .child(
                div()
                    .pt_3()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(two_col(wide, wled_in, ha_url_in))
                    .child(two_col(wide, ha_tok_in, ha_ent_in))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                div()
                                    .id("mod_lights_save")
                                    .h(px(32.))
                                    .px_3p5()
                                    .rounded(px(7.))
                                    .bg(accent)
                                    .hover(move |s| s.bg(accent_hover))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let wled = this.module_wled_input.trim().to_string();
                                        let ha_url = this.module_ha_url_input.trim().to_string();
                                        let ha_tok = this.module_ha_token_input.trim().to_string();
                                        let ha_ent = this.module_ha_entity_input.trim().to_string();
                                        this.ui.settings.modules.wled_url = wled.clone();
                                        this.ui.settings.modules.ha_url = ha_url.clone();
                                        this.ui.settings.modules.ha_token = ha_tok.clone();
                                        this.ui.settings.modules.ha_entity = ha_ent.clone();
                                        this.core.mutate_modules(move |cfg| {
                                            cfg.wled_url = wled;
                                            cfg.ha_url = ha_url;
                                            cfg.ha_token = ha_tok;
                                            cfg.ha_entity = ha_ent;
                                        });
                                        this.show_toast("Настройки подсветки сохранены");
                                        cx.notify();
                                    }))
                                    .child(icon(Icon::Check, 13.0, ink))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(ink)
                                            .whitespace_nowrap()
                                            .child("Сохранить"),
                                    ),
                            )
                            .child(
                                div()
                                    .id("mod_lights_test")
                                    .h(px(32.))
                                    .px_3p5()
                                    .rounded(px(7.))
                                    .bg(theme::bg_chip())
                                    .hover(|s| s.bg(theme::bg_chip_hover()))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let wled = this.module_wled_input.trim().to_string();
                                        let ha_url = this.module_ha_url_input.trim().to_string();
                                        let ha_tok = this.module_ha_token_input.trim().to_string();
                                        let ha_ent = this.module_ha_entity_input.trim().to_string();
                                        this.ui.settings.modules.wled_url = wled.clone();
                                        this.ui.settings.modules.ha_url = ha_url.clone();
                                        this.ui.settings.modules.ha_token = ha_tok.clone();
                                        this.ui.settings.modules.ha_entity = ha_ent.clone();
                                        this.core.mutate_modules(move |cfg| {
                                            cfg.wled_url = wled;
                                            cfg.ha_url = ha_url;
                                            cfg.ha_token = ha_tok;
                                            cfg.ha_entity = ha_ent;
                                        });
                                        let c = this.core.clone();
                                        this.rt.spawn(async move {
                                            c.test_dynamic_lights().await;
                                        });
                                        cx.notify();
                                    }))
                                    .child(icon(Icon::StarFilled, 12.5, accent))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::white())
                                            .whitespace_nowrap()
                                            .child("Тест цвета"),
                                    ),
                            ),
                    ),
            )
    }

    fn render_backup_card(&self, cx: &mut Context<Self>) -> gpui::Div {
        let accent = theme::accent_gold();
        let accent_hover = theme::accent_gold_hover();
        let ink = accent_ink(accent);

        let path_input = self.render_module_input(
            "mod_bak_path_in",
            "",
            ActiveField::ModuleBackupPath,
            &self.module_backup_path_input,
            "Путь к файлу noctune-backup-*.json",
            false,
            |this| this.module_backup_path_input.clear(),
            cx,
        );

        card_shell()
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_start()
                            .gap_2p5()
                            .child(
                                div()
                                    .mt(px(1.))
                                    .size(px(28.))
                                    .rounded(px(7.))
                                    .bg(theme::with_alpha(accent, 0.12))
                                    .border_1()
                                    .border_color(theme::with_alpha(accent, 0.28))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .child(icon(Icon::Offline, 14.0, accent)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::white())
                                            .child("Резервная копия настроек, тегов и рейтингов (Backup)"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_secondary())
                                            .child("Полный переносимый JSON-снимок настроек, модулей, папок, пресетов Волны, тегов и оценок."),
                                    ),
                            ),
                    )
                    .child(status_badge("Встроен", true, accent)),
            )
            .child(
                div()
                    .pt_3()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                div()
                                    .id("mod_bak_export")
                                    .h(px(32.))
                                    .px_3p5()
                                    .rounded(px(7.))
                                    .bg(accent)
                                    .hover(move |s| s.bg(accent_hover))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        match this.core.export_backup_to_downloads() {
                                            Ok(path) => {
                                                this.module_backup_path_input =
                                                    path.display().to_string();
                                            }
                                            Err(e) => {
                                                this.show_toast(format!("Ошибка экспорта: {e}"));
                                            }
                                        }
                                        cx.notify();
                                    }))
                                    .child(icon(Icon::Offline, 13.0, ink))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(ink)
                                            .whitespace_nowrap()
                                            .child("Экспортировать в Загрузки"),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(path_input)
                            .child(
                                div()
                                    .id("mod_bak_import")
                                    .h(px(34.))
                                    .px_3p5()
                                    .rounded(px(7.))
                                    .bg(theme::bg_chip())
                                    .hover(|s| s.bg(theme::bg_chip_hover()))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .flex_shrink_0()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let raw = this.module_backup_path_input.trim().to_string();
                                        if raw.is_empty() {
                                            this.show_toast("Укажи путь к JSON-файлу бэкапа");
                                            cx.notify();
                                            return;
                                        }
                                        let path = expand_tilde(&raw);
                                        match this.core.import_backup_from_path(path) {
                                            Ok(()) => {
                                                let st = this.core.state.read();
                                                let m = &st.settings.modules;
                                                this.module_wled_input = m.wled_url.clone();
                                                this.module_ha_url_input = m.ha_url.clone();
                                                this.module_ha_token_input = m.ha_token.clone();
                                                this.module_ha_entity_input = m.ha_entity.clone();
                                                this.module_jam_url_input = m.jam_last_url.clone();
                                                this.ui.settings = st.settings.clone();
                                                this.ui.track_tags = st.track_tags.clone();
                                                this.ui.track_ratings = st.track_ratings.clone();
                                                drop(st);
                                            }
                                            Err(e) => {
                                                this.show_toast(format!("Ошибка импорта: {e}"));
                                            }
                                        }
                                        cx.notify();
                                    }))
                                    .child(icon(Icon::Folder, 13.0, theme::white()))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::white())
                                            .whitespace_nowrap()
                                            .child("Импортировать JSON"),
                                    ),
                            ),
                    ),
            )
    }

    // ─────────────────────────── Main Modules Hub Page ───────────────────────────

    pub(super) fn render_modules_page(&self, cx: &mut Context<Self>) -> gpui::Div {
        let accent = theme::accent_gold();
        let accent_hover = theme::accent_gold_hover();
        let ink = accent_ink(accent);
        let m = &self.ui.settings.modules;
        let active_total = count_active_modules(m);
        let wide = self.center_w() >= 720.0;

        let s1_active = [
            m.speed_pitch,
            m.ab_loop,
            m.sleep_timer,
            m.prefer_original_tracks,
        ]
        .into_iter()
        .filter(|&v| v)
        .count();
        let s2_active = [
            m.power_bar,
            m.visualizer,
            m.cat_jam,
            m.pip_lyrics,
            m.lyrics_plus,
        ]
        .into_iter()
        .filter(|&v| v)
        .count();
        let s3_active = [
            m.listening_stats,
            m.queue_time,
            m.dj_info_credits,
            m.tagify,
            m.playlist_tools,
            m.bookmarks_enabled,
            m.trashbin,
        ]
        .into_iter()
        .filter(|&v| v)
        .count();
        let s4_active = [m.jam_enabled, m.dynamic_lights]
            .into_iter()
            .filter(|&v| v)
            .count()
            + 1; // +1 for built-in Backup

        // ── Atmospheric Editorial Header ──
        let header = div()
            .w_full()
            .px_7()
            .pt_6()
            .pb_5()
            .bg(linear_gradient(
                180.0,
                linear_color_stop(theme::with_alpha(accent, 0.12), 0.0),
                linear_color_stop(rgba(0x00000000), 1.0),
            ))
            .flex()
            .items_end()
            .justify_between()
            .flex_wrap()
            .gap_4()
            .child(
                div()
                    .flex_1()
                    .min_w(px(260.))
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .text_3xl()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::white())
                            .child("Модули"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme::text_secondary())
                            .child("Расширения для Noctune · нативное аудио, локальный SQLite и API Яндекс Музыки"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2p5()
                    .child(
                        div()
                            .h(px(34.))
                            .px_3()
                            .rounded(px(8.))
                            .bg(theme::bg_island())
                            .border_1()
                            .border_color(theme::hairline())
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().size(px(6.)).rounded_full().bg(accent))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::white())
                                    .whitespace_nowrap()
                                    .child(format!("Активно {active_total} / {TOTAL_MODULES}")),
                            ),
                    )
                    .child(
                        div()
                            .id("mod_open_powerbar_hdr")
                            .h(px(34.))
                            .px_3p5()
                            .rounded(px(8.))
                            .bg(accent)
                            .hover(move |s| s.bg(accent_hover))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_2()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.power_bar_open = true;
                                this.active_field = ActiveField::PowerBar;
                                this.focus_handle.focus(window, cx);
                                cx.notify();
                            }))
                            .child(icon(Icon::Search, 13.5, ink))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(ink)
                                    .whitespace_nowrap()
                                    .child("Открыть поиск (Ctrl+K)"),
                            ),
                    ),
            );

        // ── Section 1: Звук и воспроизведение ──
        let sec_audio = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(section_header(
                Icon::Sliders,
                "Звук и воспроизведение",
                format!("Активно {s1_active} / 4"),
            ))
            .child(self.render_speed_pitch_card(cx))
            .child(two_col(
                wide,
                self.render_ab_loop_card(cx),
                self.render_sleep_timer_card(cx),
            ))
            .child(self.render_uncensor_card(cx));

        // ── Section 2: Визуал и интерфейс ──
        let sec_visual = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(section_header(
                Icon::Wave,
                "Визуал и интерфейс",
                format!("Активно {s2_active} / 5"),
            ))
            .child(two_col(
                wide,
                self.render_power_bar_card(cx),
                self.render_pip_lyrics_card(cx),
            ))
            .child(two_col(
                wide,
                self.render_visualizer_card(cx),
                self.render_lyrics_plus_card(cx),
            ))
            .child(self.render_cat_jam_card(cx));

        // ── Section 3: Коллекция, теги и инструменты ──
        let sec_tools = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(section_header(
                Icon::Library,
                "Коллекция, теги и инструменты",
                format!("Активно {s3_active} / 7"),
            ))
            .child(two_col(
                wide,
                self.render_stats_card(cx),
                self.render_tagify_card(cx),
            ))
            .child(two_col(
                wide,
                self.render_queue_time_card(cx),
                self.render_dj_credits_card(cx),
            ))
            .child(self.render_playlist_combiner_card(wide, cx))
            .child(self.render_bookmarks_card(cx))
            .child(self.render_trashbin_card(cx));

        // ── Section 4: Совместное прослушивание, умный свет и бэкап ──
        let sec_sync = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(section_header(
                Icon::Settings,
                "Совместное прослушивание, умный свет и бэкап",
                format!("Активно {s4_active} / 3"),
            ))
            .child(self.render_jam_card(cx))
            .child(self.render_dynamic_lights_card(wide, cx))
            .child(self.render_backup_card(cx));

        div()
            .w_full()
            .flex()
            .flex_col()
            .pb_10()
            .child(header)
            .child(
                div()
                    .w_full()
                    .px_7()
                    .pt_2()
                    .flex()
                    .flex_col()
                    .gap_7()
                    .child(sec_audio)
                    .child(sec_visual)
                    .child(sec_tools)
                    .child(sec_sync),
            )
    }
}
