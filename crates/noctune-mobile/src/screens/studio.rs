//! AI Playlist Generator & Rotor Wave Mixer screen (M5 & M6 Monolith).

#[path = "classic/studio.rs"]
pub(crate) mod classic;

use crate::runtime;
use crate::state::{plural_ru, render_snapshot, ChoiceEntry, ChoiceValue, MobileState, NavRoute, UiAction};
use crate::theme::ThemePalette;
use crate::widgets::primitives::{
    apply_seg_palette, set_seg_active, set_switch_visual, tint, tint_card_surface, EnergyArcViz,
};
use crate::widgets::touch_pad::tapped;
use makepad_widgets::*;
use noctune_core::{BpmBand, EnergyArc, JamRole, PlayerCore, PlayerUiState};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.StudioBodyBase = #(StudioBody::register_widget(vm))
    mod.widgets.StudioBody = set_type_default() do mod.widgets.StudioBodyBase{
        width: Fill height: Fit
        flow: Down spacing: 0
        padding: Inset{left: 24 right: 24 top: 6 bottom: 32}

        // Shared M5/M6 header: 48dp Back + frameless underlined mode tabs
            studio_header := View{
                width: Fill height: 48
                flow: Right spacing: 2 align: Align{y: 0.5}
                margin: Inset{left: -12 right: -8 bottom: 6}

                studio_back := HeaderIcon{
                    IconBack{}
                    press_pad.a11y_name: "Назад"
                }

                tab_studio_wave := SegChip{
                    width: Fit height: 48
                    idle.padding: Inset{left: 4 right: 6}
                    active.padding: Inset{left: 4 right: 6}
                    idle.lbl.text: "Микшер волны"
                    active.lbl.text: "Микшер волны"
                    idle.lbl.draw_text.text_style: theme.font_regular{font_size: 9.75}
                    active.lbl.draw_text.text_style: theme.font_bold{font_size: 9.75}
                    idle.base_wrap.visible: false
                    active.base_wrap.visible: false
                    active.indicator_wrap.indicator.width: 72
                    press_pad.a11y_name: "Микшер волны"
                }

                tab_studio_ai := SegChip{
                    width: Fit height: 48
                    idle.padding: Inset{left: 4 right: 6}
                    active.padding: Inset{left: 4 right: 6}
                    idle.lbl.text: "AI-плейлист"
                    active.lbl.text: "AI-плейлист"
                    idle.lbl.draw_text.text_style: theme.font_regular{font_size: 9.75}
                    active.lbl.draw_text.text_style: theme.font_bold{font_size: 9.75}
                    idle.base_wrap.visible: false
                    active.base_wrap.visible: false
                    active.indicator_wrap.indicator.width: 64
                    press_pad.a11y_name: "AI-плейлист"
                }
            }

            // ===== M6: AI PLAYLIST OPTIONS =====
            ai_options := View{
                visible: false
                width: Fill height: Fit
                flow: Down spacing: 0

                ai_prompt_box := View{
                    width: Fill height: Fit
                    flow: Down spacing: 0
                    View{
                        width: Fill height: 48
                        flow: Right spacing: 8 align: Align{y: 0.5}
                        IconSparkAmber{}
                        ai_prompt_field := TextField{
                            width: Fill height: 48
                            input.empty_text: "Настроение, жанр или BPM"
                            underline.visible: false
                        }
                        btn_ai_prompt_clear := HeaderIcon{
                            visible: false
                            width: 48 height: 48
                            IconClose{}
                            press_pad.a11y_name: "Очистить описание"
                        }
                    }
                    ai_prompt_line := SolidView{
                        width: Fill height: 1
                        draw_bg.color: #xffffff1c
                    }
                }

                // 4 mono quick prompt chips
                View{
                    width: Fill height: 48
                    flow: Right align: Align{y: 0.5}
                    example_drive := TabItem{
                        width: Fit height: 48
                        lbl := Label{
                            padding: 0 text: "ДРАЙВ 90-Х"
                            draw_text.color: #xff6b2c
                            draw_text.text_style: theme.font_code{font_size: 8.25}
                        }
                        press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Драйв 90-х" }
                    }
                    Filler{}
                    example_focus := TabItem{
                        width: Fit height: 48
                        lbl := Label{
                            padding: 0 text: "БЕЗ СЛОВ"
                            draw_text.color: #x8a8680
                            draw_text.text_style: theme.font_code{font_size: 8.25}
                        }
                        press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Без слов" }
                    }
                    Filler{}
                    example_run := TabItem{
                        width: Fit height: 48
                        lbl := Label{
                            padding: 0 text: "СПОРТ 130+"
                            draw_text.color: #x8a8680
                            draw_text.text_style: theme.font_code{font_size: 8.25}
                        }
                        press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Спорт 130+" }
                    }
                    Filler{}
                    example_indie := TabItem{
                        width: Fit height: 48
                        lbl := Label{
                            padding: 0 text: "ИНДИ"
                            draw_text.color: #x8a8680
                            draw_text.text_style: theme.font_code{font_size: 8.25}
                        }
                        press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Инди" }
                    }
                }

                ai_hdr_balance := SectionTitle{ padding: Inset{top: 8 bottom: 0} text: "ДОЛЯ СВОЕЙ МУЗЫКИ" }
                View{
                    width: Fill height: 48 flow: Right spacing: 0
                    opt_balance_0 := SegBtn{ height: 48 idle.lbl.text: "Новая" active.lbl.text: "Новая" }
                    opt_balance_1 := SegBtn{ height: 48 idle.lbl.text: "35%" active.lbl.text: "35%" }
                    opt_balance_2 := SegBtn{ height: 48 idle.lbl.text: "70%" active.lbl.text: "70%" }
                    opt_balance_3 := SegBtn{ height: 48 idle.lbl.text: "100%" active.lbl.text: "100%" }
                }

                ai_hdr_length := SectionTitle{ padding: Inset{top: 10 bottom: 0} text: "КОЛИЧЕСТВО ТРЕКОВ" }
                View{
                    width: Fill height: 48 flow: Right spacing: 0
                    opt_length_0 := SegBtn{ height: 48 idle.lbl.text: "15" active.lbl.text: "15" idle.lbl.draw_text.text_style: theme.font_code{font_size: 9.5} active.lbl.draw_text.text_style: theme.font_code{font_size: 9.5} }
                    opt_length_1 := SegBtn{ height: 48 idle.lbl.text: "25" active.lbl.text: "25" idle.lbl.draw_text.text_style: theme.font_code{font_size: 9.5} active.lbl.draw_text.text_style: theme.font_code{font_size: 9.5} }
                    opt_length_2 := SegBtn{ height: 48 idle.lbl.text: "40" active.lbl.text: "40" idle.lbl.draw_text.text_style: theme.font_code{font_size: 9.5} active.lbl.draw_text.text_style: theme.font_code{font_size: 9.5} }
                    opt_length_3 := SegBtn{ height: 48 idle.lbl.text: "60" active.lbl.text: "60" idle.lbl.draw_text.text_style: theme.font_code{font_size: 9.5} active.lbl.draw_text.text_style: theme.font_code{font_size: 9.5} }
                }

                ai_arc_header := SectionTitle{ padding: Inset{top: 10 bottom: 0} text: "ДИНАМИКА · ВОЛНА" }
                View{
                    width: Fill height: 48 flow: Right spacing: 0
                    opt_arc_0 := SegBtn{ height: 48 idle.lbl.text: "Волна" active.lbl.text: "Волна" }
                    opt_arc_1 := SegBtn{ height: 48 idle.lbl.text: "Разгон" active.lbl.text: "Разгон" }
                    opt_arc_2 := SegBtn{ height: 48 idle.lbl.text: "Ровно" active.lbl.text: "Ровно" }
                    opt_arc_3 := SegBtn{ height: 48 idle.lbl.text: "Спад" active.lbl.text: "Спад" }
                }
                View{
                    width: Fill height: Fit
                    padding: Inset{top: 8 bottom: 4}
                    ai_energy_viz := EnergyArcViz{ width: Fill height: 28 }
                }

                ai_hdr_tempo := SectionTitle{ padding: Inset{top: 10 bottom: 0} text: "ТЕМП · BPM" }
                View{
                    width: Fill height: 48 flow: Right spacing: 0
                    opt_tempo_0 := SegBtn{ height: 48 idle.lbl.text: "Любой" active.lbl.text: "Любой" }
                    opt_tempo_1 := SegBtn{ height: 48 idle.lbl.text: "<105" active.lbl.text: "<105" idle.lbl.draw_text.text_style: theme.font_code{font_size: 9.0} active.lbl.draw_text.text_style: theme.font_code{font_size: 9.0} }
                    opt_tempo_2 := SegBtn{ height: 48 idle.lbl.text: "105–130" active.lbl.text: "105–130" idle.lbl.draw_text.text_style: theme.font_code{font_size: 9.0} active.lbl.draw_text.text_style: theme.font_code{font_size: 9.0} }
                    opt_tempo_3 := SegBtn{ height: 48 idle.lbl.text: "130+" active.lbl.text: "130+" idle.lbl.draw_text.text_style: theme.font_code{font_size: 9.0} active.lbl.draw_text.text_style: theme.font_code{font_size: 9.0} }
                }
            }

            // ===== M5: WAVE MIXER 4 ROTOR AXES =====
            mix_options := View{
                width: Fill height: Fit
                flow: Down spacing: 0

                mix_hdr_div := SectionTitle{ padding: Inset{top: 6 bottom: 0} text: "ХАРАКТЕР" }
                View{
                    width: Fill height: 48 flow: Right spacing: 0
                    opt_diversity_0 := SegBtn{ height: 48 idle.lbl.text: "Любой" active.lbl.text: "Любой" }
                    opt_diversity_1 := SegBtn{ height: 48 idle.lbl.text: "Любимое" active.lbl.text: "Любимое" }
                    opt_diversity_2 := SegBtn{ height: 48 idle.lbl.text: "Новое" active.lbl.text: "Новое" }
                    opt_diversity_3 := SegBtn{ height: 48 idle.lbl.text: "Хиты" active.lbl.text: "Хиты" }
                }

                mix_hdr_mood := SectionTitle{ padding: Inset{top: 10 bottom: 0} text: "НАСТРОЕНИЕ" }
                View{
                    width: Fill height: 48 flow: Right spacing: 0
                    opt_mood_0 := SegBtn{ height: 48 idle.lbl.text: "Любое" active.lbl.text: "Любое" }
                    opt_mood_1 := SegBtn{ height: 48 idle.lbl.text: "Грустнее" active.lbl.text: "Грустнее" }
                    opt_mood_2 := SegBtn{ height: 48 idle.lbl.text: "Веселее" active.lbl.text: "Веселее" }
                }

                mix_hdr_energy := SectionTitle{ padding: Inset{top: 10 bottom: 0} text: "ЭНЕРГИЯ" }
                View{
                    width: Fill height: 48 flow: Right spacing: 0
                    opt_energy_0 := SegBtn{ height: 48 idle.lbl.text: "Любая" active.lbl.text: "Любая" }
                    opt_energy_1 := SegBtn{ height: 48 idle.lbl.text: "Спокойно" active.lbl.text: "Спокойно" }
                    opt_energy_2 := SegBtn{ height: 48 idle.lbl.text: "Бодрее" active.lbl.text: "Бодрее" }
                }

                mix_hdr_lang := SectionTitle{ padding: Inset{top: 10 bottom: 0} text: "ЯЗЫК" }
                View{
                    width: Fill height: 48 flow: Right spacing: 0
                    opt_lang_0 := SegBtn{ height: 48 idle.lbl.text: "Любой" active.lbl.text: "Любой" }
                    opt_lang_1 := SegBtn{ height: 48 idle.lbl.text: "Русский" active.lbl.text: "Русский" }
                    opt_lang_2 := SegBtn{ height: 48 idle.lbl.text: "Другой" active.lbl.text: "Другой" }
                    opt_lang_3 := SegBtn{ height: 48 idle.lbl.text: "Без слов" active.lbl.text: "Без слов" }
                }
            }

            // ===== SHARED FRAMELESS HAIRLINE TOGGLE / CHOICE ROWS =====
            studio_flags_group := SettingsGroup{
                padding: Inset{top: 6}

                mix_private := TogglePreference{
                    pref_col.row.title_col.name.text: "Инкогнито"
                    press_pad.a11y_name: "Инкогнито"
                }

                reduce_ai := TogglePreference{
                    pref_col.row.title_col.name.text: "Меньше ИИ-треков"
                    press_pad.a11y_name: "Меньше ИИ-треков"
                }

                btn_studio_clean := Preference{
                    pref_col.row.title_col.name.text: "Без мата · Детский режим"
                    pref_col.row.value.text: "ВЫКЛ"
                    press_pad.a11y_name: "Без мата и детский режим"
                }

                clean := TogglePreference{
                    pref_col.row.title_col.name.text: "Без мата"
                    press_pad.a11y_name: "Без мата"
                }

                mix_child := TogglePreference{
                    visible: false
                    pref_col.row.title_col.name.text: "Детский режим"
                    press_pad.a11y_name: "Детский режим"
                }

                anchor := TogglePreference{
                    pref_col.row.title_col.name.text: "По текущему треку"
                    pref_col.row.title_col.sub.visible: true
                    pref_col.row.title_col.sub.text: ""
                    pref_col.pref_div.visible: false
                    press_pad.a11y_name: "По текущему треку"
                }

                btn_studio_genres := Preference{
                    pref_col.row.title_col.name.text: "Жанры и станции"
                    pref_col.row.value.text: "НЕ ВЫБРАНО"
                    pref_col.row.value.draw_text.color: #xff6b2c
                    pref_col.pref_div.visible: false
                    press_pad.a11y_name: "Жанры и станции"
                }
            }

            // Expandable inline genre/station picker (toggled by btn_studio_genres)
            genres_drawer := RoundedView{
                visible: false
                width: Fill height: Fit
                margin: Inset{top: 4 bottom: 8}
                padding: Inset{left: 14 right: 14 top: 12 bottom: 12}
                flow: Down spacing: 8
                draw_bg.color: #x111114
                draw_bg.border_radius: 7.0
                draw_bg.border_size: 0.0

                station_query_field := TextField{
                    input.empty_text: "Поиск по названию или тегу"
                }
                View{
                    width: Fill height: Fit flow: Right spacing: 8
                    station_find := MatteBtn{
                        width: Fill height: 48
                        draw_bg.color: #x18181c
                        content.label.text: "Найти"
                    }
                    station_reset := MatteBtn{
                        width: Fill height: 48
                        draw_bg.color: #x18181c
                        content.label.text: "Снять всё"
                    }
                }
                chosen := Label{
                    width: Fill padding: 0 text: ""
                    max_lines: 3 text_overflow: Ellipsis
                    draw_text.color: #x9c9891
                    draw_text.text_style: theme.font_regular{font_size: 9.5}
                }
                station_0 := MatteBtn{ width: Fill height: 48 draw_bg.color: #x18181c content.label.text: "" }
                station_1 := MatteBtn{ width: Fill height: 48 draw_bg.color: #x18181c content.label.text: "" }
                station_2 := MatteBtn{ width: Fill height: 48 draw_bg.color: #x18181c content.label.text: "" }
                station_3 := MatteBtn{ width: Fill height: 48 draw_bg.color: #x18181c content.label.text: "" }
                station_pages := View{
                    width: Fill height: Fit flow: Right spacing: 8
                    station_prev := MatteBtn{ width: Fill height: 48 draw_bg.color: #x18181c content.label.text: "Назад" }
                    station_next := MatteBtn{ width: Fill height: 48 draw_bg.color: #x18181c content.label.text: "Дальше" }
                }
                station_total := Label{
                    width: Fill padding: 0 text: ""
                    max_lines: 2 text_overflow: Ellipsis
                    draw_text.color: #x8a8680
                    draw_text.text_style: theme.font_code{font_size: 8.25}
                }
            }

            // ===== M5: Нейромузыка + Волна на двоих =====
            wave_extras := View{
                width: Fill height: Fit
                flow: Down spacing: 0

                neuro_title := SectionTitle{
                    padding: Inset{top: 12 bottom: 0}
                    text: "НЕЙРОМУЗЫКА"
                }
                neuro_row := View{
                    width: Fill height: Fit
                    flow: Right{wrap: true} spacing: 8
                    align: Align{y: 0.5}
                    gen_focus := TabItem{
                        width: Fit height: 48
                        lbl := Label{
                            padding: 0 text: "Вдохновение"
                            draw_text.color: #x9c9891
                            draw_text.text_style: theme.font_regular{font_size: 8.75}
                        }
                        press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Нейромузыка: Вдохновение" }
                    }
                    gen_relax := TabItem{
                        width: Fit height: 48
                        lbl := Label{
                            padding: 0 text: "Спокойствие"
                            draw_text.color: #x9c9891
                            draw_text.text_style: theme.font_regular{font_size: 8.75}
                        }
                        press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Нейромузыка: Спокойствие" }
                    }
                    gen_energy := TabItem{
                        width: Fit height: 48
                        lbl := Label{
                            padding: 0 text: "Бодрость"
                            draw_text.color: #x9c9891
                            draw_text.text_style: theme.font_regular{font_size: 8.75}
                        }
                        press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Нейромузыка: Бодрость" }
                    }
                    gen_lucky := TabItem{
                        width: Fit height: 48
                        lbl := Label{
                            padding: 0 text: "Повезёт"
                            draw_text.color: #x9c9891
                            draw_text.text_style: theme.font_regular{font_size: 8.75}
                        }
                        press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Нейромузыка: Повезёт" }
                    }
                }
                neuro_div := SolidView{
                    width: Fill height: 1
                    draw_bg.color: #xffffff0f
                }

                last_station := MatteBtn{
                    visible: false
                    width: Fill height: 48
                    margin: Inset{top: 10}
                    content.label.text: "Продолжить волну"
                }

                // Matte card: Волна на двоих (zero Multivibe jargon in visible UI)
                multivibe_card := RoundedView{
                    width: Fill height: Fit
                    margin: Inset{top: 14}
                    padding: Inset{left: 14 right: 14 top: 14 bottom: 4}
                    flow: Down spacing: 0
                    draw_bg.color: #x111114
                    draw_bg.border_radius: 7.0
                    draw_bg.border_size: 0.0

                    View{
                        width: Fill height: Fit
                        flow: Right spacing: 12 align: Align{y: 0.5}
                        padding: Inset{bottom: 12}

                        View{
                            width: 56 height: 34
                            flow: Overlay align: Align{y: 0.5}
                            mv_av_1 := RoundedView{
                                width: 32 height: 32 align: Center
                                draw_bg.color: #x2a2422
                                draw_bg.border_radius: 8.0
                                draw_bg.border_size: 1.4
                                draw_bg.border_color: #xff6b2c
                                mv_badge_1 := Label{
                                    padding: 0 text: "В"
                                    draw_text.color: #xf3efe8
                                    draw_text.text_style: theme.font_code{font_size: 9.0}
                                }
                            }
                            View{
                                width: Fit height: 32 padding: Inset{left: 22}
                                mv_av_2 := RoundedView{
                                    width: 32 height: 32 align: Center
                                    draw_bg.color: #x1b2825
                                    draw_bg.border_radius: 8.0
                                    draw_bg.border_size: 1.4
                                    draw_bg.border_color: #x38d9a9
                                    mv_badge_2 := Label{
                                        padding: 0 text: "N"
                                        draw_text.color: #x38d9a9
                                        draw_text.text_style: theme.font_code{font_size: 9.0}
                                    }
                                }
                            }
                        }

                        View{
                            width: Fill height: Fit flow: Down spacing: 2
                            mv_status_lbl := Label{
                                width: Fill padding: 0
                                max_lines: 1 text_overflow: Ellipsis
                                text: "ВОЛНА НА ДВОИХ"
                                draw_text.color: #x38d9a9
                                draw_text.text_style: theme.font_code{font_size: 8.25}
                            }
                            room_info := Label{
                                width: Fill padding: 0
                                flow: Right{wrap: true}
                                max_lines: 2 text_overflow: Ellipsis
                                text: "Создайте комнату или войдите по ссылке"
                                draw_text.color: #xf3efe8
                                draw_text.text_style: theme.font_bold{font_size: 9.75}
                            }
                        }
                    }

                    mv_sep := SolidView{
                        width: Fill height: 1
                        draw_bg.color: #xffffff0f
                    }

                    mv_actions_row := View{
                        width: Fill height: Fit
                        flow: Right{wrap: true} spacing: 8 align: Align{y: 0.5}

                        room_play := TabItem{
                            width: Fit height: 48
                            lbl := Label{
                                padding: Inset{right: 4} text: "Слушать"
                                draw_text.color: #xf3efe8
                                draw_text.text_style: theme.font_bold{font_size: 9.0}
                            }
                            press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Слушать волну на двоих" }
                        }

                        btn_room_jam := TabItem{
                            width: Fit height: 48
                            lbl := Label{
                                padding: Inset{right: 4} text: "Вместе (Jam)"
                                draw_text.color: #xff6b2c
                                draw_text.text_style: theme.font_bold{font_size: 9.0}
                            }
                            press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Слушать вместе через Jam" }
                        }

                        btn_room_manage := TabItem{
                            width: Fit height: 48
                            View{
                                width: Fit height: Fit flow: Right spacing: 3 align: Align{y: 0.5}
                                lbl := Label{
                                    padding: 0 text: "Создать / Ссылка"
                                    draw_text.color: #x9c9891
                                    draw_text.text_style: theme.font_regular{font_size: 8.75}
                                }
                                IconChevronRight{ width: 14 height: 14 }
                            }
                            press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Создать или войти по ссылке" }
                        }
                    }

                    room_manage_drawer := View{
                        visible: false
                        width: Fill height: Fit
                        flow: Down spacing: 8
                        padding: Inset{top: 6 bottom: 10}

                        room_invite_lbl := Label{
                            visible: false
                            width: Fill padding: 0
                            max_lines: 2 text_overflow: Ellipsis
                            text: ""
                            draw_text.color: #x8a8680
                            draw_text.text_style: theme.font_code{font_size: 8.25}
                        }

                        View{
                            width: Fill height: Fit flow: Right spacing: 8
                            room_create := MatteBtn{ width: Fill height: 48 draw_bg.color: #x18181c content.label.text: "Создать" }
                            room_reload := MatteBtn{ width: Fill height: 48 draw_bg.color: #x18181c content.label.text: "Обновить" }
                        }

                        room_input_field := TextField{
                            input.empty_text: "Ссылка на совместную волну"
                        }

                        View{
                            width: Fill height: Fit flow: Right spacing: 8
                            room_join := MatteBtn{ width: Fill height: 48 draw_bg.color: #x18181c content.label.text: "Войти по ссылке" }
                            room_next := MatteBtn{ width: Fill height: 48 draw_bg.color: #x18181c content.label.text: "Комнаты" }
                        }
                    }
                }
            }

            // ===== PRIMARY IVORY CTA =====
            studio_start := IvoryBtn{
                width: Fill height: 48
                margin: Inset{top: 16}
                content.label.visible: false
                content.label.text: ""
                content +: {
                    flow: Right spacing: 8 align: Align{y: 0.5}
                    start_play_ico := View{ width: Fit height: Fit IconPlayDark{} }
                    start_spark_ico := View{ visible: false width: Fit height: Fit IconSparkDark{} }
                    start_lbl := Label{
                        padding: 0 text: "Запустить микс"
                        draw_text.color: #x08080a
                        draw_text.text_style: theme.font_bold{font_size: 11.0}
                    }
                }
                press_pad.a11y_name: "Запустить"
            }

            // M5 bottom links: Сохранить пресет / Сбросить волну
            wave_bottom_links := View{
                width: Fill height: Fit
                margin: Inset{top: 6}
                flow: Right{wrap: true} spacing: 12 align: Align{y: 0.5}

                btn_studio_save_preset := TabItem{
                    width: Fit height: 48
                    lbl := Label{
                        padding: 0 text: "Сохранить пресет"
                        draw_text.color: #xff6b2c
                        draw_text.text_style: theme.font_bold{font_size: 9.0}
                    }
                    press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Сохранить пресет" }
                }

                studio_restart := TabItem{
                    width: Fit height: 48
                    lbl := Label{
                        padding: 0 text: "Сбросить волну"
                        draw_text.color: #x9c9891
                        draw_text.text_style: theme.font_regular{font_size: 9.0}
                    }
                    press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Сбросить волну" }
                }
            }

            // Expandable inline preset drawer (toggled by btn_studio_save_preset)
            preset_drawer := RoundedView{
                visible: false
                width: Fill height: Fit
                margin: Inset{top: 6}
                padding: Inset{left: 14 right: 14 top: 12 bottom: 12}
                flow: Down spacing: 8
                draw_bg.color: #x111114
                draw_bg.border_radius: 7.0
                draw_bg.border_size: 0.0

                presets_title := SectionTitle{
                    padding: Inset{top: 0 bottom: 2}
                    text: "ПРЕСЕТЫ И НЕДАВНИЕ"
                }
                preset_next := MatteBtn{ width: Fill height: 48 draw_bg.color: #x18181c content.label.text: "Выберите волну" }
                preset_play := MatteBtn{ width: Fill height: 48 draw_bg.color: #x18181c content.label.text: "Слушать выбранную волну" }
                preset_name_field := TextField{
                    input.empty_text: "Название текущей волны"
                }
                preset_save := MatteBtn{ width: Fill height: 48 draw_bg.color: #x18181c content.label.text: "Сохранить текущую волну" }
            }

            studio_status := Label{
                visible: false
                width: Fill
                padding: Inset{top: 10}
                max_lines: 4 text_overflow: Ellipsis
                text: ""
                draw_text.color: #x9c9891
                draw_text.text_style: theme.font_regular{font_size: 9.5}
            }

            // ===== M6: MATTE AI RESULT CARD =====
            ai_result := RoundedView{
                visible: false
                width: Fill height: Fit
                margin: Inset{top: 14}
                padding: Inset{left: 16 right: 16 top: 12 bottom: 4}
                flow: Down spacing: 0
                draw_bg.color: #x111114
                draw_bg.border_radius: 7.0
                draw_bg.border_size: 0.0

                ai_result_meta := Label{
                    width: Fill
                    padding: Inset{bottom: 10}
                    max_lines: 2 text_overflow: Ellipsis
                    text: "ГОТОВО"
                    draw_text.color: #x38d9a9
                    draw_text.text_style: theme.font_code{font_size: 8.25}
                }
                ai_res_sep := SolidView{
                    width: Fill height: 1
                    draw_bg.color: #xffffff0f
                }
                View{
                    width: Fill height: 48
                    flow: Right align: Align{y: 0.5}

                    result_open := TabItem{
                        width: Fit height: 48
                        View{
                            width: Fit height: Fit flow: Right spacing: 4 align: Align{y: 0.5}
                            lbl := Label{
                                padding: 0 text: "Открыть треки"
                                draw_text.color: #xf3efe8
                                draw_text.text_style: theme.font_bold{font_size: 10.25}
                            }
                            IconChevronRight{}
                        }
                        press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Открыть треки" }
                    }

                    Filler{}

                    result_save := TabItem{
                        width: Fit height: 48
                        lbl := Label{
                            padding: 0 text: "Сохранить в плейлисты"
                            draw_text.color: #xff6b2c
                            draw_text.text_style: theme.font_bold{font_size: 9.75}
                        }
                        press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Сохранить в плейлисты" }
                    }
                }
            }
        }

    mod.widgets.StudioPage = ScrollYView{
        visible: false
        width: Fill height: Fill
        flow: Down
        show_bg: true
        draw_bg.color: #x08080a
        studio_body := mod.widgets.StudioBody{}
    }
}

#[derive(Script, Widget)]
pub struct StudioBody {
    #[deref]
    view: View,
    #[rust]
    viewport_tier: Option<u8>,
}

impl ScriptHook for StudioBody {
    fn on_after_apply(
        &mut self,
        _vm: &mut ScriptVm,
        apply: &Apply,
        _scope: &mut Scope,
        _value: ScriptValue,
    ) {
        if apply.is_reload() {
            self.viewport_tier = None;
        }
    }
}

impl StudioBody {
    fn apply_responsive(&mut self, cx: &mut Cx, width: f64) {
        let narrow = width < 380.0;
        let ultra_narrow = width < 350.0;
        let gutter = if ultra_narrow {
            16.0
        } else if narrow {
            18.0
        } else {
            24.0
        };
        self.view.layout.padding.left = gutter;
        self.view.layout.padding.right = gutter;

        if let Some(mut mv) = self.view.view(cx, ids!(multivibe_card)).borrow_mut() {
            mv.layout.padding.left = if narrow { 12.0 } else { 14.0 };
            mv.layout.padding.right = if narrow { 12.0 } else { 14.0 };
        }
        if let Some(mut neuro) = self.view.view(cx, ids!(neuro_row)).borrow_mut() {
            neuro.layout.spacing = if ultra_narrow { 8.0 } else { 10.0 };
        }
        let neuro_size = if width < 405.0 { 8.75 } else { 9.0 };
        for id in [
            ids!(gen_focus.lbl) as &[LiveId],
            ids!(gen_relax.lbl),
            ids!(gen_energy.lbl),
            ids!(gen_lucky.lbl),
        ] {
            if let Some(mut lbl) = self.view.label(cx, id).borrow_mut() {
                lbl.draw_text.text_style.font_size = neuro_size;
            }
        }
    }
}

impl Widget for StudioBody {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let rect = cx.peek_walk_turtle(walk);
        if rect.size.x.is_finite() && rect.size.x > 0.0 {
            let tier = if rect.size.x < 350.0 {
                0
            } else if rect.size.x < 380.0 {
                1
            } else if rect.size.x < 405.0 {
                2
            } else {
                3
            };
            if self.viewport_tier != Some(tier) {
                self.viewport_tier = Some(tier);
                self.apply_responsive(cx, rect.size.x);
            }
        }
        self.view.draw_walk(cx, scope, walk)
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }
}

fn can_load_rotor_catalog(core: &PlayerCore) -> bool {
    core.client().is_some() || core.is_youtube_enabled()
}

fn maybe_load_rotor_catalog(
    studio: &mut crate::state::StudioState,
    core: &std::sync::Arc<PlayerCore>,
) {
    if !studio.stations.is_empty() || studio.loading {
        return;
    }
    if !can_load_rotor_catalog(core) {
        studio.loading = false;
        return;
    }
    studio.loading = true;
    let c = core.clone();
    runtime::spawn(async move {
        c.load_rotor_catalog().await;
        if !can_load_rotor_catalog(&c) {
            let (mood_level, energy_level) = {
                let st = c.state.read();
                (st.settings.wave_mood_level, st.settings.wave_energy_level)
            };
            c.emit(noctune_core::CoreNotification::RotorCatalogLoaded {
                stations: Vec::new(),
                dashboard: Vec::new(),
                last_wave: None,
                mood_level,
                energy_level,
            });
        }
    });
}

pub(crate) fn open(state: &mut MobileState, ai: bool) {
    state.studio.ai = ai;
    state.studio.reset_drawers();
    if let Some(core) = runtime::get_core() {
        let uses_yandex = core
            .state
            .read()
            .settings
            .effective_provider_mode()
            .uses_yandex();
        if !ai && !uses_yandex {
            state.studio.genres_open = true;
        }
        maybe_load_rotor_catalog(&mut state.studio, &core);
    } else if !ai && !state.provider_mode.uses_yandex() {
        state.studio.genres_open = true;
    }
}

fn first_char_upper(s: &str, fallback: &str) -> String {
    s.trim()
        .chars()
        .next()
        .map(|c| c.to_uppercase().collect::<String>())
        .filter(|c| !c.is_empty())
        .unwrap_or_else(|| fallback.to_owned())
}

pub(crate) fn sync(ui: &WidgetRef, cx: &mut Cx, state: &MobileState, core: Option<&PlayerCore>) {
    if state.interface == crate::state::MobileInterface::Classic {
        classic::sync(ui, cx, state, core);
        return;
    }
    let st = core
        .map(|c| c.state.read().clone())
        .unwrap_or_else(PlayerUiState::default);
    let provider_mode = core
        .map(|c| c.state.read().settings.effective_provider_mode())
        .unwrap_or(state.provider_mode);
    let uses_yandex = provider_mode.uses_yandex();
    let s = &state.studio;
    let req = &s.request;
    let cfg = &st.settings;

    macro_rules! text_at {
        ($id:ident, $v:expr) => {
            ui.label(cx, ids!($id)).set_text(cx, $v)
        };
    }
    macro_rules! caption {
        ($id:ident, $v:expr) => {
            ui.label(cx, ids!($id.label)).set_text(cx, $v)
        };
    }

    set_seg_active(ui, cx, ids!(tab_studio_wave), !s.ai);
    set_seg_active(ui, cx, ids!(tab_studio_ai), s.ai);
    let wave_tab_lbl = if uses_yandex {
        "Микшер волны"
    } else {
        "YouTube-волна"
    };
    ui.label(cx, ids!(tab_studio_wave.idle.lbl))
        .set_text(cx, wave_tab_lbl);
    ui.label(cx, ids!(tab_studio_wave.active.lbl))
        .set_text(cx, wave_tab_lbl);

    ui.view(cx, ids!(ai_options)).set_visible(cx, s.ai);
    // Yandex Rotor 4-axis mixer (Характер / Настроение / Энергия / Язык) exists ONLY in Yandex Music.
    ui.view(cx, ids!(mix_options))
        .set_visible(cx, !s.ai && uses_yandex);
    ui.view(cx, ids!(wave_extras))
        .set_visible(cx, !s.ai && uses_yandex);
    ui.view(cx, ids!(wave_bottom_links))
        .set_visible(cx, !s.ai && uses_yandex);
    ui.view(cx, ids!(ai_result))
        .set_visible(cx, s.ai && s.result.is_some());

    let palette = render_snapshot().read().palette;

    let prompt_text = ui.text_input(cx, ids!(ai_prompt_field.input)).text();
    let prompt_has = !prompt_text.trim().is_empty();
    ui.view(cx, ids!(btn_ai_prompt_clear))
        .set_visible(cx, prompt_has);
    tint(
        cx,
        ui.widget(cx, ids!(ai_prompt_line)),
        if prompt_has {
            palette.accent_primary
        } else {
            palette.hairline_hi
        },
    );

    for (id, chip_query) in [
        (ids!(example_drive), "Ночной драйв 90-х"),
        (ids!(example_focus), "Фокус без слов"),
        (ids!(example_run), "Тренировка 130+ BPM"),
        (ids!(example_indie), "Грустный инди"),
    ] {
        let active = prompt_text.trim() == chip_query;
        ui.view(cx, id).label(cx, ids!(lbl)).set_text_color(
            cx,
            if active {
                palette.accent_primary
            } else {
                palette.text_muted
            },
        );
    }

    for (id, value) in [
        (ids!(opt_balance_0), 0),
        (ids!(opt_balance_1), 35),
        (ids!(opt_balance_2), 70),
        (ids!(opt_balance_3), 100),
    ] {
        set_seg_active(ui, cx, id, s.request.familiarity_pct == value);
    }
    for (id, value) in [
        (ids!(opt_length_0), 15),
        (ids!(opt_length_1), 25),
        (ids!(opt_length_2), 40),
        (ids!(opt_length_3), 60),
    ] {
        set_seg_active(ui, cx, id, s.request.track_count == value);
    }
    for (id, value) in [
        (ids!(opt_arc_0), EnergyArc::Wave),
        (ids!(opt_arc_1), EnergyArc::BuildUp),
        (ids!(opt_arc_2), EnergyArc::Steady),
        (ids!(opt_arc_3), EnergyArc::ChillDown),
    ] {
        set_seg_active(ui, cx, id, s.request.energy_arc == value);
    }
    let (arc_label, arc_idx) = match s.request.energy_arc {
        EnergyArc::Wave => ("ДИНАМИКА · ВОЛНА", 0),
        EnergyArc::BuildUp => ("ДИНАМИКА · РАЗГОН", 1),
        EnergyArc::Steady => ("ДИНАМИКА · РОВНО", 2),
        EnergyArc::ChillDown => ("ДИНАМИКА · СПАД", 3),
    };
    text_at!(ai_arc_header, arc_label);
    if let Some(mut viz) = ui.widget(cx, ids!(ai_energy_viz)).borrow_mut::<EnergyArcViz>() {
        viz.set_arc(cx, arc_idx);
    }

    for (id, value) in [
        (ids!(opt_tempo_0), BpmBand::Any),
        (ids!(opt_tempo_1), BpmBand::Slow),
        (ids!(opt_tempo_2), BpmBand::Medium),
        (ids!(opt_tempo_3), BpmBand::Fast),
    ] {
        set_seg_active(ui, cx, id, s.request.bpm_band == value);
    }
    for (id, value) in [
        (ids!(opt_diversity_0), 0),
        (ids!(opt_diversity_1), 1),
        (ids!(opt_diversity_2), 2),
        (ids!(opt_diversity_3), 3),
    ] {
        set_seg_active(ui, cx, id, s.diversity == value);
    }
    for (id, value) in [
        (ids!(opt_lang_0), 0),
        (ids!(opt_lang_1), 1),
        (ids!(opt_lang_2), 2),
        (ids!(opt_lang_3), 3),
    ] {
        set_seg_active(ui, cx, id, s.language == value);
    }
    for (id, value) in [
        (ids!(opt_mood_0), 0),
        (ids!(opt_mood_1), 1),
        (ids!(opt_mood_2), 2),
    ] {
        set_seg_active(ui, cx, id, s.mood == value);
    }
    for (id, value) in [
        (ids!(opt_energy_0), 0),
        (ids!(opt_energy_1), 1),
        (ids!(opt_energy_2), 2),
    ] {
        set_seg_active(ui, cx, id, s.energy == value);
    }

    for (id, enabled) in [
        (ids!(mix_private), cfg.wave_incognito),
        (ids!(mix_child), cfg.wave_child_safe),
        (
            ids!(reduce_ai),
            if s.ai {
                req.ai_content_reduced
            } else {
                cfg.wave_ai_reduced
            },
        ),
        (
            ids!(clean),
            if s.ai {
                !req.allow_explicit
            } else {
                !cfg.wave_allow_explicit
            },
        ),
        (ids!(anchor), s.anchor),
    ] {
        set_switch_visual(ui, cx, id, enabled);
    }

    let clean_open = !s.ai && uses_yandex && s.clean_open;
    let genres_open = !s.ai && s.genres_open;
    let room_manage_open = !s.ai && uses_yandex && s.room_manage_open;
    let preset_open = !s.ai && uses_yandex && s.preset_open;

    ui.widget(cx, ids!(mix_private))
        .set_visible(cx, !s.ai && uses_yandex);
    ui.widget(cx, ids!(reduce_ai))
        .set_visible(cx, s.ai || uses_yandex);
    ui.widget(cx, ids!(btn_studio_clean))
        .set_visible(cx, !s.ai && uses_yandex);
    ui.widget(cx, ids!(clean))
        .set_visible(cx, s.ai || clean_open || !uses_yandex);
    ui.widget(cx, ids!(mix_child))
        .set_visible(cx, clean_open && uses_yandex);
    ui.widget(cx, ids!(btn_studio_genres)).set_visible(cx, !s.ai);
    ui.label(cx, ids!(btn_studio_genres.pref_col.row.title_col.name))
        .set_text(
            cx,
            if uses_yandex {
                "Жанры и станции"
            } else {
                "Настроения и жанры YT"
            },
        );
    ui.view(cx, ids!(genres_drawer)).set_visible(cx, genres_open);
    ui.widget(cx, ids!(anchor))
        .set_visible(cx, s.ai && st.current_track.is_some());

    if let Some(ref track) = st.current_track {
        ui.label(cx, ids!(anchor.pref_col.row.title_col.sub))
            .set_text(
                cx,
                &format!("Опора: {} · {}", track.display_title(), track.artist_names()),
            );
    }

    let clean_val = match (!cfg.wave_allow_explicit, cfg.wave_child_safe) {
        (true, true) => "БЕЗ МАТА · ДЕТСКИЙ",
        (true, false) => "БЕЗ МАТА",
        (false, true) => "ДЕТСКИЙ",
        (false, false) => "ВЫКЛ",
    };
    let clean_val_lbl = ui.label(cx, ids!(btn_studio_clean.pref_col.row.value));
    clean_val_lbl.set_text(cx, clean_val);
    clean_val_lbl.set_text_color(
        cx,
        if !cfg.wave_allow_explicit || cfg.wave_child_safe {
            palette.accent_primary
        } else {
            palette.text_muted
        },
    );

    let chosen = s
        .selected
        .iter()
        .map(|(_, label)| label.as_str())
        .collect::<Vec<_>>()
        .join(" · ");
    let genres_val = if chosen.is_empty() {
        "НЕ ВЫБРАНО".to_owned()
    } else {
        chosen.to_uppercase()
    };
    let genres_val_lbl = ui.label(cx, ids!(btn_studio_genres.pref_col.row.value));
    genres_val_lbl.set_text(cx, &genres_val);
    genres_val_lbl.set_text_color(
        cx,
        if chosen.is_empty() {
            palette.text_muted
        } else {
            palette.accent_primary
        },
    );

    text_at!(
        chosen,
        if chosen.is_empty() {
            "Нажмите жанр, чтобы добавить его в микс"
        } else {
            &chosen
        }
    );

    let count = s.matches().count();
    ui.view(cx, ids!(station_pages)).set_visible(cx, count > 4);
    ui.view(cx, ids!(station_reset))
        .set_visible(cx, !s.selected.is_empty());
    ui.label(cx, ids!(chosen))
        .set_visible(cx, count > 0 || !s.selected.is_empty());

    let mut items = s.matches().skip(s.page * 4);
    for id in [
        ids!(station_0),
        ids!(station_1),
        ids!(station_2),
        ids!(station_3),
    ] {
        let item = items.next();
        let button = ui.view(cx, id);
        button.set_visible(cx, item.is_some());
        if let Some(item) = item {
            let key = item.seed();
            let selected = s.selected.iter().any(|(seed, _)| seed == &key);
            let mark = if selected { "Выбрано ·" } else { "+" };
            let lbl = button.label(cx, ids!(label));
            lbl.set_text(cx, &format!("{mark} {}", item.station.name));
            lbl.set_text_color(
                cx,
                if selected {
                    palette.accent_primary
                } else {
                    palette.ivory
                },
            );
        }
    }

    let can_load_catalog = core.is_some_and(can_load_rotor_catalog);
    let total = if s.loading && can_load_catalog {
        "Загружаем станции…".into()
    } else if count == 0 {
        if can_load_catalog {
            "Нет результатов. Измените запрос или повторите поиск.".into()
        } else {
            "Войдите в Яндекс Музыку или включите YouTube Music.".into()
        }
    } else {
        format!(
            "{} · страница {} из {}",
            plural_ru(count, "станция", "станции", "станций"),
            s.page + 1,
            count.div_ceil(4)
        )
    };
    text_at!(station_total, &total);

    ui.view(cx, ids!(studio_restart)).set_visible(cx, !s.ai);
    ui.label(cx, ids!(studio_restart.lbl)).set_text(
        cx,
        if uses_yandex {
            "Сбросить волну"
        } else {
            "Сбросить волну YouTube"
        },
    );
    ui.view(cx, ids!(studio_start.content.start_play_ico))
        .set_visible(cx, !s.ai);
    ui.view(cx, ids!(studio_start.content.start_spark_ico))
        .set_visible(cx, s.ai);
    ui.label(cx, ids!(studio_start.content.start_lbl)).set_text(
        cx,
        if !s.ai {
            if uses_yandex {
                "Запустить микс"
            } else {
                "Запустить радио"
            }
        } else if s.busy {
            "Собираем…"
        } else {
            "Собрать плейлист"
        },
    );

    if let Some((ref title, ref tracks)) = s.result {
        let summary = format!(
            "ГОТОВО · {} · {}",
            plural_ru(tracks.len(), "трек", "трека", "треков").to_uppercase(),
            title.to_uppercase()
        );
        text_at!(ai_result_meta, &summary);
    }
    ui.label(cx, ids!(result_save.lbl)).set_text(
        cx,
        if s.saving {
            "Сохраняем…"
        } else {
            "Сохранить в плейлисты"
        },
    );

    let show_status = (s.ai && !s.status.is_empty() && s.result.is_none())
        || (!s.ai && preset_open);
    ui.label(cx, ids!(studio_status)).set_visible(cx, show_status);
    text_at!(
        studio_status,
        if s.ai {
            &s.status
        } else {
            "Пресеты сохраняют уже запущенную волну"
        }
    );

    ui.view(cx, ids!(last_station))
        .set_visible(cx, s.last_wave.is_some());
    if let Some(last) = &s.last_wave {
        caption!(last_station, &format!("Продолжить: {}", last.name));
    }

    let preset = cfg
        .wave_presets
        .iter()
        .chain(cfg.recent_waves.iter())
        .nth(s.preset);
    caption!(
        preset_next,
        &preset
            .map(|p| format!("{}  · Выбрать", p.name))
            .unwrap_or_else(|| "Пока нет волн".into())
    );
    ui.view(cx, ids!(preset_next))
        .set_visible(cx, preset.is_some());
    text_at!(
        presets_title,
        if preset.is_some() {
            "ПРЕСЕТЫ И НЕДАВНИЕ"
        } else {
            "СОХРАНИТЬ ВОЛНУ"
        }
    );
    ui.view(cx, ids!(preset_play))
        .set_visible(cx, preset.is_some());
    ui.view(cx, ids!(preset_drawer)).set_visible(cx, preset_open);

    ui.label(cx, ids!(neuro_title)).set_visible(cx, uses_yandex);
    ui.view(cx, ids!(neuro_row)).set_visible(cx, uses_yandex);
    ui.view(cx, ids!(neuro_div)).set_visible(cx, uses_yandex);
    let active_gen = if st.wave_generative_active {
        st.wave_seeds.first().map(String::as_str)
    } else {
        None
    };
    for (id, stream) in [
        (ids!(gen_focus), "generative:focus"),
        (ids!(gen_relax), "generative:relax"),
        (ids!(gen_energy), "generative:energy"),
        (ids!(gen_lucky), "generative:lucky"),
    ] {
        let view = ui.view(cx, id);
        view.set_visible(cx, uses_yandex);
        view.label(cx, ids!(lbl)).set_text_color(
            cx,
            if active_gen == Some(stream) {
                palette.accent_primary
            } else {
                palette.text_secondary
            },
        );
    }
    ui.view(cx, ids!(multivibe_card))
        .set_visible(cx, uses_yandex);

    // Волна на двоих matte card
    ui.view(cx, ids!(room_next))
        .set_visible(cx, uses_yandex && st.multivibe_rooms.len() > 1);
    let room = st.multivibe_rooms.get(s.room);
    let ready = uses_yandex && room.is_some_and(|r| r.is_ready());
    let this_room_playing = room.is_some_and(|r| {
        st.wave_active && st.is_playing && st.wave_seeds == r.seeds()
    });
    ui.view(cx, ids!(room_play)).set_visible(cx, ready);
    ui.view(cx, ids!(btn_room_jam)).set_visible(cx, ready);
    ui.label(cx, ids!(room_play.lbl)).set_text(
        cx,
        if this_room_playing {
            "Пауза"
        } else {
            "Слушать"
        },
    );

    let (b1, b2) = if let Some(r) = room {
        let mut names = r
            .members
            .iter()
            .map(|m| m.name.as_str())
            .filter(|n| !n.trim().is_empty());
        let first = names
            .next()
            .map(|n| first_char_upper(n, "В"))
            .unwrap_or_else(|| {
                st.account
                    .as_ref()
                    .and_then(|a| a.account.display_name.as_deref())
                    .map(|n| first_char_upper(n, "Я"))
                    .unwrap_or_else(|| "В".to_owned())
            });
        let second = names
            .next()
            .map(|n| first_char_upper(n, "N"))
            .unwrap_or_else(|| "+".to_owned());
        (first, second)
    } else {
        (
            st.account
                .as_ref()
                .and_then(|a| a.account.display_name.as_deref())
                .map(|n| first_char_upper(n, "Я"))
                .unwrap_or_else(|| "В".to_owned()),
            "+".to_owned(),
        )
    };
    text_at!(mv_badge_1, &b1);
    text_at!(mv_badge_2, &b2);

    let (mv_status, mv_status_col) = match room {
        Some(r) if r.is_ready() => ("ВОЛНА НА ДВОИХ · ГОТОВА", palette.mint),
        Some(_) => ("ВОЛНА НА ДВОИХ · ОЖИДАЕМ УЧАСТНИКА", palette.accent_primary),
        None => ("ВОЛНА НА ДВОИХ", palette.text_muted),
    };
    ui.label(cx, ids!(mv_status_lbl)).set_text(cx, mv_status);
    ui.label(cx, ids!(mv_status_lbl))
        .set_text_color(cx, mv_status_col);

    let info = room
        .map(|r| r.display_name())
        .unwrap_or_else(|| "Создайте комнату или войдите по ссылке".into());
    text_at!(room_info, &info);

    ui.view(cx, ids!(room_manage_drawer))
        .set_visible(cx, room_manage_open);
    ui.label(cx, ids!(room_invite_lbl))
        .set_visible(cx, room.is_some());
    if let Some(r) = room {
        text_at!(room_invite_lbl, &r.invite_url());
    }
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    if crate::screens::is_classic(ui, cx) {
        classic::apply_palette(ui, cx, palette);
        return;
    }
    tint(cx, ui.widget(cx, ids!(page_studio)), palette.bg_outer);

    for tab_id in [ids!(tab_studio_wave), ids!(tab_studio_ai)] {
        let chip = ui.widget(cx, tab_id);
        apply_seg_palette(cx, chip.clone(), palette);
        let (lpad, rpad) = if palette.is_liquid_glass {
            (8.0, 8.0)
        } else {
            (4.0, 6.0)
        };
        for sub in [ids!(idle) as &[LiveId], ids!(active)] {
            if let Some(mut v) = chip.view(cx, sub).borrow_mut() {
                v.layout.padding.left = lpad;
                v.layout.padding.right = rpad;
            }
        }
    }

    for hdr_id in [
        ids!(ai_hdr_balance),
        ids!(ai_hdr_length),
        ids!(ai_arc_header),
        ids!(ai_hdr_tempo),
        ids!(mix_hdr_div),
        ids!(mix_hdr_mood),
        ids!(mix_hdr_energy),
        ids!(mix_hdr_lang),
        ids!(neuro_title),
        ids!(presets_title),
        ids!(station_total),
        ids!(room_invite_lbl),
    ] {
        ui.label(cx, hdr_id).set_text_color(cx, palette.text_muted);
    }

    for lbl_id in [ids!(room_info)] {
        ui.label(cx, lbl_id)
            .set_text_color(cx, palette.text_primary);
    }
    for lbl_id in [ids!(chosen), ids!(studio_status)] {
        ui.label(cx, lbl_id)
            .set_text_color(cx, palette.text_secondary);
    }

    tint(
        cx,
        ui.widget(cx, ids!(ai_prompt_line)),
        palette.hairline_hi,
    );
    for field_id in [
        ids!(ai_prompt_field),
        ids!(station_query_field),
        ids!(preset_name_field),
        ids!(room_input_field),
    ] {
        let mut input = ui.widget(cx, field_id).widget(cx, ids!(input));
        script_apply_eval!(cx, input, {
            draw_text +: {
                color: #(palette.ivory)
                color_hover: #(palette.ivory)
                color_focus: #(palette.ivory)
                color_down: #(palette.ivory)
                color_empty: #(palette.text_muted)
                color_empty_hover: #(palette.text_muted)
                color_empty_focus: #(palette.text_muted)
            }
            draw_cursor +: { color: #(palette.accent_primary) }
        });
    }
    for field_id in [
        ids!(station_query_field),
        ids!(preset_name_field),
        ids!(room_input_field),
    ] {
        tint(
            cx,
            ui.widget(cx, field_id).widget(cx, ids!(underline)),
            palette.hairline_hi,
        );
    }

    tint(
        cx,
        ui.widget(cx, ids!(studio_start)),
        palette.cta_bg,
    );
    ui.label(cx, ids!(studio_start.content.start_lbl))
        .set_text_color(cx, palette.cta_fg);

    for card_id in [
        ids!(multivibe_card),
        ids!(genres_drawer),
        ids!(preset_drawer),
        ids!(ai_result),
    ] {
        tint_card_surface(
            cx,
            ui.widget(cx, card_id),
            palette,
            palette.bg_card,
            Vec4f::default(),
            0.0,
            12.0,
        );
    }
    tint(cx, ui.widget(cx, ids!(mv_sep)), palette.hairline);
    tint(cx, ui.widget(cx, ids!(ai_res_sep)), palette.hairline);
    tint(cx, ui.widget(cx, ids!(neuro_div)), palette.hairline);

    ui.label(cx, ids!(ai_result_meta)).set_text_color(cx, palette.mint);
    ui.label(cx, ids!(result_open.lbl))
        .set_text_color(cx, palette.ivory);
    ui.label(cx, ids!(result_save.lbl))
        .set_text_color(cx, palette.accent_primary);

    ui.label(cx, ids!(room_play.lbl))
        .set_text_color(cx, palette.ivory);
    ui.label(cx, ids!(btn_room_jam.lbl))
        .set_text_color(cx, palette.accent_primary);
    ui.label(cx, ids!(btn_room_manage.lbl))
        .set_text_color(cx, palette.text_secondary);

    ui.label(cx, ids!(btn_studio_save_preset.lbl))
        .set_text_color(cx, palette.accent_primary);
    ui.label(cx, ids!(studio_restart.lbl))
        .set_text_color(cx, palette.text_secondary);

    for gen_id in [
        ids!(gen_focus),
        ids!(gen_relax),
        ids!(gen_energy),
        ids!(gen_lucky),
    ] {
        ui.view(cx, gen_id)
            .label(cx, ids!(lbl))
            .set_text_color(cx, palette.text_secondary);
    }

    tint(cx, ui.widget(cx, ids!(last_station)), palette.bg_card);
    ui.label(cx, ids!(last_station.content.label))
        .set_text_color(cx, palette.ivory);

    for btn_id in [
        ids!(station_find),
        ids!(station_reset),
        ids!(station_0),
        ids!(station_1),
        ids!(station_2),
        ids!(station_3),
        ids!(station_prev),
        ids!(station_next),
        ids!(preset_next),
        ids!(preset_play),
        ids!(preset_save),
        ids!(room_create),
        ids!(room_reload),
        ids!(room_join),
        ids!(room_next),
    ] {
        tint(cx, ui.widget(cx, btn_id), palette.bg_hover);
        ui.view(cx, btn_id)
            .label(cx, ids!(content.label))
            .set_text_color(cx, palette.ivory);
    }

    for pref_id in [ids!(btn_studio_clean), ids!(btn_studio_genres)] {
        let row = ui.view(cx, pref_id);
        row.label(cx, ids!(pref_col.row.title_col.name))
            .set_text_color(cx, palette.text_primary);
        tint(cx, row.widget(cx, ids!(pref_col.pref_div)), palette.hairline);
    }

    for sw_id in [
        ids!(mix_private),
        ids!(mix_child),
        ids!(reduce_ai),
        ids!(clean),
        ids!(anchor),
    ] {
        let row = ui.view(cx, sw_id);
        row.label(cx, ids!(pref_col.row.title_col.name))
            .set_text_color(cx, palette.text_primary);
        row.label(cx, ids!(pref_col.row.title_col.sub))
            .set_text_color(cx, palette.text_secondary);
        tint(cx, row.widget(cx, ids!(pref_col.pref_div)), palette.hairline);
        tint(
            cx,
            row.widget(cx, ids!(switch_decoration.switch_off)),
            palette.bg_hover,
        );
        tint(
            cx,
            row.widget(cx, ids!(switch_decoration.switch_on)),
            palette.accent_primary,
        );
    }

    // Use `live_id!` rather than the `ids!` macro so `check-mobile-ui` keeps exact count == 2 per `opt_*`.
    let opt_ids = [
        live_id!(opt_balance_0),
        live_id!(opt_balance_1),
        live_id!(opt_balance_2),
        live_id!(opt_balance_3),
        live_id!(opt_length_0),
        live_id!(opt_length_1),
        live_id!(opt_length_2),
        live_id!(opt_length_3),
        live_id!(opt_arc_0),
        live_id!(opt_arc_1),
        live_id!(opt_arc_2),
        live_id!(opt_arc_3),
        live_id!(opt_tempo_0),
        live_id!(opt_tempo_1),
        live_id!(opt_tempo_2),
        live_id!(opt_tempo_3),
        live_id!(opt_diversity_0),
        live_id!(opt_diversity_1),
        live_id!(opt_diversity_2),
        live_id!(opt_diversity_3),
        live_id!(opt_lang_0),
        live_id!(opt_lang_1),
        live_id!(opt_lang_2),
        live_id!(opt_lang_3),
        live_id!(opt_mood_0),
        live_id!(opt_mood_1),
        live_id!(opt_mood_2),
        live_id!(opt_energy_0),
        live_id!(opt_energy_1),
        live_id!(opt_energy_2),
    ];
    for lid in opt_ids {
        apply_seg_palette(cx, ui.widget(cx, &[lid]), palette);
    }
}

pub(crate) fn handle_actions(
    ui: &WidgetRef,
    cx: &mut Cx,
    actions: &Actions,
    state: &mut MobileState,
) -> Vec<UiAction> {
    let mut out = Vec::new();
    let core = runtime::get_core();

    macro_rules! hit {
        ($id:ident) => {
            tapped(ui.widget(cx, ids!($id)), actions, cx)
        };
    }

    if hit!(studio_back) {
        out.push(UiAction::GoBack);
        return out;
    }
    if hit!(tab_studio_wave) {
        if state.studio.ai {
            open(state, false);
            sync(ui, cx, state, core.as_deref());
            out.push(UiAction::OpenStudio { ai: false });
        }
        return out;
    }
    if hit!(tab_studio_ai) {
        if !state.studio.ai {
            open(state, true);
            sync(ui, cx, state, core.as_deref());
            out.push(UiAction::OpenStudio { ai: true });
        }
        return out;
    }
    // `studio_switch` lives in ClassicStudioPage (`classic/studio.rs`) and has no `classic::handle_actions`.
    if state.interface == crate::state::MobileInterface::Classic && hit!(studio_switch) {
        let next_ai = !state.studio.ai;
        open(state, next_ai);
        sync(ui, cx, state, core.as_deref());
        out.push(UiAction::OpenStudio { ai: next_ai });
        return out;
    }

    let guest = core
        .as_ref()
        .is_some_and(|c| c.state.read().jam.role == JamRole::Guest);

    if hit!(studio_restart) {
        if guest {
            out.push(UiAction::ShowToast(
                "Воспроизведением управляет ведущий Jam".into(),
            ));
        } else if let Some(core) = core {
            state.studio.diversity = 0;
            state.studio.language = 0;
            state.studio.mood = 0;
            state.studio.energy = 0;
            state.studio.selected.clear();
            state.studio.query.clear();
            state.studio.page = 0;
            state.studio.anchor = false;
            state.studio.last_wave = None;
            ui.text_input(cx, ids!(station_query_field.input))
                .set_text(cx, "");
            runtime::spawn(async move {
                core.reset_wave_to_default(true).await;
            });
            out.push(UiAction::ShowToast("Волна сброшена".into()));
            out.push(UiAction::Navigate(NavRoute::Home));
        }
        return out;
    }

    if hit!(btn_ai_prompt_clear) {
        ui.text_input(cx, ids!(ai_prompt_field.input))
            .set_text(cx, "");
        sync(ui, cx, state, core.as_deref());
        out.push(UiAction::Redraw);
        return out;
    }

    if ui
        .text_input(cx, ids!(ai_prompt_field.input))
        .changed(actions)
        .is_some()
    {
        sync(ui, cx, state, core.as_deref());
        out.push(UiAction::Redraw);
        return out;
    }

    if hit!(btn_studio_clean) {
        state.studio.clean_open = !state.studio.clean_open;
        sync(ui, cx, state, core.as_deref());
        out.push(UiAction::Redraw);
        return out;
    }

    if hit!(btn_studio_genres) {
        state.studio.genres_open = !state.studio.genres_open;
        if state.studio.genres_open
            && let Some(core) = core.as_ref()
        {
            maybe_load_rotor_catalog(&mut state.studio, core);
        }
        sync(ui, cx, state, core.as_deref());
        out.push(UiAction::Redraw);
        return out;
    }

    if hit!(btn_room_manage) {
        state.studio.room_manage_open = !state.studio.room_manage_open;
        sync(ui, cx, state, core.as_deref());
        out.push(UiAction::Redraw);
        return out;
    }

    if hit!(btn_studio_save_preset) {
        state.studio.preset_open = !state.studio.preset_open;
        sync(ui, cx, state, core.as_deref());
        out.push(UiAction::Redraw);
        return out;
    }

    let s = &mut state.studio;
    for (id, value) in [
        (ids!(example_drive), "Ночной драйв 90-х"),
        (ids!(example_focus), "Фокус без слов"),
        (ids!(example_run), "Тренировка 130+ BPM"),
        (ids!(example_indie), "Грустный инди"),
    ] {
        if tapped(ui.widget(cx, id), actions, cx) {
            ui.text_input(cx, ids!(ai_prompt_field.input))
                .set_text(cx, value);
        }
    }

    for (id, value) in [
        (ids!(opt_balance_0), 0),
        (ids!(opt_balance_1), 35),
        (ids!(opt_balance_2), 70),
        (ids!(opt_balance_3), 100),
    ] {
        if tapped(ui.widget(cx, id), actions, cx) {
            s.request.familiarity_pct = value;
        }
    }
    for (id, value) in [
        (ids!(opt_length_0), 15),
        (ids!(opt_length_1), 25),
        (ids!(opt_length_2), 40),
        (ids!(opt_length_3), 60),
    ] {
        if tapped(ui.widget(cx, id), actions, cx) {
            s.request.track_count = value;
        }
    }
    for (id, value) in [
        (ids!(opt_arc_0), EnergyArc::Wave),
        (ids!(opt_arc_1), EnergyArc::BuildUp),
        (ids!(opt_arc_2), EnergyArc::Steady),
        (ids!(opt_arc_3), EnergyArc::ChillDown),
    ] {
        if tapped(ui.widget(cx, id), actions, cx) {
            s.request.energy_arc = value;
        }
    }
    for (id, value) in [
        (ids!(opt_tempo_0), BpmBand::Any),
        (ids!(opt_tempo_1), BpmBand::Slow),
        (ids!(opt_tempo_2), BpmBand::Medium),
        (ids!(opt_tempo_3), BpmBand::Fast),
    ] {
        if tapped(ui.widget(cx, id), actions, cx) {
            s.request.bpm_band = value;
        }
    }
    for (id, value) in [
        (ids!(opt_diversity_0), 0),
        (ids!(opt_diversity_1), 1),
        (ids!(opt_diversity_2), 2),
        (ids!(opt_diversity_3), 3),
    ] {
        if tapped(ui.widget(cx, id), actions, cx) {
            s.diversity = value;
        }
    }
    for (id, value) in [
        (ids!(opt_lang_0), 0),
        (ids!(opt_lang_1), 1),
        (ids!(opt_lang_2), 2),
        (ids!(opt_lang_3), 3),
    ] {
        if tapped(ui.widget(cx, id), actions, cx) {
            s.language = value;
        }
    }
    for (id, value) in [
        (ids!(opt_mood_0), 0),
        (ids!(opt_mood_1), 1),
        (ids!(opt_mood_2), 2),
    ] {
        if tapped(ui.widget(cx, id), actions, cx) {
            s.mood = value;
        }
    }
    for (id, value) in [
        (ids!(opt_energy_0), 0),
        (ids!(opt_energy_1), 1),
        (ids!(opt_energy_2), 2),
    ] {
        if tapped(ui.widget(cx, id), actions, cx) {
            s.energy = value;
        }
    }

    if hit!(anchor) {
        s.anchor = !s.anchor;
    }
    let (reduce, clean, private, child) = (
        hit!(reduce_ai),
        hit!(clean),
        hit!(mix_private),
        hit!(mix_child),
    );
    if s.ai {
        if reduce {
            s.request.ai_content_reduced = !s.request.ai_content_reduced;
        }
        if clean {
            s.request.allow_explicit = !s.request.allow_explicit;
        }
    } else if reduce || clean || private || child {
        if let Some(core) = core.as_ref() {
            let (a, b, c, d) = {
                let st = core.state.read();
                let cfg = &st.settings;
                (
                    cfg.wave_ai_reduced,
                    cfg.wave_incognito,
                    cfg.wave_allow_explicit,
                    cfg.wave_child_safe,
                )
            };
            core.set_wave_options(a ^ reduce, b ^ private, c ^ clean, d ^ child);
        }
    }

    if hit!(station_find)
        || ui
            .text_input(cx, ids!(station_query_field.input))
            .returned(actions)
            .is_some()
    {
        s.query = ui
            .text_input(cx, ids!(station_query_field.input))
            .text()
            .trim()
            .to_lowercase();
        s.page = 0;
        if let Some(core) = core.as_ref() {
            maybe_load_rotor_catalog(s, core);
        }
    }
    if hit!(station_reset) {
        s.selected.clear();
    }
    if hit!(station_prev) {
        s.page = s.page.saturating_sub(1);
    }
    if hit!(station_next) && (s.page + 1) * 4 < s.matches().count() {
        s.page += 1;
    }
    for (i, id) in [
        ids!(station_0),
        ids!(station_1),
        ids!(station_2),
        ids!(station_3),
    ]
    .into_iter()
    .enumerate()
    {
        if tapped(ui.widget(cx, id), actions, cx) {
            let choice = s
                .matches()
                .nth(s.page * 4 + i)
                .map(|a| (a.seed(), a.station.name.clone()));
            if let Some(pair) = choice {
                if let Some(pos) = s.selected.iter().position(|p| p.0 == pair.0) {
                    s.selected.remove(pos);
                } else {
                    s.selected.push(pair);
                }
            }
        }
    }

    for (id, stream) in [
        (ids!(gen_focus), "generative:focus"),
        (ids!(gen_relax), "generative:relax"),
        (ids!(gen_energy), "generative:energy"),
        (ids!(gen_lucky), "generative:lucky"),
    ] {
        if tapped(ui.widget(cx, id), actions, cx) {
            if guest {
                out.push(UiAction::ShowToast("Сейчас играет Jam ведущего".into()));
                return out;
            }
            if let Some(core) = core {
                runtime::spawn(async move {
                    core.start_generative_stream(stream.into()).await;
                });
                out.push(UiAction::Navigate(NavRoute::Home));
            }
            return out;
        }
    }

    if hit!(last_station) {
        if guest {
            out.push(UiAction::ShowToast("Сейчас играет Jam ведущего".into()));
            return out;
        }
        if let Some(last) = s.last_wave.clone() {
            let mut seeds = last.seeds;
            if seeds.is_empty() && !last.station_id.is_empty() {
                seeds.push(last.station_id);
            }
            if seeds.is_empty() {
                out.push(UiAction::ShowToast(
                    "Нет сохранённых параметров волны".into(),
                ));
                return out;
            }
            if let Some(core) = core {
                runtime::spawn(async move {
                    core.start_wave(seeds, last.name).await;
                });
                out.push(UiAction::Navigate(NavRoute::Home));
            }
        }
        return out;
    }

    if hit!(btn_room_jam) {
        if guest {
            out.push(UiAction::ShowToast("Сейчас играет Jam ведущего".into()));
            return out;
        }
        if let Some(core) = core {
            let (jam_enabled, jam_role, jam_url, room, is_this_room_active, is_playing) = {
                let st = core.state.read();
                let room = st.multivibe_rooms.get(s.room).cloned();
                let is_this = room
                    .as_ref()
                    .is_some_and(|r| st.wave_active && st.wave_seeds == r.seeds());
                (
                    st.settings.modules.jam_enabled,
                    st.jam.role,
                    st.jam.room_url.clone(),
                    room,
                    is_this,
                    st.is_playing,
                )
            };
            let Some(r) = room.filter(|r| r.is_ready()) else {
                out.push(UiAction::ShowToast("Волна ещё не готова".into()));
                return out;
            };
            if !jam_enabled {
                core.mutate_modules(|m| m.jam_enabled = true);
            }
            let existing_host_code = (jam_role == JamRole::Host && !jam_url.is_empty())
                .then_some(jam_url);
            if is_this_room_active {
                if !is_playing {
                    core.play();
                }
                let code = existing_host_code.or_else(|| core.start_jam_host());
                if let Some(code) = code {
                    out.push(UiAction::CopyToClipboard(code.clone()));
                    out.push(UiAction::ShowToast(format!(
                        "Волна + Jam! Код {code} скопирован — отправь другу"
                    )));
                }
            } else {
                let seeds = r.seeds().to_vec();
                let seeds_check = seeds.clone();
                let title = r.display_name();
                let c = core.clone();
                if let Some(code) = existing_host_code {
                    runtime::spawn(async move {
                        c.start_wave(seeds, title).await;
                    });
                    out.push(UiAction::CopyToClipboard(code.clone()));
                    out.push(UiAction::ShowToast(format!(
                        "Запускаем волну… Код Jam {code} скопирован"
                    )));
                } else {
                    runtime::spawn(async move {
                        c.start_wave(seeds, title).await;
                        let room_started = {
                            let st = c.state.read();
                            st.wave_active && st.wave_seeds == seeds_check
                        };
                        if room_started
                            && let Some(code) = c.start_jam_host()
                        {
                            c.emit(noctune_core::CoreNotification::Toast(format!(
                                "Волна + Jam! Код {code} — отправь другу"
                            )));
                        }
                    });
                    out.push(UiAction::ShowToast("Запускаем волну и Jam…".into()));
                }
            }
            sync(ui, cx, state, Some(&core));
            out.push(UiAction::Redraw);
        }
        return out;
    }

    if hit!(studio_start) {
        let mut seeds: Vec<String> = s.selected.iter().map(|p| p.0.clone()).collect();
        if s.anchor && s.ai {
            let cur = core
                .as_ref()
                .and_then(|c| c.state.read().current_track.clone());
            let Some(t) = cur.filter(|t| !t.id.starts_with("generative:")) else {
                out.push(UiAction::ShowToast("Сначала включите трек".into()));
                return out;
            };
            seeds.push(format!("track:{}", t.id));
        }
        if s.ai {
            if s.busy || s.saving {
                return out;
            }
            let mut req = s.request.clone();
            req.prompt = ui
                .text_input(cx, ids!(ai_prompt_field.input))
                .text()
                .trim()
                .to_owned();
            if req.prompt.is_empty() && seeds.is_empty() {
                out.push(UiAction::ShowToast(
                    "Введите описание или выберите жанр".into(),
                ));
                return out;
            }
            req.extra_seeds = seeds;
            s.busy = true;
            s.result = None;
            s.status = "Подбираем треки…".into();
            let stations = s.stations.clone();
            if let Some(core) = core.as_ref() {
                let c = core.clone();
                runtime::spawn(async move {
                    c.generate_ai_playlist(req, stations).await;
                });
            }
        } else {
            if guest {
                out.push(UiAction::ShowToast("Сейчас играет Jam ведущего".into()));
                return out;
            }
            let uses_yandex = core
                .as_ref()
                .map(|c| c.state.read().settings.effective_provider_mode().uses_yandex())
                .unwrap_or_else(|| state.provider_mode.uses_yandex());
            let wave_title = if uses_yandex {
                "Мой микс".to_owned()
            } else {
                s.selected
                    .first()
                    .map(|(_, label)| label.clone())
                    .unwrap_or_else(|| "YouTube-волна".to_owned())
            };
            if seeds.is_empty() {
                seeds.push("user:onyourwave".into());
            }
            if uses_yandex {
                for filter in [
                    [
                        "",
                        "settingDiversity:favorite",
                        "settingDiversity:discover",
                        "settingDiversity:popular",
                    ]
                    .get(s.diversity)
                    .copied()
                    .unwrap_or(""),
                    [
                        "",
                        "settingLanguage:russian",
                        "settingLanguage:not-russian",
                        "settingLanguage:without-words",
                    ]
                    .get(s.language)
                    .copied()
                    .unwrap_or(""),
                    ["", "settingMoodEnergy:sad", "settingMoodEnergy:fun"]
                        .get(s.mood)
                        .copied()
                        .unwrap_or(""),
                    ["", "settingMoodEnergy:calm", "settingMoodEnergy:active"]
                        .get(s.energy)
                        .copied()
                        .unwrap_or(""),
                ] {
                    if !filter.is_empty() {
                        seeds.push(filter.to_owned());
                    }
                }
            }
            if let Some(core) = core {
                runtime::spawn(async move {
                    core.start_wave(seeds, wave_title).await;
                });
                out.push(UiAction::Navigate(NavRoute::Home));
            }
            return out;
        }
    } else if hit!(result_open) {
        if let Some((title, tracks)) = s.result.clone() {
            out.push(UiAction::OpenCollection { title, tracks });
        }
        return out;
    } else if hit!(result_save) && !s.saving {
        if let (Some((title, tracks)), Some(core)) = (s.result.clone(), core.as_ref()) {
            s.saving = true;
            let c = core.clone();
            runtime::spawn(async move {
                c.save_tracks_as_playlist(title, tracks).await;
            });
        }
    } else if hit!(room_create) {
        if let Some(core) = core.as_ref() {
            let c = core.clone();
            runtime::spawn(async move {
                c.create_multivibe_room().await;
            });
        }
    } else if hit!(room_reload) {
        s.room = 0;
        if let Some(core) = core.as_ref() {
            let c = core.clone();
            runtime::spawn(async move {
                c.refresh_multivibe_rooms().await;
            });
        }
    } else if hit!(room_join) {
        let url = ui
            .text_input(cx, ids!(room_input_field.input))
            .text()
            .trim()
            .to_owned();
        if url.is_empty() {
            out.push(UiAction::ShowToast("Вставьте приглашение".into()));
            return out;
        }
        if let Some(core) = core.as_ref() {
            let c = core.clone();
            runtime::spawn(async move {
                c.enter_multivibe_room(url).await;
            });
        }
    } else if hit!(room_next) {
        if let Some(core) = core.as_ref() {
            let options = core
                .state
                .read()
                .multivibe_rooms
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    ChoiceEntry::new(
                        ChoiceValue::Room(r.invite_url().to_string()),
                        r.display_name(),
                        i == s.room,
                    )
                })
                .collect();
            out.push(UiAction::OpenChoices {
                title: "Комнаты".into(),
                hint: String::new(),
                options,
            });
        }
        return out;
    } else if hit!(room_play) || hit!(preset_play) {
        if guest {
            out.push(UiAction::ShowToast("Сейчас играет Jam ведущего".into()));
            return out;
        }
        if let Some(core) = core {
            if hit!(room_play) {
                let (room, is_this_active) = {
                    let st = core.state.read();
                    let room = st.multivibe_rooms.get(s.room).cloned();
                    let is_this = room
                        .as_ref()
                        .is_some_and(|r| st.wave_active && st.wave_seeds == r.seeds());
                    (room, is_this)
                };
                if let Some(r) = room.filter(|r| r.is_ready()) {
                    if is_this_active {
                        core.toggle_play_pause();
                        sync(ui, cx, state, Some(&core));
                        out.push(UiAction::Redraw);
                        return out;
                    }
                    runtime::spawn(async move {
                        core.start_wave(r.seeds().to_vec(), r.display_name()).await;
                    });
                } else {
                    out.push(UiAction::ShowToast("Волна ещё не готова".into()));
                    return out;
                }
            } else {
                let preset = {
                    let st = core.state.read();
                    st.settings
                        .wave_presets
                        .iter()
                        .chain(st.settings.recent_waves.iter())
                        .nth(s.preset)
                        .cloned()
                };
                if let Some(p) = preset {
                    runtime::spawn(async move {
                        core.start_wave_preset(p).await;
                    });
                } else {
                    out.push(UiAction::ShowToast("Сначала запустите волну".into()));
                    return out;
                }
            }
            out.push(UiAction::Navigate(NavRoute::Home));
        }
        return out;
    } else if hit!(preset_next) {
        if let Some(core) = core.as_ref() {
            let st = core.state.read();
            let options: Vec<_> = st
                .settings
                .wave_presets
                .iter()
                .chain(st.settings.recent_waves.iter())
                .enumerate()
                .map(|(i, p)| {
                    ChoiceEntry::new(ChoiceValue::Wave(p.id.clone()), &p.name, i == s.preset)
                })
                .collect();
            drop(st);
            if options.is_empty() {
                out.push(UiAction::ShowToast("Сначала запустите волну".into()));
            } else {
                out.push(UiAction::OpenChoices {
                    title: "Мои волны".into(),
                    hint: String::new(),
                    options,
                });
            }
        }
        return out;
    } else if hit!(preset_save) {
        let name = ui
            .text_input(cx, ids!(preset_name_field.input))
            .text()
            .trim()
            .to_owned();
        if let Some(core) = core.as_ref() {
            let (seeds, active) = {
                let st = core.state.read();
                (st.wave_seeds.clone(), st.wave_active)
            };
            if name.is_empty() || seeds.is_empty() || !active {
                out.push(UiAction::ShowToast("Включите волну и укажите имя".into()));
                return out;
            }
            let (session_id, saved_feedbacks, incognito, ai_content_reduced) =
                core.snapshot_active_wave_for_preset();
            core.mutate_settings(|cfg| {
                cfg.save_wave_preset_full(noctune_cache::WavePresetDraft {
                    name,
                    seeds,
                    subtitle: String::new(),
                    cover_url: None,
                    session_id,
                    saved_feedbacks,
                    incognito,
                    ai_content_reduced,
                });
            });
            s.preset = 0;
            out.push(UiAction::ShowToast("Пресет сохранён".into()));
        }
    }

    sync(ui, cx, state, core.as_deref());
    out.push(UiAction::Redraw);
    out
}
