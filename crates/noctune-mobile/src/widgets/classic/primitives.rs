use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // ===== CRISP MINIMALIST VECTOR ICONS =====
    mod.widgets.ClassicIconPlayWhite = mod.widgets.TintVector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M7.5 4.8L19.5 12L7.5 19.2Z" fill: #xffffff stroke: false}
    }
    mod.widgets.ClassicIconPauseWhite = Vector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M6.5 5h4v14h-4zM13.5 5h4v14h-4z" fill: #xffffff stroke: false}
    }
    mod.widgets.ClassicIconPlay = mod.widgets.ClassicIconPlayWhite
    mod.widgets.ClassicIconPause = mod.widgets.ClassicIconPauseWhite
    mod.widgets.ClassicIconPlayBig = Vector{
        width: 24 height: 24 viewbox: vec4(0 0 24 24)
        Path{d: "M7.5 4.5L19.8 12L7.5 19.5Z" fill: #xffffff stroke: false}
    }
    mod.widgets.ClassicIconEqGold = Vector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{d: "M4 13h3v7H4zM10.5 5h3v15h-3zM17 9h3v11h-3z" fill: #xffdc30 stroke: false}
    }
    mod.widgets.ClassicIconNext = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{d: "M5 5.5L14.5 12L5 18.5ZM16.5 5.5h2.4v13h-2.4z" fill: #xf5f5f7 stroke: false}
    }
    mod.widgets.ClassicIconPrev = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{d: "M19 5.5L9.5 12L19 18.5ZM5.1 5.5h2.4v13H5.1z" fill: #xf5f5f7 stroke: false}
    }
    mod.widgets.ClassicIconHeartOutline = Vector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{
            d: "M12 20.4l-1.45-1.32C5.4 14.36 2 11.28 2 7.5 2 4.42 4.42 2 7.5 2c1.74 0 3.41.81 4.5 2.09C13.09 2.81 14.76 2 16.5 2 19.58 2 22 4.42 22 7.5c0 3.78-3.4 6.86-8.55 11.54L12 20.4z"
            fill: false stroke: #x8e8e9a stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.ClassicIconHeartFilled = Vector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{
            d: "M12 20.4l-1.45-1.32C5.4 14.36 2 11.28 2 7.5 2 4.42 4.42 2 7.5 2c1.74 0 3.41.81 4.5 2.09C13.09 2.81 14.76 2 16.5 2 19.58 2 22 4.42 22 7.5c0 3.78-3.4 6.86-8.55 11.54L12 20.4z"
            fill: #xff375f stroke: false
        }
    }
    mod.widgets.ClassicIconHeart = mod.widgets.ClassicIconHeartOutline

    mod.widgets.ClassicIconHomeOff = mod.widgets.TintVector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M3 10.5L12 3l9 7.5V20a1 1 0 0 1-1 1h-5.5v-6.5h-5V21H4a1 1 0 0 1-1-1z"
            fill: false stroke: #x919198 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.ClassicIconHomeOn = mod.widgets.TintVector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M3 10.5L12 3l9 7.5V20a1 1 0 0 1-1 1h-5.5v-6.5h-5V21H4a1 1 0 0 1-1-1z"
            fill: false stroke: #xffffff stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.ClassicIconHome = mod.widgets.ClassicIconHomeOff

    mod.widgets.ClassicIconSearchOff = mod.widgets.TintVector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{
            d: "M11 4a7 7 0 1 0 0 14a7 7 0 0 0 0-14zM20 20l-4.2-4.2"
            fill: false stroke: #x919198 stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.ClassicIconSearchOn = mod.widgets.TintVector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{
            d: "M11 4a7 7 0 1 0 0 14a7 7 0 0 0 0-14zM20 20l-4.2-4.2"
            fill: false stroke: #xffffff stroke_width: 2.1 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.ClassicIconSearch = mod.widgets.ClassicIconSearchOff

    mod.widgets.ClassicIconLibraryOff = mod.widgets.TintVector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M4 6h16M4 12h10M4 18h7M17 11v7.5a2.5 2.5 0 1 1-2-2.45V11h5v-2h-3z"
            fill: false stroke: #x919198 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.ClassicIconLibraryOn = mod.widgets.TintVector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M4 6h16M4 12h10M4 18h7M17 11v7.5a2.5 2.5 0 1 1-2-2.45V11h5v-2h-3z"
            fill: false stroke: #xffffff stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.ClassicIconLibrary = mod.widgets.ClassicIconLibraryOff

    mod.widgets.ClassicIconStatsOn = Vector{
        width: 22 height: 22 viewbox: vec4(0 0 24 24)
        Path{ d: "M4 20V13M10 20V4M16 20V9M22 20V15" fill: false stroke: #xffdc30 stroke_width: 2.4 stroke_linecap: "round" }
    }
    mod.widgets.ClassicIconStatsOff = Vector{
        width: 22 height: 22 viewbox: vec4(0 0 24 24)
        Path{ d: "M4 20V13M10 20V4M16 20V9M22 20V15" fill: false stroke: #x919198 stroke_width: 2.4 stroke_linecap: "round" }
    }

    mod.widgets.ClassicIconJamOn = mod.widgets.TintVector{
        width: 22 height: 22 viewbox: vec4(0 0 24 24)
        Path{ d: "M3 10V14M7.5 6V18M12 3V21M16.5 8V16M21 10V14" fill: false stroke: #xffffff stroke_width: 2.4 stroke_linecap: "round" }
    }
    mod.widgets.ClassicIconJamOff = mod.widgets.TintVector{
        width: 22 height: 22 viewbox: vec4(0 0 24 24)
        Path{ d: "M3 10V14M7.5 6V18M12 3V21M16.5 8V16M21 10V14" fill: false stroke: #x919198 stroke_width: 2.4 stroke_linecap: "round" }
    }
    mod.widgets.ClassicIconJam = mod.widgets.ClassicIconJamOff

    mod.widgets.ClassicIconDjOff = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M12 3a9 9 0 1 0 0 18a9 9 0 0 0 0-18zM12 9a3 3 0 1 0 0 6a3 3 0 0 0 0-6z"
            fill: false stroke: #x919198 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.ClassicIconDjOn = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M12 3a9 9 0 1 0 0 18a9 9 0 0 0 0-18zM12 9a3 3 0 1 0 0 6a3 3 0 0 0 0-6z"
            fill: false stroke: #xffffff stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.ClassicIconDjGold = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{
            d: "M12 3a9 9 0 1 0 0 18a9 9 0 0 0 0-18zM12 9a3 3 0 1 0 0 6a3 3 0 0 0 0-6z"
            fill: false stroke: #xffdc30 stroke_width: 1.9 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.ClassicIconSlidersOff = mod.widgets.TintVector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M4 6h16M4 12h16M4 18h16M9 4v4M15 10v4M11 16v4"
            fill: false stroke: #x919198 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.ClassicIconSlidersOn = mod.widgets.TintVector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M4 6h16M4 12h16M4 18h16M9 4v4M15 10v4M11 16v4"
            fill: false stroke: #xffffff stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.ClassicIconSettings = mod.widgets.ClassicIconSlidersOff

    mod.widgets.ClassicIconChevronRight = Vector{
        width: 16 height: 16 viewbox: vec4(0 0 24 24)
        Path{d: "M9 6l6 6l-6 6" fill: false stroke: #x6c6c78 stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.ClassicIconChevronDown = Vector{
        width: 22 height: 22 viewbox: vec4(0 0 24 24)
        Path{d: "M6 9l6 6l6-6" fill: false stroke: #xe4e4ec stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.ClassicIconLyricsOff = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{d: "M6 4h12a3 3 0 0 1 3 3v8a3 3 0 0 1-3 3h-7l-5 3v-3a3 3 0 0 1-3-3V7a3 3 0 0 1 3-3zM7 9h10M7 13h6" fill: false stroke: #xb4b4c2 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.ClassicIconLyricsOn = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{d: "M6 4h12a3 3 0 0 1 3 3v8a3 3 0 0 1-3 3h-7l-5 3v-3a3 3 0 0 1-3-3V7a3 3 0 0 1 3-3zM7 9h10M7 13h6" fill: false stroke: #xffdc30 stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.ClassicIconLyrics = mod.widgets.ClassicIconLyricsOff

    mod.widgets.ClassicIconShuffleOff = Vector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M16 3h5v5M4 20L21 3M21 16v5h-5M15 15l6 6M4 4l5 5" fill: false stroke: #x9494a2 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.ClassicIconShuffleOn = Vector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M16 3h5v5M4 20L21 3M21 16v5h-5M15 15l6 6M4 4l5 5" fill: false stroke: #xffdc30 stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.ClassicIconShuffleViolet = Vector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M16 3h5v5M4 20L21 3M21 16v5h-5M15 15l6 6M4 4l5 5" fill: false stroke: #xececef stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.ClassicIconShuffle = mod.widgets.ClassicIconShuffleOff

    mod.widgets.ClassicIconRepeatOff = Vector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M17 2l4 4l-4 4M3 11V9a4 4 0 0 1 4-4h14M7 22l-4-4l4-4M21 13v2a4 4 0 0 1-4 4H3" fill: false stroke: #x9494a2 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.ClassicIconRepeatOn = Vector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M17 2l4 4l-4 4M3 11V9a4 4 0 0 1 4-4h14M7 22l-4-4l4-4M21 13v2a4 4 0 0 1-4 4H3" fill: false stroke: #xffdc30 stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.ClassicIconRepeat = mod.widgets.ClassicIconRepeatOff

    mod.widgets.ClassicIconMore = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{d: "M5 12h0.1M12 12h0.1M19 12h0.1" fill: false stroke: #xdcd9e4 stroke_width: 2.8 stroke_linecap: "round"}
    }
    mod.widgets.ClassicIconQueue = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{d: "M4 6h16M4 12h12M4 18h8M18 14v6M15 17h6" fill: false stroke: #xf5f5f7 stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.ClassicIconDownload = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{d: "M12 4v11M7 11l5 5l5-5M5 20h14" fill: false stroke: #xf5f5f7 stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.ClassicIconBack = Vector{
        width: 24 height: 24 viewbox: vec4(0 0 24 24)
        Path{d: "M20 12H4M11 5l-7 7 7 7" fill: false stroke: #xfff8ff stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.ClassicIconClose = Vector{
        width: 22 height: 22 viewbox: vec4(0 0 24 24)
        Path{d: "M6 6L18 18M6 18L18 6" fill: false stroke: #xf4ecfc stroke_width: 2.0 stroke_linecap: "round"}
    }
    mod.widgets.ClassicIconCheck = Vector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{d: "M5 12.5l4.5 4.5L19 7.5" fill: false stroke: #xffdc30 stroke_width: 2.2 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.ClassicIconPlus = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{d: "M12 5v14M5 12h14" fill: false stroke: #xf5f5f7 stroke_width: 2.0 stroke_linecap: "round"}
    }
    mod.widgets.ClassicIconSparkle = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{d: "M12 3l2.2 6.2L20 11.5l-5.8 2.3L12 20l-2.2-6.2L4 11.5l5.8-2.3Z" fill: false stroke: #xffdc30 stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.ClassicIconWave = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{d: "M3 12c2.5-5 5.5-5 8 0s5.5 5 8 0s2-3 2-3" fill: false stroke: #xffdc30 stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.ClassicIconArtwork = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{d: "M9 17V5l11-2v12M9 17a3 2 0 1 1-3-2a3 2 0 0 1 3 2zM20 15a3 2 0 1 1-3-2a3 2 0 0 1 3 2z" fill: false stroke: #xffd58d stroke_width: 1.6 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.ClassicRecord = Vector{
        width: 44 height: 44 viewbox: vec4(0 0 120 120)
        Path{d: "M60 2a58 58 0 1 0 0 116a58 58 0 1 0 0-116Z" fill: #x372e46 stroke: false}
        Path{d: "M60 8a52 52 0 0 1 49 35L83 52A24 24 0 0 0 60 36ZM60 112A52 52 0 0 1 11 77L37 68A24 24 0 0 0 60 84Z" fill: #xa88be0 stroke: false}
        Path{d: "M15 60A45 45 0 0 1 46 17M105 60A45 45 0 0 1 74 103M24 60A36 36 0 0 1 46 27M96 60A36 36 0 0 1 74 93" fill: false stroke: #x79638f stroke_width: 2 stroke_linecap: "round"}
        Path{d: "M60 39a21 21 0 1 0 0 42a21 21 0 1 0 0-42Z" fill: #xffda8c stroke: false}
        Path{d: "M60 55a5 5 0 1 0 0 10a5 5 0 1 0 0-10Z" fill: #x221a2b stroke: false}
    }
    mod.widgets.ClassicIconRecord = mod.widgets.ClassicRecord
    mod.widgets.ClassicHorizon = Vector{
        width: 44 height: 44 viewbox: vec4(0 0 48 48)
        Path{d: "M10 0H38Q48 0 48 10V38Q48 48 38 48H10Q0 48 0 38V10Q0 0 10 0Z" fill: #x773e57 stroke: false}
        Path{d: "M28 6a13 13 0 1 0 0 26a13 13 0 1 0 0-26Z" fill: #xffcf81 stroke: false}
        Path{d: "M0 15Q12 14 23 25T48 32V38Q48 48 38 48H10Q0 48 0 38Z" fill: #xff856f stroke: false}
        Path{d: "M0 37Q14 39 28 28T48 20V38Q48 48 38 48H10Q0 48 0 38Z" fill: #x402649 stroke: false}
    }
    mod.widgets.ClassicPulse = Vector{
        width: 44 height: 44 viewbox: vec4(0 0 48 48)
        Path{d: "M10 0H38Q48 0 48 10V38Q48 48 38 48H10Q0 48 0 38V10Q0 0 10 0Z" fill: #x194e52 stroke: false}
        Path{d: "M8 22V30M16 14V35M24 7V41M32 17V33M40 20V26" fill: false stroke: #x92e4c4 stroke_width: 5 stroke_linecap: "round"}
    }

    // ===== BUTTONS (ZERO OUTER PADDING, FULL-FACE TOUCHPAD, HALF-RADIUS 8.0) =====
    mod.widgets.ClassicGlassPill = RoundedView{
        flow: Overlay
        width: Fit height: 48
        padding: 0
        align: Center
        cursor: MouseCursor.Hand
        draw_bg.color: #x26242c
        draw_bg.border_radius: 8.0
        draw_bg.border_size: 1.0
        draw_bg.border_color: #x383846
        content := View{
            width: Fit height: Fill
            padding: Inset{left: 14 right: 14}
            align: Center
            label := Label{
                padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xe4e4ec
                draw_text.text_style: theme.font_regular{font_size: 9.5}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 }
    }

    mod.widgets.ClassicSubtleBtn = RoundedView{
        flow: Overlay
        width: Fit height: 48
        padding: 0
        align: Center
        cursor: MouseCursor.Hand
        draw_bg.color: #x282828
        draw_bg.border_radius: 8.0
        draw_bg.border_size: 1.0
        draw_bg.border_color: #x3a3a46
        content := View{
            width: Fit height: Fill
            padding: Inset{left: 12 right: 12}
            align: Center
            label := Label{
                padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xf2f2f6
                draw_text.text_style: theme.font_bold{font_size: 10.25}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 }
    }

    mod.widgets.ClassicAccentBtn = RoundedView{
        flow: Overlay
        width: Fit height: 48
        padding: 0
        align: Center
        cursor: MouseCursor.Hand
        draw_bg.color: #xffcc00
        draw_bg.border_radius: 8.0
        draw_bg.border_size: 1.0
        draw_bg.border_color: #xffe270
        content := View{
            width: Fit height: Fill
            padding: Inset{left: 14 right: 14}
            align: Center
            label := Label{
                padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #x08080a
                draw_text.text_style: theme.font_bold{font_size: 10.25}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 }
    }

    mod.widgets.ClassicGoldBtn = RoundedView{
        flow: Overlay
        width: Fit height: 48
        padding: 0
        align: Center
        cursor: MouseCursor.Hand
        draw_bg.color: #x302918
        draw_bg.border_radius: 8.0
        draw_bg.border_size: 1.0
        draw_bg.border_color: #x544522
        content := View{
            width: Fit height: Fill
            padding: Inset{left: 12 right: 12}
            align: Center
            label := Label{
                padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xffdc30
                draw_text.text_style: theme.font_bold{font_size: 10.25}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 }
    }

    mod.widgets.ClassicVioletBtn = RoundedView{
        flow: Overlay
        width: Fit height: 48
        padding: 0
        align: Center
        cursor: MouseCursor.Hand
        draw_bg.color: #x2c243a
        draw_bg.border_radius: 8.0
        draw_bg.border_size: 1.0
        draw_bg.border_color: #x463a5c
        content := View{
            width: Fit height: Fill
            padding: Inset{left: 12 right: 12}
            align: Center
            label := Label{
                padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xf2eefc
                draw_text.text_style: theme.font_bold{font_size: 10.25}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 }
    }

    mod.widgets.ClassicDestructiveBtn = RoundedView{
        flow: Overlay
        width: Fit height: 48
        padding: 0
        align: Center
        cursor: MouseCursor.Hand
        draw_bg.color: #x52282e
        draw_bg.border_radius: 8.0
        draw_bg.border_size: 1.0
        draw_bg.border_color: #x7a3a43
        content := View{
            width: Fit height: Fill
            padding: Inset{left: 12 right: 12}
            align: Center
            label := Label{
                padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xffdada
                draw_text.text_style: theme.font_bold{font_size: 10.25}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 }
    }

    // ===== SEGMENTED CONTROLS & CHIPS =====
    mod.widgets.ClassicSegBtn = View{
        width: Fill height: 48
        flow: Overlay
        align: Center
        show_bg: true
        cursor: MouseCursor.Hand
        draw_bg.color: #x00000000

        idle := RoundedView{
            visible: true
            width: Fill height: Fill
            align: Center
            padding: Inset{left: 7 right: 7}
            draw_bg.color: #x282828
            draw_bg.border_radius: 8.0
            draw_bg.border_size: 1.0
            draw_bg.border_color: #x383844
            lbl := Label{
                padding: 0
                max_lines: 1
                text_overflow: Ellipsis
                text: ""
                draw_text.color: #xb8b8c4
                draw_text.text_style: theme.font_regular{font_size: 9.5}
            }
        }
        active := RoundedView{
            visible: false
            width: Fill height: Fill
            align: Center
            padding: Inset{left: 7 right: 7}
            draw_bg.color: #x514128
            draw_bg.border_radius: 8.0
            draw_bg.border_size: 1.0
            draw_bg.border_color: #x8a6d38
            lbl := Label{
                padding: 0
                max_lines: 1
                text_overflow: Ellipsis
                text: ""
                draw_text.color: #xffedc2
                draw_text.text_style: theme.font_bold{font_size: 9.5}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 }
    }

    mod.widgets.ClassicSegChip = View{
        width: Fit height: 48
        flow: Overlay
        align: Center
        show_bg: true
        cursor: MouseCursor.Hand
        draw_bg.color: #x00000000

        idle := RoundedView{
            visible: true
            width: Fit height: 48
            padding: Inset{left: 6 right: 6}
            align: Center
            draw_bg.color: #x00000000
            draw_bg.border_radius: 8.0
            draw_bg.border_size: 0.0
            draw_bg.border_color: #x00000000
            lbl := Label{
                padding: 0
                text: ""
                draw_text.color: #xb8b8c6
                draw_text.text_style: theme.font_regular{font_size: 8.75}
            }
        }
        active := RoundedView{
            visible: false flow: Overlay
            width: Fit height: 48
            padding: Inset{left: 6 right: 6}
            align: Center
            draw_bg.color: #x00000000
            draw_bg.border_radius: 8.0
            draw_bg.border_size: 0.0
            draw_bg.border_color: #x00000000
            lbl := Label{
                padding: 0
                text: ""
                draw_text.color: #xffda8c
                draw_text.text_style: theme.font_bold{font_size: 8.75}
            }
            indicator_wrap := View{
                width: Fill height: Fill align: Align{x: 0.5 y: 1.0}
                indicator := RoundedView{width: 32 height: 3 draw_bg.color: #xffda8c draw_bg.border_radius: 1.5}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 }
    }

    // ===== STYLED TEXT FIELD (SINGLE UNIFIED INPUT PRIMITIVE) =====
    mod.widgets.ClassicTextField = RoundedView{
        width: Fill
        height: 52
        padding: Inset{left: 14 right: 14}
        flow: Right
        spacing: 8
        align: Align{y: 0.5}
        draw_bg.color: #x242424
        draw_bg.border_radius: 6.0
        draw_bg.border_size: 1.0
        draw_bg.border_color: #x363642
        input := TextInput{
            width: Fill
            height: Fill
            padding: 0
            label_align: Align{y: 0.5}
            empty_text: ""
            draw_bg +: {
                border_size: 0.0
                color: #x00000000
                color_hover: #x00000000
                color_focus: #x00000000
                color_empty: #x00000000
                color_disabled: #x00000000
                border_color: #x00000000
                border_color_hover: #x00000000
                border_color_focus: #x00000000
                border_color_empty: #x00000000
                border_color_disabled: #x00000000
            }
            draw_text +: {
                color: #xf5f5f7
                color_hover: #xf5f5f7
                color_focus: #xf5f5f7
                color_down: #xf5f5f7
                color_empty: #x8e8e9a
                color_empty_hover: #x8e8e9a
                color_empty_focus: #x8e8e9a
                text_style: theme.font_regular{font_size: 10.5}
            }
            draw_cursor +: { color: #xffcc00 }
        }
    }

    // ===== CARDS, ROWS & SETTINGS PRIMITIVES =====
    mod.widgets.ClassicRankingRow = View{
        width: Fill height: Fit
        flow: Right spacing: 8
        align: Align{y: 0.5}
        place := Label{
            width: 22 padding: 0 text: ""
            draw_text.color: #x99999f
            draw_text.text_style: theme.font_regular{font_size: 9.75}
        }
        caption := Label{
            width: Fill padding: 0 text: ""
            max_lines: 2 text_overflow: Ellipsis
            draw_text.color: #xfafafa
            draw_text.text_style: theme.font_bold{font_size: 10.5}
        }
        count := Label{
            width: Fit padding: 0 text: ""
            draw_text.color: #xffdc30
            draw_text.text_style: theme.font_bold{font_size: 10.5}
        }
    }

    mod.widgets.ClassicShelfCard = View{
        width: 148 height: 196 flow: Overlay
        margin: Inset{right: 12}
        View{
            width: 148 height: 196
            flow: Down spacing: 7
            show_bg: true
            draw_bg.color: #x00000000
            art_wrap := RoundedView{
                width: 148 height: 148 flow: Overlay align: Center padding: 1
                draw_bg.color: #x18181a
                draw_bg.border_radius: 8.0
                draw_bg.border_size: 1.0
                draw_bg.border_color: #x2c2c38
                placeholder := View{
                    visible: true width: Fit height: Fit
                    mod.widgets.ClassicRecord{ width: 52 height: 52 }
                }
                art := Image{
                    visible: false
                    width: Fill height: Fill
                    fit: ImageFit.CropToFill
                    draw_bg.border_radius: 7.5
                }
            }
            View{
                width: Fill height: Fit
                flow: Down spacing: 2
                title := Label{
                    width: Fill padding: 0
                    max_lines: 1 text_overflow: Ellipsis
                    text: ""
                    draw_text.color: #xf5f5f7
                    draw_text.text_style: theme.font_bold{font_size: 9.75}
                }
                subtitle := Label{
                    width: Fill padding: 0
                    max_lines: 1 text_overflow: Ellipsis
                    text: ""
                    draw_text.color: #x99999f
                    draw_text.text_style: theme.font_regular{font_size: 8.75}
                }
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 }
    }

    mod.widgets.ClassicTrackAction = View{
        width: 38 height: 48 flow: Overlay align: Center cursor: MouseCursor.Hand
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 }
    }

    mod.widgets.ClassicFlatTrackRow = RoundedView{
        width: Fill height: 60
        margin: Inset{left: 6 right: 2}
        padding: Inset{left: 8 right: 0}
        flow: Right align: Align{y: 0.5}
        draw_bg.color: #x00000000 draw_bg.border_radius: 6.0
        main := View{
            width: Fill height: Fill flow: Overlay cursor: MouseCursor.Hand
            row_content := View{
                width: Fill height: Fill flow: Right spacing: 12
                align: Align{y: 0.5}
                cover_wrap := RoundedView{
                    width: 46 height: 46 flow: Overlay align: Center padding: 0
                    draw_bg.color: #x18181f
                    draw_bg.border_radius: 3.0
                    draw_bg.border_size: 1.0
                    draw_bg.border_color: #x2c2c38
                    disc := View{width: Fit height: Fit mod.widgets.ClassicRecord{}}
                    horizon := View{visible: false width: Fit height: Fit mod.widgets.ClassicHorizon{}}
                    pulse := View{visible: false width: Fit height: Fit mod.widgets.ClassicPulse{}}
                    cover := Image{
                        visible: false
                        width: Fill height: Fill fit: ImageFit.CropToFill
                        draw_bg.border_radius: 3.0
                    }
                }
                info := View{
                    width: Fill height: Fit flow: Down spacing: 2
                    title := Label{
                        width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                        text: "" draw_text.color: #xfff8ff
                        draw_text.text_style: theme.font_bold{font_size: 10.75}
                    }
                    subtitle := Label{
                        width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                        text: "" draw_text.color: #xc3bfca
                        draw_text.text_style: theme.font_regular{font_size: 9.25}
                    }
                }
                meta_col := View{
                    width: Fit height: Fit flow: Down spacing: 1 align: Align{x: 1.0}
                    padding: Inset{right: 2}
                    meta := Label{
                        width: Fit padding: 0 text: ""
                        draw_text.color: #xbcb8c6
                        draw_text.text_style: theme.font_regular{font_size: 9.0}
                    }
                    flac_badge := Label{
                        visible: false
                        width: Fit padding: 0 text: "FLAC"
                        draw_text.color: #x38d9a9
                        draw_text.text_style: theme.font_code{font_size: 8.25}
                    }
                }
            }
            row_pad := mod.widgets.TouchPad{
                width: Fill height: Fill radius: 6.0
                swipe_row: true long_press_menu: true
            }
        }
        btn_row_source_switch := View{
            visible: false
            width: Fit height: 48
            flow: Overlay
            align: Center
            show_bg: true
            cursor: MouseCursor.Hand
            draw_bg.color: #x00000000
            padding: Inset{left: 4 right: 2}
            pill := RoundedView{
                width: Fit height: 26
                padding: Inset{left: 8 right: 8}
                align: Center
                draw_bg.color: #x2a241c
                draw_bg.border_radius: 6.0
                draw_bg.border_size: 1.0
                draw_bg.border_color: #xffcc0066
                lbl := Label{
                    padding: 0
                    max_lines: 1
                    text: "YM ⇄ YT"
                    draw_text.color: #xffcc00
                    draw_text.text_style: theme.font_code{font_size: 8.25}
                }
            }
            press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 a11y_name: "Переключить источник трека" }
        }
        like_hit := mod.widgets.ClassicTrackAction{
            press_pad.a11y_name: "Отметить трек сердечком"
            heart_off := View{ visible: true width: Fit height: Fit mod.widgets.ClassicIconHeartOutline{} }
            heart_on := View{ visible: false width: Fit height: Fit mod.widgets.ClassicIconHeartFilled{} }
        }
        more_hit := mod.widgets.ClassicTrackAction{
            press_pad.a11y_name: "Действия с треком или плейлистом"
            mod.widgets.ClassicIconMore{}
        }
    }

    mod.widgets.ClassicPlaylistTrackRow = mod.widgets.ClassicFlatTrackRow

    mod.widgets.ClassicActiveTrackRow = mod.widgets.ClassicFlatTrackRow{
        draw_bg.color: #x342a3c
        main.row_content.info.title.draw_text.color: #xffdd95
    }

    mod.widgets.ClassicCollectionRow = View{
        width: Fill height: 58 flow: Overlay
        content := View{
            width: Fill height: 58
            padding: Inset{left: 14 right: 14}
            flow: Right spacing: 12
            align: Align{y: 0.5}
            show_bg: true
            draw_bg.color: #x00000000
            icon_box := RoundedView{
                width: 38 height: 38
                align: Center
                draw_bg.color: #x1f1f26
                draw_bg.border_radius: 5.0
                draw_bg.border_size: 1.0
                draw_bg.border_color: #x2e2e3a
            }
            body := View{
                width: Fill height: Fit
                flow: Down spacing: 2
                title := Label{
                    width: Fill padding: 0
                    max_lines: 1 text_overflow: Ellipsis
                    text: ""
                    draw_text.color: #xf5f5f7
                    draw_text.text_style: theme.font_bold{font_size: 11.0}
                }
                sub := Label{
                    width: Fill padding: 0
                    max_lines: 1 text_overflow: Ellipsis
                    text: ""
                    draw_text.color: #x99999f
                    draw_text.text_style: theme.font_regular{font_size: 9.0}
                }
            }
            mod.widgets.ClassicIconChevronRight{}
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 7.0 }
    }

    mod.widgets.ClassicEmptyRow = View{
        width: Fill height: Fit
        flow: Down spacing: 14
        padding: Inset{left: 24 right: 24 top: 44 bottom: 36}
        align: Align{x: 0.5}
        mod.widgets.ClassicRecord{width: 100 height: 100}
        empty_label := Label{
            width: Fill padding: 0
            align: Align{x: 0.5}
            text: "Пока пусто"
            draw_text.color: #xc3bfca
            draw_text.text_style: theme.font_regular{font_size: 10.5}
        }
    }

    mod.widgets.ClassicLyricsRow = View{
        width: Fill height: Fit flow: Overlay
        padding: Inset{left: 20 right: 20 top: 8 bottom: 8}
        align: Align{x: 0.5 y: 0.5}
        line := Label{
            width: Fill padding: 0
            align: Align{x: 0.5}
            text: ""
            draw_text.color: #x585866
            draw_text.text_style: theme.font_bold{font_size: 13.0}
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 6.0 }
    }
    mod.widgets.ClassicLyricRow = mod.widgets.ClassicLyricsRow

    mod.widgets.ClassicSectionTitle = Label{
        width: Fill padding: Inset{top: 16 bottom: 4} text: ""
        draw_text.color: #xf7f7f8 draw_text.text_style: theme.font_bold{font_size: 14.0}
    }
    mod.widgets.ClassicNote = Label{
        width: Fill padding: 0 text: ""
        draw_text.color: #xa0a0a6 draw_text.text_style: theme.font_regular{font_size: 9.0}
    }

    mod.widgets.ClassicPreference = View{
        width: Fill height: 56 flow: Overlay cursor: MouseCursor.Hand
        row := View{
            width: Fill height: Fill flow: Right align: Align{y: 0.5} spacing: 8
            name := Label{
                width: Fill padding: 0 max_lines: 2 text_overflow: Ellipsis
                text: "" draw_text.color: #xfff8ff draw_text.text_style: theme.font_regular{font_size: 10.5}
            }
            value := Label{
                width: 100 padding: 0 max_lines: 2 text_overflow: Ellipsis align: Align{x: 1.0}
                text: "" draw_text.color: #xc3bfca draw_text.text_style: theme.font_bold{font_size: 9.5}
            }
            disclosure := View{ width: Fit height: Fit mod.widgets.ClassicIconChevronRight{} }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 6.0 }
    }

    mod.widgets.ClassicChoicePreference = mod.widgets.ClassicPreference{}
    mod.widgets.ClassicActionPreference = mod.widgets.ClassicPreference{
        row.value.visible: false
        row.disclosure.visible: false
    }
    mod.widgets.ClassicTogglePreference = mod.widgets.ClassicPreference{
        row.value.visible: false
        row.disclosure.visible: false
        switch_decoration := View{
            width: Fill height: Fill flow: Right align: Align{x: 1.0 y: 0.5}
            switch_off := RoundedView{
                width: 48 height: 28 align: Align{x: 0.0 y: 0.5}
                padding: Inset{left: 5}
                draw_bg.color: #x403b47 draw_bg.border_radius: 7.0
                draw_bg.border_size: 1.0 draw_bg.border_color: #x938b9c
                RoundedView{ width: 16 height: 16 draw_bg.color: #xc3b9cb draw_bg.border_radius: 4.0 }
            }
            switch_on := RoundedView{
                visible: false width: 48 height: 28 align: Align{x: 1.0 y: 0.5}
                padding: Inset{right: 4}
                draw_bg.color: #xffdd95 draw_bg.border_radius: 7.0
                draw_bg.border_size: 1.0 draw_bg.border_color: #xffe8b0
                RoundedView{ width: 20 height: 20 draw_bg.color: #x422e0a draw_bg.border_radius: 5.0 }
            }
        }
        row.padding: Inset{right: 60}
    }
    mod.widgets.ClassicDjSwitchRow = mod.widgets.ClassicTogglePreference{}

    mod.widgets.ClassicSettingsGroup = RoundedView{
        width: Fill height: Fit flow: Down spacing: 0
        padding: Inset{left: 14 right: 12 top: 3 bottom: 3}
        draw_bg.color: #x1d1922
        draw_bg.border_radius: 7.0
        draw_bg.border_size: 1.0
        draw_bg.border_color: #x2d2834
    }
    mod.widgets.ClassicSettingsHeading = Label{
        width: Fill padding: Inset{left: 6 top: 14 bottom: 3} text: ""
        draw_text.color: #xffdb94 draw_text.text_style: theme.font_bold{font_size: 9.75}
    }

    mod.widgets.ClassicBand = View{
        width: Fill height: 80 flow: Down spacing: 0
        head := View{
            width: Fill height: 28 flow: Right align: Align{y: 0.5}
            padding: Inset{left: 10 right: 10}
            freq := Label{ width: Fill padding: 0 text: "" draw_text.color: #xf7eefb draw_text.text_style: theme.font_bold{font_size: 9.75} }
            db := Label{ width: Fit padding: 0 text: "0" draw_text.color: #xffdd95 draw_text.text_style: theme.font_bold{font_size: 9.75} }
        }
        controls := View{
            width: Fill height: 48 flow: Right align: Align{y: 0.5}
            less := View{
                flow: Overlay align: Center width: 48 height: 48
                btn_bg := RoundedView{
                    width: 36 height: 36 align: Center
                    draw_bg.color: #x302a39 draw_bg.border_radius: 9.0
                    draw_bg.border_size: 1.0 draw_bg.border_color: #x463e52
                    lbl := Label{padding: 0 text: "−" draw_text.color: #xfff8ff draw_text.text_style: theme.font_bold{font_size: 12.0}}
                }
                press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 9.0 a11y_name: "Уменьшить на 0,5 дБ" }
            }
            slider := mod.widgets.EqFader{}
            more := View{
                flow: Overlay align: Center width: 48 height: 48
                btn_bg := RoundedView{
                    width: 36 height: 36 align: Center
                    draw_bg.color: #x302a39 draw_bg.border_radius: 9.0
                    draw_bg.border_size: 1.0 draw_bg.border_color: #x463e52
                    lbl := Label{padding: 0 text: "+" draw_text.color: #xfff8ff draw_text.text_style: theme.font_bold{font_size: 12.0}}
                }
                press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 9.0 a11y_name: "Увеличить на 0,5 дБ" }
            }
        }
    }

    mod.widgets.ClassicNavMarker = RoundedView{
        width: 54 height: 30 align: Center
        draw_bg.color: #x00000000 draw_bg.border_radius: 8.0
    }
    mod.widgets.ClassicNavState = View{
        width: Fill height: 58 flow: Down spacing: 4 align: Center
    }
    mod.widgets.ClassicNavCaption = Label{
        visible: false
        width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
        align: Align{x: 0.5}
        text: "" draw_text.color: #xc3bfca
        draw_text.text_style: theme.font_bold{font_size: 8.25}
    }
    mod.widgets.ClassicTabItem = View{
        width: Fill height: 64
        flow: Overlay
        align: Center
        show_bg: true
        cursor: MouseCursor.Hand
        draw_bg.color: #x00000000
    }

    mod.widgets.ClassicScreenBar = View{
        width: Fill height: 64 flow: Right spacing: 4
        align: Align{y: 0.5}
        padding: Inset{left: 6 right: 8}
    }
    mod.widgets.ClassicHeaderIcon = View{
        width: 48 height: 48 flow: Overlay align: Center cursor: MouseCursor.Hand
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 }
    }
    mod.widgets.ClassicScreenTitle = Label{
        width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
        text: "" draw_text.color: #xfff8ff
        draw_text.text_style: theme.font_regular{font_size: 15.75}
    }
    mod.widgets.ClassicScreenKicker = Label{
        width: Fit padding: 0 max_lines: 1 text_overflow: Ellipsis
        text: "" draw_text.color: #xfff8ff
        draw_text.text_style: theme.font_bold{font_size: 11.25}
    }

    mod.widgets.ClassicChoiceButton = RoundedView{
        flow: Overlay
        width: Fill height: 54
        padding: 0
        align: Align{x: 0.0 y: 0.5}
        cursor: MouseCursor.Hand
        draw_bg.color: #x2a2630
        draw_bg.border_radius: 6.0
        draw_bg.border_size: 1.0
        draw_bg.border_color: #x383442
        content := View{
            width: Fill height: Fill
            padding: Inset{left: 16 right: 16}
            align: Align{x: 0.0 y: 0.5}
            label := Label{
                width: Fill padding: 0
                max_lines: 2 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xfff8ff
                draw_text.text_style: theme.font_bold{font_size: 9.75}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 6.0 }
    }

    mod.widgets.ClassicShadeOption = View{
        width: Fill height: 54 flow: Overlay
        select := mod.widgets.ClassicChoiceButton{
            content.padding: Inset{left: 54 right: 16}
        }
        View{
            width: Fill height: Fill align: Align{y: 0.5} padding: Inset{left: 12}
            sample := RoundedView{
                width: 30 height: 30
                draw_bg.color: #xffffff draw_bg.border_radius: 7.5
                draw_bg.border_size: 1.0 draw_bg.border_color: #x85798c
            }
        }
    }

    mod.widgets.ClassicInterfaceOption = RoundedView{
        width: Fill height: 86
        flow: Overlay cursor: MouseCursor.Hand
        draw_bg.color: #x2a2630
        draw_bg.border_radius: 7.0
        draw_bg.border_size: 1.0
        draw_bg.border_color: #x383442
        body := View{
            width: Fill height: Fill
            padding: Inset{left: 14 right: 14 top: 10 bottom: 10}
            flow: Right spacing: 14 align: Align{y: 0.5}

            preview_monolith := RoundedView{
                visible: false
                width: 46 height: 62
                padding: Inset{left: 6 right: 6 top: 8 bottom: 8}
                flow: Down spacing: 5
                draw_bg.color: #x08080a
                draw_bg.border_radius: 4.0
                draw_bg.border_size: 1.0
                draw_bg.border_color: #xffffff22
                title_bar := RoundedView{ width: 20 height: 3 draw_bg.color: #xf3efe8 draw_bg.border_radius: 0.75 }
                accent_bar := RoundedView{ width: Fill height: 2.5 draw_bg.color: #xff6b2c draw_bg.border_radius: 0.5 }
                card_bg := RoundedView{ width: Fill height: 15 draw_bg.color: #x141418 draw_bg.border_radius: 2.0 }
                Filler{}
                dock_bg := RoundedView{ width: Fill height: 8 draw_bg.color: #xf3efe8 draw_bg.border_radius: 2.0 }
            }

            preview_classic := RoundedView{
                visible: true
                width: 46 height: 62
                padding: Inset{left: 6 right: 6 top: 8 bottom: 8}
                flow: Down spacing: 5
                draw_bg.color: #x0b0c10
                draw_bg.border_radius: 4.0
                draw_bg.border_size: 1.0
                draw_bg.border_color: #x2c2c38
                title_bar := RoundedView{ width: 22 height: 3 draw_bg.color: #xffffff draw_bg.border_radius: 0.75 }
                accent_bar := RoundedView{ width: Fill height: 12 draw_bg.color: #xffcc00 draw_bg.border_radius: 3.0 }
                card_bg := RoundedView{ width: Fill height: 12 draw_bg.color: #x1e212b draw_bg.border_radius: 2.5 }
                Filler{}
                dock_bg := RoundedView{ width: Fill height: 6 draw_bg.color: #x232328 draw_bg.border_radius: 2.0 }
            }

            preview_liquid_glass := RoundedView{
                visible: false
                width: 46 height: 62
                padding: Inset{left: 5 right: 5 top: 7 bottom: 5}
                flow: Down spacing: 4
                draw_bg.color: #x13151c
                draw_bg.border_radius: 5.5
                draw_bg.border_size: 1.0
                draw_bg.border_color: #xffffff2a
                title_bar := RoundedView{ width: 20 height: 3 draw_bg.color: #xf5f3ee draw_bg.border_radius: 0.75 }
                accent_bar := RoundedView{ width: Fill height: 3 draw_bg.color: #xff6b2c draw_bg.border_radius: 0.75 }
                card_bg := RoundedView{ width: Fill height: 13 draw_bg.color: #x202430 draw_bg.border_radius: 2.5 }
                Filler{}
                dock_bg := RoundedView{
                    width: Fill height: 12
                    draw_bg.color: #xffffff22
                    draw_bg.border_radius: 5.5
                    draw_bg.border_size: 0.5
                    draw_bg.border_color: #xffffff38
                }
            }

            View{
                width: Fill height: Fit flow: Down spacing: 3
                View{
                    width: Fill height: Fit flow: Right spacing: 8 align: Align{y: 0.5}
                    title := Label{
                        width: Fit padding: 0
                        text: ""
                        draw_text.color: #xfff8ff
                        draw_text.text_style: theme.font_bold{font_size: 11.25}
                    }
                    badge := Label{
                        visible: false
                        width: Fit padding: 0
                        text: "НОВЫЙ"
                        draw_text.color: #xffcc00
                        draw_text.text_style: theme.font_code{font_size: 8.25}
                    }
                }
                desc := Label{
                    width: Fill padding: 0 max_lines: 2 text_overflow: Ellipsis
                    text: ""
                    draw_text.color: #xc3bfca
                    draw_text.text_style: theme.font_regular{font_size: 9.0}
                }
            }

            check_icon := View{
                visible: false width: Fit height: Fit
                mod.widgets.ClassicIconCheck{}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 7.0 }
    }

    mod.widgets.ClassicMiniCard = View{
        width: Fill height: Fill
        flow: Right spacing: 10
        align: Align{y: 0.5}
        cover_wrap := RoundedView{
            width: 38 height: 38 flow: Overlay align: Center padding: 0
            draw_bg.color: #x20202a
            draw_bg.border_radius: 3.0
            draw_bg.border_size: 1.0
            draw_bg.border_color: #x30303c
            placeholder := View{
                visible: true width: Fit height: Fit
                mod.widgets.ClassicRecord{ width: 24 height: 24 }
            }
            mini_cover := Image{
                visible: false
                width: Fill height: Fill
                fit: ImageFit.CropToFill
                draw_bg.border_radius: 3.0
            }
        }
        View{
            width: Fill height: Fit
            flow: Down spacing: 2
            mini_title := Label{
                width: Fill padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xffffff
                draw_text.text_style: theme.font_bold{font_size: 10.25}
            }
            mini_artist := Label{
                width: Fill padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #x8e8e9a
                draw_text.text_style: theme.font_regular{font_size: 8.75}
            }
        }
    }

    mod.widgets.ClassicArtCard = mod.widgets.ArtCardBase{
        width: Fill height: Fill
        flow: Overlay align: Center
        art_frame := RoundedView{
            width: Fill height: Fill flow: Overlay align: Center padding: 1
            draw_bg.color: #x181820
            draw_bg.border_radius: 8.0
            draw_bg.border_size: 1.0
            draw_bg.border_color: #x2c2c38
            np_placeholder := View{
                width: Fill height: Fill align: Center flow: Overlay
                show_bg: true
                draw_bg +: {
                    pixel: fn() {
                        let p = (self.pos - vec2(0.5, 0.5)) * self.rect_size / max(min(self.rect_size.x, self.rect_size.y), 1.0)
                        let r = length(p)
                        let angle = if r > 0.00001 { atan2(p.y, p.x) } else { 0.0 }
                        let edge = 0.445 + 0.026 * cos(12.0 * angle)
                        let ink = mix(vec3(0.73, 0.59, 0.99), vec3(1.0, 0.61, 0.49), self.pos.y)
                        let col = mix(ink, vec3(0.115, 0.082, 0.145), 1.0 - smoothstep(0.39, 0.395, r))
                        let grooves = (0.5 + 0.5 * cos(r * 260.0)) * 0.055
                        let vinyl = col + vec3(grooves) * (1.0 - smoothstep(0.38, 0.39, r))
                        let label = mix(vec3(1.0, 0.85, 0.55), vinyl, smoothstep(0.141, 0.147, r))
                        let alpha = 1.0 - smoothstep(edge, edge + 0.006, r)
                        return vec4(mix(vec3(0.13, 0.09, 0.17), label, smoothstep(0.023, 0.029, r)) * alpha, alpha)
                    }
                }
            }
            np_cover := Image{
                visible: false
                width: Fill height: Fill
                fit: ImageFit.CropToFill
                draw_bg.border_radius: 7.5
            }
        }
    }

    mod.widgets.ClassicCaptionCard = View{
        width: Fill height: Fit
        flow: Down spacing: 2
        btn_np_title := View{
            width: Fill height: Fit
            flow: Overlay
            align: Align{y: 0.5}
            cursor: MouseCursor.Hand
            np_title := Label{
                width: Fill padding: Inset{top: 4 bottom: 4}
                max_lines: 2 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xffffff
                draw_text.text_style: theme.font_bold{font_size: 13.5}
            }
            press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 6.0 a11y_name: "Открыть альбом трека" }
        }
        btn_np_artist := View{
            width: Fill height: 26
            flow: Overlay
            align: Align{y: 0.5}
            cursor: MouseCursor.Hand
            np_artist := Label{
                width: Fill padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xccc1d0
                draw_text.text_style: theme.font_regular{font_size: 11.0}
            }
            press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 6.0 a11y_name: "Открыть артиста" }
        }
    }
}
