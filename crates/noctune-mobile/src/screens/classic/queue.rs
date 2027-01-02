use super::*;
use crate::widgets::tint_with_border;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.ClassicQueuePage = View{
        visible: false
        width: Fill height: Fill
        flow: Down

        ClassicScreenBar{
            btn_queue_back := ClassicHeaderIcon{
                ClassicIconBack{} press_pad.a11y_name: "Назад"
            }
            queue_title := ClassicScreenTitle{ text: "Очередь" }
            btn_queue_dj := ClassicHeaderIcon{
                width: 80
                dj_btn_label := Label{ padding: 0 text: "Сведение" draw_text.color: #xffe1a6 draw_text.text_style: theme.font_bold{font_size: 9.0} }
                press_pad.a11y_name: "Настройки сведения"
            }
            btn_queue_more := ClassicHeaderIcon{
                ClassicIconMore{} press_pad.a11y_name: "Действия с очередью"
            }
        }

        queue_now := View{
            visible: false
            width: Fill height: Fit
            flow: Down spacing: 8
            padding: Inset{left: 16 right: 16 top: 10 bottom: 14}
            queue_now_state := ClassicScreenKicker{ text: "Сейчас играет" }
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
                                ClassicIconArtwork{}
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
                                draw_text.text_style: theme.font_bold{font_size: 11.25}
                            }
                            queue_now_artist := Label{
                                width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                                text: "" draw_text.color: #xd7c9b9
                                draw_text.text_style: theme.font_regular{font_size: 9.75}
                            }
                        }
                    }
                    press_pad := TouchPad{ a11y_name: "Открыть текущий трек в плеере" }
                }
                btn_queue_transport := ClassicHeaderIcon{
                    queue_play_icon := View{ visible: true width: Fit height: Fit icon := IconPlayWhite{} }
                    queue_pause_icon := View{ visible: false width: Fit height: Fit icon := IconPauseWhite{} }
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
            queue_form_kicker := ClassicScreenKicker{ text: "Сохранить как плейлист" }
            queue_name := mod.widgets.ClassicTextField{
                input.empty_text: "Название плейлиста"
                input.return_key_type: Done
            }
            View{
                width: Fill height: Fit flow: Right spacing: 8
                Filler{}
                btn_cancel_queue := ClassicGlassPill{ content.label.text: "Отмена" }
                btn_confirm_queue := ClassicAccentBtn{ content.label.text: "Сохранить" }
            }
        }

        View{
            width: Fill height: 44 flow: Right align: Align{y: 0.5}
            padding: Inset{left: 16 right: 16}
            queue_list_title := ClassicScreenKicker{ width: Fill text: "Далее" }
            queue_count_label := ClassicNote{ width: Fit text: "" }
        }
        queue_divider := SolidView{ width: Fill height: 1 draw_bg.color: #x302c35 }
        btn_queue_upcoming := ClassicGlassPill{
            visible: false width: Fill
            margin: Inset{left: 16 right: 16 top: 6 bottom: 6}
            content.label.text: "Вернуться к следующим трекам"
        }
        queue_list := mod.widgets.ClassicQueueList{}
    }
}

fn sync_state_locked(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    st: &PlayerUiState,
) -> Option<(Option<std::path::PathBuf>, Option<String>)> {
    let has_current = MobileState::current_in_queue(st);
    {
        let mut snap = render_snapshot().write();
        snap.queue_has_current = has_current;
        snap.queue_index = st.queue_index;
        snap.queue_show_played = state.queue_show_played;
    }

    if state.route != NavRoute::Queue {
        return None;
    }

    let count = MobileState::visible_queue_range(
        st.queue.len(),
        st.queue_index,
        has_current,
        state.queue_show_played,
    )
    .len();
    let guest = st.jam.role == JamRole::Guest;
    let can_save_or_rec =
        st.account.is_some() || st.settings.effective_provider_mode().is_youtube_only();
    let has_actions = state.queue_show_played
        || (has_current && st.queue_index > 0)
        || (!guest
            && (can_save_or_rec
                || (has_current && st.queue_index + 1 < st.queue.len())));

    ui.view(cx, ids!(btn_queue_more)).set_visible(cx, has_actions);
    ui.view(cx, ids!(btn_queue_dj)).set_visible(cx, !guest);
    ui.view(cx, ids!(queue_now))
        .set_visible(cx, st.current_track.is_some() && !state.queue_show_played);
    ui.view(cx, ids!(btn_queue_upcoming))
        .set_visible(cx, state.queue_show_played);

    let cover_lookup = if let Some(track) = &st.current_track {
        let playback_label = if st.is_buffering {
            "Загрузка"
        } else if st.is_playing {
            "Сейчас играет"
        } else {
            "На паузе"
        };
        let origin_tag = if st.current_playback_origin.is_youtube() {
            Some(st.current_playback_origin.badge())
        } else if track.is_youtube() {
            Some("YT")
        } else {
            st.current_track_uncensor_badge
                .as_deref()
                .filter(|b| !b.trim().is_empty())
                .map(crate::uncensor_ui::uncensor_short_badge)
        };
        let state_text = match origin_tag {
            Some(tag) => format!("{playback_label} · {tag}"),
            None => playback_label.to_owned(),
        };
        ui.label(cx, ids!(queue_now_state))
            .set_text(cx, &state_text);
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
        let url400 = track.cover_url(400);
        let resolved_cover = {
            let snap = render_snapshot().read();
            url400
                .as_deref()
                .and_then(|u| snap.cover_paths.get(u).cloned())
                .or_else(|| {
                    track
                        .cover_url(200)
                        .and_then(|u| snap.cover_paths.get(&u).cloned())
                })
                .or_else(|| st.current_cover_path.clone())
                .or_else(|| snap.current_cover_path.clone())
        };
        Some((resolved_cover, url400))
    } else {
        None
    };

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
    cover_lookup
}

