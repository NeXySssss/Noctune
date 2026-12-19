//! Settings screen (M14): frameless Monolith sections, swatch accent row, devices, winter, and Android Auto status.

#[path = "classic/settings.rs"]
pub(crate) mod classic;

use crate::state::{
    eq_preset_ru, render_snapshot, ChoiceEntry, ChoiceValue, LibrarySubTab, MobileState, NavRoute,
    UiAction,
};
use crate::theme::{srgb, srgba, ThemePalette};
use crate::widgets::primitives::{set_switch_visual, tint, tint_with_border};
use crate::widgets::touch_pad::tapped;
use crate::{metrics, runtime};
use makepad_widgets::*;
use noctune_api::AudioQuality;
use noctune_cache::palette::{ACCENT_PRESETS, BG_PRESETS};
use noctune_cache::settings::CatCoat;
use noctune_cache::AppSettings;
use noctune_core::PlayerCore;

pub const COATS: [(CatCoat, &str); 5] = [
    (CatCoat::Ginger, "Рыжий"),
    (CatCoat::Grey, "Серый"),
    (CatCoat::White, "Белый"),
    (CatCoat::Black, "Чёрный"),
    (CatCoat::Random, "Случайный"),
];

pub const QUALITIES: [(AudioQuality, &str); 3] = [
    (AudioQuality::Lossless, "FLAC"),
    (AudioQuality::High, "320 кбит/с"),
    (AudioQuality::Standard, "192 кбит/с"),
];

const SWITCH_IDS: [&[LiveId]; 9] = [
    ids!(btn_norm_toggle),
    ids!(pref_motion),
    ids!(pref_follow),
    ids!(pref_ynison),
    ids!(pref_stats),
    ids!(pref_measure),
    ids!(pref_snow),
    ids!(pref_lights),
    ids!(pref_cat),
];

const HEADING_IDS: [&[LiveId]; 4] = [
    ids!(settings_heading_audio),
    ids!(settings_heading_theme),
    ids!(settings_heading_storage),
    ids!(settings_heading_winter),
];

