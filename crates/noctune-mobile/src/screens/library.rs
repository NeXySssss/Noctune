//! Library screen: Likes, Playlists/Folders, Offline, History, opened playlist view, and folder manager.

use crate::gestures::Contact;
use crate::runtime;
use crate::state::{
    ChoiceEntry, ChoiceValue, EntryAction, LibraryMode, LibrarySubTab, MobileState, NavRoute,
    UiAction, plural_ru, render_snapshot,
};
use crate::theme::ThemePalette;
use crate::widgets::{contact, set_seg_active, tapped, tint, tint_with_border};
use makepad_widgets::*;
use noctune_core::{JamRole, PlayerCore};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.LibraryPage = View{
        visible: false
        width: Fill height: Fill
        flow: Down spacing: 0

        ScreenBar{
            padding: Inset{left: 16 right: 16}
            btn_lib_back := HeaderIcon{
                visible: false
                IconBack{}
                press_pad.a11y_name: "Назад"
            }
            lib_header_label := ScreenTitle{
                text: "Медиатека"
                draw_text.text_style: theme.font_bold{font_size: 23.0}
            }
            lib_count_label := Label{
                width: Fit padding: 0
                max_lines: 1
                text: ""
                draw_text.color: #x8e8e9a
                draw_text.text_style: theme.font_regular{font_size: 12.5}
            }
        }

        View{
            width: Fill height: 58
            padding: Inset{left: 8 right: 8 top: 0 bottom: 10}
            flow: Right spacing: 2
            btn_lib_likes := SegChip{ idle.padding: Inset{left: 4 right: 4} active.padding: Inset{left: 4 right: 4} idle.lbl.text: "Любимые" active.lbl.text: "Любимые" press_pad.a11y_name: "Любимые" }
            Filler{}
            btn_lib_playlists := SegChip{ idle.padding: Inset{left: 4 right: 4} active.padding: Inset{left: 4 right: 4} idle.lbl.text: "Плейлисты" active.lbl.text: "Плейлисты" press_pad.a11y_name: "Плейлисты" }
            Filler{}
            btn_lib_offline := SegChip{ idle.padding: Inset{left: 4 right: 4} active.padding: Inset{left: 4 right: 4} idle.lbl.text: "Офлайн" active.lbl.text: "Офлайн" press_pad.a11y_name: "Офлайн" }
            Filler{}
            btn_lib_history := SegChip{ idle.padding: Inset{left: 4 right: 4} active.padding: Inset{left: 4 right: 4} idle.lbl.text: "История" active.lbl.text: "История" press_pad.a11y_name: "История" }
        }

        folder_controls := RoundedView{
            visible: false width: Fill height: Fit
            margin: Inset{left: 16 right: 16 bottom: 10}
            padding: Inset{left: 12 right: 12 top: 12 bottom: 12}
            draw_bg.color: #x161618
            draw_bg.border_radius: 7.0
            draw_bg.border_size: 1.0
            draw_bg.border_color: #x22222c
            flow: Down spacing: 8
            folder_input := TextField{
                input.empty_text: "Название папки"
            }
            btn_folder_save := AccentBtn{
                width: Fill height: 48
                content.label.text: "Создать папку"
            }
        }

        remove_empty_folder := DestructiveBtn{
            visible: false width: Fill height: 48
            margin: Inset{left: 16 right: 16 bottom: 10}
            content.label.text: "Удалить пустую папку"
        }

        library_controls := View{
            width: Fill height: Fit
            padding: Inset{left: 16 right: 16 top: 0 bottom: 10}
            flow: Right spacing: 8
            btn_lib_play := AccentBtn{
                width: Fill height: 48
                content.label.visible: false
                content.label.text: ""
                content +: {
                    flow: Right spacing: 6 align: Align{y: 0.5}
                    lib_play_dark := View{ visible: true width: Fit height: Fit IconPlayDark{} }
                    lib_play_light := View{ visible: false width: Fit height: Fit IconPlayWhite{} }
                    lib_play_label := Label{
                        padding: 0
                        text: "Слушать"
                        draw_text.color: #x08080a
                        draw_text.text_style: theme.font_bold{font_size: 13.5}
                    }
                }
                press_pad.a11y_name: "Слушать"
            }
            btn_lib_mix := SubtleBtn{
                width: Fill height: 48
                content.label.text: "Режимы"
                press_pad.a11y_name: "Режимы воспроизведения"
            }
        }

        library_list := LibraryList{}
    }
}

