use super::*;
use crate::widgets::tint_with_border;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.ClassicStudioPage = ScrollYView{
        visible: false width: Fill height: Fill flow: Down
        View{
            width: Fill height: Fit flow: Down spacing: 14
            padding: Inset{left: 16 right: 16 top: 12 bottom: 30}
            View{
                width: Fill height: Fit flow: Right spacing: 6
                studio_back := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "Назад" }
                studio_switch := ClassicVioletBtn{ width: Fill height: 48 content.label.text: "Сменить режим" }
            }
            studio_title := Label{
                width: Fill padding: 0 text: "Микшер волны"
                max_lines: 4 text_overflow: Ellipsis
                draw_text.color: #xf5f5f7
                draw_text.text_style: theme.font_bold{font_size: 19.5}
            }
            studio_hint := Label{
                width: Fill padding: 0 max_lines: 2
                text: "Повторное нажатие на жанр снимает выбор."
                draw_text.color: #x8e8e9a
                draw_text.text_style: theme.font_regular{font_size: 9.75}
            }
            ai_options := View{
                width: Fill height: Fit flow: Down spacing: 10
                ai_prompt_field := ClassicTextField{
                    input.empty_text: "Настроение, жанр или BPM"
                }
                View{
                    width: Fill height: Fit flow: Right spacing: 6
                    example_drive := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "Драйв 90-х" }
                    example_focus := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "Без слов" }
                }
                View{
                    width: Fill height: Fit flow: Right spacing: 6
                    example_run := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "Спорт 130+" }
                    example_indie := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "Инди" }
                }
                ai_hdr_balance := Label{
                    padding: 0 text: "Доля своей музыки"
                    draw_text.color: #xc3bfca
                    draw_text.text_style: theme.font_bold{font_size: 10.5}
                }
                View{
                    width: Fill height: 48 flow: Right spacing: 4
                    opt_balance_0 := ClassicSegBtn{ height: 48 idle.lbl.text: "Новая" active.lbl.text: "Новая" }
                    opt_balance_1 := ClassicSegBtn{ height: 48 idle.lbl.text: "35%" active.lbl.text: "35%" }
                    opt_balance_2 := ClassicSegBtn{ height: 48 idle.lbl.text: "70%" active.lbl.text: "70%" }
                    opt_balance_3 := ClassicSegBtn{ height: 48 idle.lbl.text: "100%" active.lbl.text: "100%" }
                }
                ai_hdr_length := Label{
                    padding: 0 text: "Количество треков"
                    draw_text.color: #xc3bfca
                    draw_text.text_style: theme.font_bold{font_size: 10.5}
                }
                View{
                    width: Fill height: 48 flow: Right spacing: 4
                    opt_length_0 := ClassicSegBtn{ height: 48 idle.lbl.text: "15" active.lbl.text: "15" }
                    opt_length_1 := ClassicSegBtn{ height: 48 idle.lbl.text: "25" active.lbl.text: "25" }
                    opt_length_2 := ClassicSegBtn{ height: 48 idle.lbl.text: "40" active.lbl.text: "40" }
                    opt_length_3 := ClassicSegBtn{ height: 48 idle.lbl.text: "60" active.lbl.text: "60" }
                }
                ai_hdr_arc := Label{
                    padding: 0 text: "Динамика"
                    draw_text.color: #xc3bfca
                    draw_text.text_style: theme.font_bold{font_size: 10.5}
                }
                View{
                    width: Fill height: 48 flow: Right spacing: 4
                    opt_arc_0 := ClassicSegBtn{ height: 48 idle.lbl.text: "Волна" active.lbl.text: "Волна" }
                    opt_arc_1 := ClassicSegBtn{ height: 48 idle.lbl.text: "Разгон" active.lbl.text: "Разгон" }
                }
                View{
                    width: Fill height: 48 flow: Right spacing: 4
                    opt_arc_2 := ClassicSegBtn{ height: 48 idle.lbl.text: "Ровно" active.lbl.text: "Ровно" }
                    opt_arc_3 := ClassicSegBtn{ height: 48 idle.lbl.text: "Спад" active.lbl.text: "Спад" }
                }
                ai_hdr_tempo := Label{
                    padding: 0 text: "Темп · BPM"
                    draw_text.color: #xc3bfca
                    draw_text.text_style: theme.font_bold{font_size: 10.5}
                }
                View{
                    width: Fill height: 48 flow: Right spacing: 4
                    opt_tempo_0 := ClassicSegBtn{ height: 48 idle.lbl.text: "Любой" active.lbl.text: "Любой" }
                    opt_tempo_1 := ClassicSegBtn{ height: 48 idle.lbl.text: "<105" active.lbl.text: "<105" }
                }
                View{
                    width: Fill height: 48 flow: Right spacing: 4
                    opt_tempo_2 := ClassicSegBtn{ height: 48 idle.lbl.text: "105–130" active.lbl.text: "105–130" }
                    opt_tempo_3 := ClassicSegBtn{ height: 48 idle.lbl.text: "130+" active.lbl.text: "130+" }
                }
            }
            mix_options := View{
                width: Fill height: Fit flow: Down spacing: 10
                mix_hdr_div := Label{
                    padding: 0 text: "Характер"
                    draw_text.color: #xc3bfca
                    draw_text.text_style: theme.font_bold{font_size: 10.5}
                }
                View{
                    width: Fill height: 48 flow: Right spacing: 4
                    opt_diversity_0 := ClassicSegBtn{ height: 48 idle.lbl.text: "Любой" active.lbl.text: "Любой" }
                    opt_diversity_1 := ClassicSegBtn{ height: 48 idle.lbl.text: "Любимое" active.lbl.text: "Любимое" }
                }
                View{
                    width: Fill height: 48 flow: Right spacing: 4
                    opt_diversity_2 := ClassicSegBtn{ height: 48 idle.lbl.text: "Новое" active.lbl.text: "Новое" }
                    opt_diversity_3 := ClassicSegBtn{ height: 48 idle.lbl.text: "Хиты" active.lbl.text: "Хиты" }
                }
                mix_hdr_lang := Label{
                    padding: 0 text: "Язык"
                    draw_text.color: #xc3bfca
                    draw_text.text_style: theme.font_bold{font_size: 10.5}
                }
                View{
                    width: Fill height: 48 flow: Right spacing: 4
                    opt_lang_0 := ClassicSegBtn{ height: 48 idle.lbl.text: "Любой" active.lbl.text: "Любой" }
                    opt_lang_1 := ClassicSegBtn{ height: 48 idle.lbl.text: "Русский" active.lbl.text: "Русский" }
                }
                View{
                    width: Fill height: 48 flow: Right spacing: 4
                    opt_lang_2 := ClassicSegBtn{ height: 48 idle.lbl.text: "Другой" active.lbl.text: "Другой" }
                    opt_lang_3 := ClassicSegBtn{ height: 48 idle.lbl.text: "Без слов" active.lbl.text: "Без слов" }
                }
                mix_hdr_mood := Label{
                    padding: 0 text: "Настроение"
                    draw_text.color: #xc3bfca
                    draw_text.text_style: theme.font_bold{font_size: 10.5}
                }
                View{
                    width: Fill height: 48 flow: Right spacing: 4
                    opt_mood_0 := ClassicSegBtn{ height: 48 idle.lbl.text: "Любое" active.lbl.text: "Любое" }
                    opt_mood_1 := ClassicSegBtn{ height: 48 idle.lbl.text: "Грустнее" active.lbl.text: "Грустнее" }
                    opt_mood_2 := ClassicSegBtn{ height: 48 idle.lbl.text: "Веселее" active.lbl.text: "Веселее" }
                }
                mix_hdr_energy := Label{
                    padding: 0 text: "Энергия"
                    draw_text.color: #xc3bfca
                    draw_text.text_style: theme.font_bold{font_size: 10.5}
                }
                View{
                    width: Fill height: 48 flow: Right spacing: 4
                    opt_energy_0 := ClassicSegBtn{ height: 48 idle.lbl.text: "Любая" active.lbl.text: "Любая" }
                    opt_energy_1 := ClassicSegBtn{ height: 48 idle.lbl.text: "Спокойно" active.lbl.text: "Спокойно" }
                    opt_energy_2 := ClassicSegBtn{ height: 48 idle.lbl.text: "Бодрее" active.lbl.text: "Бодрее" }
                }
                studio_mix_group := ClassicSettingsGroup{
                    mix_private := ClassicTogglePreference{ row.name.text: "Инкогнито" press_pad.a11y_name: "Инкогнито" }
                    mix_child := ClassicTogglePreference{ row.name.text: "Детский режим" press_pad.a11y_name: "Детский режим" }
                }
            }
            studio_flags_group := ClassicSettingsGroup{
                reduce_ai := ClassicTogglePreference{ row.name.text: "Меньше ИИ-треков" press_pad.a11y_name: "Меньше ИИ-треков" }
                clean := ClassicTogglePreference{ row.name.text: "Без мата" press_pad.a11y_name: "Без мата" }
                anchor := ClassicTogglePreference{ row.name.text: "По текущему треку" press_pad.a11y_name: "По текущему треку" }
            }
            genres_title := Label{
                width: Fill padding: 0 text: "Жанры и станции"
                max_lines: 4 text_overflow: Ellipsis
                draw_text.color: #xf5f5f7
                draw_text.text_style: theme.font_bold{font_size: 14.25}
            }
            station_query_field := ClassicTextField{
                input.empty_text: "Поиск по названию или тегу"
            }
            View{
                width: Fill height: Fit flow: Right spacing: 6
                station_find := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "Найти" }
                station_reset := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "Снять всё" }
            }
            chosen := Label{
                width: Fill padding: 0 text: ""
                max_lines: 4 text_overflow: Ellipsis
                draw_text.color: #xf5f5f7
                draw_text.text_style: theme.font_bold{font_size: 10.5}
            }
            station_0 := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "" }
            station_1 := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "" }
            station_2 := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "" }
            station_3 := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "" }
            station_pages := View{
                width: Fill height: Fit flow: Right spacing: 6
                station_prev := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "Назад" }
                station_next := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "Дальше" }
            }
            station_total := Label{
                width: Fill padding: 0 text: ""
                max_lines: 4 text_overflow: Ellipsis
                draw_text.color: #xf5f5f7
                draw_text.text_style: theme.font_bold{font_size: 10.5}
            }
            studio_restart := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "Сбросить волну" }
            studio_start := ClassicAccentBtn{ width: Fill height: 48 content.label.text: "Запустить микс" }
            studio_status := Label{
                width: Fill padding: 0 text: ""
                max_lines: 4 text_overflow: Ellipsis
                draw_text.color: #xf5f5f7
                draw_text.text_style: theme.font_bold{font_size: 10.5}
            }
            ai_result := View{
                width: Fill height: Fit flow: Down spacing: 10
                result_open := ClassicVioletBtn{ width: Fill height: 48 content.label.text: "Открыть треки" }
                result_save := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "Сохранить в плейлисты" }
            }
            wave_extras := View{
                width: Fill height: Fit flow: Down spacing: 10
                last_station := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "Продолжить волну" }
                neuro_title := Label{
                    padding: 0 text: "Нейромузыка"
                    draw_text.color: #xf5f5f7
                    draw_text.text_style: theme.font_bold{font_size: 14.25}
                }
                neuro_row_0 := View{
                    width: Fill height: Fit flow: Right spacing: 6
                    gen_focus := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "Вдохновение" }
                    gen_relax := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "Спокойствие" }
                }
                neuro_row_1 := View{
                    width: Fill height: Fit flow: Right spacing: 6
                    gen_energy := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "Бодрость" }
                    gen_lucky := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "Мне повезёт" }
                }
                presets_title := Label{
                    width: Fill padding: 0 text: "Пресеты и недавние"
                    max_lines: 4 text_overflow: Ellipsis
                    draw_text.color: #xf5f5f7
                    draw_text.text_style: theme.font_bold{font_size: 14.25}
                }
                preset_next := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "Выберите волну" }
                preset_play := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "Слушать выбранную волну" }
                preset_name_field := ClassicTextField{
                    input.empty_text: "Название текущей волны"
                }
                preset_save := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "Сохранить текущую волну" }
                rooms_title := Label{
                    width: Fill padding: 0 text: "Волна на двоих"
                    max_lines: 4 text_overflow: Ellipsis
                    draw_text.color: #xf5f5f7
                    draw_text.text_style: theme.font_bold{font_size: 14.25}
                }
                room_top_row := View{
                    width: Fill height: Fit flow: Right spacing: 6
                    room_create := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "Создать" }
                    room_reload := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "Обновить" }
                }
                room_input_field := ClassicTextField{
                    input.empty_text: "Ссылка на совместную волну"
                }
                room_join := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "Войти по ссылке" }
                room_info := Label{
                    width: Fill padding: 0 text: ""
                    max_lines: 4 text_overflow: Ellipsis
                    draw_text.color: #xf5f5f7
                    draw_text.text_style: theme.font_bold{font_size: 10.5}
                }
                room_bot_row := View{
                    width: Fill height: Fit flow: Right spacing: 6
                    room_next := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "Комнаты" }
                    room_play := ClassicVioletBtn{ width: Fill height: 48 content.label.text: "Слушать" }
                }
            }
        }
    }
}

