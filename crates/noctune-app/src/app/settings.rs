use super::NoctuneApp;
use super::settings_selection_motion::{SelectionRect, SelectionSlide};
use super::connect_ui::{
    format_spake2_code_pretty, format_spake2_countdown, is_cloud_sync_available,
};
use super::types::*;
use crate::icons::{Icon, icon};
use crate::theme::{self};
use crate::widgets::{bar_slider, compact_toggle, macos_toggle, soft_card_shadow};
use gpui::{
    AnimationExt as _, Bounds, Context, FontWeight, Hsla, MouseButton, Pixels, SharedString,
    SpringAnimation, SpringConfig, Window, canvas, div, fill, linear_color_stop, linear_gradient,
    point, prelude::*, px, relative, rgb, rgba, size,
};
use noctune_api::AudioQuality;
use noctune_cache::CloudSyncBackend;
use noctune_core::{MusicProviderMode, YtTransportStatus, updater};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

#[derive(Clone, Copy)]
struct SettingsSurface {
    is_lg: bool,
    card_bg: Hsla,
    card_border: Hsla,
    track_bg: Hsla,
    track_border: Hsla,
    accent: Hsla,
}

type SelectedChoiceBounds = Rc<RefCell<Option<(SharedString, Bounds<Pixels>)>>>;
type CachedQrMatrix = (usize, Arc<Vec<bool>>);

struct QrCacheEntry {
    uri: String,
    matrix: Option<CachedQrMatrix>,
}

struct YtQrCacheEntry {
    cookie: String,
    qr: Option<(String, Option<CachedQrMatrix>)>,
}

thread_local! {
    static YT_QR_CACHE: RefCell<Option<YtQrCacheEntry>> = const { RefCell::new(None) };
    static CONNECT_QR_CACHE: RefCell<Option<QrCacheEntry>> = const { RefCell::new(None) };
    static SYNC_QR_CACHE: RefCell<Option<QrCacheEntry>> = const { RefCell::new(None) };
}

fn cached_qr_matrix(
    cache: &'static std::thread::LocalKey<RefCell<Option<QrCacheEntry>>>,
    uri: &str,
) -> Option<CachedQrMatrix> {
    cache.with(|slot| {
        let mut slot = slot.borrow_mut();
        if let Some(entry) = slot.as_ref()
            && entry.uri == uri
        {
            return entry.matrix.clone();
        }
        let matrix = noctune_api::auth::encode_qr_matrix(uri)
            .map(|(side, modules)| (side, Arc::new(modules)));
        *slot = Some(QrCacheEntry {
            uri: uri.to_string(),
            matrix: matrix.clone(),
        });
        matrix
    })
}

fn clear_qr_cache<T>(cache: &'static std::thread::LocalKey<RefCell<Option<T>>>) {
    cache.with(|slot| {
        *slot.borrow_mut() = None;
    });
}

fn cached_yt_qr(
    cookie: &str,
    core: &noctune_core::PlayerCore,
) -> Option<(String, Option<CachedQrMatrix>)> {
    YT_QR_CACHE.with(|slot| {
        let mut slot = slot.borrow_mut();
        if let Some(entry) = slot.as_ref()
            && entry.cookie == cookie
        {
            return entry.qr.clone();
        }
        let qr = core.yt_auth_qr_uri().ok().map(|uri| {
            let matrix = noctune_api::auth::encode_qr_matrix(&uri)
                .map(|(side, modules)| (side, Arc::new(modules)));
            (uri, matrix)
        });
        *slot = Some(YtQrCacheEntry {
            cookie: cookie.to_string(),
            qr: qr.clone(),
        });
        qr
    })
}

fn is_settings_overlay_field(field: ActiveField) -> bool {
    matches!(
        field,
        ActiveField::YtProxyUrl
            | ActiveField::YtGatewayPort
            | ActiveField::YtCookieImport
            | ActiveField::ConnectDeviceName
            | ActiveField::ConnectRelayUrl
            | ActiveField::ConnectSpakeCode
            | ActiveField::ConnectPairUri
            | ActiveField::SyncWebDavUrl
            | ActiveField::SyncWebDavUser
            | ActiveField::SyncWebDavPass
            | ActiveField::SyncWebDavDir
            | ActiveField::SyncNostrKey
    )
}

fn reveal_debug_report(path: &std::path::Path, select_file: bool) {
    #[cfg(windows)]
    if select_file {
        let mut arg = std::ffi::OsString::from("/select,");
        arg.push(path);
        let _ = std::process::Command::new("explorer.exe")
            .arg(arg)
            .spawn();
        return;
    }
    #[cfg(not(windows))]
    let _ = select_file;
    if let Some(dir) = path.parent() {
        let _ = open::that_detached(dir);
    }
}

/// Each choice group owns one non-interactive highlight. The selected button's
/// bounds are measured during prepaint, so the highlight can slide even across
/// unequal segment widths, resized windows, or the background preset grid.
struct SelectionTrack {
    id: &'static str,
    selected: SelectedChoiceBounds,
}

impl SelectionTrack {
    fn new(id: &'static str) -> Self {
        Self {
            id,
            selected: Default::default(),
        }
    }

