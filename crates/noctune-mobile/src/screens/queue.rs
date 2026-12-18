//! Playback Queue screen with current-track hero, styled TextField save form, and PortalList queue rows.

use crate::gestures::Contact;
use crate::runtime;
use crate::state::{
    plural_ru, render_snapshot, ChoiceEntry, ChoiceValue, EntryAction, MobileState, NavRoute,
    QueueChoice, UiAction,
};
use crate::theme::ThemePalette;
use crate::widgets::lists::visible_cover;
use crate::widgets::primitives::{tint, tint_with_border};
use crate::widgets::touch_pad::{contact, tapped};
use makepad_widgets::*;
use noctune_core::{JamRole, PlayerCore, PlayerUiState};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.QueuePage = View{
        visible: false
        width: Fill height: Fill
        flow: Down

        ScreenBar{
            btn_queue_back := HeaderIcon{
                IconBack{} press_pad.a11y_name: "Назад"
            }
            ScreenTitle{ text: "Очередь" }
            btn_queue_dj := HeaderIcon{
                width: 80
                dj_btn_label := Label{ padding: 0 text: "Сведение" draw_text.color: #xffe1a6 draw_text.text_style: theme.font_bold{font_size: 12.0} }
                press_pad.a11y_name: "Настройки сведения"
            }
            btn_queue_more := HeaderIcon{
                IconMore{} press_pad.a11y_name: "Действия с очередью"
            }
        }

        queue_now := View{
            visible: false
            width: Fill height: Fit
            flow: Down spacing: 8
            padding: Inset{left: 16 right: 16 top: 10 bottom: 14}
            queue_now_state := ScreenKicker{ text: "Сейчас играет" }
            queue_now_card := RoundedView{
                width: Fill height: 72 flow: Right align: Align{y: 0.5}
                draw_bg.color: #x302a25
                draw_bg.border_radius: 7.0
                draw_bg.border_size: 1.0
                draw_bg.border_color: #x3e363c
                padding: Inset{left: 14 right: 8}
                btn_queue_player := View{
                    width: Fill height: Fill flow: Overlay
                    View{
                        width: Fill height: Fill flow: Right spacing: 12 align: Align{y: 0.5}
                        queue_now_cover_wrap := RoundedView{
                            width: 44 height: 44 flow: Overlay align: Center padding: 1
                            draw_bg.color: #x514128
                            draw_bg.border_radius: 5.0
                            draw_bg.border_size: 1.0
                            draw_bg.border_color: #x6c5938
                            queue_now_placeholder := View{
                                visible: true width: Fit height: Fit
                                IconArtwork{}
                            }
                            queue_now_cover := Image{
                                visible: false width: Fill height: Fill
                                fit: ImageFit.CropToFill
                                draw_bg.border_radius: 4.5
                            }
                        }
                        View{
                            width: Fill height: Fit flow: Down spacing: 4
                            queue_now_title := Label{
                                width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                                text: "" draw_text.color: #xfffff4
                                draw_text.text_style: theme.font_bold{font_size: 15.0}
                            }
                            queue_now_artist := Label{
                                width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                                text: "" draw_text.color: #xd7c9b9
                                draw_text.text_style: theme.font_regular{font_size: 13.0}
                            }
                        }
                    }
                    press_pad := TouchPad{ a11y_name: "Открыть текущий трек в плеере" }
                }
                btn_queue_transport := HeaderIcon{
                    queue_play_icon := View{ visible: true width: Fit height: Fit IconPlayWhite{} }
                    queue_pause_icon := View{ visible: false width: Fit height: Fit IconPauseWhite{} }
                    press_pad.a11y_name: "Воспроизвести или поставить на паузу"
                }
            }
        }

        queue_form := RoundedView{
            visible: false
            width: Fill height: Fit
            margin: Inset{left: 16 right: 16 bottom: 12}
            padding: Inset{left: 14 right: 14 top: 14 bottom: 12}
            draw_bg.color: #x252129
            draw_bg.border_radius: 7.0
            draw_bg.border_size: 1.0
            draw_bg.border_color: #x36303d
            flow: Down spacing: 10
            ScreenKicker{ text: "Сохранить как плейлист" }
            queue_name := mod.widgets.TextField{
                input.empty_text: "Название плейлиста"
                input.return_key_type: Done
            }
            View{
                width: Fill height: Fit flow: Right spacing: 8
                Filler{}
                btn_cancel_queue := GlassPill{ content.label.text: "Отмена" }
                btn_confirm_queue := AccentBtn{ content.label.text: "Сохранить" }
            }
        }

        View{
            width: Fill height: 44 flow: Right align: Align{y: 0.5}
            padding: Inset{left: 16 right: 16}
            queue_list_title := ScreenKicker{ width: Fill text: "Далее" }
            queue_count_label := Note{ width: Fit text: "" }
        }
        queue_divider := SolidView{ width: Fill height: 1 draw_bg.color: #x302c35 }
        btn_queue_upcoming := GlassPill{
            visible: false width: Fill
            margin: Inset{left: 16 right: 16 top: 6 bottom: 6}
            content.label.text: "Вернуться к следующим трекам"
        }
        queue_list := mod.widgets.QueueList{}
    }
}

pub(crate) fn close_queue_form(ui: &WidgetRef, cx: &mut Cx, state: &mut MobileState) {
    if state.queue_form_open {
        state.queue_form_open = false;
        ui.view(cx, ids!(queue_form)).set_visible(cx, false);
        ui.text_input(cx, ids!(queue_name.input)).set_text(cx, "");
        cx.set_key_focus(Area::Empty);
        cx.hide_text_ime();
        ui.redraw(cx);
    }
}

pub(crate) fn show_played_queue(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    show: bool,
) {
    state.queue_show_played = show;
    render_snapshot().write().queue_show_played = show;
    let list = ui.portal_list(cx, ids!(queue_list.list));
    list.stop_scrolling();
    list.set_first_id_and_scroll(0, 0.0);
}

pub(crate) fn sync_state(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    st: &PlayerUiState,
) {
    let has_current = MobileState::current_in_queue(st);
    {
        let mut snap = render_snapshot().write();
        snap.queue_has_current = has_current;
        snap.queue_index = st.queue_index;
        snap.queue_show_played = state.queue_show_played;
    }

    if state.route != NavRoute::Queue {
        return;
    }

    let count = MobileState::visible_queue_range(
        st.queue.len(),
        st.queue_index,
        has_current,
        state.queue_show_played,
    )
    .len();
    let guest = st.jam.role == JamRole::Guest;
    let has_actions = state.queue_show_played
        || (has_current && st.queue_index > 0)
        || (!guest
            && (st.account.is_some()
                || (has_current && st.queue_index + 1 < st.queue.len())));

    ui.view(cx, ids!(btn_queue_more)).set_visible(cx, has_actions);
    ui.view(cx, ids!(btn_queue_dj)).set_visible(cx, !guest);
    ui.view(cx, ids!(queue_now))
        .set_visible(cx, st.current_track.is_some() && !state.queue_show_played);
    ui.view(cx, ids!(btn_queue_upcoming))
        .set_visible(cx, state.queue_show_played);

    if let Some(track) = &st.current_track {
        let playback_label = if st.is_buffering {
            "Загрузка"
        } else if st.is_playing {
            "Сейчас играет"
        } else {
            "На паузе"
        };
        ui.label(cx, ids!(queue_now_state))
            .set_text(cx, playback_label);
        ui.label(cx, ids!(queue_now_title))
            .set_text(cx, &track.display_title());
        ui.label(cx, ids!(queue_now_artist))
            .set_text(cx, &track.artist_names());
        ui.view(cx, ids!(btn_queue_transport))
            .set_visible(cx, !guest);
        ui.view(cx, ids!(queue_play_icon))
            .set_visible(cx, !st.is_playing);
        ui.view(cx, ids!(queue_pause_icon))
            .set_visible(cx, st.is_playing);
        let resolved_cover = {
            let snap = render_snapshot().read();
            track
                .cover_url(400)
                .and_then(|u| snap.cover_paths.get(&u).cloned())
                .or_else(|| {
                    track
                        .cover_url(200)
                        .and_then(|u| snap.cover_paths.get(&u).cloned())
                })
                .or_else(|| st.current_cover_path.clone())
                .or_else(|| snap.current_cover_path.clone())
        };
        ui.view(cx, ids!(queue_now_placeholder))
            .set_visible(cx, resolved_cover.is_none());
        ui.widget(cx, ids!(queue_now_cover))
            .set_visible(cx, resolved_cover.is_some());
        if let Some(ref path) = resolved_cover {
            let _ = ui
                .image(cx, ids!(queue_now_cover))
                .load_image_file_by_path_async(cx, path);
        } else if let Some(url) = track.cover_url(400) {
            let _ = visible_cover(&url);
        }
    }

    ui.label(cx, ids!(queue_list_title)).set_text(
        cx,
        if state.queue_show_played {
            "Уже прозвучали"
        } else {
            "Далее"
        },
    );
    ui.label(cx, ids!(queue_count_label))
        .set_text(cx, &plural_ru(count, "трек", "трека", "треков"));
}

pub(crate) fn sync(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    core: Option<&PlayerCore>,
) {
    if let Some(core) = core {
        let st = core.state.read();
        sync_state(ui, cx, state, &st);
    } else if state.route == NavRoute::Queue {
        let snap = render_snapshot().read();
        let count = MobileState::visible_queue_range(
            snap.queue_entries.len(),
            snap.queue_index,
            snap.queue_has_current,
            snap.queue_show_played,
        )
        .len();
        ui.label(cx, ids!(queue_count_label))
            .set_text(cx, &plural_ru(count, "трек", "трека", "треков"));
    }
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    ui.label(cx, ids!(btn_queue_dj.dj_btn_label))
        .set_text_color(cx, palette.accent_primary);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(queue_now_card)),
        palette.bg_card,
        palette.border_subtle,
    );
    tint_with_border(
        cx,
        ui.widget(cx, ids!(queue_now_cover_wrap)),
        palette.accent_surface,
        palette.border_strong,
    );
    tint_with_border(
        cx,
        ui.widget(cx, ids!(queue_form)),
        palette.bg_card,
        palette.border_subtle,
    );
    tint_with_border(
        cx,
        ui.widget(cx, ids!(queue_name)),
        palette.bg_input,
        palette.border_subtle,
    );
    let mut input = ui.widget(cx, ids!(queue_name.input));
    script_apply_eval!(cx, input, {
        draw_cursor +: { color: #(palette.accent_primary) }
    });

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_cancel_queue)),
        palette.bg_elevated,
        palette.border_subtle,
    );
    ui.label(cx, ids!(btn_cancel_queue.label))
        .set_text_color(cx, palette.text_primary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_confirm_queue)),
        palette.accent_primary,
        palette.accent_hover,
    );
    ui.label(cx, ids!(btn_confirm_queue.label))
        .set_text_color(cx, palette.on_accent);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_queue_upcoming)),
        palette.bg_elevated,
        palette.border_subtle,
    );
    ui.label(cx, ids!(btn_queue_upcoming.label))
        .set_text_color(cx, palette.text_primary);

    tint(cx, ui.widget(cx, ids!(queue_divider)), palette.border_subtle);
}