const PREF_IDS: [&[LiveId]; 23] = [
    ids!(pref_interface),
    ids!(pref_quality),
    ids!(btn_norm_toggle),
    ids!(pref_fade),
    ids!(open_eq),
    ids!(pref_accent),
    ids!(pref_bg),
    ids!(pref_reset_colors),
    ids!(pref_motion),
    ids!(pref_follow),
    ids!(pref_offset),
    ids!(pref_offline),
    ids!(pref_budget),
    ids!(pref_clear),
    ids!(pref_ynison),
    ids!(pref_stats),
    ids!(pref_measure),
    ids!(pref_snow),
    ids!(pref_lights),
    ids!(pref_cat),
    ids!(pref_coat),
    ids!(pref_notifications),
    ids!(service_info),
];

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.SettingsPage = ScrollYView{
        visible: false
        width: Fill height: Fill
        flow: Down
        show_bg: true
        draw_bg.color: #x08080a

        View{
            width: Fill height: Fit
            flow: Down spacing: 4
            padding: Inset{left: 24 right: 24 top: 16 bottom: 32}

            View{
                width: Fill height: Fit
                padding: Inset{bottom: 10}
                flow: Right align: Align{y: 0.5}
                settings_title := Label{
                    width: Fill padding: 0
                    text: "Настройки"
                    max_lines: 1 text_overflow: Ellipsis
                    draw_text.color: #xf3efe8
                    draw_text.text_style: theme.font_bold{font_size: 20.0}
                }
                settings_version := Label{
                    width: Fit padding: 0
                    text: "0.8.1"
                    draw_text.color: #x8a8680
                    draw_text.text_style: theme.font_code{font_size: 8.25}
                }
            }

            account_card := RoundedView{
                width: Fill height: Fit
                margin: Inset{bottom: 6}
                padding: Inset{left: 16 right: 10 top: 10 bottom: 10}
                flow: Right spacing: 10
                align: Align{y: 0.5}
                draw_bg.color: #x111114
                draw_bg.border_radius: 6.0
                draw_bg.border_size: 0.0
                draw_bg.border_color: #x00000000

                View{
                    width: Fill height: Fit
                    flow: Down spacing: 2
                    account_kicker := Label{
                        padding: 0
                        text: "ЯНДЕКС ID"
                        draw_text.color: #x8a8680
                        draw_text.text_style: theme.font_code{font_size: 8.25}
                    }
                    account_label := Label{
                        width: Fill padding: 0
                        max_lines: 1 text_overflow: Ellipsis
                        text: "Мой профиль"
                        draw_text.color: #xf3efe8
                        draw_text.text_style: theme.font_bold{font_size: 11.25}
                    }
                }
                btn_account_action := TabItem{
                    width: Fit height: 48
                    content := View{
                        width: Fit height: Fill
                        padding: Inset{left: 10 right: 6}
                        align: Center
                        label := Label{
                            padding: 0
                            text: "Выйти"
                            draw_text.color: #x9c9891
                            draw_text.text_style: theme.font_regular{font_size: 9.75}
                        }
                    }
                    press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Аккаунт Яндекс ID" }
                }
            }

            settings_heading_audio := SettingsHeading{ text: "ЗВУК" }
            pref_quality := Preference{
                pref_col.row.title_col.name.text: "Качество звука"
                pref_col.row.value.text: "FLAC"
                press_pad.a11y_name: "Качество звука"
            }
            btn_norm_toggle := TogglePreference{
                pref_col.row.title_col.name.text: "Выровнять громкость"
                press_pad.a11y_name: "Выровнять громкость"
            }
            pref_fade := Preference{
                pref_col.row.title_col.name.text: "Кроссфейд"
                pref_col.row.value.text: "0 с"
                press_pad.a11y_name: "Кроссфейд"
            }
            open_eq := Preference{
                pref_col.row.title_col.name.text: "Эквалайзер (32 полосы)"
                pref_col.row.value.text: "Ровно"
                pref_col.pref_div.visible: false
                press_pad.a11y_name: "Эквалайзер"
            }

            settings_heading_theme := SettingsHeading{ text: "ОФОРМЛЕНИЕ И ТЕКСТ" }
            pref_interface := Preference{
                pref_col.row.title_col.name.text: "Интерфейс"
                pref_col.row.value.text: "Monolith"
                press_pad.a11y_name: "Интерфейс"
            }
            pref_accent := Preference{
                pref_col.row.title_col.name.text: "Акцент"
                pref_col.row.swatch.visible: true
                pref_col.row.value.text: "Янтарь"
                press_pad.a11y_name: "Акцент"
            }
            pref_bg := Preference{
                pref_col.row.title_col.name.text: "Фон"
                pref_col.row.value.width: Fit
                pref_col.row.value.text: "Monolith OLED"
                press_pad.a11y_name: "Фон"
            }
            pref_reset_colors := Preference{
                pref_col.row.title_col.name.text: "Цвета по умолчанию"
                pref_col.row.value.text: "Сбросить"
                press_pad.a11y_name: "Цвета по умолчанию"
            }
            pref_motion := TogglePreference{
                pref_col.row.title_col.name.text: "Меньше движения"
                press_pad.a11y_name: "Меньше движения"
            }
            motion_hint := Note{
                visible: false
                padding: Inset{top: 2 bottom: 4}
                text: "Снег и анимация кота приостановлены."
            }
            pref_follow := TogglePreference{
                pref_col.row.title_col.name.text: "Следить за текстом"
                press_pad.a11y_name: "Следить за текстом"
            }
            pref_offset := Preference{
                pref_col.row.title_col.name.text: "Сдвиг текста"
                pref_col.row.value.text: "0 мс"
                pref_col.pref_div.visible: false
                press_pad.a11y_name: "Сдвиг текста"
            }

            settings_heading_storage := SettingsHeading{ text: "ПАМЯТЬ И УСТРОЙСТВА" }
            pref_offline := Preference{
                pref_col.row.title_col.name.text: "Загрузки"
                pref_col.row.value.text: "—"
                press_pad.a11y_name: "Загрузки"
            }
            pref_budget := Preference{
                pref_col.row.title_col.name.text: "Лимит обложек"
                pref_col.row.value.text: "1024 МБ"
                press_pad.a11y_name: "Лимит обложек"
            }
            pref_clear := Preference{
                pref_col.row.title_col.name.text: "Очистить кэш"
                pref_col.row.value.text: "—"
                press_pad.a11y_name: "Очистить кэш"
            }
            pref_ynison := TogglePreference{
                pref_col.row.title_col.name.text: "Устройства Яндекса"
                pref_col.row.title_col.sub.visible: false
                pref_col.row.title_col.sub.text: ""
                press_pad.a11y_name: "Устройства Яндекса"
            }
            pref_stats := TogglePreference{
                pref_col.row.title_col.name.text: "История для итогов"
                press_pad.a11y_name: "История для итогов"
            }
            pref_measure := TogglePreference{
                pref_col.row.title_col.name.text: "Диагностика"
                pref_col.pref_div.visible: false
                press_pad.a11y_name: "Диагностика"
            }
            perf_status := Note{
                visible: false
                padding: Inset{top: 2 bottom: 4}
                max_lines: 3 text_overflow: Ellipsis
                text: ""
            }

            settings_heading_winter := SettingsHeading{ text: "ЗИМНИЕ ЭФФЕКТЫ И ANDROID AUTO" }
            pref_snow := TogglePreference{
                pref_col.row.title_col.name.text: "Снег"
                press_pad.a11y_name: "Снег"
            }
            pref_lights := TogglePreference{
                pref_col.row.title_col.name.text: "Гирлянда"
                press_pad.a11y_name: "Гирлянда"
            }
            pref_cat := TogglePreference{
                pref_col.row.title_col.name.text: "Кот чинит лампочки"
                press_pad.a11y_name: "Кот чинит лампочки"
            }
            pref_coat := Preference{
                pref_col.row.title_col.name.text: "Окрас кота"
                pref_col.row.value.text: "Рыжий"
                press_pad.a11y_name: "Окрас кота"
            }
            pref_notifications := Preference{
                pref_col.row.title_col.name.text: "Уведомления"
                pref_col.row.value.text: "Android"
                press_pad.a11y_name: "Уведомления"
            }
            service_info := Preference{
                pref_col.row.title_col.name.text: "Android Auto · Фон"
                pref_col.row.value.text: "АВТО"
                pref_col.row.disclosure.visible: false
                pref_col.pref_div.visible: false
                press_pad.a11y_name: "Android Auto"
            }
            winter_note := Note{
                padding: Inset{top: 8}
                text: "Гирлянда работает с 15 декабря по 15 января. Рыбка возвращает кота. Кэш обложек не удаляет скачанную музыку."
            }
        }
    }
}

