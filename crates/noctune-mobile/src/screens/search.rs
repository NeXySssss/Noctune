//! Search screen (M9 Monolith): frameless search field, 4 underlined category tabs, status header, and `SearchList`.

#[path = "classic/search.rs"]
pub(crate) mod classic;

use crate::gestures::Contact;
use crate::runtime;
use crate::state::{render_snapshot, ChoiceEntry, ChoiceValue, EntryAction, MobileState, UiAction};
use crate::theme::ThemePalette;
use crate::widgets::{contact, set_seg_active, tapped, tint};
use makepad_widgets::*;
use noctune_core::{JamRole, PlayerCore};
use std::sync::Arc;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.SearchPage = SolidView{
        visible: false
        width: Fill height: Fill
        flow: Down spacing: 0
        draw_bg.color: #x08080a

        ScreenBar{
            padding: Inset{left: 16 right: 24}
            btn_search_back := HeaderIcon{
                visible: false
                IconBack{}
                press_pad.a11y_name: "Назад"
            }
            search_title := ScreenTitle{
                padding: Inset{left: 8}
                text: "Поиск"
                draw_text.color: #xf3efe8
                draw_text.text_style: theme.font_bold{font_size: 20.0}
            }
        }

        // Frameless bottom-bordered search bar in Monolith, crisp rounded card pill in LiquidGlass
        search_bar_card := RoundedView{
            width: Fill height: Fit
            margin: Inset{left: 24 right: 24 top: 2 bottom: 6}
            flow: Down spacing: 0
            draw_bg.color: #x00000000
            draw_bg.border_radius: 0.0
            draw_bg.border_size: 0.0
            draw_bg.border_color: #x00000000

            View{
                width: Fill height: 48
                flow: Right spacing: 10 align: Align{y: 0.5}
                IconSearch{}
                search_field := TextField{
                    width: Fill height: 48
                    padding: 0
                    input.empty_text: "Трек, артист или альбом"
                    input.return_key_type: Search
                    underline.visible: false
                }
                btn_search_clear := HeaderIcon{
                    visible: false
                    width: 48 height: 48
                    IconClose{}
                    press_pad.a11y_name: "Очистить"
                }
            }
            search_underline := SolidView{
                width: Fill height: 1
                draw_bg.color: #xffffff1c
            }
        }

        // 4 frameless underlined category tabs over continuous 1dp baseline
        View{
            width: Fill height: 48
            margin: Inset{left: 20 right: 20}
            flow: Overlay

            search_tabs_baseline_wrap := View{
                width: Fill height: Fill align: Align{y: 1.0}
                search_tabs_baseline := SolidView{ width: Fill height: 1 draw_bg.color: #xffffff0f }
            }

            View{
                width: Fill height: 48
                flow: Right spacing: 0 align: Align{y: 0.5}
                filter_0 := SegChip{
                    idle.base_wrap.visible: false active.base_wrap.visible: false
                    idle.padding: Inset{left: 0 right: 2} active.padding: Inset{left: 0 right: 2}
                    idle.lbl.draw_text.text_style: theme.font_regular{font_size: 9.0}
                    active.lbl.draw_text.text_style: theme.font_bold{font_size: 9.0}
                    idle.lbl.text: "Треки" active.lbl.text: "Треки"
                    press_pad.a11y_name: "Треки"
                }
                Filler{}
                filter_1 := SegChip{
                    idle.base_wrap.visible: false active.base_wrap.visible: false
                    idle.padding: Inset{left: 2 right: 2} active.padding: Inset{left: 2 right: 2}
                    idle.lbl.draw_text.text_style: theme.font_regular{font_size: 9.0}
                    active.lbl.draw_text.text_style: theme.font_bold{font_size: 9.0}
                    idle.lbl.text: "Артисты" active.lbl.text: "Артисты"
                    press_pad.a11y_name: "Артисты"
                }
                Filler{}
                filter_2 := SegChip{
                    idle.base_wrap.visible: false active.base_wrap.visible: false
                    idle.padding: Inset{left: 2 right: 2} active.padding: Inset{left: 2 right: 2}
                    idle.lbl.draw_text.text_style: theme.font_regular{font_size: 9.0}
                    active.lbl.draw_text.text_style: theme.font_bold{font_size: 9.0}
                    idle.lbl.text: "Альбомы" active.lbl.text: "Альбомы"
                    press_pad.a11y_name: "Альбомы"
                }
                Filler{}
                filter_3 := SegChip{
                    idle.base_wrap.visible: false active.base_wrap.visible: false
                    idle.padding: Inset{left: 2 right: 0} active.padding: Inset{left: 2 right: 0}
                    idle.lbl.draw_text.text_style: theme.font_regular{font_size: 9.0}
                    active.lbl.draw_text.text_style: theme.font_bold{font_size: 9.0}
                    idle.lbl.text: "Плейлисты" active.lbl.text: "Плейлисты"
                    press_pad.a11y_name: "Плейлисты"
                }
            }
        }

        search_status_label := Label{
            visible: false
            width: Fill
            padding: Inset{left: 24 right: 24 top: 12 bottom: 4}
            max_lines: 1 text_overflow: Ellipsis
            text: ""
            draw_text.color: #x8a8680
            draw_text.text_style: theme.font_code{font_size: 8.25}
        }

        search_list := SearchList{}
    }
}

