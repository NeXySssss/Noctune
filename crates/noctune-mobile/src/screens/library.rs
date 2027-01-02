//! Library screen: M7 (Likes, Playlists/Folders + Vinyl Shelf, Offline, History) and M8 (Opened Playlist).

#[path = "classic/library.rs"]
pub(crate) mod classic;

use crate::gestures::Contact;
use crate::runtime;
use crate::state::{
    fmt_time, plural_ru, render_snapshot, ChoiceEntry, ChoiceValue, EntryAction, LibraryMode,
    LibrarySubTab, ListEntry, MobileState, NavRoute, UiAction,
};
use crate::theme::ThemePalette;
use crate::widgets::lists::visible_cover;
use crate::widgets::{contact, set_seg_active, tapped, tint};
use makepad_widgets::*;
use noctune_api::AudioQuality;
use noctune_core::{JamRole, PlayerCore};
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

thread_local! {
    static LOADED_PL_COVER: RefCell<Option<(WidgetUid, PathBuf)>> = const { RefCell::new(None) };
}

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.LibraryPage = SolidView{
        visible: false
        width: Fill height: Fill
        flow: Down spacing: 0
        draw_bg.color: #x08080a

        ScreenBar{
            padding: Inset{left: 12 right: 16}
            btn_lib_back := HeaderIcon{
                visible: false
                IconBack{}
                press_pad.a11y_name: "Назад"
            }
            lib_header_label := ScreenTitle{
                padding: Inset{left: 4}
                text: "Медиатека"
                draw_text.color: #xf3efe8
                draw_text.text_style: theme.font_bold{font_size: 18.0}
            }
            lib_opened_kicker := Label{
                visible: false
                width: Fill padding: Inset{right: 48}
                align: Align{x: 0.5}
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #x8a8680
                draw_text.text_style: theme.font_code{font_size: 8.25}
            }
            lib_count_label := Label{
                width: Fit padding: 0
                max_lines: 1
                text: ""
                draw_text.color: #x8a8680
                draw_text.text_style: theme.font_code{font_size: 8.25}
            }
        }

        // M7 4 frameless underlined sub-tabs (HIDDEN in M8 when playlist/folder is open)
        lib_tabs_bar := View{
            width: Fill height: 48
            margin: Inset{left: 16 right: 16}
            flow: Overlay

            lib_tabs_baseline_wrap := View{
                width: Fill height: Fill align: Align{y: 1.0}
                lib_tabs_baseline := SolidView{ width: Fill height: 1 draw_bg.color: #xffffff0f }
            }

            View{
                width: Fill height: 48
                flow: Right spacing: 0 align: Align{y: 0.5}
                btn_lib_likes := SegChip{
                    idle.base_wrap.visible: false active.base_wrap.visible: false
                    idle.padding: Inset{left: 0 right: 1} active.padding: Inset{left: 0 right: 1}
                    idle.lbl.draw_text.text_style: theme.font_regular{font_size: 9.25}
                    active.lbl.draw_text.text_style: theme.font_bold{font_size: 9.25}
                    idle.lbl.text: "Любимые" active.lbl.text: "Любимые"
                    press_pad.a11y_name: "Любимые"
                }
                Filler{}
                btn_lib_playlists := SegChip{
                    idle.base_wrap.visible: false active.base_wrap.visible: false
                    idle.padding: Inset{left: 1 right: 1} active.padding: Inset{left: 1 right: 1}
                    idle.lbl.draw_text.text_style: theme.font_regular{font_size: 9.25}
                    active.lbl.draw_text.text_style: theme.font_bold{font_size: 9.25}
                    idle.lbl.text: "Плейлисты" active.lbl.text: "Плейлисты"
                    press_pad.a11y_name: "Плейлисты"
                }
                Filler{}
                btn_lib_albums := SegChip{
                    idle.base_wrap.visible: false active.base_wrap.visible: false
                    idle.padding: Inset{left: 1 right: 1} active.padding: Inset{left: 1 right: 1}
                    idle.lbl.draw_text.text_style: theme.font_regular{font_size: 9.25}
                    active.lbl.draw_text.text_style: theme.font_bold{font_size: 9.25}
                    idle.lbl.text: "Альбомы" active.lbl.text: "Альбомы"
                    press_pad.a11y_name: "Альбомы"
                }
                Filler{}
                btn_lib_offline := SegChip{
                    idle.base_wrap.visible: false active.base_wrap.visible: false
                    idle.padding: Inset{left: 1 right: 1} active.padding: Inset{left: 1 right: 1}
                    idle.lbl.draw_text.text_style: theme.font_regular{font_size: 9.25}
                    active.lbl.draw_text.text_style: theme.font_bold{font_size: 9.25}
                    idle.lbl.text: "Офлайн" active.lbl.text: "Офлайн"
                    idle.lbl.draw_text.color: #x38d9a9
                    active.lbl.draw_text.color: #x38d9a9
                    press_pad.a11y_name: "Офлайн"
                }
                Filler{}
                btn_lib_history := SegChip{
                    idle.base_wrap.visible: false active.base_wrap.visible: false
                    idle.padding: Inset{left: 1 right: 0} active.padding: Inset{left: 1 right: 0}
                    idle.lbl.draw_text.text_style: theme.font_regular{font_size: 9.25}
                    active.lbl.draw_text.text_style: theme.font_bold{font_size: 9.25}
                    idle.lbl.text: "История" active.lbl.text: "История"
                    press_pad.a11y_name: "История"
                }
            }
        }

        // Toggle between saved Albums and saved Artists inside the Albums tab
        lib_albums_mode_bar := View{
            visible: false
            width: Fill height: 48
            padding: Inset{left: 24 right: 24}
            flow: Right spacing: 8 align: Align{y: 0.5}
            lib_albums_mode_kicker := Label{
                width: Fill padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: "СОХРАНЁННЫЕ АЛЬБОМЫ"
                draw_text.color: #x8a8680
                draw_text.text_style: theme.font_code{font_size: 8.25}
            }
            btn_lib_albums_mode := TabItem{
                width: Fit height: 48
                lbl := Label{
                    padding: Inset{left: 8 right: 0}
                    text: "Артисты"
                    draw_text.color: #xff6b2c
                    draw_text.text_style: theme.font_bold{font_size: 9.0}
                }
                press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Переключить альбомы и артистов" }
            }
        }

        // YT Playlist import header row under Playlists
        lib_playlists_actions := View{
            visible: false
            width: Fill height: Fit
            margin: Inset{left: 24 right: 24 top: 6 bottom: 2}
            flow: Right spacing: 10 align: Align{y: 0.5}

            lib_import_yt_kicker := Label{
                width: Fill padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: "YOUTUBE · ПЛЕЙЛИСТ ПО ССЫЛКЕ"
                draw_text.color: #x8a8680
                draw_text.text_style: theme.font_code{font_size: 8.25}
            }
            btn_lib_import_yt := MatteBtn{
                width: Fit height: 48
                draw_bg.color: #x19181c
                draw_bg.border_radius: 10.0
                draw_bg.border_size: 1.0
                draw_bg.border_color: #x2c2a30
                content.padding: Inset{left: 14 right: 14}
                content.label.text: "Импорт YT"
                content.label.draw_text.color: #xff6b2c
                content.label.draw_text.text_style: theme.font_bold{font_size: 9.0}
            }
        }

        // Frameless bottom-bordered new folder row under Playlists
        folder_controls := View{
            visible: false
            width: Fill height: Fit
            margin: Inset{left: 24 right: 24 top: 6 bottom: 4}
            flow: Down spacing: 0

            View{
                width: Fill height: 48
                flow: Right spacing: 10 align: Align{y: 0.5}
                IconFolder{}
                folder_input := TextField{
                    width: Fill height: 48
                    input.empty_text: "Название новой папки…"
                    underline.visible: false
                }
                btn_folder_save := TabItem{
                    width: Fit height: 48
                    lbl := Label{
                        padding: Inset{left: 6 right: 0}
                        text: "Создать"
                        draw_text.color: #xff6b2c
                        draw_text.text_style: theme.font_bold{font_size: 9.75}
                    }
                    press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Создать папку" }
                }
            }
            folder_input_line := SolidView{
                width: Fill height: 1
                draw_bg.color: #xffffff1c
            }
        }

        remove_empty_folder := DestructiveBtn{
            visible: false width: Fill height: 48
            margin: Inset{left: 24 right: 24 top: 8 bottom: 8}
            content.label.text: "Удалить пустую папку"
        }

        // M7 Playlists peeking-vinyl ShelfCard carousel (visible at Playlists root)
        lib_playlists_shelf := View{
            visible: false
            width: Fill height: Fit
            flow: Down spacing: 0

            lib_shelf_kicker := SectionTitle{
                padding: Inset{left: 24 right: 24 top: 10 bottom: 8}
                text: "ПЛЕЙЛИСТЫ"
            }
            lib_playlists_carousel := PlaylistsCarousel{ height: 196 }
        }

        lib_folders_kicker := SectionTitle{
            visible: false
            padding: Inset{left: 24 right: 24 top: 6 bottom: 2}
            text: "ПАПКИ"
        }

        // M8 Editorial Header (visible only when opened_playlist.is_some())
        lib_editorial_header := View{
            visible: false
            width: Fill height: Fit
            padding: Inset{left: 24 right: 24 top: 6 bottom: 16}
            flow: Right spacing: 18 align: Align{y: 0.5}

            lib_cover_wrap := RoundedView{
                width: 132 height: 132
                flow: Overlay align: Center padding: 0
                draw_bg.color: #x111114
                draw_bg.border_radius: 3.0
                draw_bg.border_size: 0.0
                draw_bg.border_color: #x00000000

                lib_pl_placeholder := View{
                    visible: true width: Fit height: Fit
                    mod.widgets.Record{ width: 64 height: 64 }
                }
                lib_pl_cover := Image{
                    visible: false
                    width: Fill height: Fill
                    fit: ImageFit.CropToFill
                    draw_bg.border_radius: 3.0
                }
            }

            View{
                width: Fill height: Fit
                flow: Down spacing: 6
                lib_pl_meta := Label{
                    width: Fill padding: 0
                    max_lines: 1 text_overflow: Ellipsis
                    text: ""
                    draw_text.color: #x38d9a9
                    draw_text.text_style: theme.font_code{font_size: 8.25}
                }
                lib_pl_title := Label{
                    width: Fill padding: 0
                    max_lines: 3 text_overflow: Ellipsis
                    text: ""
                    draw_text.color: #xf3efe8
                    draw_text.text_style: theme.font_bold{font_size: 19.5}
                }
                lib_pl_sub := Label{
                    width: Fill padding: 0
                    max_lines: 1 text_overflow: Ellipsis
                    text: ""
                    draw_text.color: #x9c9891
                    draw_text.text_style: theme.font_regular{font_size: 9.5}
                }
            }
        }

        // M8 / Likes / Offline / History play & mode controls
        library_controls := View{
            visible: false
            width: Fill height: Fit
            padding: Inset{left: 16 right: 16 top: 2 bottom: 8}
            flow: Right spacing: 10

            btn_lib_play := IvoryBtn{
                width: Fill height: 48
                content.label.visible: false
                content.label.text: ""
                content +: {
                    flow: Right spacing: 8 align: Align{y: 0.5}
                    lib_play_dark := View{ visible: true width: Fit height: Fit IconPlayDark{} }
                    lib_play_light := View{ visible: false width: Fit height: Fit IconPlayWhite{} }
                    lib_play_label := Label{
                        padding: 0
                        text: "Слушать"
                        draw_text.color: #x08080a
                        draw_text.text_style: theme.font_bold{font_size: 11.0}
                    }
                }
                press_pad.a11y_name: "Слушать"
            }

            btn_lib_mix := MatteBtn{
                width: Fill height: 48
                content.padding: Inset{left: 6 right: 6}
                content.label.visible: false
                content.label.text: ""
                content +: {
                    flow: Right spacing: 4 align: Align{y: 0.5}
                    IconShuffleOn{ width: 14 height: 14 }
                    lib_mix_lbl := Label{
                        padding: 0
                        text: "Режимы · DJ"
                        draw_text.color: #xf3efe8
                        draw_text.text_style: theme.font_bold{font_size: 9.0}
                    }
                    IconChevronDown{ width: 14 height: 14 }
                }
                press_pad.a11y_name: "Режимы воспроизведения"
            }
        }

        // Artist Releases horizontal shelf + full discography toggle (visible when viewing an Artist)
        artist_releases_section := View{
            visible: false
            width: Fill height: Fit
            flow: Down spacing: 0
            artist_releases_header := View{
                width: Fill height: 48
                padding: Inset{left: 24 right: 24}
                flow: Right spacing: 8 align: Align{y: 0.5}
                lib_artist_releases_kicker := Label{
                    width: Fill padding: 0
                    max_lines: 1 text_overflow: Ellipsis
                    text: "РЕЛИЗЫ АРТИСТА"
                    draw_text.color: #x8a8680
                    draw_text.text_style: theme.font_code{font_size: 8.25}
                }
                btn_artist_releases_mode := TabItem{
                    width: Fit height: 48
                    lbl := Label{
                        padding: Inset{left: 8 right: 0}
                        text: "Все релизы"
                        draw_text.color: #xff6b2c
                        draw_text.text_style: theme.font_bold{font_size: 9.0}
                    }
                    press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Переключить релизы и треки артиста" }
                }
            }
            artist_releases_carousel_wrap := View{
                width: Fill height: Fit
                artist_releases_carousel := ArtistReleasesCarousel{ height: 196 }
            }
        }

        lib_tracks_divider := View{
            visible: false
            width: Fill height: 1
            padding: Inset{left: 24 right: 24}
            lib_tracks_line := SolidView{ width: Fill height: 1 draw_bg.color: #xffffff0f }
        }

        lib_tracks_kicker := View{
            visible: false
            width: Fill height: Fit
            padding: Inset{left: 24 right: 24 top: 10 bottom: 4}
            flow: Right spacing: 5 align: Align{y: 0.5}

            lib_tracks_lbl_a := Label{
                width: Fit padding: 0
                text: "ТРЕКИ · СВАЙП ИЛИ"
                draw_text.color: #x8a8680
                draw_text.text_style: theme.font_code{font_size: 8.25}
            }
            IconMoreDots{ width: 14 height: 14 }
            lib_tracks_lbl_b := Label{
                width: Fit padding: 0
                text: "ДЛЯ ДЕЙСТВИЙ"
                draw_text.color: #x8a8680
                draw_text.text_style: theme.font_code{font_size: 8.25}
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

pub(crate) fn reset_detail_scroll(ui: &WidgetRef, cx: &mut Cx, reset_artist_carousel: bool) {
    let list = ui.portal_list(cx, ids!(library_list.list));
    list.stop_scrolling();
    list.set_first_id_and_scroll(0, 0.0);
    if reset_artist_carousel {
        let carousel = ui
            .widget(cx, ids!(artist_releases_carousel))
            .portal_list(cx, ids!(list));
        carousel.stop_scrolling();
        carousel.set_first_id_and_scroll(0, 0.0);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LibraryBackOutcome {
    IntraPage,
    NavigateTo(NavRoute),
}

pub(crate) fn go_back(ui: &WidgetRef, cx: &mut Cx, state: &mut MobileState) -> LibraryBackOutcome {
    discard_folder_input(ui, cx);
    if state.moving_playlist.take().is_some() {
        if let Some(origin) = state.return_route.take() {
            return LibraryBackOutcome::NavigateTo(origin);
        }
        return LibraryBackOutcome::IntraPage;
    }
    if state.opened_playlist.take().is_some() {
        reset_detail_scroll(ui, cx, false);
        if state.opened_artist.is_some() {
            return LibraryBackOutcome::IntraPage;
        }
        if let Some(origin) = state.return_route.take() {
            return LibraryBackOutcome::NavigateTo(origin);
        }
        return LibraryBackOutcome::IntraPage;
    }
    if state.opened_artist.take().is_some() {
        state.artist_show_all_releases = false;
        state.artist_albums_loading = false;
        reset_detail_scroll(ui, cx, true);
        if let Some(origin) = state.return_route.take() {
            return LibraryBackOutcome::NavigateTo(origin);
        }
        return LibraryBackOutcome::IntraPage;
    }
    if state.folder.take().is_some() {
        reset_detail_scroll(ui, cx, false);
        return LibraryBackOutcome::IntraPage;
    }
    if let Some(origin) = state.return_route.take() {
        return LibraryBackOutcome::NavigateTo(origin);
    }
    LibraryBackOutcome::IntraPage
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
    if state.opened_playlist.is_none() && state.opened_artist.is_none() && state.folder.is_none() {
        if let Some(inner) = list.borrow() {
            state.lib_positions[old] = (inner.first_id(), inner.first_scroll());
        }
    }
    state.moving_playlist = None;
    state.folder = None;
    state.opened_playlist = None;
    state.opened_artist = None;
    state.artist_show_all_releases = false;
    state.artist_albums_loading = false;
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
    let tracks = if let Some(ref opened) = state.opened_playlist {
        opened.tracks.clone()
    } else if let Some(ref artist) = state.opened_artist {
        artist.popular_tracks.clone()
    } else {
        let st = core.state.read();
        match state.active_lib_sub() {
            LibrarySubTab::Likes => st.liked_tracks.clone(),
            LibrarySubTab::Offline => st.offline_tracks.iter().map(|(t, _)| t.clone()).collect(),
            LibrarySubTab::History => st.history_tracks.clone(),
            LibrarySubTab::Playlists | LibrarySubTab::Albums => Vec::new(),
        }
    };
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

fn format_offline_size(bytes: u64) -> String {
    if bytes == 0 {
        String::new()
    } else if bytes >= 1024 * 1024 * 1024 {
        let gb = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
        format!("{gb:.1} ГБ")
    } else {
        let mb = (bytes as f64 / (1024.0 * 1024.0)).round() as u64;
        format!("{} МБ", mb.max(1))
    }
}

pub(crate) fn sync(ui: &WidgetRef, cx: &mut Cx, state: &MobileState, core: Option<&PlayerCore>) {
    if state.interface == crate::state::MobileInterface::Classic {
        classic::sync(ui, cx, state, core);
        if state.moving_playlist.is_some() {
            ui.view(cx, ids!(lib_tabs_bar)).set_visible(cx, false);
            ui.view(cx, ids!(folder_controls)).set_visible(cx, true);
            ui.view(cx, ids!(btn_lib_back)).set_visible(cx, true);
            ui.label(cx, ids!(lib_header_label))
                .set_text(cx, "Новая папка");
        } else if state.return_route.is_some() {
            ui.view(cx, ids!(btn_lib_back)).set_visible(cx, true);
        }
        return;
    }
    let empty_message = match state.active_lib_sub() {
        _ if state.moving_playlist.is_some() => {
            "Назовите папку. Плейлист переместится после создания."
        }
        _ if state.opened_playlist.is_some() => "В этой подборке нет доступных треков",
        _ if state.opened_artist.is_some() => "У этого артиста пока нет доступных релизов и треков",
        LibrarySubTab::Likes => "Отметьте трек сердечком, чтобы он появился здесь",
        LibrarySubTab::Playlists => "Здесь появятся ваши плейлисты и папки",
        LibrarySubTab::Albums if state.lib_albums_show_artists => {
            "Здесь появятся ваши избранные исполнители"
        }
        LibrarySubTab::Albums => "Сохраните альбом, чтобы он появился здесь",
        LibrarySubTab::Offline => "Скачайте трек через меню действий, чтобы слушать без интернета",
        LibrarySubTab::History => "Здесь появятся треки, которые вы слушали",
    };
    let (entry_count, has_playlist_cards, artist_release_count, palette) = {
        let mut snap = render_snapshot().write();
        snap.library_empty_message = empty_message;
        (
            snap.library_entries.len(),
            !snap.playlist_cards.is_empty(),
            snap.artist_release_cards.len(),
            snap.palette,
        )
    };

    let choosing = state.moving_playlist.is_some();
    let opened_pl = (!choosing)
        .then_some(state.opened_playlist.as_ref())
        .flatten();
    let opened_art = if !choosing && opened_pl.is_none() {
        state.opened_artist.as_ref()
    } else {
        None
    };
    let active_sub = state.active_lib_sub();

    let (
        guest,
        in_folder_name,
        empty_folder,
        has_folders,
        offline_bytes,
        offline_ids,
        is_lossless,
        liked_albums_count,
        liked_artists_count,
        pl_cover_url,
        provider_mode,
    ) = if let Some(core) = core {
        let st = core.state.read();
        let mode = st.settings.effective_provider_mode();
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
        let has_folders = !st.settings.folders.is_empty();
        let offline_bytes: u64 = st.offline_tracks.iter().map(|(_, sz)| *sz).sum();
        let offline_ids: HashSet<String> =
            st.offline_tracks.iter().map(|(t, _)| t.id.clone()).collect();
        let is_lossless =
            !mode.is_youtube_only() && st.settings.quality == AudioQuality::Lossless;
        let liked_albums_count = st.liked_albums.len();
        let liked_artists_count = st.liked_artists.len();
        let pl_cover_url = opened_pl
            .and_then(|col| {
                col.cover_url
                    .clone()
                    .or_else(|| {
                        st.playlists
                            .iter()
                            .find(|p| p.title == col.title)
                            .and_then(|p| p.cover_url(400))
                    })
                    .or_else(|| {
                        col.tracks
                            .first()
                            .and_then(|t| t.cover_url(400).or_else(|| t.cover_url(200)))
                    })
            })
            .or_else(|| opened_art.and_then(|a| a.artist.cover_url(400)));
        (
            guest,
            folder_name,
            empty,
            has_folders,
            offline_bytes,
            offline_ids,
            is_lossless,
            liked_albums_count,
            liked_artists_count,
            pl_cover_url,
            mode,
        )
    } else {
        let pl_cover_url = opened_pl
            .and_then(|col| {
                col.cover_url.clone().or_else(|| {
                    col.tracks
                        .first()
                        .and_then(|t| t.cover_url(400).or_else(|| t.cover_url(200)))
                })
            })
            .or_else(|| opened_art.and_then(|a| a.artist.cover_url(400)));
        (
            false,
            None,
            false,
            false,
            0,
            HashSet::new(),
            false,
            0,
            0,
            pl_cover_url,
            state.provider_mode,
        )
    };

    let in_folder = state.folder.is_some() && !choosing;
    let is_opened_detail = !choosing && (opened_pl.is_some() || opened_art.is_some());
    let show_m7_tabs = !is_opened_detail && state.folder.is_none() && !choosing;

    ui.view(cx, ids!(lib_tabs_bar)).set_visible(cx, show_m7_tabs);

    set_seg_active(
        ui,
        cx,
        ids!(btn_lib_likes),
        show_m7_tabs && active_sub == LibrarySubTab::Likes,
    );
    set_seg_active(
        ui,
        cx,
        ids!(btn_lib_playlists),
        show_m7_tabs && active_sub == LibrarySubTab::Playlists,
    );
    set_seg_active(
        ui,
        cx,
        ids!(btn_lib_albums),
        show_m7_tabs && active_sub == LibrarySubTab::Albums,
    );
    set_seg_active(
        ui,
        cx,
        ids!(btn_lib_offline),
        show_m7_tabs && active_sub == LibrarySubTab::Offline,
    );
    set_seg_active(
        ui,
        cx,
        ids!(btn_lib_history),
        show_m7_tabs && active_sub == LibrarySubTab::History,
    );

    let show_albums_mode =
        show_m7_tabs && active_sub == LibrarySubTab::Albums && liked_artists_count > 0;
    ui.view(cx, ids!(lib_albums_mode_bar))
        .set_visible(cx, show_albums_mode);
    if show_albums_mode {
        ui.label(cx, ids!(lib_albums_mode_kicker)).set_text(
            cx,
            if state.lib_albums_show_artists {
                "ИЗБРАННЫЕ АРТИСТЫ"
            } else {
                "СОХРАНЁННЫЕ АЛЬБОМЫ"
            },
        );
        ui.label(cx, ids!(btn_lib_albums_mode.lbl)).set_text(
            cx,
            &if state.lib_albums_show_artists {
                format!("Альбомы ({liked_albums_count})")
            } else {
                format!("Артисты ({liked_artists_count})")
            },
        );
    }

    let browsing = active_sub == LibrarySubTab::Playlists && !is_opened_detail;
    ui.view(cx, ids!(lib_playlists_actions)).set_visible(
        cx,
        browsing && !in_folder && !choosing && provider_mode.uses_youtube(),
    );
    ui.view(cx, ids!(folder_controls))
        .set_visible(cx, browsing || choosing);
    ui.view(cx, ids!(remove_empty_folder))
        .set_visible(cx, browsing && in_folder && empty_folder);
    ui.label(cx, ids!(btn_folder_save.lbl)).set_text(
        cx,
        if in_folder {
            "Переименовать"
        } else {
            "Создать"
        },
    );

    ui.view(cx, ids!(lib_playlists_shelf)).set_visible(
        cx,
        browsing && !in_folder && !choosing && has_playlist_cards,
    );
    ui.label(cx, ids!(lib_folders_kicker)).set_visible(
        cx,
        browsing && !in_folder && !choosing && has_folders,
    );

    // Artist releases section (carousel + toggle to full discography)
    let has_artist_also = opened_art.is_some_and(|a| !a.also_albums.is_empty());
    let show_artist_releases = opened_art.is_some() && (artist_release_count > 0 || has_artist_also);
    ui.view(cx, ids!(artist_releases_section))
        .set_visible(cx, show_artist_releases);
    if let Some(artist) = opened_art {
        let total_rel = artist
            .albums_pager
            .as_ref()
            .map(|p| p.total as usize)
            .filter(|&t| t > artist.albums.len())
            .unwrap_or(artist.albums.len());
        let display_rel = if total_rel > 0 {
            total_rel
        } else {
            artist.also_albums.len()
        };
        let show_carousel =
            !state.artist_show_all_releases && !artist.popular_tracks.is_empty() && artist_release_count > 0;
        ui.view(cx, ids!(artist_releases_carousel_wrap))
            .set_visible(cx, show_carousel);
        ui.label(cx, ids!(lib_artist_releases_kicker)).set_text(
            cx,
            &format!("РЕЛИЗЫ · {display_rel}"),
        );
        let toggle_visible = !artist.popular_tracks.is_empty();
        ui.view(cx, ids!(btn_artist_releases_mode))
            .set_visible(cx, toggle_visible);
        ui.label(cx, ids!(btn_artist_releases_mode.lbl)).set_text(
            cx,
            if state.artist_show_all_releases {
                "Популярные треки"
            } else {
                "Все релизы"
            },
        );
    }

    let can_play_current = if let Some(col) = opened_pl {
        !col.tracks.is_empty()
    } else if let Some(artist) = opened_art {
        !artist.popular_tracks.is_empty()
    } else {
        entry_count > 0
            && !matches!(
                active_sub,
                LibrarySubTab::Playlists | LibrarySubTab::Albums
            )
    };
    ui.view(cx, ids!(library_controls))
        .set_visible(cx, !guest && can_play_current);

    // Compact editorial header & controls for Artist view so vertical space stays generous on 360–390dp phones.
    let compact_artist_chrome = opened_art.is_some();
    let hdr_top = if compact_artist_chrome { 2.0 } else { 6.0 };
    let hdr_bottom = if compact_artist_chrome { 8.0 } else { 16.0 };
    let mut hdr_changed = false;
    if let Some(mut hdr) = ui.view(cx, ids!(lib_editorial_header)).borrow_mut()
        && ((hdr.layout.padding.top - hdr_top).abs() > f64::EPSILON
            || (hdr.layout.padding.bottom - hdr_bottom).abs() > f64::EPSILON)
    {
        hdr.layout.padding.top = hdr_top;
        hdr.layout.padding.bottom = hdr_bottom;
        hdr_changed = true;
    }
    if hdr_changed {
        ui.widget(cx, ids!(lib_editorial_header)).redraw(cx);
    }
    let sz = if compact_artist_chrome { 72.0 } else { 132.0 };
    let mut cover_changed = false;
    if let Some(mut cover_wrap) = ui.view(cx, ids!(lib_cover_wrap)).borrow_mut()
        && (cover_wrap.walk.width != Size::Fixed(sz) || cover_wrap.walk.height != Size::Fixed(sz))
    {
        cover_wrap.walk.width = Size::Fixed(sz);
        cover_wrap.walk.height = Size::Fixed(sz);
        cover_changed = true;
    }
    if cover_changed {
        ui.widget(cx, ids!(lib_cover_wrap)).redraw(cx);
    }
    let title_fs: f32 = if compact_artist_chrome { 15.0 } else { 19.5 };
    let mut title_changed = false;
    if let Some(mut title_lbl) = ui.label(cx, ids!(lib_pl_title)).borrow_mut()
        && (title_lbl.draw_text.text_style.font_size - title_fs).abs() > f32::EPSILON
    {
        title_lbl.draw_text.text_style.font_size = title_fs;
        title_changed = true;
    }
    if title_changed {
        ui.widget(cx, ids!(lib_pl_title)).redraw(cx);
    }
    let ctrl_bottom = if compact_artist_chrome { 6.0 } else { 14.0 };
    let mut ctrl_changed = false;
    if let Some(mut ctrl) = ui.view(cx, ids!(library_controls)).borrow_mut()
        && (ctrl.layout.padding.bottom - ctrl_bottom).abs() > f64::EPSILON
    {
        ctrl.layout.padding.bottom = ctrl_bottom;
        ctrl_changed = true;
    }
    if ctrl_changed {
        ui.widget(cx, ids!(library_controls)).redraw(cx);
    }

    // M8 Editorial header & header chrome
    ui.view(cx, ids!(lib_editorial_header))
        .set_visible(cx, is_opened_detail);
    ui.label(cx, ids!(lib_opened_kicker))
        .set_visible(cx, is_opened_detail);
    ui.label(cx, ids!(lib_header_label))
        .set_visible(cx, !is_opened_detail);
    ui.label(cx, ids!(lib_count_label))
        .set_visible(cx, !is_opened_detail);

    let show_pl_tracks_kicker = opened_pl.is_some_and(|c| !c.tracks.is_empty());
    let showing_detail_tracks = show_pl_tracks_kicker
        || opened_art.is_some_and(|a| !state.artist_show_all_releases && !a.popular_tracks.is_empty());
    ui.view(cx, ids!(lib_tracks_divider))
        .set_visible(cx, showing_detail_tracks);
    ui.view(cx, ids!(lib_tracks_kicker))
        .set_visible(cx, show_pl_tracks_kicker);

    if let Some(col) = opened_pl {
        ui.view(cx, ids!(btn_lib_back)).set_visible(cx, true);
        let has_yt = col.tracks.iter().any(|t| t.is_youtube());
        let all_yt = !col.tracks.is_empty() && col.tracks.iter().all(|t| t.is_youtube());
        let has_ym = col.tracks.iter().any(|t| !t.is_youtube());
        let source_tag = if all_yt {
            Some("YT")
        } else if has_yt && has_ym {
            Some("YM + YT")
        } else if has_yt {
            Some("YT")
        } else {
            None
        };
        let count_up = plural_ru(col.tracks.len(), "трек", "трека", "треков").to_uppercase();
        let kind_up = col.kind_label.to_ascii_uppercase();
        let kicker = match source_tag {
            Some(tag) if !kind_up.contains("YT") && !kind_up.contains("ГИБРИД") => {
                format!("{} · {} · {}", col.kind_label, tag, count_up)
            }
            _ => format!("{} · {}", col.kind_label, count_up),
        };
        ui.label(cx, ids!(lib_opened_kicker)).set_text(cx, &kicker);

        let total_secs: f64 = col.tracks.iter().map(|t| t.duration_secs()).sum();
        let has_offline = col.tracks.iter().any(|t| offline_ids.contains(&t.id));
        let meta = if has_offline {
            format!("{} · ОФЛАЙН", fmt_time(total_secs))
        } else if let Some(tag) = source_tag {
            format!("{} · {tag}", fmt_time(total_secs))
        } else if is_lossless {
            format!("{} · FLAC", fmt_time(total_secs))
        } else {
            fmt_time(total_secs)
        };
        let meta_lbl = ui.label(cx, ids!(lib_pl_meta));
        meta_lbl.set_text(cx, &meta);
        meta_lbl.set_text_color(
            cx,
            if has_offline {
                palette.mint
            } else if source_tag.is_some() {
                palette.accent_primary
            } else {
                palette.text_secondary
            },
        );
        ui.label(cx, ids!(lib_pl_title)).set_text(cx, &col.title);
        let sub = col.subtitle.clone().unwrap_or_else(|| {
            if let Some(tag) = source_tag {
                format!(
                    "Подборка ({tag}) · {}",
                    plural_ru(col.tracks.len(), "трек", "трека", "треков")
                )
            } else if is_lossless {
                "Подборка · FLAC".to_owned()
            } else {
                format!(
                    "Подборка · {}",
                    plural_ru(col.tracks.len(), "трек", "трека", "треков")
                )
            }
        });
        ui.label(cx, ids!(lib_pl_sub)).set_text(cx, &sub);
    } else if let Some(artist) = opened_art {
        ui.view(cx, ids!(btn_lib_back)).set_visible(cx, true);
        let is_yt_artist = artist.artist.id.starts_with("yt:");
        let has_yt_items = is_yt_artist
            || artist.albums.iter().any(|a| a.id.starts_with("yt:"))
            || artist.also_albums.iter().any(|a| a.id.starts_with("yt:"))
            || artist.popular_tracks.iter().any(|t| t.is_youtube());
        let total_rel = artist
            .albums_pager
            .as_ref()
            .map(|p| p.total as usize)
            .filter(|&t| t > artist.albums.len())
            .unwrap_or(artist.albums.len());
        let rel_up = plural_ru(total_rel, "релиз", "релиза", "релизов").to_uppercase();
        let kicker = if is_yt_artist {
            format!("АРТИСТ YT · {rel_up}")
        } else if has_yt_items {
            format!("АРТИСТ · YM + YT · {rel_up}")
        } else {
            format!("АРТИСТ · {rel_up}")
        };
        ui.label(cx, ids!(lib_opened_kicker)).set_text(cx, &kicker);
        let meta_lbl = ui.label(cx, ids!(lib_pl_meta));
        let meta = artist
            .albums
            .first()
            .and_then(|a| a.release_date_short())
            .map(|d| format!("ПОСЛЕДНИЙ РЕЛИЗ · {}", d.to_uppercase()))
            .unwrap_or_else(|| {
                if is_yt_artist {
                    "YOUTUBE MUSIC".to_owned()
                } else if has_yt_items {
                    "YM + YOUTUBE".to_owned()
                } else {
                    "ИСПОЛНИТЕЛЬ".to_owned()
                }
            });
        meta_lbl.set_text(cx, &meta);
        meta_lbl.set_text_color(cx, palette.accent_primary);
        ui.label(cx, ids!(lib_pl_title))
            .set_text(cx, &artist.artist.name);
        let sub = format!(
            "{} · {}",
            plural_ru(total_rel, "релиз", "релиза", "релизов"),
            plural_ru(artist.popular_tracks.len(), "трек", "трека", "треков"),
        );
        ui.label(cx, ids!(lib_pl_sub)).set_text(cx, &sub);
    } else {
        ui.view(cx, ids!(btn_lib_back)).set_visible(
            cx,
            choosing || (browsing && in_folder) || state.return_route.is_some(),
        );
        let sub_lbl = if choosing {
            "Новая папка".to_owned()
        } else {
            match active_sub {
                LibrarySubTab::Playlists => {
                    in_folder_name.unwrap_or_else(|| "Медиатека".to_owned())
                }
                _ => "Медиатека".to_owned(),
            }
        };
        ui.label(cx, ids!(lib_header_label)).set_text(cx, &sub_lbl);

        let count_text = if entry_count == 0 {
            String::new()
        } else {
            match active_sub {
                LibrarySubTab::Offline => {
                    let sz = format_offline_size(offline_bytes);
                    let cnt = plural_ru(entry_count, "трек", "трека", "треков").to_uppercase();
                    if sz.is_empty() {
                        cnt
                    } else {
                        format!("{cnt} · {sz}")
                    }
                }
                LibrarySubTab::Playlists => {
                    plural_ru(entry_count, "элемент", "элемента", "элементов").to_uppercase()
                }
                LibrarySubTab::Albums if state.lib_albums_show_artists && liked_artists_count > 0 => {
                    plural_ru(entry_count, "артист", "артиста", "артистов").to_uppercase()
                }
                LibrarySubTab::Albums => {
                    plural_ru(entry_count, "альбом", "альбома", "альбомов").to_uppercase()
                }
                LibrarySubTab::Likes | LibrarySubTab::History => {
                    plural_ru(entry_count, "трек", "трека", "треков").to_uppercase()
                }
            }
        };
        ui.label(cx, ids!(lib_count_label))
            .set_text(cx, &count_text);
    }

    if is_opened_detail {
        let cover = pl_cover_url.as_deref().and_then(visible_cover);
        ui.view(cx, ids!(lib_pl_placeholder))
            .set_visible(cx, cover.is_none());
        let cover_widget = ui.widget(cx, ids!(lib_pl_cover));
        cover_widget.set_visible(cx, cover.is_some());
        let uid = cover_widget.widget_uid();
        if let Some(ref path) = cover {
            let already_loaded = LOADED_PL_COVER
                .with(|slot| slot.borrow().as_ref().is_some_and(|(u, p)| *u == uid && p == path));
            if !already_loaded
                && ui
                    .image(cx, ids!(lib_pl_cover))
                    .load_image_file_in_background(cx, path)
                    .is_ok()
            {
                LOADED_PL_COVER.with(|slot| {
                    *slot.borrow_mut() = Some((uid, path.clone()));
                });
            }
        } else {
            LOADED_PL_COVER.with(|slot| {
                if slot.borrow().as_ref().is_some_and(|(u, _)| *u == uid) {
                    *slot.borrow_mut() = None;
                }
            });
        }
    }
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    if crate::screens::is_classic(ui, cx) {
        classic::apply_palette(ui, cx, palette);
        return;
    }
    tint(cx, ui.widget(cx, ids!(page_library)), palette.bg_outer);
    ui.label(cx, ids!(lib_header_label))
        .set_text_color(cx, palette.text_primary);
    ui.label(cx, ids!(lib_opened_kicker))
        .set_text_color(cx, palette.text_muted);
    ui.label(cx, ids!(lib_count_label))
        .set_text_color(cx, palette.text_muted);
    ui.label(cx, ids!(lib_shelf_kicker))
        .set_text_color(cx, palette.text_muted);
    ui.label(cx, ids!(lib_folders_kicker))
        .set_text_color(cx, palette.text_muted);
    ui.label(cx, ids!(lib_albums_mode_kicker))
        .set_text_color(cx, palette.text_muted);
    ui.label(cx, ids!(btn_lib_albums_mode.lbl))
        .set_text_color(cx, palette.accent_primary);
    ui.label(cx, ids!(lib_artist_releases_kicker))
        .set_text_color(cx, palette.text_muted);
    ui.label(cx, ids!(btn_artist_releases_mode.lbl))
        .set_text_color(cx, palette.accent_primary);

    tint(
        cx,
        ui.widget(cx, ids!(lib_tabs_baseline)),
        if palette.is_liquid_glass {
            Vec4f::default()
        } else {
            palette.hairline
        },
    );
    tint(
        cx,
        ui.widget(cx, ids!(folder_input_line)),
        palette.hairline_hi,
    );
    tint(cx, ui.widget(cx, ids!(lib_tracks_line)), palette.hairline);
    ui.label(cx, ids!(lib_tracks_lbl_a))
        .set_text_color(cx, palette.text_muted);
    ui.label(cx, ids!(lib_tracks_lbl_b))
        .set_text_color(cx, palette.text_muted);

    for (id, is_offline) in [
        (ids!(btn_lib_likes), false),
        (ids!(btn_lib_playlists), false),
        (ids!(btn_lib_albums), false),
        (ids!(btn_lib_offline), true),
        (ids!(btn_lib_history), false),
    ] {
        let chip = ui.widget(cx, id);
        crate::widgets::primitives::apply_seg_palette(cx, chip.clone(), palette);
        if is_offline {
            chip.label(cx, ids!(idle.lbl)).set_text_color(cx, palette.mint);
            chip.label(cx, ids!(active.lbl))
                .set_text_color(cx, palette.mint);
        }
        let hpad = if palette.is_liquid_glass { 8.0 } else { 2.0 };
        for sub in [ids!(idle) as &[LiveId], ids!(active)] {
            if let Some(mut v) = chip.view(cx, sub).borrow_mut() {
                v.layout.padding.left = hpad;
                v.layout.padding.right = hpad;
            }
        }
    }

    ui.label(cx, ids!(lib_import_yt_kicker))
        .set_text_color(cx, palette.text_muted);
    crate::widgets::primitives::tint_card_surface(
        cx,
        ui.widget(cx, ids!(btn_lib_import_yt)),
        palette,
        palette.bg_card,
        palette.hairline_hi,
        1.0,
        10.0,
    );
    ui.label(cx, ids!(btn_lib_import_yt.content.label))
        .set_text_color(cx, palette.accent_primary);

    ui.label(cx, ids!(btn_folder_save.lbl))
        .set_text_color(cx, palette.accent_primary);

    tint(
        cx,
        ui.widget(cx, ids!(remove_empty_folder)),
        palette.danger_bg,
    );
    ui.label(cx, ids!(remove_empty_folder.content.label))
        .set_text_color(cx, palette.danger_fg);

    crate::widgets::primitives::tint_card_surface(
        cx,
        ui.widget(cx, ids!(lib_cover_wrap)),
        palette,
        palette.bg_card,
        Vec4f::default(),
        0.0,
        8.0,
    );
    ui.label(cx, ids!(lib_pl_title))
        .set_text_color(cx, palette.text_primary);
    ui.label(cx, ids!(lib_pl_sub))
        .set_text_color(cx, palette.text_secondary);

    tint(cx, ui.widget(cx, ids!(btn_lib_play)), palette.cta_bg);
    ui.label(cx, ids!(btn_lib_play.lib_play_label))
        .set_text_color(cx, palette.cta_fg);
    let to_u8 = |v: f32| {
        if v.is_finite() {
            (v.clamp(0.0, 1.0) * 255.0 + 0.5).clamp(0.0, 255.0) as u32
        } else {
            0
        }
    };
    let cta_bg_hex =
        (to_u8(palette.cta_bg.x) << 16) | (to_u8(palette.cta_bg.y) << 8) | to_u8(palette.cta_bg.z);
    let light_icon = crate::theme::contrast_ink(cta_bg_hex) == 0xffffff;
    ui.view(cx, ids!(btn_lib_play.lib_play_dark))
        .set_visible(cx, !light_icon);
    ui.view(cx, ids!(btn_lib_play.lib_play_light))
        .set_visible(cx, light_icon);

    crate::widgets::primitives::tint_card_surface(
        cx,
        ui.widget(cx, ids!(btn_lib_mix)),
        palette,
        palette.bg_card,
        Vec4f::default(),
        0.0,
        10.0,
    );
    ui.label(cx, ids!(btn_lib_mix.lib_mix_lbl))
        .set_text_color(cx, palette.ivory);
}

pub(crate) fn handle_actions(
    ui: &WidgetRef,
    cx: &mut Cx,
    actions: &Actions,
    state: &mut MobileState,
) -> Vec<UiAction> {
    if state.route != NavRoute::Library {
        return Vec::new();
    }
    let mut out = Vec::new();
    let core = runtime::get_core();

    if tapped(ui.widget(cx, ids!(btn_lib_back)), actions, cx) {
        return vec![UiAction::GoBack];
    }

    for (id, section) in [
        (ids!(btn_lib_likes), LibrarySubTab::Likes),
        (ids!(btn_lib_playlists), LibrarySubTab::Playlists),
        (ids!(btn_lib_albums), LibrarySubTab::Albums),
        (ids!(btn_lib_offline), LibrarySubTab::Offline),
        (ids!(btn_lib_history), LibrarySubTab::History),
    ] {
        if tapped(ui.widget(cx, id), actions, cx) {
            return show_library_section(ui, cx, state, section);
        }
    }

    if tapped(ui.widget(cx, ids!(btn_lib_import_yt)), actions, cx) {
        return vec![UiAction::YtOpenImportSheet];
    }

    if tapped(ui.widget(cx, ids!(btn_lib_albums_mode)), actions, cx) {
        state.lib_albums_show_artists = !state.lib_albums_show_artists;
        let list = ui.portal_list(cx, ids!(library_list.list));
        list.stop_scrolling();
        list.set_first_id_and_scroll(0, 0.0);
        return vec![UiAction::RebuildLists, UiAction::SyncUi];
    }

    if tapped(ui.widget(cx, ids!(btn_artist_releases_mode)), actions, cx) {
        state.artist_show_all_releases = !state.artist_show_all_releases;
        let list = ui.portal_list(cx, ids!(library_list.list));
        list.stop_scrolling();
        list.set_first_id_and_scroll(0, 0.0);
        return vec![UiAction::RebuildLists, UiAction::SyncUi];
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

    let art_carousel = ui
        .widget(cx, ids!(artist_releases_carousel))
        .portal_list(cx, ids!(list));
    for (item_id, item) in art_carousel.items_with_actions(actions) {
        if tapped(item, actions, cx) {
            let cards = render_snapshot().read().artist_release_cards.clone();
            if let Some(card) = cards.get(item_id) {
                out.push(UiAction::ExecuteEntry(card.action.clone()));
                return out;
            }
        }
    }

    let carousel = ui
        .widget(cx, ids!(lib_playlists_carousel))
        .portal_list(cx, ids!(list));
    for (item_id, item) in carousel.items_with_actions(actions) {
        if tapped(item, actions, cx) {
            let cards = render_snapshot().read().playlist_cards.clone();
            if let Some(card) = cards.get(item_id) {
                out.push(UiAction::ExecuteEntry(card.action.clone()));
                return out;
            }
        }
    }

    let list = ui
        .widget(cx, ids!(library_list))
        .portal_list(cx, ids!(list));
    let mut entries: Option<Arc<Vec<ListEntry>>> = None;
    for (item_id, item) in list.items_with_actions(actions) {
        let entries_arc = entries
            .get_or_insert_with(|| Arc::clone(&render_snapshot().read().library_entries));
        let Some(entry) = entries_arc.get(item_id) else {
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
        let like_tap = entry.can_like && tapped(item.widget(cx, ids!(like_hit)), actions, cx);
        if more || like_tap {
            let track = entry.yt_versions_track.clone().or_else(|| match &entry.action {
                EntryAction::PlayTrackInList { tracks, index } => tracks.get(*index).cloned(),
                _ => None,
            });
            if let Some(track) = track {
                if more {
                    out.push(UiAction::OpenTrackActions { track, slot: None });
                } else if let Some(core) = core.as_ref() {
                    if core.state.read().jam.role == JamRole::Guest {
                        out.push(UiAction::ShowToast(
                            "В Jam ведёт хост. Добавьте трек через меню действий".into(),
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
            if like_tap && let Some(core) = core.as_ref() {
                match &entry.action {
                    EntryAction::Album(album_id) => {
                        let (is_guest, album) = {
                            let st = core.state.read();
                            (
                                st.jam.role == JamRole::Guest,
                                st.liked_albums.iter().find(|a| a.id == *album_id).cloned(),
                            )
                        };
                        if is_guest {
                            out.push(UiAction::ShowToast(
                                "В Jam ведёт хост. Изменять избранное может ведущий".into(),
                            ));
                            return out;
                        }
                        if let Some(album) = album {
                            let c = core.clone();
                            runtime::spawn(async move {
                                c.toggle_like_album(album).await;
                            });
                            return out;
                        }
                    }
                    EntryAction::Artist(artist_id) => {
                        let (is_guest, artist) = {
                            let st = core.state.read();
                            (
                                st.jam.role == JamRole::Guest,
                                st.liked_artists.iter().find(|a| a.id == *artist_id).cloned(),
                            )
                        };
                        if is_guest {
                            out.push(UiAction::ShowToast(
                                "В Jam ведёт хост. Изменять избранное может ведущий".into(),
                            ));
                            return out;
                        }
                        if let Some(artist) = artist {
                            let c = core.clone();
                            runtime::spawn(async move {
                                c.toggle_like_artist(artist).await;
                            });
                            return out;
                        }
                    }
                    _ => {}
                }
            }
            if swipe == Contact::Tap {
                out.push(UiAction::ExecuteEntry(entry.action.clone()));
            } else {
                out.push(UiAction::ShowToast(
                    "Действие недоступно для этого элемента".into(),
                ));
            }
            return out;
        }
        if swipe == Contact::Tap {
            out.push(UiAction::ExecuteEntry(entry.action.clone()));
            return out;
        }
    }

    out
}