pub(crate) fn color_picker_action(current: &str) -> UiAction {
    UiAction::OpenChoices {
        title: "Цвет акцента".into(),
        hint: String::new(),
        options: ACCENT_PRESETS
            .iter()
            .map(|p| ChoiceEntry::new(ChoiceValue::Accent(p.id), p.label, p.id == current))
            .collect(),
    }
}

pub(crate) fn quality_picker_action(current: AudioQuality) -> UiAction {
    UiAction::OpenChoices {
        title: "Качество звука".into(),
        hint: "Применится при следующей загрузке трека.".into(),
        options: QUALITIES
            .into_iter()
            .map(|(q, label)| {
                ChoiceEntry::new(
                    ChoiceValue::Quality(q),
                    if q == AudioQuality::Lossless {
                        "FLAC без потерь"
                    } else {
                        label
                    },
                    q == current,
                )
            })
            .collect(),
    }
}

pub(crate) fn sync_preferences(
    ui: &WidgetRef,
    cx: &mut Cx,
    s: &AppSettings,
    metrics_enabled: bool,
    perf_summary: Option<&str>,
) {
    if crate::screens::is_classic(ui, cx) {
        classic::sync_preferences(ui, cx, s, metrics_enabled, perf_summary);
        return;
    }
    render_snapshot().write().reduce_motion = s.mobile_reduce_motion;
    let accent = ACCENT_PRESETS
        .iter()
        .find(|p| p.id == s.theme_accent)
        .unwrap_or(&ACCENT_PRESETS[0]);
    let bg = BG_PRESETS
        .iter()
        .find(|p| p.id == s.theme_bg)
        .unwrap_or(&BG_PRESETS[0]);
    let coat_label = COATS
        .iter()
        .find(|c| c.0 == s.holiday_cat_coat)
        .map(|c| c.1)
        .unwrap_or(COATS[0].1);
    let quality_label = QUALITIES
        .iter()
        .find(|q| q.0 == s.quality)
        .map(|q| q.1)
        .unwrap_or(QUALITIES[0].1);

    for (id, enabled) in [
        (ids!(pref_snow), s.snow_effect),
        (ids!(pref_lights), s.holiday_lights),
        (ids!(pref_cat), s.holiday_cat_repairs),
        (ids!(pref_motion), s.mobile_reduce_motion),
        (ids!(pref_follow), s.mobile_follow_lyrics),
        (ids!(pref_stats), s.modules.listening_stats),
        (ids!(pref_ynison), s.ynison_enabled),
        (ids!(btn_norm_toggle), s.normalization),
        (ids!(pref_measure), metrics_enabled),
    ] {
        set_switch_visual(ui, cx, id, enabled);
    }

    ui.label(cx, ids!(motion_hint))
        .set_visible(cx, s.mobile_reduce_motion);

    let perf_label = ui.label(cx, ids!(perf_status));
    perf_label.set_visible(cx, metrics_enabled);
    if metrics_enabled {
        perf_label.set_text(
            cx,
            perf_summary.unwrap_or("Диагностика активна (обновление каждые 5 с)"),
        );
    }

    for (id, value) in [
        (ids!(pref_accent.value), accent.label),
        (ids!(pref_bg.value), bg.label),
        (ids!(pref_coat.value), coat_label),
        (ids!(pref_quality.value), quality_label),
        (
            ids!(open_eq.value),
            if s.eq.enabled {
                eq_preset_ru(&s.eq.preset_name)
            } else {
                "Выкл"
            },
        ),
    ] {
        ui.label(cx, id).set_text(cx, value);
    }
    let accent_col = srgb(accent.primary_hex);
    ui.label(cx, ids!(pref_accent.value))
        .set_text_color(cx, accent_col);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(pref_accent)).widget(cx, ids!(swatch)),
        accent_col,
        srgba(0xffffff, 0.30),
    );
    ui.label(cx, ids!(open_eq.value))
        .set_text_color(cx, accent_col);
    ui.label(cx, ids!(pref_offset.value))
        .set_text(cx, &format!("{} мс", s.mobile_lyrics_offset_ms));
    ui.label(cx, ids!(pref_fade.value))
        .set_text(cx, &format!("{} с", s.crossfade_secs));
    ui.label(cx, ids!(pref_budget.value))
        .set_text(cx, &format!("{} МБ", s.max_cache_mb));
}

