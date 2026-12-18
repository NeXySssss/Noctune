//! Settings screen: audio quality, theme presets, lyrics offset, cache management, diagnostics, and winter toggles.

use crate::state::{
    eq_preset_ru, render_snapshot, ChoiceEntry, ChoiceValue, LibrarySubTab, MobileState, NavRoute,
    UiAction,
};
use crate::theme::{srgb, ThemePalette};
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

const SWITCH_IDS: [&[LiveId]; 10] = [
    ids!(btn_norm_toggle),
    ids!(pref_motion),
    ids!(pref_nav_labels),
    ids!(pref_follow),
    ids!(pref_ynison),
    ids!(pref_stats),
    ids!(pref_measure),
    ids!(pref_snow),
    ids!(pref_lights),
    ids!(pref_cat),
];

const GROUP_IDS: [&[LiveId]; 7] = [
    ids!(settings_group_audio),
    ids!(settings_group_theme),
    ids!(settings_group_lyrics),
    ids!(settings_group_storage),
    ids!(settings_group_data),
    ids!(settings_group_winter),
    ids!(settings_group_bg),
];

const HEADING_IDS: [&[LiveId]; 8] = [
    ids!(settings_heading_audio),
    ids!(settings_heading_theme),
    ids!(settings_heading_lyrics),
    ids!(settings_heading_storage),
    ids!(settings_heading_data),
    ids!(settings_heading_winter),
    ids!(settings_heading_bg),
    ids!(settings_heading_auto),
];