fn open_queue_menu(st: &PlayerUiState, show_played: bool) -> UiAction {
    let mut options = Vec::new();
    let has_current = MobileState::current_in_queue(st);
    if st.jam.role != JamRole::Guest {
        if st.account.is_some() && !st.queue.is_empty() {
            options.push(ChoiceEntry::new(
                ChoiceValue::Queue(QueueChoice::Save),
                "Сохранить как плейлист",
                false,
            ));
        }
        if st.account.is_some() {
            options.push(ChoiceEntry::new(
                ChoiceValue::Queue(QueueChoice::AddRecommendations),
                "Добавить рекомендации",
                false,
            ));
        }
    }
    if show_played || (has_current && st.queue_index > 0) {
        options.push(ChoiceEntry::new(
            ChoiceValue::Queue(QueueChoice::ShowPlayed(!show_played)),
            if show_played {
                "Показать следующие треки"
            } else {
                "Показать уже сыгранные"
            },
            false,
        ));
    }
    if st.jam.role != JamRole::Guest && has_current && st.queue_index + 1 < st.queue.len() {
        options.push(ChoiceEntry::new(
            ChoiceValue::Queue(QueueChoice::ReviewClear),
            "Убрать следующие треки…",
            false,
        ));
    }
    if options.is_empty() {
        UiAction::ShowToast("Нет доступных действий для этой очереди".into())
    } else {
        UiAction::OpenChoices {
            title: "Действия с очередью".into(),
            hint: String::new(),
            options,
        }
    }
}

