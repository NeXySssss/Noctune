use super::*;

const CONNECT_DEV_IDS: [&[LiveId]; 16] = [
    ids!(connect_dev_0),
    ids!(connect_dev_1),
    ids!(connect_dev_2),
    ids!(connect_dev_3),
    ids!(connect_dev_4),
    ids!(connect_dev_5),
    ids!(connect_dev_6),
    ids!(connect_dev_7),
    ids!(connect_dev_8),
    ids!(connect_dev_9),
    ids!(connect_dev_10),
    ids!(connect_dev_11),
    ids!(connect_dev_12),
    ids!(connect_dev_13),
    ids!(connect_dev_14),
    ids!(connect_dev_15),
];

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.ClassicTrackActionsSheet = SolidView{
        visible: false
        width: Fill height: Fill
        flow: Down
        draw_bg.color: #x00000099

        actions_scrim := View{
            flow: Overlay
            width: Fill height: Fill show_bg: true
            draw_bg.color: #x00000000
            press_pad := mod.widgets.TouchPad{ press_feedback: false a11y_name: "Закрыть меню действий" }
        }

        track_actions_panel := RoundedView{
            width: Fill height: 480
            flow: Down spacing: 8
            draw_bg.border_radius: 12.0
            draw_bg.border_size: 1.0
            draw_bg.border_color: #x342f3c
            draw_bg.color: #x211e26
            padding: Inset{
                top: 20
                bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 12.0
                left: mod.widgets.SAFE_INSET_PAD_LEFT + 18.0
                right: mod.widgets.SAFE_INSET_PAD_RIGHT + 18.0
            }
            View{
                width: Fill height: Fit
                flow: Right spacing: 12
                align: Align{y: 0.5}

                action_cover_wrap := RoundedView{
                    width: 48 height: 48 flow: Overlay align: Center padding: 0
                    cursor: MouseCursor.Hand
                    draw_bg.color: #x1d1922
                    draw_bg.border_radius: 6.0
                    draw_bg.border_size: 1.0
                    draw_bg.border_color: #x342f3c
                    placeholder := View{
                        visible: true width: Fit height: Fit
                        mod.widgets.ClassicRecord{ width: 30 height: 30 }
                    }
                    action_cover := Image{
                        visible: false
                        width: Fill height: Fill
                        fit: ImageFit.CropToFill
                        draw_bg.border_radius: 6.0
                    }
                    press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 6.0 a11y_name: "Открыть альбом трека" }
                }
                View{
                    width: Fill height: Fit flow: Down spacing: 2
                    btn_action_title := View{
                        width: Fill height: Fit
                        flow: Overlay
                        align: Align{y: 0.5}
                        cursor: MouseCursor.Hand
                        action_title := Label{
                            width: Fill padding: Inset{top: 4 bottom: 4}
                            max_lines: 2 text_overflow: Ellipsis
                            text: "" draw_text.color: #xffffff
                            draw_text.text_style: theme.font_bold{font_size: 15.75}
                        }
                        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 6.0 a11y_name: "Открыть альбом трека" }
                    }
                    btn_action_artist := View{
                        width: Fill height: 26
                        flow: Overlay
                        align: Align{y: 0.5}
                        cursor: MouseCursor.Hand
                        action_artist := Label{
                            width: Fill padding: 0
                            max_lines: 1 text_overflow: Ellipsis
                            text: "" draw_text.color: #xb7b4cd
                            draw_text.text_style: theme.font_regular{font_size: 11.25}
                        }
                        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 6.0 a11y_name: "Открыть артиста" }
                    }
                }
            }
            actions_scroll := ScrollYView{
                width: Fill height: Fill
                flow: Down
                View{
                    width: Fill height: Fit flow: Down spacing: 8
                    btn_send_jam := ClassicVioletBtn{ visible: false width: Fill height: 50 content.label.text: "Добавить в Jam" }
                    btn_next_up := ClassicAccentBtn{ width: Fill height: 50 content.label.text: "Играть следующим" }
                    btn_append := ClassicSubtleBtn{ width: Fill height: 50 content.label.text: "В конец очереди" }
                    btn_track_wave := ClassicSubtleBtn{ width: Fill height: 50 content.label.text: "Волна по треку" press_pad.a11y_name: "Волна по треку" }
                    btn_mix_now := ClassicSubtleBtn{ width: Fill height: 50 content.label.text: "Свести со следующим" press_pad.a11y_name: "Свести со следующим" }
                    btn_go_artist := ClassicSubtleBtn{ width: Fill height: 50 content.label.text: "Перейти к артисту" press_pad.a11y_name: "Перейти к артисту" }
                    btn_go_album := ClassicSubtleBtn{ width: Fill height: 50 content.label.text: "Перейти к альбому" press_pad.a11y_name: "Перейти к альбому" }
                    btn_track_like := RoundedView{
                        visible: false
                        flow: Overlay
                        width: Fill height: 50
                        padding: 0
                        align: Center
                        cursor: MouseCursor.Hand
                        draw_bg.color: #x282828
                        draw_bg.border_radius: 8.0
                        draw_bg.border_size: 1.0
                        draw_bg.border_color: #x3a3a46
                        content := View{
                            width: Fit height: Fill
                            padding: Inset{left: 12 right: 12}
                            flow: Right spacing: 8
                            align: Center
                            heart_off := View{ visible: true width: Fit height: Fit mod.widgets.ClassicIconHeartOutline{} }
                            heart_on := View{ visible: false width: Fit height: Fit mod.widgets.ClassicIconHeartFilled{} }
                            label := Label{
                                padding: 0
                                max_lines: 1 text_overflow: Ellipsis
                                text: "В избранное"
                                draw_text.color: #xf2f2f6
                                draw_text.text_style: theme.font_bold{font_size: 10.25}
                            }
                        }
                        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 a11y_name: "Избранное" }
                    }
                    btn_sleep_menu := ClassicSubtleBtn{ width: Fill height: 50 content.label.text: "Таймер сна" press_pad.a11y_name: "Таймер сна" }
                    sleep_strip := RoundedView{
                        width: Fill height: 48
                        margin: Inset{top: 2 bottom: 2}
                        padding: Inset{left: 4 right: 4}
                        flow: Right spacing: 2
                        align: Align{y: 0.5}
                        draw_bg.color: #x1d1922
                        draw_bg.border_radius: 8.0
                        draw_bg.border_size: 1.0
                        draw_bg.border_color: #x342f3c

                        sleep_after := mod.widgets.SleepStripBtn{ label.text: "ПОСЛЕ" press_pad.a11y_name: "Пауза после трека" }
                        sleep_15 := mod.widgets.SleepStripBtn{ label.text: "15 М" press_pad.a11y_name: "Таймер сна 15 минут" }
                        sleep_30 := mod.widgets.SleepStripBtn{ label.text: "30 М" press_pad.a11y_name: "Таймер сна 30 минут" }
                        sleep_45 := mod.widgets.SleepStripBtn{ label.text: "45 М" press_pad.a11y_name: "Таймер сна 45 минут" }
                        sleep_60 := mod.widgets.SleepStripBtn{ label.text: "60 М" press_pad.a11y_name: "Таймер сна 60 минут" }
                    }
                    btn_save_track := ClassicSubtleBtn{ width: Fill height: 50 content.label.text: "Скачать для офлайна" }
                    btn_track_uncensor := ClassicSubtleBtn{ width: Fill height: 50 content.label.text: "Оригинал / Explicit" }
                    btn_track_yt_versions := ClassicSubtleBtn{ width: Fill height: 50 content.label.text: "Версии с YouTube" }
                    btn_remove_entry := ClassicDestructiveBtn{ width: Fill height: 50 content.label.text: "Убрать из очереди" }
                }
            }
            btn_actions_back := ClassicGlassPill{ width: Fill height: 48 content.label.text: "Отмена" }
        }
    }

    mod.widgets.ClassicToastBar = View{
        width: Fill height: Fill
        align: Align{x: 0.5 y: 1.0}
        padding: Inset{
            top: mod.widgets.SAFE_INSET_PAD_TOP
            left: mod.widgets.SAFE_INSET_PAD_LEFT + 16.0
            right: mod.widgets.SAFE_INSET_PAD_RIGHT + 16.0
            bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM
        }

        toast_bar := RoundedView{
            visible: false
            width: Fill height: Fit
            margin: Inset{bottom: 82.0}
            padding: Inset{left: 14 right: 14 top: 10 bottom: 10}
            draw_bg.color: #x1b1b24
            draw_bg.border_radius: 7.0
            draw_bg.border_size: 1.0
            draw_bg.border_color: #x343444
            toast_label := Label{
                width: Fill padding: 0
                max_lines: 2 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xf5f5f7
                draw_text.text_style: theme.font_regular{font_size: 9.5}
            }
        }
    }

    mod.widgets.ClassicChoiceSheet = View{
        visible: false
        width: Fill height: Fill
        flow: Down

        choice_scrim := SolidView{
            width: Fill height: Fill flow: Overlay
            draw_bg.color: #x00000000
            press_pad := mod.widgets.TouchPad{ press_feedback: false a11y_name: "Закрыть выбор" }
        }

        choice_panel := RoundedView{
            width: Fill height: 420
            flow: Overlay
            draw_bg.color: #x211e26
            draw_bg.border_radius: 12.0
            draw_bg.border_size: 1.0
            draw_bg.border_color: #x342f3c
            padding: Inset{
                top: 0
                bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 12.0
                left: mod.widgets.SAFE_INSET_PAD_LEFT + 16.0
                right: mod.widgets.SAFE_INSET_PAD_RIGHT + 16.0
            }

            View{
                width: Fill height: Fill
                padding: Inset{top: 26}
                flow: Down spacing: 8
                choice_title := Label{
                    width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                    text: "" draw_text.color: #xfff8ff
                    draw_text.text_style: theme.font_bold{font_size: 12.75}
                }
                choice_hint := ClassicNote{}
                yt_input_box := RoundedView{
                    visible: false
                    width: Fill height: Fit
                    padding: Inset{left: 12 right: 12 top: 10 bottom: 10}
                    flow: Down spacing: 8
                    draw_bg.color: #x1d1922
                    draw_bg.border_radius: 8.0
                    draw_bg.border_size: 1.0
                    draw_bg.border_color: #x342f3c

                    yt_input_field := ClassicTextField{
                        height: 52
                        input.empty_text: "Введите значение…"
                    }
                    View{
                        width: Fill height: Fit
                        flow: Right spacing: 8
                        btn_yt_modal_paste := ClassicSubtleBtn{
                            width: Fill height: 48
                            content.label.text: "Вставить"
                            press_pad.a11y_name: "Вставить из буфера обмена"
                        }
                        btn_yt_modal_clear := ClassicSubtleBtn{
                            width: Fill height: 48
                            content.label.text: "Сбросить"
                            press_pad.a11y_name: "Очистить и сбросить"
                        }
                    }
                    btn_yt_modal_submit := ClassicAccentBtn{
                        width: Fill height: 48
                        content.label.text: "Сохранить"
                        press_pad.a11y_name: "Сохранить и применить"
                    }
                }
                choice_list := mod.widgets.ClassicChoiceList{}
                choice_cancel := mod.widgets.ClassicChoiceButton{
                    height: 48
                    content.align: Center
                    content.label.width: Fit
                    content.label.text: "Отмена"
                    draw_bg.color: #x3a3149
                }
            }

            choice_grip := View{
                width: Fill height: 24 flow: Overlay
                align: Align{x: 0.5 y: 0.5}
                RoundedView{width: 36 height: 4 draw_bg.color: #x9d94a6 draw_bg.border_radius: 1.0}
                press_pad := mod.widgets.TouchPad{pull_player: true a11y_name: "Потяните вниз, чтобы закрыть"}
            }
        }
    }

    mod.widgets.ClassicIconSpeaker = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{
            d: "M6 3h12a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2zM12 7h0.01M12 11a3.2 3.2 0 1 0 0 6.4a3.2 3.2 0 1 0 0-6.4zM12 14.2h0.01"
            fill: false stroke: #xe4e4ec stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }

    mod.widgets.ClassicConnectDeviceRow = RoundedView{
        width: Fill height: 52
        flow: Overlay
        cursor: MouseCursor.Hand
        draw_bg.color: #x1d1922
        draw_bg.border_radius: 8.0
        draw_bg.border_size: 1.0
        draw_bg.border_color: #x2d2834
        row_shell := View{
            width: Fill height: Fill
            padding: Inset{left: 12 right: 12}
            flow: Right spacing: 10 align: Align{y: 0.5}
            icon := View{
                width: 20 height: 20 align: Center
                icon_default := View{ width: Fit height: Fit mod.widgets.ClassicIconDevices{ width: 18 height: 18 } }
                icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.ClassicIconSpeaker{ width: 18 height: 18 } }
            }
            label := Label{
                width: Fill padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xfff8ff
                draw_text.text_style: theme.font_bold{font_size: 10.5}
            }
            meta := Label{
                width: Fit padding: 0
                max_lines: 1 text_overflow: Ellipsis
                align: Align{x: 1.0}
                text: ""
                draw_text.color: #xffcc00
                draw_text.text_style: theme.font_bold{font_size: 9.0}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 }
    }

    mod.widgets.ClassicConnectSheet = View{
        visible: false
        width: Fill height: Fill
        flow: Down

        connect_scrim := SolidView{
            width: Fill height: Fill flow: Overlay
            draw_bg.color: #x00000000
            press_pad := mod.widgets.TouchPad{ press_feedback: false a11y_name: "Закрыть устройства" }
        }

        connect_panel := RoundedView{
            width: Fill height: 540
            flow: Overlay
            draw_bg.color: #x211e26
            draw_bg.border_radius: 12.0
            draw_bg.border_size: 1.0
            draw_bg.border_color: #x342f3c
            padding: Inset{
                top: 0
                bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 12.0
                left: mod.widgets.SAFE_INSET_PAD_LEFT + 16.0
                right: mod.widgets.SAFE_INSET_PAD_RIGHT + 16.0
            }

            View{
                width: Fill height: Fill
                padding: Inset{top: 34}
                flow: Down spacing: 8

                View{
                    width: Fill height: 48
                    flow: Right spacing: 6 align: Align{y: 0.5}
                    btn_connect_back := ClassicHeaderIcon{
                        visible: false
                        width: 48 height: 48
                        ClassicIconBack{}
                        press_pad.a11y_name: "Назад к устройствам"
                    }
                    connect_title := Label{
                        width: Fill padding: 0
                        max_lines: 1 text_overflow: Ellipsis
                        text: "Устройства"
                        draw_text.color: #xfff8ff
                        draw_text.text_style: theme.font_bold{font_size: 13.5}
                    }
                    connect_status_pill := RoundedView{
                        width: Fit height: 26
                        padding: Inset{left: 10 right: 10}
                        align: Center
                        draw_bg.color: #x2a2630
                        draw_bg.border_radius: 6.0
                        draw_bg.border_size: 1.0
                        draw_bg.border_color: #x383442
                        label := Label{
                            width: Fit padding: 0
                            text: "Выкл"
                            draw_text.color: #xc3bfca
                            draw_text.text_style: theme.font_bold{font_size: 8.25}
                        }
                    }
                    btn_connect_close := ClassicHeaderIcon{
                        width: 48 height: 48
                        ClassicIconClose{}
                        press_pad.a11y_name: "Закрыть устройства"
                    }
                }

                connect_header_div := SolidView{ width: Fill height: 1 draw_bg.color: #x342f39 }

                connect_scroll := ScrollYView{
                    width: Fill height: Fill
                    flow: Down

                    View{
                        width: Fill height: Fit
                        flow: Down spacing: 10
                        padding: Inset{bottom: 8}

                        connect_devices_view := View{
                            width: Fill height: Fit
                            flow: Down spacing: 10

                            connect_remote_banner := RoundedView{
                                visible: false
                                width: Fill height: Fit
                                padding: Inset{left: 12 right: 6 top: 6 bottom: 6}
                                flow: Right spacing: 8 align: Align{y: 0.5}
                                draw_bg.color: #x302918
                                draw_bg.border_radius: 8.0
                                draw_bg.border_size: 1.0
                                draw_bg.border_color: #x544522
                                connect_remote_label := Label{
                                    width: Fill padding: 0
                                    max_lines: 2 text_overflow: Ellipsis
                                    text: ""
                                    draw_text.color: #xffedc2
                                    draw_text.text_style: theme.font_bold{font_size: 9.5}
                                }
                                btn_connect_listen_here := ClassicAccentBtn{
                                    width: Fit height: 48
                                    content.padding: Inset{left: 12 right: 12}
                                    content.label.text: "Слушать здесь"
                                    press_pad.a11y_name: "Слушать на этом устройстве"
                                }
                            }

                            connect_active_card := RoundedView{
                                width: Fill height: Fit
                                padding: Inset{left: 12 right: 12 top: 10 bottom: 10}
                                flow: Down spacing: 6
                                draw_bg.color: #x1d1922
                                draw_bg.border_radius: 8.0
                                draw_bg.border_size: 1.0
                                draw_bg.border_color: #x342f3c

                                connect_active_kicker := Label{
                                    width: Fill padding: 0
                                    text: "АКТИВНЫЙ ПЛЕЕР"
                                    draw_text.color: #x8e8e9a
                                    draw_text.text_style: theme.font_code{font_size: 8.25}
                                }
                                connect_active_name := Label{
                                    width: Fill padding: 0
                                    max_lines: 1 text_overflow: Ellipsis
                                    text: "Это устройство"
                                    draw_text.color: #xfff8ff
                                    draw_text.text_style: theme.font_bold{font_size: 11.25}
                                }
                                connect_active_sub := Label{
                                    width: Fill padding: 0
                                    max_lines: 2 text_overflow: Ellipsis
                                    text: ""
                                    draw_text.color: #xc3bfca
                                    draw_text.text_style: theme.font_regular{font_size: 9.0}
                                }
                                View{
                                    width: Fill height: 48
                                    flow: Right spacing: 8 align: Align{y: 0.5}
                                    connect_vol_slider := mod.widgets.ConnectVolumeBar{
                                        width: Fill height: 48
                                    }
                                    btn_connect_mute := ClassicSubtleBtn{
                                        width: Fit height: 48
                                        content.label.text: "Звук"
                                        press_pad.a11y_name: "Отключить или включить звук"
                                    }
                                }
                            }

                            connect_devices_kicker := Label{
                                width: Fill padding: Inset{top: 2}
                                text: "УСТРОЙСТВА В КОМНАТЕ"
                                draw_text.color: #x8e8e9a
                                draw_text.text_style: theme.font_code{font_size: 8.25}
                            }

                            connect_dev_0 := mod.widgets.ClassicConnectDeviceRow{ visible: false }
                            connect_dev_1 := mod.widgets.ClassicConnectDeviceRow{ visible: false }
                            connect_dev_2 := mod.widgets.ClassicConnectDeviceRow{ visible: false }
                            connect_dev_3 := mod.widgets.ClassicConnectDeviceRow{ visible: false }
                            connect_dev_4 := mod.widgets.ClassicConnectDeviceRow{ visible: false }
                            connect_dev_5 := mod.widgets.ClassicConnectDeviceRow{ visible: false }
                            connect_dev_6 := mod.widgets.ClassicConnectDeviceRow{ visible: false }
                            connect_dev_7 := mod.widgets.ClassicConnectDeviceRow{ visible: false }
                            connect_dev_8 := mod.widgets.ClassicConnectDeviceRow{ visible: false }
                            connect_dev_9 := mod.widgets.ClassicConnectDeviceRow{ visible: false }
                            connect_dev_10 := mod.widgets.ClassicConnectDeviceRow{ visible: false }
                            connect_dev_11 := mod.widgets.ClassicConnectDeviceRow{ visible: false }
                            connect_dev_12 := mod.widgets.ClassicConnectDeviceRow{ visible: false }
                            connect_dev_13 := mod.widgets.ClassicConnectDeviceRow{ visible: false }
                            connect_dev_14 := mod.widgets.ClassicConnectDeviceRow{ visible: false }
                            connect_dev_15 := mod.widgets.ClassicConnectDeviceRow{ visible: false }

                            connect_empty_note := ClassicNote{
                                visible: false
                                max_lines: 3 text_overflow: Ellipsis
                                text: "Других устройств в сети пока нет."
                            }

                            View{
                                width: Fill height: Fit
                                flow: Down spacing: 8
                                btn_connect_open_pair := ClassicAccentBtn{
                                    width: Fill height: 48
                                    content.label.text: "Подключить устройство"
                                    press_pad.a11y_name: "Подключить устройство"
                                }
                                btn_connect_open_settings := ClassicSubtleBtn{
                                    width: Fill height: 48
                                    content.label.text: "Настройки Connect"
                                    press_pad.a11y_name: "Открыть настройки Connect"
                                }
                            }
                        }

                        connect_pair_view := View{
                            visible: false
                            width: Fill height: Fit
                            flow: Down spacing: 10

                            connect_pair_desc := ClassicNote{
                                max_lines: 3 text_overflow: Ellipsis
                                text: ""
                            }

                            connect_qr_box := RoundedView{
                                visible: false
                                width: Fill height: Fit
                                padding: Inset{left: 14 right: 14 top: 14 bottom: 14}
                                flow: Down spacing: 10 align: Align{x: 0.5}
                                draw_bg.color: #x1d1922
                                draw_bg.border_radius: 8.0
                                draw_bg.border_size: 1.0
                                draw_bg.border_color: #x342f3c

                                connect_qr_view := mod.widgets.QrCodeView{
                                    width: 220 height: 220
                                }
                                btn_connect_copy_qr := ClassicSubtleBtn{
                                    width: Fill height: 48
                                    content.label.text: "Скопировать ссылку"
                                    press_pad.a11y_name: "Скопировать ссылку подключения"
                                }
                            }

                            connect_code_box := RoundedView{
                                visible: false
                                width: Fill height: Fit
                                padding: Inset{left: 14 right: 14 top: 14 bottom: 14}
                                flow: Down spacing: 8 align: Align{x: 0.5}
                                draw_bg.color: #x1d1922
                                draw_bg.border_radius: 8.0
                                draw_bg.border_size: 1.0
                                draw_bg.border_color: #x342f3c

                                connect_spake2_code := Label{
                                    width: Fill padding: 0
                                    align: Align{x: 0.5}
                                    text: ""
                                    draw_text.color: #xffcc00
                                    draw_text.text_style: theme.font_code{font_size: 18.0}
                                }
                                connect_spake2_timer := Label{
                                    width: Fill padding: 0
                                    align: Align{x: 0.5}
                                    text: ""
                                    draw_text.color: #xc3bfca
                                    draw_text.text_style: theme.font_regular{font_size: 9.0}
                                }
                                btn_connect_copy_code := ClassicSubtleBtn{
                                    width: Fill height: 48
                                    content.label.text: "Скопировать код"
                                    press_pad.a11y_name: "Скопировать код подключения"
                                }
                            }

                            connect_input_box := RoundedView{
                                visible: false
                                width: Fill height: Fit
                                padding: Inset{left: 12 right: 12 top: 12 bottom: 12}
                                flow: Down spacing: 8
                                draw_bg.color: #x1d1922
                                draw_bg.border_radius: 8.0
                                draw_bg.border_size: 1.0
                                draw_bg.border_color: #x342f3c

                                connect_input_field := ClassicTextField{
                                    height: 52
                                    input.empty_text: "Код XXXX-XXXX или ссылка"
                                }
                                View{
                                    width: Fill height: Fit
                                    flow: Right spacing: 8
                                    btn_connect_paste := ClassicSubtleBtn{
                                        width: Fill height: 48
                                        content.label.text: "Вставить"
                                        press_pad.a11y_name: "Вставить из буфера обмена"
                                    }
                                    btn_connect_submit := ClassicAccentBtn{
                                        width: Fill height: 48
                                        content.label.text: "Подключить"
                                        press_pad.a11y_name: "Применить"
                                    }
                                }
                            }

                            btn_connect_scan_qr := ClassicSubtleBtn{
                                width: Fill height: 48
                                content.label.text: "Сканировать QR"
                                press_pad.a11y_name: "Сканировать QR-код"
                            }
                            btn_connect_sync_derive := ClassicSubtleBtn{
                                width: Fill height: 48
                                content.label.text: "Подключить по ключу синхронизации"
                                press_pad.a11y_name: "Подключить по ключу облачной синхронизации"
                            }
                        }
                    }
                }
            }

            connect_grip := View{
                width: Fill height: 24 flow: Overlay
                align: Align{x: 0.5 y: 0.5}
                RoundedView{width: 36 height: 4 draw_bg.color: #x9d94a6 draw_bg.border_radius: 1.0}
                press_pad := mod.widgets.TouchPad{pull_player: true a11y_name: "Потяните вниз, чтобы закрыть"}
            }
        }
    }
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    tint_with_border(
        cx,
        ui.widget(cx, ids!(toast_bar)),
        palette.bg_elevated,
        palette.border_strong,
    );
    ui.label(cx, ids!(toast_label))
        .set_text_color(cx, palette.text_primary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(choice_panel)),
        palette.bg_elevated,
        palette.border_subtle,
    );
    ui.label(cx, ids!(choice_title))
        .set_text_color(cx, palette.text_primary);
    ui.label(cx, ids!(choice_hint))
        .set_text_color(cx, palette.text_secondary);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(choice_cancel)),
        palette.bg_hover,
        palette.border_subtle,
    );
    ui.label(cx, ids!(choice_cancel.label))
        .set_text_color(cx, palette.text_primary);

    let mut scrim_bg = palette.bg_outer;
    scrim_bg.w = 0.60;
    tint(cx, ui.widget(cx, ids!(track_actions)), scrim_bg);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(track_actions_panel)),
        palette.bg_elevated,
        palette.border_subtle,
    );
    tint_with_border(
        cx,
        ui.widget(cx, ids!(action_cover_wrap)),
        palette.bg_card,
        palette.border_subtle,
    );
    ui.label(cx, ids!(action_title))
        .set_text_color(cx, palette.text_primary);
    ui.label(cx, ids!(action_artist))
        .set_text_color(cx, palette.text_secondary);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_send_jam)),
        palette.accent_surface,
        palette.accent_secondary,
    );
    ui.label(cx, ids!(btn_send_jam.label))
        .set_text_color(cx, palette.text_primary);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_next_up)),
        palette.accent_primary,
        palette.accent_hover,
    );
    ui.label(cx, ids!(btn_next_up.label))
        .set_text_color(cx, palette.on_accent);
    for id in [
        ids!(btn_append),
        ids!(btn_track_wave),
        ids!(btn_mix_now),
        ids!(btn_go_artist),
        ids!(btn_go_album),
        ids!(btn_track_like),
        ids!(btn_sleep_menu),
        ids!(btn_save_track),
        ids!(btn_track_uncensor),
        ids!(btn_track_yt_versions),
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
    tint_with_border(
        cx,
        ui.widget(cx, ids!(sleep_strip)),
        palette.bg_card,
        palette.border_subtle,
    );
    for (id, _) in SLEEP_STRIP_BTNS {
        ui.widget(cx, id)
            .label(cx, ids!(label))
            .set_text_color(cx, palette.text_secondary);
    }
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_remove_entry)),
        palette.danger_bg,
        palette.danger_fg,
    );
    ui.label(cx, ids!(btn_remove_entry.label))
        .set_text_color(cx, palette.danger_fg);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_actions_back)),
        palette.bg_card,
        palette.border_subtle,
    );
    ui.label(cx, ids!(btn_actions_back.label))
        .set_text_color(cx, palette.text_primary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(connect_panel)),
        palette.bg_elevated,
        palette.border_subtle,
    );
    ui.label(cx, ids!(connect_title))
        .set_text_color(cx, palette.text_primary);
    tint(cx, ui.widget(cx, ids!(connect_header_div)), palette.border_subtle);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(connect_status_pill)),
        palette.bg_hover,
        palette.border_subtle,
    );
    ui.label(cx, ids!(connect_status_pill.label))
        .set_text_color(cx, palette.text_secondary);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(connect_remote_banner)),
        palette.accent_surface,
        palette.accent_primary,
    );
    ui.label(cx, ids!(connect_remote_label))
        .set_text_color(cx, palette.text_primary);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_connect_listen_here)),
        palette.accent_primary,
        palette.accent_hover,
    );
    ui.label(cx, ids!(btn_connect_listen_here.label))
        .set_text_color(cx, palette.on_accent);
    for card_id in [
        ids!(connect_active_card),
        ids!(connect_qr_box),
        ids!(connect_code_box),
        ids!(connect_input_box),
    ] {
        tint_with_border(
            cx,
            ui.widget(cx, card_id),
            palette.bg_card,
            palette.border_subtle,
        );
    }
    ui.label(cx, ids!(connect_active_kicker))
        .set_text_color(cx, palette.text_muted);
    ui.label(cx, ids!(connect_devices_kicker))
        .set_text_color(cx, palette.text_muted);
    ui.label(cx, ids!(connect_active_name))
        .set_text_color(cx, palette.text_primary);
    ui.label(cx, ids!(connect_active_sub))
        .set_text_color(cx, palette.text_secondary);
    ui.label(cx, ids!(connect_empty_note))
        .set_text_color(cx, palette.text_secondary);
    ui.label(cx, ids!(connect_pair_desc))
        .set_text_color(cx, palette.text_secondary);
    ui.label(cx, ids!(connect_spake2_code))
        .set_text_color(cx, palette.accent_primary);
    ui.label(cx, ids!(connect_spake2_timer))
        .set_text_color(cx, palette.text_secondary);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(connect_input_field)),
        palette.bg_input,
        palette.border_subtle,
    );
    for id in [ids!(btn_connect_open_pair), ids!(btn_connect_submit)] {
        tint_with_border(
            cx,
            ui.widget(cx, id),
            palette.accent_primary,
            palette.accent_hover,
        );
        ui.label(cx, &[id[0], id!(label)])
            .set_text_color(cx, palette.on_accent);
    }
    for id in [
        ids!(btn_connect_mute),
        ids!(btn_connect_open_settings),
        ids!(btn_connect_copy_qr),
        ids!(btn_connect_copy_code),
        ids!(btn_connect_paste),
        ids!(btn_connect_scan_qr),
        ids!(btn_connect_sync_derive),
        ids!(btn_yt_modal_paste),
        ids!(btn_yt_modal_clear),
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
    tint_with_border(
        cx,
        ui.widget(cx, ids!(yt_input_box)),
        palette.bg_card,
        palette.border_subtle,
    );
    tint_with_border(
        cx,
        ui.widget(cx, ids!(yt_input_field)),
        palette.bg_input,
        palette.border_subtle,
    );
    for input_id in [
        ids!(connect_input_field.input) as &[LiveId],
        ids!(yt_input_field.input),
    ] {
        let mut input = ui.widget(cx, input_id);
        script_apply_eval!(cx, input, {
            draw_text +: {
                color: #(palette.text_primary),
                color_hover: #(palette.text_primary),
                color_focus: #(palette.text_primary),
                color_down: #(palette.text_primary),
                color_empty: #(palette.text_muted),
                color_empty_hover: #(palette.text_muted),
                color_empty_focus: #(palette.text_muted),
            }
            draw_cursor +: { color: #(palette.accent_primary) }
        });
    }
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_yt_modal_submit)),
        palette.accent_primary,
        palette.accent_hover,
    );
    ui.label(cx, ids!(btn_yt_modal_submit.label))
        .set_text_color(cx, palette.on_accent);
    for id in CONNECT_DEV_IDS {
        let row = ui.widget(cx, id);
        tint_with_border(cx, row.clone(), palette.bg_card, palette.border_subtle);
        row.label(cx, ids!(label))
            .set_text_color(cx, palette.text_primary);
        row.label(cx, ids!(meta))
            .set_text_color(cx, palette.accent_primary);
    }
    ui.widget(cx, ids!(connect_vol_slider)).redraw(cx);

    super::apply_auth_overlay_palette(ui, cx, palette, true);
}