#[allow(dead_code)]
pub(crate) fn sync_state(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    st: &PlayerUiState,
) {
    if let Some((resolved, url400)) = sync_state_locked(ui, cx, state, st) {
        let resolved = resolved.or_else(|| url400.as_deref().and_then(visible_cover));
        super::apply_queue_now_cover(ui, cx, resolved);
    }
}

pub(crate) fn sync(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    core: Option<&PlayerCore>,
) {
    if let Some(core) = core {
        let cover_lookup = {
            let st = core.state.read();
            sync_state_locked(ui, cx, state, &st)
        };
        if let Some((resolved, url400)) = cover_lookup {
            let resolved = resolved.or_else(|| url400.as_deref().and_then(visible_cover));
            super::apply_queue_now_cover(ui, cx, resolved);
        }
    } else if state.route == NavRoute::Queue {
        let (count, show_played) = {
            let snap = render_snapshot().read();
            let count = MobileState::visible_queue_range(
                snap.queue_entries.len(),
                snap.queue_index,
                snap.queue_has_current,
                snap.queue_show_played,
            )
            .len();
            (count, snap.queue_show_played)
        };
        ui.view(cx, ids!(btn_queue_more)).set_visible(cx, false);
        ui.view(cx, ids!(btn_queue_dj)).set_visible(cx, false);
        ui.view(cx, ids!(queue_now)).set_visible(cx, false);
        ui.view(cx, ids!(btn_queue_upcoming)).set_visible(cx, false);
        ui.view(cx, ids!(btn_queue_transport)).set_visible(cx, false);
        ui.label(cx, ids!(queue_now_state)).set_text(cx, "");
        ui.label(cx, ids!(queue_now_title)).set_text(cx, "");
        ui.label(cx, ids!(queue_now_artist)).set_text(cx, "");
        super::apply_queue_now_cover(ui, cx, None);
        ui.label(cx, ids!(queue_list_title)).set_text(
            cx,
            if show_played {
                "Уже прозвучали"
            } else {
                "Далее"
            },
        );
        ui.label(cx, ids!(queue_count_label))
            .set_text(cx, &plural_ru(count, "трек", "трека", "треков"));
    }
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    ui.label(cx, ids!(queue_title))
        .set_text_color(cx, palette.text_primary);
    ui.label(cx, ids!(btn_queue_dj.dj_btn_label))
        .set_text_color(cx, palette.accent_primary);
    ui.label(cx, ids!(queue_now_state))
        .set_text_color(cx, palette.text_muted);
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
    ui.label(cx, ids!(queue_now_title))
        .set_text_color(cx, palette.text_primary);
    ui.label(cx, ids!(queue_now_artist))
        .set_text_color(cx, palette.text_secondary);
    crate::widgets::primitives::set_vector_tint(
        cx,
        ui.widget(cx, ids!(queue_play_icon.icon)),
        palette.text_primary,
    );
    crate::widgets::primitives::set_vector_tint(
        cx,
        ui.widget(cx, ids!(queue_pause_icon.icon)),
        palette.text_primary,
    );
    tint_with_border(
        cx,
        ui.widget(cx, ids!(queue_form)),
        palette.bg_card,
        palette.border_subtle,
    );
    ui.label(cx, ids!(queue_form_kicker))
        .set_text_color(cx, palette.text_muted);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(queue_name)),
        palette.bg_input,
        palette.border_subtle,
    );
    let mut input = ui.widget(cx, ids!(queue_name.input));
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

    ui.label(cx, ids!(queue_list_title))
        .set_text_color(cx, palette.text_muted);
    ui.label(cx, ids!(queue_count_label))
        .set_text_color(cx, palette.text_muted);
    tint(cx, ui.widget(cx, ids!(queue_divider)), palette.border_subtle);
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
        if let Some(switch_action) = &entry.alt_switch_action
            && tapped(item.widget(cx, ids!(btn_row_source_switch)), actions, cx)
        {
            return vec![switch_action.clone()];
        }
        let swipe = contact(item.widget(cx, ids!(row_pad)), actions);
        let trailing = entry.can_like
            || entry.yt_versions_track.is_some()
            || matches!(entry.action, EntryAction::JumpQueue { .. });
        let more = trailing
            && (matches!(swipe, Contact::Left | Contact::Right | Contact::LongPress)
                || tapped(item.widget(cx, ids!(more_hit)), actions, cx));
        let like_tap = entry.can_like && tapped(item.widget(cx, ids!(like_hit)), actions, cx);
        if more || like_tap {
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
