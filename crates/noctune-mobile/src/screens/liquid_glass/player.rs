//! Liquid Glass mini-player capsule (transparent inside the unified `LiquidGlassDockPane`)
//! and full-screen `LiquidGlassNowPlayingOverlay` preserving all widget IDs used by `screens/player.rs`.

use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.LiquidGlassMiniCard = View{
        width: Fill height: Fill
        flow: Right spacing: 10
        align: Align{y: 0.5}
        cover_wrap := RoundedView{
            width: 40 height: 40 flow: Overlay align: Center padding: 0
            draw_bg.color: #x1a1d26
            draw_bg.border_radius: 5.0
            draw_bg.border_size: 0.5
            draw_bg.border_color: #xffffff1a
            placeholder := View{
                visible: true width: Fit height: Fit
                mod.widgets.Record{ width: 28 height: 28 }
            }
            mini_cover := Image{
                visible: false
                width: Fill height: Fill
                fit: ImageFit.CropToFill
                draw_bg.border_radius: 5.0
            }
        }
        View{
            width: Fill height: Fit
            flow: Down spacing: 2
            mini_title := Label{
                width: Fill padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xf5f3ee
                draw_text.text_style: theme.font_bold{font_size: 10.25}
            }
            mini_artist := Label{
                width: Fill padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xc4c0ba
                draw_text.text_style: theme.font_regular{font_size: 8.75}
            }
        }
    }

    // Transparent mini-player strip designed to sit directly inside `LiquidGlassDockPane`
    // so ONE single unified glass slab wraps both mini-player and bottom navigation.
    mod.widgets.LiquidGlassMiniPlayerView = View{
        new_batch: true
        visible: false
        width: Fill height: 58
        margin: 0
        flow: Overlay

        mini_progress := mod.widgets.ProgressFill{}

        View{
            width: Fill height: Fill
            padding: Inset{left: 10 right: 4 top: 3 bottom: 2}
            flow: Right spacing: 2
            align: Align{y: 0.5}

            mini_open_hit := View{
                width: Fill height: Fill flow: Overlay clip_x: true
                mini_current := mod.widgets.LiquidGlassMiniCard{}
                mini_neighbor := mod.widgets.LiquidGlassMiniCard{ visible: false }
                row_pad := mod.widgets.TouchPad{ pull_player: true swipe_tracks: true a11y_name: "Открыть плеер" }
            }
            btn_mini_devices := mod.widgets.TabItem{
                width: 48 height: 48
                View{
                    width: Fit height: Fit flow: Right spacing: 2 align: Center
                    mod.widgets.IconDevices{ width: 19 height: 19 }
                    mini_devices_dot := RoundedView{
                        visible: false
                        width: 5 height: 5
                        draw_bg.color: #xff6b2c
                        draw_bg.border_radius: 1.25
                    }
                }
                press_pad := mod.widgets.TouchPad{ radius: 10.0 a11y_name: "Устройства Noctune Connect" }
            }
            btn_mini_play := View{
                flow: Overlay
                width: 48 height: 48
                align: Center
                cursor: MouseCursor.Hand
                mini_ico_play := View{ visible: true width: Fit height: Fit mod.widgets.IconPlayWhite{ width: 20 height: 20 } }
                mini_ico_pause := View{ visible: false width: Fit height: Fit mod.widgets.IconPauseWhite{ width: 20 height: 20 } }
                press_pad := mod.widgets.TouchPad{ radius: 10.0 a11y_name: "Воспроизведение или пауза" }
            }
        }
    }

    // Floating `PlayerRail` capsule shared across Now Playing, Lyrics, Queue, DJ, and Equalizer.
    // On `NowPlayingOverlay`, `np_rail` overrides `overlay_under: true, sample_backdrop: true`
    // to refract the player's ambient backdrop live; on `Queue`/`DJ`/`EQ` pages it renders inline
    // so horizontal iOS `RouteStage` swipe-back slides the rail seamlessly with the page.
    mod.widgets.LiquidGlassPlayerRail = mod.widgets.LiquidGlassRailPane{
        width: Fill height: 54
        margin: Inset{top: 2 bottom: 2}
        padding: Inset{left: 6 right: 6 top: 3 bottom: 3}
        flow: Right spacing: 2
        align: Align{y: 0.5}
        solid_mode: true
        overlay_under: false
        sample_backdrop: false

        rail_player := mod.widgets.TabItem{
            width: Fill height: 48
            idle := View{
                visible: true width: Fill height: Fill align: Center
                caption := Label{
                    width: Fill padding: 0 max_lines: 1 align: Align{x: 0.5}
                    text: "Плеер"
                    draw_text.color: #xb8b4ae
                    draw_text.text_style: theme.font_regular{font_size: 8.75}
                }
            }
            selected := View{
                visible: false width: Fill height: Fill align: Center
                pill := RoundedView{
                    width: Fill height: 42
                    align: Center
                    draw_bg.color: #xffffff22
                    draw_bg.border_radius: 10.5
                    draw_bg.border_size: 0.5
                    draw_bg.border_color: #xffffff26
                    caption := Label{
                        width: Fill padding: 0 max_lines: 1 align: Align{x: 0.5}
                        text: "Плеер"
                        draw_text.color: #xf5f3ee
                        draw_text.text_style: theme.font_bold{font_size: 8.75}
                    }
                }
            }
            press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 10.5 a11y_name: "Плеер" }
        }
        rail_lyrics := mod.widgets.TabItem{
            width: Fill height: 48
            idle := View{
                visible: true width: Fill height: Fill align: Center
                caption := Label{
                    width: Fill padding: 0 max_lines: 1 align: Align{x: 0.5}
                    text: "Текст"
                    draw_text.color: #xb8b4ae
                    draw_text.text_style: theme.font_regular{font_size: 8.75}
                }
            }
            selected := View{
                visible: false width: Fill height: Fill align: Center
                pill := RoundedView{
                    width: Fill height: 42
                    align: Center
                    draw_bg.color: #xffffff22
                    draw_bg.border_radius: 10.5
                    draw_bg.border_size: 0.5
                    draw_bg.border_color: #xffffff26
                    caption := Label{
                        width: Fill padding: 0 max_lines: 1 align: Align{x: 0.5}
                        text: "Текст"
                        draw_text.color: #xf5f3ee
                        draw_text.text_style: theme.font_bold{font_size: 8.75}
                    }
                }
            }
            press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 10.5 a11y_name: "Текст" }
        }
        rail_queue := mod.widgets.TabItem{
            width: Fill height: 48
            idle := View{
                visible: true width: Fill height: Fill align: Center
                caption := Label{
                    width: Fill padding: 0 max_lines: 1 align: Align{x: 0.5}
                    text: "Очередь"
                    draw_text.color: #xb8b4ae
                    draw_text.text_style: theme.font_regular{font_size: 8.75}
                }
            }
            selected := View{
                visible: false width: Fill height: Fill align: Center
                pill := RoundedView{
                    width: Fill height: 42
                    align: Center
                    draw_bg.color: #xffffff22
                    draw_bg.border_radius: 10.5
                    draw_bg.border_size: 0.5
                    draw_bg.border_color: #xffffff26
                    caption := Label{
                        width: Fill padding: 0 max_lines: 1 align: Align{x: 0.5}
                        text: "Очередь"
                        draw_text.color: #xf5f3ee
                        draw_text.text_style: theme.font_bold{font_size: 8.75}
                    }
                }
            }
            press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 10.5 a11y_name: "Очередь" }
        }
        rail_dj := mod.widgets.TabItem{
            width: Fill height: 48
            idle := View{
                visible: true width: Fill height: Fill align: Center
                caption := Label{
                    width: Fill padding: 0 max_lines: 1 align: Align{x: 0.5}
                    text: "DJ"
                    draw_text.color: #xb8b4ae
                    draw_text.text_style: theme.font_regular{font_size: 8.75}
                }
            }
            selected := View{
                visible: false width: Fill height: Fill align: Center
                pill := RoundedView{
                    width: Fill height: 42
                    align: Center
                    draw_bg.color: #xffffff22
                    draw_bg.border_radius: 10.5
                    draw_bg.border_size: 0.5
                    draw_bg.border_color: #xffffff26
                    caption := Label{
                        width: Fill padding: 0 max_lines: 1 align: Align{x: 0.5}
                        text: "DJ"
                        draw_text.color: #xf5f3ee
                        draw_text.text_style: theme.font_bold{font_size: 8.75}
                    }
                }
            }
            press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 10.5 a11y_name: "DJ-сведение" }
        }
        rail_eq := mod.widgets.TabItem{
            width: Fill height: 48
            idle := View{
                visible: true width: Fill height: Fill align: Center
                caption := Label{
                    width: Fill padding: 0 max_lines: 1 align: Align{x: 0.5}
                    text: "EQ"
                    draw_text.color: #xb8b4ae
                    draw_text.text_style: theme.font_regular{font_size: 8.75}
                }
            }
            selected := View{
                visible: false width: Fill height: Fill align: Center
                pill := RoundedView{
                    width: Fill height: 42
                    align: Center
                    draw_bg.color: #xffffff22
                    draw_bg.border_radius: 10.5
                    draw_bg.border_size: 0.5
                    draw_bg.border_color: #xffffff26
                    caption := Label{
                        width: Fill padding: 0 max_lines: 1 align: Align{x: 0.5}
                        text: "EQ"
                        draw_text.color: #xf5f3ee
                        draw_text.text_style: theme.font_bold{font_size: 8.75}
                    }
                }
            }
            press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 10.5 a11y_name: "Эквалайзер" }
        }
    }

    mod.widgets.LiquidGlassNowPlayingResponsive = mod.widgets.NowPlayingResponsiveBase{
        width: Fill height: Fill
        flow: Down spacing: 6
        padding: Inset{
            top: mod.widgets.SAFE_INSET_PAD_TOP + 2.0
            right: mod.widgets.SAFE_INSET_PAD_RIGHT + 24.0
            bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 8.0
            left: mod.widgets.SAFE_INSET_PAD_LEFT + 24.0
        }

        // >= 48dp drag handle touch height with 36x4 pill
        drag_handle := View{
            width: Fill height: 48 flow: Overlay
            align: Align{x: 0.5 y: 0.45}
            handle_pad := mod.widgets.TouchPad{ pull_player: true a11y_name: "Свернуть плеер" }
            RoundedView{ width: 36 height: 4 draw_bg.color: #xffffff55 draw_bg.border_radius: 1.0 }
        }

        // Top controls bar with Apple HIG grouped `Clear` Liquid Glass capsules
        // (`overlay_under: true, sample_backdrop: true` refracting the player ambient backdrop).
        np_top_bar := View{
            width: Fill height: 48
            flow: Right spacing: 6
            align: Align{y: 0.5}

            btn_np_close := View{
                flow: Overlay
                width: 48 height: 48
                align: Center
                cursor: MouseCursor.Hand
                np_pill_close := mod.widgets.LiquidGlassClearPill{
                    width: 48 height: 48
                    solid_mode: true
                    overlay_under: true
                    sample_backdrop: true
                    align: Center
                    draw_bg.corner_radius: 12.0
                    mod.widgets.IconChevronDown{ width: 20 height: 20 draw_svg.color: #xf5f3ee }
                }
                press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 12.0 press_feedback: false a11y_name: "Свернуть плеер" }
            }

            View{
                width: Fill height: 48
                align: Center
                clip_x: true
                np_quality_pill := mod.widgets.TabItem{
                    width: Fit height: 48
                    np_pill_quality := mod.widgets.LiquidGlassClearPill{
                        width: Fit height: 48
                        solid_mode: true
                        overlay_under: true
                        sample_backdrop: true
                        align: Center
                        draw_bg.corner_radius: 12.0
                        pill := View{
                            width: Fit height: 48
                            padding: Inset{left: 12 right: 12}
                            flow: Right spacing: 6
                            align: Center
                            np_quality_dot := RoundedView{
                                width: 5 height: 5
                                draw_bg.color: #x38d9a9
                                draw_bg.border_radius: 1.25
                            }
                            np_quality_label := Label{
                                width: Fit padding: 0
                                max_lines: 1 text_overflow: Ellipsis
                                text: "FLAC"
                                draw_text.color: #xf5f3ee
                                draw_text.text_style: theme.font_code{font_size: 8.25}
                            }
                        }
                    }
                    press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 12.0 press_feedback: false a11y_name: "Источник и версии с YouTube" }
                }
            }

            np_pill_actions := mod.widgets.LiquidGlassClearPill{
                width: Fit height: 48
                padding: Inset{left: 2 right: 2}
                flow: Right spacing: 0
                align: Align{y: 0.5}
                solid_mode: true
                overlay_under: true
                sample_backdrop: true
                draw_bg.corner_radius: 12.0

                np_eq := mod.widgets.TabItem{
                    width: 48 height: 48
                    View{
                        width: Fit height: Fit
                        flow: Right spacing: 4 align: Center
                        label := Label{
                            padding: 0
                            text: "EQ"
                            draw_text.color: #xf5f3ee
                            draw_text.text_style: theme.font_code{font_size: 8.75}
                        }
                        np_eq_dot := RoundedView{
                            visible: false
                            width: 4 height: 4
                            draw_bg.color: #xff6b2c
                            draw_bg.border_radius: 1.0
                        }
                    }
                    press_pad := mod.widgets.TouchPad{ radius: 11.0 a11y_name: "Эквалайзер" }
                }

                btn_np_devices := mod.widgets.TabItem{
                    width: 48 height: 48
                    View{
                        width: Fit height: Fit flow: Right spacing: 3 align: Center
                        mod.widgets.IconDevices{ width: 20 height: 20 draw_svg.color: #xf5f3ee }
                        np_devices_dot := RoundedView{
                            visible: false
                            width: 5 height: 5
                            draw_bg.color: #xff6b2c
                            draw_bg.border_radius: 1.25
                        }
                    }
                    press_pad := mod.widgets.TouchPad{ radius: 11.0 a11y_name: "Устройства Noctune Connect" }
                }

                btn_np_more := mod.widgets.HeaderIcon{
                    width: 48 height: 48
                    mod.widgets.IconMoreDots{ width: 20 height: 20 draw_svg.color: #xf5f3ee }
                    press_pad.radius: 11.0
                    press_pad.a11y_name: "Действия с треком"
                }
            }
        }

        np_remote_banner := RoundedView{
            visible: false
            width: Fill height: 48
            padding: Inset{left: 12 right: 4}
            flow: Right spacing: 8 align: Align{y: 0.5}
            draw_bg.color: #x1a1d26
            draw_bg.border_radius: 10.0
            draw_bg.border_size: 1.0
            draw_bg.border_color: #xff6b2c55
            np_remote_dot := RoundedView{
                width: 6 height: 6
                draw_bg.color: #xff6b2c
                draw_bg.border_radius: 1.5
            }
            np_remote_label := Label{
                width: Fill padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xf5f3ee
                draw_text.text_style: theme.font_regular{font_size: 9.25}
            }
            btn_np_listen_here := mod.widgets.TabItem{
                width: Fit height: 48
                content := View{
                    width: Fit height: Fill
                    padding: Inset{left: 10 right: 10}
                    align: Center
                    label := Label{
                        padding: 0
                        max_lines: 1 text_overflow: Ellipsis
                        text: "Слушать здесь"
                        draw_text.color: #xff6b2c
                        draw_text.text_style: theme.font_bold{font_size: 9.25}
                    }
                }
                press_pad := mod.widgets.TouchPad{ width: Fill height: Fill a11y_name: "Слушать здесь" }
            }
        }

        // Compact lyrics header (visible only in lyrics_open mode)
        lyrics_header := View{
            visible: false
            width: Fill height: 58
            flow: Right spacing: 10
            align: Align{y: 0.5}

            lyrics_cover_wrap := RoundedView{
                width: 40 height: 40 flow: Overlay align: Center padding: 0
                draw_bg.color: #x1a1d26
                draw_bg.border_radius: 5.0
                draw_bg.border_size: 0.5
                draw_bg.border_color: #xffffff1a
                lyrics_cover_placeholder := View{
                    visible: true width: Fit height: Fit
                    mod.widgets.Record{ width: 28 height: 28 }
                }
                lyrics_cover := Image{
                    visible: false
                    width: Fill height: Fill
                    fit: ImageFit.CropToFill
                    draw_bg.border_radius: 5.0
                }
            }
            View{
                width: Fill height: Fit
                flow: Down spacing: 2
                btn_lyrics_title := View{
                    width: Fill height: 28
                    flow: Overlay
                    align: Align{y: 0.5}
                    cursor: MouseCursor.Hand
                    lyrics_title := Label{
                        width: Fill padding: 0
                        max_lines: 1 text_overflow: Ellipsis
                        text: ""
                        draw_text.color: #xf5f3ee
                        draw_text.text_style: theme.font_bold{font_size: 11.25}
                    }
                    press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 6.0 a11y_name: "Открыть альбом трека" }
                }
                btn_lyrics_artist := View{
                    width: Fill height: 26
                    flow: Overlay
                    align: Align{y: 0.5}
                    cursor: MouseCursor.Hand
                    lyrics_artist := Label{
                        width: Fill padding: 0
                        max_lines: 1 text_overflow: Ellipsis
                        text: ""
                        draw_text.color: #xc4c0ba
                        draw_text.text_style: theme.font_regular{font_size: 9.0}
                    }
                    press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 6.0 a11y_name: "Открыть артиста" }
                }
            }
            btn_lyrics_offset := mod.widgets.TabItem{
                width: Fit height: 48
                View{
                    width: Fit height: Fit
                    padding: Inset{left: 6 right: 4}
                    align: Center
                    lyrics_offset_label := Label{
                        padding: 0
                        text: "СДВИГ 0ms"
                        draw_text.color: #xc4c0ba
                        draw_text.text_style: theme.font_code{font_size: 8.25}
                    }
                }
                press_pad := mod.widgets.TouchPad{ a11y_name: "Сдвиг текста" }
            }
            btn_lyrics_close := mod.widgets.HeaderIcon{
                width: 48 height: 48
                mod.widgets.IconClose{ width: 18 height: 18 draw_svg.color: #xf5f3ee }
                press_pad.a11y_name: "Закрыть текст"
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
                    draw_bg.border_color: #x00000000
                    align: Center
                    clip_x: true
                    art_current := View{
                        width: Fill height: Fill flow: Overlay align: Center
                        mod.widgets.ArtCard{}
                    }
                    art_neighbor := View{
                        visible: false width: Fill height: Fill flow: Overlay align: Center
                        mod.widgets.ArtCard{}
                    }
                    press_pad := mod.widgets.TouchPad{ pull_player: true swipe_tracks: true }
                }

                np_lyrics_stage := View{
                    visible: false
                    width: Fill height: Fill
                    flow: Overlay

                    View{
                        width: Fill height: Fill
                        flow: Right spacing: 10
                        lyrics_list := mod.widgets.LyricsList{
                            width: Fill height: Fill
                            list.padding: Inset{ top: 22 }
                        }
                        lyrics_v_rail := mod.widgets.LyricsVRail{}
                    }

                    // Non-interactive top hairline + soft gradient dissolve so scrolled lyrics
                    // fade cleanly into `lyrics_header` instead of hard-clipping.
                    lyrics_top_fade := View{
                        width: Fill height: 24
                        show_bg: true
                        draw_bg +: {
                            bg_color: instance(#x181c2c)
                            hairline: instance(#xffffff1e)
                            pixel: fn() {
                                let py = self.pos.y * self.rect_size.y
                                let line = 1.0 - step(1.0, py)
                                let fade_a = (1.0 - smoothstep(0.0, 1.0, self.pos.y)) * 0.92
                                let base = vec4(self.bg_color.rgb * fade_a, fade_a)
                                let hl = vec4(self.hairline.rgb * self.hairline.a, self.hairline.a)
                                return mix(base, hl, line)
                            }
                        }
                    }

                    View{
                        width: Fill height: Fill
                        align: Align{x: 0.5 y: 1.0}
                        padding: Inset{bottom: 6}
                        flow: Down spacing: 6

                        lyrics_return := mod.widgets.TabItem{
                            visible: false
                            width: Fit height: 48
                            pill := RoundedView{
                                width: Fit height: 34
                                padding: Inset{left: 14 right: 14}
                                flow: Right spacing: 6 align: Center
                                draw_bg.color: #x242834
                                draw_bg.border_radius: 8.5
                                draw_bg.border_size: 0.5
                                draw_bg.border_color: #xffffff22
                                mod.widgets.IconArrowUp{ width: 14 height: 14 }
                                label := Label{
                                    padding: 0
                                    text: "К текущей строке"
                                    draw_text.color: #xf5f3ee
                                    draw_text.text_style: theme.font_regular{font_size: 9.0}
                                }
                            }
                            press_pad := mod.widgets.TouchPad{ width: Fill height: Fill a11y_name: "К текущей строке" }
                        }

                        lyrics_retry := mod.widgets.MatteBtn{
                            visible: false
                            height: 48
                            content.label.text: "Повторить"
                            press_pad.a11y_name: "Повторить загрузку текста"
                        }
                    }
                }
            }

            np_controls_col := View{
                width: Fill height: Fit
                flow: Down spacing: 8

                np_track_header := View{
                    width: Fill height: Fit
                    flow: Right spacing: 2
                    align: Align{y: 0.5}
                    caption_clip := View{
                        width: Fill height: 112 flow: Overlay clip_x: true clip_y: true
                        align: Align{y: 0.5}
                        caption_current := mod.widgets.CaptionCard{}
                        caption_neighbor := mod.widgets.CaptionCard{ visible: false }
                    }
                    btn_np_offline := mod.widgets.TabItem{
                        width: 48 height: 48
                        np_off_idle := View{ visible: true width: Fit height: Fit mod.widgets.IconDownload{ width: 20 height: 20 } }
                        np_off_saved := View{ visible: false width: Fit height: Fit mod.widgets.IconDownloadMint{ width: 20 height: 20 } }
                        press_pad := mod.widgets.TouchPad{ a11y_name: "Сохранить для офлайна" }
                    }
                    btn_np_like := View{
                        flow: Overlay
                        width: 48 height: 48
                        align: Center
                        cursor: MouseCursor.Hand
                        np_heart_off := View{ visible: true width: Fit height: Fit mod.widgets.IconHeartOutline{ width: 22 height: 22 } }
                        np_heart_on := View{ visible: false width: Fit height: Fit mod.widgets.IconHeartFilled{ width: 22 height: 22 } }
                        press_pad := mod.widgets.TouchPad{ a11y_name: "Отметить трек сердечком" }
                    }
                }

                View{
                    width: Fill height: Fit
                    flow: Down spacing: 2
                    np_seek := mod.widgets.SeekBar{ waveform: true height: 48.0 }
                    np_time_row := View{
                        width: Fill height: Fit
                        padding: Inset{left: 4 right: 4}
                        flow: Right align: Align{y: 0.5}
                        np_pos_label := Label{
                            width: Fit padding: 0 text: "0:00"
                            draw_text.color: #xff6b2c
                            draw_text.text_style: theme.font_code{font_size: 8.25}
                        }
                        np_source_label := Label{
                            width: Fill padding: Inset{left: 8 right: 8}
                            align: Align{x: 0.5}
                            max_lines: 1 text_overflow: Ellipsis
                            text: ""
                            draw_text.color: #xa4a09a
                            draw_text.text_style: theme.font_code{font_size: 8.25}
                        }
                        np_dur_label := Label{
                            width: Fit padding: 0 text: "0:00"
                            draw_text.color: #xc4c0ba
                            draw_text.text_style: theme.font_code{font_size: 8.25}
                        }
                    }
                }

                np_transport_row := View{
                    width: Fill height: 68
                    flow: Right spacing: 0
                    align: Align{y: 0.5}

                    btn_np_shuffle := View{
                        flow: Overlay
                        width: Fill height: 48
                        align: Center
                        cursor: MouseCursor.Hand
                        View{
                            width: Fit height: Fit flow: Down spacing: 4 align: Center
                            np_shuf_off := View{ visible: true width: Fit height: Fit mod.widgets.IconShuffleOff{} }
                            np_shuf_on := View{ visible: false width: Fit height: Fit mod.widgets.IconShuffleOn{} }
                            np_shuf_dot := RoundedView{
                                visible: false width: 4 height: 4
                                draw_bg.color: #xff6b2c draw_bg.border_radius: 1.0
                            }
                        }
                        press_pad := mod.widgets.TouchPad{ a11y_name: "Перемешивание" }
                    }
                    btn_np_prev := View{
                        flow: Overlay
                        width: Fill height: 50
                        align: Center
                        cursor: MouseCursor.Hand
                        mod.widgets.IconPrev{ width: 26 height: 26 }
                        press_pad := mod.widgets.TouchPad{ a11y_name: "Предыдущий трек" }
                    }
                    btn_np_play := RoundedView{
                        flow: Overlay
                        width: 56 height: 56
                        align: Center
                        cursor: MouseCursor.Hand
                        draw_bg.color: #xf5f3ee
                        draw_bg.border_radius: 14.0
                        draw_bg.border_size: 0.0
                        draw_bg.border_color: #x00000000
                        np_ico_play := View{
                            visible: true width: Fit height: Fit flow: Overlay
                            dark := View{ visible: true width: Fit height: Fit mod.widgets.IconPlayDark{ width: 24 height: 24 } }
                            light := View{ visible: false width: Fit height: Fit mod.widgets.IconPlayWhite{ width: 24 height: 24 } }
                        }
                        np_ico_pause := View{
                            visible: false width: Fit height: Fit flow: Overlay
                            dark := View{ visible: true width: Fit height: Fit mod.widgets.IconPauseDark{ width: 24 height: 24 } }
                            light := View{ visible: false width: Fit height: Fit mod.widgets.IconPauseWhite{ width: 24 height: 24 } }
                        }
                        press_pad := mod.widgets.TouchPad{ radius: 14.0 a11y_name: "Воспроизведение или пауза" }
                    }
                    btn_np_next := View{
                        flow: Overlay
                        width: Fill height: 50
                        align: Center
                        cursor: MouseCursor.Hand
                        mod.widgets.IconNext{ width: 26 height: 26 }
                        press_pad := mod.widgets.TouchPad{ a11y_name: "Следующий трек" }
                    }
                    btn_np_repeat := View{
                        flow: Overlay
                        width: Fill height: 48
                        align: Center
                        cursor: MouseCursor.Hand
                        View{
                            width: Fit height: Fit flow: Down spacing: 4 align: Center
                            np_rep_off := View{ visible: true width: Fit height: Fit mod.widgets.IconRepeatOff{} }
                            np_rep_on := View{ visible: false width: Fit height: Fit mod.widgets.IconRepeatOn{} }
                            np_rep_dot := RoundedView{
                                visible: false width: 4 height: 4
                                draw_bg.color: #xff6b2c draw_bg.border_radius: 1.0
                            }
                        }
                        press_pad := mod.widgets.TouchPad{ a11y_name: "Повтор" }
                    }
                }
            }
        }

        np_rail := mod.widgets.LiquidGlassPlayerRail{
            overlay_under: true
            sample_backdrop: true
        }
    }

    mod.widgets.LiquidGlassNowPlayingOverlay = View{
        visible: false
        width: Fill height: Fill
        flow: Overlay
        show_bg: true
        draw_bg +: {
            bg_color: instance(#x101420)
            glow_color: instance(#x522132)
            glow_secondary: instance(#x1f2d4c)
            pixel: fn() {
                let uv = self.pos
                // Full-bleed upper cover-color wash reaching y = 0.0 behind Clear top-bar capsules
                let d_top = length((uv - vec2(0.42, 0.14)) * vec2(0.85, 1.05))
                let g_top = exp(-d_top * d_top * 1.45)
                // Secondary luminous bloom across cover art and bottom np_rail
                let d_mid = length((uv - vec2(0.70, 0.44)) * vec2(0.95, 1.15))
                let g_mid = exp(-d_mid * d_mid * 1.80)
                let d_bot = length((uv - vec2(0.46, 0.92)) * vec2(0.80, 1.40))
                let g_bot = exp(-d_bot * d_bot * 1.60)
                let top_veil = (1.0 - smoothstep(0.0, 0.48, uv.y)) * 0.44
                let bot_veil = smoothstep(0.58, 1.0, uv.y) * 0.34
                let base = mix(self.bg_color.rgb, self.glow_color.rgb, clamp(g_top * 0.84 + top_veil, 0.0, 0.90))
                let col = mix(base, self.glow_secondary.rgb, clamp(g_mid * 0.56 + g_bot * 0.64 + bot_veil, 0.0, 0.74))
                return vec4(col.x, col.y, col.z, 1.0)
            }
        }
        mod.widgets.LiquidGlassNowPlayingResponsive{}
    }
}