pub(crate) fn discard_folder_input(ui: &WidgetRef, cx: &mut Cx) {
    ui.text_input(cx, ids!(folder_input.input)).set_text(cx, "");
    cx.set_key_focus(Area::Empty);
    cx.hide_text_ime();
}

pub(crate) fn clear_folder_input(ui: &WidgetRef, cx: &mut Cx) {
    ui.text_input(cx, ids!(folder_input.input)).set_text(cx, "");
}

pub(crate) fn has_back_button(ui: &WidgetRef, cx: &mut Cx) -> bool {
    ui.view(cx, ids!(btn_lib_back)).visible()
}

pub(crate) fn go_back(ui: &WidgetRef, cx: &mut Cx, state: &mut MobileState) -> Vec<UiAction> {
    discard_folder_input(ui, cx);
    if state.moving_playlist.take().is_some() {
        return vec![UiAction::RebuildLists, UiAction::SyncUi];
    }
    if state.opened_playlist.is_none() && state.folder.take().is_some() {
        return vec![UiAction::RebuildLists, UiAction::SyncUi];
    }
    if state.return_to_search {
        state.return_to_search = false;
        state.opened_playlist = None;
        return vec![UiAction::Navigate(NavRoute::Search)];
    }
    state.opened_playlist = None;
    vec![UiAction::RebuildLists, UiAction::SyncUi]
}

fn show_library_section(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    section: LibrarySubTab,
) -> Vec<UiAction> {
    let list = ui.portal_list(cx, ids!(library_list.list));
    discard_folder_input(ui, cx);
    let old = state.active_lib_sub() as usize;
    if state.opened_playlist.is_none() && state.folder.is_none() {
        if let Some(inner) = list.borrow() {
            state.lib_positions[old] = (inner.first_id(), inner.first_scroll());
        }
    }
    state.moving_playlist = None;
    state.folder = None;
    state.return_to_search = false;
    state.opened_playlist = None;
    state.lib_sub = section;
    if let Some(core) = runtime::get_core() {
        let st = core.state.read();
        state.rebuild_lists(&st);
    }
    let (index, offset) = state.lib_positions[section as usize];
    let max = render_snapshot()
        .read()
        .library_entries
        .len()
        .saturating_sub(1);
    list.stop_scrolling();
    list.set_first_id_and_scroll(index.min(max), offset);
    vec![UiAction::SyncUi]
}

fn play_library(state: &MobileState, mode: LibraryMode) -> Vec<UiAction> {
    let Some(core) = runtime::get_core() else {
        return Vec::new();
    };
    if core.state.read().jam.role == JamRole::Guest {
        return vec![UiAction::ShowToast(
            "Воспроизведением управляет ведущий Jam".into(),
        )];
    }
    let tracks = state
        .opened_playlist
        .as_ref()
        .map(|(_, t)| t.clone())
        .unwrap_or_else(|| {
            let st = core.state.read();
            match state.active_lib_sub() {
                LibrarySubTab::Likes => st.liked_tracks.clone(),
                LibrarySubTab::Offline => {
                    st.offline_tracks.iter().map(|(t, _)| t.clone()).collect()
                }
                LibrarySubTab::History => st.history_tracks.clone(),
                LibrarySubTab::Playlists => Vec::new(),
            }
        });
    if tracks.is_empty() {
        return vec![UiAction::ShowToast("Здесь пока нет треков".into())];
    }
    runtime::spawn(async move {
        match mode {
            LibraryMode::Random => core.play_queue_shuffled(tracks).await,
            LibraryMode::Smart => core.play_queue_smart_shuffle(tracks, None).await,
            LibraryMode::Dj => core.play_queue_dj_mix(tracks, 0).await,
            LibraryMode::Play => core.play_queue(tracks, 0, false).await,
        }
    });
    Vec::new()
}

pub(crate) fn play_mode(state: &MobileState, mode: LibraryMode) -> Vec<UiAction> {
    play_library(state, mode)
}

