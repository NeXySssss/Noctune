use super::NoctuneApp;
use super::connect_ui::{
    format_spake2_code_pretty, format_spake2_countdown, is_cloud_sync_available,
};
use super::types::*;
use crate::icons::{Icon, icon};
use crate::theme::{self};
use crate::widgets::{bar_slider, compact_toggle, macos_toggle, soft_card_shadow};
use gpui::{
    Context, FontWeight, Hsla, MouseButton, SharedString, canvas, div, linear_color_stop,
    linear_gradient, prelude::*, px, relative, rgb, rgba,
};
use noctune_api::AudioQuality;
use noctune_cache::CloudSyncBackend;
use noctune_core::{MusicProviderMode, YtTransportStatus, updater};
use std::sync::Arc;
use std::sync::atomic::Ordering;

#[derive(Clone, Copy)]
struct SettingsSurface {
    is_lg: bool,
    card_bg: Hsla,
    card_border: Hsla,
    track_bg: Hsla,
    track_border: Hsla,
    sheet_bg: Hsla,
    sheet_border: Hsla,
    accent: Hsla,
}

impl SettingsSurface {
    fn from_app(is_lg: bool) -> Self {
        Self {
            is_lg,
            card_bg: if is_lg {
                theme::with_alpha(theme::bg_card(), 0.72)
            } else {
                theme::bg_card()
            },
            card_border: if is_lg {
                rgba(0xffffff1a).into()
            } else {
                theme::hairline()
            },
            track_bg: if is_lg {
                theme::with_alpha(theme::bg_recessed(), 0.78)
            } else {
                theme::bg_recessed()
            },
            track_border: if is_lg {
                rgba(0xffffff16).into()
            } else {
                theme::hairline()
            },
            sheet_bg: if is_lg {
                theme::with_alpha(theme::bg_popover(), 0.92)
            } else {
                theme::bg_popover()
            },
            sheet_border: if is_lg {
                rgba(0xffffff26).into()
            } else {
                rgba(0xffffff1c).into()
            },
            accent: theme::accent_gold(),
        }
    }

    fn card(&self) -> gpui::Div {
        div()
            .p_5()
            .rounded(px(14.))
            .bg(self.card_bg)
            .border_1()
            .border_color(self.card_border)
            .flex()
            .flex_col()
            .gap_3p5()
    }

    fn seg_track(&self) -> gpui::Div {
        div()
            .p(px(3.))
            .rounded(px(10.))
            .bg(self.track_bg)
            .border_1()
            .border_color(self.track_border)
            .flex()
            .items_center()
            .gap_1()
    }

    fn overlay_tile(
        &self,
        id: &'static str,
        ic: Icon,
        tint: Hsla,
        title: &'static str,
        meta: String,
        on_click: SettingsClickFn,
    ) -> gpui::Stateful<gpui::Div> {
        let glow = theme::with_alpha(tint, if self.is_lg { 0.16 } else { 0.13 });
        div()
            .id(id)
            .relative()
            .overflow_hidden()
            .p_4()
            .rounded(px(14.))
            .bg(linear_gradient(
                135.0,
                linear_color_stop(self.card_bg, 0.28),
                linear_color_stop(glow, 1.0),
            ))
            .border_1()
            .border_color(self.card_border)
            .hover(move |st| st.border_color(theme::with_alpha(tint, 0.55)))
            .active(|st| st.opacity(0.84))
            .cursor_pointer()
            .flex()
            .flex_col()
            .justify_between()
            .gap_3()
            .on_click(move |ev, win, app| on_click(ev, win, app))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .size(px(30.))
                            .rounded(px(9.))
                            .bg(theme::with_alpha(tint, 0.16))
                            .border_1()
                            .border_color(theme::with_alpha(tint, 0.30))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(ic, 15.0, tint)),
                    )
                    .child(icon(Icon::Forward, 13.0, theme::text_muted())),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text_primary())
                            .child(title),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child(meta),
                    ),
            )
    }
}

