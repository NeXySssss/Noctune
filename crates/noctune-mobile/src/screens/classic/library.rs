use super::*;
use crate::widgets::tint_with_border;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.ClassicLibraryPage = View{
        visible: false
        width: Fill height: Fill
        flow: Down spacing: 0

        ClassicScreenBar{
            padding: Inset{left: 16 right: 16}
            btn_lib_back := ClassicHeaderIcon{
                visible: false
                ClassicIconBack{}
                press_pad.a11y_name: "Назад"
            }
            lib_header_label := ClassicScreenTitle{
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
            btn_lib_likes := ClassicSegChip{ idle.padding: Inset{left: 4 right: 4} active.padding: Inset{left: 4 right: 4} idle.lbl.text: "Любимые" active.lbl.text: "Любимые" press_pad.a11y_name: "Любимые" }
            Filler{}
            btn_lib_playlists := ClassicSegChip{ idle.padding: Inset{left: 4 right: 4} active.padding: Inset{left: 4 right: 4} idle.lbl.text: "Плейлисты" active.lbl.text: "Плейлисты" press_pad.a11y_name: "Плейлисты" }
            Filler{}
            btn_lib_offline := ClassicSegChip{ idle.padding: Inset{left: 4 right: 4} active.padding: Inset{left: 4 right: 4} idle.lbl.text: "Офлайн" active.lbl.text: "Офлайн" press_pad.a11y_name: "Офлайн" }
            Filler{}
            btn_lib_history := ClassicSegChip{ idle.padding: Inset{left: 4 right: 4} active.padding: Inset{left: 4 right: 4} idle.lbl.text: "История" active.lbl.text: "История" press_pad.a11y_name: "История" }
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
            folder_input := ClassicTextField{
                input.empty_text: "Название папки"
            }
            btn_folder_save := ClassicAccentBtn{
                width: Fill height: 48
                content.label.text: "Создать папку"
            }
        }

        remove_empty_folder := ClassicDestructiveBtn{
            visible: false width: Fill height: 48
            margin: Inset{left: 16 right: 16 bottom: 10}
            content.label.text: "Удалить пустую папку"
        }

        library_controls := View{
            width: Fill height: Fit
            padding: Inset{left: 16 right: 16 top: 0 bottom: 10}
            flow: Right spacing: 8
            btn_lib_play := ClassicAccentBtn{
                width: Fill height: 48
                content.label.visible: false
                content.label.text: ""
                content +: {
                    flow: Right spacing: 6 align: Align{y: 0.5}
                    lib_play_dark := View{ visible: true width: Fit height: Fit IconPlayDark{} }
                    lib_play_light := View{ visible: false width: Fit height: Fit ClassicIconPlayWhite{} }
                    lib_play_label := Label{
                        padding: 0
                        text: "Слушать"
                        draw_text.color: #x08080a
                        draw_text.text_style: theme.font_bold{font_size: 13.5}
                    }
                }
                press_pad.a11y_name: "Слушать"
            }
            btn_lib_mix := ClassicSubtleBtn{
                width: Fill height: 48
                content.label.text: "Режимы"
                press_pad.a11y_name: "Режимы воспроизведения"
            }
        }

        library_list := ClassicLibraryList{}
    }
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