    fn marker(&self, key: SharedString) -> impl IntoElement {
        let selected = self.selected.clone();
        canvas(
            move |bounds, _, _| *selected.borrow_mut() = Some((key, bounds)),
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    fn indicator(
        &self,
        fill_color: Hsla,
        border_color: Hsla,
        border: f32,
        radius: f32,
    ) -> impl IntoElement {
        let id = self.id;
        let selected = self.selected.clone();
        canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let Some((key, target)) = selected.borrow().clone() else {
                    return;
                };
                // Track-local coordinates prevent scrolling from being mistaken for
                // a selection change.
                let target = SelectionRect {
                    x: f32::from(target.origin.x - bounds.origin.x),
                    y: f32::from(target.origin.y - bounds.origin.y),
                    width: f32::from(target.size.width),
                    height: f32::from(target.size.height),
                };
                if target.width <= 0.0 || target.height <= 0.0 {
                    return;
                }
                let now = Instant::now();
                let reduced = cx.reduce_motion();
                let (rect, moving) = window.with_global_id(id.into(), |gid, window| {
                    window.with_element_state(gid, |state: Option<SelectionSlide>, _| {
                        let mut state = state.unwrap_or_else(|| {
                            SelectionSlide::new(key.as_ref(), target, now)
                        });
                        let result = state.update(key.as_ref(), target, now, reduced);
                        (result, state)
                    })
                });
                if moving && window.is_visible() {
                    window.request_animation_frame();
                }
                let rect_bounds = Bounds::new(
                    bounds.origin + point(px(rect.x), px(rect.y)),
                    size(px(rect.width), px(rect.height)),
                );
                let corner = radius.min(rect.width.min(rect.height) * 0.5);
                window.paint_quad(
                    fill(rect_bounds, fill_color)
                        .corner_radii(px(corner))
                        .border_widths(px(border))
                        .border_color(border_color),
                );
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    fn segment_indicator(&self) -> impl IntoElement {
        // A translucent track keeps every label legible while the pill passes
        // over it, including intermediate choices in a multi-column grid.
        self.indicator(
            theme::with_alpha(theme::text_primary(), 0.18),
            theme::with_alpha(theme::text_primary(), 0.36),
            1.0,
            7.5,
        )
    }
}

fn selection_ink_motion(active: bool) -> SpringAnimation<f32> {
    SpringAnimation::new(SpringConfig::new(900.0, 60.0, 1.0))
        .to(if active { 1.0 } else { 0.0 })
        .with_epsilon(0.01)
}

struct OverlayTile {
    id: &'static str,
    icon: Icon,
    tint: Hsla,
    title: &'static str,
    meta: String,
    compact: bool,
}

impl SettingsSurface {
    fn from_app(is_lg: bool) -> Self {
        Self {
            is_lg,
            card_bg: if is_lg {
                theme::with_alpha(theme::bg_card(), 0.78)
            } else {
                theme::bg_card()
            },
            card_border: if is_lg {
                rgba(0xffffff1c).into()
            } else {
                theme::hairline()
            },
            track_bg: if is_lg {
                theme::with_alpha(theme::bg_recessed(), 0.84)
            } else {
                theme::bg_recessed()
            },
            track_border: if is_lg {
                rgba(0xffffff18).into()
            } else {
                theme::hairline()
            },
            accent: theme::accent_gold(),
        }
    }

    fn card(&self) -> gpui::Div {
        div()
            .p_4()
            .rounded(px(14.))
            .bg(self.card_bg)
            .border_1()
            .border_color(self.card_border)
            .flex()
            .flex_col()
            .gap_3()
    }

    fn seg_track(&self, motion: &SelectionTrack) -> gpui::Div {
        div()
            .relative()
            .p(px(3.))
            .rounded(px(10.))
            .bg(self.track_bg)
            .border_1()
            .border_color(self.track_border)
            .flex()
            .items_center()
            .gap_1()
            .child(motion.segment_indicator())
    }

    fn overlay_tile(&self, tile: OverlayTile, on_click: SettingsClickFn) -> gpui::Stateful<gpui::Div> {
        let OverlayTile {
            id,
            icon: ic,
            tint,
            title,
            meta,
            compact,
        } = tile;
        let glow = theme::with_alpha(tint, if self.is_lg { 0.16 } else { 0.12 });
        let mut tile = div()
            .id(id)
            .relative()
            .overflow_hidden()
            .rounded(px(14.))
            .bg(linear_gradient(
                135.0,
                linear_color_stop(self.card_bg, 0.30),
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
            .on_click(move |ev, win, app| on_click(ev, win, app));

        if compact {
            tile = tile.p_3().gap_2();
        } else {
            tile = tile.px_4().py_3().gap_2();
        }

        tile.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .size(px(if compact { 26. } else { 28. }))
                        .rounded(px(8.))
                        .bg(theme::with_alpha(tint, 0.16))
                        .border_1()
                        .border_color(theme::with_alpha(tint, 0.30))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(ic, if compact { 13.0 } else { 14.0 }, tint)),
                )
                .child(icon(Icon::Forward, 12.0, theme::text_muted())),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_0p5()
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
                        .child(meta),
                ),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layer2Layout {
    CenteredSheet(u32),
}

fn layer2_layout(overlay: SettingsOverlay) -> Layer2Layout {
    match overlay {
        SettingsOverlay::YouTube | SettingsOverlay::CloudSync | SettingsOverlay::Connect => {
            Layer2Layout::CenteredSheet(560)
        }
        SettingsOverlay::YouTubeTransport
        | SettingsOverlay::Integrations
        | SettingsOverlay::Seasonal
        | SettingsOverlay::Storage
        | SettingsOverlay::System => Layer2Layout::CenteredSheet(520),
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
    Hub,
    Overlay(SettingsOverlay),
    ConnectDevices,
    EqPage,
    ProfilePage,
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
        jump: SearchJump::Hub,
        quick_toggle: None,
    },
    SearchCatalogItem {
        id: "srch_quality",
        icon: Icon::Note,
        title: "Качество звука (FLAC Lossless / AAC 320 / Эконом)",
        subtitle: "Битрейт и формат стриминга аудио",
        section: "Основное",
        keywords: "качество звук flac lossless aac 320 эконом audio quality bitrate",
        jump: SearchJump::Hub,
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
        jump: SearchJump::Hub,
        quick_toggle: Some(SearchQuickToggle::Normalization),
    },
    SearchCatalogItem {
        id: "srch_crossfade",
        icon: Icon::Wave,
        title: "Кроссфейд и плавные переходы",
        subtitle: "Длительность сведения между треками (0–10 с) и Club AI DJ",
        section: "Основное",
        keywords: "кроссфейд переход crossfade dj ai плавный",
        jump: SearchJump::Hub,
        quick_toggle: None,
    },
    SearchCatalogItem {
        id: "srch_layout",
        icon: Icon::PanelRight,
        title: "Оформление, компоновка и масштаб интерфейса",
        subtitle: "Классика, Правый плеер, Мобильный хаб, Жидкое стекло, цвета и масштаб",
        section: "Основное",
        keywords: "оформление компоновка классика правый хаб стекло liquid glass масштаб scale тема цвет палитра oled графит полночь слива акцент theme color layout",
        jump: SearchJump::Hub,
        quick_toggle: None,
    },
    SearchCatalogItem {
        id: "srch_scrollbar",
        icon: Icon::Sliders,
        title: "Боковая полоса прокрутки (Скроллбар)",
        subtitle: "Отображение вертикального скроллбара в центральной области",
        section: "Основное",
        keywords: "скроллбар полоса прокрутка scrollbar",
        jump: SearchJump::Hub,
        quick_toggle: Some(SearchQuickToggle::Scrollbar),
    },
    SearchCatalogItem {
        id: "srch_vsync",
        icon: Icon::Visualizer,
        title: "VSync и лимит частоты кадров (FPS)",
        subtitle: "Приоритетная синхронизация с монитором (60/120/144/240 Гц) и лимит FPS",
        section: "Основное",
        keywords: "vsync fps кадры герцовка монитор гц hz частота лимит sync",
        jump: SearchJump::Hub,
        quick_toggle: Some(SearchQuickToggle::Vsync),
    },
    SearchCatalogItem {
        id: "srch_yt",
        icon: Icon::Play,
        title: "YouTube Music: аккаунт, медиатека, Super-Wave и E2E",
        subtitle: "Вход из браузера, импорт плейлистов, YT Uncut, Fallback и доля Супер-Волны",
        section: "YouTube Music",
        keywords: "youtube yt аккаунт браузер куки cookie медиатека импорт qr premium fallback анцензор uncut super-wave супер-волна e2e chacha20",
        jump: SearchJump::Overlay(SettingsOverlay::YouTube),
        quick_toggle: None,
    },
    SearchCatalogItem {
        id: "srch_yt_transport",
        icon: Icon::Link,
        title: "Транспорт и прокси YouTube Music",
        subtitle: "SOCKS5h / HTTP прокси, LAN-шлюз комнаты, порт и yt-dlp",
        section: "Транспорт YT",
        keywords: "прокси proxy socks5 socks5h http шлюз gateway lan порт yt-dlp транспорт маршрут youtube",
        jump: SearchJump::Overlay(SettingsOverlay::YouTubeTransport),
        quick_toggle: None,
    },
    SearchCatalogItem {
        id: "srch_connect_pair",
        icon: Icon::Devices,
        title: "Connect: подключить устройство (QR / 8-значный код / Ссылка)",
        subtitle: "Прямое SPAKE2-сопряжение Noctune Connect без хранения ключей",
        section: "Connect",
        keywords: "connect коннект подключить устройство сопряжение qr код spake2 ссылка телефон pair",
        jump: SearchJump::Overlay(SettingsOverlay::Connect),
        quick_toggle: None,
    },
    SearchCatalogItem {
        id: "srch_connect_devices",
        icon: Icon::Devices,
        title: "Connect: доверенные устройства и Relay-сервер",
        subtitle: "Имя устройства, режим Relay, свой сервер и отзыв доступа",
        section: "Connect",
        keywords: "connect relay сервер доверенные устройства имя отозвать",
        jump: SearchJump::ConnectDevices,
        quick_toggle: None,
    },
    SearchCatalogItem {
        id: "srch_cloud_sync",
        icon: Icon::Refresh,
        title: "Облачная синхронизация E2E",
        subtitle: "Синхронизация по ключу (Nostr) и WebDAV (Koofr / Nextcloud / Яндекс.Диск)",
        section: "Синхронизация",
        keywords: "облако синк синхронизация cloud sync webdav nostr koofr nextcloud ключ пароль",
        jump: SearchJump::Overlay(SettingsOverlay::CloudSync),
        quick_toggle: None,
    },
    SearchCatalogItem {
        id: "srch_discord",
        icon: Icon::Speaker,
        title: "Discord Rich Presence",
        subtitle: "Статус текущего трека, обложка, время и отображение на паузе",
        section: "Интеграции",
        keywords: "discord rpc дискорд статус профиль обложка пауза",
        jump: SearchJump::Overlay(SettingsOverlay::Integrations),
        quick_toggle: Some(SearchQuickToggle::DiscordRpc),
    },
    SearchCatalogItem {
        id: "srch_obs",
        icon: Icon::Visualizer,
        title: "Виджет «Сейчас играет» для OBS",
        subtitle: "Источник «Браузер» 360 × 120, локальный URL, обложка и прогресс",
        section: "Интеграции",
        keywords: "obs обс виджет стрим stream браузер localhost 360",
        jump: SearchJump::Overlay(SettingsOverlay::Integrations),
        quick_toggle: Some(SearchQuickToggle::ObsWidget),
    },
    SearchCatalogItem {
        id: "srch_ynison",
        icon: Icon::Devices,
        title: "Ynison, трей Windows и строка меню macOS",
        subtitle: "Активные устройства Яндекса, сворачивание в трей и Menu Bar",
        section: "Интеграции",
        keywords: "ynison унисон трей tray menu bar строка меню интеграции",
        jump: SearchJump::Overlay(SettingsOverlay::Integrations),
        quick_toggle: None,
    },
    SearchCatalogItem {
        id: "srch_seasonal",
        icon: Icon::Sparkles,
        title: "Сезонное оформление (15 дек — 15 янв)",
        subtitle: "Гирлянда в бит, снегопад, праздничная ёлка и кот-помощник",
        section: "Сезонка",
        keywords: "сезон сезонка снег снегопад гирлянда ёлка елка кот окрас праздник новый год seasonal holiday snow cat",
        jump: SearchJump::Overlay(SettingsOverlay::Seasonal),
        quick_toggle: None,
    },
    SearchCatalogItem {
        id: "srch_storage",
        icon: Icon::Offline,
        title: "Хранилище, кэш, лимит и офлайн-треки",
        subtitle: "Размер кэша, лимит max_cache_mb, очистка обложек и офлайн-треков",
        section: "Хранилище",
        keywords: "кэш кеш cache обложки офлайн offline хранилище лимит очистить мб storage",
        jump: SearchJump::Overlay(SettingsOverlay::Storage),
        quick_toggle: None,
    },
    SearchCatalogItem {
        id: "srch_updates",
        icon: Icon::Refresh,
        title: "Обновления, диагностика, F8 HUD и аккаунт",
        subtitle: "Проверка релизов, история изменений, F8 Debug HUD, отчёт и выход",
        section: "Система",
        keywords: "обновление обновления версия релиз update release changelog диагностика отладка debug hud f8 отчёт отчет логи github ошибка fps аккаунт выход выйти uid logout",
        jump: SearchJump::Overlay(SettingsOverlay::System),
        quick_toggle: None,
    },
    SearchCatalogItem {
        id: "srch_profile",
        icon: Icon::Artist,
        title: "Профиль и подписка Плюс",
        subtitle: "Открыть страницу профиля аккаунта",
        section: "Профиль",
        keywords: "профиль аккаунт плюс profile account",
        jump: SearchJump::ProfilePage,
        quick_toggle: None,
    },
];

impl NoctuneApp {
    pub(super) fn open_connect_pair_overlay(&mut self, cx: &mut Context<Self>) {
        self.settings_connect_sheet_tab = ConnectSheetTab::Pair;
        self.settings_connect_pair_tab = ConnectPairTab::Qr;
        self.settings_overlay = Some(SettingsOverlay::Connect);
        self.settings_overlay_scroll.reset();
        self.ensure_connect_pair_codes();
        cx.notify();
    }

    fn ensure_connect_pair_codes(&mut self) {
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
    }

    fn open_layer2(&mut self, overlay: SettingsOverlay, cx: &mut Context<Self>) {
        self.settings_overlay = Some(overlay);
        self.settings_overlay_scroll.reset();
        if overlay == SettingsOverlay::Connect {
            self.sync_connect_inputs_from_snapshot();
            if self.settings_connect_sheet_tab == ConnectSheetTab::Pair {
                self.ensure_connect_pair_codes();
            }
        }
        cx.notify();
    }

    fn clear_settings_transient_state(&mut self) {
        self.beta_consent_open = false;
        self.confirm_clear_offline = false;
        self.confirm_logout = false;
        self.confirm_yt_logout = false;
        if self.active_field == ActiveField::SettingsSearch
            || is_settings_overlay_field(self.active_field)
        {
            self.active_field = ActiveField::None;
            self.input_select_all = false;
        }
    }

    fn close_layer2(&mut self, cx: &mut Context<Self>) {
        self.settings_overlay = None;
        self.confirm_clear_offline = false;
        self.confirm_yt_logout = false;
        self.beta_consent_open = false;
        if is_settings_overlay_field(self.active_field) {
            self.active_field = ActiveField::None;
            self.input_select_all = false;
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
        motion: &SelectionTrack,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        active: bool,
        flex_fill: bool,
        on_click: SettingsClickFn,
    ) -> impl IntoElement {
        let key = id.into();
        let ink_id = SharedString::from(format!("{key}_selection_ink"));
        let mut el = div()
            .id(key.clone())
            .relative()
            .min_w_0()
            .overflow_hidden()
            .px_2p5()
            .py_1p5()
            .rounded(px(7.5))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .text_xs()
            // Constant metrics: the segment's width cannot jump when selected.
            .font_weight(FontWeight::SEMIBOLD)
            .hover(move |s| {
                if active {
                    s
                } else {
                    s.bg(theme::bg_row_hover()).text_color(theme::text_primary())
                }
            })
            .on_click(move |ev, win, app| on_click(ev, win, app))
            .when(active, |el| el.child(motion.marker(key)))
            .child(div().min_w_0().max_w_full().truncate().child(label.into()));
        if flex_fill {
            el = el.flex_1().min_w_0();
        }
        el.with_spring(ink_id, selection_ink_motion(active), |el, progress| {
            el.text_color(theme::lerp_hsla(
                theme::text_secondary(),
                theme::text_primary(),
                progress,
            ))
        })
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

    /// Real GPU `glass_surface()` with readability backing veil in Liquid Glass;
    /// 100% OPAQUE surface with crisp border + shadow in Classic / RightPlayer / MobileHub.
    fn wrap_settings_shell(
        &self,
        id: &'static str,
        w_px: f32,
        h_bounds: (Option<f32>, Option<f32>),
        is_layer2: bool,
        window: &Window,
        content: gpui::Div,
    ) -> gpui::AnyElement {
        let (fixed_h_px, max_h_px) = h_bounds;
        if self.is_liquid_glass() {
            let dark = self.glass_dark_mode();
            let backing = if is_layer2 {
                theme::with_alpha(theme::bg_popover(), if dark { 0.84 } else { 0.90 })
            } else {
                theme::with_alpha(theme::bg_outer(), if dark { 0.72 } else { 0.84 })
            };
            let mut glass = noctune_glass::glass_surface()
                .id(id)
                .profile(self.glass_profile(window))
                .corner_radius(px(20.))
                .dark_mode(dark)
                .elevated(true)
                .occlude()
                .w(px(w_px))
                .overflow_hidden();
            if let Some(h) = fixed_h_px {
                glass = glass.h(px(h));
            }
            if let Some(mh) = max_h_px {
                glass = glass.max_h(px(mh));
            }
            glass
                .child(
                    div()
                        .id(SharedString::from(format!("{id}_veil")))
                        .size_full()
                        .rounded(px(20.))
                        .overflow_hidden()
                        .when_some(max_h_px, |d, mh| d.max_h(px(mh)))
                        .bg(backing)
                        .flex()
                        .flex_col()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .child(content),
                )
                .into_any_element()
        } else {
            let mut box_el = div()
                .id(id)
                .relative()
                .w(px(w_px))
                .rounded(px(20.))
                .bg(if is_layer2 {
                    theme::bg_popover()
                } else {
                    theme::bg_outer()
                })
                .border_1()
                .border_color(if is_layer2 {
                    rgba(0xffffff22)
                } else {
                    rgba(0xffffff1a)
                })
                .shadow(soft_card_shadow())
                .overflow_hidden()
                .flex()
                .flex_col()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation());
            if let Some(h) = fixed_h_px {
                box_el = box_el.h(px(h));
            }
            if let Some(mh) = max_h_px {
                box_el = box_el.max_h(px(mh));
            }
            box_el.child(content).into_any_element()
        }
    }

    // ─────────────────────────── Layer-1 + Layer-2 Root ───────────────────────────

    pub(super) fn settings_anchor_marker(&self) -> impl IntoElement {
        let anchor = self.settings_anchor.clone();
        canvas(move |bounds, _, _| anchor.set(Some(bounds)), |_, _, _, _| {})
            .absolute()
            .size_full()
    }

    pub(super) fn render_settings_modal(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let surf = SettingsSurface::from_app(self.is_liquid_glass());
        let shell_w = self.s(1112.0).min((self.viewport_w - 48.0).max(340.0));
        let shell_h = self.s(740.0).min((self.viewport_h - 48.0).max(360.0));
        let search_active = !self.settings_search.trim().is_empty();

        let body: gpui::AnyElement = if search_active {
            self.render_settings_search_results(surf, cx)
                .into_any_element()
        } else {
            self.render_settings_hub(shell_w, surf, cx)
                .into_any_element()
        };

        let total_cache_mb = self
            .cache_usage
            .map(|(c, o)| (c.saturating_add(o)) as f64 / 1_048_576.0);
        let cache_str = total_cache_mb
            .map_or_else(|| "Кэш …".to_string(), |mb| format!("Кэш {mb:.1} МБ"));
        let ver_str = match &self.available_update {
            Some(upd) => format!("v{} · доступно v{}", updater::CURRENT_VERSION, upd.version),
            None => format!("v{} актуальна", updater::CURRENT_VERSION),
        };

        let l1_inner = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            // Subtle accent top aura (theme-adaptive, zero hardcoded crimson)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(120.))
                    .rounded_t(px(20.))
                    .bg(linear_gradient(
                        180.0,
                        linear_color_stop(theme::with_alpha(surf.accent, 0.09), 0.0),
                        linear_color_stop(rgba(0x00000000), 1.0),
                    )),
            )
            // Specular top hairline
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(20.))
                    .right(px(20.))
                    .h(px(1.))
                    .bg(rgba(0xffffff24)),
            )
            // Fixed header bar
            .child(
                div()
                    .relative()
                    .px_6()
                    .pt_5()
                    .pb_3p5()
                    .border_b_1()
                    .border_color(theme::hairline())
                    .child(self.render_settings_header(surf, cx)),
            )
            // Independent scrollable body (never scrolls player behind!)
            .child(
                div()
                    .id("settings_l1_scroll")
                    .track_scroll(&self.settings_scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                        cx.stop_propagation();
                        if this.settings_scroll.on_wheel(ev) {
                            cx.notify();
                        }
                    }))
                    .child(div().px_6().py_4().child(body)),
            )
            // Fixed micro-footer
            .child(
                div()
                    .px_6()
                    .py_2p5()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child(format!("{cache_str}  ·  {ver_str}")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child("Esc — закрыть"),
                    ),
            );

        let l1_shell = self.wrap_settings_shell(
            "settings_l1_shell",
            shell_w,
            (Some(shell_h), None),
            false,
            window,
            l1_inner,
        );

        let progress = theme::smoothstep(self.settings_motion.main);
        let content_alpha = theme::smoothstep(((progress - 0.28) / 0.72).clamp(0.0, 1.0));
        let target_x = (self.viewport_w - shell_w) * 0.5;
        let target_y = (self.viewport_h - shell_h) * 0.5;
        let anchor = self.settings_anchor.get().unwrap_or(Bounds {
            origin: point(px(self.viewport_w - 76.0), px(self.top_inset() + 8.0)),
            size: size(px(32.0), px(32.0)),
        });
        let anchor_left = anchor.center().x < px(self.viewport_w * 0.5);
        let anchor_bottom = anchor.center().y > px(self.viewport_h * 0.5);
        let mix = |start: Pixels, end: f32| start + (px(end) - start) * progress;
        let radius = (f32::from(anchor.size.height) * 0.5) * (1.0 - progress) + 20.0 * progress;

        // Like the bell reveal, keep the full-size UI behind a moving clip; text never reflows.
        // Layer-1 & Layer-2 remain siblings, so Liquid Glass surfaces never nest.
        div()
            .id("settings_modal_root")
            .absolute()
            .inset_0()
            .occlude()
            .child(
                div()
                    .id("settings_l1_backdrop")
                    .absolute()
                    .inset_0()
                    .bg(theme::with_alpha(rgb(0x000000).into(), 0.62 * progress))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.clear_settings_transient_state();
                        this.close_settings(cx);
                    })),
            )
            .child(
                div()
                    .absolute()
                    .left(mix(anchor.left(), target_x))
                    .top(mix(anchor.top(), target_y))
                    .w(mix(anchor.size.width, shell_w))
                    .h(mix(anchor.size.height, shell_h))
                    .rounded(px(radius))
                    .when(progress < 1.0, |d| {
                        d.overflow_hidden().bg(theme::with_alpha(theme::bg_outer(), 1.0 - content_alpha))
                    })
                    .child(
                        div()
                            .absolute()
                            .when(anchor_left, |d| d.left_0())
                            .when(!anchor_left, |d| d.right_0())
                            .when(anchor_bottom, |d| d.bottom_0())
                            .when(!anchor_bottom, |d| d.top_0())
                            .w(px(shell_w))
                            .h(px(shell_h))
                            .opacity(content_alpha)
                            .child(l1_shell),
                    )
                    .when(progress < 1.0 || !self.settings_open, |d| {
                        d.child(div().absolute().inset_0().occlude())
                    }),
            )
            .when_some(self.settings_motion.visible_overlay, |d, ov| {
                d.child(self.render_settings_layer2(ov, shell_w, shell_h, surf, window, cx))
            })
            .when(self.beta_consent_open, |d| {
                d.child(self.render_beta_consent(surf, window, cx))
            })
    }

    fn render_beta_consent(
        &self,
        surf: SettingsSurface,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let max_w = self.s(470.0).min((self.viewport_w - 48.0).max(280.0));
        let max_h = self.s(360.0).min((self.viewport_h - 48.0).max(200.0));
        let body = div()
            .relative()
            .w_full()
            .min_h_0()
            .max_h(px(max_h))
            .flex()
            .flex_col()
            .gap_3()
            .p_5()
            .child(
                div()
                    .id("beta_consent_scroll")
                    .flex_auto()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text_primary())
                            .child("Включить тестирование?"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme::text_secondary())
                            .child("Тестовые версии могут содержать ошибки, зависать или повредить настройки и локальные данные. Устанавливай их на свой риск."),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme::text_secondary())
                            .child("Нажимая «Включить», ты соглашаешься участвовать в тестировании и сообщать об ошибках через GitHub Issues. Тестовые обновления можно отключить в любой момент."),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .pt_2()
                    .child(self.action_chip(
                        "beta_consent_cancel",
                        "Не сейчас",
                        cx.listener(|this, _, _, cx| {
                            this.beta_consent_open = false;
                            cx.notify();
                        }),
                    ))
                    .child(
                        div()
                            .id("beta_consent_accept")
                            .px_3p5()
                            .py_1p5()
                            .rounded_full()
                            .bg(surf.accent)
                            .hover(|st| st.bg(theme::accent_gold_hover()))
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text_on_accent())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.accept_beta_updates(cx);
                            }))
                            .child("Включить тестирование"),
                    ),
            );

        div()
            .id("beta_consent_overlay")
            .absolute()
            .inset_0()
            .bg(theme::with_alpha(rgb(0x000000).into(), 0.62))
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| {
                this.beta_consent_open = false;
                cx.notify();
            }))
            .child(self.wrap_settings_shell(
                "beta_consent_sheet",
                max_w,
                (None, Some(max_h)),
                true,
                window,
                body,
            ))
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
                        let label = if self.update_progress.is_some() {
                            if self.prerelease_installing {
                                "Идёт beta-установка…".to_string()
                            } else {
                                format!(
                                    "Установка {:.0}%…",
                                    self.update_progress.filter(|v| v.is_finite()).unwrap_or(0.0)
                                        * 100.0
                                )
                            }
                        } else if self.update_checking || self.prerelease_checking {
                            "Идёт проверка…".to_string()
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
                                    this.start_install_update(upd.clone(), false, cx);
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
                                    .when(search_focused && !search_empty, |d| d.justify_end())
                                    .child(
                                        div()
                                            .when(!search_focused, |d| d.w_full().truncate())
                                            .when(search_focused, |d| {
                                                d.flex_shrink_0().mr_auto()
                                            })
                                            .whitespace_nowrap()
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
                                        this.settings_scroll.reset();
                                        cx.notify();
                                    }))
                                    .child(icon(Icon::Close, 12.0, theme::text_secondary()))
                                    .into_any_element()
                            }),
                    )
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
                                this.clear_settings_transient_state();
                                this.navigate(Page::Profile, cx);
                            }))
                            .child(self.user_avatar_el(22.0))
                            .child(
                                div()
                                    .max_w(self.spx(155.))
                                    .truncate()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text_primary())
                                    .child(account_label),
                            ),
                    )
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
                                this.clear_settings_transient_state();
                                this.close_settings(cx);
                            }))
                            .child(icon(Icon::Close, 14.0, theme::text_secondary())),
                    ),
            )
    }

    // ─────────────────────────── Layer-1 Compact Hub ───────────────────────────

    fn render_settings_hub(
        &self,
        shell_w: f32,
        surf: SettingsSurface,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let wide = shell_w >= self.s(820.0);
        let right_w = ((shell_w - self.s(64.0)) * 0.415).clamp(self.s(300.0), self.s(426.0));

        let left_col = div()
            .flex()
            .flex_col()
            .gap_3p5()
            .when(wide, |d| d.flex_1().min_w_0())
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::text_primary())
                    .child("Основное"),
            )
            .child(self.render_sources_audio_card(surf, cx))
            .child(self.render_appearance_frames_card(shell_w, surf, cx));

        let right_col = div()
            .flex()
            .flex_col()
            .gap_2p5()
            .when(wide, |d| d.w(px(right_w)).flex_shrink_0())
            .child(self.render_overlay_tiles_column(surf, cx));

        div()
            .flex()
            .when(wide, |d| d.flex_row().items_start().gap_4())
            .when(!wide, |d| d.flex_col().gap_4())
            .child(left_col)
            .child(right_col)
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

        let provider_seg_motion = SelectionTrack::new("settings_provider_motion");
        let mut provider_seg = surf.seg_track(&provider_seg_motion);
        for (mode, id, label) in [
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
        ] {
            let active = provider_mode == mode;
            provider_seg = provider_seg.child(self.render_seg_btn(
                &provider_seg_motion,
                id,
                label,
                active,
                true,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.set_provider_mode(mode, cx);
                })),
            ));
        }

        let quality_seg_motion = SelectionTrack::new("settings_quality_motion");
        let mut quality_seg = surf.seg_track(&quality_seg_motion).flex_1().min_w(px(210.));
        for (q, id, label) in [
            (AudioQuality::Lossless, "q_lossless", "FLAC Lossless"),
            (AudioQuality::High, "q_high", "AAC 320"),
            (AudioQuality::Standard, "q_standard", "Эконом"),
        ] {
            let active = s.quality == q;
            quality_seg = quality_seg.child(self.render_seg_btn(
                &quality_seg_motion,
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
                this.clear_settings_transient_state();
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
                            .flex_shrink_0()
                            .whitespace_nowrap()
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
                                    .when(!dj_active, |st| {
                                        st.hover(|h| h.bg(theme::bg_chip_hover())).cursor_pointer()
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::text_primary())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.ui.dj_enabled {
                                            this.show_toast("Кроссфейд управляется Club AI DJ");
                                            cx.notify();
                                            return;
                                        }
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
                                    if this.ui.dj_enabled || !ratio.is_finite() {
                                        return;
                                    }
                                    let rounded = (ratio * 10.0).round().clamp(0.0, 10.0);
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
                                    .when(!dj_active, |st| {
                                        st.hover(|h| h.bg(theme::bg_chip_hover())).cursor_pointer()
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::text_primary())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.ui.dj_enabled {
                                            this.show_toast("Кроссфейд управляется Club AI DJ");
                                            cx.notify();
                                            return;
                                        }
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
        shell_w: f32,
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

        let layout_motion = SelectionTrack::new("settings_layout_motion");
        let mut layout_row = div()
            .relative()
            .grid()
            .grid_cols(4)
            .gap_2()
            .child(layout_motion.indicator(
                theme::with_alpha(surf.accent, 0.14),
                surf.accent,
                1.0,
                10.0,
            ));
        for (id, mode, title) in [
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
        ] {
            let active = cur_mode == mode;
            let wireframe = move |progress| {
                let hi = theme::lerp_hsla(theme::text_muted(), surf.accent, progress);
                let hi_soft = theme::lerp_hsla(
                    rgba(0xffffff16).into(),
                    theme::with_alpha(surf.accent, 0.24),
                    progress,
                );
                match mode {
                    noctune_cache::LayoutMode::Classic => div()
                        .w_full()
                        .h(px(36.))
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
                        .child(div().w_full().h(px(6.)).rounded(px(2.)).bg(hi)),
                    noctune_cache::LayoutMode::RightPlayer => div()
                        .w_full()
                        .h(px(36.))
                        .p(px(3.))
                        .rounded(px(6.))
                        .bg(surf.track_bg)
                        .flex()
                        .gap(px(2.))
                        .child(div().w(px(12.)).h_full().rounded(px(2.)).bg(rgba(0xffffff14)))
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
                                .child(div().w_full().h(px(10.)).rounded(px(2.)).bg(hi))
                                .child(div().w_full().h(px(3.)).rounded_full().bg(rgba(0xffffff38))),
                        ),
                    noctune_cache::LayoutMode::MobileHub => div()
                        .w_full()
                        .h(px(36.))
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
                                .child(div().w_full().h(px(12.)).rounded(px(2.)).bg(rgba(0xffffff20)))
                                .child(div().w_full().h(px(6.)).rounded(px(2.)).bg(hi)),
                        ),
                    noctune_cache::LayoutMode::LiquidGlass => div()
                        .relative()
                        .w_full()
                        .h(px(36.))
                        .rounded(px(6.))
                        .bg(surf.track_bg)
                        .overflow_hidden()
                        .child(
                            div()
                                .absolute()
                                .top(px(3.))
                                .bottom(px(3.))
                                .left(px(3.))
                                .w(px(12.))
                                .rounded(px(4.))
                                .bg(hi_soft)
                                .border_1()
                                .border_color(rgba(0xffffff38)),
                        )
                        .child(
                            div()
                                .absolute()
                                .top(px(3.))
                                .left(px(18.))
                                .right(px(4.))
                                .h(px(6.))
                                .rounded_full()
                                .bg(rgba(0xffffff22))
                                .border_1()
                                .border_color(rgba(0xffffff36)),
                        )
                        .child(
                            div()
                                .absolute()
                                .bottom(px(3.))
                                .left(px(18.))
                                .right(px(4.))
                                .h(px(8.))
                                .rounded_full()
                                .bg(hi)
                                .border_1()
                                .border_color(rgba(0xffffff55)),
                        ),
                }
            };

            layout_row = layout_row.child(
                div()
                    .id(id)
                    .relative()
                    .p_2()
                    .rounded(px(10.))
                    .bg(theme::bg_chip())
                    .border_1()
                    .border_color(surf.card_border)
                    .hover(|st| st.bg(theme::bg_chip_hover()))
                    .cursor_pointer()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1p5()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.apply_layout_mode(mode, window, cx);
                    }))
                    .when(active, |el| el.child(layout_motion.marker(id.into())))
                    .child(
                        div().w_full().with_spring(
                            SharedString::from(format!("{id}_wireframe_motion")),
                            selection_ink_motion(active),
                            move |el, progress| el.child(wireframe(progress)),
                        ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title)
                            .with_spring(
                                SharedString::from(format!("{id}_label_motion")),
                                selection_ink_motion(active),
                                |el, progress| el.text_color(theme::lerp_hsla(
                                    theme::text_secondary(), theme::text_primary(), progress,
                                )),
                            ),
                    ),
            );
        }

        let cur_mat = s.desktop_glass_material;
        let mat_seg_motion = SelectionTrack::new("settings_glass_material_motion");
        let mut mat_seg = surf.seg_track(&mat_seg_motion);
        for (mid, mat, label) in [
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
        ] {
            let active = cur_mat == mat;
            mat_seg = mat_seg.child(self.render_seg_btn(
                &mat_seg_motion,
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

        let active_accent_label = theme::ACCENT_PRESETS
            .iter()
            .find(|p| p.id == s.theme_accent)
            .or_else(|| theme::ACCENT_PRESETS.first())
            .map_or("", |p| p.label);

        // Neat Row A: Accent dots aligned cleanly on one row
        let accent_motion = SelectionTrack::new("settings_accent_motion");
        let accent_row = div()
            .flex()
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
                            .min_w(self.spx(58.))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_secondary())
                            .child("Акцент"),
                    )
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .child(accent_motion.indicator(
                                rgba(0x00000000).into(),
                                theme::text_primary(),
                                2.0,
                                11.0,
                            ))
                            .children(theme::ACCENT_PRESETS.iter().enumerate().map(|(ai, p)| {
                                let active = self.ui.settings.theme_accent == p.id
                                    || (self.ui.settings.theme_accent.is_empty() && ai == 0);
                                let pid = p.id.to_string();
                                let bg_now = self.ui.settings.theme_bg.clone();
                                let key = SharedString::from(format!("accent_sw_{ai}"));
                                div()
                                    .id(key.clone())
                                    .relative()
                                    .size(px(22.))
                                    .rounded_full()
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .border_2()
                                    .border_color(rgba(0x00000000))
                                    .when(active, |el| el.child(accent_motion.marker(key)))
                                    .hover(|st| st.border_color(rgba(0xffffff88)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        theme::apply_theme(&pid, &bg_now);
                                        this.ui.settings.theme_accent = pid.clone();
                                        this.core.set_theme(pid.clone(), bg_now.clone());
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .size(px(14.))
                                            .rounded_full()
                                            .bg(rgb(p.primary_hex))
                                            .border_1()
                                            .border_color(rgba(0xffffff28)),
                                    )
                            })),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .whitespace_nowrap()
                    .child(active_accent_label),
            );

        // Neat Row B: BG presets in clean equal-width grid (zero awkward overflow/wrapping!)
        let wide = shell_w >= self.s(820.0);
        let right_w = ((shell_w - self.s(64.0)) * 0.415).clamp(self.s(300.0), self.s(426.0));
        let left_w = if wide {
            shell_w - self.s(64.0) - right_w
        } else {
            shell_w - self.s(48.0)
        };
        let bg_grid_est_w = left_w - self.s(100.0);
        let bg_cols = if bg_grid_est_w < self.s(460.0) { 3 } else { 6 };
        let bg_motion = SelectionTrack::new("settings_background_motion");
        let mut bg_grid = div()
            .relative()
            .flex_1()
            .min_w_0()
            .p(px(3.))
            .rounded(px(10.))
            .bg(surf.track_bg)
            .border_1()
            .border_color(surf.track_border)
            .grid()
            .grid_cols(bg_cols)
            .gap_1()
            .child(bg_motion.segment_indicator());
        for (bi, b) in theme::BG_PRESETS.iter().enumerate() {
            let active = self.ui.settings.theme_bg == b.id
                || (self.ui.settings.theme_bg.is_empty() && bi == 0);
            let bid = b.id.to_string();
            let acc_now = self.ui.settings.theme_accent.clone();
            bg_grid = bg_grid.child(self.render_seg_btn(
                &bg_motion,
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
        let bg_row = div()
            .flex()
            .items_center()
            .gap_2p5()
            .child(
                div()
                    .min_w(self.spx(58.))
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text_secondary())
                    .child("Фон"),
            )
            .child(bg_grid);

        let hz_badge = if s.desktop_vsync {
            self.cached_display_hz
                .map_or_else(|| "Авто".to_string(), |hz| format!("{hz} Гц"))
        } else {
            "Выкл".to_string()
        };
        let fps_seg_motion = SelectionTrack::new("settings_fps_motion");
        let mut fps_seg = surf.seg_track(&fps_seg_motion);
        for (fps, label) in [
            (0u16, "Авто"),
            (240, "240"),
            (120, "120"),
            (60, "60"),
            (30, "30"),
        ] {
            let selected = s.desktop_fps == fps;
            fps_seg = fps_seg.child(self.render_seg_btn(
                &fps_seg_motion,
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
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .when(cur_mode != noctune_cache::LayoutMode::LiquidGlass, |d| {
                                d.opacity(0.62)
                            })
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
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
            .child(accent_row)
            .child(bg_row)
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
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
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
                                this.set_sidebar_collapsed(false);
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

        // 1. YouTube Music meta
        let yt_main_meta = if self.provider_mode().is_yandex_only() {
            "Отключён · только Яндекс Музыка".to_string()
        } else {
            let acc = if !yt.account_name.trim().is_empty() {
                yt.account_name.trim().to_string()
            } else if self.is_yt_authenticated() {
                "Авторизован".to_string()
            } else {
                "Гость".to_string()
            };
            format!("{acc} · Super-Wave {}%", yt.super_wave_yt_percent.min(100))
        };

        // 2. YT Transport meta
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
            "yt-dlp вкл"
        } else {
            "yt-dlp выкл"
        };
        let yt_transport_meta = format!(
            "{yt_route} · Порт {} · {yt_dlp_lbl}",
            yt.lan_gateway_port
        );

        // 3. Connect meta
        let c = &self.ui.connect;
        let trusted_n = c.trusted_devices.len();
        let dev_word = theme::plural_ru(trusted_n as i64, "устройство", "устройства", "устройств");
        let connect_meta = if !c.enabled {
            "Выключен · QR, код и Relay".to_string()
        } else if let Some(ref room) = c.room_id {
            let short_room: String = room.chars().take(8).collect();
            format!("Комната {short_room} · {trusted_n} {dev_word} · QR и код")
        } else {
            format!("{} · {trusted_n} {dev_word}", c.status_text)
        };

        // 4. Cloud Sync meta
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
            "Выключена · По ключу или WebDAV".to_string()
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

        // 5-8 compact 2x2 grid metas
        let int_meta = format!(
            "RPC {} · OBS {}",
            if s.discord_rpc_enabled { "вкл" } else { "выкл" },
            if s.stream_widget_enabled { "вкл" } else { "выкл" }
        );
        let active_seasonal = count_active_seasonal_effects(
            s.holiday_lights,
            s.snow_effect,
            s.holiday_tree,
            s.holiday_cat_repairs,
        );
        let seasonal_meta = format!("15 дек–15 янв · {active_seasonal} вкл");
        let storage_meta = self.cache_usage.map_or_else(
            || format!("Лимит {} МБ", s.max_cache_mb),
            |(cov, off)| {
                let mb = cov.saturating_add(off) as f64 / 1_048_576.0;
                format!("{mb:.1} / {} МБ", s.max_cache_mb)
            },
        );
        let sys_meta = match &self.available_update {
            Some(upd) => format!("Есть v{} · F8 HUD", upd.version),
            None => format!("v{} · F8 HUD", updater::CURRENT_VERSION),
        };

        div()
            .flex()
            .flex_col()
            .gap_2p5()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text_muted())
                    .child("Разделы и оверлеи"),
            )
            .child(surf.overlay_tile(
                OverlayTile {
                    id: "set_ov_tile_yt_main",
                    icon: Icon::Play,
                    tint: theme::danger_red(),
                    title: "YouTube Music",
                    meta: yt_main_meta,
                    compact: false,
                },
                Box::new(cx.listener(|this, _, _, cx| {
                    this.open_layer2(SettingsOverlay::YouTube, cx);
                })),
            ))
            .child(surf.overlay_tile(
                OverlayTile {
                    id: "set_ov_tile_yt_transport",
                    icon: Icon::Link,
                    tint: surf.accent,
                    title: "Транспорт и Прокси YouTube",
                    meta: yt_transport_meta,
                    compact: false,
                },
                Box::new(cx.listener(|this, _, _, cx| {
                    this.open_layer2(SettingsOverlay::YouTubeTransport, cx);
                })),
            ))
            .child(surf.overlay_tile(
                OverlayTile {
                    id: "set_ov_tile_connect",
                    icon: Icon::Devices,
                    tint: theme::badge_green(),
                    title: "Connect и Сопряжение",
                    meta: connect_meta,
                    compact: false,
                },
                Box::new(cx.listener(|this, _, _, cx| {
                    this.open_connect_pair_overlay(cx);
                })),
            ))
            .child(surf.overlay_tile(
                OverlayTile {
                    id: "set_ov_tile_sync",
                    icon: Icon::Refresh,
                    tint: rgb(0x6366f1).into(),
                    title: "Облачная синхронизация E2E",
                    meta: sync_meta,
                    compact: false,
                },
                Box::new(cx.listener(|this, _, _, cx| {
                    this.open_layer2(SettingsOverlay::CloudSync, cx);
                })),
            ))
            .child(
                div()
                    .grid()
                    .grid_cols(2)
                    .gap_2p5()
                    .child(surf.overlay_tile(
                        OverlayTile {
                            id: "set_ov_tile_integrations",
                            icon: Icon::Speaker,
                            tint: rgb(0x38bdf8).into(),
                            title: "Интеграции",
                            meta: int_meta,
                            compact: true,
                        },
                        Box::new(cx.listener(|this, _, _, cx| {
                            this.open_layer2(SettingsOverlay::Integrations, cx);
                        })),
                    ))
                    .child(surf.overlay_tile(
                        OverlayTile {
                            id: "set_ov_tile_seasonal",
                            icon: Icon::Sparkles,
                            tint: rgb(0xf59e0b).into(),
                            title: "Сезонка",
                            meta: seasonal_meta,
                            compact: true,
                        },
                        Box::new(cx.listener(|this, _, _, cx| {
                            this.open_layer2(SettingsOverlay::Seasonal, cx);
                        })),
                    ))
                    .child(surf.overlay_tile(
                        OverlayTile {
                            id: "set_ov_tile_storage",
                            icon: Icon::Offline,
                            tint: rgb(0x14b8a6).into(),
                            title: "Хранилище",
                            meta: storage_meta,
                            compact: true,
                        },
                        Box::new(cx.listener(|this, _, _, cx| {
                            this.open_layer2(SettingsOverlay::Storage, cx);
                        })),
                    ))
                    .child(surf.overlay_tile(
                        OverlayTile {
                            id: "set_ov_tile_system",
                            icon: Icon::Settings,
                            tint: rgb(0xa855f7).into(),
                            title: "Система",
                            meta: sys_meta,
                            compact: true,
                        },
                        Box::new(cx.listener(|this, _, _, cx| {
                            this.open_layer2(SettingsOverlay::System, cx);
                        })),
                    )),
            )
    }

    // ─────────────────────────── Live Search Results ───────────────────────────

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
                SearchJump::Overlay(_) | SearchJump::ConnectDevices => "Открыть",
                SearchJump::EqPage => "Открыть EQ",
                SearchJump::ProfilePage => "Открыть профиль",
                SearchJump::Hub => "Показать",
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
                            SearchJump::Hub => {
                                this.settings_overlay = None;
                                this.settings_scroll.reset();
                            }
                            SearchJump::Overlay(SettingsOverlay::Connect) => {
                                this.open_connect_pair_overlay(cx);
                                return;
                            }
                            SearchJump::ConnectDevices => {
                                this.settings_connect_sheet_tab = ConnectSheetTab::Devices;
                                this.open_layer2(SettingsOverlay::Connect, cx);
                                return;
                            }
                            SearchJump::Overlay(ov) => {
                                this.open_layer2(ov, cx);
                                return;
                            }
                            SearchJump::EqPage => {
                                this.clear_settings_transient_state();
                                this.navigate(Page::Eq, cx);
                                return;
                            }
                            SearchJump::ProfilePage => {
                                this.clear_settings_transient_state();
                                this.navigate(Page::Profile, cx);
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

    // ─────────────────────────── Layer-2 Overlay Dispatcher ───────────────────────────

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
                this.close_layer2(cx);
            }))
            .child(icon(Icon::Close, 14.0, theme::text_secondary()))
    }

    fn render_settings_layer2(
        &self,
        overlay: SettingsOverlay,
        shell_w: f32,
        shell_h: f32,
        surf: SettingsSurface,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (title, subtitle, footer, has_back, body) = match overlay {
            SettingsOverlay::YouTube => (
                "YouTube Music",
                "Аккаунт, медиатека, гибридные настройки и Super-Wave",
                "Esc — вернуться в Настройки",
                true,
                self.render_l2_youtube(surf, cx).into_any_element(),
            ),
            SettingsOverlay::YouTubeTransport => (
                "Транспорт YouTube",
                "Яндекс Музыка всегда идёт напрямую без прокси",
                "socks5:// автоматически обновляется до socks5h:// (удалённый DNS) · Esc — закрыть",
                true,
                self.render_l2_youtube_transport(surf, cx).into_any_element(),
            ),
            SettingsOverlay::Connect => (
                "Noctune Connect",
                "Прямое SPAKE2-сопряжение, устройства комнаты и Relay-сервер",
                "Esc — вернуться в Настройки",
                true,
                self.render_l2_connect(surf, cx).into_any_element(),
            ),
            SettingsOverlay::CloudSync => (
                "Облачная синхронизация E2E",
                "Шифрование на устройстве — без ключа данные никто не прочитает",
                "Esc — вернуться в Настройки",
                true,
                self.render_l2_cloud_sync(surf, cx).into_any_element(),
            ),
            SettingsOverlay::Integrations => (
                "Интеграции",
                "Discord Rich Presence, виджет OBS, Ynison и системный трей",
                "Esc — вернуться в Настройки",
                true,
                self.render_l2_integrations(surf, cx).into_any_element(),
            ),
            SettingsOverlay::Seasonal => (
                "Сезонное оформление",
                "Праздничные эффекты с 15 декабря по 15 января",
                "Esc — вернуться в Настройки",
                true,
                self.render_l2_seasonal(surf, cx).into_any_element(),
            ),
            SettingsOverlay::Storage => (
                "Хранилище и кэш",
                "Обложки, офлайн-треки и лимит локального кэша",
                "Esc — вернуться в Настройки",
                true,
                self.render_l2_storage(surf, cx).into_any_element(),
            ),
            SettingsOverlay::System => (
                "Система и диагностика",
                "Обновления, отладка F8 HUD, отчёты об ошибках и аккаунт",
                "Esc — вернуться в Настройки",
                true,
                self.render_l2_system(surf, cx).into_any_element(),
            ),
        };

        let header = div()
            .flex_shrink_0()
            .px_5()
            .pt_4()
            .pb_3()
            .border_b_1()
            .border_color(theme::hairline())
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
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(has_back, |row| {
                                row.child(
                                    div()
                                        .id("l2_back_to_settings")
                                        .px_2()
                                        .py_0p5()
                                        .rounded(px(7.))
                                        .bg(theme::bg_chip())
                                        .hover(|st| st.bg(theme::bg_chip_hover()))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if overlay == SettingsOverlay::YouTubeTransport {
                                                this.open_layer2(SettingsOverlay::YouTube, cx);
                                            } else {
                                                this.close_layer2(cx);
                                            }
                                        }))
                                        .child(icon(Icon::Back, 11.0, theme::text_secondary()))
                                        .child("Назад"),
                                )
                            })
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::text_primary())
                                    .truncate()
                                    .child(title),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child(subtitle),
                    ),
            )
            .child(self.render_overlay_close_btn("settings_l2_close", cx));

        let scrollable_body = div()
            .id("settings_l2_scroll")
            .track_scroll(&self.settings_overlay_scroll)
            .flex_auto()
            .min_h_0()
            .overflow_y_scroll()
            .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                cx.stop_propagation();
                if this.settings_overlay_scroll.on_wheel(ev) {
                    cx.notify();
                }
            }))
            .child(div().p_5().child(body));

        // Constrain the column itself. With only a max-height on the outer shell,
        // a 100% tall child can grow to its content and leave no scroll range.
        let max_h = (shell_h - 32.0).max(320.0);
        let sheet_inner = div()
            .relative()
            .w_full()
            .min_h_0()
            .max_h(px(max_h))
            .flex()
            .flex_col()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(20.))
                    .right(px(20.))
                    .h(px(1.))
                    .bg(rgba(0xffffff28)),
            )
            .child(header)
            .child(scrollable_body)
            .child(
                div()
                    .flex_shrink_0()
                    .px_5()
                    .py_2p5()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child(footer),
            );

        let Layer2Layout::CenteredSheet(w) = layer2_layout(overlay);
        let sheet_w = self.s(w as f32).min((shell_w - 24.0).max(300.0));
        let sheet_el = self.wrap_settings_shell(
            "settings_l2_sheet",
            sheet_w,
            (None, Some(max_h)),
            true,
            window,
            sheet_inner,
        );

        // Receded Layer-1 dim scrim (`rgba(0x00000072)`), clicking anywhere outside Layer-2 closes Layer-2.
        let progress = theme::smoothstep(self.settings_motion.overlay);
        let moving = progress < 1.0 || self.settings_overlay != Some(overlay);
        div()
            .id("settings_l2_scrim")
            .absolute()
            .inset_0()
            .bg(theme::with_alpha(rgb(0x000000).into(), 0.45 * progress))
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_layer2(cx);
            }))
            .child(
                div()
                    .w(px(shell_w))
                    .h(px(shell_h))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .relative()
                            .top(px(self.s(20.0) * (1.0 - progress)))
                            .opacity(progress)
                            .child(sheet_el)
                            .when(moving, |d| d.child(div().absolute().inset_0().occlude())),
                    ),
            )
    }

    // ─────────────────────────── Layer-2: YouTube Music ───────────────────────────

    fn render_l2_youtube(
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
                        .flex_col()
                        .gap_3()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::text_primary())
                                .child("YouTube Music отключён режимом «Только Яндекс Музыка»"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .id("set_yt_enable_hybrid_btn")
                                        .px_4()
                                        .py_2()
                                        .rounded_full()
                                        .bg(surf.accent)
                                        .hover(|s| s.bg(theme::accent_gold_hover()))
                                        .cursor_pointer()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::text_on_accent())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.set_provider_mode(MusicProviderMode::Hybrid, cx);
                                        }))
                                        .child("Переключить на ЯМ + YT"),
                                )
                                .child(self.action_chip(
                                    "set_yt_off_open_transport",
                                    "Транспорт и прокси",
                                    cx.listener(|this, _, _, cx| {
                                        this.open_layer2(SettingsOverlay::YouTubeTransport, cx);
                                    }),
                                )),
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
        let auth_meta_line = if auth_configured {
            let tier = if yt.account_is_premium {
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
            "Поиск и стриминг в гостевом режиме".to_string()
        };

        let (yt_qr_uri, yt_qr_matrix) = if auth_configured && has_cookie && self.yt_auth_show_qr {
            match cached_yt_qr(&yt.cookie_header, &self.core) {
                Some((uri, matrix)) => (Some(uri), matrix),
                None => (None, None),
            }
        } else {
            clear_qr_cache(&YT_QR_CACHE);
            (None, None)
        };
        let yt_qr_unavailable = self.yt_auth_show_qr && yt_qr_matrix.is_none();
        let cookie_masked = if self.yt_cookie_buf.is_empty() {
            String::new()
        } else {
            let char_len = self.yt_cookie_buf.chars().count();
            format!("{} ({char_len} симв.)", "•".repeat(char_len.min(20)))
        };
        let initial = yt_display_name
            .chars()
            .next()
            .unwrap_or('Y')
            .to_uppercase()
            .to_string();

        // Account card + transport jump button
        let account_card = surf
            .card()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(if let Some(ref url) = yt_avatar_url {
                                self.cover_img(Some(url.clone()), 38.0, 19.0)
                                    .into_any_element()
                            } else {
                                div()
                                    .size(px(38.))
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
                    ),
            )
            .child(
                div()
                    .id("set_yt_open_transport_sheet")
                    .px_3()
                    .py_2()
                    .rounded(px(10.))
                    .bg(theme::with_alpha(status_color, 0.12))
                    .border_1()
                    .border_color(theme::with_alpha(status_color, 0.32))
                    .hover(|st| st.bg(theme::with_alpha(status_color, 0.22)))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_layer2(SettingsOverlay::YouTubeTransport, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icon(Icon::Link, 13.0, status_color))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(status_color)
                                    .child(format!("Транспорт и прокси · {status_text}")),
                            ),
                    )
                    .child(icon(Icon::Forward, 12.0, status_color)),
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
                            .when(has_cookie, |row| {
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
                                .flex_col()
                                .items_center()
                                .gap_3()
                                .child(
                                    div()
                                        .w(px(172.))
                                        .h(px(172.))
                                        .p(px(10.))
                                        .rounded(px(10.))
                                        .bg(rgb(0xffffff))
                                        .child(super::auth::render_qr_canvas(side, modules)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .text_center()
                                        .child("На телефоне: Настройки → YouTube Music → «Войти по QR с ПК»"),
                                )
                                .child(self.action_chip(
                                    "set_yt_copy_qr_uri",
                                    "Копировать код переноса",
                                    cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                            uri_for_copy.clone(),
                                        ));
                                        this.show_toast("Код переноса YouTube скопирован");
                                        cx.notify();
                                    }),
                                )),
                        )
                    })
                    .when(yt_qr_unavailable, |panel| {
                        panel.child(
                            div()
                                .text_xs()
                                .text_color(theme::text_muted())
                                .child("Не удалось сформировать QR-код для текущих cookie."),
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
                        "music.youtube.com",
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
                                .items_center()
                                .gap_2()
                                .child(div().flex_1().min_w_0().child(self.render_input_box(
                                    "set_yt_cookie_in",
                                    ActiveField::YtCookieImport,
                                    &cookie_masked,
                                    "Copy as cURL, cookies.txt или noctune-ytauth://...",
                                    cx,
                                )))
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

        // Hybrid controls
        let mix_pct = yt.super_wave_yt_percent.min(100);
        let mix_seg_motion = SelectionTrack::new("settings_mix_motion");
        let mut mix_seg = surf.seg_track(&mix_seg_motion);
        for pct in [0u8, 15, 25, 50, 75, 100] {
            let active = mix_pct == pct;
            mix_seg = mix_seg.child(self.render_seg_btn(
                &mix_seg_motion,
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
                    "Гибридный каталог ЯМ + YouTube Music",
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
                    "Снятые треки ЯМ играют с YouTube Music",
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
                    "Зацензуренные треки заменяются оригиналом",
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
                    "Одновременный поиск по ЯМ и YT с дедупликацией",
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
                                        .text_xs()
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
                        .child(bar_slider(
                            "yt_wave_mix_sl",
                            mix_pct as f32 / 100.0,
                            18.0,
                            surf.accent,
                            theme::bg_chip(),
                            None,
                            cx.listener(|this, &ratio: &f32, _, cx| {
                                let next = (ratio * 100.0).round().clamp(0.0, 100.0) as u8;
                                if this.ui.settings.yt_music.super_wave_yt_percent != next {
                                    this.ui.settings.yt_music.super_wave_yt_percent = next;
                                    this.core.set_yt_super_wave_percent(next);
                                    cx.notify();
                                }
                            }),
                        )),
                )
        } else {
            surf.card().child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child("Режим «Только YouTube Music» активен"),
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

        let e2e_sub = if self.core.cloud_sync_config().is_configured() {
            "Шифруется локально (ChaCha20-Poly1305) — релеи не имеют ключа"
        } else {
            "Включи Облачную синхронизацию E2E, чтобы устройства подхватывали вход без QR"
        };
        let e2e_card = surf.card().child(self.render_toggle_row(
            "set_yt_sync_auth_row",
            "set_yt_sync_auth_tog",
            "E2E-синк входа YouTube Music",
            e2e_sub,
            self.sync_yt_auth,
            Box::new(cx.listener(|this, _, _, cx| {
                this.toggle_sync_yt_auth(cx);
            })),
        ));

        div()
            .flex()
            .flex_col()
            .gap_3p5()
            .child(account_card)
            .child(hybrid_card)
            .child(e2e_card)
    }

    // ─────────────────────────── Layer-2: YouTube Transport ───────────────────────────

    fn render_l2_youtube_transport(
        &self,
        surf: SettingsSurface,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let yt = &self.ui.settings.yt_music;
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

        let mut col = div()
            .flex()
            .flex_col()
            .gap_4()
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
                                    .child(div().size(px(6.)).rounded_full().bg(pill_color))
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
                                        .child(div().w(px(110.)).child(self.render_input_box(
                                            "set_yt_gw_port_in",
                                            ActiveField::YtGatewayPort,
                                            &self.yt_gateway_port_buf,
                                            "47480",
                                            cx,
                                        )))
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
            });

        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            col = col.child(
                div()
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

        col
    }

    // ─────────────────────────── Layer-2: Connect (Pair | Devices & Relay) ───────────────────────────

    fn render_l2_connect(
        &self,
        surf: SettingsSurface,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sheet_tabs_motion = SelectionTrack::new("settings_connect_sheet_motion");
        let mut sheet_tabs = surf.seg_track(&sheet_tabs_motion);
        for (tab, id, label) in [
            (ConnectSheetTab::Pair, "l2_conn_tab_pair", "Подключить"),
            (
                ConnectSheetTab::Devices,
                "l2_conn_tab_devices",
                "Устройства и Relay",
            ),
        ] {
            let active = self.settings_connect_sheet_tab == tab;
            sheet_tabs = sheet_tabs.child(self.render_seg_btn(
                &sheet_tabs_motion,
                id,
                label,
                active,
                true,
                Box::new(cx.listener(move |this, _, _, cx| {
                    if this.settings_connect_sheet_tab != tab {
                        this.connect_sheet_anim = 0.0;
                    }
                    this.settings_connect_sheet_tab = tab;
                    this.settings_overlay_scroll.reset();
                    if tab == ConnectSheetTab::Pair {
                        this.ensure_connect_pair_codes();
                    } else {
                        this.sync_connect_inputs_from_snapshot();
                    }
                    cx.notify();
                })),
            ));
        }

        let content: gpui::AnyElement = match self.settings_connect_sheet_tab {
            ConnectSheetTab::Pair => self.render_connect_pair_body(surf, cx).into_any_element(),
            ConnectSheetTab::Devices => {
                surf.card()
                    .child(self.render_connect_settings_card(cx))
                    .into_any_element()
            }
        };

        div()
            .flex()
            .flex_col()
            .gap_3p5()
            .child(sheet_tabs)
            .child(
                div()
                    .relative()
                    .top(px(self.s(8.0) * (1.0 - theme::smoothstep(self.connect_sheet_anim))))
                    .opacity(theme::smoothstep(self.connect_sheet_anim))
                    .child(content),
            )
    }

    fn render_connect_pair_body(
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
        let qr_matrix = if c.enabled {
            pairing_uri
                .as_deref()
                .and_then(|uri| cached_qr_matrix(&CONNECT_QR_CACHE, uri))
        } else {
            clear_qr_cache(&CONNECT_QR_CACHE);
            None
        };
        let cloud_sync_avail =
            is_cloud_sync_available(self.sync_backend, self.ui.cloud_sync.configured);

        if !c.enabled {
            return surf
                .card()
                .items_center()
                .py_6()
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
                );
        }

        let pair_tabs_motion = SelectionTrack::new("settings_connect_pair_motion");
        let mut pair_tabs = surf.seg_track(&pair_tabs_motion);
        for (tab, id, label) in [
            (ConnectPairTab::Qr, "ov_pair_tab_qr", "QR-код"),
            (ConnectPairTab::Code, "ov_pair_tab_code", "8-значный код"),
            (ConnectPairTab::Link, "ov_pair_tab_link", "Ссылка"),
        ] {
            let active = self.settings_connect_pair_tab == tab;
            pair_tabs = pair_tabs.child(self.render_seg_btn(
                &pair_tabs_motion,
                id,
                label,
                active,
                true,
                Box::new(cx.listener(move |this, _, _, cx| {
                    if this.settings_connect_pair_tab != tab {
                        this.connect_pair_anim = 0.0;
                    }
                    this.settings_connect_pair_tab = tab;
                    if tab == ConnectPairTab::Code {
                        this.ensure_connect_pair_codes();
                    } else {
                        this.core.connect_refresh_qr();
                    }
                    cx.notify();
                })),
            ));
        }

        let tab_panel: gpui::AnyElement = match self.settings_connect_pair_tab {
            ConnectPairTab::Qr => {
                let uri_copy = pairing_uri.unwrap_or_default();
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
                            .w(px(192.))
                            .h(px(192.))
                            .p(px(12.))
                            .rounded(px(16.))
                            .bg(rgb(0xffffff))
                            .shadow(soft_card_shadow())
                            .child(super::auth::render_qr_canvas(side, modules))
                            .into_any_element()
                    } else {
                        div()
                            .w(px(192.))
                            .h(px(192.))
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
                                    .child("На телефоне: Настройки → Connect → «Сканировать QR»"),
                            )
                            .child(div().text_xs().text_color(theme::text_muted()).child(ttl_note)),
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
                                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                                uri_copy.clone(),
                                            ));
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
                let copy_code = spake_pretty.unwrap_or_default();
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
                                    .child(div().flex_1().min_w_0().child(self.render_input_box(
                                        "ov_pair_spake_in",
                                        ActiveField::ConnectSpakeCode,
                                        &self.connect_spake_code_input,
                                        "XXXX-XXXX",
                                        cx,
                                    )))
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
                                            if let Some(txt) =
                                                cx.read_from_clipboard().and_then(|c| c.text())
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
        };

        surf.card().child(pair_tabs).child(
            div()
                .relative()
                .top(px(self.s(6.0) * (1.0 - theme::smoothstep(self.connect_pair_anim))))
                .opacity(theme::smoothstep(self.connect_pair_anim))
                .child(tab_panel),
        )
    }

    // ─────────────────────────── Layer-2: Cloud Sync E2E ───────────────────────────

    fn render_l2_cloud_sync(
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
            "Объединяет статистику, теги, оценки, пресеты Волны и настройки между устройствами"
                .to_string()
        };

        let backend_seg_motion = SelectionTrack::new("settings_sync_backend_motion");
        let mut backend_seg = surf.seg_track(&backend_seg_motion);
        for (id, mode) in [
            ("sync_mode_off", CloudSyncBackend::Disabled),
            ("sync_mode_nostr", CloudSyncBackend::Nostr),
            ("sync_mode_dav", CloudSyncBackend::WebDav),
        ] {
            let active = self.sync_backend == mode;
            backend_seg = backend_seg.child(self.render_seg_btn(
                &backend_seg_motion,
                id,
                mode.label(),
                active,
                true,
                Box::new(cx.listener(move |this, _, _, cx| {
                    if mode == CloudSyncBackend::Disabled {
                        let prev_backend = this.sync_backend;
                        this.sync_backend = mode;
                        let cfg = this.build_cloud_sync_config();
                        match this.core.save_cloud_sync_config(cfg) {
                            Ok(()) => this.show_toast("Синхронизация выключена"),
                            Err(e) => {
                                this.sync_backend = prev_backend;
                                this.show_toast(format!(
                                    "Не удалось выключить синхронизацию: {e}"
                                ));
                            }
                        }
                        cx.notify();
                        return;
                    }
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
                    cx.notify();
                })),
            ));
        }

        let sync_pairing_uri = if active_backend {
            self.build_cloud_sync_config().to_pairing_uri()
        } else {
            None
        };
        let sync_qr = if active_backend && self.sync_show_qr {
            sync_pairing_uri
                .as_deref()
                .and_then(|uri| cached_qr_matrix(&SYNC_QR_CACHE, uri))
        } else {
            clear_qr_cache(&SYNC_QR_CACHE);
            None
        };

        div()
            .flex()
            .flex_col()
            .gap_3p5()
            .child(
                div()
                    .text_xs()
                    .text_color(if st.last_error.is_some() {
                        theme::danger_red()
                    } else {
                        theme::text_secondary()
                    })
                    .child(status_line),
            )
            .child(backend_seg)
            .child(div().flex().child(self.action_chip(
                "sync_paste_uri_btn",
                "Вставить код переноса из буфера",
                cx.listener(|this, _, _, cx| {
                    let raw = cx
                        .read_from_clipboard()
                        .and_then(|c| c.text())
                        .unwrap_or_default();
                    this.apply_pasted_sync_pairing(&raw, cx);
                }),
            )))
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
                            "Яндекс.Диск (Яндекс 360)",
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
                        .flex()
                        .flex_col()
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
            })
            .when(is_nostr, |d| {
                d.child(
                    div()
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
                                        this.sync_nostr_key =
                                            noctune_core::generate_nostr_sync_key();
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
                                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                                key,
                                            ));
                                            this.show_toast("Ключ скопирован");
                                        }
                                        cx.notify();
                                    }),
                                )),
                        ),
                )
            })
            .when(active_backend, |d| {
                d.child(
                    div()
                        .pt_2()
                        .border_t_1()
                        .border_color(theme::hairline())
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(self.render_toggle_row(
                            "sync_toggle_auto",
                            "sync_auto_tog",
                            "Автосинхронизация",
                            "При запуске и после прослушиваний",
                            self.sync_auto,
                            Box::new(cx.listener(|this, _, _, cx| {
                                let prev = this.sync_auto;
                                this.sync_auto = !prev;
                                let cfg = this.build_cloud_sync_config();
                                if let Err(e) = this.core.save_cloud_sync_config(cfg) {
                                    this.sync_auto = prev;
                                    this.show_toast(format!(
                                        "Не удалось сохранить настройки синка: {e}"
                                    ));
                                }
                                cx.notify();
                            })),
                        ))
                        .child(self.render_toggle_row(
                            "sync_toggle_profile",
                            "sync_profile_tog",
                            "Синхронизировать профиль и настройки",
                            "Теги, оценки, папки, пресеты Волны и интерфейс",
                            self.sync_profile,
                            Box::new(cx.listener(|this, _, _, cx| {
                                let prev = this.sync_profile;
                                this.sync_profile = !prev;
                                let cfg = this.build_cloud_sync_config();
                                if let Err(e) = this.core.save_cloud_sync_config(cfg) {
                                    this.sync_profile = prev;
                                    this.show_toast(format!(
                                        "Не удалось сохранить настройки синка: {e}"
                                    ));
                                }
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
                                    "Проверить",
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
                                            this.show_toast(
                                                "Код переноса синхронизации скопирован",
                                            );
                                            cx.notify();
                                        }),
                                    ))
                                }),
                        )
                        .when_some(sync_qr, |panel, (side, modules)| {
                            panel.child(
                                div()
                                    .p_3()
                                    .rounded(px(10.))
                                    .bg(surf.track_bg)
                                    .border_1()
                                    .border_color(surf.track_border)
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap_2p5()
                                    .child(
                                        div()
                                            .w(px(176.))
                                            .h(px(176.))
                                            .p(px(10.))
                                            .rounded(px(10.))
                                            .bg(rgb(0xffffff))
                                            .child(super::auth::render_qr_canvas(side, modules)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_secondary())
                                            .text_center()
                                            .child("Открой на телефоне: Настройки → Синхронизация → «Сканировать QR»"),
                                    ),
                            )
                        }),
                )
            })
    }

    // ─────────────────────────── Layer-2: Integrations (Compact OBS, NO Preview!) ───────────────────────────

    fn render_l2_integrations(
        &self,
        surf: SettingsSurface,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let s = &self.ui.settings;
        let is_yt_only = self.is_youtube_only();
        let obs_url = crate::stream_widget::url();

        // 1. Discord Rich Presence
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

        // 2. Compact OBS section (toggle + localhost URL + Copy + Обложка/Прогресс — ZERO preview!)
        let obs_card = surf
            .card()
            .child(self.render_toggle_row(
                "set_stream_widget",
                "set_stream_widget_tog",
                "Виджет «Сейчас играет» для OBS",
                "Источник «Браузер» 360 × 120 · только localhost",
                s.stream_widget_enabled,
                Box::new(cx.listener(|this, _, _, cx| {
                    let enabled = !this.ui.settings.stream_widget_enabled;
                    this.set_stream_widget_enabled(enabled, cx);
                })),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(!s.stream_widget_enabled, |d| d.opacity(0.55))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px_3()
                            .py_1p5()
                            .rounded(px(9.))
                            .bg(surf.track_bg)
                            .border_1()
                            .border_color(surf.track_border)
                            .truncate()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child(obs_url.clone()),
                    )
                    .child(
                        div()
                            .id("l2_obs_copy_url")
                            .px_3()
                            .py_1p5()
                            .rounded(px(9.))
                            .bg(theme::text_primary())
                            .hover(|st| st.opacity(0.88))
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::bg_outer())
                            .whitespace_nowrap()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    obs_url.clone(),
                                ));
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
                    .when(!s.stream_widget_enabled, |d| d.opacity(0.45))
                    .child(self.render_inline_toggle(
                        "set_stream_widget_cover",
                        "set_stream_widget_cover_tog",
                        "Обложка",
                        s.stream_widget_show_cover,
                        false,
                        Box::new(cx.listener(|this, _, _, cx| {
                            let enabled = !this.ui.settings.stream_widget_show_cover;
                            this.ui.settings.stream_widget_show_cover = enabled;
                            this.core.mutate_settings(|settings| {
                                settings.stream_widget_show_cover = enabled
                            });
                            cx.notify();
                        })),
                    ))
                    .child(self.render_inline_toggle(
                        "set_stream_widget_progress",
                        "set_stream_widget_progress_tog",
                        "Прогресс",
                        s.stream_widget_show_progress,
                        false,
                        Box::new(cx.listener(|this, _, _, cx| {
                            let enabled = !this.ui.settings.stream_widget_show_progress;
                            this.ui.settings.stream_widget_show_progress = enabled;
                            this.core.mutate_settings(|settings| {
                                settings.stream_widget_show_progress = enabled
                            });
                            cx.notify();
                        })),
                    )),
            );

        // 3. Ynison + Windows Tray / macOS Menu Bar
        let show_sys = !is_yt_only || cfg!(target_os = "windows") || cfg!(target_os = "macos");
        let sys_card = show_sys.then(|| {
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
                .when(!is_yt_only, |d| {
                    d.child(self.render_toggle_row(
                        "set_yn",
                        "set_yn_tog",
                        "Проверка устройств Яндекса (Ynison)",
                        "Показывает, где сейчас открыта Яндекс Музыка (только просмотр)",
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
                .when(cfg!(target_os = "windows"), |d| {
                    d.child(self.render_toggle_row(
                        "set_tray",
                        "set_tray_tog",
                        "Скрывать в трей при закрытии окна",
                        "Оставляет Noctune в области уведомлений Windows",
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
                        "Обложка, название, артист и кнопки в Menu Bar",
                        s.macos_menubar_widget,
                        Box::new(cx.listener(|this, _, _, cx| {
                            let next = !this.ui.settings.macos_menubar_widget;
                            this.core.set_macos_menubar_widget(next);
                            this.ui.settings.macos_menubar_widget = next;
                            cx.notify();
                        })),
                    ))
                })
        });

        div()
            .flex()
            .flex_col()
            .gap_3p5()
            .child(discord_card)
            .child(obs_card)
            .when_some(sys_card, |d, card| d.child(card))
    }

    // ─────────────────────────── Layer-2: Seasonal ───────────────────────────

    fn render_l2_seasonal(
        &self,
        surf: SettingsSurface,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let s = &self.ui.settings;
        let in_holiday_season =
            noctune_cache::AppSettings::is_holiday_event(chrono::Local::now().date_naive());

        let seas_tile = |id: &'static str,
                         tog_id: &'static str,
                         label: &'static str,
                         checked: bool,
                         dimmed: bool,
                         on_click: SettingsClickFn| {
            div()
                .id(id)
                .px_3()
                .py_3()
                .rounded(px(11.))
                .bg(surf.card_bg)
                .border_1()
                .border_color(surf.card_border)
                .hover(|st| st.bg(theme::bg_chip_hover()))
                .when(dimmed, |d| d.opacity(0.5))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap_2p5()
                .on_click(move |ev, win, app| on_click(ev, win, app))
                .child(compact_toggle(tog_id, checked))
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
        let coat_motion = SelectionTrack::new("settings_cat_coat_motion");
        let coats = [
            (Ginger, "Рыжий", 0xf49a48),
            (Grey, "Серый", 0x9caec9),
            (White, "Белый", 0xfaf5eb),
            (Black, "Чёрный", 0x383748),
            (Random, "Случайный", 0x91e4cd),
        ];

        div()
            .flex()
            .flex_col()
            .gap_3p5()
            .when(!in_holiday_season, |d| {
                d.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded(px(10.))
                        .bg(surf.track_bg)
                        .border_1()
                        .border_color(surf.track_border)
                        .text_xs()
                        .text_color(theme::text_secondary())
                        .child("Сейчас вне сезона — эффекты автоматически появятся с 15 декабря по 15 января."),
                )
            })
            .child(
                div()
                    .grid()
                    .grid_cols(2)
                    .gap_2p5()
                    .child(seas_tile(
                        "l2_seas_lights",
                        "l2_seas_lights_tog",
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
                        "l2_seas_snow",
                        "l2_seas_snow_tog",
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
                        "l2_seas_tree",
                        "l2_seas_tree_tog",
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
                        "l2_seas_cat",
                        "l2_seas_cat_tog",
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
                surf.card()
                    .when(!s.holiday_lights || !s.holiday_cat_repairs, |d| {
                        d.opacity(0.55)
                    })
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_secondary())
                            .child("Окрас кота-помощника"),
                    )
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(coat_motion.indicator(
                                theme::with_alpha(surf.accent, 0.12),
                                surf.accent,
                                1.0,
                                24.0,
                            ))
                            .children(coats.into_iter().enumerate().map(
                                |(i, (coat, label, swatch))| {
                                    let selected = s.holiday_cat_coat == coat;
                                    let key = SharedString::from(format!("l2_seas_coat_{i}"));
                                    div()
                                        .id(key.clone())
                                        .relative()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .px_3()
                                        .py_1p5()
                                        .rounded_full()
                                        .bg(if selected {
                                            rgba(0x00000000).into()
                                        } else {
                                            theme::bg_chip()
                                        })
                                        .border_1()
                                        .border_color(rgba(0x00000000))
                                        .when(selected, |el| el.child(coat_motion.marker(key.clone())))
                                        .hover(move |st| {
                                            if selected {
                                                st
                                            } else {
                                                st.bg(theme::bg_chip_hover())
                                            }
                                        })
                                        .cursor_pointer()
                                        .text_xs()
                                        .child(
                                            div()
                                                .size(px(12.))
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
                                        .with_spring(
                                            SharedString::from(format!("{key}_selection_ink")),
                                            selection_ink_motion(selected),
                                            |el, progress| el.text_color(theme::lerp_hsla(
                                                theme::text_secondary(), theme::text_primary(), progress,
                                            )),
                                        )
                                },
                            )),
                    ),
            )
    }

    // ─────────────────────────── Layer-2: Storage ───────────────────────────

    fn render_l2_storage(
        &self,
        surf: SettingsSurface,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let s = &self.ui.settings;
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

        let limit_seg_motion = SelectionTrack::new("settings_storage_limit_motion");
        let mut limit_seg = surf.seg_track(&limit_seg_motion);
        for (mb, label) in [
            (256u64, "256 МБ"),
            (512, "512 МБ"),
            (1024, "1 ГБ"),
            (2048, "2 ГБ"),
            (4096, "4 ГБ"),
        ] {
            let active = s.max_cache_mb == mb;
            limit_seg = limit_seg.child(self.render_seg_btn(
                &limit_seg_motion,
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

        surf.card()
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::text_primary())
                            .child("Занято на диске"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(surf.accent)
                            .child(if self.cache_usage.is_some() {
                                format!("{total_mb:.1} МБ / {} МБ", s.max_cache_mb)
                            } else {
                                "Подсчёт…".to_string()
                            }),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .h(px(7.))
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
                    .text_color(theme::text_secondary())
                    .child(if self.cache_usage.is_some() {
                        format!("Обложки: {cov_mb:.1} МБ  ·  Офлайн-треки: {off_mb:.1} МБ")
                    } else {
                        "Подсчёт размера кеша…".to_string()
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
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_secondary())
                            .child("Лимит кэша"),
                    )
                    .child(limit_seg),
            )
            .child(
                div()
                    .pt_2()
                    .border_t_1()
                    .border_color(theme::hairline())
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
            )
    }

    // ─────────────────────────── Layer-2: System (Updates, Diagnostics, Account) ───────────────────────────

    fn start_install_update(
        &mut self,
        info: updater::UpdateInfo,
        is_prerelease: bool,
        cx: &mut Context<Self>,
    ) {
        if self.update_progress.is_some() || self.update_checking || self.prerelease_checking {
            return;
        }
        self.update_progress = Some(0.0);
        self.prerelease_installing = is_prerelease;
        if is_prerelease {
            self.prerelease_status_msg = Some(format!("Скачиваю v{}…", info.version));
        } else {
            self.update_status_msg = Some(format!("Скачиваю {}...", info.asset_name));
        }
        let c = self.core.clone();
        self.rt.spawn(async move {
            c.install_update(info).await;
        });
        cx.notify();
    }

    pub(super) fn check_prereleases(&mut self, cx: &mut Context<Self>) {
        if !self.ui.settings.beta_updates_enabled
            || self.prerelease_checking
            || self.update_checking
            || self.update_progress.is_some()
        {
            return;
        }
        self.prerelease_checking = true;
        self.available_prerelease = None;
        self.prerelease_status_msg = Some("Проверяю тестовые версии…".into());
        let task = self.rt.spawn(updater::check_for_prerelease());
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.prerelease_checking = false;
                if !this.ui.settings.beta_updates_enabled {
                    this.available_prerelease = None;
                    this.prerelease_status_msg = Some("Тестовые обновления отключены".into());
                    cx.notify();
                    return;
                }
                match result {
                    Ok(Ok(updater::UpdateCheckOutcome::Available(info))) => {
                        this.prerelease_status_msg = Some(format!("Доступна тестовая версия v{}", info.version));
                        this.available_prerelease = Some(info);
                    }
                    Ok(Ok(updater::UpdateCheckOutcome::UpToDate)) => {
                        this.prerelease_status_msg = Some("Нет более новых тестовых версий".into());
                    }
                    Ok(Ok(updater::UpdateCheckOutcome::PendingPlatformAsset { version })) => {
                        this.prerelease_status_msg = Some(format!("Версия v{version} опубликована, сборка для этой ОС ещё готовится"));
                    }
                    Ok(Err(err)) => {
                        this.prerelease_status_msg = Some(format!("Ошибка проверки: {err}"));
                    }
                    Err(err) => {
                        this.prerelease_status_msg = Some(format!("Не удалось завершить проверку: {err}"));
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn toggle_beta_updates(&mut self, cx: &mut Context<Self>) {
        if self.ui.settings.beta_updates_enabled {
            self.ui.settings.beta_updates_enabled = false;
            self.core.set_beta_updates_enabled(false);
            self.available_prerelease = None;
            self.prerelease_status_msg = Some("Тестовые обновления отключены".into());
            self.beta_consent_open = false;
        } else {
            self.beta_consent_open = true;
        }
        cx.notify();
    }

    fn accept_beta_updates(&mut self, cx: &mut Context<Self>) {
        self.ui.settings.beta_updates_enabled = true;
        self.core.set_beta_updates_enabled(true);
        self.beta_consent_open = false;
        self.check_prereleases(cx);
    }

    fn render_l2_system(
        &self,
        surf: SettingsSurface,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_yt_only = self.is_youtube_only();
        let beta_enabled = self.ui.settings.beta_updates_enabled;
        let copy_report_fn = self.trigger_copy_debug_report(cx);

        let updates_card = surf
            .card()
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
                            .child(format!("Обновления · v{}", updater::CURRENT_VERSION)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child(
                                self.update_status_msg
                                    .clone()
                                    .unwrap_or_else(|| "Проверка новых релизов Noctune".into()),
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
                        let label: String = if self.update_progress.is_some() {
                            if self.prerelease_installing {
                                "Сначала дождись установки…".into()
                            } else {
                                format!(
                                    "Установка {:.0}%…",
                                    self.update_progress.filter(|v| v.is_finite()).unwrap_or(0.0)
                                        * 100.0
                                )
                            }
                        } else if self.prerelease_checking {
                            "Проверяю тестовые версии…".into()
                        } else if self.update_checking {
                            "Проверяю обновления…".into()
                        } else {
                            "Установить и перезапустить".into()
                        };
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
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.start_install_update(upd.clone(), false, cx);
                                }))
                                .child(label),
                        )
                    })
                    .child(self.action_chip(
                        "set_check_upd",
                        if self.update_checking {
                            "Проверяю…"
                        } else {
                            "Проверить обновления"
                        },
                        cx.listener(|this, _, _, cx| {
                            if this.update_checking
                                || this.prerelease_checking
                                || this.update_progress.is_some()
                            {
                                return;
                            }
                            this.update_checking = true;
                            this.update_status_msg = Some("Проверяю наличие обновлений…".into());
                            let c = this.core.clone();
                            this.rt.spawn(async move {
                                c.check_for_updates(false).await;
                            });
                            cx.notify();
                        }),
                    ))
                    .child(self.action_chip(
                        "set_release_history",
                        "История релизов",
                        cx.listener(|this, _, _, cx| {
                            let tag = this
                                .available_update
                                .as_ref()
                                .map(|u| u.tag.clone())
                                .unwrap_or_else(|| format!("v{}", updater::CURRENT_VERSION));
                            this.load_news(tag, cx);
                            cx.notify();
                        }),
                    )),
            )
            .child(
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
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::text_primary())
                                    .child("Тестирование · Pre-release"),
                            )
                            .child(
                                div()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_full()
                                    .bg(theme::with_alpha(surf.accent, 0.14))
                                    .text_xs()
                                    .text_color(surf.accent)
                                    .child("BETA"),
                            ),
                    )
                    .child(
                        div()
                            .id("beta_updates_toggle_row")
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_beta_updates(cx);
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
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::text_primary())
                                            .child("Получать beta-обновления"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme::text_secondary())
                                            .child(if beta_enabled {
                                                "Тестирование включено · можно отключить в любой момент"
                                            } else {
                                                "Тестовые сборки могут быть нестабильными"
                                            }),
                                    ),
                            )
                            .child(compact_toggle("beta_updates_toggle", beta_enabled)),
                    )
                    .when(beta_enabled, |d| {
                        d.when_some(self.prerelease_status_msg.clone(), |d, msg| {
                            d.child(div().text_xs().text_color(theme::text_secondary()).child(msg))
                        })
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(self.action_chip(
                                "set_check_prerelease",
                                if self.prerelease_checking { "Проверяю…" } else { "Проверить тестовые версии" },
                                cx.listener(|this, _, _, cx| {
                                    this.check_prereleases(cx);
                                }),
                            ))
                            .when_some(self.available_prerelease.clone(), |d, upd| {
                                let label = if self.update_progress.is_some() {
                                    if self.prerelease_installing {
                                        format!(
                                            "Установка {:.0}%…",
                                            self.update_progress
                                                .filter(|v| v.is_finite())
                                                .unwrap_or(0.0)
                                                * 100.0,
                                        )
                                    } else {
                                        "Сначала дождись установки…".into()
                                    }
                                } else if self.prerelease_checking {
                                    "Проверяю тестовые версии…".into()
                                } else if self.update_checking {
                                    "Проверяю стабильные обновления…".into()
                                } else {
                                    format!("Установить v{} и перезапустить", upd.version)
                                };
                                d.child(
                                    div()
                                        .id("set_install_prerelease")
                                        .px_3p5()
                                        .py_1p5()
                                        .rounded_full()
                                        .bg(surf.accent)
                                        .hover(|st| st.bg(theme::accent_gold_hover()))
                                        .cursor_pointer()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::text_on_accent())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.start_install_update(upd.clone(), true, cx);
                                        }))
                                        .child(label),
                                )
                            }),
                    )
                    }),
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

        let diagnostics_card = surf
            .card()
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
                            .child("Диагностика и отладка"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .child(format!(
                                "Собирает состояние плеера, {}, аудио и последние логи (токены вырезаются).",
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
                    .child(self.action_chip(
                        "debug_hud",
                        if self.debug_hud.is_some() {
                            "Скрыть показатели · F8"
                        } else {
                            "Показать FPS и нагрузку · F8"
                        },
                        cx.listener(|this, _, window, cx| this.toggle_debug_hud(window, cx)),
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
                            let core = this.core.clone();
                            let task = this.rt.spawn_blocking(move || {
                                let report = core.save_debug_report()?;
                                reveal_debug_report(&report.path, false);
                                Ok::<_, anyhow::Error>(report.path)
                            });
                            cx.spawn(async move |this, cx| {
                                let res = task.await;
                                let _ = this.update(cx, |this, cx| {
                                    match res {
                                        Ok(Ok(path)) => {
                                            let fname = path
                                                .file_name()
                                                .and_then(|n| n.to_str())
                                                .unwrap_or("report.txt");
                                            this.show_toast(format!(
                                                "Дебаг-отчёт сохранён: {fname}"
                                            ));
                                        }
                                        Ok(Err(e)) => {
                                            this.show_toast(format!(
                                                "Не удалось сохранить дебаг-отчёт: {e}"
                                            ));
                                        }
                                        Err(e) => {
                                            this.show_toast(format!(
                                                "Не удалось сохранить дебаг-отчёт: {e}"
                                            ));
                                        }
                                    }
                                    cx.notify();
                                });
                            })
                            .detach();
                        }),
                    ))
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
                            let core = this.core.clone();
                            let task = this.rt.spawn_blocking(move || {
                                let report = core.save_debug_report()?;
                                reveal_debug_report(&report.path, true);
                                Ok::<_, anyhow::Error>(())
                            });
                            cx.spawn(async move |this, cx| {
                                let res = task.await;
                                let _ = this.update(cx, |this, cx| {
                                    match res {
                                        Ok(Ok(())) => {
                                            this.show_toast(
                                                "Проверь отчёт и перетащи его из папки в описание ошибки",
                                            );
                                        }
                                        Ok(Err(e)) => {
                                            this.show_toast(format!(
                                                "Не удалось сохранить отчёт: {e}"
                                            ));
                                        }
                                        Err(e) => {
                                            this.show_toast(format!(
                                                "Не удалось сохранить отчёт: {e}"
                                            ));
                                        }
                                    }
                                    cx.notify();
                                });
                            })
                            .detach();
                        }),
                    )),
            );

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

        let account_card = surf
            .card()
            .child(
                div()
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
                            .gap_0p5()
                            .child(
                                div()
                                    .text_sm()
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
                            this.clear_settings_transient_state();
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
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.confirm_logout {
                                        this.confirm_logout = false;
                                        this.settings_open = false;
                                        this.settings_overlay = None;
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
            );

        div()
            .flex()
            .flex_col()
            .gap_3p5()
            .child(updates_card)
            .child(diagnostics_card)
            .child(account_card)
    }
}

