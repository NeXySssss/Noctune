use super::NoctuneApp;
use super::types::*;
use crate::icons::{Icon, icon};
use crate::theme::{self};
use crate::widgets::{bar_slider, macos_toggle};
use gpui::{Context, FontWeight, SharedString, canvas, div, prelude::*, px, relative, rgb, rgba};
use noctune_api::AudioQuality;
use noctune_cache::CloudSyncBackend;
use noctune_core::{MusicProviderMode, YtTransportStatus, updater};
use std::sync::atomic::Ordering;

impl NoctuneApp {
    pub(super) fn discord_option(
        &self,
        id: &'static str,
        label: &'static str,
        option: fn(&mut noctune_cache::AppSettings) -> &mut bool,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(id)
            .flex()
            .items_center()
            .justify_between()
            .pl_4()
            .gap_3()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                let next = !*option(&mut this.ui.settings);
                *option(&mut this.ui.settings) = next;
                this.core
                    .mutate_settings(|settings| *option(settings) = next);
                cx.notify();
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .text_color(theme::text_secondary())
                    .child(label),
            )
            .child(macos_toggle(SharedString::from(format!("{id}_tog")), enabled))
    }

    pub(super) fn render_settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = &self.ui.settings;
        let provider_mode = self.provider_mode();
        let is_yt_only = provider_mode.is_youtube_only();
        let usage = self.cache_usage.map_or_else(
            || "Подсчёт размера кеша…".to_string(),
            |(covers, offline)| {
                format!(
                    "Обложки: {:.1} МБ • Офлайн: {:.1} МБ",
                    covers as f64 / 1048576.0,
                    offline as f64 / 1048576.0
                )
            },
        );

        let plus_inactive = self
            .ui
            .account
            .as_ref()
            .is_some_and(|a| !a.has_active_plus());
        let dj_active = self.ui.dj_enabled;
        let in_holiday_season =
            noctune_cache::AppSettings::is_holiday_event(chrono::Local::now().date_naive());
        let panel_widths_label = if self.layout_mode() == noctune_cache::LayoutMode::MobileHub {
            format!(
                "правая панель: {:.0} px (тяни границу мышкой)",
                self.right_panel_width
            )
        } else {
            format!(
                "Ширина панелей: левая {:.0} px • правая {:.0} px (тяни границу мышкой)",
                self.sidebar_width, self.right_panel_width
            )
        };

        let q_btn = |q: AudioQuality, active: AudioQuality, cx: &mut Context<Self>| {
            let is_a = q == active;
            let is_lossless = q == AudioQuality::Lossless;
            div()
                .id(SharedString::from(format!("q_{}", q.api_str())))
                .px_4()
                .py_2()
                .rounded_full()
                .cursor_pointer()
                .flex()
                .items_center()
                .gap_1p5()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .whitespace_nowrap()
                .bg(if is_a {
                    theme::white()
                } else {
                    theme::bg_chip()
                })
                .text_color(if is_a {
                    theme::text_dark()
                } else {
                    theme::white()
                })
                .hover(move |s| {
                    if is_a {
                        s.bg(theme::white())
                    } else {
                        s.bg(theme::bg_chip_hover())
                    }
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.core.set_quality(q);
                    this.ui.settings.quality = q;
                    this.show_toast(format!(
                        "Качество: {} (применится со следующего трека)",
                        q.label()
                    ));
                    cx.notify();
                }))
                .child(q.label())
                .when(is_lossless, |d| {
                    let badge_label = if plus_inactive {
                        "Нужен Плюс"
                    } else {
                        "Плюс"
                    };
                    d.child(
                        div()
                            .px_1p5()
                            .py(px(1.))
                            .rounded_full()
                            .bg(if is_a {
                                rgba(0x00000018).into()
                            } else {
                                theme::with_alpha(theme::accent_gold(), 0.2)
                            })
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(if is_a {
                                theme::text_dark()
                            } else {
                                theme::accent_gold()
                            })
                            .child(badge_label),
                    )
                })
        };

        let resolve_ynison_track = |track_id: &str| -> String {
            self.ui
                .current_track
                .iter()
                .chain(self.ui.queue.iter())
                .chain(self.ui.liked_tracks.iter())
                .chain(self.ui.history_tracks.iter())
                .chain(self.stats_resolved_tracks.values())
                .find(|t| t.id == track_id)
                .map(|t| format!("{} — {}", t.artist_names(), t.display_title()))
                .unwrap_or_else(|| track_id.to_string())
        };
        let ynison_info = match &self.ui.ynison {
            Some(y) => format!(
                "Устройств: {} • Активное: {} • Трек: {}",
                y.device_count,
                y.active_device_name.as_deref().unwrap_or("нет"),
                y.current_track_id
                    .as_deref()
                    .map(resolve_ynison_track)
                    .unwrap_or_else(|| "—".into())
            ),
            None => "Нажми «Проверить», чтобы увидеть активные устройства".into(),
        };

        div()
            .flex()
            .flex_col()
            .gap_4()
            .px_6()
            .pb_8()
            .child(div().text_2xl().font_weight(FontWeight::BOLD).child("Настройки"))
            .when_some(self.available_update.clone(), |d, upd| {
                let busy = self.update_progress.is_some();
                d.child(
                    div()
                        .p_4()
                        .rounded(px(10.))
                        .bg(theme::with_alpha(theme::accent_gold(), 0.12))
                        .border_1()
                        .border_color(theme::with_alpha(theme::accent_gold(), 0.38))
                        .flex()
                        .flex_col()
                        .gap_3()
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
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .text_base()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(theme::accent_gold())
                                                .child(format!(
                                                    "Доступно обновление Noctune v{}",
                                                    upd.version
                                                )),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::text_secondary())
                                                .child(format!(
                                                    "Установлена v{} • архив {}",
                                                    updater::CURRENT_VERSION,
                                                    upd.asset_name
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("set_top_install_upd")
                                        .px_4()
                                        .py_2()
                                        .rounded_full()
                                        .bg(theme::accent_gold())
                                        .hover(|s| s.bg(theme::accent_gold_hover()))
                                        .active(|s| s.opacity(0.75))
                                        .cursor_pointer()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::text_on_accent())
                                        .whitespace_nowrap()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if this.update_progress.is_some() {
                                                return;
                                            }
                                            this.update_progress = Some(0.0);
                                            this.update_status_msg = Some(format!(
                                                "Скачиваю {}...",
                                                upd.asset_name
                                            ));
                                            let c = this.core.clone();
                                            let info = upd.clone();
                                            this.rt.spawn(async move {
                                                c.install_update(info).await;
                                            });
                                            cx.notify();
                                        }))
                                        .child(if busy {
                                            format!(
                                                "Установка {:.0}%...",
                                                self.update_progress.unwrap_or(0.0) * 100.0
                                            )
                                        } else {
                                            "Установить и перезапустить".into()
                                        }),
                                ),
                        )
                        .when_some(self.update_progress, |bar, frac| {
                            bar.child(
                                div()
                                    .w_full()
                                    .h(px(6.))
                                    .rounded_full()
                                    .bg(theme::bg_chip())
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(relative(frac.clamp(0.0, 1.0)))
                                            .rounded_full()
                                            .bg(theme::accent_gold()),
                                    ),
                            )
                        }),
                )
            })
            .child(self.render_provider_mode_card(cx))
            .child(
                div()
                    .p_5()
                    .rounded(px(10.))
                    .bg(theme::bg_card())
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(div().text_base().font_weight(FontWeight::BOLD).child("Качество звука"))
                    .when(is_yt_only, |d| {
                        d.child(
                            div()
                                .px_3p5()
                                .py_2p5()
                                .rounded(px(8.))
                                .bg(theme::with_alpha(theme::accent_gold(), 0.10))
                                .border_1()
                                .border_color(theme::with_alpha(theme::accent_gold(), 0.30))
                                .text_xs()
                                .text_color(theme::text_primary())
                                .child("В режиме «Только YouTube Music» аудиопотоки идут напрямую с YouTube Music (Opus / AAC, до 256 кбит/с с YouTube Premium) вместо Яндекс FLAC."),
                        )
                    })
                    .when(!is_yt_only && plus_inactive, |d| {
                        d.child(
                            div()
                                .px_3()
                                .py_2()
                                .rounded(px(8.))
                                .bg(theme::with_alpha(theme::accent_gold(), 0.12))
                                .border_1()
                                .border_color(theme::with_alpha(theme::accent_gold(), 0.3))
                                .text_xs()
                                .text_color(theme::accent_gold())
                                .child("Яндекс Плюс не активен — Lossless (FLAC) и максимальный битрейт могут быть недоступны."),
                        )
                    })
                    .when(!is_yt_only, |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_2()
                                .child(q_btn(AudioQuality::Lossless, s.quality, cx))
                                .child(q_btn(AudioQuality::High, s.quality, cx))
                                .child(q_btn(AudioQuality::Standard, s.quality, cx)),
                        )
                    })
                    .child(
                        div()
                            .id("set_norm")
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let next = !this.ui.settings.normalization;
                                this.core.set_normalization(next);
                                this.ui.settings.normalization = next;
                                cx.notify();
                            }))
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
                                            .text_color(theme::text_primary())
                                            .child("Нормализация громкости"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_muted())
                                            .child("Выравнивает громкость тихих и громких треков"),
                                    ),
                            )
                            .child(macos_toggle("set_norm_tog", s.normalization)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_3()
                                    .when(dj_active, |d| d.opacity(0.45))
                                    .child(
                                        div()
                                            .w(self.spx(150.))
                                            .text_sm()
                                            .text_color(theme::text_secondary())
                                            .child(format!(
                                                "Кроссфейд: {:.0} сек",
                                                s.crossfade_secs
                                            )),
                                    )
                                    .child(bar_slider(
                                        "xfade_sl",
                                        s.crossfade_secs / 10.0,
                                        18.0,
                                        theme::accent_gold(),
                                        theme::bg_chip(),
                                        Some(220.0),
                                        cx.listener(|this, &ratio: &f32, _, cx| {
                                            let rounded = (ratio * 10.0).round();
                                            let cur = this.ui.settings.crossfade_secs;
                                            if (rounded - cur).abs() < 0.05 {
                                                return;
                                            }
                                            this.core.set_crossfade(rounded);
                                            this.ui.settings.crossfade_secs = rounded;
                                            cx.notify();
                                        }),
                                    )),
                            )
                            .when(dj_active, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .px_2p5()
                                                .py_1()
                                                .rounded_full()
                                                .bg(theme::with_alpha(theme::accent_gold(), 0.15))
                                                .border_1()
                                                .border_color(theme::with_alpha(
                                                    theme::accent_gold(),
                                                    0.35,
                                                ))
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme::accent_gold())
                                                .child("Управляется Club AI DJ"),
                                        )
                                        .child(self.action_chip(
                                            "set_disable_ai_dj",
                                            "Выключить AI DJ",
                                            cx.listener(|this, _, _, cx| {
                                                this.ui.dj_enabled = false;
                                                this.ui.settings.dj_enabled = false;
                                                let c = this.core.clone();
                                                let st = this.ui.dj_style;
                                                let sm = this.ui.dj_set_mode;
                                                let sc = this.ui.dj_transition_secs;
                                                let bm = this.ui.dj_beatmatch;
                                                this.rt.spawn(async move {
                                                    c.set_dj_config(false, st, sm, sc, bm).await;
                                                });
                                                this.show_toast(
                                                    "Club AI DJ выключен — работает обычный кроссфейд",
                                                );
                                                cx.notify();
                                            }),
                                        )),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .p_5()
                    .rounded(px(10.))
                    .bg(theme::bg_card())
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(div().text_base().font_weight(FontWeight::BOLD).child("Интерфейс и масштаб"))
                    .child(div().flex().flex_col().gap_2()
                        .child(div().text_sm().child("Частота кадров интерфейса"))
                        .when(cfg!(windows), |d| d.child(
                            div().id("desktop-vsync").flex().items_center().justify_between()
                                .gap_3().py_2().cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let enabled = !this.ui.settings.desktop_vsync;
                                    this.ui.settings.desktop_vsync = enabled;
                                    this.core.mutate_settings(|settings| settings.desktop_vsync = enabled);
                                    cx.notify();
                                }))
                                .child(div().flex_1().min_w_0().flex().flex_col().gap_1()
                                    .child(div().text_sm().child("VSync · Синхронизация с монитором"))
                                    .child(div().text_xs().text_color(theme::text_secondary())
                                        .child("Следует за окном при смене монитора. Лимит FPS ниже частоты экрана сохраняется.")))
                                .child(macos_toggle("desktop-vsync-toggle", s.desktop_vsync))
                        ))
                        .child(div().flex().flex_wrap().gap_2().children(
                            [(0u16, "Без ограничений"), (240, "240 FPS"), (120, "120 FPS"),
                             (60, "60 FPS"), (30, "30 FPS")].into_iter().map(|(fps, label)| {
                                let selected = self.ui.settings.desktop_fps == fps;
                                div().id(("desktop-fps", fps as usize))
                                    .px_3().py_2().rounded_full().cursor_pointer()
                                    .text_xs().font_weight(FontWeight::MEDIUM)
                                    .bg(if selected { theme::accent_gold() } else { theme::bg_chip() })
                                    .text_color(if selected { theme::text_on_accent() } else { theme::text_primary() })
                                    .when(!selected, |d| d.hover(|s| s.bg(theme::bg_chip_hover())))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.ui.settings.desktop_fps != fps {
                                            this.ui.settings.desktop_fps = fps;
                                            this.core.set_desktop_fps(fps);
                                            cx.notify();
                                        }
                                    }))
                                    .child(label)
                            })
                        ))
                        .child(div().text_xs().text_color(theme::text_secondary())
                            .child("Лимит для прокрутки и активных анимаций. Фоновые эффекты и неактивное окно экономят GPU.")))
                                .child(self.action_chip(
                                    "show_scrollbar",
                                    if self.ui.settings.show_scrollbar { "Боковая полоса прокрутки · Вкл" } else { "Боковая полоса прокрутки · Выкл" },
                                    cx.listener(|this, _, _, cx| {
                                        let enabled = !this.ui.settings.show_scrollbar;
                                        this.ui.settings.show_scrollbar = enabled;
                                        this.core.set_scrollbar(enabled);
                                        cx.notify();
                                    }),
                                ))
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
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(theme::text_primary())
                                            .child(format!(
                                                "Масштаб интерфейса: {}%",
                                                (self.scale_preview.unwrap_or(self.ui_scale) * 100.0).round() as u32
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_muted())
                                            .child("Горячие клавиши: Ctrl + / Ctrl − / Ctrl 0"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .child(self.action_chip(
                                        "ui_scale_down",
                                        "−5%",
                                        cx.listener(|this, _, _, cx| {
                                            this.set_ui_scale(this.ui_scale - 0.05, cx);
                                        }),
                                    ))
                                    .child(bar_slider(
                                        "ui_scale_sl",
                                        ((self.scale_preview.unwrap_or(self.ui_scale) - 0.75) / 0.75).clamp(0.0, 1.0),
                                        18.0,
                                        theme::accent_gold(),
                                        theme::bg_chip(),
                                        Some(160.0),
                                        cx.listener(|this, &ratio: &f32, _, cx| {
                                            this.center_scroll.active_y = false;
                                            this.scale_preview = Some((15.0 + ratio * 15.0).round() / 20.0);
                                            cx.notify();
                                        }),
                                    ))
                                    .child(self.action_chip(
                                        "ui_scale_up",
                                        "+5%",
                                        cx.listener(|this, _, _, cx| {
                                            this.set_ui_scale(this.ui_scale + 0.05, cx);
                                        }),
                                    ))
                                    .child(self.action_chip(
                                        "ui_scale_reset",
                                        "100%",
                                        cx.listener(|this, _, _, cx| {
                                            this.set_ui_scale(1.0, cx);
                                        }),
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .pt_2()
                            .border_t_1()
                            .border_color(theme::hairline())
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::text_primary())
                                            .child("Компоновка интерфейса"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_muted())
                                            .child("Выбери один из 4 режимов расположения панелей — применяется мгновенно"),
                                    ),
                            )
                            .child({
                                let cur_mode = self.layout_mode();
                                let accent = theme::accent_gold();
                                let modes: [(&'static str, noctune_cache::LayoutMode, &'static str, &'static str); 4] = [
                                    (
                                        "layout_mode_classic",
                                        noctune_cache::LayoutMode::Classic,
                                        "Классика",
                                        "Левый сайдбар + нижний бар плеера",
                                    ),
                                    (
                                        "layout_mode_right_player",
                                        noctune_cache::LayoutMode::RightPlayer,
                                        "Правый плеер",
                                        "Без нижнего бара, мобильный плеер справа",
                                    ),
                                    (
                                        "layout_mode_mobile_hub",
                                        noctune_cache::LayoutMode::MobileHub,
                                        "Мобильный хаб",
                                        "Без сайдбара и низа, всё в правом меню",
                                    ),
                                    (
                                        "layout_mode_liquid_glass",
                                        noctune_cache::LayoutMode::LiquidGlass,
                                        "Жидкое стекло",
                                        "Плавающие стеклянные панели и контент на весь экран как в Apple Music",
                                    ),
                                ];
                                let mut row = div().flex().flex_wrap().gap_2p5();
                                for (id, mode, title, desc) in modes {
                                    let active = cur_mode == mode;
                                    let hi = if active {
                                        accent
                                    } else {
                                        theme::text_muted()
                                    };
                                    let hi_soft = if active {
                                        theme::with_alpha(accent, 0.24)
                                    } else {
                                        rgba(0xffffff16).into()
                                    };
                                    let preview = match mode {
                                        noctune_cache::LayoutMode::Classic => div()
                                            .w(px(86.))
                                            .h(px(52.))
                                            .p(px(3.))
                                            .rounded(px(6.))
                                            .bg(theme::bg_recessed())
                                            .border_1()
                                            .border_color(theme::hairline())
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .flex()
                                                    .gap(px(2.))
                                                    .child(div().w(px(16.)).h_full().rounded(px(2.)).bg(hi_soft))
                                                    .child(div().flex_1().h_full().rounded(px(2.)).bg(rgba(0xffffff0e)))
                                                    .child(div().w(px(18.)).h_full().rounded(px(2.)).bg(rgba(0xffffff12))),
                                            )
                                            .child(div().w_full().h(px(9.)).rounded(px(2.)).bg(hi)),
                                        noctune_cache::LayoutMode::RightPlayer => div()
                                            .w(px(86.))
                                            .h(px(52.))
                                            .p(px(3.))
                                            .rounded(px(6.))
                                            .bg(theme::bg_recessed())
                                            .border_1()
                                            .border_color(theme::hairline())
                                            .flex()
                                            .gap(px(2.))
                                            .child(div().w(px(16.)).h_full().rounded(px(2.)).bg(rgba(0xffffff12)))
                                            .child(div().flex_1().h_full().rounded(px(2.)).bg(rgba(0xffffff0e)))
                                            .child(
                                                div()
                                                    .w(px(24.))
                                                    .h_full()
                                                    .p(px(2.))
                                                    .rounded(px(2.))
                                                    .bg(hi_soft)
                                                    .border_1()
                                                    .border_color(hi)
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(2.))
                                                    .child(div().w_full().h(px(16.)).rounded(px(2.)).bg(hi))
                                                    .child(div().w_full().h(px(3.)).rounded_full().bg(rgba(0xffffff38))),
                                            ),
                                        noctune_cache::LayoutMode::MobileHub => div()
                                            .w(px(86.))
                                            .h(px(52.))
                                            .p(px(3.))
                                            .rounded(px(6.))
                                            .bg(theme::bg_recessed())
                                            .border_1()
                                            .border_color(theme::hairline())
                                            .flex()
                                            .gap(px(2.))
                                            .child(div().flex_1().h_full().rounded(px(2.)).bg(rgba(0xffffff0e)))
                                            .child(
                                                div()
                                                    .w(px(26.))
                                                    .h_full()
                                                    .p(px(2.))
                                                    .rounded(px(2.))
                                                    .bg(hi_soft)
                                                    .border_1()
                                                    .border_color(hi)
                                                    .flex()
                                                    .flex_col()
                                                    .justify_between()
                                                    .child(div().w_full().h(px(18.)).rounded(px(2.)).bg(rgba(0xffffff20)))
                                                    .child(div().w_full().h(px(7.)).rounded(px(2.)).bg(hi)),
                                            ),
                                        noctune_cache::LayoutMode::LiquidGlass => div()
                                            .relative()
                                            .w(px(86.))
                                            .h(px(52.))
                                            .rounded(px(8.))
                                            .bg(theme::bg_recessed())
                                            .border_1()
                                            .border_color(if active { hi } else { theme::hairline() })
                                            .overflow_hidden()
                                            .child(
                                                // Full-bleed background cards hint
                                                div()
                                                    .absolute()
                                                    .inset_0()
                                                    .p(px(5.))
                                                    .pl(px(24.))
                                                    .pt(px(14.))
                                                    .flex()
                                                    .gap(px(3.))
                                                    .child(div().w(px(18.)).h(px(18.)).rounded(px(3.)).bg(rgba(0xffffff18)))
                                                    .child(div().w(px(18.)).h(px(18.)).rounded(px(3.)).bg(rgba(0xffffff12)))
                                                    .child(div().w(px(18.)).h(px(18.)).rounded(px(3.)).bg(rgba(0xffffff0c))),
                                            )
                                            .child(
                                                // Floating glass sidebar
                                                div()
                                                    .absolute()
                                                    .top(px(3.))
                                                    .bottom(px(3.))
                                                    .left(px(3.))
                                                    .w(px(16.))
                                                    .rounded(px(5.))
                                                    .bg(hi_soft)
                                                    .border_1()
                                                    .border_color(rgba(0xffffff38)),
                                            )
                                            .child(
                                                // Floating top capsule
                                                div()
                                                    .absolute()
                                                    .top(px(3.))
                                                    .left(px(22.))
                                                    .right(px(4.))
                                                    .h(px(8.))
                                                    .rounded_full()
                                                    .bg(rgba(0xffffff22))
                                                    .border_1()
                                                    .border_color(rgba(0xffffff36)),
                                            )
                                            .child(
                                                // Floating bottom Now Playing glass dock
                                                div()
                                                    .absolute()
                                                    .bottom(px(3.))
                                                    .left(px(23.))
                                                    .right(px(5.))
                                                    .h(px(11.))
                                                    .rounded_full()
                                                    .bg(hi)
                                                    .border_1()
                                                    .border_color(rgba(0xffffff55)),
                                            ),
                                    };
                                    row = row.child(
                                        div()
                                            .id(id)
                                            .flex_1()
                                            .min_w(px(195.))
                                            .p_3()
                                            .rounded(px(10.))
                                            .bg(if active {
                                                theme::bg_chip_hover()
                                            } else {
                                                theme::bg_chip()
                                            })
                                            .border_1()
                                            .border_color(if active {
                                                accent
                                            } else {
                                                rgba(0xffffff14).into()
                                            })
                                            .hover(|s| s.bg(theme::bg_chip_hover()))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .gap_3()
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.apply_layout_mode(mode, window, cx);
                                            }))
                                            .child(preview)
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
                                                            .text_color(if active {
                                                                theme::white()
                                                            } else {
                                                                theme::text_primary()
                                                            })
                                                            .child(title),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(theme::text_muted())
                                                            .child(desc),
                                                    ),
                                            ),
                                    );
                                }
                                row
                            })
                            .when(self.layout_mode() == noctune_cache::LayoutMode::LiquidGlass, |d| {
                                let cur_mat = self.ui.settings.desktop_glass_material;
                                let mats = [
                                    (
                                        "glass_mat_regular",
                                        noctune_cache::GlassMaterialMode::Regular,
                                        "Стандарт (Regular)",
                                    ),
                                    (
                                        "glass_mat_clear",
                                        noctune_cache::GlassMaterialMode::Clear,
                                        "Прозрачное (Clear)",
                                    ),
                                    (
                                        "glass_mat_solid",
                                        noctune_cache::GlassMaterialMode::Solid,
                                        "Плотный (Solid)",
                                    ),
                                ];
                                let mut seg = div()
                                    .p(px(3.))
                                    .rounded_full()
                                    .bg(theme::bg_recessed())
                                    .border_1()
                                    .border_color(theme::hairline())
                                    .flex()
                                    .items_center()
                                    .gap_1();
                                for (mid, mat, label) in mats {
                                    let active = cur_mat == mat;
                                    seg = seg.child(
                                        div()
                                            .id(mid)
                                            .px_3p5()
                                            .py_1p5()
                                            .rounded_full()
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
                                                    s.bg(theme::bg_chip_hover()).text_color(theme::white())
                                                }
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.ui.settings.desktop_glass_material = mat;
                                                this.core.mutate_settings(|s| {
                                                    s.desktop_glass_material = mat;
                                                });
                                                this.sync_window_background_appearance(
                                                    this.layout_mode(),
                                                    window,
                                                );
                                                cx.notify();
                                            }))
                                            .child(label),
                                    );
                                }
                                d.child(
                                    div()
                                        .pt_1()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .justify_between()
                                        .gap_3()
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_0p5()
                                                .child(
                                                    div()
                                                        .text_sm()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(theme::text_primary())
                                                        .child("Материал стекла"),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(theme::text_muted())
                                                        .child("Баланс прозрачности и читаемости — Solid сохраняет точную геометрию без прозрачности"),
                                                ),
                                        )
                                        .child(seg),
                                )
                            }),
                    )
                    .child(
                        div()
                            .pt_2()
                            .border_t_1()
                            .border_color(theme::hairline())
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::text_primary())
                                            .child("Цветовая гамма"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_muted())
                                            .child("Акцентный цвет и фон интерфейса применяются мгновенно"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .children(theme::ACCENT_PRESETS.iter().enumerate().map(|(ai, p)| {
                                        let active = self.ui.settings.theme_accent == p.id
                                            || (self.ui.settings.theme_accent.is_empty() && ai == 0);
                                        let pid = p.id.to_string();
                                        let bg_now = self.ui.settings.theme_bg.clone();
                                        div()
                                            .id(SharedString::from(format!("accent_sw_{ai}")))
                                            .px_2p5()
                                            .py_1()
                                            .rounded_full()
                                            .bg(if active {
                                                theme::bg_chip_hover()
                                            } else {
                                                theme::bg_chip()
                                            })
                                            .border_1()
                                            .border_color(if active {
                                                rgb(p.primary_hex)
                                            } else {
                                                rgba(0xffffff14)
                                            })
                                            .hover(|s| s.bg(theme::bg_chip_hover()))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                theme::apply_theme(&pid, &bg_now);
                                                this.ui.settings.theme_accent = pid.clone();
                                                this.core.set_theme(pid.clone(), bg_now.clone());
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .size(px(12.))
                                                    .rounded_full()
                                                    .bg(rgb(p.primary_hex)),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(if active {
                                                        FontWeight::BOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .text_color(if active {
                                                        theme::white()
                                                    } else {
                                                        theme::text_secondary()
                                                    })
                                                    .child(p.label),
                                            )
                                    })),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .children(theme::BG_PRESETS.iter().enumerate().map(|(bi, b)| {
                                        let active = self.ui.settings.theme_bg == b.id
                                            || (self.ui.settings.theme_bg.is_empty() && bi == 0);
                                        let bid = b.id.to_string();
                                        let acc_now = self.ui.settings.theme_accent.clone();
                                        div()
                                            .id(SharedString::from(format!("bg_sw_{bi}")))
                                            .px_2p5()
                                            .py_1()
                                            .rounded(px(8.))
                                            .bg(rgb(b.island_hex))
                                            .border_1()
                                            .border_color(if active {
                                                theme::accent_gold()
                                            } else {
                                                rgba(0xffffff1a).into()
                                            })
                                            .hover(|s| s.border_color(theme::white()))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                theme::apply_theme(&acc_now, &bid);
                                                this.ui.settings.theme_bg = bid.clone();
                                                this.core.set_theme(acc_now.clone(), bid.clone());
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .size(px(12.))
                                                    .rounded(px(3.))
                                                    .bg(rgb(b.outer_hex))
                                                    .border_1()
                                                    .border_color(rgba(0xffffff33)),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(if active {
                                                        FontWeight::BOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .text_color(if active {
                                                        theme::white()
                                                    } else {
                                                        theme::text_secondary()
                                                    })
                                                    .child(b.label),
                                            )
                                    })),
                            ),
                    )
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
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child(panel_widths_label),
                            )
                            .child(self.action_chip(
                                "reset_panels",
                                "Сбросить панели",
                                cx.listener(|this, _, _, cx| {
                                    let mode = this.layout_mode();
                                    this.sidebar_width = if mode == noctune_cache::LayoutMode::LiquidGlass {
                                        264.0
                                    } else {
                                        274.0
                                    };
                                    this.lg_sidebar_manual_collapsed = false;
                                    this.right_panel_width = match mode {
                                        noctune_cache::LayoutMode::Classic => 302.0,
                                        noctune_cache::LayoutMode::LiquidGlass => 340.0,
                                        noctune_cache::LayoutMode::RightPlayer
                                        | noctune_cache::LayoutMode::MobileHub => 356.0,
                                    };
                                    this.core.set_ui_layout(
                                        this.ui_scale,
                                        this.sidebar_width,
                                        this.right_panel_width,
                                    );
                                    this.show_toast("Ширина панелей сброшена");
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(
                        div()
                            .pt_2()
                            .border_t_1()
                            .border_color(theme::hairline())
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .id("set_holiday_drawer_toggle")
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .py_1()
                                    .rounded(px(8.))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.holiday_section_open = !this.holiday_section_open;
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::text_primary())
                                                    .child("Сезонное оформление (15 дек — 15 янв)"),
                                            )
                                            .when(!in_holiday_season, |d| {
                                                d.child(
                                                    div()
                                                        .px_2()
                                                        .py_0p5()
                                                        .rounded_full()
                                                        .bg(theme::bg_chip())
                                                        .text_xs()
                                                        .text_color(theme::text_muted())
                                                        .whitespace_nowrap()
                                                        .child("Сейчас вне сезона"),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme::text_secondary())
                                            .whitespace_nowrap()
                                            .child(if self.holiday_section_open {
                                                "Свернуть ▲"
                                            } else {
                                                "Развернуть ▼"
                                            }),
                                    ),
                            )
                            .when(self.holiday_section_open, |d| {
                                d.child(
                                    div()
                                        .id("set_holiday_lights")
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_4()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let enabled = !this.ui.settings.holiday_lights;
                                            this.ui.settings.holiday_lights = enabled;
                                            this.core.mutate_settings(|settings| {
                                                settings.holiday_lights = enabled
                                            });
                                            this.refresh_holiday_event();
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_sm()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .child("Новогодняя гирлянда"),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(theme::text_muted())
                                                        .child("С 15 декабря по 15 января. Лампочки переливаются в такт музыке и лопаются по нажатию. 31 декабря и в новогоднюю полночь появится салют."),
                                                ),
                                        )
                                        .child(macos_toggle("set_lights_tog", s.holiday_lights)),
                                )
                                .when(s.holiday_lights, |d| {
                                    d.child(
                                        div()
                                            .id("set_holiday_cat")
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_4()
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let enabled = !this.ui.settings.holiday_cat_repairs;
                                                this.ui.settings.holiday_cat_repairs = enabled;
                                                this.core.mutate_settings(|settings| {
                                                    settings.holiday_cat_repairs = enabled
                                                });
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .flex()
                                                    .flex_col()
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .child("Кот-ремонтник"),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(theme::text_muted())
                                                            .child("Кот чинит разбитые лампочки. Нажми на него, чтобы прогнать, а потом на рыбку, чтобы позвать обратно."),
                                                    ),
                                            )
                                            .child(macos_toggle(
                                                "set_cat_tog",
                                                s.holiday_cat_repairs,
                                            )),
                                    )
                                    .when(s.holiday_cat_repairs, |d| {
                                        use noctune_cache::settings::CatCoat::*;
                                        let coats = [
                                            (Ginger, "Рыжий", 0xf49a48),
                                            (Grey, "Серый", 0x9caec9),
                                            (White, "Белый", 0xfaf5eb),
                                            (Black, "Чёрный", 0x383748),
                                            (Random, "Случайный", 0x91e4cd),
                                        ];
                                        d.child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .text_sm()
                                                        .text_color(theme::text_secondary())
                                                        .child("Окрас кота"),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_wrap()
                                                        .gap_2()
                                                        .children(coats.into_iter().enumerate().map(
                                                            |(i, (coat, label, swatch))| {
                                                                let selected =
                                                                    s.holiday_cat_coat == coat;
                                                                div()
                                                                    .id(("cat-coat", i))
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap_2()
                                                                    .px_3()
                                                                    .py_2()
                                                                    .rounded_full()
                                                                    .bg(theme::bg_chip())
                                                                    .border_1()
                                                                    .border_color(if selected {
                                                                        theme::accent_gold()
                                                                    } else {
                                                                        theme::bg_chip()
                                                                    })
                                                                    .hover(|s| {
                                                                        s.bg(theme::bg_chip_hover())
                                                                    })
                                                                    .cursor_pointer()
                                                                    .text_xs()
                                                                    .child(
                                                                        div()
                                                                            .size(px(13.))
                                                                            .rounded_full()
                                                                            .bg(rgb(swatch))
                                                                            .border_1()
                                                                            .border_color(rgba(
                                                                                0xffffff45,
                                                                            )),
                                                                    )
                                                                    .child(label)
                                                                    .on_click(cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            this.ui
                                                                                .settings
                                                                                .holiday_cat_coat =
                                                                                coat;
                                                                            this.core.mutate_settings(
                                                                                |settings| {
                                                                                    settings.holiday_cat_coat = coat
                                                                                },
                                                                            );
                                                                            cx.notify();
                                                                        },
                                                                    ))
                                                            },
                                                        )),
                                                ),
                                        )
                                    })
                                })
                                .child(
                                    div()
                                        .id("set_holiday_tree")
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_4()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let enabled = !this.ui.settings.holiday_tree;
                                            this.ui.settings.holiday_tree = enabled;
                                            this.core.mutate_settings(|settings| {
                                                settings.holiday_tree = enabled
                                            });
                                            this.refresh_holiday_event();
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_sm()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .child("Новогодняя ёлка на главной"),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(theme::text_muted())
                                                        .child(format!(
                                                            "С 15 декабря по 15 января. На звезде — «{}», а на ветках висят твои частые исполнители (клик запускает Волну по артисту).",
                                                            self.wave_label()
                                                        )),
                                                ),
                                        )
                                        .child(macos_toggle("set_tree_tog", s.holiday_tree)),
                                )
                                .child(
                                    div()
                                        .id("set_snow_effect")
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_4()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let enabled = !this.ui.settings.snow_effect;
                                            this.ui.settings.snow_effect = enabled;
                                            this.core.mutate_settings(|settings| {
                                                settings.snow_effect = enabled
                                            });
                                            this.refresh_holiday_event();
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_sm()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .child("Снегопад и сугробы"),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(theme::text_muted())
                                                        .child("С 15 декабря по 15 января. Снег идёт и на паузе, и когда ты работаешь в другом окне."),
                                                ),
                                        )
                                        .child(macos_toggle("set_snow_tog", s.snow_effect)),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .p_5()
                    .rounded(px(10.))
                    .bg(theme::bg_card())
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(div().text_base().font_weight(FontWeight::BOLD).child(if is_yt_only {
                        "Система"
                    } else {
                        "Система и Ynison"
                    }))
                    .when(cfg!(target_os = "windows"), |d| {
                        d.child(
                            div()
                                .id("set_tray")
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let next = !this.ui.settings.minimize_to_tray;
                                    this.core.set_minimize_to_tray(next);
                                    this.ui.settings.minimize_to_tray = next;
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_sm()
                                        .child("Скрывать в трей при закрытии окна"),
                                )
                                .child(macos_toggle("set_tray_tog", s.minimize_to_tray)),
                        )
                    })
                    .when(cfg!(target_os = "macos"), |d| {
                        d.child(
                            div()
                                .id("set_macos_bar")
                                .flex()
                                .items_center()
                                .justify_between()
                                .cursor_pointer()
                                .gap_3()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let next = !this.ui.settings.macos_menubar_widget;
                                    this.core.set_macos_menubar_widget(next);
                                    this.ui.settings.macos_menubar_widget = next;
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child("Виджет плеера в строке меню (macOS)"),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::text_muted())
                                                .child("Обложка, название, артист и кнопки в правом углу бара. Системную кнопку [▶] macOS можно скрыть в «Пункт управления → Исполняется»."),
                                        ),
                                )
                                .child(macos_toggle("set_mac_tog", s.macos_menubar_widget)),
                        )
                    })
                    .child(
                        div()
                            .id("set_discord")
                            .flex()
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let next = !this.ui.settings.discord_rpc_enabled;
                                this.core.set_discord_rpc_enabled(next);
                                this.ui.settings.discord_rpc_enabled = next;
                                cx.notify();
                            }))
                            .gap_3()
                            .child(div().flex_1().min_w_0().flex().flex_col().gap_1()
                                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD)
                                    .child("Discord Rich Presence"))
                                .child(div().text_xs().text_color(theme::text_muted())
                                    .child("Показывать трек и исполнителя в профиле Discord. Для этого открой Discord на компьютере.")))
                            .child(macos_toggle("set_rpc_tog", s.discord_rpc_enabled)),
                    )
                    .when(s.discord_rpc_enabled, |d| {
                        d.child(self.discord_option("rpc_cover", "Показывать обложку",
                            |s| &mut s.discord_show_cover, s.discord_show_cover, cx))
                            .child(self.discord_option("rpc_time", "Показывать время и длительность",
                                |s| &mut s.discord_show_time, s.discord_show_time, cx))
                            .child(self.discord_option("rpc_pause", "Оставлять статус на паузе",
                                |s| &mut s.discord_show_paused, s.discord_show_paused, cx))
                    })
                    .child(
                        div()
                            .id("set_stream_widget")
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let enabled = !this.ui.settings.stream_widget_enabled;
                                this.set_stream_widget_enabled(enabled, cx);
                            }))
                            .child(
                                div().flex_1().min_w_0().flex().flex_col().gap_1()
                                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD)
                                        .child("Виджет «Сейчас играет» для OBS"))
                                    .child(div().text_xs().text_color(theme::text_muted())
                                        .child("В OBS добавь источник «Браузер» и вставь ссылку. Размер 360 × 120. Работает на этом компьютере.")),
                            )
                            .child(macos_toggle("set_stream_widget_tog", s.stream_widget_enabled)),
                    )
                    .when(s.stream_widget_enabled, |d| {
                        d.child(
                            div().id("copy-obs-url").mx_2().px_3().py_2()
                                .rounded(px(10.)).bg(theme::bg_chip())
                                .hover(|s| s.bg(theme::bg_chip_hover()))
                                .flex().flex_wrap().items_center().justify_between().gap_3()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        crate::stream_widget::url(),
                                    ));
                                    this.show_toast("Ссылка для OBS скопирована");
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .child(crate::stream_widget::url()),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::accent_gold())
                                        .whitespace_nowrap()
                                        .child("Скопировать ссылку для OBS"),
                                ),
                        )
                        .child(
                            div()
                                .id("set_stream_widget_cover")
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let enabled = !this.ui.settings.stream_widget_show_cover;
                                    this.ui.settings.stream_widget_show_cover = enabled;
                                    this.core.mutate_settings(|settings| {
                                        settings.stream_widget_show_cover = enabled
                                    });
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child("Показывать обложку"),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::text_muted())
                                                .child("Показывать обложку рядом с названием трека."),
                                        ),
                                )
                                .child(macos_toggle(
                                    "set_stream_widget_cover_tog",
                                    s.stream_widget_show_cover,
                                )),
                        )
                        .child(
                            div()
                                .id("set_stream_widget_progress")
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let enabled = !this.ui.settings.stream_widget_show_progress;
                                    this.ui.settings.stream_widget_show_progress = enabled;
                                    this.core.mutate_settings(|settings| {
                                        settings.stream_widget_show_progress = enabled
                                    });
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child("Показывать прогресс и время"),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::text_muted())
                                                .child("Показывать шкалу и длительность трека."),
                                        ),
                                )
                                .child(macos_toggle(
                                    "set_stream_widget_progress_tog",
                                    s.stream_widget_show_progress,
                                )),
                        )
                    })
                    .when(!is_yt_only, |d| {
                        d.child(
                            div()
                                .id("set_yn")
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let next = !this.ui.settings.ynison_enabled;
                                    this.core.set_ynison_enabled(next);
                                    this.ui.settings.ynison_enabled = next;
                                    if next {
                                        let c = this.core.clone();
                                        this.rt.spawn(async move { c.refresh_ynison(true).await });
                                    }
                                    cx.notify();
                                }))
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
                                                .child("Проверка активных устройств Яндекса"),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::text_muted())
                                                .child("Показывает, на каком устройстве сейчас открыта Яндекс Музыка (только просмотр)"),
                                        ),
                                )
                                .child(macos_toggle("set_yn_tog", s.ynison_enabled)),
                        )
                        .when(s.ynison_enabled, |d| {
                            d.child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap_3()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_xs()
                                            .text_color(theme::text_secondary())
                                            .child(ynison_info),
                                    )
                                    .child(self.action_chip(
                                        "yn_sync_now",
                                        "Проверить",
                                        cx.listener(|this, _, _, cx| {
                                            this.show_toast("Проверяю активные устройства...");
                                            let c = this.core.clone();
                                            this.rt.spawn(async move { c.refresh_ynison(true).await });
                                            cx.notify();
                                        }),
                                    )),
                            )
                        })
                    }),
            )
            .child(self.render_youtube_music_card(cx))
            .child(self.render_connect_settings_card(cx))
            .child(self.render_cloud_sync_card(cx))
            .child({
                let updates_y = self.settings_updates_y.clone();
                div()
                    .id("settings_updates_section")
                    .relative()
                    .p_5()
                    .rounded(px(10.))
                    .bg(theme::bg_card())
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        canvas(
                            move |bounds, _, _| {
                                updates_y
                                    .store(f32::from(bounds.origin.y).to_bits(), Ordering::Relaxed);
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size(px(1.0)),
                    )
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
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(FontWeight::BOLD)
                                            .child(format!(
                                                "Обновления (текущая v{})",
                                                updater::CURRENT_VERSION
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_secondary())
                                            .child(
                                                self.update_status_msg.clone().unwrap_or_else(|| {
                                                    "Проверка новых релизов Noctune".into()
                                                }),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .when_some(self.available_update.clone(), |d, upd| {
                                        let busy = self.update_progress.is_some();
                                        d.child(
                                            div()
                                                .id("set_install_upd")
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
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if this.update_progress.is_some() {
                                                        return;
                                                    }
                                                    this.update_progress = Some(0.0);
                                                    this.update_status_msg = Some(format!(
                                                        "Скачиваю {}...",
                                                        upd.asset_name
                                                    ));
                                                    let c = this.core.clone();
                                                    let info = upd.clone();
                                                    this.rt.spawn(async move {
                                                        c.install_update(info).await;
                                                    });
                                                    cx.notify();
                                                }))
                                                .child(if busy {
                                                    format!(
                                                        "Установка {:.0}%...",
                                                        self.update_progress.unwrap_or(0.0) * 100.0
                                                    )
                                                } else {
                                                    "Установить и перезапустить".into()
                                                }),
                                        )
                                    })
                                    .child(self.action_chip(
                                        "set_check_upd",
                                        if self.update_checking {
                                            "Проверяю..."
                                        } else {
                                            "Проверить обновления"
                                        },
                                        cx.listener(|this, _, _, cx| {
                                            if this.update_checking {
                                                return;
                                            }
                                            this.update_checking = true;
                                            this.update_status_msg =
                                                Some("Проверяю наличие обновлений...".into());
                                            let c = this.core.clone();
                                            this.rt.spawn(async move {
                                                c.check_for_updates(false).await;
                                            });
                                            cx.notify();
                                        }),
                                    )),
                            ),
                    )
                    .when_some(self.update_progress, |d, frac| {
                        d.child(
                            div()
                                .w_full()
                                .h(px(6.))
                                .rounded_full()
                                .bg(theme::bg_chip())
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(frac.clamp(0.0, 1.0)))
                                        .rounded_full()
                                        .bg(theme::accent_gold()),
                                ),
                        )
                    })
            })
            .child(
                div()
                    .p_5()
                    .rounded(px(10.))
                    .bg(theme::bg_card())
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
                            .gap_3()
                            .child(self.user_avatar_el(36.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(FontWeight::BOLD)
                                            .child("Кеш и аккаунт"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_secondary())
                                            .child(format!(
                                                "{usage} • {}",
                                                if is_yt_only {
                                                    if self.is_yt_authenticated() {
                                                        format!(
                                                            "YouTube Music: {}",
                                                            self.active_profile_display_label()
                                                        )
                                                    } else {
                                                        "YouTube Music (гость)".to_string()
                                                    }
                                                } else {
                                                    self.ui
                                                        .account
                                                        .as_ref()
                                                        .map(|a| format!(
                                                            "{} (UID {})",
                                                            a.account.login, a.account.uid
                                                        ))
                                                        .unwrap_or_default()
                                                }
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(self.action_chip(
                                "open_prof_from_set",
                                if is_yt_only {
                                    "Профиль YT"
                                } else {
                                    "Профиль и Плюс"
                                },
                                cx.listener(|this, _, _, cx| {
                                    this.navigate(Page::Profile, cx);
                                }),
                            ))
                            .child(self.action_chip(
                                "clear_cov",
                                "Очистить обложки",
                                cx.listener(|this, _, window, cx| {
                                    let core = this.core.clone();
                                    let clear = cx
                                        .background_executor()
                                        .spawn(async move { core.clear_cover_cache() });
                                    cx.spawn_in(window, async move |this, cx| {
                                        let res = clear.await;
                                        let _ = cx.update(|window, app| {
                                            if let Some(entity) = this.upgrade() {
                                                entity.update(app, |this, cx| {
                                                    match res {
                                                        Ok(()) => {
                                                            this.cover_paths.clear();
                                                            this.cover_path_order.clear();
                                                            this.cover_ambients.clear();
                                                            this.sampling_ambients.clear();
                                                            this.requested_covers
                                                                .borrow_mut()
                                                                .clear();
                                                            this.pending_covers
                                                                .borrow_mut()
                                                                .clear();
                                                            this.cover_cache.update(
                                                                cx,
                                                                |cache, cx| {
                                                                    cache.clear(window, cx);
                                                                },
                                                            );
                                                            this.scan_cache_usage(cx);
                                                            this.show_toast("Кеш обложек очищен");
                                                        }
                                                        Err(e) => {
                                                            this.show_toast(format!(
                                                                "Не удалось очистить кеш обложек: {e}"
                                                            ));
                                                        }
                                                    }
                                                    cx.notify();
                                                });
                                            }
                                        });
                                    })
                                    .detach();
                                }),
                            ))
                            .child(
                                div()
                                    .id("clear_offline_btn")
                                    .px_3()
                                    .py_1()
                                    .rounded_full()
                                    .bg(if self.confirm_clear_offline {
                                        theme::danger_red()
                                    } else {
                                        theme::bg_chip()
                                    })
                                    .hover(|s| {
                                        s.bg(if self.confirm_clear_offline {
                                            theme::danger_red()
                                        } else {
                                            theme::bg_chip_hover()
                                        })
                                    })
                                    .active(|s| s.opacity(0.72))
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::white())
                                    .whitespace_nowrap()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.confirm_clear_offline {
                                            this.confirm_clear_offline = false;
                                            let c = this.core.clone();
                                            let handle = this.rt.spawn(async move {
                                                c.clear_all_offline_tracks().await;
                                            });
                                            cx.spawn(async move |this, cx| {
                                                let _ = handle.await;
                                                let _ = this.update(cx, |this, cx| {
                                                    this.scan_cache_usage(cx);
                                                    cx.notify();
                                                });
                                            })
                                            .detach();
                                        } else {
                                            this.confirm_clear_offline = true;
                                            this.show_toast(
                                                "Нажми «Точно очистить?» ещё раз, чтобы удалить все офлайн-треки",
                                            );
                                        }
                                        cx.notify();
                                    }))
                                    .child(if self.confirm_clear_offline {
                                        "Точно очистить?"
                                    } else {
                                        "Очистить офлайн"
                                    }),
                            )
                            .when(is_yt_only, |d| {
                                d.child(self.action_chip(
                                    "set_cache_add_ym",
                                    "Добавить Яндекс (ЯМ + YT)",
                                    cx.listener(|this, _, _, cx| {
                                        this.set_provider_mode(MusicProviderMode::Hybrid, cx);
                                    }),
                                ))
                            })
                            .when(!is_yt_only, |d| {
                                d.child(
                                    div()
                                        .id("btn_logout")
                                        .px_3()
                                        .py_1()
                                        .rounded_full()
                                        .bg(if self.confirm_logout {
                                            theme::danger_red()
                                        } else {
                                            rgba(0xff4d4f18).into()
                                        })
                                        .hover(|s| {
                                            s.bg(if self.confirm_logout {
                                                theme::danger_red()
                                            } else {
                                                rgba(0xff4d4f2c).into()
                                            })
                                        })
                                        .active(|s| s.opacity(0.72))
                                        .cursor_pointer()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if self.confirm_logout {
                                            theme::white()
                                        } else {
                                            theme::danger_red()
                                        })
                                        .whitespace_nowrap()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if this.confirm_logout {
                                                this.confirm_logout = false;
                                                this.auth_provider_mode = this.provider_mode();
                                                this.core.logout();
                                                this.auth_required = true;
                                                this.auth_tab = super::auth::AuthTab::Qr;
                                                this.active_field = ActiveField::None;
                                                this.start_magic_qr_auth(true, cx);
                                            } else {
                                                this.confirm_logout = true;
                                                this.show_toast(
                                                    "Нажми «Точно выйти?» ещё раз для выхода",
                                                );
                                            }
                                            cx.notify();
                                        }))
                                        .child(if self.confirm_logout {
                                            "Точно выйти?"
                                        } else {
                                            "Выйти"
                                        }),
                                )
                            }),
                    ),
            )
            .child(self.render_diagnostics_card(cx))
    }

    fn render_provider_mode_card(&self, cx: &mut Context<Self>) -> gpui::Div {
        let cur_mode = self.provider_mode();
        let accent = theme::accent_gold();
        let mut cards_row = div().flex().flex_wrap().gap_2p5();
        for mode in MusicProviderMode::ALL {
            let active = cur_mode == mode;
            let (id, ic, hi) = match mode {
                MusicProviderMode::Hybrid => ("set_provider_hybrid", Icon::Sparkles, accent),
                MusicProviderMode::YandexOnly => ("set_provider_ym_only", Icon::Note, accent),
                MusicProviderMode::YoutubeOnly => {
                    ("set_provider_yt_only", Icon::Play, theme::danger_red())
                }
            };
            cards_row = cards_row.child(
                div()
                    .id(id)
                    .flex_1()
                    .min_w(self.spx(210.))
                    .p_3p5()
                    .rounded(px(10.))
                    .bg(if active {
                        theme::bg_chip_hover()
                    } else {
                        theme::bg_chip()
                    })
                    .border_1()
                    .border_color(if active {
                        hi
                    } else {
                        rgba(0xffffff14).into()
                    })
                    .hover(|s| s.bg(theme::bg_chip_hover()))
                    .active(|s| s.opacity(0.82))
                    .cursor_pointer()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_provider_mode(mode, cx);
                    }))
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
                                    .min_w_0()
                                    .child(
                                        div()
                                            .size(px(28.))
                                            .flex_shrink_0()
                                            .rounded(px(8.))
                                            .bg(if active {
                                                theme::with_alpha(hi, 0.20)
                                            } else {
                                                theme::bg_recessed()
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(icon(
                                                ic,
                                                14.0,
                                                if active { hi } else { theme::text_secondary() },
                                            )),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_sm()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(if active {
                                                theme::white()
                                            } else {
                                                theme::text_primary()
                                            })
                                            .child(mode.label_ru()),
                                    ),
                            )
                            .when(active, |d| {
                                d.child(
                                    div()
                                        .flex_shrink_0()
                                        .px_2()
                                        .py(px(1.5))
                                        .rounded_full()
                                        .bg(theme::with_alpha(hi, 0.18))
                                        .text_size(px(10.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(hi)
                                        .child("Активен"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child(mode.description_ru()),
                    ),
            );
        }

        div()
            .p_5()
            .rounded(px(10.))
            .bg(theme::bg_card())
            .flex()
            .flex_col()
            .gap_3p5()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .child("Режим сервисов (источники музыки)"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child("Переключай между гибридным каталогом, чистой Яндекс Музыкой и чистым YouTube Music без входа в Яндекс"),
                    ),
            )
            .child(cards_row)
    }

    fn render_youtube_music_card(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mode = self.provider_mode();
        if mode.is_yandex_only() {
            return div()
                .p_5()
                .rounded(px(10.))
                .bg(theme::bg_card())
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
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_base()
                                        .font_weight(FontWeight::BOLD)
                                        .child("YouTube Music"),
                                )
                                .child(
                                    div()
                                        .px_2p5()
                                        .py_0p5()
                                        .rounded_full()
                                        .bg(theme::bg_chip())
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text_muted())
                                        .child("Отключён"),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::text_secondary())
                                .child("YouTube Music отключён режимом «Только Яндекс Музыка»"),
                        ),
                )
                .child(
                    div()
                        .id("set_yt_enable_hybrid_btn")
                        .px_4()
                        .py_2()
                        .rounded_full()
                        .bg(theme::accent_gold())
                        .hover(|s| s.bg(theme::accent_gold_hover()))
                        .active(|s| s.opacity(0.78))
                        .cursor_pointer()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::text_on_accent())
                        .whitespace_nowrap()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.set_provider_mode(MusicProviderMode::Hybrid, cx);
                        }))
                        .child("Переключить на ЯМ + YT"),
                );
        }

        let yt = &self.ui.settings.yt_music;
        let enabled = yt.enabled;
        let status_text = if self.yt_status_text.trim().is_empty() {
            self.ui.yt_transport_status.ui_label()
        } else {
            self.yt_status_text.clone()
        };
        let status_color = if !enabled {
            theme::text_muted()
        } else if self.yt_check_busy {
            theme::accent_gold()
        } else {
            match &self.ui.yt_transport_status {
                YtTransportStatus::Socks5 { .. } | YtTransportStatus::HttpProxy { .. } => {
                    theme::badge_green()
                }
                YtTransportStatus::LanGateway { .. } => theme::accent_gold(),
                YtTransportStatus::Direct => theme::text_secondary(),
                YtTransportStatus::Unavailable { .. } => theme::danger_red(),
            }
        };

        let has_cookie = !yt.cookie_header.trim().is_empty();
        let has_oauth = !yt.oauth_token.trim().is_empty();
        let auth_configured = has_cookie || has_oauth;
        let yt_display_name = if !yt.account_name.trim().is_empty() {
            yt.account_name.trim().to_string()
        } else if auth_configured {
            "Аккаунт YouTube Music".to_string()
        } else {
            "Гостевой режим".to_string()
        };
        let yt_handle = yt.account_handle.trim().to_string();
        let yt_avatar_url = (!yt.account_avatar_url.trim().is_empty())
            .then(|| yt.account_avatar_url.trim().to_string());
        let yt_is_premium = yt.account_is_premium;
        let auth_status_label = if auth_configured {
            if yt_is_premium {
                "YouTube Premium".to_string()
            } else {
                "Авторизован".to_string()
            }
        } else {
            "Гостевой режим".to_string()
        };
        let yt_qr_uri = if auth_configured && has_cookie {
            self.core.yt_auth_qr_uri().ok()
        } else {
            None
        };
        let yt_qr_matrix = if self.yt_auth_show_qr {
            yt_qr_uri
                .as_deref()
                .and_then(noctune_api::auth::encode_qr_matrix)
        } else {
            None
        };
        let cookie_masked = if self.yt_cookie_buf.is_empty() {
            String::new()
        } else {
            let char_len = self.yt_cookie_buf.chars().count();
            format!("{} ({char_len} симв.)", "•".repeat(char_len.min(20)))
        };
        let cookie_placeholder = "Вставь Copy as cURL, заголовки, cookies.txt или код noctune-ytauth://...";

        type SettingsClickFn =
            Box<dyn Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static>;
        let yt_toggle_row =
            |id: &'static str,
             tog_id: &'static str,
             title: &'static str,
             subtitle: &'static str,
             checked: bool,
             on_click: SettingsClickFn| {
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .cursor_pointer()
                    .on_click(move |ev, win, app| on_click(ev, win, app))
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
                                    .text_color(theme::text_primary())
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_muted())
                                    .child(subtitle),
                            ),
                    )
                    .child(macos_toggle(tog_id, checked))
            };

        let mix_pct = yt.super_wave_yt_percent.min(100);
        let mix_presets: [u8; 6] = [0, 15, 25, 50, 75, 100];

        let mut card = div()
            .p_5()
            .rounded(px(10.))
            .bg(theme::bg_card())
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
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(FontWeight::BOLD)
                                            .child("YouTube Music"),
                                    )
                                    .child(
                                        div()
                                            .px_2p5()
                                            .py_0p5()
                                            .rounded_full()
                                            .bg(theme::with_alpha(status_color, 0.14))
                                            .border_1()
                                            .border_color(theme::with_alpha(status_color, 0.36))
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(status_color)
                                            .whitespace_nowrap()
                                            .child(if enabled {
                                                status_text
                                            } else {
                                                "YT: отключён".to_string()
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_muted())
                                    .child(if mode.is_youtube_only() {
                                        "Основной источник музыки в режиме «Только YouTube Music»"
                                    } else {
                                        "Изолированный транспорт для YouTube Music (Яндекс Музыка всегда работает напрямую без прокси)"
                                    }),
                            ),
                    )
                    .when(mode.is_hybrid(), |row| {
                        row.child(
                            div()
                                .id("set_yt_enabled")
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let next_mode = if this.ui.settings.yt_music.enabled {
                                        MusicProviderMode::YandexOnly
                                    } else {
                                        MusicProviderMode::Hybrid
                                    };
                                    this.set_provider_mode(next_mode, cx);
                                }))
                                .child(macos_toggle("set_yt_enabled_tog", enabled)),
                        )
                    }),
            )
            .child(
                div()
                    .pt_2()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_primary())
                            .child("Прокси для YouTube Music"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(div().flex_1().min_w(self.spx(240.)).child(
                                self.render_input_box(
                                    "set_yt_proxy_in",
                                    ActiveField::YtProxyUrl,
                                    &self.yt_proxy_buf,
                                    "socks5h://127.0.0.1:10808",
                                    cx,
                                ),
                            ))
                            .child(self.action_chip(
                                "set_yt_proxy_save",
                                "Сохранить",
                                cx.listener(|this, _, _, cx| {
                                    let val = this.yt_proxy_buf.clone();
                                    this.save_yt_proxy(val, cx);
                                }),
                            ))
                            .child(self.action_chip(
                                "set_yt_check_btn",
                                if self.yt_check_busy {
                                    "Проверяю…"
                                } else {
                                    "Проверить"
                                },
                                cx.listener(|this, _, _, cx| {
                                    this.check_yt_connectivity(cx);
                                }),
                            ))
                            .when(!self.yt_proxy_buf.trim().is_empty(), |d| {
                                d.child(self.action_chip(
                                    "set_yt_proxy_clear",
                                    "Сбросить",
                                    cx.listener(|this, _, _, cx| {
                                        this.yt_proxy_buf.clear();
                                        this.save_yt_proxy(String::new(), cx);
                                    }),
                                ))
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child("Поддерживаются socks5h://, socks5:// (автоматически обновляется до socks5h:// для удалённого DNS), http://, https:// и user:pass@host:port."),
                    ),
            );

        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            let host_enabled = yt.lan_gateway_host_enabled;
            card = card.child(
                div()
                    .pt_2()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(yt_toggle_row(
                        "set_yt_lan_host",
                        "set_yt_lan_host_tog",
                        "Запустить LAN-шлюз для Connect",
                        "Раздаёт доступ к YouTube Music устройствам из комнаты Connect по локальной сети через твой прокси или VPN",
                        host_enabled,
                        Box::new(cx.listener(|this, _, _, cx| {
                            let next = !this.ui.settings.yt_music.lan_gateway_host_enabled;
                            let port = this
                                .yt_gateway_port_buf
                                .trim()
                                .parse::<u16>()
                                .ok()
                                .filter(|&p| p >= 1024)
                                .unwrap_or(this.ui.settings.yt_music.lan_gateway_port);
                            this.ui.settings.yt_music.lan_gateway_host_enabled = next;
                            this.ui.settings.yt_music.lan_gateway_port = port;
                            this.yt_gateway_port_buf = port.to_string();
                            this.core.set_yt_lan_gateway_host(next, port);
                            cx.notify();
                        })),
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child("Порт LAN-шлюза:"),
                            )
                            .child(div().w(self.spx(118.)).child(self.render_input_box(
                                "set_yt_gw_port_in",
                                ActiveField::YtGatewayPort,
                                &self.yt_gateway_port_buf,
                                "47480",
                                cx,
                            )))
                            .child(self.action_chip(
                                "set_yt_gw_port_save",
                                "Сохранить порт",
                                cx.listener(|this, _, _, cx| {
                                    let val = this.yt_gateway_port_buf.clone();
                                    this.save_yt_gateway_port(val, cx);
                                }),
                            )),
                    ),
            );
        }

        card = card.child(yt_toggle_row(
            "set_yt_lan_client",
            "set_yt_lan_client_tog",
            "Использовать LAN-шлюз из Connect",
            "Если локальный прокси не задан, автоматически маршрутизировать YouTube Music через колонку или ПК из Connect",
            yt.use_lan_gateway,
            Box::new(cx.listener(|this, _, _, cx| {
                let next = !this.ui.settings.yt_music.use_lan_gateway;
                this.ui.settings.yt_music.use_lan_gateway = next;
                this.core.set_yt_use_lan_gateway(next);
                cx.notify();
            })),
        ));

        if mode.is_hybrid() {
            card = card
                .child(yt_toggle_row(
                    "set_yt_auto_fallback",
                    "set_yt_auto_fallback_tog",
                    "Авто-замена недоступных (YT Fallback)",
                    "Заблокированные или снятые с прав треки Яндекс Музыки автоматически воспроизводятся с YouTube Music",
                    yt.auto_fallback,
                    Box::new(cx.listener(|this, _, _, cx| {
                        let next = !this.ui.settings.yt_music.auto_fallback;
                        this.ui.settings.yt_music.auto_fallback = next;
                        this.core.set_yt_auto_fallback(next);
                        cx.notify();
                    })),
                ))
                .child(yt_toggle_row(
                    "set_yt_auto_uncensor",
                    "set_yt_auto_uncensor_tog",
                    "Авто-анцензор через YT (YT Uncut)",
                    "Зацензуренные треки Яндекса автоматически заменяются чистым оригиналом с YouTube (обычные треки остаются в YM FLAC)",
                    yt.auto_uncensor,
                    Box::new(cx.listener(|this, _, _, cx| {
                        let next = !this.ui.settings.yt_music.auto_uncensor;
                        this.ui.settings.yt_music.auto_uncensor = next;
                        this.core.set_yt_auto_uncensor(next);
                        cx.notify();
                    })),
                ))
                .child(yt_toggle_row(
                    "set_yt_unified_search",
                    "set_yt_unified_search_tog",
                    "Объединённый поиск (YM + YT)",
                    "Ищет одновременно по Яндекс Музыке и YouTube Music с дедупликацией и переключением источника в 1 клик",
                    yt.unified_search,
                    Box::new(cx.listener(|this, _, _, cx| {
                        let next = !this.ui.settings.yt_music.unified_search;
                        this.ui.settings.yt_music.unified_search = next;
                        this.core.set_yt_unified_search(next);
                        cx.notify();
                    })),
                ))
                .child(
                    div()
                        .pt_2()
                        .border_t_1()
                        .border_color(theme::hairline())
                        .flex()
                        .flex_col()
                        .gap_2()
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
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text_primary())
                                        .child(format!(
                                            "Super-Wave: доля YouTube Music — {mix_pct}%"
                                        )),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap_1()
                                        .children(mix_presets.into_iter().map(|pct| {
                                            let active = mix_pct == pct;
                                            div()
                                                .id(SharedString::from(format!("yt_mix_p_{pct}")))
                                                .px_2()
                                                .py_0p5()
                                                .rounded_full()
                                                .cursor_pointer()
                                                .text_xs()
                                                .font_weight(if active {
                                                    FontWeight::BOLD
                                                } else {
                                                    FontWeight::MEDIUM
                                                })
                                                .bg(if active {
                                                    theme::accent_gold()
                                                } else {
                                                    theme::bg_chip()
                                                })
                                                .text_color(if active {
                                                    theme::text_on_accent()
                                                } else {
                                                    theme::text_secondary()
                                                })
                                                .hover(move |s| {
                                                    if active {
                                                        s.bg(theme::accent_gold_hover())
                                                    } else {
                                                        s.bg(theme::bg_chip_hover())
                                                            .text_color(theme::white())
                                                    }
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.ui.settings.yt_music.super_wave_yt_percent =
                                                        pct;
                                                    this.core.set_yt_super_wave_percent(pct);
                                                    cx.notify();
                                                }))
                                                .child(format!("{pct}%"))
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(bar_slider(
                                    "yt_wave_mix_sl",
                                    mix_pct as f32 / 100.0,
                                    18.0,
                                    theme::accent_gold(),
                                    theme::bg_chip(),
                                    Some(240.0),
                                    cx.listener(|this, &ratio: &f32, _, cx| {
                                        let next = (ratio * 100.0).round().clamp(0.0, 100.0) as u8;
                                        if this.ui.settings.yt_music.super_wave_yt_percent != next {
                                            this.ui.settings.yt_music.super_wave_yt_percent = next;
                                            this.core.set_yt_super_wave_percent(next);
                                            cx.notify();
                                        }
                                    }),
                                ))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::text_muted())
                                        .child(if mix_pct == 0 {
                                            "Только Моя волна Яндекса"
                                        } else if mix_pct == 100 {
                                            "Только радио YouTube Music"
                                        } else {
                                            "Смешанный поток с кросс-дедупликацией"
                                        }),
                                ),
                        ),
                );
        }

        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            card = card.child(yt_toggle_row(
                "set_yt_dlp_fallback",
                "set_yt_dlp_fallback_tog",
                "Резервный yt-dlp",
                "Использовать установленный в системе yt-dlp, если встроенный InnerTube не смог извлечь поток",
                yt.effective_yt_dlp_fallback(),
                Box::new(cx.listener(|this, _, _, cx| {
                    let next = !this.ui.settings.yt_music.effective_yt_dlp_fallback();
                    this.ui.settings.yt_music.yt_dlp_fallback = next;
                    this.ui.settings.yt_music.yt_dlp_fallback_explicit = true;
                    this.core.set_yt_dlp_fallback(next);
                    cx.notify();
                })),
            ));
        }

        card.child(
            div()
                .pt_2()
                .border_t_1()
                .border_color(theme::hairline())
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
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .child("Аккаунт YouTube Music"),
                        )
                        .child(
                            div()
                                .px_2p5()
                                .py_0p5()
                                .rounded_full()
                                .bg(theme::with_alpha(
                                    if auth_configured {
                                        if yt_is_premium {
                                            theme::accent_gold()
                                        } else {
                                            theme::badge_green()
                                        }
                                    } else {
                                        theme::text_muted()
                                    },
                                    0.14,
                                ))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if auth_configured {
                                    if yt_is_premium {
                                        theme::accent_gold()
                                    } else {
                                        theme::badge_green()
                                    }
                                } else {
                                    theme::text_secondary()
                                })
                                .child(auth_status_label),
                        ),
                )
                .when(auth_configured, |section| {
                    let initial = yt_display_name
                        .chars()
                        .next()
                        .unwrap_or('Y')
                        .to_uppercase()
                        .to_string();
                    let qr_uri_copy = yt_qr_uri.clone();
                    section
                        .child(
                            div()
                                .p_3()
                                .rounded(px(10.))
                                .bg(theme::bg_recessed())
                                .border_1()
                                .border_color(theme::hairline())
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_3()
                                        .min_w_0()
                                        .child(if let Some(ref url) = yt_avatar_url {
                                            self.cover_img(Some(url.clone()), 38.0, 19.0)
                                                .into_any_element()
                                        } else {
                                            div()
                                                .size(px(38.))
                                                .rounded_full()
                                                .bg(theme::with_alpha(theme::badge_green(), 0.22))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_sm()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(theme::badge_green())
                                                .child(initial)
                                                .into_any_element()
                                        })
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .text_sm()
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(theme::white())
                                                        .truncate()
                                                        .child(yt_display_name.clone()),
                                                )
                                                .when(!yt_handle.is_empty(), |col| {
                                                    col.child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(theme::text_secondary())
                                                            .truncate()
                                                            .child(yt_handle.clone()),
                                                    )
                                                }),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .id("set_yt_import_lib")
                                                .px_3()
                                                .py_1p5()
                                                .rounded_full()
                                                .bg(theme::accent_gold())
                                                .hover(|s| s.bg(theme::accent_gold_hover()))
                                                .cursor_pointer()
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(theme::text_on_accent())
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.yt_import_personal_library(cx);
                                                }))
                                                .child(if self.yt_library_sync_busy {
                                                    "Загружаю…"
                                                } else {
                                                    "Загрузить медиатеку YT"
                                                }),
                                        )
                                        .when(yt_qr_uri.is_some(), |row| {
                                            row.child(self.action_chip(
                                                "set_yt_auth_qr_btn",
                                                if self.yt_auth_show_qr {
                                                    "Скрыть QR"
                                                } else {
                                                    "QR для телефона"
                                                },
                                                cx.listener(|this, _, _, cx| {
                                                    this.yt_auth_show_qr = !this.yt_auth_show_qr;
                                                    cx.notify();
                                                }),
                                            ))
                                        })
                                        .child(self.action_chip(
                                            "set_yt_auth_verify",
                                            if self.yt_auth_busy {
                                                "Проверяю…"
                                            } else {
                                                "Проверить"
                                            },
                                            cx.listener(|this, _, _, cx| {
                                                this.yt_verify_account(cx);
                                            }),
                                        ))
                                        .child(
                                            div()
                                                .id("set_yt_cookie_clear")
                                                .px_3()
                                                .py_1()
                                                .rounded_full()
                                                .bg(if self.confirm_yt_logout {
                                                    theme::danger_red()
                                                } else {
                                                    rgba(0xff4d4f18).into()
                                                })
                                                .hover(|s| {
                                                    s.bg(if self.confirm_yt_logout {
                                                        theme::danger_red()
                                                    } else {
                                                        rgba(0xff4d4f2c).into()
                                                    })
                                                })
                                                .active(|s| s.opacity(0.72))
                                                .cursor_pointer()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(if self.confirm_yt_logout {
                                                    theme::white()
                                                } else {
                                                    theme::danger_red()
                                                })
                                                .whitespace_nowrap()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if this.confirm_yt_logout {
                                                        this.clear_yt_cookies(cx);
                                                    } else {
                                                        this.confirm_yt_logout = true;
                                                        this.show_toast(
                                                            "Нажми «Точно выйти?» ещё раз для выхода из YouTube Music",
                                                        );
                                                        cx.notify();
                                                    }
                                                }))
                                                .child(if self.confirm_yt_logout {
                                                    "Точно выйти?"
                                                } else {
                                                    "Выйти"
                                                }),
                                        ),
                                ),
                        )
                        .when_some(yt_qr_matrix, |panel, (side, modules)| {
                            let uri_for_copy = qr_uri_copy.unwrap_or_default();
                            panel.child(
                                div()
                                    .p_3()
                                    .rounded(px(10.))
                                    .bg(theme::bg_recessed())
                                    .border_1()
                                    .border_color(theme::hairline())
                                    .flex()
                                    .items_center()
                                    .gap_4()
                                    .child(
                                        div()
                                            .w(px(184.))
                                            .h(px(184.))
                                            .p(px(10.))
                                            .rounded(px(10.))
                                            .bg(gpui::rgb(0xffffff))
                                            .flex_shrink_0()
                                            .child(super::auth::render_qr_canvas(
                                                side,
                                                std::sync::Arc::new(modules),
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .flex()
                                            .flex_col()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(theme::white())
                                                    .child("Вход в YouTube Music на телефоне"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme::text_secondary())
                                                    .child("Открой на iPhone / Android: Настройки → YouTube Music → Аккаунт → «Войти по QR с ПК» и наведи камеру. Сессия передаётся напрямую по QR и не уходит в облако."),
                                            )
                                            .child(
                                                div().mt_1().flex().child(self.action_chip(
                                                    "set_yt_copy_qr_uri",
                                                    "Копировать код переноса",
                                                    cx.listener(move |this, _, _, cx| {
                                                        cx.write_to_clipboard(
                                                            gpui::ClipboardItem::new_string(
                                                                uri_for_copy.clone(),
                                                            ),
                                                        );
                                                        this.show_toast(
                                                            "Код переноса YouTube скопирован",
                                                        );
                                                        cx.notify();
                                                    }),
                                                )),
                                            ),
                                    ),
                            )
                        })
                })
                .when(!auth_configured, |section| {
                    let browsers = self.yt_detected_browsers.clone();
                    let mut browser_row = div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .id("set_yt_login_auto_browser")
                                .px_4()
                                .py_2()
                                .rounded_full()
                                .bg(theme::accent_gold())
                                .hover(|s| s.bg(theme::accent_gold_hover()))
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::text_on_accent())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.yt_login_from_browser(None, cx);
                                }))
                                .child(if self.yt_auth_busy {
                                    "Подключаю браузер…"
                                } else {
                                    "Войти из браузера (1 клик)"
                                }),
                        );

                    for b in browsers {
                        let kind = b.kind;
                        let chip_id =
                            SharedString::from(format!("set_yt_login_browser_{kind:?}"));
                        let chip_lbl = if b.profile_count > 1 {
                            format!("{} ({})", b.label, b.profile_count)
                        } else {
                            b.label
                        };
                        browser_row = browser_row.child(
                            div()
                                .id(chip_id)
                                .px_3()
                                .py_1()
                                .rounded_full()
                                .bg(theme::bg_chip())
                                .hover(|s| s.bg(theme::bg_chip_hover()))
                                .active(|s| s.opacity(0.72))
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::white())
                                .whitespace_nowrap()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.yt_login_from_browser(Some(kind), cx);
                                }))
                                .child(chip_lbl),
                        );
                    }

                    browser_row = browser_row
                        .child(self.action_chip(
                            "set_yt_open_web",
                            "Открыть music.youtube.com",
                            cx.listener(|this, _, _, cx| {
                                let _ = open::that("https://music.youtube.com");
                                this.show_toast(
                                    "Войди в Google на music.youtube.com, затем нажми «Войти из браузера»",
                                );
                                cx.notify();
                            }),
                        ))
                        .child(self.action_chip(
                            "set_yt_toggle_manual_auth",
                            if self.yt_auth_show_manual {
                                "Скрыть ручной ввод"
                            } else {
                                "Вручную (cURL / Код)"
                            },
                            cx.listener(|this, _, _, cx| {
                                this.yt_auth_show_manual = !this.yt_auth_show_manual;
                                cx.notify();
                            }),
                        ));

                    section
                        .child(browser_row)
                        .when(self.yt_auth_show_manual, |col| {
                            col.child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .child(div().flex_1().min_w(self.spx(240.)).child(
                                        self.render_input_box(
                                            "set_yt_cookie_in",
                                            ActiveField::YtCookieImport,
                                            &cookie_masked,
                                            cookie_placeholder,
                                            cx,
                                        ),
                                    ))
                                    .child(self.action_chip(
                                        "set_yt_cookie_import",
                                        if self.yt_auth_busy {
                                            "Проверяю…"
                                        } else {
                                            "Войти"
                                        },
                                        cx.listener(|this, _, _, cx| {
                                            let val = this.yt_cookie_buf.clone();
                                            this.save_yt_cookies(val, cx);
                                        }),
                                    )),
                            )
                        })
                })
                .when_some(self.yt_auth_status_msg.clone(), |col, msg| {
                    col.child(
                        div()
                            .text_xs()
                            .text_color(theme::badge_green())
                            .child(msg),
                    )
                })
                .when_some(self.yt_auth_error.clone(), |col, err| {
                    col.child(
                        div()
                            .text_xs()
                            .text_color(theme::danger_red())
                            .child(err),
                    )
                })
                .child(
                    div()
                        .id("set_yt_sync_auth_row")
                        .mt_1()
                        .pt_2()
                        .border_t_1()
                        .border_color(theme::hairline())
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle_sync_yt_auth(cx);
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text_primary())
                                        .child("Синхронизировать вход YouTube Music (E2E)"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::text_muted())
                                        .child(
                                            if self.core.cloud_sync_config().is_configured() {
                                                "Шифруется на устройстве (HKDF-SHA256 + ChaCha20-Poly1305) и синхронизируется асинхронно — серверы Noctune и релеи не имеют ключа"
                                            } else {
                                                "По желанию: включи облачную синхронизацию ниже, чтобы Mac и телефон подхватывали вход без QR"
                                            },
                                        ),
                                ),
                        )
                        .child(macos_toggle("set_yt_sync_auth_tog", self.sync_yt_auth)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child("Вход подхватывает активную сессию music.youtube.com из твоего браузера (Zen, Firefox, Brave, Chrome и др.) и проверяет профиль напрямую. Нужен для личных плейлистов, лайков и 256 кбит/с Premium; без входа поиск и стриминг работают в гостевом режиме."),
                ),
        )
    }

    fn render_diagnostics_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .p_5()
            .rounded(px(10.))
            .bg(theme::bg_card())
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
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .child("Диагностика и отладка"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child(format!(
                                "Собирает состояние плеера, {}, аудио и последние логи. Токены, пароли и ключи автоматически вырезаются.",
                                self.wave_label_gen()
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .when(self.ui.settings.modules.debug_hud, |d| {
                        d.child(self.action_chip(
                            "debug_hud",
                            if self.debug_hud.is_some() { "Скрыть показатели · F8" } else { "Показать FPS и нагрузку · F8" },
                            cx.listener(|this, _, window, cx| this.toggle_debug_hud(window, cx)),
                        ))
                    })
                    .child(self.action_chip(
                        "diag_github",
                        "Сообщить об ошибке на GitHub",
                        cx.listener(|this, _, _, cx| {
                            let url = format!(
                                "https://github.com/{}/issues/new?title=%5BBug%5D%20&body=Noctune%20v{}%20%28{}%29%0A%0A%D0%A7%D1%82%D0%BE%20%D0%BF%D1%80%D0%BE%D0%B8%D0%B7%D0%BE%D1%88%D0%BB%D0%BE%0A%0A%0A%D0%9A%D0%B0%D0%BA%20%D0%BF%D0%BE%D0%B2%D1%82%D0%BE%D1%80%D0%B8%D1%82%D1%8C%0A1.%20%0A%0A%D0%9E%D0%B6%D0%B8%D0%B4%D0%B0%D0%B5%D0%BC%D1%8B%D0%B9%20%D1%80%D0%B5%D0%B7%D1%83%D0%BB%D1%8C%D1%82%D0%B0%D1%82%0A%0A%0A%D0%9E%D1%82%D1%87%D1%91%D1%82%0A%D0%9F%D0%B5%D1%80%D0%B5%D1%82%D0%B0%D1%89%D0%B8%D1%82%D0%B5%20%D0%BF%D1%80%D0%BE%D0%B2%D0%B5%D1%80%D0%B5%D0%BD%D0%BD%D1%8B%D0%B9%20%D1%84%D0%B0%D0%B9%D0%BB%20.txt%20%D1%81%D1%8E%D0%B4%D0%B0.",
                                updater::GITHUB_REPO, updater::CURRENT_VERSION, std::env::consts::OS
                            );
                            cx.open_url(&url);
                            match this.core.save_debug_report() {
                                Ok(report) => {
                                    #[cfg(windows)]
                                    let _ = std::process::Command::new("explorer.exe")
                                        .arg("/select,").arg(&report.path).spawn();
                                    #[cfg(not(windows))]
                                    if let Some(dir) = report.path.parent() {
                                        let _ = open::that_detached(dir);
                                    }
                                    this.show_toast("Проверь отчёт и перетащи его из папки в описание ошибки");
                                }
                                Err(e) => this.show_toast(format!("Не удалось сохранить отчёт: {e}")),
                            }
                            cx.notify();
                        }),
                    ))
                    .child(self.action_chip(
                        "diag_copy_report",
                        "Скопировать дебаг-отчёт",
                        cx.listener(|this, _, _, cx| {
                            match this.core.save_debug_report() {
                                Ok(report) => {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        report.text,
                                    ));
                                    let fname = report
                                        .path
                                        .file_name()
                                        .and_then(|n| n.to_str())
                                        .unwrap_or("report.txt");
                                    this.show_toast(format!(
                                        "Дебаг-отчёт скопирован ({} строк) · {fname}",
                                        report.line_count
                                    ));
                                }
                                Err(e) => {
                                    let text = this.core.collect_debug_report();
                                    let lines = text.lines().count();
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                                    this.show_toast(format!(
                                        "Отчёт скопирован ({lines} строк), но файл не сохранился: {e}"
                                    ));
                                }
                            }
                            cx.notify();
                        }),
                    ))
                    .child(self.action_chip(
                        "diag_open_folder",
                        "Сохранить и открыть папку",
                        cx.listener(|this, _, _, cx| {
                            match this.core.save_debug_report() {
                                Ok(report) => {
                                    if let Some(dir) = report.path.parent() {
                                        #[cfg(target_os = "macos")]
                                        let _ = std::process::Command::new("open").arg(dir).spawn();
                                        #[cfg(target_os = "windows")]
                                        let _ = std::process::Command::new("explorer").arg(dir).spawn();
                                        #[cfg(target_os = "linux")]
                                        let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
                                    }
                                    let fname = report
                                        .path
                                        .file_name()
                                        .and_then(|n| n.to_str())
                                        .unwrap_or("report.txt");
                                    this.show_toast(format!("Дебаг-отчёт сохранён: {fname}"));
                                }
                                Err(e) => {
                                    this.show_toast(format!(
                                        "Не удалось сохранить дебаг-отчёт: {e}"
                                    ));
                                }
                            }
                            cx.notify();
                        }),
                    )),
            )
    }

    fn render_cloud_sync_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let st = &self.ui.cloud_sync;
        let is_webdav = self.sync_backend == CloudSyncBackend::WebDav;
        let is_nostr = self.sync_backend == CloudSyncBackend::Nostr;
        let active_backend = self.sync_backend != CloudSyncBackend::Disabled;
        let busy = st.syncing;

        let status_line = if busy {
            "Идёт синхронизация…".to_string()
        } else if let Some(ref err) = st.last_error {
            format!("Ошибка: {err}")
        } else if !st.last_summary.is_empty() {
            let when = st
                .last_sync_ts
                .and_then(|ts| chrono::DateTime::from_timestamp(ts, 0))
                .map(|dt| dt.with_timezone(&chrono::Local).format("%d.%m %H:%M").to_string())
                .unwrap_or_default();
            if when.is_empty() {
                st.last_summary.clone()
            } else {
                format!("Последний синк ({when}): {}", st.last_summary)
            }
        } else {
            "Объединяет статистику прослушиваний, теги, оценки, пресеты Волны и настройки между устройствами".to_string()
        };

        let backend_btn = |id: &'static str, mode: CloudSyncBackend, cx: &mut Context<Self>| {
            let active = self.sync_backend == mode;
            div()
                .id(id)
                .px_3p5()
                .py_1p5()
                .rounded_full()
                .cursor_pointer()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .whitespace_nowrap()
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
                .hover(move |s| {
                    if active {
                        s.bg(theme::white())
                    } else {
                        s.bg(theme::bg_chip_hover())
                    }
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.sync_backend = mode;
                    if mode == CloudSyncBackend::WebDav {
                        if this.sync_webdav_url.trim().is_empty() {
                            this.sync_webdav_url = "https://app.koofr.net/dav/Koofr".to_string();
                        }
                        if this.sync_webdav_dir.trim().is_empty() {
                            this.sync_webdav_dir = "NoctuneSync".to_string();
                        }
                    } else if mode == CloudSyncBackend::Nostr
                        && this.sync_nostr_key.trim().is_empty()
                    {
                        this.sync_nostr_key = noctune_core::generate_nostr_sync_key();
                    }
                    if mode == CloudSyncBackend::Disabled {
                        let cfg = this.build_cloud_sync_config();
                        let _ = this.core.save_cloud_sync_config(cfg);
                        this.show_toast("Синхронизация выключена");
                    }
                    cx.notify();
                }))
                .child(mode.label())
        };

        let sync_pairing_uri = if active_backend {
            self.build_cloud_sync_config().to_pairing_uri()
        } else {
            None
        };
        let sync_qr = if self.sync_show_qr {
            sync_pairing_uri
                .as_deref()
                .and_then(noctune_api::auth::encode_qr_matrix)
        } else {
            None
        };

        div()
            .p_5()
            .rounded(px(10.))
            .bg(theme::bg_card())
            .flex()
            .flex_col()
            .gap_3p5()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .child("Синхронизация"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(if st.last_error.is_some() {
                                        theme::danger_red()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .child(status_line),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(backend_btn("sync_mode_off", CloudSyncBackend::Disabled, cx))
                    .child(backend_btn("sync_mode_nostr", CloudSyncBackend::Nostr, cx))
                    .child(backend_btn("sync_mode_dav", CloudSyncBackend::WebDav, cx))
                    .child(self.action_chip(
                        "sync_paste_uri_btn",
                        "Вставить код",
                        cx.listener(|this, _, _, cx| {
                            let raw = cx
                                .read_from_clipboard()
                                .and_then(|c| c.text())
                                .unwrap_or_default();
                            this.apply_pasted_sync_pairing(&raw, cx);
                        }),
                    )),
            )
            .when(is_webdav, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(self.action_chip(
                            "sync_dav_preset_koofr",
                            "Koofr",
                            cx.listener(|this, _, _, cx| {
                                this.sync_webdav_url =
                                    "https://app.koofr.net/dav/Koofr".to_string();
                                if this.sync_webdav_dir.trim().is_empty() {
                                    this.sync_webdav_dir = "NoctuneSync".to_string();
                                }
                                this.show_toast("Подставлен сервер Koofr");
                                cx.notify();
                            }),
                        ))
                        .child(self.action_chip(
                            "sync_dav_preset_custom",
                            "Свой WebDAV / Nextcloud",
                            cx.listener(|this, _, _, cx| {
                                if this.sync_webdav_url.contains("yandex.ru")
                                    || this.sync_webdav_url.contains("koofr.net")
                                {
                                    this.sync_webdav_url.clear();
                                }
                                this.active_field = ActiveField::SyncWebDavUrl;
                                cx.notify();
                            }),
                        ))
                        .child(self.action_chip(
                            "sync_dav_preset_ya",
                            "Яндекс.Диск (нужен Яндекс 360)",
                            cx.listener(|this, _, _, cx| {
                                this.sync_webdav_url = "https://webdav.yandex.ru".to_string();
                                if this.sync_webdav_dir.trim().is_empty() {
                                    this.sync_webdav_dir = "NoctuneSync".to_string();
                                }
                                if !this.is_youtube_only()
                                    && this.sync_webdav_user.trim().is_empty()
                                    && let Some(ref acc) = this.ui.account
                                {
                                    this.sync_webdav_user = acc.account.login.clone();
                                }
                                this.show_toast(
                                    "Яндекс.Диск WebDAV работает только с подпиской Яндекс 360",
                                );
                                cx.notify();
                            }),
                        )),
                )
                .child(
                    div()
                        .grid()
                        .grid_cols(2)
                        .gap_2p5()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .child("Адрес сервера"),
                                )
                                .child(self.render_input_box(
                                    "sync_dav_url_in",
                                    ActiveField::SyncWebDavUrl,
                                    &self.sync_webdav_url,
                                    "https://app.koofr.net/dav/Koofr",
                                    cx,
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .child("Папка на диске"),
                                )
                                .child(self.render_input_box(
                                    "sync_dav_dir_in",
                                    ActiveField::SyncWebDavDir,
                                    &self.sync_webdav_dir,
                                    "NoctuneSync",
                                    cx,
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .child("Логин"),
                                )
                                .child(self.render_input_box(
                                    "sync_dav_user_in",
                                    ActiveField::SyncWebDavUser,
                                    &self.sync_webdav_user,
                                    "Логин или email",
                                    cx,
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::text_secondary())
                                                .child("Пароль приложения"),
                                        )
                                        .child(
                                            div()
                                                .id("sync_dav_toggle_eye")
                                                .text_xs()
                                                .text_color(theme::accent_gold())
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.sync_show_secret = !this.sync_show_secret;
                                                    cx.notify();
                                                }))
                                                .child(if self.sync_show_secret {
                                                    "Скрыть"
                                                } else {
                                                    "Показать"
                                                }),
                                        ),
                                )
                                .child(self.render_input_box(
                                    "sync_dav_pass_in",
                                    ActiveField::SyncWebDavPass,
                                    &self.sync_webdav_pass,
                                    "Пароль приложения...",
                                    cx,
                                )),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child("Поддерживаются Koofr, Nextcloud и любой свой WebDAV-сервер (Яндекс.Диск требует подписку Яндекс 360). Если не хочется заводить облако — выбери «По ключу». Пароль хранится только на этом устройстве."),
                )
            })
            .when(is_nostr, |d| {
                d.child(
                    div()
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
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .child("Ключ синхронизации"),
                                )
                                .child(
                                    div()
                                        .id("sync_nostr_toggle_eye")
                                        .text_xs()
                                        .text_color(theme::accent_gold())
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.sync_show_secret = !this.sync_show_secret;
                                            cx.notify();
                                        }))
                                        .child(if self.sync_show_secret {
                                            "Скрыть"
                                        } else {
                                            "Показать"
                                        }),
                                ),
                        )
                        .child(self.render_input_box(
                            "sync_nostr_key_in",
                            ActiveField::SyncNostrKey,
                            &self.sync_nostr_key,
                            "Вставь ключ с другого устройства",
                            cx,
                        ))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(self.action_chip(
                                    "sync_nostr_gen",
                                    "Сгенерировать ключ",
                                    cx.listener(|this, _, _, cx| {
                                        this.sync_nostr_key = noctune_core::generate_nostr_sync_key();
                                        this.show_toast(
                                            "Ключ синхронизации создан — скопируй его на другое устройство",
                                        );
                                        cx.notify();
                                    }),
                                ))
                                .child(self.action_chip(
                                    "sync_nostr_copy",
                                    "Копировать ключ",
                                    cx.listener(|this, _, _, cx| {
                                        let key = this.sync_nostr_key.trim().to_string();
                                        if key.is_empty() {
                                            this.show_toast("Сначала создай или введи ключ");
                                        } else {
                                            cx.write_to_clipboard(
                                                gpui::ClipboardItem::new_string(key),
                                            );
                                            this.show_toast("Ключ скопирован");
                                        }
                                        cx.notify();
                                    }),
                                )),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::text_muted())
                                .child("Данные шифруются прямо на устройстве — без ключа их никто не прочитает. Отсканируй QR с телефона или введи этот же ключ на другом устройстве."),
                        ),
                )
            })
            .when(active_backend, |d| {
                d.child(
                    div()
                        .id("sync_toggle_auto")
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.sync_auto = !this.sync_auto;
                            let cfg = this.build_cloud_sync_config();
                            let _ = this.core.save_cloud_sync_config(cfg);
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme::text_secondary())
                                .child("Автосинхронизация (при запуске и после прослушиваний)"),
                        )
                        .child(macos_toggle("sync_auto_tog", self.sync_auto)),
                )
                .child(
                    div()
                        .id("sync_toggle_profile")
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.sync_profile = !this.sync_profile;
                            let cfg = this.build_cloud_sync_config();
                            let _ = this.core.save_cloud_sync_config(cfg);
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme::text_secondary())
                                .child("Синхронизировать настройки, теги, оценки, папки и пресеты Волны"),
                        )
                        .child(macos_toggle("sync_profile_tog", self.sync_profile)),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .id("sync_save_and_run")
                                .px_4()
                                .py_2()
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
                                    let cfg = this.build_cloud_sync_config();
                                    match this.core.save_cloud_sync_config(cfg) {
                                        Ok(()) => {
                                            let c = this.core.clone();
                                            this.rt.spawn(async move {
                                                c.run_cloud_sync(false).await;
                                            });
                                        }
                                        Err(e) => {
                                            this.show_toast(format!(
                                                "Не удалось сохранить настройки синка: {e}"
                                            ));
                                        }
                                    }
                                    cx.notify();
                                }))
                                .child(if busy {
                                    "Синхронизация…"
                                } else {
                                    "Сохранить и синхронизировать"
                                }),
                        )
                        .child(self.action_chip(
                            "sync_test_conn",
                            "Проверить подключение",
                            cx.listener(|this, _, _, cx| {
                                let cfg = this.build_cloud_sync_config();
                                this.show_toast("Проверяю подключение…");
                                let c = this.core.clone();
                                this.rt.spawn(async move {
                                    c.test_cloud_sync(cfg).await;
                                });
                                cx.notify();
                            }),
                        ))
                        .when(sync_pairing_uri.is_some(), |row| {
                            let uri_copy = sync_pairing_uri.clone().unwrap_or_default();
                            row.child(self.action_chip(
                                "sync_phone_qr_btn",
                                if self.sync_show_qr {
                                    "Скрыть QR"
                                } else {
                                    "QR для телефона"
                                },
                                cx.listener(|this, _, _, cx| {
                                    this.sync_show_qr = !this.sync_show_qr;
                                    cx.notify();
                                }),
                            ))
                            .child(self.action_chip(
                                "sync_copy_uri_btn",
                                "Код переноса",
                                cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        uri_copy.clone(),
                                    ));
                                    this.show_toast("Код переноса синхронизации скопирован");
                                    cx.notify();
                                }),
                            ))
                        }),
                )
                .when_some(sync_qr, |panel, (side, modules)| {
                    panel.child(
                        div()
                            .mt_2()
                            .p_3()
                            .rounded(px(10.))
                            .bg(theme::bg_recessed())
                            .border_1()
                            .border_color(theme::hairline())
                            .flex()
                            .items_center()
                            .gap_4()
                            .child(
                                div()
                                    .w(px(184.))
                                    .h(px(184.))
                                    .p(px(10.))
                                    .rounded(px(10.))
                                    .bg(gpui::rgb(0xffffff))
                                    .flex_shrink_0()
                                    .child(super::auth::render_qr_canvas(
                                        side,
                                        std::sync::Arc::new(modules),
                                    )),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::white())
                                            .child("Подключение телефона по QR"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_secondary())
                                            .child("Открой на телефоне Noctune → Настройки → Синхронизация → «Сканировать QR»."),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_muted())
                                            .child("QR содержит секретный ключ/пароль синхронизации — не показывай его посторонним."),
                                    ),
                            ),
                    )
                })
            })
    }
}