#[cfg(all(test, not(target_os = "android")))]
mod tests {
    use super::*;
    use crate::state::{ConnectDeviceUiItem, ConnectSheetMode, NavRoute, TrustedDeviceUiItem};
    use noctune_cache::ConnectRelayMode;

    #[test]
    fn classic_connect_ui_syncs_shell_player_sheet_and_settings() {
        let _guard = crate::state::snapshot_test_guard();
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        let ui = cx.with_vm(|vm| {
            crate::makepad_widgets::script_mod(vm);
            crate::widgets::script_mod(vm);
            crate::screens::script_mod(vm);
            let value = script_eval!(vm, {
                mod.widgets.View{
                    classic_layout := mod.widgets.ClassicAppShellRoot{}
                }
            });
            WidgetRef::script_from_value(vm, value)
        });

        // Verify ClassicAppShellRoot z-order of direct overlay children:
        // now_playing_overlay < connect_sheet < toast_layer & choice_sheet
        let shell = ui.widget(&cx, ids!(classic_layout));
        let mut child_ids = Vec::new();
        shell.children(&mut |id, _| child_ids.push(id));
        let pos_of = |target: LiveId| {
            child_ids
                .iter()
                .position(|id| *id == target)
                .expect("missing overlay child in ClassicAppShellRoot")
        };
        let np_idx = pos_of(live_id!(now_playing_overlay));
        let conn_idx = pos_of(live_id!(connect_sheet));
        let toast_idx = pos_of(live_id!(toast_layer));
        let choice_idx = pos_of(live_id!(choice_sheet));
        assert!(np_idx < conn_idx);
        assert!(conn_idx < toast_idx);
        assert!(conn_idx < choice_idx);

        // Verify ClassicMiniPlayerView + ClassicNowPlayingResponsive Remote banner & indicators
        let mut state = MobileState {
            interface: MobileInterface::Classic,
            ..Default::default()
        };
        state.apply_palette("gold", "midnight");
        state.connect.enabled = true;
        state.connect.connected = true;
        state.connect.is_remote = true;
        state.connect.active_device_name = "Studio PC".into();
        state.connect.status_text = "В сети".into();
        state.connect.devices = vec![
            ConnectDeviceUiItem {
                device_id: "dev-pc".into(),
                device_name: "Studio PC".into(),
                device_kind: DeviceKind::Desktop,
                device_kind_label: "ПК",
                is_self: false,
                is_active: true,
                is_sleeping: false,
                volume: 0.72,
                muted: false,
            },
            ConnectDeviceUiItem {
                device_id: "dev-self".into(),
                device_name: "Телефон".into(),
                device_kind: DeviceKind::Android,
                device_kind_label: "Телефон",
                is_self: true,
                is_active: false,
                is_sleeping: false,
                volume: 1.0,
                muted: false,
            },
            ConnectDeviceUiItem {
                device_id: "dev-spk".into(),
                device_name: "Колонка".into(),
                device_kind: DeviceKind::Speaker,
                device_kind_label: DeviceKind::Speaker.label_ru(),
                is_self: false,
                is_active: false,
                is_sleeping: false,
                volume: 0.8,
                muted: false,
            },
        ];
        state.connect.trusted_devices = vec![
            TrustedDeviceUiItem {
                device_id: "dev-pc".into(),
                device_name: "Studio PC".into(),
                device_kind: DeviceKind::Desktop,
                device_kind_label: "ПК",
                is_self: false,
                fingerprint: "ABCD…1234".into(),
            },
        ];

        crate::screens::player::classic::apply_palette(&ui, &mut cx, &state.palette);
        crate::screens::player::classic::sync(&ui, &mut cx, &state, None);
        assert!(ui.view(&cx, ids!(mini_devices_dot)).visible());
        assert!(ui.view(&cx, ids!(np_devices_dot)).visible());
        assert!(ui.view(&cx, ids!(np_remote_banner)).visible());
        assert_eq!(
            ui.label(&cx, ids!(np_remote_label)).text(),
            "Играет на Studio PC"
        );
        assert_ne!(
            ui.widget(&cx, ids!(btn_mini_devices)).widget_uid(),
            WidgetUid(0)
        );
        assert_ne!(
            ui.widget(&cx, ids!(btn_np_devices)).widget_uid(),
            WidgetUid(0)
        );

        // Verify ClassicConnectSheet sync + palette across Devices, ShowQr, CreateCode, JoinInput
        render_snapshot().write().reduce_motion = true;
        let mut driver = super::super::SheetDriver::default();
        super::super::open_connect_sheet(
            &ui,
            &mut cx,
            &mut state,
            &mut driver,
            ConnectSheetMode::Devices,
            None,
        );
        apply_palette(&ui, &mut cx, &state.palette);
        super::super::sync(&ui, &mut cx, &state, None);
        assert!(ui.view(&cx, ids!(connect_sheet)).visible());
        assert!(ui.view(&cx, ids!(connect_remote_banner)).visible());
        assert!(ui.widget(&cx, ids!(connect_dev_0)).visible());
        assert!(ui.widget(&cx, ids!(connect_dev_1)).visible());
        assert!(ui.widget(&cx, ids!(connect_dev_2)).visible());
        assert!(!ui.widget(&cx, ids!(connect_dev_3)).visible());
        assert_eq!(
            ui.label(&cx, ids!(connect_dev_0.label)).text(),
            "Studio PC"
        );
        assert!(ui.widget(&cx, ids!(connect_dev_0)).view(&cx, ids!(icon_default)).visible());
        assert!(!ui.widget(&cx, ids!(connect_dev_0)).view(&cx, ids!(icon_speaker)).visible());
        assert_eq!(
            ui.label(&cx, ids!(connect_dev_2.label)).text(),
            "Колонка"
        );
        assert_eq!(
            ui.label(&cx, ids!(connect_dev_2.meta)).text(),
            "Колонка · Перенести"
        );
        assert!(!ui.widget(&cx, ids!(connect_dev_2)).view(&cx, ids!(icon_default)).visible());
        assert!(ui.widget(&cx, ids!(connect_dev_2)).view(&cx, ids!(icon_speaker)).visible());

        state.connect.pairing_qr_uri = Some(
            "noctune-connect://v2/pair?r=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA&relay=wss%3A%2F%2Fconnect.example.com%2Fv1%2Fws&n=Phone".into(),
        );
        super::super::open_connect_sheet(
            &ui,
            &mut cx,
            &mut state,
            &mut driver,
            ConnectSheetMode::ShowQr,
            None,
        );
        super::super::sync(&ui, &mut cx, &state, None);
        assert!(ui.view(&cx, ids!(connect_qr_box)).visible());

        state.connect.spake2_code = Some("ABCD-2345".into());
        super::super::open_connect_sheet(
            &ui,
            &mut cx,
            &mut state,
            &mut driver,
            ConnectSheetMode::CreateCode,
            None,
        );
        super::super::sync(&ui, &mut cx, &state, None);
        assert!(ui.view(&cx, ids!(connect_code_box)).visible());
        assert_eq!(ui.label(&cx, ids!(connect_spake2_code)).text(), "ABCD-2345");

        super::super::open_connect_sheet(
            &ui,
            &mut cx,
            &mut state,
            &mut driver,
            ConnectSheetMode::JoinInput,
            None,
        );
        super::super::sync(&ui, &mut cx, &state, None);
        assert!(ui.view(&cx, ids!(connect_input_box)).visible());

        // Verify ClassicSettingsPage Connect section sync & Private URL toggle visibility
        state.route = NavRoute::Settings;
        state.connect.config.device_name = "Мой телефон".into();
        state.connect.config.relay_mode = ConnectRelayMode::Private;
        state.connect.config.private_relay_url = "https://relay.example.com".into();
        crate::screens::settings::classic::apply_palette(&ui, &mut cx, &state.palette);
        crate::screens::settings::classic::sync(&ui, &mut cx, &state, None);
        assert_eq!(
            ui.label(&cx, ids!(pref_connect_name.value)).text(),
            "Мой телефон"
        );
        assert_eq!(
            ui.label(&cx, ids!(pref_connect_mode.value)).text(),
            "Свой сервер"
        );
        assert!(ui.view(&cx, ids!(pref_connect_url)).visible());
        assert_eq!(
            ui.label(&cx, ids!(pref_connect_devices.value)).text(),
            "1 устройство"
        );
    }
}
