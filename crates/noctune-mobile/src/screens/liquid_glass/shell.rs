//! `LiquidGlassAppShellRoot` — 3rd independent mobile theme combining clean matte/tonal
//! content surfaces with a single unified floating `LiquidGlassDockPane` (`OverlayTier::Under`)
//! and `NoctuneOverlayHost` (`OverlayTier::Content`) for modals, sheets, toasts, and player.

use makepad_widgets::*;

pub(crate) mod overlays;
pub(crate) mod player;

mod dsl {
    use makepad_widgets::*;

    script_mod! {
        use mod.prelude.widgets.*
        use mod.widgets.*

        mod.widgets.LiquidGlassBottomScrim = View{
            width: Fill height: 22
            show_bg: true
            draw_bg +: {
                bg_color: instance(#x101420)
                pixel: fn() {
                    let a = smoothstep(0.0, 0.85, self.pos.y)
                    return vec4(self.bg_color.rgb * a, a)
                }
            }
        }

        mod.widgets.LiquidGlassRailWrap = View{
            width: Fill height: Fill
            flow: Overlay
            align: Align{y: 1.0}
        }

        mod.widgets.LiquidGlassRailSlot = View{
            width: Fill height: Fit
            padding: Inset{left: 12 right: 12 bottom: 8}
        }

        mod.widgets.LiquidGlassNavIdle = View{
            visible: true
            width: Fill height: Fill
            flow: Down spacing: 2 align: Align{x: 0.5 y: 0.5}
        }

        mod.widgets.LiquidGlassNavSelected = View{
            visible: false
            width: Fill height: Fill
            align: Center
        }

        mod.widgets.LiquidGlassNavPill = RoundedView{
            width: Fill height: 42
            flow: Down spacing: 2 align: Align{x: 0.5 y: 0.5}
            draw_bg.color: #xffffff22
            draw_bg.border_radius: 10.5
            draw_bg.border_size: 0.5
            draw_bg.border_color: #xffffff26
        }

        mod.widgets.LiquidGlassNavCaptionIdle = mod.widgets.NavCaption{
            draw_text.color: #xb8b4ae
            draw_text.text_style: theme.font_regular{font_size: 8.25}
        }

        mod.widgets.LiquidGlassNavCaptionSelected = mod.widgets.NavCaption{
            draw_text.color: #xf5f3ee
            draw_text.text_style: theme.font_bold{font_size: 8.25}
        }

        mod.widgets.LiquidGlassQueuePage = View{
            visible: false
            width: Fill height: Fill
            flow: Overlay
            mod.widgets.QueuePageContent{}
            queue_rail_wrap := mod.widgets.LiquidGlassRailWrap{
                queue_rail_scrim := mod.widgets.LiquidGlassBottomScrim{}
                mod.widgets.LiquidGlassRailSlot{
                    queue_rail := mod.widgets.LiquidGlassPlayerRail{
                        solid_mode: true
                        overlay_under: true
                        sample_backdrop: true
                    }
                }
            }
        }

        mod.widgets.LiquidGlassDjPage = View{
            visible: false
            width: Fill height: Fill
            flow: Overlay
            mod.widgets.DjPageContent{}
            dj_rail_wrap := mod.widgets.LiquidGlassRailWrap{
                dj_rail_scrim := mod.widgets.LiquidGlassBottomScrim{}
                mod.widgets.LiquidGlassRailSlot{
                    dj_rail := mod.widgets.LiquidGlassPlayerRail{
                        solid_mode: true
                        overlay_under: true
                        sample_backdrop: true
                    }
                }
            }
        }

        mod.widgets.LiquidGlassEqualizerPage = View{
            visible: false
            width: Fill height: Fill
            flow: Overlay
            mod.widgets.EqualizerPageContent{}
            eq_rail_wrap := mod.widgets.LiquidGlassRailWrap{
                eq_rail_scrim := mod.widgets.LiquidGlassBottomScrim{}
                mod.widgets.LiquidGlassRailSlot{
                    eq_rail := mod.widgets.LiquidGlassPlayerRail{
                        solid_mode: true
                        overlay_under: true
                        sample_backdrop: true
                    }
                }
            }
        }

        mod.widgets.LiquidGlassAppShellRoot = View{
        width: Fill height: Fill
        flow: Overlay

        // Main shell (safe-inset padded ONCE here; floating dock sits in `OverlayTier::Under`)
        shell_view := SolidView{
            width: Fill height: Fill
            flow: Overlay
            draw_bg.color: #x0b0c10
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

                page_studio := mod.widgets.StudioPage{}
                page_stats := mod.widgets.StatsPage{}
                page_tree := mod.widgets.TreePage{}
                page_jam := mod.widgets.JamPage{}
                page_home := mod.widgets.HomePage{ visible: true }
                page_search := mod.widgets.SearchPage{}
                page_library := mod.widgets.LibraryPage{}
                page_queue := mod.widgets.LiquidGlassQueuePage{}
                page_dj := mod.widgets.LiquidGlassDjPage{}
                page_settings := mod.widgets.SettingsPage{}
                page_profile := mod.widgets.ProfilePage{}
                page_eq := mod.widgets.LiquidGlassEqualizerPage{}
            }

            liquid_glass_deck_wrap := View{
                width: Fill height: Fill
                flow: Overlay
                align: Align{y: 1.0}

                // Non-interactive soft bottom fade scrim BEHIND `liquid_glass_deck` so half-clipped
                // album captions fade cleanly instead of peeking out in the 8dp floating gap.
                dock_bottom_scrim := mod.widgets.LiquidGlassBottomScrim{
                    height: 28
                    draw_bg +: { bg_color: #x0b0c10 }
                }

                View{
                    width: Fill height: Fit
                    padding: Inset{left: 12 right: 12 bottom: 8}

                    liquid_glass_deck := mod.widgets.LiquidGlassDockPane{
                        width: Fill height: Fit
                        flow: Down spacing: 0
                        cursor: MouseCursor.Default
                        // Start Solid so `replace_layout`/`Apply::Rebake` never arms a 14-pass
                        // `GaussStack` capture before `sync_liquid_glass_runtime` checks settings.
                        solid_mode: true
                        overlay_under: true
                        static_backdrop: false
                        sample_backdrop: true
                        draw_bg.corner_radius: 14.0

                        mini_player := mod.widgets.LiquidGlassMiniPlayerView{}

                        bottom_nav_divider := SolidView{
                            visible: false
                            width: Fill height: 1
                            margin: Inset{left: 14 right: 14}
                            draw_bg.color: #xffffff1a
                        }

                        bottom_nav := View{
                            new_batch: true
                            width: Fill height: 54
                            padding: Inset{left: 6 right: 6 top: 3 bottom: 3}
                            flow: Right spacing: 2
                            align: Align{y: 0.5}

                            nav_home := mod.widgets.TabItem{
                                width: Fill height: 48
                                idle := mod.widgets.LiquidGlassNavIdle{
                                    visible: false
                                    mod.widgets.ClassicIconHomeOff{ width: 20 height: 20 draw_svg.color: #xc6c2bc }
                                    caption := mod.widgets.LiquidGlassNavCaptionIdle{ text: "Главная" }
                                }
                                selected := mod.widgets.LiquidGlassNavSelected{
                                    visible: true
                                    pill := mod.widgets.LiquidGlassNavPill{
                                        mod.widgets.ClassicIconHomeOn{ width: 20 height: 20 }
                                        caption := mod.widgets.LiquidGlassNavCaptionSelected{ text: "Главная" }
                                    }
                                }
                                press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 10.5 a11y_name: "Главная" }
                            }

                            nav_library := mod.widgets.TabItem{
                                width: Fill height: 48
                                idle := mod.widgets.LiquidGlassNavIdle{
                                    mod.widgets.ClassicIconLibraryOff{ width: 20 height: 20 draw_svg.color: #xc6c2bc }
                                    caption := mod.widgets.LiquidGlassNavCaptionIdle{ text: "Медиа" }
                                }
                                selected := mod.widgets.LiquidGlassNavSelected{
                                    pill := mod.widgets.LiquidGlassNavPill{
                                        mod.widgets.ClassicIconLibraryOn{ width: 20 height: 20 }
                                        caption := mod.widgets.LiquidGlassNavCaptionSelected{ text: "Медиа" }
                                    }
                                }
                                press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 10.5 a11y_name: "Медиатека" }
                            }

                            nav_jam := mod.widgets.TabItem{
                                width: Fill height: 48
                                idle := mod.widgets.LiquidGlassNavIdle{
                                    mod.widgets.ClassicIconJamOff{ width: 20 height: 20 draw_svg.color: #xc6c2bc }
                                    caption := mod.widgets.LiquidGlassNavCaptionIdle{ text: "Jam" }
                                }
                                selected := mod.widgets.LiquidGlassNavSelected{
                                    pill := mod.widgets.LiquidGlassNavPill{
                                        mod.widgets.ClassicIconJamOn{ width: 20 height: 20 }
                                        caption := mod.widgets.LiquidGlassNavCaptionSelected{ text: "Jam" }
                                    }
                                }
                                press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 10.5 a11y_name: "Jam" }
                            }

                            nav_settings := mod.widgets.TabItem{
                                width: Fill height: 48
                                idle := mod.widgets.LiquidGlassNavIdle{
                                    mod.widgets.ClassicIconSlidersOff{ width: 20 height: 20 draw_svg.color: #xc6c2bc }
                                    caption := mod.widgets.LiquidGlassNavCaptionIdle{ text: "Опции" }
                                }
                                selected := mod.widgets.LiquidGlassNavSelected{
                                    pill := mod.widgets.LiquidGlassNavPill{
                                        mod.widgets.ClassicIconSlidersOn{ width: 20 height: 20 }
                                        caption := mod.widgets.LiquidGlassNavCaptionSelected{ text: "Опции" }
                                    }
                                }
                                press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 10.5 a11y_name: "Настройки" }
                            }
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
                bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 74.0
            }
            mod.widgets.WinterLayer{ bulbs: false }
        }

        // Full-screen player lives in the body pass so `GaussStack` captures `now_playing_overlay`
        // whenever the player is open: both its own `OverlayTier::Under` glass pills/rail AND
        // transient sheets inside `modals_host` (`OverlayTier::Content`) truly blur & refract it.
        player_shade := SolidView{
            visible: false width: Fill height: Fill
            draw_bg.color: #x00000000
            mod.widgets.TouchPad{ press_feedback: false }
        }
        now_playing_overlay := mod.widgets.LiquidGlassNowPlayingOverlay{}

        // Transient overlay host (`OverlayTier::Content`) ensuring every modal sheet, toast,
        // and auth screen paints strictly ABOVE `OverlayTier::Under` glass (`liquid_glass_deck`,
        // `np_top_bar` capsules, `np_rail`) and refracts whichever body-pass screen is visible.
        modals_host := mod.widgets.NoctuneOverlayHost{
            width: Fill height: Fill

            track_actions := mod.widgets.LiquidGlassTrackActionsSheet{}
            connect_sheet := mod.widgets.LiquidGlassConnectSheet{}
            choice_sheet := mod.widgets.LiquidGlassChoiceSheet{}
            toast_layer := mod.widgets.LiquidGlassToastBar{
                padding.top: mod.widgets.SAFE_INSET_PAD_TOP
            }
            auth_overlay := mod.widgets.AuthOverlay{}
        }
    }
    }
}

pub(crate) fn script_mod(vm: &mut ScriptVm) {
    player::script_mod(vm);
    overlays::script_mod(vm);
    dsl::script_mod(vm);
}