pub(crate) fn apply_queue_choice(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    choice: QueueChoice,
) -> Vec<UiAction> {
    let Some(core) = runtime::get_core() else {
        return Vec::new();
    };
    if let QueueChoice::ShowPlayed(show) = choice {
        show_played_queue(ui, cx, state, show);
        return vec![UiAction::SyncUi];
    }
    if core.state.read().jam.role == JamRole::Guest {
        return vec![UiAction::ShowToast("Очередью управляет ведущий Jam".into())];
    }
    match choice {
        QueueChoice::Save => {
            state.queue_form_open = true;
            ui.view(cx, ids!(queue_form)).set_visible(cx, true);
            ui.redraw(cx);
            Vec::new()
        }
        QueueChoice::AddRecommendations => {
            let core = core.clone();
            runtime::spawn(async move {
                core.inject_smart_shuffle_tracks(None).await;
            });
            vec![UiAction::ShowToast("Добавляем рекомендации…".into())]
        }
        QueueChoice::ReviewClear => {
            let (revision, index, wave, count) = {
                let st = core.state.read();
                (
                    st.queue_revision,
                    st.queue_index,
                    st.wave_active || st.wave_generative_active,
                    if MobileState::current_in_queue(&st) {
                        st.queue.len() - st.queue_index - 1
                    } else {
                        0
                    },
                )
            };
            if count == 0 {
                return Vec::new();
            }
            let hint = if wave {
                "Текущий трек останется. Моя волна остановится после него."
            } else {
                "Текущий трек и уже сыгранные останутся."
            };
            vec![UiAction::OpenChoices {
                title: "Убрать следующие треки?".into(),
                hint: hint.into(),
                options: vec![ChoiceEntry::new(
                    ChoiceValue::Queue(QueueChoice::Clear { revision, index }),
                    format!("Убрать ({})", plural_ru(count, "трек", "трека", "треков")),
                    false,
                )],
            }]
        }
        QueueChoice::Clear { revision, index } => {
            if core.clear_upcoming_queue_at(revision, index).is_some() {
                vec![
                    UiAction::RebuildLists,
                    UiAction::SyncUi,
                    UiAction::ShowToast("Следующие треки убраны".into()),
                ]
            } else {
                vec![UiAction::ShowToast(
                    "Очередь уже изменилась. Откройте меню снова.".into(),
                )]
            }
        }
        QueueChoice::ShowPlayed(_) => Vec::new(),
    }
}

