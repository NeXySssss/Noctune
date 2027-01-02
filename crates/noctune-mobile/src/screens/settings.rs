//! Settings screen (M14): frameless Monolith sections, swatch accent row, devices, winter, and Android Auto status.

#[path = "classic/settings.rs"]
pub(crate) mod classic;

use crate::state::{
    eq_preset_ru, plural_ru, render_snapshot, ChoiceEntry, ChoiceValue, ConnectSheetMode,
    LibrarySubTab, MobileState, NavRoute, UiAction,
};
use crate::theme::{srgb, srgba, ThemePalette};
use crate::widgets::lists::visible_cover;
use crate::widgets::primitives::{set_switch_visual, tint, tint_with_border};
use crate::widgets::touch_pad::tapped;
use crate::{metrics, runtime};
use makepad_widgets::*;
use noctune_api::AudioQuality;
use noctune_cache::palette::{ACCENT_PRESETS, BG_PRESETS};
use noctune_cache::settings::CatCoat;
use noctune_cache::{AppSettings, CloudSyncBackend, ConnectRelayMode};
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

const SWITCH_IDS: [&[LiveId]; 23] = [
    ids!(pref_connect_enabled),
    ids!(pref_adaptive_quality),
    ids!(btn_norm_toggle),
    ids!(pref_uncensor),
    ids!(pref_yt_enabled),
    ids!(pref_yt_lan_client),
    ids!(pref_yt_fallback),
    ids!(pref_yt_uncensor),
    ids!(pref_yt_unified_search),
    ids!(pref_motion),
    ids!(pref_reduce_transparency),
    ids!(pref_nav_labels),
    ids!(pref_ios_live_activity),
    ids!(pref_follow),
    ids!(pref_sync_auto),
    ids!(pref_sync_profile),
    ids!(pref_sync_yt_auth),
    ids!(pref_ynison),
    ids!(pref_stats),
    ids!(pref_measure),
    ids!(pref_snow),
    ids!(pref_lights),
    ids!(pref_cat),
];

const HEADING_IDS: [&[LiveId]; 9] = [
    ids!(settings_heading_services),
    ids!(settings_heading_connect),
    ids!(settings_heading_sync),
    ids!(settings_heading_audio),
    ids!(settings_heading_uncensor),
    ids!(settings_heading_yt),
    ids!(settings_heading_theme),
    ids!(settings_heading_storage),
    ids!(settings_heading_winter),
];

const PREF_IDS: [&[LiveId]; 52] = [
    ids!(pref_provider_mode),
    ids!(pref_connect_enabled),
    ids!(pref_connect_name),
    ids!(pref_connect_mode),
    ids!(pref_connect_url),
    ids!(pref_connect_devices),
    ids!(pref_sync_mode),
    ids!(pref_sync_paste),
    ids!(pref_sync_auto),
    ids!(pref_sync_profile),
    ids!(pref_sync_yt_auth),
    ids!(pref_interface),
    ids!(pref_quality),
    ids!(pref_adaptive_quality),
    ids!(btn_norm_toggle),
    ids!(pref_fade),
    ids!(open_eq),
    ids!(pref_uncensor),
    ids!(pref_uncensor_manifests),
    ids!(pref_local_audio_dir),
    ids!(pref_uncensor_overrides),
    ids!(pref_yt_enabled),
    ids!(pref_yt_proxy),
    ids!(pref_yt_lan_client),
    ids!(pref_yt_fallback),
    ids!(pref_yt_uncensor),
    ids!(pref_yt_unified_search),
    ids!(pref_yt_wave_mix),
    ids!(pref_yt_auth),
    ids!(pref_accent),
    ids!(pref_bg),
    ids!(pref_reset_colors),
    ids!(pref_motion),
    ids!(pref_reduce_transparency),
    ids!(pref_nav_labels),
    ids!(pref_ios_live_activity),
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
    ids!(pref_camera),
    ids!(pref_debug_report),
    ids!(service_info),
];

pub(crate) fn sync_backend_label(backend: CloudSyncBackend) -> &'static str {
    match backend {
        CloudSyncBackend::Disabled => "Выкл",
        CloudSyncBackend::Nostr => "Облако по ключу",
        CloudSyncBackend::WebDav => "Яндекс.Диск / WebDAV",
    }
}

