//! AI Playlist Generator & Rotor Wave Mixer screen.

use crate::runtime;
use crate::state::{ChoiceEntry, ChoiceValue, MobileState, NavRoute, UiAction, plural_ru};
use crate::theme::{ThemePalette, srgb};
use crate::widgets::{set_seg_active, set_switch_visual, tapped, tint_with_border};
use makepad_widgets::*;
use noctune_core::{BpmBand, EnergyArc, JamRole, PlayerCore, PlayerUiState};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.StudioPage = ScrollYView{
        visible: false width: Fill height: Fill flow: Down
        View{
            width: Fill height: Fit flow: Down spacing: 14
            padding: Inset{left: 16 right: 16 top: 12 bottom: 30}
            View{
                width: Fill height: Fit flow: Right spacing: 6
                studio_back := SubtleBtn{ width: Fill height: 48 content.label.text: "Назад" }
                studio_switch := VioletBtn{ width: Fill height: 48 content.label.text: "Сменить режим" }
            }
            studio_title := Label{
                width: Fill padding: 0 text: "Микшер волны"
                max_lines: 4 text_overflow: Ellipsis
                draw_text.color: #xf5f5f7
                draw_text.text_style: theme.font_bold{font_size: 26.0}
            }
            studio_hint := Label{
                width: Fill padding: 0 max_lines: 2
                text: "Повторное нажатие на жанр снимает выбор."
                draw_text.color: #x8e8e9a
                draw_text.text_style: theme.font_regular{font_size: 13.0}
            }
            ai_options := View{
                width: Fill height: Fit flow: Down spacing: 10
                ai_prompt_field := TextField{
                    input.empty_text: "Настроение, жанр или BPM"
                }
                View{
                    width: Fill height: Fit flow: Right spacing: 6
                    example_drive := SubtleBtn{ width: Fill height: 48 content.label.text: "Драйв 90-х" }
                    example_focus := SubtleBtn{ width: Fill height: 48 content.label.text: "Без слов" }
                }
                View{
                    width: Fill height: Fit flow: Right spacing: 6
                    example_run := SubtleBtn{ width: Fill height: 48 content.label.text: "Спорт 130+" }
                    example_indie := SubtleBtn{ width: Fill height: 48 content.label.text: "Инди" }
                }
                Label{
                    padding: 0 text: "Доля своей музыки"
                    draw_text.color: #xc3bfca
                    draw_text.text_style: theme.font_bold{font_size: 14.0}
                }
                View{
                    width: Fill height: 48 flow: Right spacing: 4
                    opt_balance_0 := SegBtn{ height: 48 idle.lbl.text: "Новая" active.lbl.text: "Новая" }
                    opt_balance_1 := SegBtn{ height: 48 idle.lbl.text: "35%" active.lbl.text: "35%" }
                    opt_balance_2 := SegBtn{ height: 48 idle.lbl.text: "70%" active.lbl.text: "70%" }
                    opt_balance_3 := SegBtn{ height: 48 idle.lbl.text: "100%" active.lbl.text: "100%" }
                }
                Label{
                    padding: 0 text: "Количество треков"
                    draw_text.color: #xc3bfca
                    draw_text.text_style: theme.font_bold{font_size: 14.0}
                }
                View{
                    width: Fill height: 48 flow: Right spacing: 4
                    opt_length_0 := SegBtn{ height: 48 idle.lbl.text: "15" active.lbl.text: "15" }
                    opt_length_1 := SegBtn{ height: 48 idle.lbl.text: "25" active.lbl.text: "25" }
                    opt_length_2 := SegBtn{ height: 48 idle.lbl.text: "40" active.lbl.text: "40" }
                    opt_length_3 := SegBtn{ height: 48 idle.lbl.text: "60" active.lbl.text: "60" }
                }
                Label{
                    padding: 0 text: "Динамика"
                    draw_text.color: #xc3bfca
                    draw_text.text_style: theme.font_bold{font_size: 14.0}
                }
                View{
                    width: Fill height: 48 flow: Right spacing: 4
                    opt_arc_0 := SegBtn{ height: 48 idle.lbl.text: "Волна" active.lbl.text: "Волна" }
                    opt_arc_1 := SegBtn{ height: 48 idle.lbl.text: "Разгон" active.lbl.text: "Разгон" }
                }
                View{
                    width: Fill height: 48 flow: Right spacing: 4
                    opt_arc_2 := SegBtn{ height: 48 idle.lbl.text: "Ровно" active.lbl.text: "Ровно" }
                    opt_arc_3 := SegBtn{ height: 48 idle.lbl.text: "Спад" active.lbl.text: "Спад" }
                }
                Label{
                    padding: 0 text: "Темп · BPM"
                    draw_text.color: #xc3bfca
                    draw_text.text_style: theme.font_bold{font_size: 14.0}
                }
                View{
                    width: Fill height: 48 flow: Right spacing: 4
                    opt_tempo_0 := SegBtn{ height: 48 idle.lbl.text: "Любой" active.lbl.text: "Любой" }
                    opt_tempo_1 := SegBtn{ height: 48 idle.lbl.text: "<105" active.lbl.text: "<105" }
                }
                View{
                    width: Fill height: 48 flow: Right spacing: 4
                    opt_tempo_2 := SegBtn{ height: 48 idle.lbl.text: "105–130" active.lbl.text: "105–130" }
                    opt_tempo_3 := SegBtn{ height: 48 idle.lbl.text: "130+" active.lbl.text: "130+" }
                }
            }
            mix_options := View{
                width: Fill height: Fit flow: Down spacing: 10
                Label{
                    padding: 0 text: "Характер"
                    draw_text.color: #xc3bfca
                    draw_text.text_style: theme.font_bold{font_size: 14.0}
                }
                View{
                    width: Fill height: 48 flow: Right spacing: 4
                    opt_diversity_0 := SegBtn{ height: 48 idle.lbl.text: "Любой" active.lbl.text: "Любой" }
                    opt_diversity_1 := SegBtn{ height: 48 idle.lbl.text: "Любимое" active.lbl.text: "Любимое" }
                }
                View{
                    width: Fill height: 48 flow: Right spacing: 4
                    opt_diversity_2 := SegBtn{ height: 48 idle.lbl.text: "Новое" active.lbl.text: "Новое" }
                    opt_diversity_3 := SegBtn{ height: 48 idle.lbl.text: "Хиты" active.lbl.text: "Хиты" }
                }
                Label{
                    padding: 0 text: "Язык"
                    draw_text.color: #xc3bfca
                    draw_text.text_style: theme.font_bold{font_size: 14.0}
                }
                View{
                    width: Fill height: 48 flow: Right spacing: 4
                    opt_lang_0 := SegBtn{ height: 48 idle.lbl.text: "Любой" active.lbl.text: "Любой" }
                    opt_lang_1 := SegBtn{ height: 48 idle.lbl.text: "Русский" active.lbl.text: "Русский" }
                }
                View{
                    width: Fill height: 48 flow: Right spacing: 4
                    opt_lang_2 := SegBtn{ height: 48 idle.lbl.text: "Другой" active.lbl.text: "Другой" }
                    opt_lang_3 := SegBtn{ height: 48 idle.lbl.text: "Без слов" active.lbl.text: "Без слов" }
                }
                Label{
                    padding: 0 text: "Настроение"
                    draw_text.color: #xc3bfca
                    draw_text.text_style: theme.font_bold{font_size: 14.0}
                }
                View{
                    width: Fill height: 48 flow: Right spacing: 4
                    opt_mood_0 := SegBtn{ height: 48 idle.lbl.text: "Любое" active.lbl.text: "Любое" }
                    opt_mood_1 := SegBtn{ height: 48 idle.lbl.text: "Грустнее" active.lbl.text: "Грустнее" }
                    opt_mood_2 := SegBtn{ height: 48 idle.lbl.text: "Веселее" active.lbl.text: "Веселее" }
                }
                Label{
                    padding: 0 text: "Энергия"
                    draw_text.color: #xc3bfca
                    draw_text.text_style: theme.font_bold{font_size: 14.0}
                }
                View{
                    width: Fill height: 48 flow: Right spacing: 4
                    opt_energy_0 := SegBtn{ height: 48 idle.lbl.text: "Любая" active.lbl.text: "Любая" }
                    opt_energy_1 := SegBtn{ height: 48 idle.lbl.text: "Спокойно" active.lbl.text: "Спокойно" }
                    opt_energy_2 := SegBtn{ height: 48 idle.lbl.text: "Бодрее" active.lbl.text: "Бодрее" }
                }
                studio_mix_group := SettingsGroup{
                    mix_private := TogglePreference{ row.name.text: "Инкогнито" press_pad.a11y_name: "Инкогнито" }
                    mix_child := TogglePreference{ row.name.text: "Детский режим" press_pad.a11y_name: "Детский режим" }
                }
            }
            studio_flags_group := SettingsGroup{
                reduce_ai := TogglePreference{ row.name.text: "Меньше ИИ-треков" press_pad.a11y_name: "Меньше ИИ-треков" }
                clean := TogglePreference{ row.name.text: "Без мата" press_pad.a11y_name: "Без мата" }
                anchor := TogglePreference{ row.name.text: "По текущему треку" press_pad.a11y_name: "По текущему треку" }
            }
            genres_title := Label{
                width: Fill padding: 0 text: "Жанры и станции"
                max_lines: 4 text_overflow: Ellipsis
                draw_text.color: #xf5f5f7
                draw_text.text_style: theme.font_bold{font_size: 19.0}
            }
            station_query_field := TextField{
                input.empty_text: "Поиск по названию или тегу"
            }
            View{
                width: Fill height: Fit flow: Right spacing: 6
                station_find := SubtleBtn{ width: Fill height: 48 content.label.text: "Найти" }
                station_reset := SubtleBtn{ width: Fill height: 48 content.label.text: "Снять всё" }
            }
            chosen := Label{
                width: Fill padding: 0 text: ""
                max_lines: 4 text_overflow: Ellipsis
                draw_text.color: #xf5f5f7
                draw_text.text_style: theme.font_bold{font_size: 14.0}
            }
            station_0 := SubtleBtn{ width: Fill height: 48 content.label.text: "" }
            station_1 := SubtleBtn{ width: Fill height: 48 content.label.text: "" }
            station_2 := SubtleBtn{ width: Fill height: 48 content.label.text: "" }
            station_3 := SubtleBtn{ width: Fill height: 48 content.label.text: "" }
            station_pages := View{
                width: Fill height: Fit flow: Right spacing: 6
                station_prev := SubtleBtn{ width: Fill height: 48 content.label.text: "Назад" }
                station_next := SubtleBtn{ width: Fill height: 48 content.label.text: "Дальше" }
            }
            station_total := Label{
                width: Fill padding: 0 text: ""
                max_lines: 4 text_overflow: Ellipsis
                draw_text.color: #xf5f5f7
                draw_text.text_style: theme.font_bold{font_size: 14.0}
            }
            studio_restart := SubtleBtn{ width: Fill height: 48 content.label.text: "Моя волна заново" }
            studio_start := AccentBtn{ width: Fill height: 48 content.label.text: "Запустить микс" }
            studio_status := Label{
                width: Fill padding: 0 text: ""
                max_lines: 4 text_overflow: Ellipsis
                draw_text.color: #xf5f5f7
                draw_text.text_style: theme.font_bold{font_size: 14.0}
            }
            ai_result := View{
                width: Fill height: Fit flow: Down spacing: 10
                result_open := VioletBtn{ width: Fill height: 48 content.label.text: "Открыть треки" }
                result_save := SubtleBtn{ width: Fill height: 48 content.label.text: "Сохранить в плейлисты" }
            }
            wave_extras := View{
                width: Fill height: Fit flow: Down spacing: 10
                last_station := SubtleBtn{ width: Fill height: 48 content.label.text: "Продолжить волну" }
                neuro_title := Label{
                    padding: 0 text: "Нейромузыка"
                    draw_text.color: #xf5f5f7
                    draw_text.text_style: theme.font_bold{font_size: 19.0}
                }
                View{
                    width: Fill height: Fit flow: Right spacing: 6
                    gen_focus := SubtleBtn{ width: Fill height: 48 content.label.text: "Вдохновение" }
                    gen_relax := SubtleBtn{ width: Fill height: 48 content.label.text: "Спокойствие" }
                }
                View{
                    width: Fill height: Fit flow: Right spacing: 6
                    gen_energy := SubtleBtn{ width: Fill height: 48 content.label.text: "Бодрость" }
                    gen_lucky := SubtleBtn{ width: Fill height: 48 content.label.text: "Мне повезёт" }
                }
                presets_title := Label{
                    width: Fill padding: 0 text: "Пресеты и недавние"
                    max_lines: 4 text_overflow: Ellipsis
                    draw_text.color: #xf5f5f7
                    draw_text.text_style: theme.font_bold{font_size: 19.0}
                }
                preset_next := SubtleBtn{ width: Fill height: 48 content.label.text: "Выберите волну" }
                preset_play := SubtleBtn{ width: Fill height: 48 content.label.text: "Слушать выбранную волну" }
                preset_name_field := TextField{
                    input.empty_text: "Название текущей волны"
                }
                preset_save := SubtleBtn{ width: Fill height: 48 content.label.text: "Сохранить текущую волну" }
                rooms_title := Label{
                    width: Fill padding: 0 text: "Волна на двоих"
                    max_lines: 4 text_overflow: Ellipsis
                    draw_text.color: #xf5f5f7
                    draw_text.text_style: theme.font_bold{font_size: 19.0}
                }
                View{
                    width: Fill height: Fit flow: Right spacing: 6
                    room_create := SubtleBtn{ width: Fill height: 48 content.label.text: "Создать" }
                    room_reload := SubtleBtn{ width: Fill height: 48 content.label.text: "Обновить" }
                }
                room_input_field := TextField{
                    input.empty_text: "Ссылка на совместную волну"
                }
                room_join := SubtleBtn{ width: Fill height: 48 content.label.text: "Войти по ссылке" }
                room_info := Label{
                    width: Fill padding: 0 text: ""
                    max_lines: 4 text_overflow: Ellipsis
                    draw_text.color: #xf5f5f7
                    draw_text.text_style: theme.font_bold{font_size: 14.0}
                }
                View{
                    width: Fill height: Fit flow: Right spacing: 6
                    room_next := SubtleBtn{ width: Fill height: 48 content.label.text: "Комнаты" }
                    room_play := VioletBtn{ width: Fill height: 48 content.label.text: "Слушать" }
                }
            }
        }
    }
}

