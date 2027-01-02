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
                draw_text.text_style: theme.font_bold{font_size: 17.25}
            }
            lib_count_label := Label{
                width: Fit padding: 0
                max_lines: 1
                text: ""
                draw_text.color: #x8e8e9a
                draw_text.text_style: theme.font_regular{font_size: 9.5}
            }
        }

        lib_tabs_bar := View{
            width: Fill height: 48
            padding: Inset{left: 10 right: 10 top: 0 bottom: 2}
            flow: Right spacing: 2
            btn_lib_likes := ClassicSegChip{ idle.padding: Inset{left: 2 right: 2} active.padding: Inset{left: 2 right: 2} idle.lbl.draw_text.text_style: theme.font_regular{font_size: 9.25} active.lbl.draw_text.text_style: theme.font_bold{font_size: 9.25} idle.lbl.text: "Любимые" active.lbl.text: "Любимые" press_pad.a11y_name: "Любимые" }
            Filler{}
            btn_lib_playlists := ClassicSegChip{ idle.padding: Inset{left: 2 right: 2} active.padding: Inset{left: 2 right: 2} idle.lbl.draw_text.text_style: theme.font_regular{font_size: 9.25} active.lbl.draw_text.text_style: theme.font_bold{font_size: 9.25} idle.lbl.text: "Плейлисты" active.lbl.text: "Плейлисты" press_pad.a11y_name: "Плейлисты" }
            Filler{}
            btn_lib_albums := ClassicSegChip{ idle.padding: Inset{left: 2 right: 2} active.padding: Inset{left: 2 right: 2} idle.lbl.draw_text.text_style: theme.font_regular{font_size: 9.25} active.lbl.draw_text.text_style: theme.font_bold{font_size: 9.25} idle.lbl.text: "Альбомы" active.lbl.text: "Альбомы" press_pad.a11y_name: "Альбомы" }
            Filler{}
            btn_lib_offline := ClassicSegChip{ idle.padding: Inset{left: 2 right: 2} active.padding: Inset{left: 2 right: 2} idle.lbl.draw_text.text_style: theme.font_regular{font_size: 9.25} active.lbl.draw_text.text_style: theme.font_bold{font_size: 9.25} idle.lbl.text: "Офлайн" active.lbl.text: "Офлайн" press_pad.a11y_name: "Офлайн" }
            Filler{}
            btn_lib_history := ClassicSegChip{ idle.padding: Inset{left: 2 right: 2} active.padding: Inset{left: 2 right: 2} idle.lbl.draw_text.text_style: theme.font_regular{font_size: 9.25} active.lbl.draw_text.text_style: theme.font_bold{font_size: 9.25} idle.lbl.text: "История" active.lbl.text: "История" press_pad.a11y_name: "История" }
        }

        lib_albums_mode_bar := View{
            visible: false
            width: Fill height: 48
            padding: Inset{left: 16 right: 16}
            flow: Right spacing: 8 align: Align{y: 0.5}
            lib_albums_mode_kicker := Label{
                width: Fill padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: "Альбомы"
                draw_text.color: #x8e8e9a
                draw_text.text_style: theme.font_bold{font_size: 9.75}
            }
            btn_lib_albums_mode := ClassicTabItem{
                width: Fit height: 48
                lbl := Label{
                    padding: Inset{left: 8 right: 4}
                    text: "Артисты"
                    draw_text.color: #xffcc00
                    draw_text.text_style: theme.font_bold{font_size: 9.75}
                }
                press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Переключить альбомы и артистов" }
            }
        }

        artist_releases_section := View{
            visible: false
            width: Fill height: Fit
            flow: Down spacing: 0
            artist_releases_header := View{
                width: Fill height: 48
                padding: Inset{left: 16 right: 16}
                flow: Right spacing: 8 align: Align{y: 0.5}
                lib_artist_releases_kicker := Label{
                    width: Fill padding: 0
                    max_lines: 1 text_overflow: Ellipsis
                    text: "Релизы"
                    draw_text.color: #xf5f5f7
                    draw_text.text_style: theme.font_bold{font_size: 12.0}
                }
                btn_artist_releases_mode := ClassicTabItem{
                    width: Fit height: 48
                    lbl := Label{
                        padding: Inset{left: 8 right: 4}
                        text: "Все релизы"
                        draw_text.color: #xffcc00
                        draw_text.text_style: theme.font_bold{font_size: 9.75}
                    }
                    press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Переключить релизы и треки артиста" }
                }
            }
            artist_releases_carousel_wrap := View{
                width: Fill height: Fit
                artist_releases_carousel := ClassicArtistReleasesCarousel{ height: 196 }
            }
        }

        lib_playlists_actions := View{
            visible: false
            width: Fill height: Fit
            margin: Inset{left: 16 right: 16 bottom: 8}
            flow: Right spacing: 8 align: Align{y: 0.5}
            lib_import_yt_kicker := Label{
                width: Fill padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: "YouTube · Плейлист по URL"
                draw_text.color: #x8e8e9a
                draw_text.text_style: theme.font_bold{font_size: 9.0}
            }
            btn_lib_import_yt := ClassicSubtleBtn{
                width: Fit height: 48
                content.padding: Inset{left: 14 right: 14}
                content.label.text: "Импорт YT"
                content.label.draw_text.color: #xffcc00
                content.label.draw_text.text_style: theme.font_bold{font_size: 9.75}
            }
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
            padding: Inset{left: 16 right: 16 top: 2 bottom: 8}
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
                        draw_text.text_style: theme.font_bold{font_size: 10.25}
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
        _ if state.opened_artist.is_some() => "У этого артиста пока нет доступных релизов и треков",
        LibrarySubTab::Likes => "Отметьте трек сердечком, чтобы он появился здесь",
        LibrarySubTab::Playlists => "Здесь появятся ваши плейлисты и папки",
        LibrarySubTab::Albums if state.lib_albums_show_artists => {
            "Здесь появятся ваши избранные исполнители"
        }
        LibrarySubTab::Albums => "Сохраните альбом, чтобы он появился здесь",
        LibrarySubTab::Offline => "Скачайте трек через меню ⋯, чтобы слушать без интернета",
        LibrarySubTab::History => "Здесь появятся треки, которые вы слушали",
    };
    let (entry_count, artist_release_count) = {
        let mut snap = render_snapshot().write();
        snap.library_empty_message = empty_message;
        (snap.library_entries.len(), snap.artist_release_cards.len())
    };

    let opened_pl = state.opened_playlist.as_ref();
    let opened_art = if opened_pl.is_none() {
        state.opened_artist.as_ref()
    } else {
        None
    };
    let is_opened_detail = opened_pl.is_some() || opened_art.is_some();
    let active_sub = state.active_lib_sub();

    ui.view(cx, ids!(lib_tabs_bar))
        .set_visible(cx, !is_opened_detail);

    set_seg_active(
        ui,
        cx,
        ids!(btn_lib_likes),
        !is_opened_detail && active_sub == LibrarySubTab::Likes,
    );
    set_seg_active(
        ui,
        cx,
        ids!(btn_lib_playlists),
        !is_opened_detail && active_sub == LibrarySubTab::Playlists,
    );
    set_seg_active(
        ui,
        cx,
        ids!(btn_lib_albums),
        !is_opened_detail && active_sub == LibrarySubTab::Albums,
    );
    set_seg_active(
        ui,
        cx,
        ids!(btn_lib_offline),
        !is_opened_detail && active_sub == LibrarySubTab::Offline,
    );
    set_seg_active(
        ui,
        cx,
        ids!(btn_lib_history),
        !is_opened_detail && active_sub == LibrarySubTab::History,
    );

    let (
        guest,
        in_folder_name,
        empty_folder,
        liked_albums_count,
        liked_artists_count,
        provider_mode,
    ) = if let Some(core) = core {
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
        (
            guest,
            folder_name,
            empty,
            st.liked_albums.len(),
            st.liked_artists.len(),
            st.settings.effective_provider_mode(),
        )
    } else {
        (false, None, false, 0, 0, state.provider_mode)
    };

    let show_albums_mode =
        !is_opened_detail && active_sub == LibrarySubTab::Albums && liked_artists_count > 0;
    ui.view(cx, ids!(lib_albums_mode_bar))
        .set_visible(cx, show_albums_mode);
    if show_albums_mode {
        ui.label(cx, ids!(lib_albums_mode_kicker)).set_text(
            cx,
            if state.lib_albums_show_artists {
                "Избранные артисты"
            } else {
                "Сохранённые альбомы"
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
        ui.label(cx, ids!(lib_artist_releases_kicker))
            .set_text(cx, &format!("Релизы ({display_rel})"));
        ui.view(cx, ids!(btn_artist_releases_mode))
            .set_visible(cx, !artist.popular_tracks.is_empty());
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
    let browsing = active_sub == LibrarySubTab::Playlists && !is_opened_detail;
    let choosing = state.moving_playlist.is_some();
    let in_folder = state.folder.is_some() && !choosing;
    ui.view(cx, ids!(lib_playlists_actions)).set_visible(
        cx,
        browsing && !in_folder && !choosing && provider_mode.uses_youtube(),
    );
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

    let count_text = if let Some(col) = opened_pl {
        let base = plural_ru(col.tracks.len(), "трек", "трека", "треков");
        let has_yt = col.tracks.iter().any(|t| t.is_youtube());
        let all_yt = !col.tracks.is_empty() && col.tracks.iter().all(|t| t.is_youtube());
        let has_ym = col.tracks.iter().any(|t| !t.is_youtube());
        if all_yt {
            format!("YT · {base}")
        } else if has_yt && has_ym {
            format!("YM + YT · {base}")
        } else if has_yt {
            format!("YT · {base}")
        } else {
            base
        }
    } else if let Some(artist) = opened_art {
        let total_rel = artist
            .albums_pager
            .as_ref()
            .map(|p| p.total as usize)
            .filter(|&t| t > artist.albums.len())
            .unwrap_or(artist.albums.len());
        let rel_txt = plural_ru(total_rel, "релиз", "релиза", "релизов");
        let has_yt = artist.artist.id.starts_with("yt:")
            || artist.albums.iter().any(|a| a.id.starts_with("yt:"))
            || artist.popular_tracks.iter().any(|t| t.is_youtube());
        if artist.artist.id.starts_with("yt:") {
            format!("YT · {rel_txt}")
        } else if has_yt {
            format!("YM + YT · {rel_txt}")
        } else {
            rel_txt
        }
    } else if entry_count == 0 {
        String::new()
    } else {
        match active_sub {
            LibrarySubTab::Playlists => plural_ru(entry_count, "элемент", "элемента", "элементов"),
            LibrarySubTab::Albums if state.lib_albums_show_artists && liked_artists_count > 0 => {
                plural_ru(entry_count, "артист", "артиста", "артистов")
            }
            LibrarySubTab::Albums => plural_ru(entry_count, "альбом", "альбома", "альбомов"),
            LibrarySubTab::Likes | LibrarySubTab::Offline | LibrarySubTab::History => {
                plural_ru(entry_count, "трек", "трека", "треков")
            }
        }
    };
    ui.label(cx, ids!(lib_count_label))
        .set_text(cx, &count_text);

    ui.label(cx, ids!(lib_header_label)).set_visible(cx, true);
    if let Some(col) = opened_pl {
        ui.view(cx, ids!(btn_lib_back)).set_visible(cx, true);
        ui.label(cx, ids!(lib_header_label)).set_text(cx, &col.title);
    } else if let Some(artist) = opened_art {
        ui.view(cx, ids!(btn_lib_back)).set_visible(cx, true);
        ui.label(cx, ids!(lib_header_label))
            .set_text(cx, &artist.artist.name);
    } else {
        ui.view(cx, ids!(btn_lib_back)).set_visible(
            cx,
            (browsing && in_folder) || choosing || state.return_route.is_some(),
        );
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
    ui.label(cx, ids!(lib_albums_mode_kicker))
        .set_text_color(cx, palette.text_secondary);
    ui.label(cx, ids!(btn_lib_albums_mode.lbl))
        .set_text_color(cx, palette.accent_primary);
    ui.label(cx, ids!(lib_artist_releases_kicker))
        .set_text_color(cx, palette.text_primary);
    ui.label(cx, ids!(btn_artist_releases_mode.lbl))
        .set_text_color(cx, palette.accent_primary);

    for id in [
        ids!(btn_lib_likes),
        ids!(btn_lib_playlists),
        ids!(btn_lib_albums),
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

    ui.label(cx, ids!(lib_import_yt_kicker))
        .set_text_color(cx, palette.text_secondary);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_lib_import_yt)),
        palette.bg_card,
        palette.border_subtle,
    );
    ui.label(cx, ids!(btn_lib_import_yt.content.label))
        .set_text_color(cx, palette.accent_primary);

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
    let mut input = ui.widget(cx, ids!(folder_input.input));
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