const DIVIDER_IDS: [&[LiveId]; 15] = [
    ids!(settings_div_0),
    ids!(settings_div_1),
    ids!(settings_div_2),
    ids!(settings_div_3),
    ids!(settings_div_4),
    ids!(settings_div_5),
    ids!(settings_div_6),
    ids!(settings_div_7),
    ids!(settings_div_8),
    ids!(settings_div_9),
    ids!(settings_div_10),
    ids!(settings_div_11),
    ids!(settings_div_12),
    ids!(settings_div_13),
    ids!(settings_div_14),
];

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.SettingsPage = View{
        visible: false
        width: Fill height: Fill
        flow: Down

        ScreenBar{
            padding: Inset{left: 16 right: 16}
            ScreenTitle{ text: "Настройки" draw_text.text_style: theme.font_bold{font_size: 24.0} }
        }

        ScrollYView{
            width: Fill height: Fill flow: Down
            View{
                width: Fill height: Fit
                flow: Down spacing: 6
                padding: Inset{left: 16 right: 16 top: 8 bottom: 28}

                account_card := RoundedView{
                    width: Fill height: Fit
                    padding: Inset{left: 16 right: 14 top: 14 bottom: 14}
                    flow: Right spacing: 10
                    align: Align{y: 0.5}
                    draw_bg.color: #x161618
                    draw_bg.border_radius: 7.0
                    draw_bg.border_size: 1.0
                    draw_bg.border_color: #x2c2c38

                    View{
                        width: Fill height: Fit
                        flow: Down spacing: 3
                        Label{
                            padding: 0
                            text: "Яндекс ID"
                            draw_text.color: #x99999f
                            draw_text.text_style: theme.font_regular{font_size: 11.5}
                        }
                        account_label := Label{
                            width: Fill padding: 0
                            max_lines: 1 text_overflow: Ellipsis
                            text: "Мой профиль"
                            draw_text.color: #xffffff
                            draw_text.text_style: theme.font_bold{font_size: 15.0}
                        }
                    }
                    btn_account_action := SubtleBtn{ height: 48 content.label.text: "Выйти" }
                }

                settings_heading_audio := SettingsHeading{text: "Звук"}
                settings_group_audio := SettingsGroup{
                    pref_quality := Preference{ row.name.text: "Качество" row.value.text: "FLAC" press_pad.a11y_name: "Качество" }
                    settings_div_0 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    btn_norm_toggle := TogglePreference{ row.name.text: "Выровнять громкость" press_pad.a11y_name: "Выровнять громкость" }
                    settings_div_1 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_fade := Preference{ row.name.text: "Кроссфейд" row.value.text: "Выкл" press_pad.a11y_name: "Кроссфейд" }
                    settings_div_2 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    open_eq := Preference{ row.name.text: "Эквалайзер" row.value.text: "Ровно" press_pad.a11y_name: "Эквалайзер" }
                }

                settings_heading_theme := SettingsHeading{text: "Оформление"}
                settings_group_theme := SettingsGroup{
                    pref_accent := Preference{ row.name.text: "Акцент" row.value.text: "Золото" press_pad.a11y_name: "Акцент" }
                    settings_div_3 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_bg := Preference{ row.name.text: "Фон" row.value.width: 118 row.value.text: "OLED Чёрный" press_pad.a11y_name: "Фон" }
                    settings_div_4 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_reset_colors := Preference{ row.name.text: "Цвета по умолчанию" row.value.text: "Сбросить" press_pad.a11y_name: "Цвета по умолчанию" }
                    settings_div_5 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_nav_labels := TogglePreference{ row.name.text: "Подписи внизу" press_pad.a11y_name: "Подписи нижней панели" }
                    pref_motion := TogglePreference{ row.name.text: "Меньше движения" press_pad.a11y_name: "Меньше движения" }
                }
                motion_hint := Note{visible: false text: "Снег и анимация кота приостановлены."}

                settings_heading_lyrics := SettingsHeading{text: "Текст песен"}
                settings_group_lyrics := SettingsGroup{
                    pref_follow := TogglePreference{ row.name.text: "Следить за текстом" press_pad.a11y_name: "Следить за текстом" }
                    settings_div_6 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_offset := Preference{ row.name.text: "Сдвиг текста" row.value.text: "0 мс" press_pad.a11y_name: "Сдвиг текста" }
                }

                settings_heading_storage := SettingsHeading{text: "Память"}
                settings_group_storage := SettingsGroup{
                    pref_offline := Preference{ row.name.text: "Загрузки" row.value.text: "—" press_pad.a11y_name: "Загрузки" }
                    settings_div_7 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_budget := Preference{ row.name.text: "Лимит обложек" row.value.text: "1 ГБ" press_pad.a11y_name: "Лимит обложек" }
                    settings_div_8 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_clear := Preference{ row.name.text: "Очистить кэш" row.value.text: "—" press_pad.a11y_name: "Очистить кэш" }
                }
                Note{text: "Очистка кэша не удаляет скачанную музыку."}

                settings_heading_data := SettingsHeading{text: "Устройства и данные"}
                settings_group_data := SettingsGroup{
                    pref_ynison := TogglePreference{ row.name.text: "Устройства Яндекса" press_pad.a11y_name: "Устройства Яндекса" }
                    settings_div_9 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_stats := TogglePreference{ row.name.text: "История для итогов" press_pad.a11y_name: "История для итогов" }
                    settings_div_10 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_measure := TogglePreference{ row.name.text: "Диагностика" press_pad.a11y_name: "Диагностика" }
                }
                perf_status := Note{visible: false max_lines: 3 text_overflow: Ellipsis text: ""}
                device_info := Note{visible: false max_lines: 3 text_overflow: Ellipsis}

                settings_heading_winter := SettingsHeading{text: "Зимние эффекты"}
                settings_group_winter := SettingsGroup{
                    pref_snow := TogglePreference{ row.name.text: "Снег" press_pad.a11y_name: "Снег" }
                    settings_div_11 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_lights := TogglePreference{ row.name.text: "Гирлянда" press_pad.a11y_name: "Гирлянда" }
                    settings_div_12 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_cat := TogglePreference{ row.name.text: "Кот чинит лампочки" press_pad.a11y_name: "Кот чинит лампочки" }
                    settings_div_13 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_coat := Preference{ row.name.text: "Окрас кота" row.value.text: "Рыжий" press_pad.a11y_name: "Окрас кота" }
                }
                Note{text: "Гирлянда работает с 15 декабря по 15 января. Касайтесь лампочек, чтобы разбить или заменить их. Рыбка возвращает кота."}

                settings_heading_bg := SettingsHeading{text: "Фоновый плеер"}
                settings_group_bg := SettingsGroup{
                    pref_notifications := Preference{ row.name.text: "Уведомления" row.value.text: "Android" press_pad.a11y_name: "Уведомления" }
                    settings_div_14 := SolidView{visible: false width: Fill height: 1 draw_bg.color: #x342f39}
                }
                service_info := Note{text: "Запустите музыку, чтобы проверить работу службы."}

                settings_heading_auto := SettingsHeading{text: "Android Auto"}
                Note{text: "Подключите телефон к автомобилю и выберите Noctune в списке медиаприложений."}
                Note{text: "Noctune  ·  0.8.1"}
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
        (ids!(pref_nav_labels), s.mobile_nav_labels),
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
    ui.label(cx, ids!(pref_accent.value))
        .set_text_color(cx, srgb(accent.primary_hex));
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
            ui.label(cx, ids!(device_info))
                .set_visible(cx, st.settings.ynison_enabled);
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
                    .unwrap_or_else(|| "Нет данных об устройствах Яндекса.".into());
                ui.label(cx, ids!(device_info)).set_text(cx, &message);
            }
            #[cfg(target_os = "android")]
            if let Some(responding) = state.service_status {
                ui.label(cx, ids!(service_info)).set_text(
                    cx,
                    if responding {
                        "Служба плеера отвечает. Проверьте кнопки в панели мультимедиа."
                    } else {
                        "Нет сигнала от службы. Запустите музыку и проверьте настройки уведомлений."
                    },
                );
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
    tint_with_border(
        cx,
        ui.widget(cx, ids!(account_card)),
        palette.bg_card,
        palette.border_subtle,
    );
    let account_btn = ui.widget(cx, ids!(btn_account_action));
    tint_with_border(cx, account_btn, palette.bg_hover, palette.border_subtle);
    ui.label(cx, ids!(btn_account_action.label))
        .set_text_color(cx, palette.text_primary);

    for id in GROUP_IDS {
        tint_with_border(
            cx,
            ui.widget(cx, id),
            palette.bg_card,
            palette.border_subtle,
        );
    }
    for id in HEADING_IDS {
        ui.label(cx, id).set_text_color(cx, palette.accent_primary);
    }
    for id in DIVIDER_IDS {
        tint(cx, ui.widget(cx, id), palette.border_subtle);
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
    if tap!(pref_nav_labels) {
        core.mutate_settings(|s| s.mobile_nav_labels = !s.mobile_nav_labels);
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
        state.lib_sub = LibrarySubTab::Offline;
        return vec![UiAction::Navigate(NavRoute::Library)];
    }

    Vec::new()
}