pub(crate) fn query_text(ui: &WidgetRef, cx: &mut Cx) -> String {
    ui.text_input(cx, ids!(search_field.input)).text()
}

pub(crate) fn set_query_text(ui: &WidgetRef, cx: &mut Cx, text: &str) {
    ui.text_input(cx, ids!(search_field.input))
        .set_text(cx, text);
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
    state.invalidate_search_request();
    state.search_resp = None;
    state.unified_search = None;
    state.search_pages = [0; 4];
    state.search_exhausted = [false; 4];
    state.yt_search_tabs_fetched = [false; 4];
    state.search_loading_more = false;
    ui.text_input(cx, ids!(search_field.input)).set_text(cx, "");
    ui.view(cx, ids!(btn_search_clear)).set_visible(cx, false);
    ui.view(cx, ids!(btn_search_back))
        .set_visible(cx, state.interface == crate::state::MobileInterface::Classic);
    ui.label(cx, ids!(search_status_label)).set_visible(cx, false);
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

pub(crate) fn search_placeholder(mode: noctune_cache::MusicProviderMode) -> &'static str {
    match mode {
        noctune_cache::MusicProviderMode::YoutubeOnly => "Поиск в YouTube Music",
        noctune_cache::MusicProviderMode::Hybrid => "Трек, артист или альбом (ЯМ + YT)",
        noctune_cache::MusicProviderMode::YandexOnly => "Трек, артист или альбом",
    }
}

pub(crate) fn sync_search_placeholder(
    ui: &WidgetRef,
    cx: &mut Cx,
    mode: noctune_cache::MusicProviderMode,
) {
    let placeholder = search_placeholder(mode);
    let input = ui.text_input(cx, ids!(search_field.input));
    let needs_update = input
        .borrow()
        .is_some_and(|ti| ti.empty_text() != placeholder);
    if needs_update {
        let mut ti_w = ui.widget(cx, ids!(search_field.input));
        script_apply_eval!(cx, ti_w, {
            empty_text: #(placeholder)
        });
    }
}

