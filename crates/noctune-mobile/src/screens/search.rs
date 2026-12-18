//! Search screen with styled `TextField`, 48dp back/clear buttons, category `SegChip`s, and `SearchList`.

use crate::gestures::Contact;
use crate::runtime;
use crate::state::{ChoiceEntry, ChoiceValue, EntryAction, MobileState, UiAction, render_snapshot};
use crate::theme::ThemePalette;
use crate::widgets::{contact, set_seg_active, tapped, tint, tint_with_border};
use makepad_widgets::*;
use noctune_core::{JamRole, PlayerCore};
use std::sync::Arc;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.SearchPage = View{
        visible: false
        width: Fill height: Fill
        flow: Down spacing: 0

        ScreenBar{
            padding: Inset{left: 12 right: 16}
            btn_search_back := HeaderIcon{
                visible: false
                IconBack{}
                press_pad.a11y_name: "Назад"
            }
            search_title := ScreenTitle{
                text: "Поиск"
                draw_text.text_style: theme.font_bold{font_size: 25.0}
            }
        }

        search_field := TextField{
            width: Fill
            height: 52
            margin: Inset{left: 16 right: 16 top: 0 bottom: 4}
            padding: Inset{left: 14 right: 4}
            draw_bg.border_radius: 7.0
            input.empty_text: "Трек, артист или альбом"
            input.return_key_type: Search

            btn_search_clear := HeaderIcon{
                visible: false
                IconClose{}
                press_pad.a11y_name: "Очистить"
            }
        }

        View{
            width: Fill height: 54
            flow: Right spacing: 0
            padding: Inset{left: 12 right: 12}
            filter_0 := SegChip{ idle.lbl.text: "Треки" active.lbl.text: "Треки" press_pad.a11y_name: "Треки" }
            Filler{}
            filter_1 := SegChip{ idle.lbl.text: "Артисты" active.lbl.text: "Артисты" press_pad.a11y_name: "Артисты" }
            Filler{}
            filter_2 := SegChip{ idle.lbl.text: "Альбомы" active.lbl.text: "Альбомы" press_pad.a11y_name: "Альбомы" }
            Filler{}
            filter_3 := SegChip{ idle.lbl.text: "Плейлисты" active.lbl.text: "Плейлисты" press_pad.a11y_name: "Плейлисты" }
        }

        search_list := SearchList{}
    }
}

pub(crate) fn query_text(ui: &WidgetRef, cx: &mut Cx) -> String {
    ui.text_input(cx, ids!(search_field.input)).text()
}

pub(crate) fn has_clear_button(ui: &WidgetRef, cx: &mut Cx) -> bool {
    ui.view(cx, ids!(btn_search_clear)).visible()
}

pub(crate) fn reset_scroll(ui: &WidgetRef, cx: &mut Cx) {
    let list = ui.portal_list(cx, ids!(search_list.list));
    list.stop_scrolling();
    list.set_first_id_and_scroll(0, 0.0);
}

pub(crate) fn clear(ui: &WidgetRef, cx: &mut Cx, state: &mut MobileState) {
    state.search_query.clear();
    state.search_resp = None;
    ui.text_input(cx, ids!(search_field.input)).set_text(cx, "");
    ui.view(cx, ids!(btn_search_clear)).set_visible(cx, false);
    ui.view(cx, ids!(btn_search_back)).set_visible(cx, false);
    cx.set_key_focus(Area::Empty);
    cx.hide_text_ime();
    {
        let mut snap = render_snapshot().write();
        snap.search_entries = Arc::default();
        snap.search_in_progress = false;
        snap.search_failed = false;
        snap.search_has_response = false;
    }
    reset_scroll(ui, cx);
    ui.redraw(cx);
}

pub(crate) fn sync(ui: &WidgetRef, cx: &mut Cx, state: &MobileState, _core: Option<&PlayerCore>) {
    for (i, id) in [
        ids!(filter_0),
        ids!(filter_1),
        ids!(filter_2),
        ids!(filter_3),
    ]
    .into_iter()
    .enumerate()
    {
        set_seg_active(ui, cx, id, i == state.search_filter);
    }
    let has_text = !ui
        .text_input(cx, ids!(search_field.input))
        .text()
        .is_empty();
    ui.view(cx, ids!(btn_search_clear))
        .set_visible(cx, has_text);
    ui.view(cx, ids!(btn_search_back))
        .set_visible(cx, has_text || state.search_resp.is_some());
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    ui.label(cx, ids!(search_title))
        .set_text_color(cx, palette.text_primary);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(search_field)),
        palette.bg_input,
        palette.border_subtle,
    );
    for id in [
        ids!(filter_0),
        ids!(filter_1),
        ids!(filter_2),
        ids!(filter_3),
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
}

pub(crate) fn handle_actions(
    ui: &WidgetRef,
    cx: &mut Cx,
    actions: &Actions,
    state: &mut MobileState,
) -> Vec<UiAction> {
    let mut out = Vec::new();

    if tapped(ui.widget(cx, ids!(btn_search_back)), actions, cx) {
        out.push(UiAction::GoBack);
        return out;
    }

    if tapped(ui.widget(cx, ids!(btn_search_clear)), actions, cx) {
        out.push(UiAction::ClearSearch);
        return out;
    }

    let input = ui.text_input(cx, ids!(search_field.input));
    if input.changed(actions).is_some() {
        let text = input.text();
        state.search_query = text.clone();
        state.search_resp = None;
        {
            let mut snap = render_snapshot().write();
            snap.search_entries = Arc::default();
            snap.search_failed = false;
            snap.search_in_progress = false;
            snap.search_has_response = false;
        }
        ui.view(cx, ids!(btn_search_clear))
            .set_visible(cx, !text.is_empty());
        ui.view(cx, ids!(btn_search_back))
            .set_visible(cx, !text.is_empty());
        out.push(UiAction::ScheduleSearchDebounce);
        out.push(UiAction::Redraw);
        return out;
    }

    if input.returned(actions).is_some() {
        let q = input.text().trim().to_owned();
        cx.set_key_focus(Area::Empty);
        cx.hide_text_ime();
        if q.is_empty() {
            out.push(UiAction::ClearSearch);
        } else {
            out.push(UiAction::RequestSearch(q));
        }
        return out;
    }

    for (i, id) in [
        ids!(filter_0),
        ids!(filter_1),
        ids!(filter_2),
        ids!(filter_3),
    ]
    .into_iter()
    .enumerate()
    {
        if tapped(ui.widget(cx, id), actions, cx) {
            state.search_filter = i;
            reset_scroll(ui, cx);
            out.push(UiAction::RebuildLists);
            out.push(UiAction::SyncUi);
            return out;
        }
    }

    let entries = render_snapshot().read().search_entries.clone();
    let list = ui.widget(cx, ids!(search_list)).portal_list(cx, ids!(list));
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
                if let Some(core) = runtime::get_core() {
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
                } else if let Some(core) = runtime::get_core() {
                    if core.state.read().jam.role == JamRole::Guest {
                        out.push(UiAction::ShowToast(
                            "В Jam ведёт хост. Добавьте трек через •••".into(),
                        ));
                    } else {
                        runtime::spawn(async move {
                            core.toggle_like_track(track).await;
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
