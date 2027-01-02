use super::*;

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
    ids!(pref_ios_live_activity),
    ids!(pref_nav_labels),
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

const GROUP_IDS: [&[LiveId]; 12] = [
    ids!(settings_group_services),
    ids!(settings_group_sync),
    ids!(settings_group_connect),
    ids!(settings_group_audio),
    ids!(settings_group_uncensor),
    ids!(settings_group_yt),
    ids!(settings_group_theme),
    ids!(settings_group_lyrics),
    ids!(settings_group_storage),
    ids!(settings_group_data),
    ids!(settings_group_winter),
    ids!(settings_group_bg),
];

const HEADING_IDS: [&[LiveId]; 13] = [
    ids!(settings_heading_services),
    ids!(settings_heading_sync),
    ids!(settings_heading_connect),
    ids!(settings_heading_audio),
    ids!(settings_heading_uncensor),
    ids!(settings_heading_yt),
    ids!(settings_heading_theme),
    ids!(settings_heading_lyrics),
    ids!(settings_heading_storage),
    ids!(settings_heading_data),
    ids!(settings_heading_winter),
    ids!(settings_heading_bg),
    ids!(settings_heading_auto),
];

const DIVIDER_IDS: [&[LiveId]; 40] = [
    ids!(settings_div_sync_0),
    ids!(settings_div_sync_1),
    ids!(settings_div_sync_2),
    ids!(settings_div_sync_3),
    ids!(settings_div_connect_0),
    ids!(settings_div_connect_1),
    ids!(settings_div_connect_2),
    ids!(settings_div_connect_3),
    ids!(settings_div_0),
    ids!(settings_div_audio_adapt),
    ids!(settings_div_1),
    ids!(settings_div_2),
    ids!(settings_div_unc_0),
    ids!(settings_div_unc_1),
    ids!(settings_div_unc_2),
    ids!(settings_div_yt_0),
    ids!(settings_div_yt_1),
    ids!(settings_div_yt_2),
    ids!(settings_div_yt_3),
    ids!(settings_div_yt_4),
    ids!(settings_div_yt_5),
    ids!(settings_div_yt_6),
    ids!(settings_div_theme_iface),
    ids!(settings_div_3),
    ids!(settings_div_4),
    ids!(settings_div_5),
    ids!(settings_div_theme_motion),
    ids!(settings_div_theme_transp),
    ids!(settings_div_theme_ios),
    ids!(settings_div_6),
    ids!(settings_div_7),
    ids!(settings_div_8),
    ids!(settings_div_9),
    ids!(settings_div_10),
    ids!(settings_div_11),
    ids!(settings_div_12),
    ids!(settings_div_13),
    ids!(settings_div_14),
    ids!(settings_div_15),
    ids!(settings_div_16),
];

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.ClassicSettingsPage = View{
        visible: false
        width: Fill height: Fill
        flow: Down

        ClassicScreenBar{
            padding: Inset{left: 16 right: 16}
            settings_title := ClassicScreenTitle{ text: "Настройки" draw_text.text_style: theme.font_bold{font_size: 18.0} }
        }

        classic_settings_scroll := ScrollYView{
            width: Fill height: Fill flow: Down
            View{
                width: Fill height: Fit
                flow: Down spacing: 6
                padding: Inset{left: 16 right: 16 top: 8 bottom: 28}

                settings_nav := SettingsNavigator{}
                section_account := View{
                    width: Fill height: Fit flow: Down spacing: 6
                account_card := RoundedView{
                    width: Fill height: Fit
                    padding: Inset{left: 12 right: 12 top: 10 bottom: 10}
                    flow: Right spacing: 8
                    align: Align{y: 0.5}
                    draw_bg.color: #x161618
                    draw_bg.border_radius: 7.0
                    draw_bg.border_size: 1.0
                    draw_bg.border_color: #x2c2c38

                    btn_open_profile := TabItem{
                        width: Fill height: 56
                        content := View{
                            width: Fill height: Fill
                            flow: Right spacing: 10
                            align: Align{y: 0.5}
                            account_avatar_wrap := RoundedView{
                                width: 44 height: 44
                                flow: Overlay align: Center padding: 0
                                draw_bg.color: #x22222c
                                draw_bg.border_radius: 11.0
                                draw_bg.border_size: 1.0
                                draw_bg.border_color: #xffcc00
                                account_avatar_initial := Label{
                                    padding: 0
                                    text: "Я"
                                    draw_text.color: #xffffff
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
                                    text: "Яндекс ID"
                                    draw_text.color: #x99999f
                                    draw_text.text_style: theme.font_regular{font_size: 8.5}
                                }
                                account_label := Label{
                                    width: Fill padding: 0
                                    max_lines: 1 text_overflow: Ellipsis
                                    text: "Мой профиль"
                                    draw_text.color: #xffffff
                                    draw_text.text_style: theme.font_bold{font_size: 11.25}
                                }
                                account_sub_label := Label{
                                    width: Fill padding: 0
                                    max_lines: 1 text_overflow: Ellipsis
                                    text: "Профиль и Плюс ›"
                                    draw_text.color: #xffcc00
                                    draw_text.text_style: theme.font_regular{font_size: 8.5}
                                }
                            }
                        }
                        press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Открыть профиль Яндекс ID" }
                    }
                    btn_account_action := ClassicSubtleBtn{ height: 48 content.label.text: "Выйти" }
                }

                settings_heading_services := ClassicSettingsHeading{text: "Сервисы"}
                settings_group_services := ClassicSettingsGroup{
                    pref_provider_mode := ClassicPreference{
                        row.name.text: "Режим сервисов"
                        row.value.width: Fit
                        row.value.text: "ЯМ + YT"
                        press_pad.a11y_name: "Режим музыкальных сервисов"
                    }
                }

                }
                section_sync := View{
                    width: Fill height: Fit flow: Down spacing: 6
                settings_heading_sync := ClassicSettingsHeading{text: "Облачная синхронизация"}
                View{
                    width: Fill height: Fit
                    padding: Inset{top: 2 bottom: 4}
                    flow: Right spacing: 8
                    btn_sync_qr := ClassicAccentBtn{
                        width: Fill height: 48
                        content.label.text: "Сканировать QR"
                        press_pad.a11y_name: "Сканировать QR синхронизации"
                    }
                    btn_sync_now := ClassicSubtleBtn{
                        width: Fit height: 48
                        content.label.text: "Обновить"
                        press_pad.a11y_name: "Синхронизировать сейчас"
                    }
                }
                settings_group_sync := ClassicSettingsGroup{
                    pref_sync_mode := ClassicPreference{ row.name.text: "Режим" row.value.width: Fit row.value.text: "Выкл" press_pad.a11y_name: "Режим синхронизации" }
                    settings_div_sync_0 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_sync_paste := ClassicPreference{ row.name.text: "Код с ПК" row.value.text: "Вставить" press_pad.a11y_name: "Вставить код синхронизации" }
                    settings_div_sync_1 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_sync_auto := ClassicTogglePreference{ row.name.text: "Автосинхронизация" press_pad.a11y_name: "Автосинхронизация" }
                    settings_div_sync_2 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_sync_profile := ClassicTogglePreference{ row.name.text: "Настройки, папки и пресеты" press_pad.a11y_name: "Синхронизировать профиль" }
                    settings_div_sync_3 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_sync_yt_auth := ClassicTogglePreference{ row.name.text: "Вход YouTube Music (E2E)" press_pad.a11y_name: "Синхронизировать вход YouTube Music" }
                }
                sync_status_note := ClassicNote{
                    max_lines: 3 text_overflow: Ellipsis
                    text: "Откройте на компьютере Настройки → Синхронизация → «QR для телефона»."
                }

                }
                section_connect := View{
                    width: Fill height: Fit flow: Down spacing: 6
                settings_heading_connect := ClassicSettingsHeading{text: "NOCTUNE CONNECT"}
                View{
                    width: Fill height: Fit
                    padding: Inset{top: 2 bottom: 2}
                    flow: Right spacing: 8
                    btn_connect_qr := ClassicAccentBtn{
                        width: Fill height: 48
                        content.label.text: "Сканировать QR"
                        press_pad.a11y_name: "Сканировать QR Noctune Connect"
                    }
                    btn_connect_code := ClassicSubtleBtn{
                        width: Fill height: 48
                        content.label.text: "Ввести код"
                        press_pad.a11y_name: "Ввести 8-значный код или ссылку"
                    }
                }
                View{
                    width: Fill height: Fit
                    padding: Inset{top: 2 bottom: 4}
                    flow: Right spacing: 8
                    btn_connect_show_qr := ClassicSubtleBtn{
                        width: Fill height: 48
                        content.label.text: "Показать QR"
                        press_pad.a11y_name: "Показать QR для подключения"
                    }
                    btn_connect_create_code := ClassicSubtleBtn{
                        width: Fill height: 48
                        content.label.text: "Создать код"
                        press_pad.a11y_name: "Создать 8-значный код подключения"
                    }
                }
                settings_group_connect := ClassicSettingsGroup{
                    pref_connect_enabled := ClassicTogglePreference{ row.name.text: "Noctune Connect" press_pad.a11y_name: "Включить Noctune Connect" }
                    settings_div_connect_0 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_connect_name := ClassicPreference{ row.name.text: "Имя устройства" row.value.text: "—" press_pad.a11y_name: "Изменить имя устройства Connect" }
                    settings_div_connect_1 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_connect_mode := ClassicPreference{ row.name.text: "Сервер" row.value.width: Fit row.value.text: "Официальный сервер" press_pad.a11y_name: "Режим сервера Connect" }
                    settings_div_connect_2 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_connect_url := ClassicPreference{ row.name.text: "Свой сервер" row.value.text: "Не задан" press_pad.a11y_name: "Адрес своего сервера Connect" }
                    settings_div_connect_3 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_connect_devices := ClassicPreference{ row.name.text: "Доверенные устройства" row.value.width: Fit row.value.text: "0" press_pad.a11y_name: "Доверенные устройства и отзыв доступа" }
                }
                connect_status_note := ClassicNote{
                    max_lines: 3 text_overflow: Ellipsis
                    text: "Подключите компьютер и телефон в одну комнату для общего управления."
                }

                }
                section_audio := View{
                    width: Fill height: Fit flow: Down spacing: 6
                settings_heading_audio := ClassicSettingsHeading{text: "Звук"}
                settings_group_audio := ClassicSettingsGroup{
                    pref_quality := ClassicPreference{ row.name.text: "Качество" row.value.text: "FLAC" press_pad.a11y_name: "Качество" }
                    settings_div_audio_adapt := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_adaptive_quality := ClassicTogglePreference{ row.name.text: "Адаптивное качество" press_pad.a11y_name: "Адаптивное качество при слабой сети" }
                    settings_div_0 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    btn_norm_toggle := ClassicTogglePreference{ row.name.text: "Выровнять громкость" press_pad.a11y_name: "Выровнять громкость" }
                    settings_div_1 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_fade := ClassicPreference{ row.name.text: "Кроссфейд" row.value.text: "Выкл" press_pad.a11y_name: "Кроссфейд" }
                    settings_div_2 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    open_eq := ClassicPreference{ row.name.text: "Эквалайзер" row.value.text: "Ровно" press_pad.a11y_name: "Эквалайзер" }
                }

                }
                section_uncensor := View{
                    width: Fill height: Fit flow: Down spacing: 6
                settings_heading_uncensor := ClassicSettingsHeading{text: "Оригинальные и Explicit версии"}
                settings_group_uncensor := ClassicSettingsGroup{
                    pref_uncensor := ClassicTogglePreference{ row.name.text: "Автоподбор оригиналов" press_pad.a11y_name: "Автоподбор оригинальных и Explicit версий" }
                    settings_div_unc_0 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_uncensor_manifests := ClassicPreference{ row.name.text: "Базы подмен" row.value.width: Fit row.value.text: "Выкл" press_pad.a11y_name: "Базы подмен Uncensor" }
                    settings_div_unc_1 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_local_audio_dir := ClassicPreference{ row.name.text: "Папка локальных файлов" row.value.width: Fit row.value.text: "local_audio" press_pad.a11y_name: "Папка локальных аудиофайлов" }
                    settings_div_unc_2 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_uncensor_overrides := ClassicPreference{ row.name.text: "Замены треков" row.value.width: Fit row.value.text: "Нет" press_pad.a11y_name: "Управление заменами треков и сброс" }
                }
                uncensor_status_note := ClassicNote{
                    max_lines: 3 text_overflow: Ellipsis
                    text: "Выключено (кэш и базы в памяти очищены)."
                }

                }
                section_yt := View{
                    width: Fill height: Fit flow: Down spacing: 6
                settings_heading_yt := ClassicSettingsHeading{text: "YouTube Music"}
                settings_group_yt := ClassicSettingsGroup{
                    pref_yt_enabled := ClassicTogglePreference{ row.name.text: "YouTube Music" press_pad.a11y_name: "Включить YouTube Music" }
                    settings_div_yt_0 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_yt_proxy := ClassicPreference{ row.name.text: "SOCKS5 / HTTP прокси" row.value.width: Fit row.value.text: "Нет" press_pad.a11y_name: "SOCKS5 или HTTP прокси для YouTube Music" }
                    settings_div_yt_1 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_yt_lan_client := ClassicTogglePreference{ row.name.text: "Через ПК / Колонку (LAN)" press_pad.a11y_name: "Проксировать YouTube Music через ПК или Колонку в локальной сети" }
                    settings_div_yt_2 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_yt_fallback := ClassicTogglePreference{ row.name.text: "Автозамена недоступных (YT)" press_pad.a11y_name: "Автозамена недоступных треков с YouTube Music" }
                    settings_div_yt_3 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_yt_uncensor := ClassicTogglePreference{ row.name.text: "Авто-разблокировка Uncensor (YT)" press_pad.a11y_name: "Автопоиск оригинальных версий на YouTube Music" }
                    settings_div_yt_4 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_yt_unified_search := ClassicTogglePreference{ row.name.text: "Единый поиск (ЯМ + YT)" press_pad.a11y_name: "Единый поиск по Яндекс Музыке и YouTube Music" }
                    settings_div_yt_5 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_yt_wave_mix := ClassicPreference{ row.name.text: "Доля YT в Супер-Волне" row.value.width: Fit row.value.text: "25%" press_pad.a11y_name: "Доля треков YouTube Music в Супер-Волне" }
                    settings_div_yt_6 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_yt_auth := ClassicPreference{ row.name.text: "Аккаунт YouTube Music" row.value.width: Fit row.value.text: "Гость" press_pad.a11y_name: "Аккаунт YouTube Music" }
                }
                yt_check_wrap := View{
                    width: Fill height: Fit
                    padding: Inset{top: 2 bottom: 2}
                    btn_yt_check := ClassicSubtleBtn{
                        width: Fill height: 48
                        content.label.text: "Проверить соединение"
                        press_pad.a11y_name: "Проверить соединение с YouTube Music"
                    }
                }
                yt_status_note := ClassicNote{
                    max_lines: 3 text_overflow: Ellipsis
                    text: "YT: не проверялось"
                }

                }
                section_theme := View{
                    width: Fill height: Fit flow: Down spacing: 6
                settings_heading_theme := ClassicSettingsHeading{text: "Оформление"}
                settings_group_theme := ClassicSettingsGroup{
                    pref_interface := ClassicPreference{ row.name.text: "Интерфейс" row.value.width: Fit row.value.text: "Классический" press_pad.a11y_name: "Интерфейс" }
                    settings_div_theme_iface := SolidView{ width: Fill height: 1 draw_bg.color: #x342f39 }
                    pref_accent := ClassicPreference{ row.name.text: "Акцент" row.value.text: "Золото" press_pad.a11y_name: "Акцент" }
                    settings_div_3 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_bg := ClassicPreference{ row.name.text: "Фон" row.value.width: 118 row.value.text: "OLED Чёрный" press_pad.a11y_name: "Фон" }
                    settings_div_4 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_reset_colors := ClassicPreference{ row.name.text: "Цвета по умолчанию" row.value.text: "Сбросить" press_pad.a11y_name: "Цвета по умолчанию" }
                    settings_div_5 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_nav_labels := ClassicTogglePreference{ row.name.text: "Подписи нижней панели" press_pad.a11y_name: "Подписи нижней панели" }
                    settings_div_theme_motion := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_motion := ClassicTogglePreference{ row.name.text: "Меньше движения" press_pad.a11y_name: "Меньше движения" }
                    settings_div_theme_transp := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_reduce_transparency := ClassicTogglePreference{ row.name.text: "Снизить прозрачность" press_pad.a11y_name: "Снизить прозрачность" }
                    settings_div_theme_ios := SolidView{visible: false width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_ios_live_activity := ClassicTogglePreference{ visible: false row.name.text: "Dynamic Island и Live Activity" press_pad.a11y_name: "Dynamic Island и Live Activity" }
                }
                motion_hint := ClassicNote{visible: false text: "Снег и анимация кота приостановлены."}

                settings_heading_lyrics := ClassicSettingsHeading{text: "Текст песен"}
                settings_group_lyrics := ClassicSettingsGroup{
                    pref_follow := ClassicTogglePreference{ row.name.text: "Следить за текстом" press_pad.a11y_name: "Следить за текстом" }
                    settings_div_6 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_offset := ClassicPreference{ row.name.text: "Сдвиг текста" row.value.text: "0 мс" press_pad.a11y_name: "Сдвиг текста" }
                }

                }
                section_storage := View{
                    width: Fill height: Fit flow: Down spacing: 6
                settings_heading_storage := ClassicSettingsHeading{text: "Память"}
                settings_group_storage := ClassicSettingsGroup{
                    pref_offline := ClassicPreference{ row.name.text: "Загрузки" row.value.text: "—" press_pad.a11y_name: "Загрузки" }
                    settings_div_7 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_budget := ClassicPreference{ row.name.text: "Лимит обложек" row.value.text: "1 ГБ" press_pad.a11y_name: "Лимит обложек" }
                    settings_div_8 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_clear := ClassicPreference{ row.name.text: "Очистить кэш" row.value.text: "—" press_pad.a11y_name: "Очистить кэш" }
                }
                storage_note := ClassicNote{text: "Очистка кэша не удаляет скачанную музыку."}

                settings_heading_data := ClassicSettingsHeading{text: "Устройства и данные"}
                settings_group_data := ClassicSettingsGroup{
                    pref_ynison := ClassicTogglePreference{ row.name.text: "Устройства Яндекса" press_pad.a11y_name: "Устройства Яндекса" }
                    settings_div_9 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_stats := ClassicTogglePreference{ row.name.text: "История для итогов" press_pad.a11y_name: "История для итогов" }
                    settings_div_10 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_measure := ClassicTogglePreference{ row.name.text: "Диагностика" press_pad.a11y_name: "Диагностика" }
                }
                perf_status := ClassicNote{visible: false max_lines: 3 text_overflow: Ellipsis text: ""}
                device_info := ClassicNote{visible: false max_lines: 3 text_overflow: Ellipsis}

                }
                section_winter := View{
                    width: Fill height: Fit flow: Down spacing: 6
                settings_heading_winter := ClassicSettingsHeading{text: "Зимние эффекты"}
                settings_group_winter := ClassicSettingsGroup{
                    pref_snow := ClassicTogglePreference{ row.name.text: "Снег" press_pad.a11y_name: "Снег" }
                    settings_div_11 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_lights := ClassicTogglePreference{ row.name.text: "Гирлянда" press_pad.a11y_name: "Гирлянда" }
                    settings_div_12 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_cat := ClassicTogglePreference{ row.name.text: "Кот чинит лампочки" press_pad.a11y_name: "Кот чинит лампочки" }
                    settings_div_13 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_coat := ClassicPreference{ row.name.text: "Окрас кота" row.value.text: "Рыжий" press_pad.a11y_name: "Окрас кота" }
                }
                winter_note := ClassicNote{text: "Гирлянда работает с 15 декабря по 15 января. Касайтесь лампочек, чтобы разбить или заменить их. Рыбка возвращает кота."}

                settings_heading_bg := ClassicSettingsHeading{text: "Разрешения и фон"}
                settings_group_bg := ClassicSettingsGroup{
                    pref_notifications := ClassicPreference{ row.name.text: "Уведомления" row.value.width: Fit row.value.text: "Проверить" press_pad.a11y_name: "Разрешение на уведомления" }
                    settings_div_14 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_camera := ClassicPreference{ row.name.text: "Камера (QR)" row.value.width: Fit row.value.text: "Проверить" press_pad.a11y_name: "Разрешение на камеру" }
                    settings_div_15 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    pref_debug_report := ClassicPreference{ row.name.text: "Собрать дебаг-отчёт" row.value.width: Fit row.value.text: "Скопировать" press_pad.a11y_name: "Собрать и скопировать отладочный отчёт" }
                    settings_div_16 := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                    service_info := ClassicActionPreference{
                        row.name.text: "Android Auto · Фон"
                        row.value.width: Fit
                        row.value.text: "АВТО"
                        press_pad.a11y_name: "Android Auto"
                    }
                }
                service_status_note := ClassicNote{visible: false text: ""}

                settings_heading_auto := ClassicSettingsHeading{text: "Android Auto"}
                auto_note := ClassicNote{text: "Подключите телефон к автомобилю и выберите Noctune в списке медиаприложений."}
                version_note := ClassicNote{text: "Noctune  ·  0.9.5"}
                }
            }
        }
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

    for (id, enabled) in [
        (ids!(pref_snow), s.snow_effect),
        (ids!(pref_lights), s.holiday_lights),
        (ids!(pref_cat), s.holiday_cat_repairs),
        (ids!(pref_motion), s.mobile_reduce_motion),
        (ids!(pref_reduce_transparency), s.mobile_reduce_transparency),
        (ids!(pref_ios_live_activity), s.ios_live_activity),
        (ids!(pref_nav_labels), s.mobile_nav_labels),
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
    ui.view(cx, ids!(settings_div_sync_3))
        .set_visible(cx, yt_used);
    ui.view(cx, ids!(pref_sync_yt_auth))
        .set_visible(cx, yt_used);
    ui.view(cx, ids!(pref_quality)).set_visible(cx, ym_used);
    ui.view(cx, ids!(settings_div_audio_adapt))
        .set_visible(cx, ym_used);
    ui.view(cx, ids!(pref_adaptive_quality))
        .set_visible(cx, ym_used);
    ui.view(cx, ids!(settings_div_0)).set_visible(cx, ym_used);
    ui.label(cx, ids!(settings_heading_uncensor))
        .set_visible(cx, ym_used);
    ui.view(cx, ids!(settings_group_uncensor))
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
    ui.view(cx, ids!(settings_div_9)).set_visible(cx, ym_used);
    ui.view(cx, ids!(pref_yt_enabled))
        .set_visible(cx, !provider_mode.is_youtube_only());
    ui.view(cx, ids!(settings_div_yt_0))
        .set_visible(cx, yt_hybrid);
    ui.view(cx, ids!(pref_yt_proxy)).set_visible(cx, yt_used);
    ui.view(cx, ids!(settings_div_yt_1))
        .set_visible(cx, yt_used);
    ui.view(cx, ids!(pref_yt_lan_client))
        .set_visible(cx, yt_used);
    ui.view(cx, ids!(settings_div_yt_2))
        .set_visible(cx, yt_hybrid);
    ui.view(cx, ids!(pref_yt_fallback))
        .set_visible(cx, yt_hybrid);
    ui.view(cx, ids!(settings_div_yt_3))
        .set_visible(cx, yt_hybrid);
    ui.view(cx, ids!(pref_yt_uncensor))
        .set_visible(cx, yt_hybrid);
    ui.view(cx, ids!(settings_div_yt_4))
        .set_visible(cx, yt_hybrid);
    ui.view(cx, ids!(pref_yt_unified_search))
        .set_visible(cx, yt_hybrid);
    ui.view(cx, ids!(settings_div_yt_5))
        .set_visible(cx, yt_hybrid);
    ui.view(cx, ids!(pref_yt_wave_mix))
        .set_visible(cx, yt_hybrid);
    ui.view(cx, ids!(settings_div_yt_6))
        .set_visible(cx, yt_used);
    ui.view(cx, ids!(pref_yt_auth)).set_visible(cx, yt_used);
    ui.view(cx, ids!(yt_check_wrap)).set_visible(cx, yt_used);
    ui.view(cx, ids!(btn_yt_check)).set_visible(cx, yt_used);
    ui.view(cx, ids!(settings_div_theme_ios))
        .set_visible(cx, cfg!(target_os = "ios"));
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

    if state.route == NavRoute::Settings {
        let connect = &state.connect;
        set_switch_visual(ui, cx, ids!(pref_connect_enabled), connect.enabled);
        let dev_name = if connect.config.device_name.trim().is_empty() {
            "—"
        } else {
            connect.config.device_name.as_str()
        };
        ui.label(cx, ids!(pref_connect_name.value))
            .set_text(cx, dev_name);
        ui.label(cx, ids!(pref_connect_mode.value))
            .set_text(cx, connect.config.relay_mode.label());
        let show_url = connect.config.relay_mode.is_private();
        ui.view(cx, ids!(settings_div_connect_2))
            .set_visible(cx, show_url);
        ui.view(cx, ids!(pref_connect_url))
            .set_visible(cx, show_url);
        let url_txt = if connect.config.private_relay_url.trim().is_empty() {
            "Указать".to_owned()
        } else {
            crate::uncensor_ui::truncate_chars(&connect.config.private_relay_url, 22)
        };
        ui.label(cx, ids!(pref_connect_url.value))
            .set_text(cx, &url_txt);
        ui.label(cx, ids!(pref_connect_devices.value)).set_text(
            cx,
            &crate::state::plural_ru(
                connect.trusted_devices.len(),
                "устройство",
                "устройства",
                "устройств",
            ),
        );
        let connect_note = if let Some(ref err) = connect.last_error {
            format!("Ошибка: {err}")
        } else if connect.is_remote {
            format!("Играет на {}", connect.active_device_name)
        } else if connect.connected {
            format!(
                "{} · {}",
                connect.status_text,
                crate::state::plural_ru(
                    connect.devices.len(),
                    "устройство",
                    "устройства",
                    "устройств",
                )
            )
        } else if connect.enabled {
            connect.status_text.clone()
        } else {
            "Выключено. Отсканируйте QR или введите 8-значный код с ПК.".into()
        };
        let connect_note_lbl = ui.label(cx, ids!(connect_status_note));
        connect_note_lbl.set_text(cx, &connect_note);
        connect_note_lbl.set_text_color(
            cx,
            if connect.last_error.is_some() {
                state.palette.danger_fg
            } else if connect.is_remote {
                state.palette.accent_primary
            } else if connect.connected {
                state.palette.mint
            } else {
                state.palette.text_secondary
            },
        );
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
                    .set_text(cx, "YouTube Music");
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
                ui.label(cx, ids!(account_avatar_initial))
                    .set_visible(cx, avatar_path.is_none());
                ui.widget(cx, ids!(account_avatar_img))
                    .set_visible(cx, avatar_path.is_some());
                if let Some(ref p) = avatar_path {
                    let _ = ui
                        .image(cx, ids!(account_avatar_img))
                        .load_image_file_in_background(cx, p);
                } else {
                    ui.image(cx, ids!(account_avatar_img))
                        .set_texture(cx, None);
                }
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
                    .set_text(cx, "Яндекс ID");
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
                ui.label(cx, ids!(account_avatar_initial))
                    .set_visible(cx, avatar_path.is_none());
                ui.widget(cx, ids!(account_avatar_img))
                    .set_visible(cx, avatar_path.is_some());
                if let Some(ref p) = avatar_path {
                    let _ = ui
                        .image(cx, ids!(account_avatar_img))
                        .load_image_file_in_background(cx, p);
                } else {
                    ui.image(cx, ids!(account_avatar_img))
                        .set_texture(cx, None);
                }
                ui.label(cx, ids!(btn_account_action.label)).set_text(
                    cx,
                    if st.account.is_some() {
                        "Выйти"
                    } else {
                        "Войти"
                    },
                );
            }

            let sync_cfg = core.cloud_sync_config();
            let sync_st = &st.cloud_sync;
            ui.label(cx, ids!(pref_sync_mode.value))
                .set_text(cx, sync_backend_label(sync_cfg.backend));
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
                "Подключено. Нажмите «Обновить» для синхронизации.".into()
            } else {
                "Откройте на компьютере Настройки → Синхронизация → «QR для телефона».".into()
            };
            ui.label(cx, ids!(sync_status_note)).set_text(cx, &note_text);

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
            let show_device_info = mode.uses_yandex() && st.settings.ynison_enabled;
            ui.label(cx, ids!(device_info))
                .set_visible(cx, show_device_info);
            if show_device_info {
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
                    .unwrap_or_else(|| "Нет данных об устройствах Яндекса.".into());
                ui.label(cx, ids!(device_info)).set_text(cx, &message);
            }
            let svc_row = ui.widget(cx, ids!(service_info));
            let svc_val = svc_row.label(cx, ids!(row.value));
            let svc_note = ui.label(cx, ids!(service_status_note));
            #[cfg(target_os = "android")]
            match state.service_status {
                Some(true) => {
                    svc_val.set_text(cx, "АКТИВЕН");
                    svc_val.set_text_color(cx, state.palette.mint);
                    svc_note.set_visible(cx, true);
                    svc_note.set_text(
                        cx,
                        "Служба плеера отвечает. Проверьте кнопки в панели мультимедиа.",
                    );
                }
                Some(false) => {
                    svc_val.set_text(cx, "ОЖИДАНИЕ");
                    svc_val.set_text_color(cx, state.palette.text_muted);
                    svc_note.set_visible(cx, true);
                    svc_note.set_text(
                        cx,
                        "Нет сигнала от службы. Запустите музыку и проверьте настройки уведомлений.",
                    );
                }
                None => {
                    svc_val.set_text(cx, "АВТО");
                    svc_val.set_text_color(cx, state.palette.text_muted);
                    svc_note.set_visible(cx, false);
                }
            }
            #[cfg(target_os = "ios")]
            {
                svc_row
                    .label(cx, ids!(row.name))
                    .set_text(cx, "Экран блокировки · Фон");
                svc_val.set_text(cx, "АКТИВЕН");
                svc_val.set_text_color(cx, state.palette.mint);
                svc_note.set_visible(cx, true);
                svc_note.set_text(cx, "Фоновое воспроизведение и Now Playing активны.");
                ui.label(cx, ids!(settings_heading_auto))
                    .set_text(cx, "Экран блокировки и AirPods");
                ui.label(cx, ids!(auto_note)).set_text(
                    cx,
                    "Управление музыкой работает на экране блокировки, в Пункте управления и с гарнитур.",
                );
            }
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            {
                svc_val.set_text(cx, "АВТО");
                svc_val.set_text_color(cx, state.palette.text_muted);
                svc_note.set_visible(cx, false);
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
        if state.route == NavRoute::Settings {
            ui.label(cx, ids!(device_info)).set_visible(cx, false);
        }
        if state.route == NavRoute::Settings && state.provider_mode.is_youtube_only() {
            ui.label(cx, ids!(account_kicker))
                .set_text(cx, "YouTube Music");
            ui.label(cx, ids!(account_label))
                .set_text(cx, "YouTube Music · Гость");
            ui.label(cx, ids!(account_avatar_initial))
                .set_text(cx, "YT");
            ui.label(cx, ids!(account_avatar_initial))
                .set_visible(cx, true);
            ui.widget(cx, ids!(account_avatar_img))
                .set_visible(cx, false);
            ui.image(cx, ids!(account_avatar_img))
                .set_texture(cx, None);
            ui.label(cx, ids!(account_sub_label))
                .set_text(cx, "Режим без Яндекс Музыки");
            ui.label(cx, ids!(btn_account_action.label))
                .set_text(cx, "Войти в YT");
        }
        let mut defaults = AppSettings::default();
        defaults.set_provider_mode(state.provider_mode);
        defaults.mobile_interface = state.interface;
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
    ui.label(cx, ids!(settings_title))
        .set_text_color(cx, palette.text_primary);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(settings_query)),
        palette.bg_input,
        palette.border_subtle,
    );
    let mut query_input = ui.widget(cx, ids!(settings_query.input));
    script_apply_eval!(cx, query_input, {
        draw_text +: {
            color: #(palette.text_primary)
            color_hover: #(palette.text_primary)
            color_focus: #(palette.text_primary)
            color_down: #(palette.text_primary)
            color_empty: #(palette.text_muted)
            color_empty_hover: #(palette.text_muted)
            color_empty_focus: #(palette.text_muted)
        }
        draw_cursor +: { color: #(palette.accent_primary) }
    });
    tint_with_border(
        cx,
        ui.widget(cx, ids!(settings_reset)),
        palette.bg_hover,
        palette.border_subtle,
    );
    ui.label(cx, ids!(settings_reset.content.label))
        .set_text_color(cx, palette.text_primary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(account_card)),
        palette.bg_card,
        palette.border_subtle,
    );
    tint_with_border(
        cx,
        ui.widget(cx, ids!(account_avatar_wrap)),
        palette.bg_hover,
        palette.accent_primary,
    );
    ui.label(cx, ids!(account_avatar_initial))
        .set_text_color(cx, palette.text_primary);
    ui.label(cx, ids!(account_kicker))
        .set_text_color(cx, palette.text_muted);
    ui.label(cx, ids!(account_label))
        .set_text_color(cx, palette.text_primary);
    ui.label(cx, ids!(account_sub_label))
        .set_text_color(cx, palette.accent_primary);
    let account_btn = ui.widget(cx, ids!(btn_account_action));
    tint_with_border(cx, account_btn, palette.bg_hover, palette.border_subtle);
    ui.label(cx, ids!(btn_account_action.label))
        .set_text_color(cx, palette.text_primary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_sync_qr)),
        palette.accent_primary,
        palette.accent_hover,
    );
    ui.label(cx, ids!(btn_sync_qr.label))
        .set_text_color(cx, palette.on_accent);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_sync_now)),
        palette.bg_hover,
        palette.border_subtle,
    );
    ui.label(cx, ids!(btn_sync_now.label))
        .set_text_color(cx, palette.text_primary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_connect_qr)),
        palette.accent_primary,
        palette.accent_hover,
    );
    ui.label(cx, ids!(btn_connect_qr.label))
        .set_text_color(cx, palette.on_accent);
    for id in [
        ids!(btn_connect_code),
        ids!(btn_connect_show_qr),
        ids!(btn_connect_create_code),
        ids!(btn_yt_check),
    ] {
        tint_with_border(
            cx,
            ui.widget(cx, id),
            palette.bg_hover,
            palette.border_subtle,
        );
        ui.label(cx, &[id[0], id!(label)])
            .set_text_color(cx, palette.text_primary);
    }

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
    for id in PREF_IDS {
        let pref = ui.widget(cx, id);
        pref.label(cx, ids!(row.name))
            .set_text_color(cx, palette.text_primary);
        pref.label(cx, ids!(row.value))
            .set_text_color(cx, palette.text_secondary);
    }
    ui.label(cx, ids!(pref_provider_mode.value))
        .set_text_color(cx, palette.mint);
    ui.label(cx, ids!(pref_accent.value))
        .set_text_color(cx, palette.accent_primary);
    for id in SWITCH_IDS {
        crate::screens::apply_switch_palette(ui, cx, id, palette);
    }
    for id in [
        ids!(sync_status_note),
        ids!(connect_status_note),
        ids!(uncensor_status_note),
        ids!(yt_status_note),
        ids!(motion_hint),
        ids!(storage_note),
        ids!(perf_status),
        ids!(device_info),
        ids!(winter_note),
        ids!(service_status_note),
        ids!(auto_note),
        ids!(version_note),
    ] {
        ui.label(cx, id)
            .set_text_color(cx, palette.text_secondary);
    }
}