pub(crate) fn sync(ui: &WidgetRef, cx: &mut Cx, state: &MobileState, core: Option<&PlayerCore>) {
    let empty_message = match state.active_lib_sub() {
        _ if state.moving_playlist.is_some() => {
            "Назовите папку. Плейлист переместится после создания."
        }
        _ if state.opened_playlist.is_some() => "В этой подборке нет доступных треков",
        LibrarySubTab::Likes => "Отметьте трек сердечком, чтобы он появился здесь",
        LibrarySubTab::Playlists => "Здесь появятся ваши плейлисты и папки",
        LibrarySubTab::Offline => "Скачайте трек через меню ⋯, чтобы слушать без интернета",
        LibrarySubTab::History => "Здесь появятся треки, которые вы слушали",
    };
    let entry_count = {
        let mut snap = render_snapshot().write();
        snap.library_empty_message = empty_message;
        snap.library_entries.len()
    };

    let opened_pl_title = state
        .opened_playlist
        .as_ref()
        .map(|(title, _)| title.clone());
    let active_sub = state.active_lib_sub();

    set_seg_active(
        ui,
        cx,
        ids!(btn_lib_likes),
        opened_pl_title.is_none() && active_sub == LibrarySubTab::Likes,
    );
    set_seg_active(
        ui,
        cx,
        ids!(btn_lib_playlists),
        opened_pl_title.is_none() && active_sub == LibrarySubTab::Playlists,
    );
    set_seg_active(
        ui,
        cx,
        ids!(btn_lib_offline),
        opened_pl_title.is_none() && active_sub == LibrarySubTab::Offline,
    );
    set_seg_active(
        ui,
        cx,
        ids!(btn_lib_history),
        opened_pl_title.is_none() && active_sub == LibrarySubTab::History,
    );

    let (guest, in_folder_name, empty_folder) = if let Some(core) = core {
        let st = core.state.read();
        let guest = st.jam.role == JamRole::Guest;
        let folder_name = st
            .settings
            .folders
            .iter()
            .find(|f| Some(&f.id) == state.folder.as_ref())
            .map(|f| f.name.clone());
        let empty = st
            .settings
            .folders
            .iter()
            .any(|f| Some(&f.id) == state.folder.as_ref() && f.items.is_empty());
        (guest, folder_name, empty)
    } else {
        (false, None, false)
    };

    ui.view(cx, ids!(library_controls)).set_visible(
        cx,
        !guest
            && entry_count > 0
            && (opened_pl_title.is_some() || active_sub != LibrarySubTab::Playlists),
    );
    let browsing = active_sub == LibrarySubTab::Playlists && opened_pl_title.is_none();
    let choosing = state.moving_playlist.is_some();
    let in_folder = state.folder.is_some() && !choosing;
    ui.view(cx, ids!(folder_controls)).set_visible(cx, browsing);
    ui.view(cx, ids!(remove_empty_folder))
        .set_visible(cx, browsing && in_folder && empty_folder);
    ui.label(cx, ids!(btn_folder_save.label)).set_text(
        cx,
        if in_folder {
            "Переименовать"
        } else {
            "Создать папку"
        },
    );

    let count_text = if entry_count == 0 {
        String::new()
    } else if opened_pl_title.is_some() || active_sub != LibrarySubTab::Playlists {
        plural_ru(entry_count, "трек", "трека", "треков")
    } else {
        plural_ru(entry_count, "элемент", "элемента", "элементов")
    };
    ui.label(cx, ids!(lib_count_label))
        .set_text(cx, &count_text);

    if let Some(pl_title) = opened_pl_title {
        ui.view(cx, ids!(btn_lib_back)).set_visible(cx, true);
        ui.label(cx, ids!(lib_header_label)).set_text(cx, &pl_title);
    } else {
        ui.view(cx, ids!(btn_lib_back))
            .set_visible(cx, browsing && (in_folder || choosing));
        let sub_lbl = match active_sub {
            LibrarySubTab::Playlists if choosing => "Новая папка".to_owned(),
            LibrarySubTab::Playlists => in_folder_name.unwrap_or_else(|| "Медиатека".to_owned()),
            _ => "Медиатека".to_owned(),
        };
        ui.label(cx, ids!(lib_header_label)).set_text(cx, &sub_lbl);
    }
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    ui.label(cx, ids!(lib_header_label))
        .set_text_color(cx, palette.text_primary);
    ui.label(cx, ids!(lib_count_label))
        .set_text_color(cx, palette.text_muted);

    for id in [
        ids!(btn_lib_likes),
        ids!(btn_lib_playlists),
        ids!(btn_lib_offline),
        ids!(btn_lib_history),
    ] {
        let chip = ui.view(cx, id);
        chip.label(cx, ids!(idle.lbl))
            .set_text_color(cx, palette.text_secondary);
        chip.label(cx, ids!(active.lbl))
            .set_text_color(cx, palette.accent_primary);
        tint(
            cx,
            chip.widget(cx, ids!(active.indicator_wrap.indicator)),
            palette.accent_primary,
        );
    }

    tint_with_border(
        cx,
        ui.widget(cx, ids!(folder_controls)),
        palette.bg_card,
        palette.border_subtle,
    );
    tint_with_border(
        cx,
        ui.widget(cx, ids!(folder_input)),
        palette.bg_input,
        palette.border_subtle,
    );
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_folder_save)),
        palette.accent_primary,
        palette.accent_hover,
    );
    ui.label(cx, ids!(btn_folder_save.label))
        .set_text_color(cx, palette.on_accent);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(remove_empty_folder)),
        palette.danger_bg,
        palette.danger_fg,
    );
    ui.label(cx, ids!(remove_empty_folder.label))
        .set_text_color(cx, palette.danger_fg);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_lib_play)),
        palette.accent_primary,
        palette.accent_hover,
    );
    ui.label(cx, ids!(btn_lib_play.lib_play_label))
        .set_text_color(cx, palette.on_accent);
    let light_ink = palette.on_accent_hex == 0xffffff;
    ui.view(cx, ids!(btn_lib_play.lib_play_dark))
        .set_visible(cx, !light_ink);
    ui.view(cx, ids!(btn_lib_play.lib_play_light))
        .set_visible(cx, light_ink);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_lib_mix)),
        palette.bg_hover,
        palette.border_subtle,
    );
    ui.label(cx, ids!(btn_lib_mix.label))
        .set_text_color(cx, palette.text_primary);
}

