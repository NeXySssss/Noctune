//! Home screen: Wave Hero (`height: Fit`), Editorial shelf, grouped Collection card, and Personal Playlists.

use crate::gestures::Contact;
use crate::runtime;
use crate::state::{LibrarySubTab, MobileState, NavRoute, UiAction, plural_ru, render_snapshot};
use crate::theme::ThemePalette;
use crate::widgets::{contact, tapped, tint, tint_with_border};
use makepad_widgets::*;
use noctune_api::Track;
use noctune_core::{JamRole, PlayerCore};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // The entire masthead belongs to the feed, including the seasonal strip.
    mod.widgets.HomePage = ScrollYView{
        scroll_bars.scroll_bar_y.bounce_at_start: false
        scroll_bars.scroll_bar_y.bounce_at_end: false
        width: Fill height: Fill flow: Down
        clip_x: true clip_y: true
        View{
            width: Fill height: Fit flow: Down
            padding: Inset{bottom: 28}
            light_strip := View{
                visible: false
                width: Fill height: 36
                clip_x: true clip_y: true
                WinterLayer{bulbs: true}
            }
            View{
                width: Fill height: 48
                padding: Inset{left: 16 right: 8}
                flow: Right align: Align{y: 0.5}
                brand := Label{
                    width: Fill padding: 0 text: "Noctune" max_lines: 1 text_overflow: Ellipsis
                    draw_text.color: #xffcc00
                    draw_text.text_style: theme.font_bold{font_size: 19.0}
                }
                shortcut_tree := TabItem{
                    visible: false width: 48 height: 48
                    Vector{
                        width: 29 height: 29 viewbox: vec4(0 0 32 32)
                        Path{d: "M16 4L24 15H21L28 25Q16 30 4 25L11 15H8Z" fill: #x51d4a0 stroke: false}
                        Path{d: "M16 5L24 15Q16 18 8 15Z" fill: #x99edbb stroke: false}
                        Path{d: "M16 0L17.6 3.8L22 4.2L18.6 7L19.6 11L16 8.8L12.4 11L13.4 7L10 4.2L14.4 3.8Z" fill: #xffd44a stroke: false}
                        Path{d: "M14 26V30H18V26Z" fill: #xf7c37a stroke: false}
                        Path{d: "M12 19a2 2 0 1 0 0 4a2 2 0 1 0 0-4M20 16a2 2 0 1 0 0 4a2 2 0 1 0 0-4" fill: #xff666b stroke: false}
                    }
                    press_pad := TouchPad{ a11y_name: "Музыкальная ёлка" }
                }
                shortcut_stats := TabItem{
                    width: Fit height: 48
                    View{
                        width: Fit height: Fit flow: Right spacing: 6 align: Center
                        padding: Inset{left: 8 right: 8}
                        IconStatsOn{}
                        shortcut_stats_lbl := Label{
                            padding: 0 text: "Итоги"
                            draw_text.color: #xffffff
                            draw_text.text_style: theme.font_bold{font_size: 12.0}
                        }
                    }
                    press_pad := TouchPad{ a11y_name: "Статистика прослушиваний" }
                }
                shortcut_search := TabItem{
                    width: 48 height: 48
                    IconSearchOn{}
                    press_pad := TouchPad{ a11y_name: "Поиск" }
                }
            }

            wave_stage := View{
                width: Fill height: Fit
                flow: Overlay
                align: Center
                cursor: MouseCursor.Hand

                wave_orb := WaveOrb{ width: Fill height: 360 }

                View{
                    width: Fill height: Fit
                    flow: Down spacing: 14
                    align: Center
                    padding: Inset{top: 22 bottom: 20}

                    wave_tap_center := View{
                        width: Fit height: Fit
                        flow: Down spacing: 20
                        align: Center
                        cursor: MouseCursor.Hand

                        wave_title_lbl := Label{
                            padding: 0 text: "Моя волна"
                            draw_text.color: #xffffff
                            draw_text.text_style: theme.font_bold{font_size: 32.0}
                        }
                        wave_play_disc := RoundedView{
                            width: 80 height: 80 align: Center flow: Overlay
                            draw_bg.color: #xffcc00
                            draw_bg.border_radius: 20.0
                            draw_bg.border_size: 1.0
                            draw_bg.border_color: #xffe270
                            wave_pad := TouchPad{
                                width: Fill height: Fill radius: 20.0
                                a11y_name: "Моя волна, воспроизведение или пауза"
                            }
                            wave_play_ico := View{
                                visible: true width: Fit height: Fit
                                dark := View{ visible: true width: Fit height: Fit IconPlayDark{ width: 36 height: 36 } }
                                light := View{ visible: false width: Fit height: Fit IconPlayWhite{ width: 36 height: 36 } }
                            }
                            wave_pause_ico := View{
                                visible: false width: Fit height: Fit
                                dark := View{ visible: true width: Fit height: Fit IconPauseDark{ width: 32 height: 32 } }
                                light := View{ visible: false width: Fit height: Fit IconPauseWhite{ width: 32 height: 32 } }
                            }
                        }
                    }

                    wave_sub_lbl := Label{
                        visible: false
                        padding: Inset{left: 20 right: 20}
                        max_lines: 1 text_overflow: Ellipsis
                        text: "Бесконечный поток под ваш вкус"
                        draw_text.color: #xebe6e0
                        draw_text.text_style: theme.font_regular{font_size: 12.5}
                    }

                    wave_resume := RoundedView{
                        visible: false width: Fill height: 58
                        margin: Inset{left: 20 right: 20}
                        flow: Right align: Align{y: 0.5}
                        padding: Inset{left: 14 right: 5}
                        draw_bg.color: #x1c1c22ed
                        draw_bg.border_radius: 7.0
                        draw_bg.border_size: 1.0
                        draw_bg.border_color: #x2c2c38
                        btn_wave_resume := TabItem{
                            height: 54
                            View{
                                width: Fill height: Fit flow: Right spacing: 12 align: Align{y: 0.5}
                                IconPlayWhite{ width: 18 height: 18 }
                                View{
                                    width: Fill height: Fit flow: Down spacing: 3
                                    resume_title := Label{
                                        width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                                        draw_text.color: #xffffff
                                        draw_text.text_style: theme.font_bold{font_size: 13.0}
                                    }
                                    resume_artist := Note{ max_lines: 1 text_overflow: Ellipsis }
                                }
                            }
                            press_pad := TouchPad{ a11y_name: "Продолжить трек волны" }
                        }
                        btn_wave_like := TabItem{
                            width: 48 height: 52
                            liked := View{ visible: false width: Fit height: Fit IconHeartFilled{} }
                            unliked := View{ width: Fit height: Fit IconHeartOutline{} }
                            press_pad := TouchPad{ a11y_name: "Нравится трек волны" }
                        }
                    }

                    btn_wave_tune := GlassPill{
                        width: Fit height: 48
                        draw_bg.color: #x151517cc
                        draw_bg.border_radius: 8.0
                        draw_bg.border_size: 1.0
                        draw_bg.border_color: #x2e2e3a
                        content.label.text: "Настроить волну"
                        press_pad.a11y_name: "Настроить волну"
                    }
                }
            }

            // Section 1: "Для вас"
            editorial_section := View{
                visible: false
                width: Fill height: Fit
                flow: Down spacing: 0
                View{
                    width: Fill height: Fit
                    padding: Inset{left: 16 right: 16 top: 6 bottom: 12}
                    home_title_editorial := Label{
                        padding: 0
                        text: "Для вас"
                        draw_text.color: #xf5f5f7
                        draw_text.text_style: theme.font_bold{font_size: 19.0}
                    }
                }
                editorial_carousel := EditorialCarousel{}
            }

            // Section 2: Grouped Collection Card
            View{
                width: Fill height: Fit
                padding: Inset{left: 16 right: 16 top: 18 bottom: 10}
                home_title_collection := Label{
                    padding: 0
                    text: "Коллекция"
                    draw_text.color: #xf5f5f7
                    draw_text.text_style: theme.font_bold{font_size: 19.0}
                }
            }
            home_collection_card := RoundedView{
                width: Fill height: Fit
                margin: Inset{left: 16 right: 16}
                flow: Down spacing: 0
                draw_bg.color: #x161618
                draw_bg.border_radius: 7.0
                draw_bg.border_size: 1.0
                draw_bg.border_color: #x22222c

                row_home_likes := CollectionRow{
                    content.icon_box +: { draw_bg.color: #x2c141c IconHeartFilled{} }
                    content.body.title.text: "Мне нравится"
                    content.body.sub.text: "Любимые треки"
                }
                View{
                    width: Fill height: 1 padding: Inset{left: 64}
                    div_home_1 := SolidView{ width: Fill height: 1 draw_bg.color: #x22222c }
                }
                go_ai := CollectionRow{
                    content.icon_box +: { draw_bg.color: #x372e46 IconArtwork{} }
                    content.body.title.text: "Плейлист с ИИ"
                    content.body.sub.text: "Создать по описанию"
                    press_pad.a11y_name: "Создать плейлист с ИИ"
                }
                View{
                    width: Fill height: 1 padding: Inset{left: 64}
                    div_home_2 := SolidView{ width: Fill height: 1 draw_bg.color: #x22222c }
                }
                row_home_dj := CollectionRow{
                    content.icon_box +: { draw_bg.color: #x28200f IconDjGold{} }
                    content.body.title.text: "DJ-сет"
                    content.body.sub.text: "Плавные переходы"
                }
                View{
                    width: Fill height: 1 padding: Inset{left: 64}
                    div_home_3 := SolidView{ width: Fill height: 1 draw_bg.color: #x22222c }
                }
                row_home_smart := CollectionRow{
                    content.icon_box +: { draw_bg.color: #x1d172c IconShuffleViolet{} }
                    content.body.title.text: "Умный микс"
                    content.body.sub.text: "Любимое и новое"
                }
            }

            // Section 3: Personal Playlists
            playlists_section := View{
                visible: true
                width: Fill height: Fit
                flow: Down spacing: 0
                View{
                    width: Fill height: Fit
                    padding: Inset{left: 16 right: 16 top: 22 bottom: 12}
                    home_title_playlists := Label{
                        padding: 0
                        text: "Ваши плейлисты"
                        draw_text.color: #xf5f5f7
                        draw_text.text_style: theme.font_bold{font_size: 19.0}
                    }
                }
                playlists_carousel := PlaylistsCarousel{}
            }
        }
    }
}

fn show_wave_preview(ui: &WidgetRef, cx: &mut Cx, track: Option<&Track>, liked: bool) {
    ui.view(cx, ids!(wave_resume))
        .set_visible(cx, track.is_some());
    if let Some(track) = track {
        ui.label(cx, ids!(resume_title))
            .set_text(cx, &track.display_title());
        ui.label(cx, ids!(resume_artist))
            .set_text(cx, &track.artist_names());
        ui.view(cx, ids!(btn_wave_like.liked))
            .set_visible(cx, liked);
        ui.view(cx, ids!(btn_wave_like.unliked))
            .set_visible(cx, !liked);
    }
}

pub(crate) fn sync(ui: &WidgetRef, cx: &mut Cx, state: &MobileState, core: Option<&PlayerCore>) {
    let show_tree = core.is_some_and(|c| {
        c.state.read().settings.show_holiday_tree(chrono::Local::now().date_naive())
    });
    ui.view(cx, ids!(shortcut_tree)).set_visible(cx, show_tree);
    let (wave_active, is_playing, wave_title, current_track, liked_count, liked_preview) =
        if let Some(core) = core {
            let st = core.state.read();
            let preview = state.wave_preview.as_ref().filter(|t| {
                !st.wave_active && st.current_track.as_ref().is_none_or(|cur| cur.id != t.id)
            });
            let preview_liked = preview.is_some_and(|t| st.liked_ids.contains(&t.id));
            (
                st.wave_active,
                st.is_playing,
                st.wave_title.clone(),
                preview.cloned(),
                st.liked_tracks.len(),
                preview_liked,
            )
        } else {
            (false, false, String::new(), None, 0, false)
        };

    show_wave_preview(ui, cx, current_track.as_ref(), liked_preview);

    let wave_playing = wave_active && is_playing;
    ui.view(cx, ids!(wave_play_ico))
        .set_visible(cx, !wave_playing);
    ui.view(cx, ids!(wave_pause_ico))
        .set_visible(cx, wave_playing);

    let wave_sub = if wave_active && !wave_title.is_empty() {
        wave_title.as_str()
    } else {
        "Бесконечный поток под ваш вкус"
    };
    ui.label(cx, ids!(wave_sub_lbl)).set_text(cx, wave_sub);
    ui.label(cx, ids!(wave_sub_lbl)).set_visible(
        cx,
        wave_active && !wave_title.is_empty() && wave_title != "Моя волна",
    );

    let likes_sub = if core.is_some() {
        plural_ru(liked_count, "трек", "трека", "треков")
    } else {
        "Любимые треки".to_owned()
    };
    ui.label(cx, ids!(row_home_likes.content.body.sub))
        .set_text(cx, &likes_sub);

    let (has_ed, has_pl) = {
        let snap = render_snapshot().read();
        (
            !snap.editorial_cards.is_empty(),
            !snap.playlist_cards.is_empty(),
        )
    };
    ui.view(cx, ids!(editorial_section)).set_visible(cx, has_ed);
    ui.view(cx, ids!(playlists_section)).set_visible(cx, has_pl);
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    ui.label(cx, ids!(brand))
        .set_text_color(cx, palette.accent_primary);
    ui.label(cx, ids!(shortcut_stats_lbl))
        .set_text_color(cx, palette.text_primary);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(wave_play_disc)),
        palette.accent_primary,
        palette.accent_hover,
    );
    let light_ink = palette.on_accent_hex == 0xffffff;
    ui.view(cx, ids!(wave_play_ico.dark))
        .set_visible(cx, !light_ink);
    ui.view(cx, ids!(wave_play_ico.light))
        .set_visible(cx, light_ink);
    ui.view(cx, ids!(wave_pause_ico.dark))
        .set_visible(cx, !light_ink);
    ui.view(cx, ids!(wave_pause_ico.light))
        .set_visible(cx, light_ink);

    let mut resume_bg = palette.bg_card;
    resume_bg.w = 0.93;
    tint_with_border(
        cx,
        ui.widget(cx, ids!(wave_resume)),
        resume_bg,
        palette.border_subtle,
    );
    ui.label(cx, ids!(resume_title))
        .set_text_color(cx, palette.text_primary);
    ui.label(cx, ids!(resume_artist))
        .set_text_color(cx, palette.text_secondary);

    let mut tune_bg = palette.bg_card;
    tune_bg.w = 0.85;
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_wave_tune)),
        tune_bg,
        palette.border_subtle,
    );
    ui.label(cx, ids!(btn_wave_tune.label))
        .set_text_color(cx, palette.text_primary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(home_collection_card)),
        palette.bg_card,
        palette.border_subtle,
    );
    for div_id in [ids!(div_home_1), ids!(div_home_2), ids!(div_home_3)] {
        tint(cx, ui.widget(cx, div_id), palette.border_subtle);
    }
    for title_id in [
        ids!(home_title_editorial),
        ids!(home_title_collection),
        ids!(home_title_playlists),
    ] {
        ui.label(cx, title_id)
            .set_text_color(cx, palette.text_primary);
    }
    for row_id in [
        ids!(row_home_likes),
        ids!(go_ai),
        ids!(row_home_dj),
        ids!(row_home_smart),
    ] {
        let row = ui.view(cx, row_id);
        row.label(cx, ids!(content.body.title))
            .set_text_color(cx, palette.text_primary);
        row.label(cx, ids!(content.body.sub))
            .set_text_color(cx, palette.text_muted);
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
    let is_guest = core
        .as_ref()
        .is_some_and(|c| c.state.read().jam.role == JamRole::Guest);

    if tapped(ui.widget(cx, ids!(shortcut_tree)), actions, cx) {
        return vec![UiAction::Navigate(NavRoute::Tree)];
    }
    if tapped(ui.widget(cx, ids!(shortcut_search)), actions, cx) {
        return vec![UiAction::Navigate(NavRoute::Search)];
    }
    if tapped(ui.widget(cx, ids!(shortcut_stats)), actions, cx) {
        out.push(UiAction::Navigate(NavRoute::Stats));
        return out;
    }
    if tapped(ui.widget(cx, ids!(go_ai)), actions, cx) {
        out.push(UiAction::OpenStudio { ai: true });
        return out;
    }
    if tapped(ui.widget(cx, ids!(btn_wave_tune)), actions, cx) {
        out.push(UiAction::OpenStudio { ai: false });
        return out;
    }
    if tapped(ui.widget(cx, ids!(row_home_likes)), actions, cx) {
        state.opened_playlist = None;
        state.lib_sub = LibrarySubTab::Likes;
        out.push(UiAction::Navigate(NavRoute::Library));
        return out;
    }

    if tapped(ui.widget(cx, ids!(btn_wave_like)), actions, cx) {
        if let (Some(core), Some(track)) = (core.as_ref(), state.wave_preview.clone()) {
            if core.state.read().account.as_ref().map(|a| a.account.uid) == state.wave_owner {
                let c = core.clone();
                runtime::spawn(async move {
                    c.toggle_like_track(track).await;
                });
            }
        }
        return out;
    }

    let wave_tapped = tapped(ui.widget(cx, ids!(btn_wave_resume)), actions, cx)
        || contact(ui.widget(cx, ids!(wave_pad)), actions) == Contact::Tap;
    if wave_tapped {
        if is_guest {
            out.push(UiAction::ShowToast(
                "Воспроизведением управляет ведущий Jam".into(),
            ));
            return out;
        }
        if let Some(core) = core {
            let is_wave_active = core.state.read().wave_active;
            if is_wave_active {
                core.toggle_play_pause();
                out.push(UiAction::SyncUi);
            } else {
                out.push(UiAction::ShowToast("Запускаем Мою волну".into()));
                runtime::spawn(async move {
                    core.resume_mobile_wave().await;
                });
            }
        }
        return out;
    }

    if tapped(ui.widget(cx, ids!(row_home_dj)), actions, cx) {
        if is_guest {
            out.push(UiAction::ShowToast(
                "Воспроизведением управляет ведущий Jam".into(),
            ));
            return out;
        }
        if let Some(core) = core {
            let tracks = core.state.read().liked_tracks.clone();
            if !tracks.is_empty() {
                out.push(UiAction::ShowToast("AI DJ Mix по любимым".into()));
                runtime::spawn(async move {
                    core.play_queue_dj_mix(tracks, 0).await;
                });
            }
        }
        return out;
    }

    if tapped(ui.widget(cx, ids!(row_home_smart)), actions, cx) {
        if is_guest {
            out.push(UiAction::ShowToast(
                "Воспроизведением управляет ведущий Jam".into(),
            ));
            return out;
        }
        if let Some(core) = core {
            let tracks = core.state.read().liked_tracks.clone();
            if !tracks.is_empty() {
                out.push(UiAction::ShowToast("Умный микс запущен".into()));
                runtime::spawn(async move {
                    core.play_queue_smart_shuffle(tracks, Some("Мне нравится".into()))
                        .await;
                });
            }
        }
        return out;
    }

    let (ed_cards, pl_cards) = {
        let snap = render_snapshot().read();
        (snap.editorial_cards.clone(), snap.playlist_cards.clone())
    };
    for (carousel_id, cards) in [
        (ids!(editorial_carousel), ed_cards),
        (ids!(playlists_carousel), pl_cards),
    ] {
        let carousel = ui.widget(cx, carousel_id).portal_list(cx, ids!(list));
        for (item_id, item) in carousel.items_with_actions(actions) {
            if tapped(item, actions, cx) {
                if let Some(card) = cards.get(item_id) {
                    out.push(UiAction::ExecuteEntry(card.action.clone()));
                }
            }
        }
    }

    out
}
