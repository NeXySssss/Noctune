//! Liquid Glass modal sheets (`TrackActionsSheet`, `ChoiceSheet`, `ConnectSheet`) and
//! `ToastBar` using `LiquidGlassSheetPane` (`static_backdrop: true` single held capture).
//! Preserves all widget IDs expected by `screens/overlays.rs`.

use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.LiquidGlassTrackActionsSheet = SolidView{
        visible: false
        width: Fill height: Fill
        flow: Down
        draw_bg.color: #x0000006b

        actions_scrim := View{
            width: Fill height: Fill
            flow: Overlay
            press_pad := mod.widgets.TouchPad{ press_feedback: false a11y_name: "Закрыть меню действий" }
        }

        track_actions_panel := mod.widgets.LiquidGlassSheetPane{
            width: Fill height: 420
            solid_mode: true
            margin: Inset{
                left: mod.widgets.SAFE_INSET_PAD_LEFT + 8.0
                right: mod.widgets.SAFE_INSET_PAD_RIGHT + 8.0
                bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 8.0
            }
            flow: Down spacing: 0
            padding: Inset{
                top: 14
                bottom: 12
                left: 16
                right: 16
            }

            View{
                width: Fill height: Fit
                flow: Right spacing: 12 align: Align{y: 0.5}
                padding: Inset{bottom: 12}

                action_cover_wrap := RoundedView{
                    width: 48 height: 48 flow: Overlay align: Center padding: 0
                    cursor: MouseCursor.Hand
                    draw_bg.color: #x1a1d26
                    draw_bg.border_radius: 5.0
                    draw_bg.border_size: 0.5
                    draw_bg.border_color: #xffffff1a
                    placeholder := View{
                        visible: true width: Fit height: Fit
                        mod.widgets.Record{ width: 28 height: 28 }
                    }
                    action_cover := Image{
                        visible: false
                        width: Fill height: Fill
                        fit: ImageFit.CropToFill
                        draw_bg.border_radius: 5.0
                    }
                    press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 5.0 a11y_name: "Открыть альбом трека" }
                }
                View{
                    width: Fill height: Fit
                    flow: Down spacing: 2
                    btn_action_title := View{
                        width: Fill height: 28
                        flow: Overlay
                        align: Align{y: 0.5}
                        cursor: MouseCursor.Hand
                        action_title := Label{
                            width: Fill padding: 0
                            max_lines: 1 text_overflow: Ellipsis
                            text: "" draw_text.color: #xf5f3ee
                            draw_text.text_style: theme.font_bold{font_size: 11.75}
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
                            text: "" draw_text.color: #xc4c0ba
                            draw_text.text_style: theme.font_regular{font_size: 9.25}
                        }
                        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 6.0 a11y_name: "Открыть артиста" }
                    }
                }
                btn_actions_back := mod.widgets.HeaderIcon{
                    width: 48 height: 48
                    mod.widgets.IconClose{ draw_svg.color: #xf5f3ee }
                    press_pad.a11y_name: "Закрыть"
                }
            }

            actions_header_div := SolidView{ width: Fill height: 1 draw_bg.color: #xffffff1a }

            actions_scroll := ScrollYView{
                width: Fill height: Fill
                scroll_bars: ScrollBars{ show_scroll_x: false show_scroll_y: false }
                View{
                    width: Fill height: Fit
                    flow: Down spacing: 0
                    padding: Inset{top: 4 bottom: 4}

                    btn_send_jam := mod.widgets.SheetActionRow{
                        visible: false
                        row_shell.row_body.icon +: { mod.widgets.IconPlus{ width: 18 height: 18 } }
                        row_shell.row_body.label.text: "Отправить в Jam"
                        press_pad.a11y_name: "Отправить в Jam"
                    }
                    btn_next_up := mod.widgets.SheetActionRow{
                        row_shell.row_body.icon +: { mod.widgets.IconPlayNext{} }
                        row_shell.row_body.label.text: "Играть следующим"
                        press_pad.a11y_name: "Играть следующим"
                    }
                    btn_append := mod.widgets.SheetActionRow{
                        row_shell.row_body.icon +: { mod.widgets.IconQueue{} }
                        row_shell.row_body.label.text: "Добавить в конец"
                        press_pad.a11y_name: "Добавить в конец очереди"
                    }
                    btn_track_wave := mod.widgets.SheetActionRow{
                        row_shell.row_body.icon +: { mod.widgets.IconWave{} }
                        row_shell.row_body.label.text: "Запустить волну по треку"
                        press_pad.a11y_name: "Запустить волну по треку"
                    }
                    btn_mix_now := mod.widgets.SheetActionRow{
                        row_shell.row_body.icon +: { mod.widgets.IconSlidersOff{} }
                        row_shell.row_body.label.text: "Свести DJ сейчас"
                        press_pad.a11y_name: "Свести DJ сейчас"
                    }
                    btn_go_artist := mod.widgets.SheetActionRow{
                        row_shell.row_body.icon +: { mod.widgets.IconArtist{} }
                        row_shell.row_body.label.text: "Перейти к артисту"
                        press_pad.a11y_name: "Перейти к артисту"
                    }
                    btn_go_album := mod.widgets.SheetActionRow{
                        row_shell.row_body.icon +: { mod.widgets.IconAlbum{} }
                        row_shell.row_body.label.text: "Перейти к альбому"
                        press_pad.a11y_name: "Перейти к альбому"
                    }
                    btn_track_like := mod.widgets.SheetActionRow{
                        row_shell.row_body.icon +: {
                            flow: Overlay align: Center
                            heart_off := View{ visible: true width: Fit height: Fit mod.widgets.IconHeartOutline{} }
                            heart_on := View{ visible: false width: Fit height: Fit mod.widgets.IconHeartFilled{} }
                        }
                        row_shell.row_body.label.text: "Нравится"
                        press_pad.a11y_name: "Отметить трек сердечком"
                    }
                    btn_save_track := mod.widgets.SheetActionRow{
                        row_shell.row_body.icon +: { mod.widgets.IconDownload{} }
                        row_shell.row_body.label.text: "Скачать"
                        press_pad.a11y_name: "Скачать для офлайна"
                    }
                    btn_track_uncensor := mod.widgets.SheetActionRow{
                        row_shell.row_body.icon +: { mod.widgets.IconSparkAmber{} }
                        row_shell.row_body.label.text: "Найти оригинал (без цензуры)"
                        press_pad.a11y_name: "Найти оригинал без цензуры"
                    }
                    btn_track_yt_versions := mod.widgets.SheetActionRow{
                        row_shell.row_body.icon +: { mod.widgets.IconSparkAmber{} }
                        row_shell.row_body.label.text: "Выбрать версию с YouTube"
                        press_pad.a11y_name: "Выбрать версию с YouTube"
                    }
                    btn_sleep_menu := mod.widgets.SheetActionRow{
                        row_shell.row_body.icon +: { mod.widgets.IconMoon{} }
                        row_shell.row_body.label.text: "Таймер сна"
                        press_pad.a11y_name: "Таймер сна"
                    }

                    sleep_strip_wrap := View{
                        visible: true
                        width: Fill height: Fit
                        padding: Inset{top: 4 bottom: 2}
                        sleep_strip := RoundedView{
                            width: Fill height: 48
                            padding: Inset{left: 4 right: 4}
                            flow: Right spacing: 4 align: Align{y: 0.5}
                            draw_bg.color: #xffffff16
                            draw_bg.border_radius: 9.0
                            draw_bg.border_size: 1.0
                            draw_bg.border_color: #xffffff24

                            sleep_after := mod.widgets.SleepStripBtn{ label.text: "ПОСЛЕ" press_pad.a11y_name: "Пауза после трека" }
                            sleep_15 := mod.widgets.SleepStripBtn{ label.text: "15 М" press_pad.a11y_name: "Таймер сна 15 минут" }
                            sleep_30 := mod.widgets.SleepStripBtn{ label.text: "30 М" press_pad.a11y_name: "Таймер сна 30 минут" }
                            sleep_45 := mod.widgets.SleepStripBtn{ label.text: "45 М" press_pad.a11y_name: "Таймер сна 45 минут" }
                            sleep_60 := mod.widgets.SleepStripBtn{ label.text: "60 М" press_pad.a11y_name: "Таймер сна 60 минут" }
                        }
                    }

                    btn_remove_entry := mod.widgets.SheetActionRow{
                        visible: false
                        row_shell.row_body.icon +: { mod.widgets.IconTrash{} }
                        row_shell.row_body.label.text: "Удалить из очереди"
                        row_shell.row_body.label.draw_text.color: #xf27474
                        row_shell.div_wrap.div.visible: false
                        press_pad.a11y_name: "Удалить трек из очереди"
                    }
                }
            }
        }
    }

    // Starts `visible: false` so `NoctuneOverlayHost::has_visible_child()` stays false at rest.
    mod.widgets.LiquidGlassToastBar = View{
        visible: false
        width: Fill height: Fill
        align: Align{x: 0.5 y: 1.0}
        padding: Inset{
            left: mod.widgets.SAFE_INSET_PAD_LEFT + 14.0
            right: mod.widgets.SAFE_INSET_PAD_RIGHT + 14.0
            bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM
        }

        toast_bar := mod.widgets.LiquidGlassSheetPane{
            visible: false
            width: Fill height: Fit
            margin: Inset{bottom: 86.0}
            padding: Inset{left: 16 right: 16 top: 12 bottom: 12}
            solid_mode: true
            static_backdrop: true
            draw_bg.corner_radius: 10.0
            toast_label := Label{
                width: Fill padding: 0
                max_lines: 2 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xf5f3ee
                draw_text.text_style: theme.font_regular{font_size: 9.5}
            }
        }
    }

    mod.widgets.LiquidGlassChoiceSheet = SolidView{
        visible: false
        width: Fill height: Fill
        flow: Down
        draw_bg.color: #x0000006b

        choice_scrim := View{
            width: Fill height: Fill
            flow: Overlay
            press_pad := mod.widgets.TouchPad{ press_feedback: false a11y_name: "Закрыть выбор" }
        }

        choice_panel := mod.widgets.LiquidGlassSheetPane{
            width: Fill height: 420
            solid_mode: true
            margin: Inset{
                left: mod.widgets.SAFE_INSET_PAD_LEFT + 8.0
                right: mod.widgets.SAFE_INSET_PAD_RIGHT + 8.0
            }
            flow: Overlay
            draw_bg.bottom_corner_radius: 0.0
            padding: Inset{
                top: 0
                bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 12.0
                left: 16
                right: 16
            }

            View{
                width: Fill height: Fill
                padding: Inset{top: 26}
                flow: Down spacing: 8
                choice_title := Label{
                    width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                    text: "" draw_text.color: #xf5f3ee
                    draw_text.text_style: theme.font_bold{font_size: 12.75}
                }
                choice_hint := mod.widgets.Note{}
                yt_input_box := RoundedView{
                    visible: false
                    width: Fill height: Fit
                    padding: Inset{left: 14 right: 14 top: 10 bottom: 12}
                    flow: Down spacing: 10
                    draw_bg.color: #xffffff16
                    draw_bg.border_radius: 10.0
                    draw_bg.border_size: 1.0
                    draw_bg.border_color: #xffffff24

                    yt_input_field := mod.widgets.TextField{
                        height: 48
                        input.empty_text: "Введите значение…"
                    }
                    View{
                        width: Fill height: Fit
                        flow: Right spacing: 8
                        btn_yt_modal_paste := mod.widgets.MatteBtn{
                            width: Fit height: 48
                            content.padding: Inset{left: 14 right: 14}
                            content.label.draw_text.text_style: theme.font_bold{font_size: 9.25}
                            content.label.text: "Вставить"
                            press_pad.a11y_name: "Вставить из буфера обмена"
                        }
                        btn_yt_modal_clear := mod.widgets.MatteBtn{
                            width: Fit height: 48
                            content.padding: Inset{left: 14 right: 14}
                            content.label.draw_text.text_style: theme.font_bold{font_size: 9.25}
                            content.label.text: "Сбросить"
                            press_pad.a11y_name: "Очистить и сбросить"
                        }
                        btn_yt_modal_submit := mod.widgets.IvoryBtn{
                            width: Fill height: 48
                            content.label.draw_text.text_style: theme.font_bold{font_size: 9.75}
                            content.label.text: "Сохранить"
                            press_pad.a11y_name: "Сохранить и применить"
                        }
                    }
                }
                choice_list := mod.widgets.ChoiceList{}
                choice_cancel := mod.widgets.ChoiceButton{
                    height: 48
                    content.align: Center
                    content.label.width: Fit
                    content.label.text: "Отмена"
                    draw_bg.color: #xffffff16
                    draw_bg.border_size: 1.0
                    draw_bg.border_color: #xffffff24
                }
            }

            choice_grip := View{
                width: Fill height: 24 flow: Overlay
                align: Align{x: 0.5 y: 0.5}
                RoundedView{ width: 36 height: 4 draw_bg.color: #xffffff45 draw_bg.border_radius: 1.0 }
                press_pad := mod.widgets.TouchPad{ pull_player: true a11y_name: "Потяните вниз, чтобы закрыть" }
            }
        }
    }

    mod.widgets.LiquidGlassConnectSheet = SolidView{
        visible: false
        width: Fill height: Fill
        flow: Down
        draw_bg.color: #x0000006b

        connect_scrim := View{
            width: Fill height: Fill
            flow: Overlay
            press_pad := mod.widgets.TouchPad{ press_feedback: false a11y_name: "Закрыть панель устройств" }
        }

        connect_panel := mod.widgets.LiquidGlassSheetPane{
            width: Fill height: 540
            solid_mode: true
            margin: Inset{
                left: mod.widgets.SAFE_INSET_PAD_LEFT + 8.0
                right: mod.widgets.SAFE_INSET_PAD_RIGHT + 8.0
            }
            flow: Overlay
            draw_bg.bottom_corner_radius: 0.0
            padding: Inset{
                top: 0
                bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 12.0
                left: 16
                right: 16
            }

            View{
                width: Fill height: Fill
                padding: Inset{top: 26}
                flow: Down spacing: 8

                View{
                    width: Fill height: Fit
                    flow: Right spacing: 8 align: Align{y: 0.5}
                    btn_connect_back := mod.widgets.HeaderIcon{
                        visible: false
                        width: 48 height: 48
                        mod.widgets.IconBack{ width: 18 height: 18 draw_svg.color: #xf5f3ee }
                        press_pad.a11y_name: "Назад к устройствам"
                    }
                    connect_title := Label{
                        width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                        text: "Устройства"
                        draw_text.color: #xf5f3ee
                        draw_text.text_style: theme.font_bold{font_size: 13.0}
                    }
                    connect_status_pill := RoundedView{
                        width: Fit height: 26
                        padding: Inset{left: 10 right: 10}
                        align: Center
                        draw_bg.color: #xffffff16
                        draw_bg.border_radius: 6.5
                        draw_bg.border_size: 1.0
                        draw_bg.border_color: #xffffff24
                        label := Label{
                            width: Fit padding: 0 max_lines: 1
                            text: "Локально"
                            draw_text.color: #xc4c0ba
                            draw_text.text_style: theme.font_code{font_size: 8.25}
                        }
                    }
                    btn_connect_close := mod.widgets.HeaderIcon{
                        width: 48 height: 48
                        mod.widgets.IconClose{ draw_svg.color: #xf5f3ee }
                        press_pad.a11y_name: "Закрыть"
                    }
                }

                connect_header_div := SolidView{ width: Fill height: 1 draw_bg.color: #xffffff1a }

                connect_scroll := ScrollYView{
                    width: Fill height: Fill
                    scroll_bars: ScrollBars{ show_scroll_x: false show_scroll_y: false }
                    View{
                        width: Fill height: Fit
                        flow: Down spacing: 8
                        padding: Inset{top: 4 bottom: 8}

                        connect_devices_view := View{
                            width: Fill height: Fit
                            flow: Down spacing: 8

                            connect_remote_banner := RoundedView{
                                visible: false
                                width: Fill height: Fit
                                padding: Inset{left: 12 right: 8 top: 8 bottom: 8}
                                flow: Right spacing: 8 align: Align{y: 0.5}
                                draw_bg.color: #xffffff16
                                draw_bg.border_radius: 9.0
                                draw_bg.border_size: 1.0
                                draw_bg.border_color: #xffffff36
                                connect_remote_label := Label{
                                    width: Fill padding: 0 max_lines: 2 text_overflow: Ellipsis
                                    text: ""
                                    draw_text.color: #xf5f3ee
                                    draw_text.text_style: theme.font_regular{font_size: 9.25}
                                }
                                btn_connect_listen_here := RoundedView{
                                    width: Fit height: 48
                                    padding: Inset{left: 12 right: 12}
                                    flow: Overlay align: Center cursor: MouseCursor.Hand
                                    draw_bg.color: #xf5f3ee
                                    draw_bg.border_radius: 8.0
                                    draw_bg.border_size: 0.0
                                    label := Label{
                                        width: Fit padding: 0 max_lines: 1
                                        text: "Здесь"
                                        draw_text.color: #x0b0c10
                                        draw_text.text_style: theme.font_bold{font_size: 9.25}
                                    }
                                    press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 a11y_name: "Слушать здесь" }
                                }
                            }

                            connect_active_card := RoundedView{
                                width: Fill height: Fit
                                padding: Inset{left: 14 right: 14 top: 12 bottom: 12}
                                flow: Down spacing: 4
                                draw_bg.color: #xffffff16
                                draw_bg.border_radius: 10.0
                                draw_bg.border_size: 1.0
                                draw_bg.border_color: #xffffff24
                                connect_active_kicker := Label{
                                    width: Fill padding: 0
                                    text: "СЕЙЧАС ИГРАЕТ"
                                    draw_text.color: #xa4a09a
                                    draw_text.text_style: theme.font_code{font_size: 8.25}
                                }
                                connect_active_name := Label{
                                    width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                                    text: "Это устройство"
                                    draw_text.color: #xf5f3ee
                                    draw_text.text_style: theme.font_bold{font_size: 11.25}
                                }
                                connect_active_sub := Label{
                                    width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                                    text: "Локальное воспроизведение"
                                    draw_text.color: #xc4c0ba
                                    draw_text.text_style: theme.font_regular{font_size: 9.0}
                                }
                                View{
                                    width: Fill height: 48
                                    flow: Right spacing: 8 align: Align{y: 0.5}
                                    connect_vol_slider := mod.widgets.ConnectVolumeBar{
                                        width: Fill height: 48
                                    }
                                    btn_connect_mute := mod.widgets.MatteBtn{
                                        width: Fit height: 48
                                        content.padding: Inset{left: 12 right: 12}
                                        content.label.draw_text.text_style: theme.font_bold{font_size: 9.25}
                                        content.label.text: "Звук"
                                        press_pad.a11y_name: "Выключить или включить звук"
                                    }
                                }
                            }

                            connect_devices_kicker := Label{
                                width: Fill padding: Inset{top: 4 bottom: 0}
                                text: "УСТРОЙСТВА"
                                draw_text.color: #xa4a09a
                                draw_text.text_style: theme.font_code{font_size: 8.25}
                            }

                            connect_dev_0 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 draw_svg.color: #xf5f3ee } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_1 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 draw_svg.color: #xf5f3ee } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_2 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 draw_svg.color: #xf5f3ee } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_3 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 draw_svg.color: #xf5f3ee } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_4 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 draw_svg.color: #xf5f3ee } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_5 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 draw_svg.color: #xf5f3ee } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_6 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 draw_svg.color: #xf5f3ee } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_7 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 draw_svg.color: #xf5f3ee } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_8 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 draw_svg.color: #xf5f3ee } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_9 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 draw_svg.color: #xf5f3ee } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_10 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 draw_svg.color: #xf5f3ee } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_11 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 draw_svg.color: #xf5f3ee } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_12 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 draw_svg.color: #xf5f3ee } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_13 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 draw_svg.color: #xf5f3ee } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_14 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 draw_svg.color: #xf5f3ee } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }
                            connect_dev_15 := mod.widgets.SheetActionRow{ visible: false height: 52 row_shell.row_body.icon +: { icon_default := View{ visible: true width: Fit height: Fit mod.widgets.IconDevices{ width: 18 height: 18 draw_svg.color: #xf5f3ee } } icon_speaker := View{ visible: false width: Fit height: Fit mod.widgets.IconSpeaker{ width: 18 height: 18 } } } }

                            connect_empty_note := mod.widgets.Note{
                                padding: Inset{top: 2 bottom: 2}
                                max_lines: 3 text_overflow: Ellipsis
                                text: "Подключите второе устройство по QR или 8-значному коду для мгновенного переноса музыки."
                            }

                            btn_connect_open_pair := mod.widgets.IvoryBtn{
                                width: Fill height: 48
                                content.label.draw_text.text_style: theme.font_bold{font_size: 10.0}
                                content.label.text: "Подключить устройство (QR / код)"
                                press_pad.a11y_name: "Подключить устройство по QR или коду"
                            }
                            btn_connect_open_settings := mod.widgets.MatteBtn{
                                width: Fill height: 48
                                content.label.draw_text.text_style: theme.font_bold{font_size: 10.0}
                                content.label.text: "Настройки Noctune Connect"
                                press_pad.a11y_name: "Открыть настройки Noctune Connect"
                            }
                        }

                        connect_pair_view := View{
                            visible: false
                            width: Fill height: Fit
                            flow: Down spacing: 10

                            connect_pair_desc := mod.widgets.Note{
                                max_lines: 3 text_overflow: Ellipsis
                                text: ""
                            }

                            connect_qr_box := RoundedView{
                                visible: false
                                width: Fill height: Fit
                                padding: Inset{left: 14 right: 14 top: 14 bottom: 14}
                                flow: Down spacing: 10 align: Align{x: 0.5}
                                draw_bg.color: #xffffff16
                                draw_bg.border_radius: 10.0
                                draw_bg.border_size: 1.0
                                draw_bg.border_color: #xffffff24

                                connect_qr_view := mod.widgets.QrCodeView{ width: 220 height: 220 }
                                btn_connect_copy_qr := mod.widgets.MatteBtn{
                                    width: Fill height: 48
                                    content.label.draw_text.text_style: theme.font_bold{font_size: 9.75}
                                    content.label.text: "Копировать ссылку подключения"
                                    press_pad.a11y_name: "Копировать ссылку подключения"
                                }
                            }

                            connect_code_box := RoundedView{
                                visible: false
                                width: Fill height: Fit
                                padding: Inset{left: 14 right: 14 top: 14 bottom: 14}
                                flow: Down spacing: 6 align: Align{x: 0.5}
                                draw_bg.color: #xffffff16
                                draw_bg.border_radius: 10.0
                                draw_bg.border_size: 1.0
                                draw_bg.border_color: #xffffff24

                                connect_spake2_code := Label{
                                    width: Fill padding: 0
                                    align: Align{x: 0.5}
                                    text: "—"
                                    draw_text.color: #xf5f3ee
                                    draw_text.text_style: theme.font_code{font_size: 18.0}
                                }
                                connect_spake2_timer := Label{
                                    width: Fill padding: 0
                                    align: Align{x: 0.5}
                                    text: ""
                                    draw_text.color: #xc4c0ba
                                    draw_text.text_style: theme.font_regular{font_size: 9.0}
                                }
                                btn_connect_copy_code := mod.widgets.MatteBtn{
                                    width: Fill height: 48
                                    content.label.draw_text.text_style: theme.font_bold{font_size: 9.75}
                                    content.label.text: "Копировать код"
                                    press_pad.a11y_name: "Копировать одноразовый код"
                                }
                            }

                            connect_input_box := RoundedView{
                                visible: false
                                width: Fill height: Fit
                                padding: Inset{left: 14 right: 14 top: 10 bottom: 12}
                                flow: Down spacing: 10
                                draw_bg.color: #xffffff16
                                draw_bg.border_radius: 10.0
                                draw_bg.border_size: 1.0
                                draw_bg.border_color: #xffffff24

                                connect_input_field := mod.widgets.TextField{
                                    height: 48
                                    input.empty_text: "Код XXXX-XXXX или ссылка noctune-connect://..."
                                }
                                View{
                                    width: Fill height: Fit
                                    flow: Right spacing: 8
                                    btn_connect_paste := mod.widgets.MatteBtn{
                                        width: Fit height: 48
                                        content.padding: Inset{left: 14 right: 14}
                                        content.label.draw_text.text_style: theme.font_bold{font_size: 9.5}
                                        content.label.text: "Вставить"
                                        press_pad.a11y_name: "Вставить из буфера обмена"
                                    }
                                    btn_connect_submit := mod.widgets.IvoryBtn{
                                        width: Fill height: 48
                                        content.label.draw_text.text_style: theme.font_bold{font_size: 10.0}
                                        content.label.text: "Подключить"
                                        press_pad.a11y_name: "Подтвердить и применить"
                                    }
                                }
                            }

                            btn_connect_scan_qr := mod.widgets.MatteBtn{
                                width: Fill height: 48
                                content.label.draw_text.text_style: theme.font_bold{font_size: 9.75}
                                content.label.text: "Сканировать QR камерой"
                                press_pad.a11y_name: "Сканировать QR-код Noctune Connect"
                            }
                            btn_connect_sync_derive := mod.widgets.MatteBtn{
                                width: Fill height: 48
                                content.label.draw_text.text_style: theme.font_bold{font_size: 9.75}
                                content.label.text: "Подключить по ключу синхронизации"
                                press_pad.a11y_name: "Подключить комнату по ключу синхронизации"
                            }
                        }
                    }
                }
            }

            connect_grip := View{
                width: Fill height: 24 flow: Overlay
                align: Align{x: 0.5 y: 0.5}
                RoundedView{ width: 36 height: 4 draw_bg.color: #xffffff45 draw_bg.border_radius: 1.0 }
                press_pad := mod.widgets.TouchPad{ pull_player: true a11y_name: "Потяните вниз, чтобы закрыть" }
            }
        }
    }
}