pub(crate) fn handle_actions(
    ui: &WidgetRef,
    cx: &mut Cx,
    actions: &Actions,
    state: &mut MobileState,
) -> Vec<UiAction> {
    let mut out = Vec::new();
    let core = runtime::get_core();

    if tapped(ui.widget(cx, ids!(btn_lib_back)), actions, cx) {
        return go_back(ui, cx, state);
    }

    for (id, section) in [
        (ids!(btn_lib_likes), LibrarySubTab::Likes),
        (ids!(btn_lib_playlists), LibrarySubTab::Playlists),
        (ids!(btn_lib_offline), LibrarySubTab::Offline),
        (ids!(btn_lib_history), LibrarySubTab::History),
    ] {
        if tapped(ui.widget(cx, id), actions, cx) {
            return show_library_section(ui, cx, state, section);
        }
    }

    if tapped(ui.widget(cx, ids!(remove_empty_folder)), actions, cx) {
        if let (Some(core), Some(id)) = (core.as_ref(), state.folder.take()) {
            core.mutate_settings(|cfg| cfg.folders.retain(|f| f.id != id || !f.items.is_empty()));
            out.push(UiAction::RebuildLists);
            out.push(UiAction::SyncUi);
        }
        return out;
    }

    let folder_save = tapped(ui.widget(cx, ids!(btn_folder_save)), actions, cx)
        || ui
            .text_input(cx, ids!(folder_input.input))
            .returned(actions)
            .is_some();
    if folder_save {
        let name = ui
            .text_input(cx, ids!(folder_input.input))
            .text()
            .trim()
            .to_owned();
        if name.is_empty() {
            out.push(UiAction::ShowToast("Введите название папки".into()));
        } else if let Some(core) = core.as_ref() {
            let mut selected = state.folder.clone();
            let moving = state.moving_playlist.take();
            core.mutate_settings(|s| {
                if moving.is_none()
                    && let Some(f) = s
                        .folders
                        .iter_mut()
                        .find(|f| Some(&f.id) == selected.as_ref())
                {
                    f.name = name;
                } else {
                    selected = Some(s.create_folder(&name, moving).id);
                }
            });
            state.folder = selected;
            discard_folder_input(ui, cx);
            out.push(UiAction::RebuildLists);
            out.push(UiAction::SyncUi);
        }
        return out;
    }

    if tapped(ui.widget(cx, ids!(btn_lib_mix)), actions, cx) {
        if core
            .as_ref()
            .is_some_and(|c| c.state.read().jam.role == JamRole::Guest)
        {
            out.push(UiAction::ShowToast(
                "Воспроизведением управляет ведущий Jam".into(),
            ));
            return out;
        }
        out.push(UiAction::OpenChoices {
            title: "Как слушать".into(),
            hint: String::new(),
            options: vec![
                ChoiceEntry::new(
                    ChoiceValue::Library(LibraryMode::Random),
                    "В случайном порядке",
                    false,
                ),
                ChoiceEntry::new(
                    ChoiceValue::Library(LibraryMode::Smart),
                    "Умный микс",
                    false,
                ),
                ChoiceEntry::new(
                    ChoiceValue::Library(LibraryMode::Dj),
                    "DJ-сет с переходами",
                    false,
                ),
            ],
        });
        return out;
    }

    if tapped(ui.widget(cx, ids!(btn_lib_play)), actions, cx) {
        return play_library(state, LibraryMode::Play);
    }

    let entries = render_snapshot().read().library_entries.clone();
    let list = ui
        .widget(cx, ids!(library_list))
        .portal_list(cx, ids!(list));
    for (item_id, item) in list.items_with_actions(actions) {
        let Some(entry) = entries.get(item_id) else {
            continue;
        };
        let swipe = contact(item.widget(cx, ids!(row_pad)), actions);
        let trailing = entry.can_like || matches!(entry.action, EntryAction::FiledPlaylist { .. });
        let more = trailing
            && (matches!(swipe, Contact::Left | Contact::Right | Contact::LongPress)
                || tapped(item.widget(cx, ids!(more_hit)), actions, cx));
        if more {
            if let EntryAction::FiledPlaylist {
                owner_uid,
                kind,
                title,
            } = &entry.action
            {
                if let Some(core) = core.as_ref() {
                    let source = format!("pl:{owner_uid}:{kind}");
                    let st = core.state.read();
                    let current = st.settings.item_folder_id(&source);
                    let mut options = vec![ChoiceEntry::new(
                        ChoiceValue::MovePlaylist(source.clone(), None),
                        "Без папки",
                        current.is_none(),
                    )];
                    options.extend(st.settings.folders.iter().map(|folder| {
                        ChoiceEntry::new(
                            ChoiceValue::MovePlaylist(source.clone(), Some(folder.id.clone())),
                            folder.name.clone(),
                            current == Some(folder.id.as_str()),
                        )
                    }));
                    options.push(ChoiceEntry::new(
                        ChoiceValue::NewPlaylistFolder(source),
                        "Новая папка…",
                        false,
                    ));
                    out.push(UiAction::OpenChoices {
                        title: "Переместить плейлист".into(),
                        hint: title.clone(),
                        options,
                    });
                }
                return out;
            }
        }
        if more || tapped(item.widget(cx, ids!(like_hit)), actions, cx) {
            let track = match &entry.action {
                EntryAction::PlayTrackInList { tracks, index } => tracks.get(*index).cloned(),
                _ => None,
            };
            if let Some(track) = track {
                if more {
                    out.push(UiAction::OpenTrackActions { track, slot: None });
                } else if let Some(core) = core.as_ref() {
                    if core.state.read().jam.role == JamRole::Guest {
                        out.push(UiAction::ShowToast(
                            "В Jam ведёт хост. Добавьте трек через •••".into(),
                        ));
                    } else {
                        let c = core.clone();
                        runtime::spawn(async move {
                            c.toggle_like_track(track).await;
                        });
                    }
                }
                return out;
            }
        } else if swipe == Contact::Tap {
            out.push(UiAction::ExecuteEntry(entry.action.clone()));
            return out;
        }
    }

    out
}