fn bg_preset_short_label(id: &str, fallback: &'static str) -> &'static str {
    match id {
        "monolith" => "Monolith",
        "obsidian" => "OLED",
        "graphite" => "Графит",
        "midnight" => "Полночь",
        "plum" => "Слива",
        "forest" => "Лес",
        _ => fallback,
    }
}

fn settings_search_matches(query: &str, title: &str, subtitle: &str, keywords: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    let hay = format!(
        "{} {} {}",
        title.to_lowercase(),
        subtitle.to_lowercase(),
        keywords.to_lowercase()
    );
    q.split_whitespace().all(|tok| hay.contains(tok))
}

fn count_active_seasonal_effects(lights: bool, snow: bool, tree: bool, cat: bool) -> usize {
    usize::from(lights) + usize::from(snow) + usize::from(tree) + usize::from(lights && cat)
}

fn cache_fill_ratio(total_bytes: u64, max_cache_mb: u64) -> f32 {
    if max_cache_mb == 0 {
        return 0.0;
    }
    let max_bytes = max_cache_mb.saturating_mul(1_048_576);
    if max_bytes == 0 {
        return 0.0;
    }
    (total_bytes as f64 / max_bytes as f64).clamp(0.0, 1.0) as f32
}

type SettingsClickFn =
    Box<dyn Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static>;

#[derive(Clone, Copy)]
enum SearchJump {
    Tab(SettingsTab),
    Overlay(SettingsOverlay),
    EqPage,
}

#[derive(Clone, Copy)]
enum SearchQuickToggle {
    Normalization,
    Scrollbar,
    Vsync,
    DiscordRpc,
    ObsWidget,
}

struct SearchCatalogItem {
    id: &'static str,
    icon: Icon,
    title: &'static str,
    subtitle: &'static str,
    section: &'static str,
    keywords: &'static str,
    jump: SearchJump,
    quick_toggle: Option<SearchQuickToggle>,
}

const SEARCH_CATALOG: &[SearchCatalogItem] = &[
    SearchCatalogItem {
        id: "srch_provider",
        icon: Icon::Sparkles,
        title: "Источники музыки (ЯМ / YouTube Music)",
        subtitle: "Гибридный каталог, только Яндекс или только YouTube Music",
        section: "Основное",
        keywords: "источники режим яндекс youtube hybrid yandex yt provider mode",
        jump: SearchJump::Tab(SettingsTab::General),
        quick_toggle: None,
    },
    SearchCatalogItem {
        id: "srch_quality",
        icon: Icon::Note,
        title: "Качество звука (FLAC Lossless / AAC 320 / Эконом)",
        subtitle: "Битрейт и формат стриминга аудио",
        section: "Основное",
        keywords: "качество звук flac lossless aac 320 эконом audio quality bitrate",
        jump: SearchJump::Tab(SettingsTab::General),
        quick_toggle: None,
    },
    SearchCatalogItem {
        id: "srch_eq",
        icon: Icon::Eq,
        title: "Эквалайзер 32-полосный",
        subtitle: "Тонкая студийная настройка АЧХ и пресеты",
        section: "Студия EQ",
        keywords: "эквалайзер eq 32 бас частоты звук студия equalizer",
        jump: SearchJump::EqPage,
        quick_toggle: None,
    },
    SearchCatalogItem {
        id: "srch_norm",
        icon: Icon::Sliders,
        title: "Нормализация громкости R128",
        subtitle: "Выравнивает громкость тихих и громких треков",
        section: "Основное",
        keywords: "нормализация громкость r128 lufs normalization volume",
        jump: SearchJump::Tab(SettingsTab::General),
        quick_toggle: Some(SearchQuickToggle::Normalization),
    },
    SearchCatalogItem {
        id: "srch_crossfade",
        icon: Icon::Wave,
        title: "Кроссфейд и плавные переходы",
        subtitle: "Длительность сведения между треками (0–10 с) и Club AI DJ",
        section: "Основное",
        keywords: "кроссфейд переход crossfade dj ai плавный",
        jump: SearchJump::Tab(SettingsTab::General),
        quick_toggle: None,
    },
    SearchCatalogItem {
        id: "srch_layout",
        icon: Icon::PanelRight,
        title: "Оформление, компоновка и масштаб интерфейса",
        subtitle: "Классика, Правый плеер, Мобильный хаб, Жидкое стекло, цвета и масштаб",
        section: "Основное",
        keywords: "оформление компоновка классика правый хаб стекло liquid glass масштаб scale тема цвет палитра oled графит полночь слива акцент theme color layout",
        jump: SearchJump::Tab(SettingsTab::General),
        quick_toggle: None,
    },
    SearchCatalogItem {
        id: "srch_scrollbar",
        icon: Icon::Sliders,
        title: "Боковая полоса прокрутки (Скроллбар)",
        subtitle: "Отображение вертикального скроллбара в центральной области",
        section: "Основное",
        keywords: "скроллбар полоса прокрутка scrollbar",
        jump: SearchJump::Tab(SettingsTab::General),
        quick_toggle: Some(SearchQuickToggle::Scrollbar),
    },
    SearchCatalogItem {
        id: "srch_vsync",
        icon: Icon::Visualizer,
        title: "VSync и лимит частоты кадров (FPS)",
        subtitle: "Приоритетная синхронизация с монитором (60/120/144/240 Гц) и лимит FPS",
        section: "Основное",
        keywords: "vsync fps кадры герцовка монитор гц hz частота лимит sync",
        jump: SearchJump::Tab(SettingsTab::General),
        quick_toggle: Some(SearchQuickToggle::Vsync),
    },
    SearchCatalogItem {
        id: "srch_yt_transport",
        icon: Icon::Link,
        title: "Транспорт и прокси YouTube Music",
        subtitle: "SOCKS5h / HTTP прокси, LAN-шлюз комнаты, порт и yt-dlp",
        section: "Оверлей YT",
        keywords: "прокси proxy socks5 socks5h http шлюз gateway lan порт yt-dlp транспорт маршрут youtube",
        jump: SearchJump::Overlay(SettingsOverlay::YouTubeTransport),
        quick_toggle: None,
    },
    SearchCatalogItem {
        id: "srch_yt_account",
        icon: Icon::Play,
        title: "YouTube Music: аккаунт, медиатека, Super-Wave и E2E",
        subtitle: "Вход из браузера, импорт плейлистов, YT Uncut, Fallback и доля Супер-Волны",
        section: "YouTube Music",
        keywords: "youtube yt аккаунт браузер куки cookie медиатека импорт qr premium fallback анцензор uncut super-wave супер-волна e2e chacha20",
        jump: SearchJump::Tab(SettingsTab::YouTube),
        quick_toggle: None,
    },
    SearchCatalogItem {
        id: "srch_connect_pair",
        icon: Icon::Devices,
        title: "Подключить устройство (QR / 8-значный код / Ссылка)",
        subtitle: "Прямое SPAKE2-сопряжение Noctune Connect без хранения ключей",
        section: "Оверлей Connect",
        keywords: "connect коннект подключить устройство сопряжение qr код spake2 ссылка телефон pair",
        jump: SearchJump::Overlay(SettingsOverlay::ConnectPair),
        quick_toggle: None,
    },
    SearchCatalogItem {
        id: "srch_connect_sync",
        icon: Icon::Refresh,
        title: "Noctune Connect и Облачная синхронизация E2E",
        subtitle: "Комната, Relay-сервер, доверенные устройства, WebDAV и синхронизация по ключу",
        section: "Connect и Синк",
        keywords: "connect relay сервер доверенные устройства облако синк синхронизация cloud sync webdav nostr koofr nextcloud ключ пароль",
        jump: SearchJump::Tab(SettingsTab::ConnectSync),
        quick_toggle: None,
    },
    SearchCatalogItem {
        id: "srch_discord",
        icon: Icon::Speaker,
        title: "Discord Rich Presence",
        subtitle: "Статус текущего трека, обложка, время и отображение на паузе",
        section: "Интеграции",
        keywords: "discord rpc дискорд статус профиль обложка пауза",
        jump: SearchJump::Tab(SettingsTab::Integrations),
        quick_toggle: Some(SearchQuickToggle::DiscordRpc),
    },
    SearchCatalogItem {
        id: "srch_obs",
        icon: Icon::Visualizer,
        title: "Виджет «Сейчас играет» для OBS",
        subtitle: "Источник «Браузер» 360 × 120, локальный URL, обложка и прогресс",
        section: "Оверлей OBS",
        keywords: "obs обс виджет стрим stream браузер localhost 360",
        jump: SearchJump::Overlay(SettingsOverlay::ObsWidget),
        quick_toggle: Some(SearchQuickToggle::ObsWidget),
    },
    SearchCatalogItem {
        id: "srch_seasonal",
        icon: Icon::Sparkles,
        title: "Сезонное оформление (15 дек — 15 янв)",
        subtitle: "Гирлянда в бит, снегопад, праздничная ёлка и кот-помощник",
        section: "Оверлей Сезонка",
        keywords: "сезон сезонка снег снегопад гирлянда ёлка елка кот окрас праздник новый год seasonal holiday snow cat",
        jump: SearchJump::Overlay(SettingsOverlay::Seasonal),
        quick_toggle: None,
    },
    SearchCatalogItem {
        id: "srch_ynison",
        icon: Icon::Devices,
        title: "Система, Ynison, трей и строка меню",
        subtitle: "Проверка активных устройств Яндекса, сворачивание в трей и Menu Bar",
        section: "Интеграции",
        keywords: "ynison унисон трей tray menu bar строка меню система",
        jump: SearchJump::Tab(SettingsTab::Integrations),
        quick_toggle: None,
    },
    SearchCatalogItem {
        id: "srch_updates",
        icon: Icon::Refresh,
        title: "Обновления и история релизов",
        subtitle: "Проверка новых версий Noctune и список изменений",
        section: "Система",
        keywords: "обновление обновления версия релиз update release changelog",
        jump: SearchJump::Tab(SettingsTab::System),
        quick_toggle: None,
    },
    SearchCatalogItem {
        id: "srch_cache",
        icon: Icon::Offline,
        title: "Кэш, лимит хранилища и офлайн-треки",
        subtitle: "Очистка обложек, удаление офлайн-кэша и лимит дискового пространства",
        section: "Система",
        keywords: "кэш кеш cache обложки офлайн offline хранилище лимит очистить мб",
        jump: SearchJump::Tab(SettingsTab::System),
        quick_toggle: None,
    },
    SearchCatalogItem {
        id: "srch_diagnostics",
        icon: Icon::Settings,
        title: "Диагностика, дебаг-отчёт и F8 HUD",
        subtitle: "Показатели FPS / CPU / RAM (F8), отчёт об ошибке и GitHub",
        section: "Система",
        keywords: "диагностика отладка debug hud f8 отчёт отчет логи github ошибка fps",
        jump: SearchJump::Tab(SettingsTab::System),
        quick_toggle: None,
    },
    SearchCatalogItem {
        id: "srch_account",
        icon: Icon::Artist,
        title: "Аккаунт и выход",
        subtitle: "Яндекс ID, статус Плюса, профиль и выход из аккаунта",
        section: "Система",
        keywords: "аккаунт выход выйти профиль яндекс плюс uid logout account",
        jump: SearchJump::Tab(SettingsTab::System),
        quick_toggle: None,
    },
];

impl NoctuneApp {
    pub(super) fn open_connect_pair_overlay(&mut self, cx: &mut Context<Self>) {
        self.close_all_popovers();
        self.settings_overlay = Some(SettingsOverlay::ConnectPair);
        self.settings_connect_pair_tab = ConnectPairTab::Qr;
        if self.ui.connect.enabled {
            self.core.connect_refresh_qr();
            let now_ms = chrono::Utc::now().timestamp_millis();
            let code_alive = self
                .ui
                .connect
                .spake2_code
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
                && format_spake2_countdown(self.ui.connect.spake2_expires_at_ms, now_ms).is_some();
            if !code_alive {
                self.core.connect_create_spake2_code();
            }
        }
        cx.notify();
    }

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
            .gap_2()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                let next = !*option(&mut this.ui.settings);
                *option(&mut this.ui.settings) = next;
                this.core
                    .mutate_settings(|settings| *option(settings) = next);
                cx.notify();
            }))
            .child(compact_toggle(SharedString::from(format!("{id}_tog")), enabled))
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text_secondary())
                    .whitespace_nowrap()
                    .child(label),
            )
    }

    fn trigger_clear_covers(&self, cx: &mut Context<Self>) -> SettingsClickFn {
        Box::new(cx.listener(|this, _, window, cx| {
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
                                    this.requested_covers.borrow_mut().clear();
                                    this.pending_covers.borrow_mut().clear();
                                    this.cover_cache.update(cx, |cache, cx| {
                                        cache.clear(window, cx);
                                    });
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
        }))
    }

    fn trigger_clear_offline(&self, cx: &mut Context<Self>) -> SettingsClickFn {
        Box::new(cx.listener(|this, _, _, cx| {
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
    }

    fn trigger_copy_debug_report(&self, cx: &mut Context<Self>) -> SettingsClickFn {
        Box::new(cx.listener(|this, _, _, cx| {
            match this.core.save_debug_report() {
                Ok(report) => {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(report.text));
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
        }))
    }

    fn render_seg_btn(
        &self,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        active: bool,
        flex_fill: bool,
        on_click: SettingsClickFn,
    ) -> gpui::Stateful<gpui::Div> {
        let mut el = div()
            .id(id.into())
            .px_3()
            .py_1p5()
            .rounded(px(7.5))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .text_xs()
            .font_weight(if active {
                FontWeight::BOLD
            } else {
                FontWeight::MEDIUM
            })
            .whitespace_nowrap()
            .bg(if active {
                theme::text_primary()
            } else {
                rgba(0x00000000).into()
            })
            .text_color(if active {
                theme::bg_outer()
            } else {
                theme::text_secondary()
            })
            .hover(move |s| {
                if active {
                    s.bg(theme::text_primary())
                } else {
                    s.bg(theme::bg_row_hover()).text_color(theme::text_primary())
                }
            })
            .on_click(move |ev, win, app| on_click(ev, win, app))
            .child(label.into());
        if flex_fill {
            el = el.flex_1().min_w_0();
        }
        el
    }

    fn render_toggle_row(
        &self,
        id: &'static str,
        tog_id: &'static str,
        title: &'static str,
        subtitle: &'static str,
        checked: bool,
        on_click: SettingsClickFn,
    ) -> gpui::Stateful<gpui::Div> {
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
    }

    fn render_inline_toggle(
        &self,
        id: &'static str,
        tog_id: &'static str,
        label: &'static str,
        checked: bool,
        dimmed: bool,
        on_click: SettingsClickFn,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .when(dimmed, |d| d.opacity(0.45))
            .on_click(move |ev, win, app| on_click(ev, win, app))
            .child(compact_toggle(tog_id, checked))
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text_secondary())
                    .whitespace_nowrap()
                    .child(label),
            )
    }

    pub(super) fn render_settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let surf = SettingsSurface::from_app(self.is_liquid_glass());
        let search_active = !self.settings_search.trim().is_empty();

        let body: gpui::AnyElement = if search_active {
            self.render_settings_search_results(surf, cx)
                .into_any_element()
        } else {
            match self.settings_tab {
                SettingsTab::General => self.render_settings_tab_general(surf, cx).into_any_element(),
                SettingsTab::YouTube => self.render_settings_tab_youtube(surf, cx).into_any_element(),
                SettingsTab::ConnectSync => self
                    .render_settings_tab_connect_sync(surf, cx)
                    .into_any_element(),
                SettingsTab::Integrations => self
                    .render_settings_tab_integrations(surf, cx)
                    .into_any_element(),
                SettingsTab::System => self.render_settings_tab_system(surf, cx).into_any_element(),
            }
        };

        div()
            .relative()
            .flex()
            .flex_col()
            .gap_4()
            .px_6()
            .pt_4()
            .pb_8()
            // Subtle accent-adaptive top header aura (no hardcoded crimson!)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(140.))
                    .bg(linear_gradient(
                        180.0,
                        linear_color_stop(theme::with_alpha(surf.accent, 0.09), 0.0),
                        linear_color_stop(rgba(0x00000000), 1.0),
                    )),
            )
            .child(self.render_settings_header(surf, cx))
            .child(self.render_settings_tabs(surf, cx))
            .child(body)
    }

    fn render_settings_header(
        &self,
        surf: SettingsSurface,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_yt_only = self.is_youtube_only();
        let account_label = if is_yt_only {
            let name = self.active_profile_display_label();
            let tier = if self.is_yt_authenticated() {
                if self.ui.settings.yt_music.account_is_premium {
                    "Premium"
                } else {
                    "YouTube"
                }
            } else {
                "Гость"
            };
            format!("{name} · {tier}")
        } else if let Some(ref acc) = self.ui.account {
            let name = acc.best_display_name();
            let tier = if acc.has_active_plus() {
                "Плюс"
            } else {
                "Free"
            };
            format!("{name} · {tier}")
        } else {
            "Аккаунт".to_string()
        };

        let search_focused = self.active_field == ActiveField::SettingsSearch;
        let search_empty = self.settings_search.is_empty();
        let search_selected = search_focused && self.input_select_all && !search_empty;
        let search_display: SharedString = if search_empty {
            if search_focused {
                "| Поиск настроек…".into()
            } else {
                "Поиск настроек…".into()
            }
        } else if search_focused {
            format!("{}|", self.settings_search).into()
        } else {
            self.settings_search.clone().into()
        };
        let shortcut_hint = if cfg!(target_os = "macos") {
            "⌘F"
        } else {
            "Ctrl+F"
        };

        div()
            .relative()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_baseline()
                    .gap_2p5()
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text_primary())
                            .child("Настройки"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child(format!("Noctune v{}", updater::CURRENT_VERSION)),
                    )
                    .when_some(self.available_update.clone(), |d, upd| {
                        let busy = self.update_progress.is_some();
                        let label = if busy {
                            format!(
                                "Установка {:.0}%…",
                                self.update_progress.unwrap_or(0.0) * 100.0
                            )
                        } else {
                            format!("Обновить до v{}", upd.version)
                        };
                        d.child(
                            div()
                                .id("set_hdr_update_pill")
                                .px_2p5()
                                .py_1()
                                .rounded_full()
                                .bg(theme::with_alpha(surf.accent, 0.16))
                                .border_1()
                                .border_color(theme::with_alpha(surf.accent, 0.42))
                                .hover(|s| s.bg(theme::with_alpha(surf.accent, 0.26)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(surf.accent)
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
                                .child(icon(Icon::Refresh, 11.0, surf.accent))
                                .child(label),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    // Inline Settings search box
                    .child(
                        div()
                            .id("set_top_search")
                            .w(self.spx(236.))
                            .h(self.spx(34.))
                            .px_3()
                            .rounded(px(10.))
                            .bg(surf.track_bg)
                            .border_1()
                            .border_color(if search_focused {
                                surf.accent
                            } else {
                                surf.card_border
                            })
                            .cursor_text()
                            .flex()
                            .items_center()
                            .gap_2()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.focus_handle.focus(window, cx);
                                    this.active_field = ActiveField::SettingsSearch;
                                    this.input_select_all = false;
                                    cx.notify();
                                }),
                            )
                            .child(icon(
                                Icon::Search,
                                13.5,
                                if search_focused {
                                    surf.accent
                                } else {
                                    theme::text_muted()
                                },
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .flex()
                                    .items_center()
                                    .child(
                                        div()
                                            .w_full()
                                            .truncate()
                                            .text_xs()
                                            .when(search_selected, |d| {
                                                d.px_1()
                                                    .rounded(px(3.))
                                                    .bg(theme::with_alpha(surf.accent, 0.28))
                                            })
                                            .text_color(if search_empty {
                                                theme::text_muted()
                                            } else {
                                                theme::text_primary()
                                            })
                                            .child(search_display),
                                    ),
                            )
                            .child(if search_empty {
                                div()
                                    .px_1p5()
                                    .py(px(1.5))
                                    .rounded(px(5.))
                                    .bg(theme::bg_chip())
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text_muted())
                                    .whitespace_nowrap()
                                    .child(shortcut_hint)
                                    .into_any_element()
                            } else {
                                div()
                                    .id("set_top_search_clear")
                                    .p_0p5()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_row_hover()))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.settings_search.clear();
                                        this.input_select_all = false;
                                        this.center_scroll.reset();
                                        cx.notify();
                                    }))
                                    .child(icon(Icon::Close, 12.0, theme::text_secondary()))
                                    .into_any_element()
                            }),
                    )
                    // Account pill
                    .child(
                        div()
                            .id("set_hdr_account_pill")
                            .h(self.spx(34.))
                            .pl_1p5()
                            .pr_3()
                            .rounded(px(10.))
                            .bg(surf.card_bg)
                            .border_1()
                            .border_color(surf.card_border)
                            .hover(|s| s.bg(theme::bg_chip_hover()))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_2()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.navigate(Page::Profile, cx);
                            }))
                            .child(self.user_avatar_el(22.0))
                            .child(
                                div()
                                    .max_w(self.spx(160.))
                                    .truncate()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text_primary())
                                    .child(account_label),
                            ),
                    )
                    // Close button
                    .child(
                        div()
                            .id("set_hdr_close")
                            .size(self.spx(34.))
                            .rounded(px(10.))
                            .bg(surf.card_bg)
                            .border_1()
                            .border_color(surf.card_border)
                            .hover(|s| s.bg(theme::bg_chip_hover()))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.back_stack.is_empty() {
                                    this.navigate(Page::Home, cx);
                                } else {
                                    this.go_back(cx);
                                }
                            }))
                            .child(icon(Icon::Close, 14.0, theme::text_secondary())),
                    ),
            )
    }

    fn render_settings_tabs(
        &self,
        surf: SettingsSurface,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tabs: [(SettingsTab, &'static str, &'static str); 5] = [
            (SettingsTab::General, "set_tab_general", "Основное"),
            (SettingsTab::YouTube, "set_tab_youtube", "YouTube Music"),
            (
                SettingsTab::ConnectSync,
                "set_tab_connect",
                "Connect и Синк",
            ),
            (
                SettingsTab::Integrations,
                "set_tab_integrations",
                "Интеграции",
            ),
            (SettingsTab::System, "set_tab_system", "Система"),
        ];
        let search_active = !self.settings_search.trim().is_empty();

        div()
            .relative()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_5()
            .border_b_1()
            .border_color(theme::hairline())
            .children(tabs.into_iter().map(|(tab, id, label)| {
                let active = !search_active && self.settings_tab == tab;
                div()
                    .id(id)
                    .pb_2p5()
                    .cursor_pointer()
                    .relative()
                    .text_sm()
                    .font_weight(if active {
                        FontWeight::BOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if active {
                        theme::text_primary()
                    } else {
                        theme::text_secondary()
                    })
                    .hover(|s| s.text_color(theme::text_primary()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.settings_tab = tab;
                        if !this.settings_search.is_empty() {
                            this.settings_search.clear();
                        }
                        if this.active_field == ActiveField::SettingsSearch {
                            this.active_field = ActiveField::None;
                        }
                        this.center_scroll.reset();
                        cx.notify();
                    }))
                    .child(label)
                    .when(active, |d| {
                        d.child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom(px(-1.))
                                .h(px(2.))
                                .rounded_full()
                                .bg(surf.accent),
                        )
                    })
            }))
    }

    fn render_settings_search_results(
        &self,
        surf: SettingsSurface,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let query = self.settings_search.trim().to_string();
        let matches: Vec<&SearchCatalogItem> = SEARCH_CATALOG
            .iter()
            .filter(|item| {
                settings_search_matches(&query, item.title, item.subtitle, item.keywords)
            })
            .collect();

        if matches.is_empty() {
            return surf
                .card()
                .items_center()
                .py_8()
                .gap_3()
                .child(icon(Icon::Search, 24.0, theme::text_muted()))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .child(format!("Ничего не найдено по запросу «{query}»")),
                )
                .child(self.action_chip(
                    "set_srch_reset_empty",
                    "Сбросить поиск",
                    cx.listener(|this, _, _, cx| {
                        this.settings_search.clear();
                        this.active_field = ActiveField::None;
                        cx.notify();
                    }),
                ));
        }

        let s = &self.ui.settings;
        let match_count = matches.len();
        let mut list = div().flex().flex_col().gap_2();
        for item in matches {
            let jump = item.jump;
            let quick = item.quick_toggle;
            let quick_checked = quick.map(|q| match q {
                SearchQuickToggle::Normalization => s.normalization,
                SearchQuickToggle::Scrollbar => s.show_scrollbar,
                SearchQuickToggle::Vsync => s.desktop_vsync,
                SearchQuickToggle::DiscordRpc => s.discord_rpc_enabled,
                SearchQuickToggle::ObsWidget => s.stream_widget_enabled,
            });
            let action_label = match jump {
                SearchJump::Overlay(_) => "Открыть оверлей",
                SearchJump::EqPage => "Открыть EQ",
                SearchJump::Tab(_) => "Перейти",
            };

            list = list.child(
                div()
                    .id(item.id)
                    .px_4()
                    .py_3()
                    .rounded(px(12.))
                    .bg(surf.card_bg)
                    .border_1()
                    .border_color(surf.card_border)
                    .hover(|st| st.bg(theme::bg_chip_hover()))
                    .cursor_pointer()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.settings_search.clear();
                        if this.active_field == ActiveField::SettingsSearch {
                            this.active_field = ActiveField::None;
                        }
                        match jump {
                            SearchJump::Tab(tab) => {
                                this.settings_tab = tab;
                                this.settings_overlay = None;
                                this.center_scroll.reset();
                            }
                            SearchJump::Overlay(SettingsOverlay::ConnectPair) => {
                                this.open_connect_pair_overlay(cx);
                                return;
                            }
                            SearchJump::Overlay(ov) => {
                                this.settings_overlay = Some(ov);
                            }
                            SearchJump::EqPage => {
                                this.navigate(Page::Eq, cx);
                                return;
                            }
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(220.))
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .size(px(32.))
                                    .flex_shrink_0()
                                    .rounded(px(9.))
                                    .bg(theme::with_alpha(surf.accent, 0.14))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon(item.icon, 15.0, surf.accent)),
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
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::text_primary())
                                                    .child(item.title),
                                            )
                                            .child(
                                                div()
                                                    .px_2()
                                                    .py(px(1.))
                                                    .rounded_full()
                                                    .bg(theme::bg_chip())
                                                    .text_size(px(10.0))
                                                    .text_color(theme::text_muted())
                                                    .child(item.section),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_muted())
                                            .child(item.subtitle),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .when_some(quick.zip(quick_checked), |row, (qt, checked)| {
                                row.child(
                                    div()
                                        .id(SharedString::from(format!("{}_qt", item.id)))
                                        .cursor_pointer()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            match qt {
                                                SearchQuickToggle::Normalization => {
                                                    let next = !this.ui.settings.normalization;
                                                    this.core.set_normalization(next);
                                                    this.ui.settings.normalization = next;
                                                }
                                                SearchQuickToggle::Scrollbar => {
                                                    let next = !this.ui.settings.show_scrollbar;
                                                    this.core.set_scrollbar(next);
                                                    this.ui.settings.show_scrollbar = next;
                                                }
                                                SearchQuickToggle::Vsync => {
                                                    let next = !this.ui.settings.desktop_vsync;
                                                    this.ui.settings.desktop_vsync = next;
                                                    this.core.mutate_settings(|st| {
                                                        st.desktop_vsync = next;
                                                    });
                                                }
                                                SearchQuickToggle::DiscordRpc => {
                                                    let next =
                                                        !this.ui.settings.discord_rpc_enabled;
                                                    this.core.set_discord_rpc_enabled(next);
                                                    this.ui.settings.discord_rpc_enabled = next;
                                                }
                                                SearchQuickToggle::ObsWidget => {
                                                    let next =
                                                        !this.ui.settings.stream_widget_enabled;
                                                    this.set_stream_widget_enabled(next, cx);
                                                    return;
                                                }
                                            }
                                            cx.notify();
                                        }))
                                        .child(compact_toggle(
                                            SharedString::from(format!("{}_qt_sw", item.id)),
                                            checked,
                                        )),
                                )
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(surf.accent)
                                    .child(action_label)
                                    .child(icon(Icon::Forward, 12.0, surf.accent)),
                            ),
                    ),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_muted())
                            .child(format!("Найдено параметров: {match_count}")),
                    )
                    .child(
                        div()
                            .id("set_srch_clear_hdr")
                            .cursor_pointer()
                            .text_xs()
                            .text_color(surf.accent)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings_search.clear();
                                this.active_field = ActiveField::None;
                                cx.notify();
                            }))
                            .child("Очистить поиск"),
                    ),
            )
            .child(list)
    }

    // ─────────────────────────── Tab 0: Основное ───────────────────────────

    fn render_settings_tab_general(
        &self,
        surf: SettingsSurface,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let wide = self.center_w() >= self.s(860.0);
        let right_w = ((self.center_w() - self.s(48.0)) * 0.41).clamp(self.s(300.0), self.s(428.0));

        let left_col = div()
            .flex()
            .flex_col()
            .gap_4()
            .when(wide, |d| d.flex_1().min_w_0())
            .child(self.render_sources_audio_card(surf, cx))
            .child(self.render_appearance_frames_card(surf, cx));

        let right_col = div()
            .flex()
            .flex_col()
            .gap_3()
            .when(wide, |d| d.w(px(right_w)).flex_shrink_0())
            .child(self.render_overlay_tiles_column(surf, cx));

        let total_cache_mb = self
            .cache_usage
            .map(|(c, o)| (c.saturating_add(o)) as f64 / 1_048_576.0);
        let cache_str = total_cache_mb.map_or_else(
            || "Кэш …".to_string(),
            |mb| format!("Кэш {mb:.1} МБ"),
        );
        let ver_str = match &self.available_update {
            Some(upd) => format!("v{} · доступно v{}", updater::CURRENT_VERSION, upd.version),
            None => format!("v{} актуальна", updater::CURRENT_VERSION),
        };

        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .when(wide, |d| d.flex_row().items_start().gap_4())
                    .when(!wide, |d| d.flex_col().gap_4())
                    .child(left_col)
                    .child(right_col),
            )
            .child(
                div()
                    .pt_1()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child(format!(
                        "{cache_str}  ·  {ver_str}  ·  Все оверлеи закрываются по Esc"
                    )),
            )
    }

    fn render_sources_audio_card(
        &self,
        surf: SettingsSurface,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let s = &self.ui.settings;
        let provider_mode = self.provider_mode();
        let is_yt_only = provider_mode.is_youtube_only();
        let is_hybrid = provider_mode.is_hybrid();
        let plus_inactive = self
            .ui
            .account
            .as_ref()
            .is_some_and(|a| !a.has_active_plus());
        let dj_active = self.ui.dj_enabled;

        let mode_sub = match provider_mode {
            MusicProviderMode::Hybrid => {
                "ЯМ + YouTube Music — единый поиск, Супер-Волна и авто-подмена"
            }
            MusicProviderMode::YandexOnly => {
                "Только Яндекс Музыка — чистый каталог Яндекса и FLAC Lossless"
            }
            MusicProviderMode::YoutubeOnly => {
                "Только YouTube Music — прямой стриминг Opus / AAC без аккаунта Яндекса"
            }
        };

        let mode_options: [(MusicProviderMode, &'static str, &'static str); 3] = [
            (
                MusicProviderMode::Hybrid,
                "set_provider_hybrid",
                "ЯМ + YouTube Music",
            ),
            (
                MusicProviderMode::YandexOnly,
                "set_provider_ym_only",
                "Только Яндекс",
            ),
            (
                MusicProviderMode::YoutubeOnly,
                "set_provider_yt_only",
                "Только YouTube",
            ),
        ];

        let mut provider_seg = surf.seg_track();
        for (mode, id, label) in mode_options {
            let active = provider_mode == mode;
            provider_seg = provider_seg.child(self.render_seg_btn(
                id,
                label,
                active,
                true,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.set_provider_mode(mode, cx);
                })),
            ));
        }

        let quality_options: [(AudioQuality, &'static str, &'static str); 3] = [
            (AudioQuality::Lossless, "q_lossless", "FLAC Lossless"),
            (AudioQuality::High, "q_high", "AAC 320"),
            (AudioQuality::Standard, "q_standard", "Эконом"),
        ];
        let mut quality_seg = surf.seg_track().flex_1().min_w(px(210.));
        for (q, id, label) in quality_options {
            let active = s.quality == q;
            quality_seg = quality_seg.child(self.render_seg_btn(
                id,
                label,
                active,
                true,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.core.set_quality(q);
                    this.ui.settings.quality = q;
                    this.show_toast(format!(
                        "Качество: {} (применится со следующего трека)",
                        q.label()
                    ));
                    cx.notify();
                })),
            ));
        }

        let eq_btn = div()
            .id("set_open_eq_studio")
            .px_3()
            .py_1p5()
            .rounded(px(9.))
            .bg(surf.track_bg)
            .border_1()
            .border_color(surf.track_border)
            .hover(|st| st.bg(theme::bg_chip_hover()))
            .cursor_pointer()
            .flex()
            .items_center()
            .gap_1p5()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::text_primary())
            .whitespace_nowrap()
            .on_click(cx.listener(|this, _, _, cx| {
                this.navigate(Page::Eq, cx);
            }))
            .child(icon(Icon::Eq, 13.0, surf.accent))
            .child("EQ 32-пол.");

        surf.card()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text_primary())
                            .child("Источники и звук"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child(mode_sub),
                    ),
            )
            .child(provider_seg)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2p5()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_secondary())
                            .child("Качество"),
                    )
                    .child(if is_yt_only {
                        div()
                            .flex_1()
                            .min_w(px(180.))
                            .px_3()
                            .py_1p5()
                            .rounded(px(9.))
                            .bg(surf.track_bg)
                            .border_1()
                            .border_color(surf.track_border)
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child("YouTube Opus / AAC (до 256 кбит/с)")
                            .into_any_element()
                    } else {
                        quality_seg.into_any_element()
                    })
                    .child(eq_btn),
            )
            .when(!is_yt_only && plus_inactive, |d| {
                d.child(
                    div()
                        .px_3()
                        .py_1p5()
                        .rounded(px(8.))
                        .bg(theme::with_alpha(surf.accent, 0.12))
                        .border_1()
                        .border_color(theme::with_alpha(surf.accent, 0.30))
                        .text_xs()
                        .text_color(surf.accent)
                        .child("Яндекс Плюс не активен — Lossless (FLAC) и максимальный битрейт могут быть недоступны."),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x_5()
                    .gap_y_2()
                    .child(self.render_inline_toggle(
                        "set_norm",
                        "set_norm_tog",
                        "Нормализация R128",
                        s.normalization,
                        false,
                        Box::new(cx.listener(|this, _, _, cx| {
                            let next = !this.ui.settings.normalization;
                            this.core.set_normalization(next);
                            this.ui.settings.normalization = next;
                            cx.notify();
                        })),
                    ))
                    .child(self.render_inline_toggle(
                        "set_gen_yt_uncensor",
                        "set_gen_yt_uncensor_tog",
                        "Авто-анцензор YT",
                        is_hybrid && s.yt_music.auto_uncensor,
                        !is_hybrid,
                        Box::new(cx.listener(|this, _, _, cx| {
                            if !this.provider_mode().is_hybrid() {
                                this.show_toast("Доступно в режиме «ЯМ + YouTube Music»");
                                cx.notify();
                                return;
                            }
                            let next = !this.ui.settings.yt_music.auto_uncensor;
                            this.ui.settings.yt_music.auto_uncensor = next;
                            this.core.set_yt_auto_uncensor(next);
                            cx.notify();
                        })),
                    ))
                    .child(self.render_inline_toggle(
                        "set_gen_yt_fallback",
                        "set_gen_yt_fallback_tog",
                        "YT Fallback",
                        is_hybrid && s.yt_music.auto_fallback,
                        !is_hybrid,
                        Box::new(cx.listener(|this, _, _, cx| {
                            if !this.provider_mode().is_hybrid() {
                                this.show_toast("Доступно в режиме «ЯМ + YouTube Music»");
                                cx.notify();
                                return;
                            }
                            let next = !this.ui.settings.yt_music.auto_fallback;
                            this.ui.settings.yt_music.auto_fallback = next;
                            this.core.set_yt_auto_fallback(next);
                            cx.notify();
                        })),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .when(dj_active, |d| d.opacity(0.45))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text_secondary())
                                    .whitespace_nowrap()
                                    .child("Кроссфейд"),
                            )
                            .child(
                                div()
                                    .id("xfade_dec")
                                    .size(px(22.))
                                    .rounded(px(6.))
                                    .bg(theme::bg_chip())
                                    .hover(|st| st.bg(theme::bg_chip_hover()))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::text_primary())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let next =
                                            (this.ui.settings.crossfade_secs - 1.0).clamp(0.0, 10.0);
                                        this.core.set_crossfade(next);
                                        this.ui.settings.crossfade_secs = next;
                                        cx.notify();
                                    }))
                                    .child("−"),
                            )
                            .child(bar_slider(
                                "xfade_sl",
                                s.crossfade_secs / 10.0,
                                18.0,
                                surf.accent,
                                theme::bg_chip(),
                                None,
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
                            ))
                            .child(
                                div()
                                    .id("xfade_inc")
                                    .size(px(22.))
                                    .rounded(px(6.))
                                    .bg(theme::bg_chip())
                                    .hover(|st| st.bg(theme::bg_chip_hover()))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::text_primary())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let next =
                                            (this.ui.settings.crossfade_secs + 1.0).clamp(0.0, 10.0);
                                        this.core.set_crossfade(next);
                                        this.ui.settings.crossfade_secs = next;
                                        cx.notify();
                                    }))
                                    .child("+"),
                            )
                            .child(
                                div()
                                    .w(px(32.))
                                    .text_right()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::text_primary())
                                    .whitespace_nowrap()
                                    .child(format!("{:.0} с", s.crossfade_secs)),
                            ),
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
                                        .py_0p5()
                                        .rounded_full()
                                        .bg(theme::with_alpha(surf.accent, 0.15))
                                        .border_1()
                                        .border_color(theme::with_alpha(surf.accent, 0.35))
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(surf.accent)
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
            )
    }

    fn render_appearance_frames_card(
        &self,
        surf: SettingsSurface,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let s = &self.ui.settings;
        let cur_mode = self.layout_mode();
        let pct = (self.scale_preview.unwrap_or(self.ui_scale) * 100.0).round() as u32;
        let panel_info = if cur_mode == noctune_cache::LayoutMode::MobileHub {
            format!("Правая панель: {:.0} px", self.right_panel_width)
        } else {
            format!(
                "Панели: {:.0} / {:.0} px",
                self.sidebar_width, self.right_panel_width
            )
        };

        // 4 visual layout wireframe mini-cards in one row
        let modes: [(&'static str, noctune_cache::LayoutMode, &'static str); 4] = [
            (
                "layout_mode_classic",
                noctune_cache::LayoutMode::Classic,
                "Классика",
            ),
            (
                "layout_mode_right_player",
                noctune_cache::LayoutMode::RightPlayer,
                "Правый",
            ),
            (
                "layout_mode_mobile_hub",
                noctune_cache::LayoutMode::MobileHub,
                "Хаб",
            ),
            (
                "layout_mode_liquid_glass",
                noctune_cache::LayoutMode::LiquidGlass,
                "Стекло",
            ),
        ];

        let mut layout_row = div().grid().grid_cols(4).gap_2();
        for (id, mode, title) in modes {
            let active = cur_mode == mode;
            let hi = if active {
                surf.accent
            } else {
                theme::text_muted()
            };
            let hi_soft = if active {
                theme::with_alpha(surf.accent, 0.24)
            } else {
                rgba(0xffffff16).into()
            };
            let wireframe = match mode {
                noctune_cache::LayoutMode::Classic => div()
                    .w_full()
                    .h(px(40.))
                    .p(px(3.))
                    .rounded(px(6.))
                    .bg(surf.track_bg)
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .gap(px(2.))
                            .child(div().w(px(14.)).h_full().rounded(px(2.)).bg(hi_soft))
                            .child(div().flex_1().h_full().rounded(px(2.)).bg(rgba(0xffffff0e)))
                            .child(div().w(px(14.)).h_full().rounded(px(2.)).bg(rgba(0xffffff14))),
                    )
                    .child(div().w_full().h(px(7.)).rounded(px(2.)).bg(hi)),
                noctune_cache::LayoutMode::RightPlayer => div()
                    .w_full()
                    .h(px(40.))
                    .p(px(3.))
                    .rounded(px(6.))
                    .bg(surf.track_bg)
                    .flex()
                    .gap(px(2.))
                    .child(div().w(px(13.)).h_full().rounded(px(2.)).bg(rgba(0xffffff14)))
                    .child(div().flex_1().h_full().rounded(px(2.)).bg(rgba(0xffffff0e)))
                    .child(
                        div()
                            .w(px(20.))
                            .h_full()
                            .p(px(2.))
                            .rounded(px(2.))
                            .bg(hi_soft)
                            .border_1()
                            .border_color(hi)
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(div().w_full().h(px(12.)).rounded(px(2.)).bg(hi))
                            .child(div().w_full().h(px(3.)).rounded_full().bg(rgba(0xffffff38))),
                    ),
                noctune_cache::LayoutMode::MobileHub => div()
                    .w_full()
                    .h(px(40.))
                    .p(px(3.))
                    .rounded(px(6.))
                    .bg(surf.track_bg)
                    .flex()
                    .gap(px(2.))
                    .child(div().flex_1().h_full().rounded(px(2.)).bg(rgba(0xffffff0e)))
                    .child(
                        div()
                            .w(px(22.))
                            .h_full()
                            .p(px(2.))
                            .rounded(px(2.))
                            .bg(hi_soft)
                            .border_1()
                            .border_color(hi)
                            .flex()
                            .flex_col()
                            .justify_between()
                            .child(div().w_full().h(px(14.)).rounded(px(2.)).bg(rgba(0xffffff20)))
                            .child(div().w_full().h(px(6.)).rounded(px(2.)).bg(hi)),
                    ),
                noctune_cache::LayoutMode::LiquidGlass => div()
                    .relative()
                    .w_full()
                    .h(px(40.))
                    .rounded(px(6.))
                    .bg(surf.track_bg)
                    .overflow_hidden()
                    .child(
                        div()
                            .absolute()
                            .top(px(3.))
                            .bottom(px(3.))
                            .left(px(3.))
                            .w(px(13.))
                            .rounded(px(4.))
                            .bg(hi_soft)
                            .border_1()
                            .border_color(rgba(0xffffff38)),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(3.))
                            .left(px(19.))
                            .right(px(4.))
                            .h(px(7.))
                            .rounded_full()
                            .bg(rgba(0xffffff22))
                            .border_1()
                            .border_color(rgba(0xffffff36)),
                    )
                    .child(
                        div()
                            .absolute()
                            .bottom(px(3.))
                            .left(px(19.))
                            .right(px(4.))
                            .h(px(9.))
                            .rounded_full()
                            .bg(hi)
                            .border_1()
                            .border_color(rgba(0xffffff55)),
                    ),
            };

            layout_row = layout_row.child(
                div()
                    .id(id)
                    .p_2()
                    .rounded(px(10.))
                    .bg(if active {
                        theme::with_alpha(surf.accent, 0.12)
                    } else {
                        theme::bg_chip()
                    })
                    .border_1()
                    .border_color(if active {
                        surf.accent
                    } else {
                        surf.card_border
                    })
                    .hover(|st| st.bg(theme::bg_chip_hover()))
                    .cursor_pointer()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1p5()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.apply_layout_mode(mode, window, cx);
                    }))
                    .child(wireframe)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(if active {
                                FontWeight::BOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if active {
                                theme::text_primary()
                            } else {
                                theme::text_secondary()
                            })
                            .child(title),
                    ),
            );
        }

        // Glass material segmented
        let cur_mat = s.desktop_glass_material;
        let mats = [
            (
                "glass_mat_regular",
                noctune_cache::GlassMaterialMode::Regular,
                "Стандарт",
            ),
            (
                "glass_mat_clear",
                noctune_cache::GlassMaterialMode::Clear,
                "Прозрачное",
            ),
            (
                "glass_mat_solid",
                noctune_cache::GlassMaterialMode::Solid,
                "Плотное",
            ),
        ];
        let mut mat_seg = surf.seg_track();
        for (mid, mat, label) in mats {
            let active = cur_mat == mat;
            mat_seg = mat_seg.child(self.render_seg_btn(
                mid,
                label,
                active,
                false,
                Box::new(cx.listener(move |this, _, window, cx| {
                    this.ui.settings.desktop_glass_material = mat;
                    this.core.mutate_settings(|st| {
                        st.desktop_glass_material = mat;
                    });
                    this.sync_window_background_appearance(this.layout_mode(), window);
                    cx.notify();
                })),
            ));
        }

        // Compact circular color dots for ALL ACCENT_PRESETS
        let accent_dots = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1p5()
            .children(theme::ACCENT_PRESETS.iter().enumerate().map(|(ai, p)| {
                let active = self.ui.settings.theme_accent == p.id
                    || (self.ui.settings.theme_accent.is_empty() && ai == 0);
                let pid = p.id.to_string();
                let bg_now = self.ui.settings.theme_bg.clone();
                div()
                    .id(SharedString::from(format!("accent_sw_{ai}")))
                    .size(px(22.))
                    .rounded_full()
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_2()
                    .border_color(if active {
                        theme::text_primary()
                    } else {
                        rgba(0x00000000).into()
                    })
                    .hover(|st| st.border_color(rgba(0xffffff88)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        theme::apply_theme(&pid, &bg_now);
                        this.ui.settings.theme_accent = pid.clone();
                        this.core.set_theme(pid.clone(), bg_now.clone());
                        cx.notify();
                    }))
                    .child(
                        div()
                            .size(px(15.))
                            .rounded_full()
                            .bg(rgb(p.primary_hex))
                            .border_1()
                            .border_color(rgba(0xffffff28)),
                    )
            }));

        // Compact segmented BG_PRESETS
        let mut bg_seg = surf.seg_track().flex_wrap();
        for (bi, b) in theme::BG_PRESETS.iter().enumerate() {
            let active = self.ui.settings.theme_bg == b.id
                || (self.ui.settings.theme_bg.is_empty() && bi == 0);
            let bid = b.id.to_string();
            let acc_now = self.ui.settings.theme_accent.clone();
            bg_seg = bg_seg.child(self.render_seg_btn(
                SharedString::from(format!("bg_sw_{bi}")),
                bg_preset_short_label(b.id, b.label),
                active,
                false,
                Box::new(cx.listener(move |this, _, _, cx| {
                    theme::apply_theme(&acc_now, &bid);
                    this.ui.settings.theme_bg = bid.clone();
                    this.core.set_theme(acc_now.clone(), bid.clone());
                    cx.notify();
                })),
            ));
        }

        // Cross-platform VSync + FPS limit segmented
        let hz_badge = if s.desktop_vsync {
            self.cached_display_hz.map_or_else(
                || "Авто".to_string(),
                |hz| format!("{hz} Гц"),
            )
        } else {
            "Выкл".to_string()
        };
        let mut fps_seg = surf.seg_track();
        for (fps, label) in [
            (0u16, "Авто"),
            (240, "240"),
            (120, "120"),
            (60, "60"),
            (30, "30"),
        ] {
            let selected = s.desktop_fps == fps;
            fps_seg = fps_seg.child(self.render_seg_btn(
                SharedString::from(format!("desktop_fps_{fps}")),
                label,
                selected,
                true,
                Box::new(cx.listener(move |this, _, _, cx| {
                    if this.ui.settings.desktop_fps != fps {
                        this.ui.settings.desktop_fps = fps;
                        this.core.set_desktop_fps(fps);
                        cx.notify();
                    }
                })),
            ));
        }

        surf.card()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text_primary())
                            .child("Оформление и кадры"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .id("ui_scale_reset")
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .hover(|st| st.bg(theme::bg_chip()))
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if pct == 100 {
                                        theme::text_secondary()
                                    } else {
                                        surf.accent
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_ui_scale(1.0, cx);
                                    }))
                                    .child(format!("Масштаб {pct}%")),
                            )
                            .child(
                                div()
                                    .id("ui_scale_down")
                                    .size(px(22.))
                                    .rounded(px(6.))
                                    .bg(theme::bg_chip())
                                    .hover(|st| st.bg(theme::bg_chip_hover()))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::text_primary())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_ui_scale(this.ui_scale - 0.05, cx);
                                    }))
                                    .child("−"),
                            )
                            .child(
                                div()
                                    .id("ui_scale_up")
                                    .size(px(22.))
                                    .rounded(px(6.))
                                    .bg(theme::bg_chip())
                                    .hover(|st| st.bg(theme::bg_chip_hover()))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::text_primary())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_ui_scale(this.ui_scale + 0.05, cx);
                                    }))
                                    .child("+"),
                            ),
                    ),
            )
            .child(layout_row)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2p5()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .when(cur_mode != noctune_cache::LayoutMode::LiquidGlass, |d| {
                                d.opacity(0.65)
                            })
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text_secondary())
                                    .child("Стекло"),
                            )
                            .child(mat_seg),
                    )
                    .child(self.render_inline_toggle(
                        "show_scrollbar",
                        "show_scrollbar_tog",
                        "Скроллбар",
                        s.show_scrollbar,
                        false,
                        Box::new(cx.listener(|this, _, _, cx| {
                            let enabled = !this.ui.settings.show_scrollbar;
                            this.ui.settings.show_scrollbar = enabled;
                            this.core.set_scrollbar(enabled);
                            cx.notify();
                        })),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2p5()
                    .child(accent_dots)
                    .child(bg_seg),
            )
            .child(
                div()
                    .pt_2p5()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .id("desktop-vsync")
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let enabled = !this.ui.settings.desktop_vsync;
                                this.ui.settings.desktop_vsync = enabled;
                                this.core
                                    .mutate_settings(|settings| settings.desktop_vsync = enabled);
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
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::text_primary())
                                            .child("VSync · Синхронизация с монитором"),
                                    )
                                    .child(
                                        div()
                                            .px_2()
                                            .py(px(1.))
                                            .rounded_full()
                                            .bg(if s.desktop_vsync {
                                                theme::with_alpha(surf.accent, 0.16)
                                            } else {
                                                theme::bg_chip()
                                            })
                                            .text_size(px(10.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(if s.desktop_vsync {
                                                surf.accent
                                            } else {
                                                theme::text_muted()
                                            })
                                            .child(hz_badge),
                                    ),
                            )
                            .child(compact_toggle("desktop-vsync-toggle", s.desktop_vsync)),
                    )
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
                                    .child("Лимит FPS"),
                            )
                            .child(div().flex_1().min_w(px(200.)).child(fps_seg)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child("VSync всегда в приоритете. Лимит ниже герцовки экрана сохраняется."),
                    ),
            )
            .child(
                div()
                    .pt_2()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child(panel_info),
                    )
                    .child(
                        div()
                            .id("reset_panels")
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(surf.accent)
                            .hover(|st| st.text_color(theme::accent_gold_hover()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let mode = this.layout_mode();
                                this.sidebar_width =
                                    if mode == noctune_cache::LayoutMode::LiquidGlass {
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
                            }))
                            .child("Сбросить ширину"),
                    ),
            )
    }

    fn render_overlay_tiles_column(
        &self,
        surf: SettingsSurface,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let s = &self.ui.settings;
        let yt = &s.yt_music;

        // 1. YT Transport meta
        let yt_route = if !yt.proxy_url.trim().is_empty() {
            "Прокси".to_string()
        } else {
            match &self.ui.yt_transport_status {
                YtTransportStatus::Socks5 { .. } => "SOCKS5".to_string(),
                YtTransportStatus::HttpProxy { .. } => "HTTP-прокси".to_string(),
                YtTransportStatus::LanGateway { device_name, .. } => {
                    format!("Шлюз {device_name}")
                }
                YtTransportStatus::Direct => "Напрямую".to_string(),
                YtTransportStatus::Unavailable { .. } => "Недоступен".to_string(),
            }
        };
        let yt_dlp_lbl = if yt.effective_yt_dlp_fallback() {
            "yt-dlp активен"
        } else {
            "yt-dlp выкл"
        };
        let yt_meta = format!(
            "{yt_route} · Порт шлюза {} · {yt_dlp_lbl}",
            yt.lan_gateway_port
        );

        // 2. Connect meta
        let c = &self.ui.connect;
        let trusted_n = c.trusted_devices.len();
        let dev_word = theme::plural_ru(trusted_n as i64, "устройство", "устройства", "устройств");
        let connect_meta = if !c.enabled {
            "Выключен · Нажми, чтобы подключить".to_string()
        } else if let Some(ref room) = c.room_id {
            let short_room: String = room.chars().take(8).collect();
            format!("Комната {short_room} · {trusted_n} {dev_word} · QR и код")
        } else {
            format!("{} · {trusted_n} {dev_word} · QR и код", c.status_text)
        };

        // 3. Cloud Sync meta
        let st = &self.ui.cloud_sync;
        let sync_when = st
            .last_sync_ts
            .and_then(|ts| chrono::DateTime::from_timestamp(ts, 0))
            .map(|dt| {
                dt.with_timezone(&chrono::Local)
                    .format("%d.%m %H:%M")
                    .to_string()
            });
        let sync_meta = if self.sync_backend == CloudSyncBackend::Disabled {
            "Выключена · WebDAV или E2E по ключу".to_string()
        } else {
            let mut parts = vec![self.sync_backend.label().to_string()];
            if !st.last_summary.trim().is_empty() {
                parts.push(st.last_summary.clone());
            }
            if let Some(when) = sync_when {
                parts.push(when);
            }
            parts.join(" · ")
        };

        // 4. Seasonal meta
        let active_seasonal = count_active_seasonal_effects(
            s.holiday_lights,
            s.snow_effect,
            s.holiday_tree,
            s.holiday_cat_repairs,
        );
        let seasonal_meta = format!("15 дек — 15 янв · {active_seasonal} вкл");

        // 5. OBS & Discord meta
        let rpc_lbl = if s.discord_rpc_enabled { "вкл" } else { "выкл" };
        let obs_lbl = if s.stream_widget_enabled { "вкл" } else { "выкл" };
        let obs_meta = format!("RPC {rpc_lbl} · OBS {obs_lbl}");

        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text_muted())
                    .child("Оверлеи и глубокие настройки"),
            )
            .child(surf.overlay_tile(
                "set_ov_tile_yt",
                Icon::Link,
                surf.accent,
                "Транспорт и Прокси YouTube",
                yt_meta,
                Box::new(cx.listener(|this, _, _, cx| {
                    this.settings_overlay = Some(SettingsOverlay::YouTubeTransport);
                    cx.notify();
                })),
            ))
            .child(surf.overlay_tile(
                "set_ov_tile_connect",
                Icon::Devices,
                theme::badge_green(),
                "Connect и Сопряжение устройств",
                connect_meta,
                Box::new(cx.listener(|this, _, _, cx| {
                    this.open_connect_pair_overlay(cx);
                })),
            ))
            .child(surf.overlay_tile(
                "set_ov_tile_sync",
                Icon::Refresh,
                rgb(0x6366f1).into(),
                "Облачная синхронизация E2E",
                sync_meta,
                Box::new(cx.listener(|this, _, _, cx| {
                    this.settings_tab = SettingsTab::ConnectSync;
                    this.center_scroll.reset();
                    cx.notify();
                })),
            ))
            .child(
                div()
                    .grid()
                    .grid_cols(2)
                    .gap_2p5()
                    .child(surf.overlay_tile(
                        "set_ov_tile_seasonal",
                        Icon::Sparkles,
                        rgb(0xf59e0b).into(),
                        "Сезонка",
                        seasonal_meta,
                        Box::new(cx.listener(|this, _, _, cx| {
                            this.settings_overlay = Some(SettingsOverlay::Seasonal);
                            cx.notify();
                        })),
                    ))
                    .child(surf.overlay_tile(
                        "set_ov_tile_obs",
                        Icon::Visualizer,
                        rgb(0x38bdf8).into(),
                        "OBS и Discord",
                        obs_meta,
                        Box::new(cx.listener(|this, _, _, cx| {
                            this.settings_overlay = Some(SettingsOverlay::ObsWidget);
                            cx.notify();
                        })),
                    )),
            )
    }

    // ─────────────────────────── Tab 1: YouTube Music ───────────────────────────

    fn render_settings_tab_youtube(
        &self,
        surf: SettingsSurface,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mode = self.provider_mode();
        if mode.is_yandex_only() {
            return surf
                .card()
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
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(self.action_chip(
                                    "set_yt_off_open_transport",
                                    "Транспорт и прокси",
                                    cx.listener(|this, _, _, cx| {
                                        this.settings_overlay =
                                            Some(SettingsOverlay::YouTubeTransport);
                                        cx.notify();
                                    }),
                                ))
                                .child(
                                    div()
                                        .id("set_yt_enable_hybrid_btn")
                                        .px_4()
                                        .py_2()
                                        .rounded_full()
                                        .bg(surf.accent)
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
                                ),
                        ),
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
            surf.accent
        } else {
            match &self.ui.yt_transport_status {
                YtTransportStatus::Socks5 { .. } | YtTransportStatus::HttpProxy { .. } => {
                    theme::badge_green()
                }
                YtTransportStatus::LanGateway { .. } => surf.accent,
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
        let auth_meta_line = if auth_configured {
            let tier = if yt_is_premium {
                "YouTube Premium · 256 кбит/с"
            } else {
                "Авторизован"
            };
            if yt_handle.is_empty() {
                tier.to_string()
            } else {
                format!("{yt_handle} · {tier}")
            }
        } else {
            "Гостевой режим — поиск и стриминг без входа".to_string()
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
        let cookie_placeholder =
            "Вставь Copy as cURL, заголовки, cookies.txt или код noctune-ytauth://...";

        let initial = yt_display_name
            .chars()
            .next()
            .unwrap_or('Y')
            .to_uppercase()
            .to_string();

        let transport_btn = div()
            .id("set_yt_open_transport_sheet")
            .px_3()
            .py_1p5()
            .rounded_full()
            .bg(theme::with_alpha(status_color, 0.14))
            .border_1()
            .border_color(theme::with_alpha(status_color, 0.36))
            .hover(|st| st.bg(theme::with_alpha(status_color, 0.24)))
            .cursor_pointer()
            .flex()
            .items_center()
            .gap_1p5()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(status_color)
            .whitespace_nowrap()
            .on_click(cx.listener(|this, _, _, cx| {
                this.settings_overlay = Some(SettingsOverlay::YouTubeTransport);
                cx.notify();
            }))
            .child(icon(Icon::Link, 12.0, status_color))
            .child(format!("Транспорт и прокси · {status_text}"))
            .child(icon(Icon::Forward, 11.0, status_color));

        // Card 1: YT Account
        let account_card = surf
            .card()
            .child(
                div()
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
                                self.cover_img(Some(url.clone()), 40.0, 20.0)
                                    .into_any_element()
                            } else {
                                div()
                                    .size(px(40.))
                                    .rounded_full()
                                    .bg(theme::with_alpha(
                                        if auth_configured {
                                            theme::badge_green()
                                        } else {
                                            surf.accent
                                        },
                                        0.20,
                                    ))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(if auth_configured {
                                        theme::badge_green()
                                    } else {
                                        surf.accent
                                    })
                                    .child(initial)
                                    .into_any_element()
                            })
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::text_primary())
                                            .truncate()
                                            .child(yt_display_name),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_secondary())
                                            .truncate()
                                            .child(auth_meta_line),
                                    ),
                            ),
                    )
                    .child(transport_btn),
            )
            .when(auth_configured, |section| {
                let qr_uri_copy = yt_qr_uri.clone();
                section
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .id("set_yt_import_lib")
                                    .px_3p5()
                                    .py_1p5()
                                    .rounded_full()
                                    .bg(theme::text_primary())
                                    .hover(|st| st.opacity(0.88))
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::bg_outer())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.yt_import_personal_library(cx);
                                    }))
                                    .child(if self.yt_library_sync_busy {
                                        "Загружаю…"
                                    } else {
                                        "Медиатека"
                                    }),
                            )
                            .child(self.action_chip(
                                "set_yt_import_playlist_btn",
                                "Импорт плейлиста",
                                cx.listener(|this, _, _, cx| {
                                    this.open_yt_playlist_import(cx);
                                }),
                            ))
                            .when(yt_qr_uri.is_some(), |row| {
                                row.child(self.action_chip(
                                    "set_yt_auth_qr_btn",
                                    if self.yt_auth_show_qr {
                                        "Скрыть QR"
                                    } else {
                                        "QR входа"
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
                                    .hover(|st| {
                                        st.bg(if self.confirm_yt_logout {
                                            theme::danger_red()
                                        } else {
                                            rgba(0xff4d4f2c).into()
                                        })
                                    })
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
                    )
                    .when_some(yt_qr_matrix, |panel, (side, modules)| {
                        let uri_for_copy = qr_uri_copy.unwrap_or_default();
                        panel.child(
                            div()
                                .p_3()
                                .rounded(px(10.))
                                .bg(surf.track_bg)
                                .border_1()
                                .border_color(surf.track_border)
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_4()
                                .child(
                                    div()
                                        .w(px(176.))
                                        .h(px(176.))
                                        .p(px(10.))
                                        .rounded(px(10.))
                                        .bg(rgb(0xffffff))
                                        .flex_shrink_0()
                                        .child(super::auth::render_qr_canvas(
                                            side,
                                            Arc::new(modules),
                                        )),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(180.))
                                        .flex()
                                        .flex_col()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(theme::text_primary())
                                                .child("Вход в YouTube Music на телефоне"),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::text_secondary())
                                                .child("Открой на iPhone / Android: Настройки → YouTube Music → Аккаунт → «Войти по QR с ПК». Сессия передаётся напрямую по QR."),
                                        )
                                        .child(div().mt_1().flex().child(self.action_chip(
                                            "set_yt_copy_qr_uri",
                                            "Копировать код переноса",
                                            cx.listener(move |this, _, _, cx| {
                                                cx.write_to_clipboard(
                                                    gpui::ClipboardItem::new_string(
                                                        uri_for_copy.clone(),
                                                    ),
                                                );
                                                this.show_toast("Код переноса YouTube скопирован");
                                                cx.notify();
                                            }),
                                        ))),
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
                            .py_1p5()
                            .rounded_full()
                            .bg(surf.accent)
                            .hover(|st| st.bg(theme::accent_gold_hover()))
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
                    let chip_id = SharedString::from(format!("set_yt_login_browser_{kind:?}"));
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
                            .hover(|st| st.bg(theme::bg_chip_hover()))
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_primary())
                            .whitespace_nowrap()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.yt_login_from_browser(Some(kind), cx);
                            }))
                            .child(chip_lbl),
                    );
                }
                browser_row = browser_row
                    .child(self.action_chip(
                        "set_yt_import_playlist_guest",
                        "Импорт плейлиста",
                        cx.listener(|this, _, _, cx| {
                            this.open_yt_playlist_import(cx);
                        }),
                    ))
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
                col.child(div().text_xs().text_color(theme::badge_green()).child(msg))
            })
            .when_some(self.yt_auth_error.clone(), |col, err| {
                col.child(div().text_xs().text_color(theme::danger_red()).child(err))
            });

        // Card 2: Hybrid controls
        let mix_pct = yt.super_wave_yt_percent.min(100);
        let mut mix_seg = surf.seg_track();
        for pct in [0u8, 15, 25, 50, 75, 100] {
            let active = mix_pct == pct;
            mix_seg = mix_seg.child(self.render_seg_btn(
                SharedString::from(format!("yt_mix_p_{pct}")),
                format!("{pct}%"),
                active,
                true,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.ui.settings.yt_music.super_wave_yt_percent = pct;
                    this.core.set_yt_super_wave_percent(pct);
                    cx.notify();
                })),
            ));
        }

        let hybrid_card = if mode.is_hybrid() {
            surf.card()
                .child(self.render_toggle_row(
                    "set_yt_enabled",
                    "set_yt_enabled_tog",
                    "Включить YouTube Music",
                    "Гибридный режим: Яндекс Музыка + YouTube Music в одном каталоге",
                    enabled,
                    Box::new(cx.listener(|this, _, _, cx| {
                        let next_mode = if this.ui.settings.yt_music.enabled {
                            MusicProviderMode::YandexOnly
                        } else {
                            MusicProviderMode::Hybrid
                        };
                        this.set_provider_mode(next_mode, cx);
                    })),
                ))
                .child(self.render_toggle_row(
                    "set_yt_auto_fallback",
                    "set_yt_auto_fallback_tog",
                    "Авто-замена недоступных",
                    "Снятые треки ЯМ автоматически играют с YouTube Music",
                    yt.auto_fallback,
                    Box::new(cx.listener(|this, _, _, cx| {
                        let next = !this.ui.settings.yt_music.auto_fallback;
                        this.ui.settings.yt_music.auto_fallback = next;
                        this.core.set_yt_auto_fallback(next);
                        cx.notify();
                    })),
                ))
                .child(self.render_toggle_row(
                    "set_yt_auto_uncensor",
                    "set_yt_auto_uncensor_tog",
                    "Авто-анцензор (YT Uncut)",
                    "Зацензуренные треки Яндекса заменяются чистым оригиналом с YouTube",
                    yt.auto_uncensor,
                    Box::new(cx.listener(|this, _, _, cx| {
                        let next = !this.ui.settings.yt_music.auto_uncensor;
                        this.ui.settings.yt_music.auto_uncensor = next;
                        this.core.set_yt_auto_uncensor(next);
                        cx.notify();
                    })),
                ))
                .child(self.render_toggle_row(
                    "set_yt_unified_search",
                    "set_yt_unified_search_tog",
                    "Объединённый поиск",
                    "Одновременный поиск по ЯМ и YT с дедупликацией и переключением источника",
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
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text_primary())
                                        .child("Super-Wave: доля YouTube Music"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(surf.accent)
                                        .child(format!("{mix_pct}%")),
                                ),
                        )
                        .child(mix_seg)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(bar_slider(
                                    "yt_wave_mix_sl",
                                    mix_pct as f32 / 100.0,
                                    18.0,
                                    surf.accent,
                                    theme::bg_chip(),
                                    Some(220.0),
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
                )
        } else {
            surf.card().child(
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
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::text_primary())
                                    .child("Режим «Только YouTube Music»"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_muted())
                                    .child("Поиск, Волна и медиатека работают напрямую через YouTube Music без аккаунта Яндекса"),
                            ),
                    )
                    .child(self.action_chip(
                        "set_yt_only_to_hybrid",
                        "Включить ЯМ + YT",
                        cx.listener(|this, _, _, cx| {
                            this.set_provider_mode(MusicProviderMode::Hybrid, cx);
                        }),
                    )),
            )
        };

        // Card 3: E2E YT auth sync
        let e2e_sub = if self.core.cloud_sync_config().is_configured() {
            "Шифруется локально (HKDF-SHA256 + ChaCha20-Poly1305) — релеи не имеют ключа"
        } else {
            "Включи Облачную синхронизацию в «Connect и Синк», чтобы другие устройства подхватывали вход без QR"
        };
        let e2e_card = surf
            .card()
            .child(self.render_toggle_row(
                "set_yt_sync_auth_row",
                "set_yt_sync_auth_tog",
                "E2E-синк входа YouTube Music",
                e2e_sub,
                self.sync_yt_auth,
                Box::new(cx.listener(|this, _, _, cx| {
                    this.toggle_sync_yt_auth(cx);
                })),
            ))
            .child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("Вход подхватывает активную сессию music.youtube.com из твоего браузера (Zen, Firefox, Brave, Chrome и др.). Нужен для личных плейлистов, лайков и 256 кбит/с Premium."),
            );

        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(account_card)
            .child(hybrid_card)
            .child(e2e_card)
    }

    // ─────────────────────────── Tab 2: Connect и Синк ───────────────────────────

    fn render_settings_tab_connect_sync(
        &self,
        surf: SettingsSurface,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(self.render_connect_settings_card(cx))
            .child(self.render_cloud_sync_card(surf, cx))
    }

    // ─────────────────────────── Tab 3: Интеграции ───────────────────────────

    fn render_settings_tab_integrations(
        &self,
        surf: SettingsSurface,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let s = &self.ui.settings;
        let is_yt_only = self.is_youtube_only();
        let wide = self.center_w() >= self.s(860.0);

        // Left 1: Discord Rich Presence
        let discord_card = surf
            .card()
            .child(self.render_toggle_row(
                "set_discord",
                "set_rpc_tog",
                "Discord Rich Presence",
                "Отображать текущий трек и исполнителя в профиле Discord",
                s.discord_rpc_enabled,
                Box::new(cx.listener(|this, _, _, cx| {
                    let next = !this.ui.settings.discord_rpc_enabled;
                    this.core.set_discord_rpc_enabled(next);
                    this.ui.settings.discord_rpc_enabled = next;
                    cx.notify();
                })),
            ))
            .child(
                div()
                    .pt_2()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x_5()
                    .gap_y_2()
                    .when(!s.discord_rpc_enabled, |d| d.opacity(0.45))
                    .child(self.discord_option(
                        "rpc_cover",
                        "Обложка",
                        |st| &mut st.discord_show_cover,
                        s.discord_show_cover,
                        cx,
                    ))
                    .child(self.discord_option(
                        "rpc_time",
                        "Время трека",
                        |st| &mut st.discord_show_time,
                        s.discord_show_time,
                        cx,
                    ))
                    .child(self.discord_option(
                        "rpc_pause",
                        "На паузе",
                        |st| &mut st.discord_show_paused,
                        s.discord_show_paused,
                        cx,
                    )),
            );

        // Left 2: Cache & Storage compact card
        let (cov_mb, off_mb, total_bytes) = self.cache_usage.map_or((0.0, 0.0, 0u64), |(c, o)| {
            (
                c as f64 / 1_048_576.0,
                o as f64 / 1_048_576.0,
                c.saturating_add(o),
            )
        });
        let total_mb = cov_mb + off_mb;
        let ratio = cache_fill_ratio(total_bytes, s.max_cache_mb);
        let clear_covers_fn = self.trigger_clear_covers(cx);
        let clear_offline_fn = self.trigger_clear_offline(cx);
        let debug_report_fn = self.trigger_copy_debug_report(cx);

        let cache_card = surf
            .card()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text_primary())
                            .child("Кэш и хранилище"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text_primary())
                            .child(if self.cache_usage.is_some() {
                                format!("{total_mb:.1} МБ")
                            } else {
                                "…".to_string()
                            }),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .h(px(6.))
                    .rounded_full()
                    .bg(surf.track_bg)
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .w(relative(ratio.max(if total_bytes > 0 { 0.03 } else { 0.0 })))
                            .rounded_full()
                            .bg(surf.accent),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child(if self.cache_usage.is_some() {
                        format!(
                            "Обложки {cov_mb:.1} МБ  ·  Офлайн {off_mb:.1} МБ  ·  Лимит {} МБ",
                            s.max_cache_mb
                        )
                    } else {
                        "Подсчёт размера кеша…".to_string()
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(self.action_chip(
                        "int_clear_cov",
                        "Очистить обложки",
                        move |ev, win, app| clear_covers_fn(ev, win, app),
                    ))
                    .child(
                        div()
                            .id("int_clear_offline")
                            .px_3()
                            .py_1()
                            .rounded_full()
                            .bg(if self.confirm_clear_offline {
                                theme::danger_red()
                            } else {
                                theme::bg_chip()
                            })
                            .hover(|st| {
                                st.bg(if self.confirm_clear_offline {
                                    theme::danger_red()
                                } else {
                                    theme::bg_chip_hover()
                                })
                            })
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::white())
                            .whitespace_nowrap()
                            .on_click(move |ev, win, app| clear_offline_fn(ev, win, app))
                            .child(if self.confirm_clear_offline {
                                "Точно очистить?"
                            } else {
                                "Очистить офлайн"
                            }),
                    )
                    .child(self.action_chip(
                        "int_debug_report",
                        "Дебаг-отчёт",
                        move |ev, win, app| debug_report_fn(ev, win, app),
                    )),
            );

        // Left 3: System & Ynison
        let show_sys_ynison =
            !is_yt_only || cfg!(target_os = "windows") || cfg!(target_os = "macos");
        let sys_ynison_card = show_sys_ynison.then(|| {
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
                    "Устройств: {} · Активное: {} · Трек: {}",
                    y.device_count,
                    y.active_device_name.as_deref().unwrap_or("нет"),
                    y.current_track_id
                        .as_deref()
                        .map(resolve_ynison_track)
                        .unwrap_or_else(|| "—".into())
                ),
                None => "Нажми «Проверить», чтобы увидеть активные устройства".into(),
            };

            surf.card()
                .child(
                    div()
                        .text_base()
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::text_primary())
                        .child(if is_yt_only {
                            "Система"
                        } else {
                            "Система и Ynison"
                        }),
                )
                .when(cfg!(target_os = "windows"), |d| {
                    d.child(self.render_toggle_row(
                        "set_tray",
                        "set_tray_tog",
                        "Скрывать в трей при закрытии окна",
                        "Оставляет Noctune работать в фоне в области уведомлений Windows",
                        s.minimize_to_tray,
                        Box::new(cx.listener(|this, _, _, cx| {
                            let next = !this.ui.settings.minimize_to_tray;
                            this.core.set_minimize_to_tray(next);
                            this.ui.settings.minimize_to_tray = next;
                            cx.notify();
                        })),
                    ))
                })
                .when(cfg!(target_os = "macos"), |d| {
                    d.child(self.render_toggle_row(
                        "set_macos_bar",
                        "set_mac_tog",
                        "Виджет плеера в строке меню (macOS)",
                        "Обложка, название, артист и кнопки в правом углу Menu Bar",
                        s.macos_menubar_widget,
                        Box::new(cx.listener(|this, _, _, cx| {
                            let next = !this.ui.settings.macos_menubar_widget;
                            this.core.set_macos_menubar_widget(next);
                            this.ui.settings.macos_menubar_widget = next;
                            cx.notify();
                        })),
                    ))
                })
                .when(!is_yt_only, |d| {
                    d.child(self.render_toggle_row(
                        "set_yn",
                        "set_yn_tog",
                        "Проверка активных устройств Яндекса (Ynison)",
                        "Показывает, на каком устройстве сейчас открыта Яндекс Музыка",
                        s.ynison_enabled,
                        Box::new(cx.listener(|this, _, _, cx| {
                            let next = !this.ui.settings.ynison_enabled;
                            this.core.set_ynison_enabled(next);
                            this.ui.settings.ynison_enabled = next;
                            if next {
                                let c = this.core.clone();
                                this.rt.spawn(async move { c.refresh_ynison(true).await });
                            }
                            cx.notify();
                        })),
                    ))
                    .when(s.ynison_enabled, |d| {
                        d.child(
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
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .child(ynison_info),
                                )
                                .child(self.action_chip(
                                    "yn_sync_now",
                                    "Проверить",
                                    cx.listener(|this, _, _, cx| {
                                        this.show_toast("Проверяю активные устройства…");
                                        let c = this.core.clone();
                                        this.rt.spawn(async move { c.refresh_ynison(true).await });
                                        cx.notify();
                                    }),
                                )),
                        )
                    })
                })
        });

        let left_col = div()
            .flex()
            .flex_col()
            .gap_4()
            .when(wide, |d| d.flex_1().min_w_0())
            .child(discord_card)
            .child(cache_card)
            .when_some(sys_ynison_card, |d, card| d.child(card));

        let right_col = div()
            .flex()
            .flex_col()
            .gap_4()
            .when(wide, |d| d.flex_1().min_w_0())
            .child(self.render_obs_widget_card(false, surf, cx))
            .child(self.render_seasonal_card(false, surf, cx));

        div()
            .flex()
            .when(wide, |d| d.flex_row().items_start().gap_4())
            .when(!wide, |d| d.flex_col().gap_4())
            .child(left_col)
            .child(right_col)
    }

    fn render_obs_widget_card(
        &self,
        in_overlay: bool,
        surf: SettingsSurface,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let s = &self.ui.settings;
        let id_pfx = if in_overlay { "ov_obs" } else { "tab_obs" };
        let url = crate::stream_widget::url();
        let (title, artist, cover_url) = match &self.ui.current_track {
            Some(tr) => (
                tr.display_title(),
                tr.artist_names(),
                tr.cover_url(200),
            ),
            None => (
                "Нет активного трека".to_string(),
                "Включи музыку в Noctune".to_string(),
                None,
            ),
        };
        let dur = self.ui.duration_secs.max(0.0);
        let prog = if dur > 0.5 {
            (self.live_pos_secs / dur).clamp(0.0, 1.0) as f32
        } else {
            0.35
        };

        let preview = div()
            .w_full()
            .max_w(px(360.))
            .h(px(92.))
            .px_3p5()
            .py_3()
            .rounded(px(12.))
            .bg(surf.track_bg)
            .border_1()
            .border_color(surf.track_border)
            .flex()
            .items_center()
            .gap_3()
            .when(s.stream_widget_show_cover, |d| {
                d.child(if cover_url.is_some() {
                    self.cover_img(cover_url, 56.0, 9.0).into_any_element()
                } else {
                    div()
                        .size(px(56.))
                        .flex_shrink_0()
                        .rounded(px(9.))
                        .bg(linear_gradient(
                            135.0,
                            linear_color_stop(surf.accent, 0.0),
                            linear_color_stop(theme::accent_secondary(), 1.0),
                        ))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(Icon::Note, 22.0, theme::text_on_accent()))
                        .into_any_element()
                })
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text_primary())
                            .child(title),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child(artist),
                    )
                    .when(s.stream_widget_show_progress, |col| {
                        col.child(
                            div()
                                .mt_1()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .h(px(4.))
                                        .rounded_full()
                                        .bg(theme::bg_chip())
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .h_full()
                                                .w(relative(prog))
                                                .rounded_full()
                                                .bg(surf.accent),
                                        ),
                                )
                                .when(dur > 0.5, |row| {
                                    row.child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(theme::text_muted())
                                            .whitespace_nowrap()
                                            .child(format!(
                                                "{} / {}",
                                                theme::format_mmss(self.live_pos_secs),
                                                theme::format_mmss(dur)
                                            )),
                                    )
                                }),
                        )
                    }),
            );

        let inner = div()
            .flex()
            .flex_col()
            .gap_3p5()
            .child(
                div()
                    .id(SharedString::from(format!("{id_pfx}_master")))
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
                                    .text_color(theme::text_primary())
                                    .child("Виджет для OBS"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_muted())
                                    .child("Источник «Браузер» 360 × 120 · только localhost"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .child(macos_toggle(
                                SharedString::from(format!("{id_pfx}_master_tog")),
                                s.stream_widget_enabled,
                            ))
                            .when(in_overlay, |d| {
                                d.child(self.render_overlay_close_btn("ov_obs_close", cx))
                            }),
                    ),
            )
            .child(div().flex().justify_center().child(preview))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px_3()
                            .py_2()
                            .rounded(px(9.))
                            .bg(surf.track_bg)
                            .border_1()
                            .border_color(surf.track_border)
                            .truncate()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child(url.clone()),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("{id_pfx}_copy_url")))
                            .px_3p5()
                            .py_2()
                            .rounded(px(9.))
                            .bg(theme::text_primary())
                            .hover(|st| st.opacity(0.88))
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::bg_outer())
                            .whitespace_nowrap()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(url.clone()));
                                this.show_toast("Ссылка для OBS скопирована");
                                cx.notify();
                            }))
                            .child("Скопировать"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x_5()
                    .gap_y_2()
                    .child(
                        div()
                            .id(SharedString::from(format!("{id_pfx}_show_cover")))
                            .flex()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let enabled = !this.ui.settings.stream_widget_show_cover;
                                this.ui.settings.stream_widget_show_cover = enabled;
                                this.core.mutate_settings(|settings| {
                                    settings.stream_widget_show_cover = enabled
                                });
                                cx.notify();
                            }))
                            .child(compact_toggle(
                                SharedString::from(format!("{id_pfx}_show_cover_tog")),
                                s.stream_widget_show_cover,
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text_secondary())
                                    .child("Обложка"),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("{id_pfx}_show_prog")))
                            .flex()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let enabled = !this.ui.settings.stream_widget_show_progress;
                                this.ui.settings.stream_widget_show_progress = enabled;
                                this.core.mutate_settings(|settings| {
                                    settings.stream_widget_show_progress = enabled
                                });
                                cx.notify();
                            }))
                            .child(compact_toggle(
                                SharedString::from(format!("{id_pfx}_show_prog_tog")),
                                s.stream_widget_show_progress,
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text_secondary())
                                    .child("Прогресс"),
                            ),
                    ),
            );

        if in_overlay {
            inner
        } else {
            surf.card().child(inner)
        }
    }

    fn render_seasonal_card(
        &self,
        in_overlay: bool,
        surf: SettingsSurface,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let s = &self.ui.settings;
        let id_pfx = if in_overlay { "ov_seas" } else { "tab_seas" };
        let in_holiday_season =
            noctune_cache::AppSettings::is_holiday_event(chrono::Local::now().date_naive());

        let seas_tile = |suffix: &'static str,
                         label: &'static str,
                         checked: bool,
                         dimmed: bool,
                         on_click: SettingsClickFn| {
            div()
                .id(SharedString::from(format!("{id_pfx}_{suffix}")))
                .px_3()
                .py_2p5()
                .rounded(px(10.))
                .bg(surf.track_bg)
                .border_1()
                .border_color(surf.track_border)
                .hover(|st| st.bg(theme::bg_chip_hover()))
                .when(dimmed, |d| d.opacity(0.5))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap_2p5()
                .on_click(move |ev, win, app| on_click(ev, win, app))
                .child(compact_toggle(
                    SharedString::from(format!("{id_pfx}_{suffix}_tog")),
                    checked,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_primary())
                        .child(label),
                )
        };

        use noctune_cache::settings::CatCoat::*;
        let coats = [
            (Ginger, "Рыжий", 0xf49a48),
            (Grey, "Серый", 0x9caec9),
            (White, "Белый", 0xfaf5eb),
            (Black, "Чёрный", 0x383748),
            (Random, "Случайный", 0x91e4cd),
        ];

        let inner = div()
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
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text_primary())
                            .child("Сезонное оформление"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_muted())
                                    .child("15 дек — 15 янв"),
                            )
                            .when(!in_holiday_season, |d| {
                                d.child(
                                    div()
                                        .px_2()
                                        .py(px(1.))
                                        .rounded_full()
                                        .bg(theme::bg_chip())
                                        .text_size(px(10.0))
                                        .text_color(theme::text_muted())
                                        .child("вне сезона"),
                                )
                            })
                            .when(in_overlay, |d| {
                                d.child(self.render_overlay_close_btn("ov_seas_close", cx))
                            }),
                    ),
            )
            .child(
                div()
                    .grid()
                    .grid_cols(2)
                    .gap_2()
                    .child(seas_tile(
                        "lights",
                        "Гирлянда в бит",
                        s.holiday_lights,
                        false,
                        Box::new(cx.listener(|this, _, _, cx| {
                            let enabled = !this.ui.settings.holiday_lights;
                            this.ui.settings.holiday_lights = enabled;
                            this.core
                                .mutate_settings(|settings| settings.holiday_lights = enabled);
                            this.refresh_holiday_event();
                            cx.notify();
                        })),
                    ))
                    .child(seas_tile(
                        "snow",
                        "Снегопад на фоне",
                        s.snow_effect,
                        false,
                        Box::new(cx.listener(|this, _, _, cx| {
                            let enabled = !this.ui.settings.snow_effect;
                            this.ui.settings.snow_effect = enabled;
                            this.core
                                .mutate_settings(|settings| settings.snow_effect = enabled);
                            this.refresh_holiday_event();
                            cx.notify();
                        })),
                    ))
                    .child(seas_tile(
                        "tree",
                        "Праздничная ёлка",
                        s.holiday_tree,
                        false,
                        Box::new(cx.listener(|this, _, _, cx| {
                            let enabled = !this.ui.settings.holiday_tree;
                            this.ui.settings.holiday_tree = enabled;
                            this.core
                                .mutate_settings(|settings| settings.holiday_tree = enabled);
                            this.refresh_holiday_event();
                            cx.notify();
                        })),
                    ))
                    .child(seas_tile(
                        "cat",
                        "Кот-помощник",
                        s.holiday_cat_repairs,
                        !s.holiday_lights,
                        Box::new(cx.listener(|this, _, _, cx| {
                            let enabled = !this.ui.settings.holiday_cat_repairs;
                            this.ui.settings.holiday_cat_repairs = enabled;
                            this.core.mutate_settings(|settings| {
                                settings.holiday_cat_repairs = enabled
                            });
                            cx.notify();
                        })),
                    )),
            )
            .child(
                div()
                    .pt_2()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .flex()
                    .flex_col()
                    .gap_2()
                    .when(!s.holiday_lights || !s.holiday_cat_repairs, |d| {
                        d.opacity(0.55)
                    })
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_secondary())
                            .child("Окрас кота-помощника"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1p5()
                            .children(coats.into_iter().enumerate().map(
                                |(i, (coat, label, swatch))| {
                                    let selected = s.holiday_cat_coat == coat;
                                    div()
                                        .id(SharedString::from(format!("{id_pfx}_coat_{i}")))
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .px_2p5()
                                        .py_1()
                                        .rounded_full()
                                        .bg(if selected {
                                            theme::bg_chip_hover()
                                        } else {
                                            theme::bg_chip()
                                        })
                                        .border_1()
                                        .border_color(if selected {
                                            surf.accent
                                        } else {
                                            rgba(0x00000000).into()
                                        })
                                        .hover(|st| st.bg(theme::bg_chip_hover()))
                                        .cursor_pointer()
                                        .text_xs()
                                        .text_color(if selected {
                                            theme::text_primary()
                                        } else {
                                            theme::text_secondary()
                                        })
                                        .child(
                                            div()
                                                .size(px(11.))
                                                .rounded_full()
                                                .bg(rgb(swatch))
                                                .border_1()
                                                .border_color(rgba(0xffffff45)),
                                        )
                                        .child(label)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.ui.settings.holiday_cat_coat = coat;
                                            this.core.mutate_settings(|settings| {
                                                settings.holiday_cat_coat = coat
                                            });
                                            cx.notify();
                                        }))
                                },
                            )),
                    ),
            );

        if in_overlay {
            inner
        } else {
            surf.card().child(inner)
        }
    }

    // ─────────────────────────── Tab 4: Система ───────────────────────────

    fn render_settings_tab_system(
        &self,
        surf: SettingsSurface,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let s = &self.ui.settings;
        let is_yt_only = self.is_youtube_only();
        let updates_y = self.settings_updates_y.clone();

        // 1. Updates card
        let updates_card = surf
            .card()
            .id("settings_updates_section")
            .relative()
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
                                    .text_color(theme::text_primary())
                                    .child(format!(
                                        "Обновления (текущая v{})",
                                        updater::CURRENT_VERSION
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child(self.update_status_msg.clone().unwrap_or_else(|| {
                                        "Проверка новых релизов Noctune".into()
                                    })),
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
                                        .bg(surf.accent)
                                        .hover(|st| st.bg(theme::accent_gold_hover()))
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
                                                "Установка {:.0}%…",
                                                self.update_progress.unwrap_or(0.0) * 100.0
                                            )
                                        } else {
                                            "Установить и перезапустить".into()
                                        }),
                                )
                            })
                            .child(self.action_chip(
                                "set_release_history",
                                "История релизов",
                                cx.listener(|this, _, _, cx| {
                                    let tag = this
                                        .available_update
                                        .as_ref()
                                        .map(|u| u.tag.clone())
                                        .unwrap_or_else(|| {
                                            format!("v{}", updater::CURRENT_VERSION)
                                        });
                                    this.load_news(tag, cx);
                                    cx.notify();
                                }),
                            ))
                            .child(self.action_chip(
                                "set_check_upd",
                                if self.update_checking {
                                    "Проверяю…"
                                } else {
                                    "Проверить обновления"
                                },
                                cx.listener(|this, _, _, cx| {
                                    if this.update_checking {
                                        return;
                                    }
                                    this.update_checking = true;
                                    this.update_status_msg =
                                        Some("Проверяю наличие обновлений…".into());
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
                        .bg(surf.track_bg)
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(frac.clamp(0.0, 1.0)))
                                .rounded_full()
                                .bg(surf.accent),
                        ),
                )
            });

        // 2. Cache & Limits card
        let (cov_mb, off_mb, total_bytes) = self.cache_usage.map_or((0.0, 0.0, 0u64), |(c, o)| {
            (
                c as f64 / 1_048_576.0,
                o as f64 / 1_048_576.0,
                c.saturating_add(o),
            )
        });
        let ratio = cache_fill_ratio(total_bytes, s.max_cache_mb);
        let clear_covers_fn = self.trigger_clear_covers(cx);
        let clear_offline_fn = self.trigger_clear_offline(cx);

        let mut limit_seg = surf.seg_track();
        for (mb, label) in [
            (256u64, "256 МБ"),
            (512, "512 МБ"),
            (1024, "1 ГБ"),
            (2048, "2 ГБ"),
            (4096, "4 ГБ"),
        ] {
            let active = s.max_cache_mb == mb;
            limit_seg = limit_seg.child(self.render_seg_btn(
                SharedString::from(format!("set_cache_lim_{mb}")),
                label,
                active,
                true,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.ui.settings.max_cache_mb = mb;
                    this.core.mutate_settings(|st| st.max_cache_mb = mb);
                    this.show_toast(format!("Лимит кэша: {label}"));
                    cx.notify();
                })),
            ));
        }

        let cache_card = surf
            .card()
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
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::text_primary())
                                    .child("Кэш и лимиты"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child(if self.cache_usage.is_some() {
                                        format!(
                                            "Обложки: {cov_mb:.1} МБ  ·  Офлайн: {off_mb:.1} МБ  ·  Лимит: {} МБ",
                                            s.max_cache_mb
                                        )
                                    } else {
                                        "Подсчёт размера кеша…".to_string()
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(self.action_chip(
                                "clear_cov",
                                "Очистить обложки",
                                move |ev, win, app| clear_covers_fn(ev, win, app),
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
                                    .hover(|st| {
                                        st.bg(if self.confirm_clear_offline {
                                            theme::danger_red()
                                        } else {
                                            theme::bg_chip_hover()
                                        })
                                    })
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::white())
                                    .whitespace_nowrap()
                                    .on_click(move |ev, win, app| clear_offline_fn(ev, win, app))
                                    .child(if self.confirm_clear_offline {
                                        "Точно очистить?"
                                    } else {
                                        "Очистить офлайн"
                                    }),
                            ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .h(px(6.))
                    .rounded_full()
                    .bg(surf.track_bg)
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .w(relative(ratio.max(if total_bytes > 0 { 0.03 } else { 0.0 })))
                            .rounded_full()
                            .bg(surf.accent),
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
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child("Лимит кэша"),
                    )
                    .child(div().flex_1().min_w(px(240.)).child(limit_seg)),
            );

        // 3. Account card
        let account_desc = if is_yt_only {
            if self.is_yt_authenticated() {
                format!("YouTube Music: {}", self.active_profile_display_label())
            } else {
                "YouTube Music (гостевой режим)".to_string()
            }
        } else if let Some(ref acc) = self.ui.account {
            let plus_str = if acc.has_active_plus() {
                "Яндекс Плюс активен"
            } else {
                "Без подписки Плюс"
            };
            format!("{} (UID {}) · {plus_str}", acc.account.login, acc.account.uid)
        } else {
            "Не авторизован".to_string()
        };

        let account_card = surf.card().child(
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
                        .items_center()
                        .gap_3()
                        .child(self.user_avatar_el(40.0))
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
                                        .text_color(theme::text_primary())
                                        .child("Аккаунт"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .truncate()
                                        .child(account_desc),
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
                                    .hover(|st| {
                                        st.bg(if self.confirm_logout {
                                            theme::danger_red()
                                        } else {
                                            rgba(0xff4d4f2c).into()
                                        })
                                    })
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
        );

        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(updates_card)
            .child(cache_card)
            .child(self.render_diagnostics_card(surf, cx))
            .child(account_card)
    }

    fn render_diagnostics_card(
        &self,
        surf: SettingsSurface,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let copy_report_fn = self.trigger_copy_debug_report(cx);
        surf.card().child(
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
                        .gap_1()
                        .child(
                            div()
                                .text_base()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::text_primary())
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
                                if self.debug_hud.is_some() {
                                    "Скрыть показатели · F8"
                                } else {
                                    "Показать FPS и нагрузку · F8"
                                },
                                cx.listener(|this, _, window, cx| {
                                    this.toggle_debug_hud(window, cx)
                                }),
                            ))
                        })
                        .child(self.action_chip(
                            "diag_github",
                            "Сообщить об ошибке на GitHub",
                            cx.listener(|this, _, _, cx| {
                                let url = format!(
                                    "https://github.com/{}/issues/new?title=%5BBug%5D%20&body=Noctune%20v{}%20%28{}%29%0A%0A%D0%A7%D1%82%D0%BE%20%D0%BF%D1%80%D0%BE%D0%B8%D0%B7%D0%BE%D1%88%D0%BB%D0%BE%0A%0A%0A%D0%9A%D0%B0%D0%BA%20%D0%BF%D0%BE%D0%B2%D1%82%D0%BE%D1%80%D0%B8%D1%82%D1%8C%0A1.%20%0A%0A%D0%9E%D0%B6%D0%B8%D0%B4%D0%B0%D0%B5%D0%BC%D1%8B%D0%B9%20%D1%80%D0%B5%D0%B7%D1%83%D0%BB%D1%8C%D1%82%D0%B0%D1%82%0A%0A%0A%D0%9E%D1%82%D1%87%D1%91%D1%82%0A%D0%9F%D0%B5%D1%80%D0%B5%D1%82%D0%B0%D1%89%D0%B8%D1%82%D0%B5%20%D0%BF%D1%80%D0%BE%D0%B2%D0%B5%D1%80%D0%B5%D0%BD%D0%BD%D1%8B%D0%B9%20%D1%84%D0%B0%D0%B9%D0%BB%20.txt%20%D1%81%D1%8E%D0%B4%D0%B0.",
                                    updater::GITHUB_REPO,
                                    updater::CURRENT_VERSION,
                                    std::env::consts::OS
                                );
                                cx.open_url(&url);
                                match this.core.save_debug_report() {
                                    Ok(report) => {
                                        #[cfg(windows)]
                                        let _ = std::process::Command::new("explorer.exe")
                                            .arg("/select,")
                                            .arg(&report.path)
                                            .spawn();
                                        #[cfg(not(windows))]
                                        if let Some(dir) = report.path.parent() {
                                            let _ = open::that_detached(dir);
                                        }
                                        this.show_toast("Проверь отчёт и перетащи его из папки в описание ошибки");
                                    }
                                    Err(e) => this.show_toast(format!(
                                        "Не удалось сохранить отчёт: {e}"
                                    )),
                                }
                                cx.notify();
                            }),
                        ))
                        .child(self.action_chip(
                            "diag_copy_report",
                            "Скопировать дебаг-отчёт",
                            move |ev, win, app| copy_report_fn(ev, win, app),
                        ))
                        .child(self.action_chip(
                            "diag_open_folder",
                            "Сохранить и открыть папку",
                            cx.listener(|this, _, _, cx| {
                                match this.core.save_debug_report() {
                                    Ok(report) => {
                                        if let Some(dir) = report.path.parent() {
                                            #[cfg(target_os = "macos")]
                                            let _ = std::process::Command::new("open")
                                                .arg(dir)
                                                .spawn();
                                            #[cfg(target_os = "windows")]
                                            let _ = std::process::Command::new("explorer")
                                                .arg(dir)
                                                .spawn();
                                            #[cfg(target_os = "linux")]
                                            let _ = std::process::Command::new("xdg-open")
                                                .arg(dir)
                                                .spawn();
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
                ),
        )
    }

    fn render_cloud_sync_card(
        &self,
        surf: SettingsSurface,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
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
                .map(|dt| {
                    dt.with_timezone(&chrono::Local)
                        .format("%d.%m %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            if when.is_empty() {
                st.last_summary.clone()
            } else {
                format!("Последний синк ({when}): {}", st.last_summary)
            }
        } else {
            "Объединяет статистику прослушиваний, теги, оценки, пресеты Волны и настройки между устройствами".to_string()
        };

        let mut backend_seg = surf.seg_track();
        for (id, mode) in [
            ("sync_mode_off", CloudSyncBackend::Disabled),
            ("sync_mode_nostr", CloudSyncBackend::Nostr),
            ("sync_mode_dav", CloudSyncBackend::WebDav),
        ] {
            let active = self.sync_backend == mode;
            backend_seg = backend_seg.child(self.render_seg_btn(
                id,
                mode.label(),
                active,
                false,
                Box::new(cx.listener(move |this, _, _, cx| {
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
                })),
            ));
        }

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

        surf.card()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text_primary())
                            .child("Облачная синхронизация E2E"),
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
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(backend_seg)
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
                                                .text_color(surf.accent)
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
                        .child("Поддерживаются Koofr, Nextcloud и любой свой WebDAV-сервер. Пароль хранится только на этом устройстве."),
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
                                        .text_color(surf.accent)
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
                                .child("Данные шифруются прямо на устройстве — без ключа их никто не прочитает."),
                        ),
                )
            })
            .when(active_backend, |d| {
                d.child(self.render_toggle_row(
                    "sync_toggle_auto",
                    "sync_auto_tog",
                    "Автосинхронизация",
                    "При запуске и автоматически после прослушиваний",
                    self.sync_auto,
                    Box::new(cx.listener(|this, _, _, cx| {
                        this.sync_auto = !this.sync_auto;
                        let cfg = this.build_cloud_sync_config();
                        let _ = this.core.save_cloud_sync_config(cfg);
                        cx.notify();
                    })),
                ))
                .child(self.render_toggle_row(
                    "sync_toggle_profile",
                    "sync_profile_tog",
                    "Синхронизировать профиль и настройки",
                    "Теги, оценки, папки, пресеты Волны и настройки интерфейса",
                    self.sync_profile,
                    Box::new(cx.listener(|this, _, _, cx| {
                        this.sync_profile = !this.sync_profile;
                        let cfg = this.build_cloud_sync_config();
                        let _ = this.core.save_cloud_sync_config(cfg);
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
                                .id("sync_save_and_run")
                                .px_4()
                                .py_2()
                                .rounded_full()
                                .bg(surf.accent)
                                .hover(|st| st.bg(theme::accent_gold_hover()))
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
                            .mt_1()
                            .p_3()
                            .rounded(px(10.))
                            .bg(surf.track_bg)
                            .border_1()
                            .border_color(surf.track_border)
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_4()
                            .child(
                                div()
                                    .w(px(176.))
                                    .h(px(176.))
                                    .p(px(10.))
                                    .rounded(px(10.))
                                    .bg(rgb(0xffffff))
                                    .flex_shrink_0()
                                    .child(super::auth::render_qr_canvas(side, Arc::new(modules))),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(180.))
                                    .flex()
                                    .flex_col()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::text_primary())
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

    // ─────────────────────────── Settings Overlays ───────────────────────────

    pub(super) fn render_settings_overlay(
        &self,
        overlay: SettingsOverlay,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let surf = SettingsSurface::from_app(self.is_liquid_glass());
        match overlay {
            SettingsOverlay::ConnectPair => self
                .render_connect_pair_overlay(surf, cx)
                .into_any_element(),
            SettingsOverlay::YouTubeTransport => self
                .render_youtube_transport_overlay(surf, cx)
                .into_any_element(),
            SettingsOverlay::ObsWidget => self
                .render_popover_sheet_overlay(
                    "obs",
                    self.render_obs_widget_card(true, surf, cx),
                    surf,
                    cx,
                )
                .into_any_element(),
            SettingsOverlay::Seasonal => self
                .render_popover_sheet_overlay(
                    "seasonal",
                    self.render_seasonal_card(true, surf, cx),
                    surf,
                    cx,
                )
                .into_any_element(),
        }
    }

    fn render_overlay_close_btn(
        &self,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .size(px(30.))
            .flex_shrink_0()
            .rounded(px(9.))
            .bg(theme::bg_chip())
            .hover(|st| st.bg(theme::bg_chip_hover()))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.settings_overlay = None;
                if matches!(
                    this.active_field,
                    ActiveField::YtProxyUrl
                        | ActiveField::YtGatewayPort
                        | ActiveField::ConnectSpakeCode
                        | ActiveField::ConnectPairUri
                ) {
                    this.active_field = ActiveField::None;
                }
                cx.notify();
            }))
            .child(icon(Icon::Close, 14.0, theme::text_secondary()))
    }

    fn render_connect_pair_overlay(
        &self,
        surf: SettingsSurface,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let c = &self.ui.connect;
        let now_ms = chrono::Utc::now().timestamp_millis();
        let spake_countdown = format_spake2_countdown(c.spake2_expires_at_ms, now_ms);
        let spake_pretty = c
            .spake2_code
            .as_deref()
            .map(format_spake2_code_pretty)
            .filter(|s| !s.is_empty());
        let pairing_uri = c.pairing_qr_uri.clone();
        let qr_matrix = pairing_uri
            .as_deref()
            .and_then(noctune_api::auth::encode_qr_matrix);
        let cloud_sync_avail =
            is_cloud_sync_available(self.sync_backend, self.ui.cloud_sync.configured);
        let sheet_w = self.s(460.0).min((self.viewport_w - 32.0).max(300.0));

        let mut tab_seg = surf.seg_track();
        for (tab, id, label) in [
            (ConnectPairTab::Qr, "ov_pair_tab_qr", "QR-код"),
            (ConnectPairTab::Code, "ov_pair_tab_code", "8-значный код"),
            (ConnectPairTab::Link, "ov_pair_tab_link", "Ссылка"),
        ] {
            let active = self.settings_connect_pair_tab == tab;
            tab_seg = tab_seg.child(self.render_seg_btn(
                id,
                label,
                active,
                true,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.settings_connect_pair_tab = tab;
                    if this.ui.connect.enabled {
                        match tab {
                            ConnectPairTab::Qr | ConnectPairTab::Link => {
                                this.core.connect_refresh_qr();
                            }
                            ConnectPairTab::Code => {
                                let now = chrono::Utc::now().timestamp_millis();
                                let alive = this
                                    .ui
                                    .connect
                                    .spake2_code
                                    .as_deref()
                                    .is_some_and(|s| !s.trim().is_empty())
                                    && format_spake2_countdown(
                                        this.ui.connect.spake2_expires_at_ms,
                                        now,
                                    )
                                    .is_some();
                                if !alive {
                                    this.core.connect_create_spake2_code();
                                }
                            }
                        }
                    }
                    cx.notify();
                })),
            ));
        }

        let tab_body: gpui::AnyElement = if !c.enabled {
            div()
                .p_5()
                .rounded(px(12.))
                .bg(surf.track_bg)
                .border_1()
                .border_color(surf.track_border)
                .flex()
                .flex_col()
                .items_center()
                .gap_3()
                .child(icon(Icon::Devices, 26.0, surf.accent))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .child("Noctune Connect выключен"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_secondary())
                        .text_center()
                        .child("Включи Connect, чтобы сгенерировать QR-код и одноразовый 8-значный SPAKE2-код."),
                )
                .child(
                    div()
                        .id("ov_pair_enable_connect")
                        .px_4()
                        .py_2()
                        .rounded_full()
                        .bg(surf.accent)
                        .hover(|st| st.bg(theme::accent_gold_hover()))
                        .cursor_pointer()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::text_on_accent())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.ui.connect.enabled = true;
                            let mut cfg = this.core.connect_config();
                            cfg.enabled = true;
                            this.core.connect_set_config(cfg);
                            this.core.connect_refresh_qr();
                            this.core.connect_create_spake2_code();
                            cx.notify();
                        }))
                        .child("Включить Noctune Connect"),
                )
                .into_any_element()
        } else {
            match self.settings_connect_pair_tab {
                ConnectPairTab::Qr => {
                    let uri_copy = pairing_uri.clone().unwrap_or_default();
                    let ttl_note = spake_countdown
                        .as_deref()
                        .map(|t| format!("Одноразовый код активен · {t}"))
                        .unwrap_or_else(|| "QR обновляется автоматически".to_string());
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_3p5()
                        .child(if let Some((side, modules)) = qr_matrix {
                            div()
                                .w(px(196.))
                                .h(px(196.))
                                .p(px(12.))
                                .rounded(px(16.))
                                .bg(rgb(0xffffff))
                                .shadow(soft_card_shadow())
                                .child(super::auth::render_qr_canvas(side, Arc::new(modules)))
                                .into_any_element()
                        } else {
                            div()
                                .w(px(196.))
                                .h(px(196.))
                                .rounded(px(16.))
                                .bg(surf.track_bg)
                                .border_1()
                                .border_color(surf.track_border)
                                .flex()
                                .items_center()
                                .justify_center()
                                .px_4()
                                .text_xs()
                                .text_color(theme::text_secondary())
                                .text_center()
                                .child("Генерирую QR-код комнаты…")
                                .into_any_element()
                        })
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .text_center()
                                        .child("Открой на телефоне Noctune → Настройки → Connect → «Сканировать QR»"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::text_muted())
                                        .child(ttl_note),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .id("ov_pair_copy_link")
                                        .flex_1()
                                        .py_2()
                                        .px_3()
                                        .rounded(px(10.))
                                        .bg(theme::bg_chip())
                                        .hover(|st| st.bg(theme::bg_chip_hover()))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .gap_1p5()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text_primary())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if uri_copy.is_empty() {
                                                this.core.connect_refresh_qr();
                                                this.show_toast("Обновляю ссылку сопряжения…");
                                            } else {
                                                cx.write_to_clipboard(
                                                    gpui::ClipboardItem::new_string(
                                                        uri_copy.clone(),
                                                    ),
                                                );
                                                this.show_toast("Ссылка сопряжения скопирована");
                                            }
                                            cx.notify();
                                        }))
                                        .child(icon(Icon::Copy, 13.0, theme::text_secondary()))
                                        .child("Копировать ссылку"),
                                )
                                .child(if cloud_sync_avail {
                                    div()
                                        .id("ov_pair_cloud_sync")
                                        .flex_1()
                                        .py_2()
                                        .px_3()
                                        .rounded(px(10.))
                                        .bg(surf.accent)
                                        .hover(|st| st.bg(theme::accent_gold_hover()))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::text_on_accent())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.core.connect_derive_from_sync();
                                            this.show_toast(
                                                "Связываю Noctune Connect с ключом Cloud Sync…",
                                            );
                                            cx.notify();
                                        }))
                                        .child("Синк с Cloud Sync")
                                        .into_any_element()
                                } else {
                                    div()
                                        .id("ov_pair_refresh_qr")
                                        .flex_1()
                                        .py_2()
                                        .px_3()
                                        .rounded(px(10.))
                                        .bg(surf.accent)
                                        .hover(|st| st.bg(theme::accent_gold_hover()))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::text_on_accent())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.core.connect_refresh_qr();
                                            this.core.connect_create_spake2_code();
                                            this.show_toast("QR и код обновлены");
                                            cx.notify();
                                        }))
                                        .child("Обновить QR и код")
                                        .into_any_element()
                                }),
                        )
                        .into_any_element()
                }
                ConnectPairTab::Code => {
                    let code_display = spake_pretty.clone().unwrap_or_else(|| "••••-••••".into());
                    let copy_code = spake_pretty.clone().unwrap_or_default();
                    let ttl_lbl = spake_countdown
                        .map(|t| format!("Действует ещё {t} · 1 попытка"))
                        .unwrap_or_else(|| "Код истёк — создай новый".into());
                    div()
                        .flex()
                        .flex_col()
                        .gap_3p5()
                        .child(
                            div()
                                .p_4()
                                .rounded(px(12.))
                                .bg(surf.track_bg)
                                .border_1()
                                .border_color(theme::with_alpha(surf.accent, 0.36))
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_2xl()
                                        .font_weight(FontWeight::EXTRA_BOLD)
                                        .text_color(surf.accent)
                                        .child(code_display),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .child(ttl_lbl),
                                )
                                .child(
                                    div()
                                        .mt_1()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(self.action_chip(
                                            "ov_pair_copy_code",
                                            "Копировать код",
                                            cx.listener(move |this, _, _, cx| {
                                                if copy_code.is_empty() {
                                                    this.core.connect_create_spake2_code();
                                                    this.show_toast("Создаю новый код…");
                                                } else {
                                                    cx.write_to_clipboard(
                                                        gpui::ClipboardItem::new_string(
                                                            copy_code.clone(),
                                                        ),
                                                    );
                                                    this.show_toast("8-значный код скопирован");
                                                }
                                                cx.notify();
                                            }),
                                        ))
                                        .child(self.action_chip(
                                            "ov_pair_regen_code",
                                            "Новый код",
                                            cx.listener(|this, _, _, cx| {
                                                this.core.connect_create_spake2_code();
                                                this.show_toast("Создаю новый 8-значный код…");
                                                cx.notify();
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
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text_secondary())
                                        .child("Ввести код с другого устройства"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(div().flex_1().min_w_0().child(
                                            self.render_input_box(
                                                "ov_pair_spake_in",
                                                ActiveField::ConnectSpakeCode,
                                                &self.connect_spake_code_input,
                                                "XXXX-XXXX",
                                                cx,
                                            ),
                                        ))
                                        .child(
                                            div()
                                                .id("ov_pair_spake_join")
                                                .px_4()
                                                .py_2()
                                                .rounded_full()
                                                .bg(surf.accent)
                                                .hover(|st| st.bg(theme::accent_gold_hover()))
                                                .cursor_pointer()
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(theme::text_on_accent())
                                                .whitespace_nowrap()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.submit_connect_spake_code(cx);
                                                }))
                                                .child("Подключиться"),
                                        ),
                                ),
                        )
                        .into_any_element()
                }
                ConnectPairTab::Link => {
                    let own_uri = pairing_uri.unwrap_or_default();
                    let own_uri_copy = own_uri.clone();
                    div()
                        .flex()
                        .flex_col()
                        .gap_3p5()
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
                                        .child("Ссылка этого устройства"),
                                )
                                .child(
                                    div()
                                        .p_2p5()
                                        .rounded(px(9.))
                                        .bg(surf.track_bg)
                                        .border_1()
                                        .border_color(surf.track_border)
                                        .truncate()
                                        .text_xs()
                                        .text_color(theme::text_muted())
                                        .child(if own_uri.is_empty() {
                                            "Генерируется ссылка сопряжения…".to_string()
                                        } else {
                                            own_uri
                                        }),
                                )
                                .child(div().flex().gap_2().child(self.action_chip(
                                    "ov_pair_link_copy_own",
                                    "Копировать ссылку",
                                    cx.listener(move |this, _, _, cx| {
                                        if own_uri_copy.is_empty() {
                                            this.core.connect_refresh_qr();
                                            this.show_toast("Обновляю ссылку сопряжения…");
                                        } else {
                                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                                own_uri_copy.clone(),
                                            ));
                                            this.show_toast("Ссылка сопряжения скопирована");
                                        }
                                        cx.notify();
                                    }),
                                ))),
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
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text_secondary())
                                        .child("Подключиться по ссылке"),
                                )
                                .child(self.render_input_box(
                                    "ov_pair_uri_in",
                                    ActiveField::ConnectPairUri,
                                    &self.connect_pair_uri_input,
                                    "noctune-connect://v2/pair?...",
                                    cx,
                                ))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .id("ov_pair_uri_join")
                                                .flex_1()
                                                .py_2()
                                                .px_4()
                                                .rounded(px(10.))
                                                .bg(surf.accent)
                                                .hover(|st| st.bg(theme::accent_gold_hover()))
                                                .cursor_pointer()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(theme::text_on_accent())
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.submit_connect_pair_uri(cx);
                                                }))
                                                .child("Подключить по ссылке"),
                                        )
                                        .child(self.action_chip(
                                            "ov_pair_uri_paste",
                                            "Из буфера",
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(txt) = cx
                                                    .read_from_clipboard()
                                                    .and_then(|c| c.text())
                                                {
                                                    this.connect_pair_uri_input =
                                                        txt.trim().to_string();
                                                    cx.notify();
                                                }
                                            }),
                                        )),
                                ),
                        )
                        .into_any_element()
                }
            }
        };

        div()
            .id("set_ov_connect_backdrop")
            .size_full()
            .bg(rgba(0x0000008c))
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.settings_overlay = None;
                cx.notify();
            }))
            .child(
                div()
                    .id("set_ov_connect_sheet")
                    .relative()
                    .w(px(sheet_w))
                    .rounded(px(20.))
                    .bg(surf.sheet_bg)
                    .border_1()
                    .border_color(surf.sheet_border)
                    .shadow(soft_card_shadow())
                    .overflow_hidden()
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    // Specular top highlight
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .right_0()
                            .h(px(1.))
                            .bg(rgba(0xffffff28)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_start()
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
                                            .text_lg()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::text_primary())
                                            .child("Подключить устройство"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_muted())
                                            .child("Прямое SPAKE2-сопряжение без хранения ключей"),
                                    ),
                            )
                            .child(self.render_overlay_close_btn("ov_pair_close", cx)),
                    )
                    .child(tab_seg)
                    .child(tab_body)
                    .child(
                        div()
                            .pt_1()
                            .text_center()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child("Esc — вернуться в Connect"),
                    ),
            )
    }

    fn render_youtube_transport_overlay(
        &self,
        surf: SettingsSurface,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let yt = &self.ui.settings.yt_music;
        let drawer_w = self.s(440.0).min((self.viewport_w - 24.0).max(300.0));

        let (pill_text, pill_color) = if self.yt_check_busy {
            ("Проверяю…".to_string(), surf.accent)
        } else if let Some(rtt) = self.yt_last_rtt_ms {
            (format!("{rtt} мс"), theme::badge_green())
        } else {
            match &self.ui.yt_transport_status {
                YtTransportStatus::Socks5 { .. } => ("SOCKS5".to_string(), theme::badge_green()),
                YtTransportStatus::HttpProxy { .. } => {
                    ("HTTP-прокси".to_string(), theme::badge_green())
                }
                YtTransportStatus::LanGateway { device_name, .. } => {
                    (format!("LAN · {device_name}"), surf.accent)
                }
                YtTransportStatus::Direct => ("Напрямую".to_string(), theme::text_secondary()),
                YtTransportStatus::Unavailable { .. } => {
                    ("Недоступен".to_string(), theme::danger_red())
                }
            }
        };

        let mut body = div()
            .flex_1()
            .min_h_0()
            .id("ov_yt_transport_scroll")
            .track_scroll(&self.modal_scroll)
            .overflow_y_scroll()
            .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                if this.modal_scroll.on_wheel(ev) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .pr_1()
                    // Proxy section
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2p5()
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
                                            .child("Прокси (SOCKS5 / HTTP)"),
                                    )
                                    .child(
                                        div()
                                            .px_2()
                                            .py(px(1.5))
                                            .rounded_full()
                                            .bg(theme::with_alpha(pill_color, 0.14))
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .size(px(6.))
                                                    .rounded_full()
                                                    .bg(pill_color),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(pill_color)
                                                    .child(pill_text),
                                            ),
                                    ),
                            )
                            .child(self.render_input_box(
                                "set_yt_proxy_in",
                                ActiveField::YtProxyUrl,
                                &self.yt_proxy_buf,
                                "socks5h://127.0.0.1:10808",
                                cx,
                            ))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("set_yt_proxy_save")
                                            .flex_1()
                                            .py_2()
                                            .px_3()
                                            .rounded(px(10.))
                                            .bg(surf.accent)
                                            .hover(|st| st.bg(theme::accent_gold_hover()))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::text_on_accent())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let val = this.yt_proxy_buf.clone();
                                                this.save_yt_proxy(val, cx);
                                            }))
                                            .child("Сохранить"),
                                    )
                                    .child(
                                        div()
                                            .id("set_yt_check_btn")
                                            .flex_1()
                                            .py_2()
                                            .px_3()
                                            .rounded(px(10.))
                                            .bg(theme::bg_chip())
                                            .hover(|st| st.bg(theme::bg_chip_hover()))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::text_primary())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.check_yt_connectivity(cx);
                                            }))
                                            .child(if self.yt_check_busy {
                                                "Проверяю…"
                                            } else {
                                                "Проверить маршрут"
                                            }),
                                    )
                                    .when(!self.yt_proxy_buf.trim().is_empty(), |row| {
                                        row.child(self.action_chip(
                                            "set_yt_proxy_clear",
                                            "Сбросить",
                                            cx.listener(|this, _, _, cx| {
                                                this.yt_proxy_buf.clear();
                                                this.save_yt_proxy(String::new(), cx);
                                            }),
                                        ))
                                    }),
                            ),
                    )
                    // LAN gateway section
                    .child({
                        let mut lan_sec = div()
                            .pt_3()
                            .border_t_1()
                            .border_color(theme::hairline())
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::text_muted())
                                    .child("LAN-шлюз для Connect"),
                            );

                        #[cfg(not(any(target_os = "android", target_os = "ios")))]
                        {
                            lan_sec = lan_sec
                                .child(self.render_toggle_row(
                                    "set_yt_lan_host",
                                    "set_yt_lan_host_tog",
                                    "Раздавать YT комнате",
                                    "Через прокси или VPN этого ПК для устройств Connect",
                                    yt.lan_gateway_host_enabled,
                                    Box::new(cx.listener(|this, _, _, cx| {
                                        let next =
                                            !this.ui.settings.yt_music.lan_gateway_host_enabled;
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
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::text_secondary())
                                                .child("Порт шлюза"),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .child(div().w(px(110.)).child(
                                                    self.render_input_box(
                                                        "set_yt_gw_port_in",
                                                        ActiveField::YtGatewayPort,
                                                        &self.yt_gateway_port_buf,
                                                        "47480",
                                                        cx,
                                                    ),
                                                ))
                                                .child(self.action_chip(
                                                    "set_yt_gw_port_save",
                                                    "Сохранить",
                                                    cx.listener(|this, _, _, cx| {
                                                        let val = this.yt_gateway_port_buf.clone();
                                                        this.save_yt_gateway_port(val, cx);
                                                    }),
                                                )),
                                        ),
                                );
                        }

                        lan_sec.child(self.render_toggle_row(
                            "set_yt_lan_client",
                            "set_yt_lan_client_tog",
                            "Использовать шлюз комнаты",
                            "Если локальный прокси не задан, идти через ПК/колонку Connect",
                            yt.use_lan_gateway,
                            Box::new(cx.listener(|this, _, _, cx| {
                                let next = !this.ui.settings.yt_music.use_lan_gateway;
                                this.ui.settings.yt_music.use_lan_gateway = next;
                                this.core.set_yt_use_lan_gateway(next);
                                cx.notify();
                            })),
                        ))
                    }),
            );

        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            body = body.child(
                div()
                    .mt_3()
                    .pt_3()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .child(self.render_toggle_row(
                        "set_yt_dlp_fallback",
                        "set_yt_dlp_fallback_tog",
                        "Резервный yt-dlp",
                        "Фолбэк, если встроенный InnerTube не отдал поток",
                        yt.effective_yt_dlp_fallback(),
                        Box::new(cx.listener(|this, _, _, cx| {
                            let next = !this.ui.settings.yt_music.effective_yt_dlp_fallback();
                            this.ui.settings.yt_music.yt_dlp_fallback = next;
                            this.ui.settings.yt_music.yt_dlp_fallback_explicit = true;
                            this.core.set_yt_dlp_fallback(next);
                            cx.notify();
                        })),
                    )),
            );
        }

        div()
            .id("set_ov_yt_backdrop")
            .size_full()
            .bg(rgba(0x00000080))
            .flex()
            .justify_end()
            .pt(px(self.top_inset()))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.settings_overlay = None;
                if matches!(
                    this.active_field,
                    ActiveField::YtProxyUrl | ActiveField::YtGatewayPort
                ) {
                    this.active_field = ActiveField::None;
                }
                cx.notify();
            }))
            .child(
                div()
                    .id("set_ov_yt_drawer")
                    .relative()
                    .w(px(drawer_w))
                    .h_full()
                    .rounded_l(px(20.))
                    .bg(surf.sheet_bg)
                    .border_l_1()
                    .border_color(surf.sheet_border)
                    .shadow(soft_card_shadow())
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_start()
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
                                            .text_lg()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::text_primary())
                                            .child("Транспорт YouTube"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_muted())
                                            .child("Яндекс Музыка всегда идёт напрямую без прокси"),
                                    ),
                            )
                            .child(self.render_overlay_close_btn("ov_yt_close", cx)),
                    )
                    .child(body)
                    .child(
                        div()
                            .pt_2()
                            .border_t_1()
                            .border_color(theme::hairline())
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child("socks5:// автоматически обновляется до socks5h:// (удалённый DNS) · Esc — закрыть"),
                    ),
            )
    }

    fn render_popover_sheet_overlay(
        &self,
        tag: &'static str,
        content: gpui::Div,
        surf: SettingsSurface,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sheet_w = self.s(526.0).min((self.viewport_w - 32.0).max(320.0));
        div()
            .id(SharedString::from(format!("set_ov_{tag}_backdrop")))
            .size_full()
            .bg(rgba(0x0000008c))
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.settings_overlay = None;
                cx.notify();
            }))
            .child(
                div()
                    .id(SharedString::from(format!("set_ov_{tag}_sheet")))
                    .relative()
                    .w(px(sheet_w))
                    .rounded(px(20.))
                    .bg(surf.sheet_bg)
                    .border_1()
                    .border_color(surf.sheet_border)
                    .shadow(soft_card_shadow())
                    .overflow_hidden()
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_3p5()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .right_0()
                            .h(px(1.))
                            .bg(rgba(0xffffff28)),
                    )
                    .child(content)
                    .child(
                        div()
                            .pt_1()
                            .text_center()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child("Esc — вернуться в Настройки"),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        bg_preset_short_label, cache_fill_ratio, count_active_seasonal_effects,
        settings_search_matches,
    };

    #[test]
    fn settings_search_matches_ru_en_and_multi_token_queries() {
        assert!(settings_search_matches(
            "",
            "VSync",
            "Монитор",
            "vsync fps"
        ));
        assert!(settings_search_matches(
            "vsync",
            "VSync и лимит FPS",
            "Синхронизация",
            "hz"
        ));
        assert!(settings_search_matches(
            "прокси socks5",
            "Транспорт YouTube",
            "SOCKS5 / HTTP",
            "прокси шлюз"
        ));
        assert!(!settings_search_matches(
            "прокси discord",
            "Транспорт YouTube",
            "SOCKS5 / HTTP",
            "прокси шлюз"
        ));
    }

    #[test]
    fn seasonal_counter_and_cache_ratio_handle_edge_cases() {
        assert_eq!(count_active_seasonal_effects(false, false, false, true), 0);
        assert_eq!(count_active_seasonal_effects(true, true, true, true), 4);
        assert_eq!(count_active_seasonal_effects(true, false, true, false), 2);

        assert_eq!(cache_fill_ratio(0, 1024), 0.0);
        assert_eq!(cache_fill_ratio(500, 0), 0.0);
        assert!((cache_fill_ratio(512 * 1_048_576, 1024) - 0.5).abs() < 1e-5);
        assert_eq!(cache_fill_ratio(9999 * 1_048_576, 1024), 1.0);
        assert_eq!(bg_preset_short_label("obsidian", "OLED Чёрный"), "OLED");
    }
}
