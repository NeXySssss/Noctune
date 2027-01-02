use super::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // The entire masthead belongs to the feed, including the seasonal strip.
    mod.widgets.ClassicHomePage = ScrollYView{
        scroll_bars.scroll_bar_y.bounce_at_start: false
        scroll_bars.scroll_bar_y.bounce_at_end: false
        width: Fill height: Fill flow: Down
        clip_x: true clip_y: true
        View{
            width: Fill height: Fit flow: Down
            padding: Inset{bottom: 28}
            View{
                width: Fill height: 48
                padding: Inset{left: 16 right: 8}
                flow: Right align: Align{y: 0.5}
                brand := Label{
                    width: Fill padding: 0 text: "Noctune" max_lines: 1 text_overflow: Ellipsis
                    draw_text.color: #xffcc00
                    draw_text.text_style: theme.font_bold{font_size: 14.25}
                }
                home_quality := View{
                    width: Fit height: Fit
                    padding: Inset{right: 6}
                    flow: Right spacing: 5 align: Align{y: 0.5}
                    home_quality_dot := RoundedView{
                        width: 5 height: 5
                        draw_bg.color: #x38d9a9
                        draw_bg.border_radius: 1.25
                    }
                    home_quality_lbl := Label{
                        padding: 0 text: "FLAC"
                        draw_text.color: #x9c9891
                        draw_text.text_style: theme.font_code{font_size: 8.25}
                    }
                }
                shortcut_tree := ClassicTabItem{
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
                shortcut_stats := ClassicTabItem{
                    width: Fit height: 48
                    View{
                        width: Fit height: Fit flow: Right spacing: 6 align: Center
                        padding: Inset{left: 8 right: 8}
                        ClassicIconStatsOn{}
                        shortcut_stats_lbl := Label{
                            padding: 0 text: "Итоги"
                            draw_text.color: #xffffff
                            draw_text.text_style: theme.font_bold{font_size: 9.0}
                        }
                    }
                    press_pad := TouchPad{ a11y_name: "Статистика прослушиваний" }
                }
                shortcut_search := ClassicTabItem{
                    width: 48 height: 48
                    ClassicIconSearchOn{}
                    press_pad := TouchPad{ a11y_name: "Поиск" }
                }
            }
            light_strip := View{
                visible: false
                width: Fill height: 36
                margin: Inset{top: 2 bottom: 2}
                clip_x: true clip_y: true
                WinterLayer{bulbs: true}
            }

            wave_stage := View{
                width: Fill height: Fit
                flow: Overlay
                align: Center
                cursor: MouseCursor.Hand

                wave_orb := WaveOrb{ width: Fill height: 360 classic: true }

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
                            draw_text.text_style: theme.font_bold{font_size: 24.0}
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
                                light := View{ visible: false width: Fit height: Fit ClassicIconPlayWhite{ width: 36 height: 36 } }
                            }
                            wave_pause_ico := View{
                                visible: false width: Fit height: Fit
                                dark := View{ visible: true width: Fit height: Fit IconPauseDark{ width: 32 height: 32 } }
                                light := View{ visible: false width: Fit height: Fit ClassicIconPauseWhite{ width: 32 height: 32 } }
                            }
                        }
                    }

                    wave_sub_lbl := Label{
                        visible: false
                        padding: Inset{left: 20 right: 20}
                        max_lines: 1 text_overflow: Ellipsis
                        text: "Бесконечный поток под ваш вкус"
                        draw_text.color: #xebe6e0
                        draw_text.text_style: theme.font_regular{font_size: 9.5}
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
                        btn_wave_resume := ClassicTabItem{
                            height: 54
                            View{
                                width: Fill height: Fit flow: Right spacing: 12 align: Align{y: 0.5}
                                resume_play_ico := ClassicIconPlayWhite{ width: 18 height: 18 }
                                View{
                                    width: Fill height: Fit flow: Down spacing: 3
                                    resume_title := Label{
                                        width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                                        draw_text.color: #xffffff
                                        draw_text.text_style: theme.font_bold{font_size: 9.75}
                                    }
                                    resume_artist := ClassicNote{ max_lines: 1 text_overflow: Ellipsis }
                                }
                            }
                            press_pad := TouchPad{ a11y_name: "Продолжить трек волны" }
                        }
                        btn_wave_like := ClassicTabItem{
                            width: 48 height: 52
                            liked := View{ visible: false width: Fit height: Fit ClassicIconHeartFilled{} }
                            unliked := View{ width: Fit height: Fit ClassicIconHeartOutline{} }
                            press_pad := TouchPad{ a11y_name: "Нравится трек волны" }
                        }
                    }

                    btn_wave_tune := ClassicGlassPill{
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

            // Section 0: "Новые релизы"
            releases_section := View{
                visible: false
                width: Fill height: Fit
                flow: Down spacing: 0
                releases_header := View{
                    width: Fill height: Fit
                    padding: Inset{left: 16 right: 16 top: 6 bottom: 4}
                    flow: Right spacing: 8 align: Align{y: 0.5}
                    home_title_releases := Label{
                        width: Fill padding: 0
                        max_lines: 1 text_overflow: Ellipsis
                        text: "Новые релизы"
                        draw_text.color: #xf5f5f7
                        draw_text.text_style: theme.font_bold{font_size: 14.25}
                    }
                    btn_home_releases_filter := ClassicTabItem{
                        width: Fit height: 48
                        lbl := Label{
                            padding: Inset{left: 8 right: 4}
                            text: "Все"
                            draw_text.color: #xffcc00
                            draw_text.text_style: theme.font_bold{font_size: 9.75}
                        }
                        press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Фильтр новых релизов" }
                    }
                }
                releases_carousel_wrap := View{
                    width: Fill height: Fit
                    releases_carousel := ClassicNewReleasesCarousel{}
                }
            }

            // Section 0b: Track / Chart Shelf (YT Quick Picks / Trending)
            chart_tracks_section := View{
                visible: false
                width: Fill height: Fit
                flow: Down spacing: 0
                View{
                    width: Fill height: Fit
                    padding: Inset{left: 16 right: 16 top: 6 bottom: 12}
                    home_title_chart_tracks := Label{
                        width: Fill padding: 0
                        max_lines: 1 text_overflow: Ellipsis
                        text: "Быстрый выбор"
                        draw_text.color: #xf5f5f7
                        draw_text.text_style: theme.font_bold{font_size: 14.25}
                    }
                }
                chart_tracks_carousel := ClassicChartTracksCarousel{}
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
                        draw_text.text_style: theme.font_bold{font_size: 14.25}
                    }
                }
                editorial_carousel := ClassicEditorialCarousel{}
            }

            // Section 2: Grouped Collection Card
            View{
                width: Fill height: Fit
                padding: Inset{left: 16 right: 16 top: 18 bottom: 10}
                home_title_collection := Label{
                    padding: 0
                    text: "Коллекция"
                    draw_text.color: #xf5f5f7
                    draw_text.text_style: theme.font_bold{font_size: 14.25}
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

                row_home_likes := ClassicCollectionRow{
                    content.icon_box +: { draw_bg.color: #x2c141c ClassicIconHeartFilled{} }
                    content.body.title.text: "Мне нравится"
                    content.body.sub.text: "Любимые треки"
                }
                View{
                    width: Fill height: 1 padding: Inset{left: 64}
                    div_home_1 := SolidView{ width: Fill height: 1 draw_bg.color: #x22222c }
                }
                go_ai := ClassicCollectionRow{
                    content.icon_box +: { draw_bg.color: #x372e46 ClassicIconArtwork{} }
                    content.body.title.text: "Плейлист с ИИ"
                    content.body.sub.text: "Создать по описанию"
                    press_pad.a11y_name: "Создать плейлист с ИИ"
                }
                View{
                    width: Fill height: 1 padding: Inset{left: 64}
                    div_home_2 := SolidView{ width: Fill height: 1 draw_bg.color: #x22222c }
                }
                row_home_dj := ClassicCollectionRow{
                    content.icon_box +: { draw_bg.color: #x28200f ClassicIconDjGold{} }
                    content.body.title.text: "DJ-сет"
                    content.body.sub.text: "Плавные переходы"
                }
                View{
                    width: Fill height: 1 padding: Inset{left: 64}
                    div_home_3 := SolidView{ width: Fill height: 1 draw_bg.color: #x22222c }
                }
                row_home_smart := ClassicCollectionRow{
                    content.icon_box +: { draw_bg.color: #x1d172c ClassicIconShuffleViolet{} }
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
                        draw_text.text_style: theme.font_bold{font_size: 14.25}
                    }
                }
                playlists_carousel := ClassicPlaylistsCarousel{}
            }
        }
    }
}

pub(crate) fn sync(ui: &WidgetRef, cx: &mut Cx, state: &MobileState, core: Option<&PlayerCore>) {
    let show_tree = core.is_some_and(|c| {
        c.state.read().settings.show_holiday_tree(chrono::Local::now().date_naive())
    });
    ui.view(cx, ids!(shortcut_tree)).set_visible(cx, show_tree);
    let (
        wave_active,
        is_playing,
        wave_title,
        current_track,
        liked_count,
        liked_preview,
        q_badge,
        q_setting,
        playback_origin,
        cur_is_yt,
        yt_mix_pct,
        provider_mode,
    ) = if let Some(core) = core {
        let st = core.state.read();
        let mode = st.settings.effective_provider_mode();
        let preview = state.wave_preview.as_ref().filter(|t| {
            !st.wave_active && st.current_track.as_ref().is_none_or(|cur| cur.id != t.id)
        });
        let preview_liked = preview.is_some_and(|t| st.liked_ids.contains(&t.id));
        let yt_pct = if mode.is_hybrid() && st.settings.yt_music.enabled {
            st.settings.yt_music.super_wave_yt_percent
        } else {
            0
        };
        (
            st.wave_active,
            st.is_playing,
            st.wave_title.clone(),
            preview.cloned(),
            st.liked_tracks.len(),
            preview_liked,
            st.quality_badge.clone(),
            st.settings.quality,
            st.current_playback_origin,
            st.current_track.as_ref().is_some_and(|t| t.is_youtube()),
            yt_pct,
            mode,
        )
    } else {
        (
            false,
            false,
            String::new(),
            None,
            0,
            false,
            String::new(),
            AudioQuality::Lossless,
            noctune_core::PlaybackOrigin::default(),
            false,
            0,
            state.provider_mode,
        )
    };

    let (header_qual, header_mint) =
        format_home_header_quality(&q_badge, q_setting, playback_origin, cur_is_yt, provider_mode);
    ui.label(cx, ids!(home_quality_lbl))
        .set_text(cx, header_qual);
    let palette = render_snapshot().read().palette;
    tint(
        cx,
        ui.widget(cx, ids!(home_quality_dot)),
        if header_mint {
            palette.mint
        } else {
            palette.accent_primary
        },
    );

    show_wave_preview(ui, cx, current_track.as_ref(), liked_preview);

    let wave_playing = wave_active && is_playing;
    ui.view(cx, ids!(wave_play_ico))
        .set_visible(cx, !wave_playing);
    ui.view(cx, ids!(wave_pause_ico))
        .set_visible(cx, wave_playing);

    let default_wave_title = if provider_mode.is_youtube_only() {
        "Волна YouTube Music"
    } else {
        "Моя волна"
    };
    ui.label(cx, ids!(wave_title_lbl))
        .set_text(cx, default_wave_title);
    let custom_wave = wave_active
        && !wave_title.is_empty()
        && wave_title != "Моя волна"
        && wave_title != "Волна YouTube Music";
    let (wave_sub, show_wave_sub) = if provider_mode.is_youtube_only() {
        if custom_wave {
            (wave_title.clone(), true)
        } else {
            ("Бесконечный микс YouTube Music".to_owned(), true)
        }
    } else if provider_mode.is_yandex_only() {
        if custom_wave {
            (wave_title.clone(), true)
        } else {
            ("Бесконечный поток под ваш вкус".to_owned(), false)
        }
    } else if custom_wave && yt_mix_pct > 0 {
        (format!("{wave_title} · YT микс {yt_mix_pct}%"), true)
    } else if custom_wave {
        (wave_title.clone(), true)
    } else if yt_mix_pct > 0 {
        (format!("Супер-Волна · YT микс {yt_mix_pct}%"), true)
    } else {
        ("Бесконечный поток под ваш вкус".to_owned(), false)
    };
    ui.label(cx, ids!(wave_sub_lbl)).set_text(cx, &wave_sub);
    ui.label(cx, ids!(wave_sub_lbl))
        .set_visible(cx, show_wave_sub);
    ui.label(cx, ids!(btn_wave_tune.content.label)).set_text(
        cx,
        if provider_mode.uses_yandex() {
            "Настроить волну · На двоих"
        } else {
            "Настроить волну"
        },
    );

    let likes_sub = if core.is_some() {
        plural_ru(liked_count, "трек", "трека", "треков")
    } else {
        "Любимые треки".to_owned()
    };
    ui.label(cx, ids!(row_home_likes.content.body.sub))
        .set_text(cx, &likes_sub);

    let (has_nr, nr_shown, has_chart, chart_title, has_ed, has_pl) = {
        let snap = render_snapshot().read();
        (
            snap.new_releases_total > 0,
            snap.new_release_cards.len(),
            !snap.chart_track_cards.is_empty(),
            snap.chart_tracks_title.clone(),
            !snap.editorial_cards.is_empty(),
            !snap.playlist_cards.is_empty(),
        )
    };
    ui.view(cx, ids!(releases_section)).set_visible(cx, has_nr);
    ui.view(cx, ids!(releases_carousel_wrap))
        .set_visible(cx, nr_shown > 0);
    ui.label(cx, ids!(btn_home_releases_filter.lbl)).set_text(
        cx,
        if state.new_releases_albums_only {
            "Альбомы"
        } else {
            "Все"
        },
    );
    ui.view(cx, ids!(chart_tracks_section))
        .set_visible(cx, has_chart);
    if has_chart {
        let heading = if chart_title.trim().is_empty() {
            "Быстрый выбор"
        } else {
            chart_title.trim()
        };
        ui.label(cx, ids!(home_title_chart_tracks))
            .set_text(cx, heading);
    }
    ui.label(cx, ids!(home_title_editorial)).set_text(
        cx,
        if provider_mode.is_youtube_only() {
            "Для вас · YouTube Music"
        } else {
            "Для вас"
        },
    );
    ui.view(cx, ids!(editorial_section)).set_visible(cx, has_ed);
    ui.view(cx, ids!(playlists_section)).set_visible(cx, has_pl);
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    ui.label(cx, ids!(brand))
        .set_text_color(cx, palette.accent_primary);
    ui.label(cx, ids!(home_quality_lbl))
        .set_text_color(cx, palette.text_secondary);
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
    crate::widgets::primitives::set_vector_tint(
        cx,
        ui.widget(cx, ids!(resume_play_ico)),
        palette.text_primary,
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
        ids!(home_title_releases),
        ids!(home_title_chart_tracks),
        ids!(home_title_editorial),
        ids!(home_title_collection),
        ids!(home_title_playlists),
    ] {
        ui.label(cx, title_id)
            .set_text_color(cx, palette.text_primary);
    }
    ui.label(cx, ids!(btn_home_releases_filter.lbl))
        .set_text_color(cx, palette.accent_primary);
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