#[cfg(test)]
mod tests {
    use super::super::types::SettingsOverlay;
    use super::{
        Layer2Layout, SEARCH_CATALOG, bg_preset_short_label, cache_fill_ratio,
        count_active_seasonal_effects, layer2_layout, settings_search_matches,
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
        // Every major user query hits at least one catalog item.
        for q in [
            "vsync",
            "obs",
            "discord",
            "прокси",
            "qr",
            "webdav",
            "снег",
            "кэш",
            "f8",
        ] {
            assert!(
                SEARCH_CATALOG
                    .iter()
                    .any(|it| settings_search_matches(q, it.title, it.subtitle, it.keywords)),
                "expected catalog match for query {q}"
            );
        }
    }

    #[test]
    fn all_eight_layer2_overlays_have_expected_sheet_geometry() {
        assert_eq!(
            layer2_layout(SettingsOverlay::YouTube),
            Layer2Layout::CenteredSheet(560)
        );
        assert_eq!(
            layer2_layout(SettingsOverlay::YouTubeTransport),
            Layer2Layout::CenteredSheet(520)
        );
        assert_eq!(
            layer2_layout(SettingsOverlay::CloudSync),
            Layer2Layout::CenteredSheet(560)
        );
        assert_eq!(
            layer2_layout(SettingsOverlay::Connect),
            Layer2Layout::CenteredSheet(560)
        );
        assert_eq!(
            layer2_layout(SettingsOverlay::Integrations),
            Layer2Layout::CenteredSheet(520)
        );
        assert_eq!(
            layer2_layout(SettingsOverlay::Seasonal),
            Layer2Layout::CenteredSheet(520)
        );
        assert_eq!(
            layer2_layout(SettingsOverlay::Storage),
            Layer2Layout::CenteredSheet(520)
        );
        assert_eq!(
            layer2_layout(SettingsOverlay::System),
            Layer2Layout::CenteredSheet(520)
        );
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