pub(crate) fn open(state: &mut MobileState, ai: bool) {
    state.studio.ai = ai;
    if state.studio.stations.is_empty() && !state.studio.loading {
        if let Some(core) = runtime::get_core() {
            state.studio.loading = true;
            runtime::spawn(async move {
                core.load_rotor_catalog().await;
            });
        }
    }
}

pub(crate) fn sync(ui: &WidgetRef, cx: &mut Cx, state: &MobileState, core: Option<&PlayerCore>) {
    let st = core
        .map(|c| c.state.read().clone())
        .unwrap_or_else(PlayerUiState::default);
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

    ui.view(cx, ids!(ai_options)).set_visible(cx, s.ai);
    ui.view(cx, ids!(mix_options)).set_visible(cx, !s.ai);
    ui.view(cx, ids!(wave_extras)).set_visible(cx, !s.ai);
    ui.view(cx, ids!(ai_result))
        .set_visible(cx, s.ai && s.result.is_some());

    text_at!(
        studio_title,
        if s.ai {
            "AI-плейлист"
        } else {
            "Микшер волны"
        }
    );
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
    ui.widget(cx, ids!(anchor))
        .set_visible(cx, st.current_track.is_some());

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
            s.page + 1,
            count.div_ceil(4)
        )
    };
    text_at!(station_total, &total);

    ui.view(cx, ids!(studio_restart)).set_visible(cx, !s.ai);
    caption!(
        studio_start,
        if !s.ai {
            "Запустить микс"
        } else if s.busy {
            "Собираем…"
        } else {
            "Собрать плейлист"
        }
    );
    text_at!(
        studio_status,
        if s.ai {
            &s.status
        } else {
            "Пресеты сохраняют уже запущенную волну"
        }
    );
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

    let preset = cfg
        .wave_presets
        .iter()
        .chain(cfg.recent_waves.iter())
        .nth(s.preset);
    caption!(
        preset_next,
        &preset
            .map(|p| format!("{}  ›", p.name))
            .unwrap_or_else(|| "Пока нет волн".into())
    );
    ui.view(cx, ids!(preset_next))
        .set_visible(cx, preset.is_some());
    text_at!(
        presets_title,
        if preset.is_some() {
            "Пресеты и недавние"
        } else {
            "Сохранить волну"
        }
    );
    ui.view(cx, ids!(preset_play))
        .set_visible(cx, preset.is_some());

    ui.view(cx, ids!(room_next))
        .set_visible(cx, st.multivibe_rooms.len() > 1);
    let room = st.multivibe_rooms.get(s.room);
    ui.view(cx, ids!(room_play))
        .set_visible(cx, room.is_some_and(|r| r.is_ready()));
    let info = room
        .map(|r| {
            format!(
                "{} · {} · {}",
                r.display_name(),
                if r.is_ready() {
                    "Готова"
                } else {
                    "Ожидаем участника"
                },
                r.invite_url()
            )
        })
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
    let text_idle = srgb(0xb8b8c4);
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
        out.push(UiAction::Navigate(NavRoute::Home));
        return out;
    }
    if hit!(studio_switch) {
        let ai = !state.studio.ai;
        open(state, ai);
        out.push(UiAction::OpenStudio { ai });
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
            runtime::spawn(async move {
                core.start_wave(vec!["user:onyourwave".into()], "Моя волна".into())
                    .await;
            });
            out.push(UiAction::Navigate(NavRoute::Home));
        }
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
        if s.stations.is_empty() && !s.loading {
            if let Some(core) = core.as_ref() {
                s.loading = true;
                let c = core.clone();
                runtime::spawn(async move {
                    c.load_rotor_catalog().await;
                });
            }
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

    if hit!(studio_start) {
        let mut seeds: Vec<String> = s.selected.iter().map(|p| p.0.clone()).collect();
        if s.anchor {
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
            if seeds.is_empty() {
                seeds.push("user:onyourwave".into());
            }
            for filter in [
                [
                    "",
                    "settingDiversity:favorite",
                    "settingDiversity:discover",
                    "settingDiversity:popular",
                ][s.diversity],
                [
                    "",
                    "settingLanguage:russian",
                    "settingLanguage:not-russian",
                    "settingLanguage:without-words",
                ][s.language],
                ["", "settingMoodEnergy:sad", "settingMoodEnergy:fun"][s.mood],
                ["", "settingMoodEnergy:calm", "settingMoodEnergy:active"][s.energy],
            ] {
                if !filter.is_empty() {
                    seeds.push(filter.to_owned());
                }
            }
            if let Some(core) = core {
                runtime::spawn(async move {
                    core.start_wave(seeds, "Мой микс".into()).await;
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
                let room = core.state.read().multivibe_rooms.get(s.room).cloned();
                if let Some(r) = room.filter(|r| r.is_ready()) {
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