pub(crate) fn account_initial(name: &str) -> String {
    name.trim()
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "Я".into())
}

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.SettingsTab = mod.widgets.SegChip{
        width: Fill height: 44
        idle.width: Fill idle.height: Fill idle.padding: 0
        idle.draw_bg.border_radius: 12.0
        idle.base_wrap.visible: false
        idle.lbl.draw_text.text_style: theme.font_regular{font_size: 9.5}
        active.width: Fill active.height: Fill active.padding: 0
        active.draw_bg.border_radius: 12.0
        active.draw_bg.border_size: 1.0
        active.base_wrap.visible: false
        active.indicator_wrap.visible: false
        active.lbl.draw_text.text_style: theme.font_bold{font_size: 9.5}
    }

    mod.widgets.SettingsNavigator = View{
        width: Fill height: Fit flow: Down spacing: 8
        padding: Inset{bottom: 6}
        settings_query := TextField{
            width: Fill height: 44
            padding: Inset{left: 14 right: 14}
            draw_bg.border_radius: 14.0
            input.empty_text: "Поиск по настройкам"
            input.return_key_type: Search
            underline.visible: false
        }
        settings_tabs := View{
            width: Fill height: Fit flow: Down spacing: 6
            View{
                width: Fill height: 44 flow: Right spacing: 6
                section_tab_0 := mod.widgets.SettingsTab{
                    idle.lbl.text: "Основное" active.lbl.text: "Основное"
                    press_pad.a11y_name: "Основное"
                }
                section_tab_1 := mod.widgets.SettingsTab{
                    idle.lbl.text: "Связь" active.lbl.text: "Связь"
                    press_pad.a11y_name: "Связь"
                }
                section_tab_2 := mod.widgets.SettingsTab{
                    idle.lbl.text: "YouTube" active.lbl.text: "YouTube"
                    press_pad.a11y_name: "YouTube"
                }
            }
            View{
                width: Fill height: 44 flow: Right spacing: 6
                section_tab_3 := mod.widgets.SettingsTab{
                    idle.lbl.text: "Дизайн" active.lbl.text: "Дизайн"
                    press_pad.a11y_name: "Дизайн"
                }
                section_tab_4 := mod.widgets.SettingsTab{
                    idle.lbl.text: "Память" active.lbl.text: "Память"
                    press_pad.a11y_name: "Память"
                }
                section_tab_5 := mod.widgets.SettingsTab{
                    idle.lbl.text: "Система" active.lbl.text: "Система"
                    press_pad.a11y_name: "Система"
                }
            }
        }
        settings_reset := SubtleBtn{
            width: Fill visible: false
            content.label.text: "Сбросить поиск"
            press_pad.a11y_name: "Сбросить поиск"
        }
    }

    mod.widgets.SettingsPage = ScrollYView{
        visible: false
        width: Fill height: Fill
        flow: Down
        show_bg: true
        draw_bg.color: #x08080a

        settings_scroll_body := View{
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
                    text: "0.9.5"
                    draw_text.color: #x8a8680
                    draw_text.text_style: theme.font_code{font_size: 8.25}
                }
            }

            settings_nav := SettingsNavigator{}
            section_account := View{
                width: Fill height: Fit flow: Down spacing: 4
            account_card := RoundedView{
                width: Fill height: Fit
                margin: Inset{bottom: 6}
                padding: Inset{left: 12 right: 8 top: 8 bottom: 8}
                flow: Right spacing: 8
                align: Align{y: 0.5}
                draw_bg.color: #x111114
                draw_bg.border_radius: 6.0
                draw_bg.border_size: 0.0
                draw_bg.border_color: #x00000000

                btn_open_profile := TabItem{
                    width: Fill height: 56
                    content := View{
                        width: Fill height: Fill
                        flow: Right spacing: 12
                        align: Align{y: 0.5}
                        account_avatar_wrap := RoundedView{
                            width: 44 height: 44
                            flow: Overlay align: Center padding: 0
                            draw_bg.color: #x18181c
                            draw_bg.border_radius: 11.0
                            draw_bg.border_size: 1.0
                            draw_bg.border_color: #xff6b2c
                            account_avatar_initial := Label{
                                padding: 0
                                text: "Я"
                                draw_text.color: #xf3efe8
                                draw_text.text_style: theme.font_bold{font_size: 13.5}
                            }
                            account_avatar_img := Image{
                                visible: false
                                width: Fill height: Fill
                                fit: ImageFit.CropToFill
                                draw_bg.border_radius: 11.0
                            }
                        }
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
                            account_sub_label := Label{
                                width: Fill padding: 0
                                max_lines: 1 text_overflow: Ellipsis
                                text: "Профиль и Плюс ›"
                                draw_text.color: #xff6b2c
                                draw_text.text_style: theme.font_regular{font_size: 8.5}
                            }
                        }
                    }
                    press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Открыть профиль Яндекс ID" }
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
                    press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Выйти или войти в Яндекс ID" }
                }
            }

            settings_heading_services := SettingsHeading{ text: "СЕРВИСЫ" }
            settings_card_services := SettingsGroup{
                pref_provider_mode := Preference{
                    pref_col.row.title_col.name.text: "Режим сервисов"
                    pref_col.row.title_col.sub.visible: true
                    pref_col.row.title_col.sub.text: "ЯМ + YT, Только ЯМ или Только YT"
                    pref_col.row.value.text: "ЯМ + YT"
                    pref_col.pref_div.visible: false
                    press_pad.a11y_name: "Режим музыкальных сервисов"
                }
            }

            }
            section_connect := View{
                width: Fill height: Fit flow: Down spacing: 4
            settings_heading_connect := SettingsHeading{ text: "NOCTUNE CONNECT" }
            settings_card_connect := SettingsGroup{
                pref_connect_enabled := TogglePreference{
                    pref_col.row.title_col.name.text: "Включить Noctune Connect"
                    press_pad.a11y_name: "Включить Noctune Connect"
                }
                pref_connect_name := Preference{
                    pref_col.row.title_col.name.text: "Имя устройства"
                    pref_col.row.value.text: "Телефон"
                    press_pad.a11y_name: "Изменить имя устройства Noctune Connect"
                }
                pref_connect_mode := Preference{
                    pref_col.row.title_col.name.text: "Сервер"
                    pref_col.row.value.text: "Официальный сервер"
                    press_pad.a11y_name: "Режим сервера Noctune Connect"
                }
                pref_connect_url := Preference{
                    visible: false
                    pref_col.row.title_col.name.text: "Адрес своего сервера"
                    pref_col.row.value.text: "Не указан"
                    press_pad.a11y_name: "Адрес своего сервера relay"
                }
                View{
                    width: Fill height: Fit
                    padding: Inset{top: 6 bottom: 2}
                    flow: Right spacing: 8
                    btn_connect_qr := IvoryBtn{
                        width: Fill height: 48
                        content.padding: Inset{left: 8 right: 8}
                        content.label.draw_text.text_style: theme.font_bold{font_size: 9.25}
                        content.label.text: "Сканировать QR"
                        press_pad.a11y_name: "Сканировать QR Noctune Connect"
                    }
                    btn_connect_code := MatteBtn{
                        width: Fill height: 48
                        content.padding: Inset{left: 8 right: 8}
                        content.label.draw_text.text_style: theme.font_bold{font_size: 9.25}
                        content.label.text: "Ввести код"
                        press_pad.a11y_name: "Ввести 8-значный код подключения"
                    }
                }
                View{
                    width: Fill height: Fit
                    padding: Inset{top: 4 bottom: 6}
                    flow: Right spacing: 8
                    btn_connect_show_qr := MatteBtn{
                        width: Fill height: 48
                        content.padding: Inset{left: 8 right: 8}
                        content.label.draw_text.text_style: theme.font_bold{font_size: 9.25}
                        content.label.text: "Показать QR"
                        press_pad.a11y_name: "Показать QR для подключения"
                    }
                    btn_connect_create_code := MatteBtn{
                        width: Fill height: 48
                        content.padding: Inset{left: 8 right: 8}
                        content.label.draw_text.text_style: theme.font_bold{font_size: 9.25}
                        content.label.text: "Создать код"
                        press_pad.a11y_name: "Создать 8-значный код подключения"
                    }
                }
                pref_connect_devices := Preference{
                    pref_col.row.title_col.name.text: "Доверенные устройства"
                    pref_col.row.value.text: "0 устройств"
                    pref_col.pref_div.visible: false
                    press_pad.a11y_name: "Список доверенных устройств Noctune Connect"
                }
            }
            connect_status_note := Note{
                padding: Inset{top: 2 bottom: 6}
                max_lines: 3 text_overflow: Ellipsis
                text: "Управление воспроизведением и перенос треков между вашими устройствами."
            }

            }
            section_sync := View{
                width: Fill height: Fit flow: Down spacing: 4
            settings_heading_sync := SettingsHeading{ text: "СИНХРОНИЗАЦИЯ" }
            settings_card_sync := SettingsGroup{
                pref_sync_mode := Preference{
                    pref_col.row.title_col.name.text: "Облачная синхронизация"
                    pref_col.row.value.text: "Выкл"
                    press_pad.a11y_name: "Режим облачной синхронизации"
                }
                View{
                    width: Fill height: Fit
                    padding: Inset{top: 6 bottom: 6}
                    flow: Right spacing: 8
                    btn_sync_qr := IvoryBtn{
                        width: Fill height: 48
                        content.padding: Inset{left: 8 right: 8}
                        content.label.draw_text.text_style: theme.font_bold{font_size: 9.25}
                        content.label.text: "Сканировать QR"
                        press_pad.a11y_name: "Сканировать QR синхронизации с компьютера"
                    }
                    btn_sync_now := MatteBtn{
                        width: Fit height: 48
                        content.padding: Inset{left: 14 right: 14}
                        content.label.draw_text.text_style: theme.font_bold{font_size: 9.25}
                        content.label.text: "Обновить"
                        press_pad.a11y_name: "Синхронизировать сейчас"
                    }
                }
                pref_sync_paste := Preference{
                    pref_col.row.title_col.name.text: "Код переноса с ПК"
                    pref_col.row.value.text: "Вставить"
                    press_pad.a11y_name: "Вставить код синхронизации из буфера"
                }
                pref_sync_auto := TogglePreference{
                    pref_col.row.title_col.name.text: "Автосинхронизация"
                    press_pad.a11y_name: "Автосинхронизация"
                }
                pref_sync_profile := TogglePreference{
                    pref_col.row.title_col.name.text: "Настройки, папки и пресеты"
                    press_pad.a11y_name: "Синхронизировать настройки и папки"
                }
                pref_sync_yt_auth := TogglePreference{
                    pref_col.row.title_col.name.text: "Вход YouTube Music (E2E)"
                    pref_col.row.title_col.sub.visible: true
                    pref_col.row.title_col.sub.text: "Шифруется на устройстве"
                    pref_col.pref_div.visible: false
                    press_pad.a11y_name: "Синхронизировать вход YouTube Music"
                }
            }
            sync_status_note := Note{
                padding: Inset{top: 2 bottom: 6}
                max_lines: 3 text_overflow: Ellipsis
                text: "Откройте на компьютере Настройки → Синхронизация → «QR для телефона»."
            }

            }
            section_audio := View{
                width: Fill height: Fit flow: Down spacing: 4
            settings_heading_audio := SettingsHeading{ text: "ЗВУК" }
            settings_card_audio := SettingsGroup{
                pref_quality := Preference{
                    pref_col.row.title_col.name.text: "Качество звука"
                    pref_col.row.value.text: "FLAC"
                    press_pad.a11y_name: "Качество звука"
                }
                pref_adaptive_quality := TogglePreference{
                    pref_col.row.title_col.name.text: "Адаптивное качество"
                    pref_col.row.title_col.sub.visible: true
                    pref_col.row.title_col.sub.text: "Снижать до 192 кбит/с при слабой сети"
                    press_pad.a11y_name: "Адаптивное качество при слабой сети"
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
            }

            }
            section_uncensor := View{
                width: Fill height: Fit flow: Down spacing: 4
            settings_heading_uncensor := SettingsHeading{ text: "ОРИГИНАЛЬНЫЕ И EXPLICIT ВЕРСИИ" }
            settings_card_uncensor := SettingsGroup{
                pref_uncensor := TogglePreference{
                    pref_col.row.title_col.name.text: "Автоподбор оригиналов"
                    press_pad.a11y_name: "Автоподбор оригинальных и Explicit версий"
                }
                pref_uncensor_manifests := Preference{
                    pref_col.row.title_col.name.text: "Базы подмен"
                    pref_col.row.value.text: "Выкл"
                    press_pad.a11y_name: "Базы подмен Uncensor"
                }
                pref_local_audio_dir := Preference{
                    pref_col.row.title_col.name.text: "Папка локальных файлов"
                    pref_col.row.value.text: "local_audio"
                    press_pad.a11y_name: "Папка локальных аудиофайлов"
                }
                pref_uncensor_overrides := Preference{
                    pref_col.row.title_col.name.text: "Замены треков"
                    pref_col.row.value.text: "Нет"
                    pref_col.pref_div.visible: false
                    press_pad.a11y_name: "Управление заменами треков и сброс"
                }
            }
            uncensor_status_note := Note{
                padding: Inset{top: 2 bottom: 6}
                max_lines: 3 text_overflow: Ellipsis
                text: "Выключено (кэш и базы в памяти очищены)."
            }

            }
            section_yt := View{
                width: Fill height: Fit flow: Down spacing: 4
            settings_heading_yt := SettingsHeading{ text: "YOUTUBE MUSIC" }
            settings_card_yt := SettingsGroup{
                pref_yt_enabled := TogglePreference{
                    pref_col.row.title_col.name.text: "YouTube Music"
                    press_pad.a11y_name: "Включить YouTube Music"
                }
                pref_yt_proxy := Preference{
                    pref_col.row.title_col.name.text: "SOCKS5 / HTTP прокси"
                    pref_col.row.value.text: "Нет"
                    press_pad.a11y_name: "SOCKS5 или HTTP прокси для YouTube Music"
                }
                pref_yt_lan_client := TogglePreference{
                    pref_col.row.title_col.name.text: "Проксировать через ПК / Колонку (LAN)"
                    press_pad.a11y_name: "Проксировать YouTube Music через ПК или Колонку в локальной сети"
                }
                pref_yt_fallback := TogglePreference{
                    pref_col.row.title_col.name.text: "Автозамена недоступных (YT)"
                    press_pad.a11y_name: "Автозамена недоступных треков с YouTube Music"
                }
                pref_yt_uncensor := TogglePreference{
                    pref_col.row.title_col.name.text: "Авто-разблокировка Uncensor (YT)"
                    press_pad.a11y_name: "Автопоиск оригинальных версий на YouTube Music"
                }
                pref_yt_unified_search := TogglePreference{
                    pref_col.row.title_col.name.text: "Единый поиск (ЯМ + YT)"
                    press_pad.a11y_name: "Единый поиск по Яндекс Музыке и YouTube Music"
                }
                pref_yt_wave_mix := Preference{
                    pref_col.row.title_col.name.text: "Доля YT в Супер-Волне"
                    pref_col.row.value.text: "25%"
                    press_pad.a11y_name: "Доля треков YouTube Music в Супер-Волне"
                }
                pref_yt_auth := Preference{
                    pref_col.row.title_col.name.text: "Аккаунт YouTube Music"
                    pref_col.row.value.text: "Гость"
                    pref_col.pref_div.visible: false
                    press_pad.a11y_name: "Аккаунт YouTube Music"
                }
                yt_check_wrap := View{
                    width: Fill height: Fit
                    padding: Inset{top: 4 bottom: 8}
                    btn_yt_check := MatteBtn{
                        width: Fill height: 48
                        content.padding: Inset{left: 10 right: 10}
                        content.label.draw_text.text_style: theme.font_bold{font_size: 9.25}
                        content.label.text: "Проверить соединение"
                        press_pad.a11y_name: "Проверить соединение с YouTube Music"
                    }
                }
            }
            yt_status_note := Note{
                padding: Inset{top: 2 bottom: 6}
                max_lines: 3 text_overflow: Ellipsis
                text: "YT: не проверялось"
            }

            }
            section_theme := View{
                width: Fill height: Fit flow: Down spacing: 4
            settings_heading_theme := SettingsHeading{ text: "ОФОРМЛЕНИЕ И ТЕКСТ" }
            settings_card_theme := SettingsGroup{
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
                pref_reduce_transparency := TogglePreference{
                    pref_col.row.title_col.name.text: "Снизить прозрачность"
                    press_pad.a11y_name: "Снизить прозрачность"
                }
                pref_nav_labels := TogglePreference{
                    visible: false
                    pref_col.row.title_col.name.text: "Подписи нижней панели"
                    press_pad.a11y_name: "Подписи нижней панели"
                }
                pref_ios_live_activity := TogglePreference{
                    visible: false
                    pref_col.row.title_col.name.text: "Dynamic Island и Live Activity"
                    press_pad.a11y_name: "Dynamic Island и Live Activity"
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
            }

            }
            section_storage := View{
                width: Fill height: Fit flow: Down spacing: 4
            settings_heading_storage := SettingsHeading{ text: "ПАМЯТЬ И УСТРОЙСТВА" }
            settings_card_storage := SettingsGroup{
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
            }
            perf_status := Note{
                visible: false
                padding: Inset{top: 2 bottom: 4}
                max_lines: 3 text_overflow: Ellipsis
                text: ""
            }

            }
            section_winter := View{
                width: Fill height: Fit flow: Down spacing: 4
            settings_heading_winter := SettingsHeading{ text: "ЗИМНИЕ ЭФФЕКТЫ И ANDROID AUTO" }
            settings_card_winter := SettingsGroup{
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
                    pref_col.row.value.text: "Проверить"
                    press_pad.a11y_name: "Разрешение на уведомления"
                }
                pref_camera := Preference{
                    pref_col.row.title_col.name.text: "Камера (QR-сканер)"
                    pref_col.row.value.text: "Проверить"
                    press_pad.a11y_name: "Разрешение на камеру"
                }
                pref_debug_report := Preference{
                    pref_col.row.title_col.name.text: "Собрать дебаг-отчёт"
                    pref_col.row.value.text: "Скопировать"
                    press_pad.a11y_name: "Собрать и скопировать отладочный отчёт"
                }
                service_info := Preference{
                    pref_col.row.title_col.name.text: "Android Auto · Фон"
                    pref_col.row.value.text: "АВТО"
                    pref_col.row.disclosure.visible: false
                    pref_col.pref_div.visible: false
                    press_pad.a11y_name: "Android Auto"
                }
            }
            winter_note := Note{
                padding: Inset{top: 8}
                text: "Гирлянда работает с 15 декабря по 15 января. Рыбка возвращает кота. Очистка кэша не удаляет скачанную музыку."
            }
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
        hint: "Хранится только на этом устройстве и не перезаписывается синхронизацией. Применится со следующего трека.".into(),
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

    let provider_mode = s.effective_provider_mode();
    let palette = render_snapshot().read().palette;
    let mode_lbl = ui.label(cx, ids!(pref_provider_mode.value));
    mode_lbl.set_text(cx, provider_mode.short_label_ru());
    mode_lbl.set_text_color(
        cx,
        if provider_mode.is_youtube_only() {
            palette.accent_primary
        } else {
            palette.mint
        },
    );
    ui.widget(cx, ids!(pref_provider_mode))
        .label(cx, ids!(pref_col.row.title_col.sub))
        .set_text(cx, provider_mode.description_ru());

    for (id, enabled) in [
        (ids!(pref_snow), s.snow_effect),
        (ids!(pref_lights), s.holiday_lights),
        (ids!(pref_cat), s.holiday_cat_repairs),
        (ids!(pref_motion), s.mobile_reduce_motion),
        (ids!(pref_reduce_transparency), s.mobile_reduce_transparency),
        (
            ids!(pref_nav_labels),
            if crate::screens::is_liquid_glass(ui, cx) {
                s.mobile_lg_nav_labels.unwrap_or(true)
            } else {
                s.mobile_nav_labels
            },
        ),
        (ids!(pref_ios_live_activity), s.ios_live_activity),
        (ids!(pref_follow), s.mobile_follow_lyrics),
        (ids!(pref_stats), s.modules.listening_stats),
        (ids!(pref_ynison), s.ynison_enabled),
        (ids!(btn_norm_toggle), s.normalization),
        (ids!(pref_adaptive_quality), s.adaptive_quality),
        (ids!(pref_uncensor), s.modules.prefer_original_tracks),
        (
            ids!(pref_yt_enabled),
            provider_mode.uses_youtube() && s.yt_music.enabled,
        ),
        (ids!(pref_yt_lan_client), s.yt_music.use_lan_gateway),
        (ids!(pref_yt_fallback), s.yt_music.auto_fallback),
        (ids!(pref_yt_uncensor), s.yt_music.auto_uncensor),
        (ids!(pref_yt_unified_search), s.yt_music.unified_search),
        (ids!(pref_measure), metrics_enabled),
    ] {
        set_switch_visual(ui, cx, id, enabled);
    }
    let yt_proxy_label = if s.yt_music.proxy_url.trim().is_empty() {
        "Нет".to_owned()
    } else {
        let masked = noctune_ytmusic::mask_proxy_display(&s.yt_music.proxy_url);
        if masked.is_empty() {
            "Настроен".to_owned()
        } else {
            crate::uncensor_ui::truncate_chars(&masked, 22)
        }
    };
    ui.label(cx, ids!(pref_yt_proxy.value))
        .set_text(cx, &yt_proxy_label);
    ui.label(cx, ids!(pref_yt_wave_mix.value))
        .set_text(cx, &format!("{}%", s.yt_music.super_wave_yt_percent.min(100)));
    let yt_auth_val = if !s.yt_music.cookie_header.trim().is_empty()
        || !s.yt_music.oauth_token.trim().is_empty()
    {
        if !s.yt_music.account_name.trim().is_empty() {
            crate::uncensor_ui::truncate_chars(s.yt_music.account_name.trim(), 20)
        } else {
            "Авторизован".to_owned()
        }
    } else {
        "Гость".to_owned()
    };
    ui.label(cx, ids!(pref_yt_auth.value))
        .set_text(cx, &yt_auth_val);
    let ym_used = provider_mode.uses_yandex();
    let yt_used = provider_mode.uses_youtube();
    let yt_hybrid = provider_mode.is_hybrid();
    ui.view(cx, ids!(pref_sync_yt_auth))
        .set_visible(cx, yt_used);
    ui.widget(cx, ids!(pref_sync_profile))
        .view(cx, ids!(pref_col.pref_div))
        .set_visible(cx, yt_used);
    ui.view(cx, ids!(pref_quality)).set_visible(cx, ym_used);
    ui.view(cx, ids!(pref_adaptive_quality))
        .set_visible(cx, ym_used);
    ui.view(cx, ids!(section_uncensor))
        .set_visible(cx, ym_used);
    ui.label(cx, ids!(settings_heading_uncensor))
        .set_visible(cx, ym_used);
    ui.view(cx, ids!(settings_card_uncensor))
        .set_visible(cx, ym_used);
    ui.view(cx, ids!(pref_uncensor)).set_visible(cx, ym_used);
    ui.view(cx, ids!(pref_uncensor_manifests))
        .set_visible(cx, ym_used);
    ui.view(cx, ids!(pref_local_audio_dir))
        .set_visible(cx, ym_used);
    ui.view(cx, ids!(pref_uncensor_overrides))
        .set_visible(cx, ym_used);
    ui.label(cx, ids!(uncensor_status_note))
        .set_visible(cx, ym_used);
    ui.view(cx, ids!(pref_ynison)).set_visible(cx, ym_used);
    ui.view(cx, ids!(pref_yt_enabled))
        .set_visible(cx, !provider_mode.is_youtube_only());
    ui.widget(cx, ids!(pref_yt_enabled))
        .view(cx, ids!(pref_col.pref_div))
        .set_visible(cx, yt_used);
    ui.view(cx, ids!(pref_yt_proxy)).set_visible(cx, yt_used);
    ui.view(cx, ids!(pref_yt_lan_client))
        .set_visible(cx, yt_used);
    ui.view(cx, ids!(pref_yt_auth)).set_visible(cx, yt_used);
    ui.view(cx, ids!(yt_check_wrap)).set_visible(cx, yt_used);
    ui.view(cx, ids!(btn_yt_check)).set_visible(cx, yt_used);
    ui.view(cx, ids!(pref_yt_fallback))
        .set_visible(cx, yt_hybrid);
    ui.view(cx, ids!(pref_yt_uncensor))
        .set_visible(cx, yt_hybrid);
    ui.view(cx, ids!(pref_yt_unified_search))
        .set_visible(cx, yt_hybrid);
    ui.view(cx, ids!(pref_yt_wave_mix))
        .set_visible(cx, yt_hybrid);
    ui.view(cx, ids!(pref_nav_labels))
        .set_visible(cx, s.mobile_interface == crate::state::MobileInterface::LiquidGlass);
    ui.view(cx, ids!(pref_ios_live_activity))
        .set_visible(cx, cfg!(target_os = "ios"));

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

    let interface_label = match s.mobile_interface {
        crate::state::MobileInterface::Classic => "Классический",
        crate::state::MobileInterface::Monolith => "Monolith",
        crate::state::MobileInterface::LiquidGlass => "Жидкое стекло",
    };
    for (id, value) in [
        (ids!(pref_interface.value), interface_label),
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

const TABS: &[&[LiveId]] = &[
    ids!(section_tab_0), ids!(section_tab_1), ids!(section_tab_2),
    ids!(section_tab_3), ids!(section_tab_4), ids!(section_tab_5),
];

// Filter parent groups only. Provider and platform checks still own individual rows.
const GROUPS: &[(&[LiveId], usize, &str)] = &[
    (ids!(section_account), 0, "основное аккаунт профиль вход выход сервисы источник яндекс"),
    (ids!(section_audio), 0, "звук музыка качество адаптивное нормализация кроссфейд эквалайзер eq flac aac"),
    (ids!(section_connect), 1, "связь noctune connect сопряжение устройства код qr relay"),
    (ids!(section_sync), 1, "связь облачная синхронизация webdav ключ e2e"),
    (ids!(section_uncensor), 0, "основное оригинальные explicit версии цензура подмены локальные"),
    (ids!(section_yt), 2, "youtube music ютуб прокси proxy socks5 http lan импорт авторизация"),
    (ids!(section_theme), 3, "дизайн оформление тема интерфейс цвет акцент фон стекло масштаб подписи текст песен караоке смещение анимации"),
    (ids!(section_storage), 4, "память кэш кеш хранилище офлайн загрузки устройства данные статистика диагностика fps"),
    (ids!(section_winter), 5, "система зимние эффекты снег гирлянда кот окрас android auto разрешения фон уведомления камера отладка отчёт"),
];

fn active_provider_mode(state: &MobileState) -> noctune_cache::MusicProviderMode {
    runtime::get_core()
        .map(|c| c.state.read().settings.effective_provider_mode())
        .unwrap_or(state.provider_mode)
}

fn section_allowed_for_mode(id: &[LiveId], mode: noctune_cache::MusicProviderMode) -> bool {
    if id == ids!(section_uncensor) {
        mode.uses_yandex()
    } else {
        true
    }
}

fn group_search_keywords(
    id: &[LiveId],
    keywords: &'static str,
    mode: noctune_cache::MusicProviderMode,
) -> &'static str {
    if id == ids!(section_yt) && !mode.uses_youtube() {
        "youtube music ютуб"
    } else {
        keywords
    }
}

fn sync_sections(ui: &WidgetRef, cx: &mut Cx, state: &MobileState) {
    let query = state.settings_query.trim().to_lowercase();
    let searching = !query.is_empty();
    let mode = active_provider_mode(state);
    ui.view(cx, ids!(settings_tabs)).set_visible(cx, !searching);
    ui.view(cx, ids!(settings_reset)).set_visible(cx, searching);
    let mut found = false;
    for &(id, tab, keywords) in GROUPS {
        let allowed = section_allowed_for_mode(id, mode);
        let search_keywords = group_search_keywords(id, keywords, mode);
        let visible = allowed
            && if searching {
                query
                    .split_whitespace()
                    .all(|word| search_keywords.contains(word))
            } else {
                tab == state.settings_section
            };
        found |= visible;
        ui.view(cx, id).set_visible(cx, visible);
    }
    if searching {
        let label = if found { "Сбросить поиск" } else { "Ничего не найдено · Сбросить" };
        ui.label(cx, ids!(settings_reset.content.label)).set_text(cx, label);
    } else {
        for (i, id) in TABS.iter().enumerate() {
            crate::widgets::set_seg_active(ui, cx, id, i == state.settings_section);
        }
    }
}

fn select_section(ui: &WidgetRef, cx: &mut Cx, state: &mut MobileState, index: usize) {
    cx.hide_text_ime();
    cx.set_key_focus(Area::Empty);
    state.settings_section = index;
    state.settings_query.clear();
    ui.text_input(cx, ids!(settings_query.input)).set_text(cx, "");
    sync_sections(ui, cx, state);
    let scroll = if state.interface == crate::state::MobileInterface::Classic {
        ids!(classic_settings_scroll)
    } else {
        ids!(page_settings)
    };
    ui.view(cx, scroll).set_scroll_pos(cx, dvec2(0.0, 0.0));
}

pub(crate) fn back(ui: &WidgetRef, cx: &mut Cx, state: &mut MobileState) -> bool {
    if !state.settings_query.is_empty() {
        select_section(ui, cx, state, state.settings_section);
    } else if state.settings_section != 0 {
        select_section(ui, cx, state, 0);
    } else {
        return false;
    }
    true
}

thread_local! {
    static LAST_AVATAR_LOAD: std::cell::RefCell<Option<(WidgetUid, std::path::PathBuf)>> =
        const { std::cell::RefCell::new(None) };
}

fn sync_account_avatar(ui: &WidgetRef, cx: &mut Cx, avatar_path: Option<std::path::PathBuf>) {
    ui.label(cx, ids!(account_avatar_initial))
        .set_visible(cx, avatar_path.is_none());
    let img_widget = ui.widget(cx, ids!(account_avatar_img));
    let uid = img_widget.widget_uid();
    img_widget.set_visible(cx, avatar_path.is_some());
    let next = avatar_path.map(|p| (uid, p));
    let changed = LAST_AVATAR_LOAD.with(|slot| {
        let mut prev = slot.borrow_mut();
        if *prev != next {
            *prev = next.clone();
            true
        } else {
            false
        }
    });
    if changed {
        let img = ui.image(cx, ids!(account_avatar_img));
        if let Some((_, ref p)) = next {
            let _ = img.load_image_file_in_background(cx, p);
        } else {
            img.set_texture(cx, None);
        }
    }
}

pub(crate) fn sync(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    core: Option<&PlayerCore>,
) {
    sync_sections(ui, cx, state);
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
            let mode = st.settings.effective_provider_mode();
            if mode.is_youtube_only() {
                let yt = &st.settings.yt_music;
                let yt_authed = !yt.cookie_header.trim().is_empty()
                    || !yt.oauth_token.trim().is_empty();
                let acc_txt = if yt_authed && !yt.account_name.trim().is_empty() {
                    yt.account_name.trim().to_owned()
                } else if yt_authed {
                    "Аккаунт YouTube Music".to_owned()
                } else {
                    "YouTube Music · Гость".to_owned()
                };
                let acc_sub: &str = if yt_authed {
                    if yt.account_is_premium {
                        "YouTube Music Premium"
                    } else {
                        "Аккаунт YouTube Music"
                    }
                } else {
                    "Режим без Яндекс Музыки"
                };
                ui.label(cx, ids!(account_kicker))
                    .set_text(cx, "YOUTUBE MUSIC");
                ui.label(cx, ids!(account_label)).set_text(cx, &acc_txt);
                let initial = if yt_authed {
                    account_initial(&acc_txt)
                } else {
                    "YT".to_owned()
                };
                ui.label(cx, ids!(account_avatar_initial))
                    .set_text(cx, &initial);
                ui.label(cx, ids!(account_sub_label)).set_text(cx, acc_sub);
                let avatar_path = if yt_authed && !yt.account_avatar_url.trim().is_empty() {
                    visible_cover(yt.account_avatar_url.trim())
                } else {
                    None
                };
                sync_account_avatar(ui, cx, avatar_path);
                ui.label(cx, ids!(btn_account_action.label)).set_text(
                    cx,
                    if yt_authed {
                        "Аккаунт YT"
                    } else {
                        "Войти в YT"
                    },
                );
            } else {
                ui.label(cx, ids!(account_kicker))
                    .set_text(cx, "ЯНДЕКС ID");
                let acc_txt = if let Some(acc) = &st.account {
                    acc.best_display_name()
                } else if state.local_access {
                    "Без сети".into()
                } else {
                    "Вы не вошли".into()
                };
                ui.label(cx, ids!(account_label)).set_text(cx, &acc_txt);
                ui.label(cx, ids!(account_avatar_initial))
                    .set_text(cx, &account_initial(&acc_txt));
                let acc_sub: &str = if let Some(acc) = &st.account {
                    if acc.has_active_plus() {
                        if acc.account.non_owner_family_member
                            || !acc.subscription.family_auto_renewable.is_empty()
                        {
                            "Яндекс Плюс · Семейный ›"
                        } else {
                            "Яндекс Плюс · Профиль ›"
                        }
                    } else {
                        "Открыть профиль ›"
                    }
                } else {
                    "Нажмите, чтобы войти"
                };
                ui.label(cx, ids!(account_sub_label)).set_text(cx, acc_sub);
                let avatar_path = st
                    .account
                    .as_ref()
                    .and_then(|acc| acc.avatar_url())
                    .as_deref()
                    .and_then(visible_cover);
                sync_account_avatar(ui, cx, avatar_path);
                ui.label(cx, ids!(btn_account_action.label)).set_text(
                    cx,
                    if st.account.is_some() {
                        "Выйти"
                    } else {
                        "Войти"
                    },
                );
            }

            // Noctune Connect status
            let conn = &state.connect;
            set_switch_visual(ui, cx, ids!(pref_connect_enabled), conn.enabled);
            ui.label(cx, ids!(pref_connect_name.value))
                .set_text(cx, &conn.config.device_name);
            ui.label(cx, ids!(pref_connect_mode.value))
                .set_text(cx, conn.config.relay_mode.label());
            let show_priv_url = conn.config.relay_mode == ConnectRelayMode::Private;
            ui.view(cx, ids!(pref_connect_url))
                .set_visible(cx, show_priv_url);
            if show_priv_url {
                let url_val = if conn.config.private_relay_url.trim().is_empty() {
                    "Указать".to_owned()
                } else {
                    crate::uncensor_ui::truncate_chars(&conn.config.private_relay_url, 22)
                };
                ui.label(cx, ids!(pref_connect_url.value))
                    .set_text(cx, &url_val);
            }
            ui.label(cx, ids!(pref_connect_devices.value)).set_text(
                cx,
                &plural_ru(
                    conn.trusted_devices.len(),
                    "устройство",
                    "устройства",
                    "устройств",
                ),
            );
            let conn_note = if let Some(ref err) = conn.last_error {
                format!("Ошибка: {err}")
            } else if !conn.enabled {
                "Выключено. Включите Noctune Connect или отсканируйте QR-код на ПК.".to_owned()
            } else if conn.connected {
                let online_count = conn.devices.len();
                format!(
                    "Подключено · {}",
                    plural_ru(online_count, "устройство в сети", "устройства в сети", "устройств в сети")
                )
            } else {
                conn.status_text.clone()
            };
            ui.label(cx, ids!(connect_status_note))
                .set_text(cx, &conn_note);
            ui.label(cx, ids!(connect_status_note)).set_text_color(
                cx,
                if conn.last_error.is_some() {
                    state.palette.danger_fg
                } else if conn.connected {
                    state.palette.mint
                } else {
                    state.palette.text_secondary
                },
            );

            // Cloud Sync status
            let sync_cfg = core.cloud_sync_config();
            let sync_st = &st.cloud_sync;
            ui.label(cx, ids!(pref_sync_mode.value))
                .set_text(cx, sync_backend_label(sync_cfg.backend));
            ui.label(cx, ids!(pref_sync_mode.value)).set_text_color(
                cx,
                if sync_cfg.is_configured() {
                    state.palette.mint
                } else {
                    state.palette.text_secondary
                },
            );
            set_switch_visual(ui, cx, ids!(pref_sync_auto), sync_cfg.auto_sync);
            set_switch_visual(ui, cx, ids!(pref_sync_profile), sync_cfg.sync_profile);
            set_switch_visual(ui, cx, ids!(pref_sync_yt_auth), sync_cfg.sync_yt_auth);
            ui.label(cx, ids!(btn_sync_now.label)).set_text(
                cx,
                if sync_st.syncing {
                    "Идёт…"
                } else {
                    "Обновить"
                },
            );
            let note_text = if sync_st.syncing {
                "Синхронизация выполняется…".to_owned()
            } else if let Some(ref err) = sync_st.last_error {
                format!("Ошибка: {err}")
            } else if !sync_st.last_summary.is_empty() {
                format!("Последняя синхронизация: {}", sync_st.last_summary)
            } else if sync_cfg.is_configured() {
                "Подключено. Нажмите «Обновить» для немедленной синхронизации.".into()
            } else {
                "Откройте на компьютере Настройки → Синхронизация → «QR для телефона».".into()
            };
            ui.label(cx, ids!(sync_status_note)).set_text(cx, &note_text);
            ui.label(cx, ids!(sync_status_note)).set_text_color(
                cx,
                if sync_st.last_error.is_some() {
                    state.palette.danger_fg
                } else if sync_cfg.is_configured() {
                    state.palette.mint
                } else {
                    state.palette.text_secondary
                },
            );

            // Uncensor / Original & Explicit versions status
            let unc_summary =
                crate::uncensor_ui::settings_uncensor_summary(&st, core.uncensor_cache_len());
            let man_val = ui.label(cx, ids!(pref_uncensor_manifests.value));
            man_val.set_text(cx, &unc_summary.manifests_value);
            man_val.set_text_color(
                cx,
                if unc_summary.enabled && st.uncensor_manifest_count > 0 {
                    state.palette.mint
                } else if !st.settings.modules.effective_uncensor_manifest_urls().is_empty() {
                    state.palette.accent_primary
                } else {
                    state.palette.text_secondary
                },
            );
            ui.label(cx, ids!(pref_local_audio_dir.value))
                .set_text(cx, &unc_summary.local_dir_value);
            let ov_val = ui.label(cx, ids!(pref_uncensor_overrides.value));
            ov_val.set_text(cx, &unc_summary.overrides_value);
            ov_val.set_text_color(
                cx,
                if st.settings.modules.manual_uncensor_override_count() > 0 {
                    state.palette.accent_primary
                } else {
                    state.palette.text_secondary
                },
            );
            ui.label(cx, ids!(uncensor_status_note))
                .set_text(cx, &unc_summary.status_note);

            let yt_enabled = mode.uses_youtube() && st.settings.yt_music.enabled;
            let yt_note = if !yt_enabled {
                "YouTube Music выключен".to_owned()
            } else {
                state.yt_status_text.clone()
            };
            let yt_note_label = ui.label(cx, ids!(yt_status_note));
            yt_note_label.set_text(cx, &yt_note);
            yt_note_label.set_text_color(
                cx,
                if !yt_enabled {
                    state.palette.text_secondary
                } else if yt_note.contains("недоступен") {
                    state.palette.danger_fg
                } else if matches!(
                    state.yt_transport_status,
                    noctune_core::YtTransportStatus::Direct
                        | noctune_core::YtTransportStatus::Socks5 { .. }
                        | noctune_core::YtTransportStatus::HttpProxy { .. }
                        | noctune_core::YtTransportStatus::LanGateway { .. }
                ) {
                    state.palette.mint
                } else {
                    state.palette.text_secondary
                },
            );

            // Runtime permission badges (Android 13+ notifications & camera)
            let notif_val = ui.label(cx, ids!(pref_notifications.value));
            match state.notif_granted {
                Some(true) => {
                    notif_val.set_text(cx, "Разрешены");
                    notif_val.set_text_color(cx, state.palette.mint);
                }
                Some(false) => {
                    notif_val.set_text(cx, "Запросить");
                    notif_val.set_text_color(cx, state.palette.accent_primary);
                }
                None => {
                    notif_val.set_text(
                        cx,
                        if cfg!(target_os = "ios") { "iOS" } else { "Android" },
                    );
                    notif_val.set_text_color(cx, state.palette.text_secondary);
                }
            }
            let cam_val = ui.label(cx, ids!(pref_camera.value));
            match state.camera_granted {
                Some(true) => {
                    cam_val.set_text(cx, "Разрешена");
                    cam_val.set_text_color(cx, state.palette.mint);
                }
                Some(false) => {
                    cam_val.set_text(cx, "Запросить");
                    cam_val.set_text_color(cx, state.palette.accent_primary);
                }
                None => {
                    cam_val.set_text(
                        cx,
                        if cfg!(target_os = "ios") { "iOS" } else { "Android" },
                    );
                    cam_val.set_text_color(cx, state.palette.text_secondary);
                }
            }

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
                                snap.device_count,
                                "устройство",
                                "устройства",
                                "устройств",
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
            #[cfg(target_os = "ios")]
            {
                ui.label(cx, ids!(settings_heading_winter))
                    .set_text(cx, "ЗИМНИЕ ЭФФЕКТЫ И ФОН");
                svc_row
                    .label(cx, ids!(pref_col.row.title_col.name))
                    .set_text(cx, "Экран блокировки · Фон");
                svc_val.set_text(cx, "АКТИВЕН");
                svc_val.set_text_color(cx, state.palette.mint);
                svc_sub.set_visible(cx, true);
                svc_sub.set_text(cx, "Now Playing · AirPods · фон");
            }
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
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
        set_switch_visual(
            ui,
            cx,
            ids!(pref_nav_labels),
            state.effective_nav_labels(Some(&st.settings)),
        );
    } else {
        if state.route == NavRoute::Settings && state.provider_mode.is_youtube_only() {
            ui.label(cx, ids!(account_kicker))
                .set_text(cx, "YOUTUBE MUSIC");
            ui.label(cx, ids!(account_label))
                .set_text(cx, "YouTube Music · Гость");
            ui.label(cx, ids!(account_avatar_initial))
                .set_text(cx, "YT");
            sync_account_avatar(ui, cx, None);
            ui.label(cx, ids!(account_sub_label))
                .set_text(cx, "Режим без Яндекс Музыки");
            ui.label(cx, ids!(btn_account_action.label))
                .set_text(cx, "Войти в YT");
        }
        let mut defaults = AppSettings::default();
        defaults.mobile_interface = state.interface;
        defaults.set_provider_mode(state.provider_mode);
        sync_preferences(
            ui,
            cx,
            &defaults,
            state.metrics.enabled,
            state.perf_summary.as_deref(),
        );
        set_switch_visual(
            ui,
            cx,
            ids!(pref_nav_labels),
            state.effective_nav_labels(Some(&defaults)),
        );
    }
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    let surface = if palette.is_liquid_glass {
        palette.glass_palette().liquid_glass_capsule_bg
    } else {
        palette.bg_card
    };
    tint(cx, ui.widget(cx, ids!(settings_query)), surface);
    let mut query_input = ui.widget(cx, ids!(settings_query.input));
    script_apply_eval!(cx, query_input, {
        draw_text +: { color: #(palette.ivory), color_empty: #(palette.text_muted) }
        draw_cursor +: { color: #(palette.accent_primary) }
    });
    for id in TABS {
        let chip = ui.widget(cx, id);
        tint(cx, chip.widget(cx, ids!(idle)), surface);
        chip.label(cx, ids!(idle.lbl)).set_text_color(cx, palette.text_secondary);
        tint_with_border(
            cx,
            chip.widget(cx, ids!(active)),
            srgba(palette.accent_hex, 0.18),
            srgba(palette.accent_hex, 0.55),
        );
        chip.label(cx, ids!(active.lbl)).set_text_color(cx, palette.ivory);
    }
    if crate::screens::is_classic(ui, cx) {
        classic::apply_palette(ui, cx, palette);
        return;
    }
    tint(cx, ui.widget(cx, ids!(page_settings)), palette.bg_outer);
    ui.label(cx, ids!(settings_title))
        .set_text_color(cx, palette.ivory);
    ui.label(cx, ids!(settings_version))
        .set_text_color(cx, palette.text_muted);

    crate::widgets::primitives::tint_card_surface(
        cx,
        ui.widget(cx, ids!(account_card)),
        palette,
        palette.bg_card,
        Vec4f::default(),
        0.0,
        12.0,
    );
    for card_id in [
        ids!(settings_card_services) as &[LiveId],
        ids!(settings_card_connect),
        ids!(settings_card_sync),
        ids!(settings_card_audio),
        ids!(settings_card_uncensor),
        ids!(settings_card_yt),
        ids!(settings_card_theme),
        ids!(settings_card_storage),
        ids!(settings_card_winter),
    ] {
        let mut card = ui.widget(cx, card_id);
        if palette.is_liquid_glass {
            let border = srgba(0xffffff, 0.10);
            script_apply_eval!(cx, card, {
                draw_bg +: {
                    color: #(palette.bg_card)
                    border_radius: 12.0
                    border_size: 1.0
                    border_color: #(border)
                }
            });
            if let Some(mut v) = card.as_view().borrow_mut() {
                v.layout.padding = Inset {
                    top: 2.0,
                    right: 14.0,
                    bottom: 2.0,
                    left: 14.0,
                };
            }
        } else {
            script_apply_eval!(cx, card, {
                draw_bg +: {
                    color: #(Vec4f::default())
                    border_radius: 0.0
                    border_size: 0.0
                    border_color: #(Vec4f::default())
                }
            });
            if let Some(mut v) = card.as_view().borrow_mut() {
                v.layout.padding = Inset::default();
            }
        }
    }
    tint_with_border(
        cx,
        ui.widget(cx, ids!(account_avatar_wrap)),
        palette.bg_hover,
        palette.accent_primary,
    );
    ui.label(cx, ids!(account_avatar_initial))
        .set_text_color(cx, palette.ivory);
    ui.label(cx, ids!(account_kicker))
        .set_text_color(cx, palette.text_muted);
    ui.label(cx, ids!(account_label))
        .set_text_color(cx, palette.ivory);
    ui.label(cx, ids!(account_sub_label))
        .set_text_color(cx, palette.accent_primary);
    ui.label(cx, ids!(btn_account_action.label))
        .set_text_color(cx, palette.text_secondary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_connect_qr)),
        palette.cta_bg,
        Vec4f::default(),
    );
    ui.label(cx, ids!(btn_connect_qr.label))
        .set_text_color(cx, palette.cta_fg);
    for id in [
        ids!(btn_connect_code) as &[LiveId],
        ids!(btn_connect_show_qr),
        ids!(btn_connect_create_code),
        ids!(btn_yt_check),
    ] {
        tint_with_border(
            cx,
            ui.widget(cx, id),
            palette.bg_card,
            palette.hairline_hi,
        );
        ui.label(cx, &[id[0], id!(label)])
            .set_text_color(cx, palette.ivory);
    }
    ui.label(cx, ids!(connect_status_note))
        .set_text_color(cx, palette.text_secondary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_sync_qr)),
        palette.cta_bg,
        Vec4f::default(),
    );
    ui.label(cx, ids!(btn_sync_qr.label))
        .set_text_color(cx, palette.cta_fg);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_sync_now)),
        palette.bg_card,
        palette.hairline_hi,
    );
    ui.label(cx, ids!(btn_sync_now.label))
        .set_text_color(cx, palette.ivory);
    ui.label(cx, ids!(sync_status_note))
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
    ui.label(cx, ids!(pref_provider_mode.value))
        .set_text_color(cx, palette.mint);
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
    for id in [
        ids!(motion_hint),
        ids!(perf_status),
        ids!(winter_note),
        ids!(uncensor_status_note),
        ids!(yt_status_note),
    ] {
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

    let input = ui.text_input(cx, ids!(settings_query.input));
    if input.changed(actions).is_some() {
        state.settings_query = input.text();
        sync_sections(ui, cx, state);
        return Vec::new();
    }
    if tap!(settings_reset) {
        select_section(ui, cx, state, state.settings_section);
        return Vec::new();
    }
    for (index, id) in TABS.iter().enumerate() {
        if tapped(ui.widget(cx, id), actions, cx) {
            select_section(ui, cx, state, index);
            return Vec::new();
        }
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
            if cfg!(target_os = "ios") {
                "Управление на экране блокировки, в Пункте управления и с AirPods активно"
            } else {
                "Подключите телефон к автомобилю и выберите Noctune в Android Auto"
            }
            .into(),
        )];
    }

    if tap!(btn_open_profile) {
        if state.provider_mode.is_youtube_only() {
            state.return_route = Some(NavRoute::Settings);
            return vec![UiAction::Navigate(NavRoute::Profile)];
        }
        if let Some(core) = runtime::get_core() {
            if core.state.read().account.is_some() {
                state.return_route = Some(NavRoute::Settings);
                return vec![UiAction::Navigate(NavRoute::Profile)];
            }
            return vec![UiAction::ShowAuthOverlay {
                visible: true,
                dismissible: true,
            }];
        }
        return Vec::new();
    }

    if tap!(btn_account_action) {
        if state.provider_mode.is_youtube_only() {
            return vec![UiAction::YtOpenAuthSheet];
        }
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

    if tap!(pref_connect_enabled) {
        return vec![UiAction::ConnectToggleEnabled];
    }
    if tap!(pref_connect_name) {
        return vec![UiAction::OpenConnectSheet(ConnectSheetMode::EditDeviceName)];
    }
    if tap!(pref_connect_mode) {
        let current = state.connect.config.relay_mode;
        return vec![UiAction::OpenChoices {
            title: "Сервер Noctune Connect".into(),
            hint: "Выберите официальный relay, общую сеть сообщества или свой сервер.".into(),
            options: [
                ConnectRelayMode::Official,
                ConnectRelayMode::OfficialAndCommunity,
                ConnectRelayMode::Private,
            ]
            .into_iter()
            .map(|mode| ChoiceEntry::new(ChoiceValue::ConnectRelayMode(mode), mode.label(), mode == current))
            .collect(),
        }];
    }
    if tap!(pref_connect_url) {
        return vec![UiAction::OpenConnectSheet(ConnectSheetMode::EditPrivateUrl)];
    }
    if tap!(btn_connect_qr) {
        return vec![UiAction::OpenQrScanner];
    }
    if tap!(btn_connect_code) {
        return vec![UiAction::OpenConnectSheet(ConnectSheetMode::JoinInput)];
    }
    if tap!(btn_connect_show_qr) {
        return vec![UiAction::ConnectGenerateQr];
    }
    if tap!(btn_connect_create_code) {
        return vec![UiAction::ConnectCreateCode];
    }
    if tap!(pref_connect_devices) {
        let non_self: Vec<ChoiceEntry> = state
            .connect
            .trusted_devices
            .iter()
            .filter(|d| !d.is_self)
            .map(|d| {
                ChoiceEntry::new(
                    ChoiceValue::ConnectTrustedDeviceSelect {
                        device_id: d.device_id.clone(),
                        device_name: d.device_name.clone(),
                    },
                    format!(
                        "{} · {} ({})",
                        d.device_name, d.device_kind_label, d.fingerprint
                    ),
                    false,
                )
            })
            .collect();
        if non_self.is_empty() {
            return vec![UiAction::OpenConnectSheet(ConnectSheetMode::Devices)];
        }
        return vec![UiAction::OpenChoices {
            title: "Доверенные устройства".into(),
            hint: "Нажмите на устройство, чтобы отозвать доступ.".into(),
            options: non_self,
        }];
    }

    if tap!(pref_provider_mode) {
        return vec![UiAction::OpenProviderModePicker];
    }
    if tap!(pref_yt_proxy) {
        return vec![UiAction::YtOpenProxySheet];
    }
    if tap!(btn_yt_check) {
        return vec![UiAction::YtCheckConnection];
    }
    if tap!(pref_yt_auth) {
        return vec![UiAction::YtOpenAuthSheet];
    }
    if tap!(pref_sync_yt_auth) {
        return vec![UiAction::ToggleCloudSyncYtAuth];
    }

    let Some(core) = runtime::get_core() else {
        return Vec::new();
    };

    if tap!(pref_adaptive_quality) {
        let next = !core.state.read().settings.adaptive_quality;
        core.set_adaptive_quality(next);
        return vec![UiAction::SyncUi];
    }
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
    if tap!(pref_uncensor) {
        let next = !core.state.read().settings.modules.prefer_original_tracks;
        core.set_uncensor_enabled(next);
        return vec![
            UiAction::ShowToast(
                if next {
                    "Оригинальные и Explicit версии включены"
                } else {
                    "Модуль выключен — кэш и базы в памяти очищены"
                }
                .into(),
            ),
            UiAction::SyncUi,
        ];
    }
    if tap!(pref_uncensor_manifests) {
        let st = core.state.read();
        let (title, hint, options) = crate::uncensor_ui::build_manifest_choices(&st);
        return vec![UiAction::OpenChoices {
            title,
            hint,
            options,
        }];
    }
    if tap!(pref_local_audio_dir) {
        let st = core.state.read();
        let (title, hint, options) = crate::uncensor_ui::build_local_dir_choices(&st);
        return vec![UiAction::OpenChoices {
            title,
            hint,
            options,
        }];
    }
    if tap!(pref_uncensor_overrides) {
        let st = core.state.read();
        let (title, hint, options) =
            crate::uncensor_ui::build_overrides_choices(&st, core.uncensor_cache_len());
        return vec![UiAction::OpenChoices {
            title,
            hint,
            options,
        }];
    }
    if tap!(pref_yt_enabled) {
        let next = !core.state.read().settings.yt_music.enabled;
        return vec![UiAction::YtToggleEnabled(next)];
    }
    if tap!(pref_yt_lan_client) {
        let next = !core.state.read().settings.yt_music.use_lan_gateway;
        return vec![UiAction::YtToggleUseLanGateway(next)];
    }
    if tap!(pref_yt_fallback) {
        let next = !core.state.read().settings.yt_music.auto_fallback;
        return vec![UiAction::YtToggleAutoFallback(next)];
    }
    if tap!(pref_yt_uncensor) {
        let next = !core.state.read().settings.yt_music.auto_uncensor;
        return vec![UiAction::YtToggleAutoUncensor(next)];
    }
    if tap!(pref_yt_unified_search) {
        let next = !core.state.read().settings.yt_music.unified_search;
        return vec![UiAction::YtToggleUnifiedSearch(next)];
    }
    if tap!(pref_yt_wave_mix) {
        let cur = core.state.read().settings.yt_music.super_wave_yt_percent;
        let options = [0u8, 15, 25, 50, 75, 100]
            .into_iter()
            .map(|pct| {
                let label = if pct == 0 {
                    "Только Яндекс (0%)".to_owned()
                } else if pct == 100 {
                    "Только YouTube Music (100%)".to_owned()
                } else {
                    format!("{pct}% треков с YouTube Music")
                };
                ChoiceEntry::new(ChoiceValue::YtWaveMix(pct), label, cur == pct)
            })
            .collect();
        return vec![UiAction::OpenChoices {
            title: "Доля YT в Супер-Волне".into(),
            hint: "Сколько рекомендаций подмешивать из YouTube Music".into(),
            options,
        }];
    }
    if tap!(pref_interface) {
        use crate::state::MobileInterface::{Classic, LiquidGlass, Monolith};
        return vec![UiAction::OpenChoices {
            title: "Интерфейс".into(),
            hint: "Акцент сохраняется при переключении".into(),
            options: [
                (Classic, "Классический"),
                (Monolith, "Monolith"),
                (LiquidGlass, "Жидкое стекло"),
            ]
            .into_iter()
            .map(|(value, title)| {
                ChoiceEntry::new(ChoiceValue::Interface(value), title, state.interface == value)
            })
            .collect(),
        }];
    }
    if tap!(pref_nav_labels) {
        if state.interface == crate::state::MobileInterface::LiquidGlass {
            state.mobile_lg_nav_labels = !state.mobile_lg_nav_labels;
            let next = state.mobile_lg_nav_labels;
            core.mutate_settings(|s| s.mobile_lg_nav_labels = Some(next));
        } else {
            core.mutate_settings(|s| s.mobile_nav_labels = !s.mobile_nav_labels);
        }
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
    if tap!(btn_sync_qr) {
        return vec![UiAction::OpenQrScanner];
    }
    if tap!(btn_sync_now) {
        return vec![UiAction::SyncCloudNow];
    }
    if tap!(pref_sync_paste) {
        return vec![UiAction::PasteCloudSyncCode];
    }
    if tap!(pref_sync_auto) {
        return vec![UiAction::ToggleCloudAutoSync];
    }
    if tap!(pref_sync_profile) {
        return vec![UiAction::ToggleCloudSyncProfile];
    }
    if tap!(pref_sync_mode) {
        let current = core.cloud_sync_config().backend;
        return vec![UiAction::OpenChoices {
            title: "Облачная синхронизация".into(),
            hint: "Для быстрого переноса настроек отсканируйте QR-код на компьютере.".into(),
            options: [
                CloudSyncBackend::Disabled,
                CloudSyncBackend::Nostr,
                CloudSyncBackend::WebDav,
            ]
            .into_iter()
            .map(|b| ChoiceEntry::new(ChoiceValue::CloudSyncBackend(b), sync_backend_label(b), b == current))
            .collect(),
        }];
    }
    if tap!(pref_notifications) {
        return vec![UiAction::RequestNotificationPermission];
    }
    if tap!(pref_camera) {
        return vec![UiAction::RequestCameraPermission];
    }
    if tap!(pref_debug_report) {
        return vec![UiAction::CollectDebugReport];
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
    if tap!(pref_reduce_transparency) {
        core.mutate_settings(|s| s.mobile_reduce_transparency = !s.mobile_reduce_transparency);
        return vec![UiAction::SyncUi];
    }
    if tap!(pref_ios_live_activity) {
        core.mutate_settings(|s| s.ios_live_activity = !s.ios_live_activity);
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
            title: "Очистить кэш?".into(),
            hint: "Удалит обложки и буфер треков. Скачанная музыка останется.".into(),
            options: vec![ChoiceEntry::new(
                ChoiceValue::ClearCovers,
                "Очистить кэш",
                false,
            )],
        }];
    }
    if tap!(pref_offline) {
        state.moving_playlist = None;
        state.folder = None;
        state.opened_playlist = None;
        state.opened_artist = None;
        state.artist_show_all_releases = false;
        state.artist_albums_loading = false;
        state.return_route = Some(NavRoute::Settings);
        state.lib_sub = LibrarySubTab::Offline;
        return vec![UiAction::Navigate(NavRoute::Library)];
    }

    Vec::new()
}
