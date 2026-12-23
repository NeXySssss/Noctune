use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.ClassicAppShellRoot = View{
        width: Fill height: Fill
        flow: Overlay

        // Main shell (safe-inset padded, overlay deck so `content_area` never changes height)
        shell_view := SolidView{
            width: Fill height: Fill
            flow: Overlay
            draw_bg.color: #x000000
            padding: Inset{
                top: mod.widgets.SAFE_INSET_PAD_TOP
                right: mod.widgets.SAFE_INSET_PAD_RIGHT
                bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM
                left: mod.widgets.SAFE_INSET_PAD_LEFT
            }

            content_area := mod.widgets.RouteStage{
                width: Fill height: Fill
                flow: Overlay
                clip_x: true clip_y: true

                page_studio := mod.widgets.ClassicStudioPage{}
                page_stats := mod.widgets.ClassicStatsPage{}
                page_tree := mod.widgets.TreePage{}
                page_jam := mod.widgets.ClassicJamPage{}
                page_home := mod.widgets.ClassicHomePage{ visible: true }
                page_search := mod.widgets.ClassicSearchPage{}
                page_library := mod.widgets.ClassicLibraryPage{}
                page_queue := mod.widgets.ClassicQueuePage{}
                page_dj := mod.widgets.ClassicDjPage{}
                page_settings := mod.widgets.ClassicSettingsPage{}
                page_profile := mod.widgets.ProfilePage{}
                page_eq := mod.widgets.ClassicEqualizerPage{}
            }

            View{
                width: Fill height: Fill
                align: Align{y: 1.0}
                classic_deck := SolidView{
                    width: Fill height: Fit
                    flow: Down spacing: 0
                    cursor: MouseCursor.Default
                    draw_bg.color: #x000000
                    mini_player := mod.widgets.ClassicMiniPlayerView{}

                    bottom_nav := View{
                new_batch: true
                width: Fill height: 56
                padding: Inset{left: 4 right: 4 top: 2 bottom: 2}
                flow: Right align: Align{y: 0.5}

                nav_home := ClassicTabItem{
                    idle := ClassicNavState{
                        visible: false
                        marker := ClassicNavMarker{ ClassicIconHomeOff{} }
                        caption := ClassicNavCaption{ text: "Главная" }
                    }
                    selected := ClassicNavState{
                        visible: true
                        marker := ClassicNavMarker{ ClassicIconHomeOn{} }
                        caption := ClassicNavCaption{ text: "Главная" draw_text.color: #xffedc2 }
                    }
                    press_pad := TouchPad{ press_feedback: false a11y_name: "Главная" }
                }
                nav_library := ClassicTabItem{
                    idle := ClassicNavState{
                        visible: true
                        marker := ClassicNavMarker{ ClassicIconLibraryOff{} }
                        caption := ClassicNavCaption{ text: "Медиа" }
                    }
                    selected := ClassicNavState{
                        visible: false
                        marker := ClassicNavMarker{ ClassicIconLibraryOn{} }
                        caption := ClassicNavCaption{ text: "Медиа" draw_text.color: #xffedc2 }
                    }
                    press_pad := TouchPad{ press_feedback: false a11y_name: "Медиатека" }
                }
                nav_jam := ClassicTabItem{
                    idle := ClassicNavState{
                        visible: true
                        marker := ClassicNavMarker{ ClassicIconJamOff{} }
                        caption := ClassicNavCaption{ text: "Jam" }
                    }
                    selected := ClassicNavState{
                        visible: false
                        marker := ClassicNavMarker{ ClassicIconJamOn{} }
                        caption := ClassicNavCaption{ text: "Jam" draw_text.color: #xffedc2 }
                    }
                    press_pad := TouchPad{ press_feedback: false a11y_name: "Jam" }
                }
                nav_settings := ClassicTabItem{
                    idle := ClassicNavState{
                        visible: true
                        marker := ClassicNavMarker{ ClassicIconSlidersOff{} }
                        caption := ClassicNavCaption{ text: "Опции" }
                    }
                    selected := ClassicNavState{
                        visible: false
                        marker := ClassicNavMarker{ ClassicIconSlidersOn{} }
                        caption := ClassicNavCaption{ text: "Опции" draw_text.color: #xffedc2 }
                    }
                    press_pad := TouchPad{ press_feedback: false a11y_name: "Настройки" }
                }
            }
                }
            }
        }

        // Clipped snow overlay placed BELOW player/modals/toasts
        snow_layer := View{
            new_batch: true
            visible: false
            width: Fill height: Fill
            clip_x: true clip_y: true
            padding: Inset{
                top: mod.widgets.SAFE_INSET_PAD_TOP
                bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 68.0
            }
            WinterLayer{bulbs: false}
        }

        player_shade := SolidView{
            visible: false width: Fill height: Fill
            draw_bg.color: #x00000000
            TouchPad{ press_feedback: false }
        }
        now_playing_overlay := mod.widgets.ClassicNowPlayingOverlay{}
        track_actions := mod.widgets.ClassicTrackActionsSheet{}
        connect_sheet := mod.widgets.ClassicConnectSheet{}
        choice_sheet := mod.widgets.ClassicChoiceSheet{}
        toast_layer := mod.widgets.ClassicToastBar{}
        auth_overlay := mod.widgets.AuthOverlay{}
    }
    }