pub(crate) fn sync(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    core: Option<&PlayerCore>,
) {
    if state.interface == crate::state::MobileInterface::Classic {
        classic::sync(ui, cx, state, core);
        return;
    }
    if let Some((covers, offline)) = state.storage_sizes {
        for (id, bytes) in [
            (ids!(pref_clear.value), covers),
            (ids!(pref_offline.value), offline),
        ] {
            ui.label(cx, id)
                .set_text(cx, &format!("{:.1} МБ", bytes as f64 / 1_048_576.0));
        }
    }

    if let Some(core) = core {
        let st = core.state.read();
        if state.route == NavRoute::Settings {
            let acc_txt = if let Some(acc) = &st.account {
                let name = acc
                    .account
                    .display_name
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&acc.account.login);
                name.to_owned()
            } else if state.local_access {
                "Без сети".into()
            } else {
                "Вы не вошли".into()
            };
            ui.label(cx, ids!(account_label)).set_text(cx, &acc_txt);
            ui.label(cx, ids!(btn_account_action.label)).set_text(
                cx,
                if st.account.is_some() {
                    "Выйти"
                } else {
                    "Войти"
                },
            );

            let yn_row = ui.widget(cx, ids!(pref_ynison));
            let yn_sub = yn_row.label(cx, ids!(pref_col.row.title_col.sub));
            yn_sub.set_visible(cx, st.settings.ynison_enabled);
            if st.settings.ynison_enabled {
                let message = st
                    .ynison
                    .as_ref()
                    .map(|snap| {
                        let name = snap
                            .active_device_name
                            .as_deref()
                            .unwrap_or("Нет активного устройства");
                        format!(
                            "{name} · {} · {}",
                            if snap.paused { "Пауза" } else { "Играет" },
                            crate::state::plural_ru(
                                snap.device_count as usize,
                                "устройство",
                                "устройства",
                                "устройств"
                            )
                        )
                    })
                    .unwrap_or_else(|| "Нет данных об устройствах".into());
                yn_sub.set_text(cx, &message);
            }

            let svc_row = ui.widget(cx, ids!(service_info));
            let svc_val = svc_row.label(cx, ids!(value));
            let svc_sub = svc_row.label(cx, ids!(pref_col.row.title_col.sub));
            #[cfg(target_os = "android")]
            match state.service_status {
                Some(true) => {
                    svc_val.set_text(cx, "АКТИВЕН");
                    svc_val.set_text_color(cx, state.palette.mint);
                    svc_sub.set_visible(cx, false);
                }
                Some(false) => {
                    svc_val.set_text(cx, "ОЖИДАНИЕ");
                    svc_val.set_text_color(cx, state.palette.text_muted);
                    svc_sub.set_visible(cx, true);
                    svc_sub.set_text(cx, "Запустите музыку, чтобы проверить службу");
                }
                None => {
                    svc_val.set_text(cx, "АВТО");
                    svc_val.set_text_color(cx, state.palette.text_muted);
                    svc_sub.set_visible(cx, false);
                }
            }
            #[cfg(not(target_os = "android"))]
            {
                svc_val.set_text(cx, "АВТО");
                svc_val.set_text_color(cx, state.palette.text_muted);
                svc_sub.set_visible(cx, false);
            }
        }
        sync_preferences(
            ui,
            cx,
            &st.settings,
            state.metrics.enabled,
            state.perf_summary.as_deref(),
        );
    } else {
        let defaults = AppSettings::default();
        sync_preferences(
            ui,
            cx,
            &defaults,
            state.metrics.enabled,
            state.perf_summary.as_deref(),
        );
    }
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    if crate::screens::is_classic(ui, cx) {
        classic::apply_palette(ui, cx, palette);
        return;
    }
    tint(cx, ui.widget(cx, ids!(page_settings)), palette.bg_outer);
    ui.label(cx, ids!(settings_title))
        .set_text_color(cx, palette.ivory);
    ui.label(cx, ids!(settings_version))
        .set_text_color(cx, palette.text_muted);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(account_card)),
        palette.bg_card,
        Vec4f::default(),
    );
    ui.label(cx, ids!(account_kicker))
        .set_text_color(cx, palette.text_muted);
    ui.label(cx, ids!(account_label))
        .set_text_color(cx, palette.ivory);
    ui.label(cx, ids!(btn_account_action.label))
        .set_text_color(cx, palette.text_secondary);

    for id in HEADING_IDS {
        ui.label(cx, id).set_text_color(cx, palette.accent_primary);
    }
    for id in PREF_IDS {
        let pref = ui.widget(cx, id);
        tint(cx, pref.widget(cx, ids!(pref_col.pref_div)), palette.hairline);
        pref.label(cx, ids!(pref_col.row.title_col.name))
            .set_text_color(cx, palette.ivory);
        pref.label(cx, ids!(pref_col.row.title_col.sub))
            .set_text_color(cx, palette.text_secondary);
        pref.label(cx, ids!(value))
            .set_text_color(cx, palette.text_secondary);
    }
    ui.label(cx, ids!(pref_quality.value))
        .set_text_color(cx, palette.mint);
    ui.label(cx, ids!(pref_offline.value))
        .set_text_color(cx, palette.mint);
    ui.label(cx, ids!(open_eq.value))
        .set_text_color(cx, palette.accent_primary);
    ui.label(cx, ids!(pref_accent.value))
        .set_text_color(cx, palette.accent_primary);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(pref_accent)).widget(cx, ids!(swatch)),
        palette.accent_primary,
        srgba(0xffffff, 0.30),
    );
    for id in [ids!(motion_hint), ids!(perf_status), ids!(winter_note)] {
        ui.label(cx, id)
            .set_text_color(cx, palette.text_secondary);
    }
    for id in SWITCH_IDS {
        crate::screens::apply_switch_palette(ui, cx, id, palette);
    }
}