pub(crate) fn sync(ui: &WidgetRef, cx: &mut Cx, state: &MobileState, core: Option<&PlayerCore>) {
    let s = &state.studio;
    let req = &s.request;
    let (
        provider_mode,
        wave_incognito,
        wave_child_safe,
        wave_ai_reduced,
        wave_allow_explicit,
        has_current_track,
        preset_name,
        rooms_len,
        room_state,
    ) = if let Some(c) = core {
        let st = c.state.read();
        let cfg = &st.settings;
        let preset_name = cfg
            .wave_presets
            .iter()
            .chain(cfg.recent_waves.iter())
            .nth(s.preset)
            .or_else(|| cfg.wave_presets.iter().chain(cfg.recent_waves.iter()).next())
            .map(|p| p.name.clone());
        let room_state = st
            .multivibe_rooms
            .get(s.room)
            .or_else(|| st.multivibe_rooms.first())
            .map(|r| {
                let ready = r.is_ready();
                let info = format!(
                    "{} · {} · {}",
                    r.display_name(),
                    if ready {
                        "Готова"
                    } else {
                        "Ожидаем участника"
                    },
                    r.invite_url()
                );
                (ready, info)
            });
        (
            cfg.effective_provider_mode(),
            cfg.wave_incognito,
            cfg.wave_child_safe,
            cfg.wave_ai_reduced,
            cfg.wave_allow_explicit,
            st.current_track.is_some(),
            preset_name,
            st.multivibe_rooms.len(),
            room_state,
        )
    } else {
        let cfg = noctune_cache::AppSettings::default();
        (
            state.provider_mode,
            cfg.wave_incognito,
            cfg.wave_child_safe,
            cfg.wave_ai_reduced,
            cfg.wave_allow_explicit,
            false,
            None,
            0,
            None,
        )
    };
    let uses_yandex = provider_mode.uses_yandex();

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

    ui.view(cx, ids!(ai_options)).set_visible(cx, s.ai);
    ui.view(cx, ids!(mix_options))
        .set_visible(cx, !s.ai && uses_yandex);
    ui.view(cx, ids!(wave_extras))
        .set_visible(cx, !s.ai && uses_yandex);
    ui.view(cx, ids!(ai_result))
        .set_visible(cx, s.ai && s.result.is_some());

    text_at!(
        studio_title,
        if s.ai {
            "AI-плейлист"
        } else if uses_yandex {
            "Микшер волны"
        } else {
            "YouTube-волна"
        }
    );
    text_at!(
        genres_title,
        if uses_yandex {
            "Жанры и станции"
        } else {
            "Настроения и жанры YT"
        }
    );
    ui.widget(cx, ids!(reduce_ai))
        .set_visible(cx, s.ai || uses_yandex);
    caption!(
        studio_switch,
        if s.ai {
            "К волне"
        } else {
            "AI-плейлист"
        }
    );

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
        (ids!(mix_private), wave_incognito),
        (ids!(mix_child), wave_child_safe),
        (
            ids!(reduce_ai),
            if s.ai {
                req.ai_content_reduced
            } else {
                wave_ai_reduced
            },
        ),
        (
            ids!(clean),
            if s.ai {
                !req.allow_explicit
            } else {
                !wave_allow_explicit
            },
        ),
        (ids!(anchor), s.anchor),
    ] {
        set_switch_visual(ui, cx, id, enabled);
    }
    ui.widget(cx, ids!(anchor))
        .set_visible(cx, s.ai && has_current_track);

    let chosen = s
        .selected
        .iter()
        .map(|(_, label)| label.as_str())
        .collect::<Vec<_>>()
        .join(" · ");
    text_at!(
        chosen,
        if chosen.is_empty() {
            "Нажмите жанр, чтобы добавить его в микс"
        } else {
            &chosen
        }
    );

    let count = s.matches().count();
    let pages = count.div_ceil(4);
    let page = s.page.min(pages.saturating_sub(1));
    ui.view(cx, ids!(station_pages)).set_visible(cx, count > 4);
    ui.view(cx, ids!(station_reset))
        .set_visible(cx, !s.selected.is_empty());
    ui.label(cx, ids!(chosen))
        .set_visible(cx, count > 0 || !s.selected.is_empty());

    let mut items = s.matches().skip(page.saturating_mul(4));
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
            let mark = if s.selected.iter().any(|(seed, _)| seed == &key) {
                "✓"
            } else {
                "+"
            };
            button
                .label(cx, ids!(label))
                .set_text(cx, &format!("{mark} {}", item.station.name));
        }
    }

    let total = if s.loading {
        "Загружаем станции…".into()
    } else if count == 0 {
        "Нет результатов. Измените запрос или повторите поиск.".into()
    } else {
        format!(
            "{} · страница {} из {}",
            plural_ru(count, "станция", "станции", "станций"),
            page + 1,
            pages
        )
    };
    text_at!(station_total, &total);

    ui.view(cx, ids!(studio_restart)).set_visible(cx, !s.ai);
    caption!(
        studio_restart,
        if uses_yandex {
            "Сбросить волну"
        } else {
            "Сбросить волну YouTube"
        }
    );
    caption!(
        studio_start,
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
        }
    );
    let status_text = if !s.status.is_empty() {
        s.status.as_str()
    } else if !s.ai && uses_yandex {
        "Пресеты сохраняют уже запущенную волну"
    } else {
        ""
    };
    ui.label(cx, ids!(studio_status))
        .set_visible(cx, !status_text.is_empty());
    text_at!(studio_status, status_text);
    caption!(
        result_save,
        if s.saving {
            "Сохраняем…"
        } else {
            "Сохранить в плейлисты"
        }
    );

    ui.view(cx, ids!(last_station))
        .set_visible(cx, s.last_wave.is_some());
    if let Some(last) = &s.last_wave {
        caption!(last_station, &format!("Продолжить: {}", last.name));
    }

    let has_preset = preset_name.is_some();
    caption!(
        preset_next,
        &preset_name
            .map(|name| format!("{name}  ›"))
            .unwrap_or_else(|| "Пока нет волн".into())
    );
    ui.view(cx, ids!(preset_next)).set_visible(cx, has_preset);
    text_at!(
        presets_title,
        if has_preset {
            "Пресеты и недавние"
        } else {
            "Сохранить волну"
        }
    );
    ui.view(cx, ids!(preset_play)).set_visible(cx, has_preset);

    ui.label(cx, ids!(neuro_title)).set_visible(cx, uses_yandex);
    ui.view(cx, ids!(neuro_row_0)).set_visible(cx, uses_yandex);
    ui.view(cx, ids!(neuro_row_1)).set_visible(cx, uses_yandex);
    for id in [
        ids!(gen_focus),
        ids!(gen_relax),
        ids!(gen_energy),
        ids!(gen_lucky),
    ] {
        ui.view(cx, id).set_visible(cx, uses_yandex);
    }

    ui.label(cx, ids!(rooms_title)).set_visible(cx, uses_yandex);
    ui.view(cx, ids!(room_top_row)).set_visible(cx, uses_yandex);
    ui.view(cx, ids!(room_create)).set_visible(cx, uses_yandex);
    ui.view(cx, ids!(room_reload)).set_visible(cx, uses_yandex);
    ui.view(cx, ids!(room_input_field))
        .set_visible(cx, uses_yandex);
    ui.view(cx, ids!(room_join)).set_visible(cx, uses_yandex);
    ui.label(cx, ids!(room_info)).set_visible(cx, uses_yandex);
    ui.view(cx, ids!(room_bot_row)).set_visible(cx, uses_yandex);

    ui.view(cx, ids!(room_next))
        .set_visible(cx, uses_yandex && rooms_len > 1);
    let room_ready = room_state.as_ref().is_some_and(|(ready, _)| *ready);
    ui.view(cx, ids!(room_play))
        .set_visible(cx, uses_yandex && room_ready);
    let info = room_state
        .map(|(_, info)| info)
        .unwrap_or_else(|| "Создайте комнату или войдите по приглашению".into());
    text_at!(room_info, &info);
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    for lbl_id in [
        ids!(studio_title),
        ids!(genres_title),
        ids!(chosen),
        ids!(station_total),
        ids!(studio_status),
        ids!(neuro_title),
        ids!(presets_title),
        ids!(rooms_title),
        ids!(room_info),
    ] {
        ui.label(cx, lbl_id)
            .set_text_color(cx, palette.text_primary);
    }
    ui.label(cx, ids!(studio_hint))
        .set_text_color(cx, palette.text_muted);
    for hdr_id in [
        ids!(ai_hdr_balance),
        ids!(ai_hdr_length),
        ids!(ai_hdr_arc),
        ids!(ai_hdr_tempo),
        ids!(mix_hdr_div),
        ids!(mix_hdr_lang),
        ids!(mix_hdr_mood),
        ids!(mix_hdr_energy),
    ] {
        ui.label(cx, hdr_id)
            .set_text_color(cx, palette.text_secondary);
    }

    for field_id in [
        ids!(ai_prompt_field),
        ids!(station_query_field),
        ids!(preset_name_field),
        ids!(room_input_field),
    ] {
        tint_with_border(
            cx,
            ui.widget(cx, field_id),
            palette.bg_input,
            palette.border_subtle,
        );
    }

    tint_with_border(
        cx,
        ui.widget(cx, ids!(studio_start)),
        palette.accent_primary,
        palette.accent_hover,
    );
    ui.label(cx, ids!(studio_start.label))
        .set_text_color(cx, palette.on_accent);

    for violet_id in [ids!(studio_switch), ids!(result_open), ids!(room_play)] {
        tint_with_border(
            cx,
            ui.widget(cx, violet_id),
            palette.accent_surface,
            palette.accent_secondary,
        );
        ui.view(cx, violet_id)
            .label(cx, ids!(label))
            .set_text_color(cx, palette.text_primary);
    }

    for subtle_id in [
        ids!(studio_back),
        ids!(example_drive),
        ids!(example_focus),
        ids!(example_run),
        ids!(example_indie),
        ids!(station_find),
        ids!(station_reset),
        ids!(station_0),
        ids!(station_1),
        ids!(station_2),
        ids!(station_3),
        ids!(station_prev),
        ids!(station_next),
        ids!(studio_restart),
        ids!(result_save),
        ids!(last_station),
        ids!(gen_focus),
        ids!(gen_relax),
        ids!(gen_energy),
        ids!(gen_lucky),
        ids!(preset_next),
        ids!(preset_play),
        ids!(preset_save),
        ids!(room_create),
        ids!(room_reload),
        ids!(room_join),
        ids!(room_next),
    ] {
        tint_with_border(
            cx,
            ui.widget(cx, subtle_id),
            palette.bg_hover,
            palette.border_subtle,
        );
        ui.view(cx, subtle_id)
            .label(cx, ids!(label))
            .set_text_color(cx, palette.text_primary);
    }

    for group_id in [ids!(studio_mix_group), ids!(studio_flags_group)] {
        tint_with_border(
            cx,
            ui.widget(cx, group_id),
            palette.bg_card,
            palette.border_subtle,
        );
    }

    for sw_id in [
        ids!(mix_private),
        ids!(mix_child),
        ids!(reduce_ai),
        ids!(clean),
        ids!(anchor),
    ] {
        let row = ui.view(cx, sw_id);
        row.label(cx, ids!(row.name))
            .set_text_color(cx, palette.text_primary);
        tint_with_border(
            cx,
            row.widget(cx, ids!(switch_decoration.switch_off)),
            palette.bg_hover,
            palette.border_strong,
        );
        tint_with_border(
            cx,
            row.widget(cx, ids!(switch_decoration.switch_on)),
            palette.accent_primary,
            palette.accent_hover,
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
    let text_idle = palette.text_secondary;
    for lid in opt_ids {
        let seg = ui.view(cx, &[lid]);
        tint_with_border(
            cx,
            seg.widget(cx, ids!(idle)),
            palette.bg_card,
            palette.border_subtle,
        );
        seg.label(cx, ids!(idle.lbl)).set_text_color(cx, text_idle);
        tint_with_border(
            cx,
            seg.widget(cx, ids!(active)),
            palette.accent_surface,
            palette.accent_primary,
        );
        seg.label(cx, ids!(active.lbl))
            .set_text_color(cx, palette.text_primary);
    }
}
