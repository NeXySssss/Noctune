use super::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.ClassicIconDevices = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{
            d: "M7 4h10a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2zM12 15.5a2.5 2.5 0 1 0 0-5a2.5 2.5 0 0 0 0 5zM12 7h0.1"
            fill: false stroke: #xe4e4ec stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }

    mod.widgets.ClassicMiniPlayerView = RoundedView{
        new_batch: true
        visible: false
        width: Fill height: 56
        margin: Inset{left: 8 right: 8 top: 2 bottom: 4}
        flow: Overlay
        draw_bg.color: #x232325
        draw_bg.border_radius: 10.0
        draw_bg.border_size: 1.0
        draw_bg.border_color: #x30303c

        mini_progress := mod.widgets.ProgressFill{}

        View{
            width: Fill height: 56
            padding: Inset{left: 8 right: 4}
            flow: Right spacing: 0
            align: Align{y: 0.5}

            mini_open_hit := View{
                width: Fill height: Fill flow: Overlay clip_x: true
                mini_current := ClassicMiniCard{}
                mini_neighbor := ClassicMiniCard{visible: false}
                row_pad := mod.widgets.TouchPad{pull_player: true swipe_tracks: true}
            }
            btn_mini_devices := View{
                flow: Overlay
                width: 48 height: 48
                align: Center
                show_bg: true
                cursor: MouseCursor.Hand
                draw_bg.color: #x00000000
                View{
                    width: Fit height: Fit flow: Right spacing: 2 align: Center
                    mod.widgets.ClassicIconDevices{ width: 20 height: 20 }
                    mini_devices_dot := RoundedView{
                        visible: false
                        width: 5 height: 5
                        draw_bg.color: #xffcc00
                        draw_bg.border_radius: 1.25
                    }
                }
                press_pad := mod.widgets.TouchPad{ a11y_name: "Устройства Noctune Connect" }
            }
            btn_mini_like := ClassicTabItem{
                width: 40 height: 48
                liked := View{visible: false width: Fit height: Fit ClassicIconHeartFilled{}}
                unliked := View{width: Fit height: Fit ClassicIconHeartOutline{}}
                press_pad := mod.widgets.TouchPad{ a11y_name: "Отметить трек сердечком" }
            }
            btn_mini_play := View{
                flow: Overlay
                width: 40 height: 48
                align: Center
                show_bg: true
                cursor: MouseCursor.Hand
                draw_bg.color: #x00000000
                mini_ico_play := View{ visible: true width: Fit height: Fit ClassicIconPlayWhite{} }
                mini_ico_pause := View{ visible: false width: Fit height: Fit ClassicIconPauseWhite{} }
                press_pad := mod.widgets.TouchPad{ a11y_name: "Воспроизведение или пауза" }
            }
            btn_mini_next := View{
                flow: Overlay
                width: 40 height: 48
                align: Center
                show_bg: true
                cursor: MouseCursor.Hand
                draw_bg.color: #x00000000
                ClassicIconNext{}
                press_pad := mod.widgets.TouchPad{ a11y_name: "Следующий трек" }
            }
        }
    }

    mod.widgets.ClassicNowPlayingResponsive = mod.widgets.NowPlayingResponsiveBase{
        width: Fill height: Fill
        flow: Down spacing: 4
        padding: Inset{
            top: mod.widgets.SAFE_INSET_PAD_TOP + 2.0
            right: mod.widgets.SAFE_INSET_PAD_RIGHT + 22.0
            bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 22.0
            left: mod.widgets.SAFE_INSET_PAD_LEFT + 22.0
        }

        // >= 48dp drag handle touch height with sleek 4dp visual pill
        drag_handle := View{
            width: Fill height: 48 flow: Overlay
            align: Align{x: 0.5 y: 0.45}
            handle_pad := mod.widgets.TouchPad{pull_player: true a11y_name: "Свернуть плеер"}
            RoundedView{ width: 38 height: 4 draw_bg.color: #x4e4e5c draw_bg.border_radius: 1.0 }
        }

        // Top controls bar
        np_top_bar := View{
            width: Fill height: 48
            flow: Right spacing: 8
            align: Align{y: 0.5}
            btn_np_close := View{
                flow: Overlay
                width: 48 height: 48
                align: Center
                show_bg: true
                cursor: MouseCursor.Hand
                draw_bg.color: #x00000000
                ClassicIconChevronDown{width: 26 height: 26}
                press_pad := mod.widgets.TouchPad{ a11y_name: "Свернуть плеер" }
            }
            View{
                width: Fill height: 48
                padding: Inset{left: 4 right: 4}
                align: Center
                clip_x: true
                np_quality_pill := ClassicTabItem{
                    width: Fit height: 48
                    pill := RoundedView{
                        width: Fit height: 24
                        padding: Inset{left: 10 right: 10}
                        align: Center
                        draw_bg.color: #x1d1d26
                        draw_bg.border_radius: 6.0
                        draw_bg.border_size: 1.0
                        draw_bg.border_color: #x2c2c38
                        np_quality_label := Label{
                            width: Fit padding: 0
                            max_lines: 1 text_overflow: Ellipsis
                            text: "FLAC"
                            draw_text.color: #xe4e4ec
                            draw_text.text_style: theme.font_bold{font_size: 8.25}
                        }
                    }
                    press_pad := mod.widgets.TouchPad{ width: Fill height: Fill a11y_name: "Источник и версии с YouTube" }
                }
            }
            np_eq := ClassicGlassPill{
                height: 48 width: 48
                content.padding: 0
                draw_bg.color: #x00000000
                draw_bg.border_color: #x2c2c38
                content.label.text: "EQ"
                press_pad.a11y_name: "Эквалайзер"
            }
            btn_np_lyrics := View{
                flow: Overlay
                width: 48 height: 48
                align: Center
                show_bg: true
                cursor: MouseCursor.Hand
                draw_bg.color: #x00000000
                np_lyrics_off := View{ visible: true width: Fit height: Fit ClassicIconLyricsOff{width: 24 height: 24} }
                np_lyrics_on := View{ visible: false width: Fit height: Fit ClassicIconLyricsOn{width: 24 height: 24} }
                press_pad := mod.widgets.TouchPad{ a11y_name: "Текст песни" }
            }
        }

        // Responsive body: vertical stack in portrait, two columns in compact/landscape
        np_body := View{
            width: Fill height: Fill
            flow: Down spacing: 8

            np_stage_wrap := mod.widgets.RouteStage{
                width: Fill height: Fill
                flow: Overlay
                clip_x: true clip_y: true
                edge_zone_dp: 0.0
                allow_full_width_swipe: true

                np_cover_stage := RoundedView{
                    flow: Overlay
                    visible: true
                    width: Fill height: Fill
                    draw_bg.color: #x00000000
                    draw_bg.border_radius: 8.0
                    draw_bg.border_size: 0.0
                    draw_bg.border_color: #x2c2c38
                    align: Center
                    clip_x: true
                    art_current := View{
                        width: Fill height: Fill flow: Overlay align: Center
                        ClassicArtCard{}
                    }
                    art_neighbor := View{
                        visible: false width: Fill height: Fill flow: Overlay align: Center
                        ClassicArtCard{}
                    }
                    press_pad := mod.widgets.TouchPad{pull_player: true swipe_tracks: true}
                }

                np_lyrics_stage := View{
                    visible: false
                    width: Fill height: Fill
                    flow: Down spacing: 6
                    lyrics_list := mod.widgets.ClassicLyricsList{}
                    lyrics_return := ClassicGlassPill{visible: false height: 48 content.label.text: "К текущей строке"}
                    lyrics_retry := ClassicGlassPill{visible: false height: 48 content.label.text: "Повторить"}
                }
            }

            np_controls_col := View{
                width: Fill height: Fit
                flow: Down spacing: 8

                np_remote_banner := RoundedView{
                    visible: false
                    width: Fill height: Fit
                    padding: Inset{left: 12 right: 6 top: 4 bottom: 4}
                    flow: Right spacing: 8 align: Align{y: 0.5}
                    draw_bg.color: #x302918
                    draw_bg.border_radius: 8.0
                    draw_bg.border_size: 1.0
                    draw_bg.border_color: #x544522
                    np_remote_label := Label{
                        width: Fill padding: 0
                        max_lines: 1 text_overflow: Ellipsis
                        text: ""
                        draw_text.color: #xffedc2
                        draw_text.text_style: theme.font_bold{font_size: 9.0}
                    }
                    btn_np_listen_here := ClassicAccentBtn{
                        width: Fit height: 48
                        content.padding: Inset{left: 12 right: 12}
                        content.label.text: "Слушать здесь"
                        press_pad.a11y_name: "Слушать на этом устройстве"
                    }
                }

                // Track Title + Artist + Heart (fixed 2-line caption height so np_cover_stage never jumps mid-swipe)
                View{
                    width: Fill height: Fit
                    flow: Right spacing: 12
                    align: Align{y: 0.5}
                    caption_clip := View{
                        width: Fill height: 98 flow: Overlay clip_x: true clip_y: true
                        align: Align{y: 0.5}
                        caption_current := ClassicCaptionCard{}
                        caption_neighbor := ClassicCaptionCard{visible: false}
                    }
                    btn_np_like := View{
                        flow: Overlay
                        width: 48 height: 48
                        align: Center
                        show_bg: true
                        cursor: MouseCursor.Hand
                        draw_bg.color: #x00000000
                        np_heart_off := View{ visible: true width: Fit height: Fit ClassicIconHeartOutline{width: 26 height: 26} }
                        np_heart_on := View{ visible: false width: Fit height: Fit ClassicIconHeartFilled{width: 26 height: 26} }
                        press_pad := mod.widgets.TouchPad{ a11y_name: "Отметить трек сердечком" }
                    }
                }

                // SeekBar + Timestamps
                View{
                    width: Fill height: Fit
                    flow: Down spacing: 2
                    np_seek := SeekBar{}
                    View{
                        width: Fill height: Fit
                        padding: Inset{left: 6 right: 6}
                        flow: Right align: Align{y: 0.5}
                        np_pos_label := Label{ padding: 0 text: "0:00" draw_text.color: #x99999f draw_text.text_style: theme.font_regular{font_size: 8.75} }
                        np_source_label := Label{
                            width: Fill padding: Inset{left: 8 right: 8}
                            align: Align{x: 0.5}
                            max_lines: 1 text_overflow: Ellipsis
                            text: ""
                            draw_text.color: #x99999f
                            draw_text.text_style: theme.font_code{font_size: 8.25}
                        }
                        np_dur_label := Label{ padding: 0 text: "0:00" draw_text.color: #x99999f draw_text.text_style: theme.font_regular{font_size: 8.75} }
                    }
                }

                // Main Transport Controls
                np_transport_row := View{
                    width: Fill height: 68
                    flow: Right spacing: 0
                    align: Align{y: 0.5}

                    btn_np_shuffle := View{
                        flow: Overlay
                        width: Fill height: 48
                        align: Center
                        show_bg: true
                        cursor: MouseCursor.Hand
                        draw_bg.color: #x00000000
                        np_shuf_off := View{ visible: true width: Fit height: Fit ClassicIconShuffleOff{} }
                        np_shuf_on := View{ visible: false width: Fit height: Fit ClassicIconShuffleOn{} }
                        press_pad := mod.widgets.TouchPad{ a11y_name: "Перемешивание" }
                    }
                    btn_np_prev := View{
                        flow: Overlay
                        width: Fill height: 50
                        align: Center
                        show_bg: true
                        cursor: MouseCursor.Hand
                        draw_bg.color: #x00000000
                        ClassicIconPrev{width: 32 height: 32}
                        press_pad := mod.widgets.TouchPad{ a11y_name: "Предыдущий трек" }
                    }
                    btn_np_play := RoundedView{
                        flow: Overlay
                        width: 76 height: 60
                        align: Center
                        cursor: MouseCursor.Hand
                        draw_bg.color: #xffcc00
                        draw_bg.border_radius: 10.0
                        draw_bg.border_size: 1.0
                        draw_bg.border_color: #xffe270
                        np_ico_play := View{
                            visible: true width: Fit height: Fit flow: Overlay
                            dark := View{ visible: true width: Fit height: Fit IconPlayDark{width: 34 height: 34} }
                            light := View{ visible: false width: Fit height: Fit ClassicIconPlayWhite{width: 34 height: 34} }
                        }
                        np_ico_pause := View{
                            visible: false width: Fit height: Fit flow: Overlay
                            dark := View{ visible: true width: Fit height: Fit IconPauseDark{width: 34 height: 34} }
                            light := View{ visible: false width: Fit height: Fit ClassicIconPauseWhite{width: 34 height: 34} }
                        }
                        press_pad := mod.widgets.TouchPad{ radius: 10.0 a11y_name: "Воспроизведение или пауза" }
                    }
                    btn_np_next := View{
                        flow: Overlay
                        width: Fill height: 50
                        align: Center
                        show_bg: true
                        cursor: MouseCursor.Hand
                        draw_bg.color: #x00000000
                        ClassicIconNext{width: 32 height: 32}
                        press_pad := mod.widgets.TouchPad{ a11y_name: "Следующий трек" }
                    }
                    btn_np_repeat := View{
                        flow: Overlay
                        width: Fill height: 48
                        align: Center
                        show_bg: true
                        cursor: MouseCursor.Hand
                        draw_bg.color: #x00000000
                        np_rep_off := View{ visible: true width: Fit height: Fit ClassicIconRepeatOff{} }
                        np_rep_on := View{ visible: false width: Fit height: Fit ClassicIconRepeatOn{} }
                        press_pad := mod.widgets.TouchPad{ a11y_name: "Повтор" }
                    }
                }

                // Bottom actions row
                View{
                    width: Fill height: 48 flow: Right spacing: 6
                    btn_np_queue := ClassicSubtleBtn{
                        draw_bg.color: #x49395f
                        draw_bg.border_color: #x614e7c
                        content.label.draw_text.color: #xf3e7ff
                        width: Fill height: 48
                        content.label.text: "Очередь"
                        press_pad.a11y_name: "Очередь"
                    }
                    btn_np_offline := ClassicSubtleBtn{
                        width: Fill height: 48
                        content.label.text: "Скачать"
                        press_pad.a11y_name: "Сохранить для офлайна"
                    }
                    btn_np_devices := ClassicHeaderIcon{
                        width: 48 height: 48
                        show_bg: true draw_bg.color: #x00000000
                        View{
                            width: Fit height: Fit flow: Right spacing: 2 align: Center
                            mod.widgets.ClassicIconDevices{width: 22 height: 22}
                            np_devices_dot := RoundedView{
                                visible: false
                                width: 5 height: 5
                                draw_bg.color: #xffcc00
                                draw_bg.border_radius: 1.25
                            }
                        }
                        press_pad.a11y_name: "Устройства Noctune Connect"
                    }
                    btn_np_more := ClassicHeaderIcon{
                        show_bg: true draw_bg.color: #x00000000
                        ClassicIconMore{width: 26 height: 26}
                        press_pad.a11y_name: "Действия с треком"
                    }
                }
            }
        }
    }

    mod.widgets.ClassicNowPlayingOverlay = View{
        visible: false
        width: Fill height: Fill
        flow: Overlay
        show_bg: true
        draw_bg +: {
            bg_color: instance(#x06060a)
            glow_color: instance(#x241922)
            pixel: fn() {
                let uv = self.pos
                let d = length((uv - vec2(0.5, 0.28)) * vec2(1.0, 1.25))
                let glow = exp(-d * d * 2.4)
                let col = mix(self.bg_color.rgb, self.glow_color.rgb, glow * 0.55)
                return vec4(col.x, col.y, col.z, 1.0)
            }
        }
        mod.widgets.ClassicNowPlayingResponsive{}
    }
}

pub(crate) fn sync(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    core: Option<&PlayerCore>,
) {
    let np_transitioning = ui.route_stage(cx, ids!(np_stage_wrap)).is_transitioning();
    if !np_transitioning {
        ui.view(cx, ids!(np_cover_stage))
            .set_visible(cx, !state.lyrics_open);
        ui.view(cx, ids!(np_lyrics_stage))
            .set_visible(cx, state.lyrics_open);
    }
    crate::screens::sync_route_stage_config(ui, cx, state);
    let devices_active = state.connect.is_remote || state.connect.connected;
    let dot_col = if state.connect.is_remote {
        state.palette.accent_primary
    } else {
        state.palette.mint
    };
    ui.view(cx, ids!(mini_devices_dot))
        .set_visible(cx, devices_active);
    ui.view(cx, ids!(np_devices_dot))
        .set_visible(cx, devices_active);
    tint(cx, ui.widget(cx, ids!(mini_devices_dot)), dot_col);
    tint(cx, ui.widget(cx, ids!(np_devices_dot)), dot_col);
    ui.view(cx, ids!(np_remote_banner))
        .set_visible(cx, !state.lyrics_open && state.connect.is_remote);
    if state.connect.is_remote {
        let label = if state.connect.active_device_name.trim().is_empty() {
            "Играет на другом устройстве".to_owned()
        } else {
            format!("Играет на {}", state.connect.active_device_name.trim())
        };
        ui.label(cx, ids!(np_remote_label)).set_text(cx, &label);
    }
    ui.view(cx, ids!(np_lyrics_off))
        .set_visible(cx, !state.lyrics_open);
    ui.view(cx, ids!(np_lyrics_on))
        .set_visible(cx, state.lyrics_open);
    // Keep btn_np_more visible even for Jam Guest so Guest can open TrackActionsSheet (M15).
    ui.view(cx, ids!(btn_np_more)).set_visible(cx, true);
    let Some(core) = core else {
        if let Some(tr) = render_snapshot().read().current_track.clone() {
            let title = tr.display_title();
            let artist = tr.artist_names();
            ui.label(cx, ids!(mini_current.mini_title))
                .set_text(cx, &title);
            ui.label(cx, ids!(mini_current.mini_artist))
                .set_text(cx, &artist);
            ui.label(cx, ids!(caption_current.np_title))
                .set_text(cx, &title);
            ui.label(cx, ids!(caption_current.np_artist))
                .set_text(cx, &artist);
        } else {
            clear_now_playing_ui(ui, cx);
        }
        ui.label(cx, ids!(np_eq.label)).set_text(cx, "EQ");
        return;
    };
    let clock = core.playback_clock_snapshot();
    let st = core.state.read();

    let cover_candidates = if let Some(ref tr) = st.current_track {
        let clock_matches = clock.track_id.as_deref() == Some(tr.id.as_str());
        let duration = if clock_matches {
            clock.duration_secs
        } else if st.duration_secs.is_finite() && st.duration_secs > 0.0 {
            st.duration_secs
        } else {
            0.0
        };
        let clamped_pos = if duration > 0.0 {
            let raw = if clock_matches {
                clock.position_secs
            } else if st.position_secs.is_finite() {
                st.position_secs
            } else {
                0.0
            };
            raw.clamp(0.0, duration)
        } else {
            0.0
        };
        let frac = if duration > 0.5 {
            (clamped_pos / duration).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let display_pos = {
            let mut snap = render_snapshot().write();
            snap.progress_frac = frac;
            if snap.seek_dragging {
                (snap.seek_preview_frac as f64 * duration).clamp(0.0, duration)
            } else {
                clamped_pos
            }
        };

        let saved = st.offline_tracks.iter().any(|(t, _)| t.id == tr.id);
        ui.label(cx, ids!(btn_np_offline.label))
            .set_text(cx, if saved { "Скачано" } else { "Скачать" });

        let mini_title = if st.dj_mixing {
            if let Some(ref nxt) = st.dj_next_track {
                format!("{} › {}", tr.display_title(), nxt.display_title())
            } else {
                tr.display_title()
            }
        } else {
            tr.display_title()
        };
        ui.label(cx, ids!(mini_current.mini_title))
            .set_text(cx, &mini_title);
        let artist_line = if st.current_playback_origin.is_youtube() {
            format!("{} · {}", st.current_playback_origin.badge(), tr.artist_names())
        } else if tr.is_youtube() {
            format!("YT · {}", tr.artist_names())
        } else {
            tr.artist_names()
        };
        let mini_artist = if state.connect.is_remote
            && !state.connect.active_device_name.trim().is_empty()
        {
            format!(
                "На {} · {artist_line}",
                state.connect.active_device_name.trim()
            )
        } else {
            artist_line
        };
        let mini_artist_lbl = ui.label(cx, ids!(mini_current.mini_artist));
        mini_artist_lbl.set_text(cx, &mini_artist);
        mini_artist_lbl.set_text_color(
            cx,
            if state.connect.is_remote || st.current_playback_origin.is_youtube() || tr.is_youtube() {
                state.palette.accent_primary
            } else {
                state.palette.text_muted
            },
        );
        ui.view(cx, ids!(mini_ico_play))
            .set_visible(cx, !st.is_playing);
        ui.view(cx, ids!(mini_ico_pause))
            .set_visible(cx, st.is_playing);

        let is_liked = st.liked_ids.contains(&tr.id);
        ui.view(cx, ids!(btn_mini_like.liked))
            .set_visible(cx, is_liked);
        ui.view(cx, ids!(btn_mini_like.unliked))
            .set_visible(cx, !is_liked);

        ui.label(cx, ids!(caption_current.np_title))
            .set_text(cx, &tr.display_title());
        ui.label(cx, ids!(caption_current.np_artist))
            .set_text(cx, &tr.artist_names());
        ui.view(cx, ids!(np_heart_off)).set_visible(cx, !is_liked);
        ui.view(cx, ids!(np_heart_on)).set_visible(cx, is_liked);
        ui.view(cx, ids!(np_ico_play))
            .set_visible(cx, !st.is_playing);
        ui.view(cx, ids!(np_ico_pause))
            .set_visible(cx, st.is_playing);

        let shuf_on = st.shuffle || st.smart_shuffle;
        ui.view(cx, ids!(np_shuf_off)).set_visible(cx, !shuf_on);
        ui.view(cx, ids!(np_shuf_on)).set_visible(cx, shuf_on);
        let rep_on = st.repeat != RepeatMode::None;
        ui.view(cx, ids!(np_rep_off)).set_visible(cx, !rep_on);
        ui.view(cx, ids!(np_rep_on)).set_visible(cx, rep_on);

        let (qual_display, is_mint, is_accent) = super::format_np_quality_pill(&st);
        ui.label(cx, ids!(np_quality_label))
            .set_text(cx, &qual_display);
        let src_lbl = ui.label(cx, ids!(np_source_label));
        src_lbl.set_text(cx, &super::format_np_source(&st, saved));
        src_lbl.set_text_color(
            cx,
            if is_mint && st.current_track_uncensor_badge.is_some() {
                state.palette.mint
            } else if is_accent {
                state.palette.accent_primary
            } else {
                state.palette.text_muted
            },
        );
        ui.label(cx, ids!(np_pos_label))
            .set_text(cx, &fmt_time(display_pos));
        ui.label(cx, ids!(np_dur_label))
            .set_text(cx, &fmt_time(duration));

        Some((
            tr.cover_url(400),
            tr.cover_url(200),
            st.current_cover_path.clone(),
        ))
    } else {
        None
    };

    let eq_enabled = st.settings.eq.enabled;
    drop(st);

    if let Some((url400, url200, current_cover_path)) = cover_candidates {
        let resolved_cover = {
            let snap = render_snapshot().read();
            url400
                .as_deref()
                .and_then(|u| snap.cover_paths.get(u).cloned())
                .or_else(|| url200.as_deref().and_then(|u| snap.cover_paths.get(u).cloned()))
                .or(current_cover_path)
        }
        .or_else(|| url400.as_deref().and_then(visible_cover));

        ui.view(cx, ids!(mini_current.cover_wrap.placeholder))
            .set_visible(cx, resolved_cover.is_none());
        ui.widget(cx, ids!(mini_current.cover_wrap.mini_cover))
            .set_visible(cx, resolved_cover.is_some());
        ui.widget(cx, ids!(art_current.np_cover))
            .set_visible(cx, resolved_cover.is_some());
        ui.view(cx, ids!(art_current.np_placeholder))
            .set_visible(cx, resolved_cover.is_none());

        if let Some(ref p) = resolved_cover {
            let _ = ui
                .image(cx, ids!(mini_current.cover_wrap.mini_cover))
                .load_image_file_in_background(cx, p);
            let _ = ui
                .image(cx, ids!(art_current.np_cover))
                .load_image_file_in_background(cx, p);
            let _ = ui
                .image(cx, ids!(queue_now_cover))
                .load_image_file_in_background(cx, p);
        } else {
            ui.image(cx, ids!(mini_current.cover_wrap.mini_cover))
                .set_texture(cx, None);
            ui.image(cx, ids!(art_current.np_cover))
                .set_texture(cx, None);
            ui.image(cx, ids!(queue_now_cover)).set_texture(cx, None);
        }
    } else {
        clear_now_playing_ui(ui, cx);
    }

    ui.label(cx, ids!(np_eq.label))
        .set_text(cx, if eq_enabled { "EQ •" } else { "EQ" });
}

fn clear_now_playing_ui(ui: &WidgetRef, cx: &mut Cx) {
    render_snapshot().write().progress_frac = 0.0;
    ui.label(cx, ids!(mini_current.mini_title))
        .set_text(cx, "");
    ui.label(cx, ids!(mini_current.mini_artist))
        .set_text(cx, "");
    ui.label(cx, ids!(caption_current.np_title))
        .set_text(cx, "");
    ui.label(cx, ids!(caption_current.np_artist))
        .set_text(cx, "");
    ui.label(cx, ids!(np_pos_label)).set_text(cx, "0:00");
    ui.label(cx, ids!(np_dur_label)).set_text(cx, "0:00");
    ui.label(cx, ids!(np_quality_label)).set_text(cx, "");
    ui.label(cx, ids!(np_source_label)).set_text(cx, "");
    ui.label(cx, ids!(btn_np_offline.label))
        .set_text(cx, "Скачать");
    ui.view(cx, ids!(btn_mini_like.liked))
        .set_visible(cx, false);
    ui.view(cx, ids!(btn_mini_like.unliked))
        .set_visible(cx, true);
    ui.view(cx, ids!(np_heart_off)).set_visible(cx, true);
    ui.view(cx, ids!(np_heart_on)).set_visible(cx, false);
    ui.view(cx, ids!(mini_ico_play)).set_visible(cx, true);
    ui.view(cx, ids!(mini_ico_pause)).set_visible(cx, false);
    ui.view(cx, ids!(np_ico_play)).set_visible(cx, true);
    ui.view(cx, ids!(np_ico_pause)).set_visible(cx, false);
    ui.view(cx, ids!(mini_current.cover_wrap.placeholder))
        .set_visible(cx, true);
    ui.widget(cx, ids!(mini_current.cover_wrap.mini_cover))
        .set_visible(cx, false);
    ui.widget(cx, ids!(art_current.np_cover))
        .set_visible(cx, false);
    ui.view(cx, ids!(art_current.np_placeholder))
        .set_visible(cx, true);
    ui.image(cx, ids!(mini_current.cover_wrap.mini_cover))
        .set_texture(cx, None);
    ui.image(cx, ids!(art_current.np_cover))
        .set_texture(cx, None);
    ui.image(cx, ids!(queue_now_cover)).set_texture(cx, None);
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    tint_with_border(
        cx,
        ui.widget(cx, ids!(mini_player)),
        palette.bg_input,
        palette.border_subtle,
    );
    ui.label(cx, ids!(mini_current.mini_title))
        .set_text_color(cx, palette.text_primary);
    ui.label(cx, ids!(mini_current.mini_artist))
        .set_text_color(cx, palette.text_muted);

    let mut np = ui.widget(cx, ids!(now_playing_overlay));
    script_apply_eval!(cx, np, {
        draw_bg +: {
            bg_color: #(palette.bg_outer)
            glow_color: #(palette.accent_surface)
        }
    });

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_np_play)),
        palette.accent_primary,
        palette.accent_hover,
    );
    let white_ink = palette.on_accent_hex == 0xffffff;
    ui.view(cx, ids!(np_ico_play.dark))
        .set_visible(cx, !white_ink);
    ui.view(cx, ids!(np_ico_play.light))
        .set_visible(cx, white_ink);
    ui.view(cx, ids!(np_ico_pause.dark))
        .set_visible(cx, !white_ink);
    ui.view(cx, ids!(np_ico_pause.light))
        .set_visible(cx, white_ink);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(np_quality_pill.pill)),
        palette.bg_card,
        palette.border_subtle,
    );
    ui.label(cx, ids!(np_quality_label))
        .set_text_color(cx, palette.text_primary);
    ui.label(cx, ids!(np_source_label))
        .set_text_color(cx, palette.text_muted);
    ui.label(cx, ids!(caption_current.np_title))
        .set_text_color(cx, palette.text_primary);
    ui.label(cx, ids!(caption_current.np_artist))
        .set_text_color(cx, palette.text_secondary);
    ui.label(cx, ids!(caption_neighbor.np_title))
        .set_text_color(cx, palette.text_primary);
    ui.label(cx, ids!(caption_neighbor.np_artist))
        .set_text_color(cx, palette.text_secondary);
    ui.label(cx, ids!(np_pos_label))
        .set_text_color(cx, palette.text_muted);
    ui.label(cx, ids!(np_dur_label))
        .set_text_color(cx, palette.text_muted);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(np_eq)),
        palette.bg_card,
        palette.border_subtle,
    );
    ui.label(cx, ids!(np_eq.label))
        .set_text_color(cx, palette.text_primary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_np_queue)),
        palette.accent_surface,
        palette.border_strong,
    );
    ui.label(cx, ids!(btn_np_queue.label))
        .set_text_color(cx, palette.text_primary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_np_offline)),
        palette.bg_elevated,
        palette.border_subtle,
    );
    ui.label(cx, ids!(btn_np_offline.label))
        .set_text_color(cx, palette.text_primary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(lyrics_return)),
        palette.bg_elevated,
        palette.border_subtle,
    );
    ui.label(cx, ids!(lyrics_return.label))
        .set_text_color(cx, palette.text_primary);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(lyrics_retry)),
        palette.bg_elevated,
        palette.border_subtle,
    );
    ui.label(cx, ids!(lyrics_retry.label))
        .set_text_color(cx, palette.text_primary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(np_remote_banner)),
        palette.accent_surface,
        palette.accent_primary,
    );
    ui.label(cx, ids!(np_remote_label))
        .set_text_color(cx, palette.text_primary);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_np_listen_here)),
        palette.accent_primary,
        palette.accent_hover,
    );
    ui.label(cx, ids!(btn_np_listen_here.label))
        .set_text_color(cx, palette.on_accent);
    tint(cx, ui.widget(cx, ids!(mini_devices_dot)), palette.accent_primary);
    tint(cx, ui.widget(cx, ids!(np_devices_dot)), palette.accent_primary);

    ui.widget(cx, ids!(mini_progress)).redraw(cx);
    ui.widget(cx, ids!(np_seek)).redraw(cx);
}