pub(crate) fn handle_actions(
    ui: &WidgetRef,
    cx: &mut Cx,
    actions: &Actions,
    state: &mut MobileState,
) -> Vec<UiAction> {
    if state.route != NavRoute::Settings {
        return Vec::new();
    }
    macro_rules! tap {
        ($id:ident) => {
            tapped(ui.widget(cx, ids!($id)), actions, cx)
        };
    }

    if tap!(pref_measure) {
        let next = !state.metrics.enabled;
        state.metrics = metrics::Metrics {
            enabled: next,
            blocks: noctune_audio::sink::OUTPUT_SHORT_BLOCKS
                .load(std::sync::atomic::Ordering::Relaxed),
            ..Default::default()
        };
        if !next {
            state.perf_summary = None;
        }
        set_switch_visual(ui, cx, ids!(pref_measure), state.metrics.enabled);
        return vec![UiAction::SyncUi];
    }

    if tap!(service_info) {
        return vec![UiAction::ShowToast(
            "Подключите телефон к автомобилю и выберите Noctune в Android Auto".into(),
        )];
    }

    if tap!(btn_account_action) {
        if let Some(core) = runtime::get_core() {
            if core.state.read().account.is_some() {
                return vec![UiAction::OpenChoices {
                    title: "Выйти из аккаунта?".into(),
                    hint: "Для повторного входа потребуется Яндекс ID.".into(),
                    options: vec![ChoiceEntry::new(ChoiceValue::Logout, "Выйти", false)],
                }];
            }
            return vec![UiAction::ShowAuthOverlay {
                visible: true,
                dismissible: true,
            }];
        }
        return Vec::new();
    }

    let Some(core) = runtime::get_core() else {
        return Vec::new();
    };

    if tap!(btn_norm_toggle) {
        let next = !core.state.read().settings.normalization;
        core.set_normalization(next);
        return vec![UiAction::SyncUi];
    }
    if tap!(open_eq) {
        state.eq_from_player = false;
        state.eq_origin = Some(state.route);
        return vec![UiAction::Navigate(NavRoute::Equalizer)];
    }
    if tap!(pref_interface) {
        use crate::state::MobileInterface::{Classic, Monolith};
        return vec![UiAction::OpenChoices {
            title: "Интерфейс".into(),
            hint: "У каждого варианта свои цвета".into(),
            options: [(Classic, "Классический"), (Monolith, "Monolith")]
                .into_iter()
                .map(|(value, title)| {
                    ChoiceEntry::new(ChoiceValue::Interface(value), title, state.interface == value)
                })
                .collect(),
        }];
    }
    if tap!(pref_nav_labels) {
        core.mutate_settings(|s| s.mobile_nav_labels = !s.mobile_nav_labels);
        return vec![UiAction::SyncUi];
    }
    if tap!(pref_quality) {
        return vec![quality_picker_action(core.state.read().settings.quality)];
    }
    if tap!(pref_accent) {
        return vec![color_picker_action(&core.state.read().settings.theme_accent)];
    }
    if tap!(pref_bg) {
        let current = core.state.read().settings.theme_bg.clone();
        return vec![UiAction::OpenChoices {
            title: "Фон приложения".into(),
            hint: String::new(),
            options: BG_PRESETS
                .iter()
                .map(|p| {
                    ChoiceEntry::new(ChoiceValue::Background(p.id), p.label, p.id == current)
                })
                .collect(),
        }];
    }
    if tap!(pref_reset_colors) {
        return vec![UiAction::OpenChoices {
            title: "Вернуть цвета?".into(),
            hint: "Фон и акцент вернутся к исходным значениям.".into(),
            options: vec![ChoiceEntry::new(
                ChoiceValue::ResetColors,
                "Сбросить цвета",
                false,
            )],
        }];
    }
    if tap!(pref_notifications) {
        return vec![UiAction::OpenNotificationsSettings];
    }
    if tap!(pref_snow) {
        core.mutate_settings(|s| s.snow_effect = !s.snow_effect);
        return vec![UiAction::SyncUi];
    }
    if tap!(pref_cat) {
        core.mutate_settings(|s| s.holiday_cat_repairs = !s.holiday_cat_repairs);
        return vec![UiAction::SyncUi];
    }
    if tap!(pref_coat) {
        let current = core.state.read().settings.holiday_cat_coat;
        return vec![UiAction::OpenChoices {
            title: "Окрас кота".into(),
            hint: String::new(),
            options: COATS
                .into_iter()
                .map(|(coat, label)| ChoiceEntry::new(ChoiceValue::Coat(coat), label, coat == current))
                .collect(),
        }];
    }
    if tap!(pref_lights) {
        core.mutate_settings(|s| s.holiday_lights = !s.holiday_lights);
        return vec![UiAction::SyncUi];
    }
    if tap!(pref_motion) {
        core.mutate_settings(|s| s.mobile_reduce_motion = !s.mobile_reduce_motion);
        return vec![UiAction::SyncUi];
    }
    if tap!(pref_follow) {
        core.mutate_settings(|s| s.mobile_follow_lyrics = !s.mobile_follow_lyrics);
        return vec![UiAction::SyncUi];
    }
    if tap!(pref_offset) {
        let current = core.state.read().settings.mobile_lyrics_offset_ms;
        return vec![UiAction::OpenChoices {
            title: "Сдвиг текста".into(),
            hint: "Минус — текст раньше, плюс — позже.".into(),
            options: [-250, -100, 0, 100, 180, 250, 350]
                .into_iter()
                .map(|ms| {
                    ChoiceEntry::new(
                        ChoiceValue::LyricsOffset(ms),
                        if ms == 0 {
                            "Без сдвига".into()
                        } else {
                            format!("{ms:+} мс")
                        },
                        ms == current,
                    )
                })
                .collect(),
        }];
    }
    if tap!(pref_fade) {
        let current = core.state.read().settings.crossfade_secs;
        return vec![UiAction::OpenChoices {
            title: "Плавный переход".into(),
            hint: "Сколько секунд накладывать треки друг на друга.".into(),
            options: (0..=10)
                .map(|seconds| {
                    ChoiceEntry::new(
                        ChoiceValue::Fade(seconds),
                        if seconds == 0 {
                            "Выключен".into()
                        } else {
                            format!("{seconds} с")
                        },
                        f32::from(seconds) == current,
                    )
                })
                .collect(),
        }];
    }
    if tap!(pref_ynison) {
        let old = core.state.read().settings.ynison_enabled;
        core.set_ynison_enabled(!old);
        if old {
            core.state.write().ynison = None;
        } else {
            let core = core.clone();
            runtime::spawn(async move {
                core.refresh_ynison(false).await;
            });
        }
        return vec![UiAction::SyncUi];
    }
    if tap!(pref_stats) {
        core.mutate_modules(|m| m.listening_stats = !m.listening_stats);
        return vec![UiAction::SyncUi];
    }
    if tap!(pref_budget) {
        let current = core.state.read().settings.max_cache_mb;
        return vec![UiAction::OpenChoices {
            title: "Лимит обложек".into(),
            hint: "Скачанные треки не входят в этот лимит.".into(),
            options: [128, 256, 512, 1024, 2048]
                .into_iter()
                .map(|mb| ChoiceEntry::new(ChoiceValue::CoverLimit(mb), format!("{mb} МБ"), mb == current))
                .collect(),
        }];
    }
    if tap!(pref_clear) {
        return vec![UiAction::OpenChoices {
            title: "Очистить обложки?".into(),
            hint: "Скачанные треки останутся на устройстве.".into(),
            options: vec![ChoiceEntry::new(
                ChoiceValue::ClearCovers,
                "Очистить обложки",
                false,
            )],
        }];
    }
    if tap!(pref_offline) {
        state.opened_playlist = None;
        state.opened_artist = None;
        state.return_route = None;
        state.lib_sub = LibrarySubTab::Offline;
        return vec![UiAction::Navigate(NavRoute::Library)];
    }

    Vec::new()
}