pub(crate) fn handle_actions(
    ui: &WidgetRef,
    cx: &mut Cx,
    actions: &Actions,
    state: &mut MobileState,
) -> Vec<UiAction> {
    if state.route != NavRoute::Queue {
        return Vec::new();
    }
    macro_rules! tap {
        ($id:ident) => {
            tapped(ui.widget(cx, ids!($id)), actions, cx)
        };
    }

    if tap!(btn_queue_back) {
        return vec![UiAction::GoBack];
    }

    let Some(core) = runtime::get_core() else {
        return Vec::new();
    };

    if tap!(btn_queue_upcoming) {
        show_played_queue(ui, cx, state, false);
        return vec![UiAction::SyncUi];
    }
    if tap!(btn_queue_transport) && core.state.read().jam.role != JamRole::Guest {
        return vec![UiAction::TogglePlayPause];
    }
    if tap!(btn_queue_player) {
        return vec![UiAction::SlidePlayer(true), UiAction::SyncUi];
    }
    if tap!(btn_queue_more) {
        let st = core.state.read();
        return vec![open_queue_menu(&st, state.queue_show_played)];
    }
    if tap!(btn_queue_dj) && core.state.read().jam.role != JamRole::Guest {
        return vec![UiAction::Navigate(NavRoute::DjMix)];
    }
    if state.queue_form_open && tap!(btn_cancel_queue) {
        close_queue_form(ui, cx, state);
        return Vec::new();
    }
    if state.queue_form_open
        && (tap!(btn_confirm_queue)
            || ui
                .text_input(cx, ids!(queue_name.input))
                .returned(actions)
                .is_some())
    {
        let input = ui.text_input(cx, ids!(queue_name.input));
        let name = input.text().trim().to_owned();
        if name.is_empty() {
            return vec![UiAction::ShowToast("Введите название плейлиста".into())];
        }
        if core.state.read().jam.role != JamRole::Guest {
            input.set_text(cx, "");
            close_queue_form(ui, cx, state);
            let core = core.clone();
            runtime::spawn(async move {
                core.save_queue_to_playlist(name).await;
            });
            return vec![UiAction::ShowToast("Сохраняем очередь…".into())];
        }
        return Vec::new();
    }

    // QueueList row interactions
    let (entries, visible) = {
        let snap = render_snapshot().read();
        let range = MobileState::visible_queue_range(
            snap.queue_entries.len(),
            snap.queue_index,
            snap.queue_has_current,
            snap.queue_show_played,
        );
        (snap.queue_entries.clone(), range)
    };
    let slice = entries.get(visible).unwrap_or_default();
    let list = ui.widget(cx, ids!(queue_list)).portal_list(cx, ids!(list));
    for (item_id, item) in list.items_with_actions(actions) {
        let Some(entry) = slice.get(item_id) else {
            continue;
        };
        let swipe = contact(item.widget(cx, ids!(row_pad)), actions);
        let more = entry.can_like
            && (matches!(swipe, Contact::Left | Contact::Right | Contact::LongPress)
                || tapped(item.widget(cx, ids!(more_hit)), actions, cx));
        if more || tapped(item.widget(cx, ids!(like_hit)), actions, cx) {
            let EntryAction::JumpQueue { index, revision } = entry.action else {
                continue;
            };
            let st = core.state.read();
            if st.queue_revision != revision {
                return vec![UiAction::RebuildLists];
            }
            let Some(track) = st.queue.get(index).cloned() else {
                continue;
            };
            if more {
                return vec![UiAction::OpenTrackActions {
                    track,
                    slot: Some((index, revision)),
                }];
            }
            return vec![UiAction::ToggleLike(track)];
        } else if swipe == Contact::Tap {
            return vec![UiAction::ExecuteEntry(entry.action.clone())];
        }
    }

    Vec::new()
}