pub(crate) fn format_search_status(
    q_up: &str,
    in_progress: bool,
    has_entries: bool,
    mode: noctune_cache::MusicProviderMode,
    unified_active: bool,
) -> String {
    if in_progress {
        format!("ИЩЕМ «{q_up}»…")
    } else if has_entries {
        if mode.is_youtube_only() {
            format!("YOUTUBE MUSIC ПО ЗАПРОСУ «{q_up}»")
        } else if mode.is_hybrid() && unified_active {
            format!("YM + YT ПО ЗАПРОСУ «{q_up}»")
        } else {
            format!("НАЙДЕНО ПО ЗАПРОСУ «{q_up}»")
        }
    } else {
        format!("ПО ЗАПРОСУ «{q_up}» НИЧЕГО НЕ НАЙДЕНО")
    }
}

pub(crate) fn sync(ui: &WidgetRef, cx: &mut Cx, state: &MobileState, core: Option<&PlayerCore>) {
    if state.interface == crate::state::MobileInterface::Classic {
        classic::sync(ui, cx, state, core);
        // Classic Search is pushed from Home: always keep its Back button visible.
        ui.view(cx, ids!(btn_search_back)).set_visible(cx, true);
        return;
    }
    let mode = core
        .map(|c| c.state.read().settings.effective_provider_mode())
        .unwrap_or(state.provider_mode);
    sync_search_placeholder(ui, cx, mode);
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

    let input_text = ui.text_input(cx, ids!(search_field.input)).text();
    let has_text = !input_text.is_empty();
    ui.view(cx, ids!(btn_search_clear))
        .set_visible(cx, has_text);
    // Monolith / LiquidGlass Search is a root bottom-nav tab: clearing uses `btn_search_clear` (X).
    ui.view(cx, ids!(btn_search_back)).set_visible(cx, false);

    let (palette, in_progress, has_response, has_entries) = {
        let snap = render_snapshot().read();
        (
            snap.palette,
            snap.search_in_progress,
            snap.search_has_response,
            !snap.search_entries.is_empty(),
        )
    };

    tint(
        cx,
        ui.widget(cx, ids!(search_underline)),
        if has_text {
            palette.accent_primary
        } else {
            palette.hairline_hi
        },
    );

    let q_trimmed = if !state.search_query.trim().is_empty() {
        state.search_query.trim()
    } else {
        input_text.trim()
    };
    let show_status = !q_trimmed.is_empty() && (in_progress || has_response);
    let status_lbl = ui.label(cx, ids!(search_status_label));
    status_lbl.set_visible(cx, show_status);
    if show_status {
        let q_up = q_trimmed.to_uppercase();
        let unified_active = state
            .unified_search
            .as_ref()
            .is_some_and(|u| u.query.trim().eq_ignore_ascii_case(q_trimmed));
        let text = format_search_status(&q_up, in_progress, has_entries, mode, unified_active);
        status_lbl.set_text(cx, &text);
    }
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    if crate::screens::is_classic(ui, cx) {
        classic::apply_palette(ui, cx, palette);
        return;
    }
    tint(cx, ui.widget(cx, ids!(page_search)), palette.bg_outer);
    ui.label(cx, ids!(search_title))
        .set_text_color(cx, palette.text_primary);
    ui.label(cx, ids!(search_status_label))
        .set_text_color(cx, palette.text_muted);
    tint(
        cx,
        ui.widget(cx, ids!(search_underline)),
        palette.hairline_hi,
    );
    let mut bar_card = ui.widget(cx, ids!(search_bar_card));
    if palette.is_liquid_glass {
        let border = crate::theme::srgba(0xffffff, 0.12);
        script_apply_eval!(cx, bar_card, {
            draw_bg +: {
                color: #(palette.bg_card)
                border_radius: 12.0
                border_size: 1.0
                border_color: #(border)
            }
        });
        if let Some(mut v) = bar_card.as_view().borrow_mut() {
            v.layout.padding = Inset {
                top: 0.0,
                right: 4.0,
                bottom: 0.0,
                left: 12.0,
            };
        }
        ui.view(cx, ids!(search_underline)).set_visible(cx, false);
        tint(cx, ui.widget(cx, ids!(search_tabs_baseline)), Vec4f::default());
    } else {
        script_apply_eval!(cx, bar_card, {
            draw_bg +: {
                color: #(Vec4f::default())
                border_radius: 0.0
                border_size: 0.0
                border_color: #(Vec4f::default())
            }
        });
        if let Some(mut v) = bar_card.as_view().borrow_mut() {
            v.layout.padding = Inset::default();
        }
        ui.view(cx, ids!(search_underline)).set_visible(cx, true);
        tint(
            cx,
            ui.widget(cx, ids!(search_tabs_baseline)),
            palette.hairline,
        );
    }
    let mut input = ui.widget(cx, ids!(search_field.input));
    script_apply_eval!(cx, input, {
        draw_text +: { color: #(palette.ivory), color_empty: #(palette.text_muted) }
        draw_cursor +: { color: #(palette.accent_primary) }
    });
    for id in [
        ids!(filter_0),
        ids!(filter_1),
        ids!(filter_2),
        ids!(filter_3),
    ] {
        let chip = ui.widget(cx, id);
        crate::widgets::primitives::apply_seg_palette(cx, chip.clone(), palette);
        let hpad = if palette.is_liquid_glass { 8.0 } else { 2.0 };
        for sub in [ids!(idle) as &[LiveId], ids!(active)] {
            if let Some(mut v) = chip.view(cx, sub).borrow_mut() {
                v.layout.padding.left = hpad;
                v.layout.padding.right = hpad;
            }
        }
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
        state.invalidate_search_request();
        state.search_resp = None;
        state.unified_search = None;
        state.search_pages = [0; 4];
        state.search_exhausted = [false; 4];
        state.yt_search_tabs_fetched = [false; 4];
        state.search_loading_more = false;
        {
            let mut snap = render_snapshot().write();
            snap.search_entries = Arc::default();
            snap.search_failed = false;
            snap.search_in_progress = false;
            snap.search_has_response = false;
        }
        sync(ui, cx, state, None);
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
            let mode = runtime::get_core()
                .map(|c| c.provider_mode())
                .unwrap_or(state.provider_mode);
            let q = state.search_query.trim().to_owned();
            if mode.is_youtube_only() && !q.is_empty() && !state.yt_search_tabs_fetched[i] {
                let tab_empty = state.unified_search.as_ref().is_none_or(|u| match i {
                    0 => u.tracks.is_empty(),
                    1 => u.artists.is_empty(),
                    2 => u.albums.is_empty(),
                    3 => u.playlists.is_empty(),
                    _ => false,
                });
                if tab_empty || i != 0 {
                    state.yt_search_tabs_fetched[i] = true;
                    out.push(UiAction::FetchSearchCategory {
                        query: q,
                        filter_idx: i,
                    });
                }
            }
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
        if let Some(switch_action) = &entry.alt_switch_action {
            if tapped(item.widget(cx, ids!(btn_row_source_switch)), actions, cx) {
                out.push(switch_action.clone());
                return out;
            }
        }
        let swipe = contact(item.widget(cx, ids!(row_pad)), actions);
        let trailing = entry.can_like
            || entry.yt_versions_track.is_some()
            || matches!(
                entry.action,
                EntryAction::FiledPlaylist { .. } | EntryAction::PlayTrackInList { .. }
            );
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
        let like_tap = entry.can_like && tapped(item.widget(cx, ids!(like_hit)), actions, cx);
        if more || like_tap {
            let track = entry.yt_versions_track.clone().or_else(|| match &entry.action {
                EntryAction::PlayTrackInList { tracks, index } => tracks.get(*index).cloned(),
                _ => None,
            });
            if let Some(track) = track {
                if more {
                    out.push(UiAction::OpenTrackActions { track, slot: None });
                } else if let Some(core) = runtime::get_core() {
                    if core.state.read().jam.role == JamRole::Guest {
                        out.push(UiAction::ShowToast(
                            "В Jam ведёт хост. Добавьте трек через меню действий".into(),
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
