//! Reusable GPUI-inspired Makepad DSL primitives, buttons, cards, rows, progress hairline, and vector icons.

use crate::state::render_snapshot;
use makepad_widgets::*;

pub fn tint(cx: &mut Cx, mut widget: WidgetRef, color: Vec4f) {
    script_apply_eval!(cx, widget, {draw_bg +: {color: #(color)}});
}

pub fn tint_with_border(cx: &mut Cx, mut widget: WidgetRef, color: Vec4f, border_color: Vec4f) {
    script_apply_eval!(cx, widget, {
        draw_bg +: {
            color: #(color)
            border_color: #(border_color)
        }
    });
}

pub fn set_seg_active(ui: &WidgetRef, cx: &mut Cx, id: &[LiveId], active: bool) {
    let seg = ui.view(cx, id);
    seg.view(cx, ids!(idle)).set_visible(cx, !active);
    seg.view(cx, ids!(active)).set_visible(cx, active);
}

pub fn set_tab_visual(ui: &WidgetRef, cx: &mut Cx, id: &[LiveId], active: bool) {
    let tab = ui.view(cx, id);
    tab.view(cx, ids!(idle)).set_visible(cx, !active);
    tab.view(cx, ids!(selected)).set_visible(cx, active);
}

pub fn set_switch_visual(ui: &WidgetRef, cx: &mut Cx, id: &[LiveId], enabled: bool) {
    let control = ui.widget(cx, id);
    control.view(cx, ids!(switch_off)).set_visible(cx, !enabled);
    control.view(cx, ids!(switch_on)).set_visible(cx, enabled);
}

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // ===== MINI-PLAYER 2.5dp BOTTOM HAIRLINE PROGRESS BAR =====
    set_type_default() do #(DrawMiniProgressBar::script_shader(vm)){
        ..mod.draw.DrawQuad
        progress: 0.0
        accent: #xffcc00
        track_bg: #x2f2f38
        pixel: fn() {
            let sdf = Sdf2d.viewport(self.pos * self.rect_size)
            let w = self.rect_size.x
            let h = self.rect_size.y
            let bar_h = min(2.5, h)
            let inset = if h > 8.0 min(h * 0.35, 20.0) else 0.0
            let bar_w = max(w - inset * 2.0, 1.0)
            let y = h - bar_h
            let p = clamp(self.progress, 0.0, 1.0)

            sdf.box(inset, y, bar_w, bar_h, bar_h * 0.25)
            sdf.fill(self.track_bg)

            if p > 0.001 {
                let fill_w = bar_w * p
                sdf.box(inset, y, fill_w, bar_h, bar_h * 0.25)
                sdf.fill(self.accent)
            }
            return sdf.result
        }
    }

    mod.widgets.MiniProgressBarBase = #(MiniProgressBar::register_widget(vm))
    mod.widgets.MiniProgressBar = set_type_default() do mod.widgets.MiniProgressBarBase{
        width: Fill
        height: Fill
    }
    mod.widgets.ProgressFill = mod.widgets.MiniProgressBar

    // ===== CRISP MINIMALIST VECTOR ICONS =====
    mod.widgets.IconPlayDark = Vector{
        width: 22 height: 22 viewbox: vec4(0 0 24 24)
        Path{d: "M7.5 4.8L19.5 12L7.5 19.2Z" fill: #x08080a stroke: false}
    }
    mod.widgets.IconPauseDark = Vector{
        width: 22 height: 22 viewbox: vec4(0 0 24 24)
        Path{d: "M6.5 5h4v14h-4zM13.5 5h4v14h-4z" fill: #x08080a stroke: false}
    }
    mod.widgets.IconPlayWhite = Vector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M7.5 4.8L19.5 12L7.5 19.2Z" fill: #xffffff stroke: false}
    }
    mod.widgets.IconPauseWhite = Vector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M6.5 5h4v14h-4zM13.5 5h4v14h-4z" fill: #xffffff stroke: false}
    }
    mod.widgets.IconPlay = mod.widgets.IconPlayWhite
    mod.widgets.IconPause = mod.widgets.IconPauseWhite
    mod.widgets.IconPlayBig = Vector{
        width: 24 height: 24 viewbox: vec4(0 0 24 24)
        Path{d: "M7.5 4.5L19.8 12L7.5 19.5Z" fill: #xffffff stroke: false}
    }
    mod.widgets.IconEqGold = Vector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{d: "M4 13h3v7H4zM10.5 5h3v15h-3zM17 9h3v11h-3z" fill: #xffdc30 stroke: false}
    }
    mod.widgets.IconNext = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{d: "M5 5.5L14.5 12L5 18.5ZM16.5 5.5h2.4v13h-2.4z" fill: #xf5f5f7 stroke: false}
    }
    mod.widgets.IconPrev = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{d: "M19 5.5L9.5 12L19 18.5ZM5.1 5.5h2.4v13H5.1z" fill: #xf5f5f7 stroke: false}
    }
    mod.widgets.IconHeartOutline = Vector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{
            d: "M12 20.4l-1.45-1.32C5.4 14.36 2 11.28 2 7.5 2 4.42 4.42 2 7.5 2c1.74 0 3.41.81 4.5 2.09C13.09 2.81 14.76 2 16.5 2 19.58 2 22 4.42 22 7.5c0 3.78-3.4 6.86-8.55 11.54L12 20.4z"
            fill: false stroke: #x8e8e9a stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.IconHeartFilled = Vector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{
            d: "M12 20.4l-1.45-1.32C5.4 14.36 2 11.28 2 7.5 2 4.42 4.42 2 7.5 2c1.74 0 3.41.81 4.5 2.09C13.09 2.81 14.76 2 16.5 2 19.58 2 22 4.42 22 7.5c0 3.78-3.4 6.86-8.55 11.54L12 20.4z"
            fill: #xff375f stroke: false
        }
    }
    mod.widgets.IconHeart = mod.widgets.IconHeartOutline

    mod.widgets.IconHomeOff = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M3 10.5L12 3l9 7.5V20a1 1 0 0 1-1 1h-5.5v-6.5h-5V21H4a1 1 0 0 1-1-1z"
            fill: false stroke: #x919198 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.IconHomeOn = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M3 10.5L12 3l9 7.5V20a1 1 0 0 1-1 1h-5.5v-6.5h-5V21H4a1 1 0 0 1-1-1z"
            fill: false stroke: #xffffff stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.IconHome = mod.widgets.IconHomeOff

    mod.widgets.IconSearchOff = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{
            d: "M11 4a7 7 0 1 0 0 14a7 7 0 0 0 0-14zM20 20l-4.2-4.2"
            fill: false stroke: #x919198 stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.IconSearchOn = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{
            d: "M11 4a7 7 0 1 0 0 14a7 7 0 0 0 0-14zM20 20l-4.2-4.2"
            fill: false stroke: #xffffff stroke_width: 2.1 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.IconSearch = mod.widgets.IconSearchOff

    mod.widgets.IconLibraryOff = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M4 6h16M4 12h10M4 18h7M17 11v7.5a2.5 2.5 0 1 1-2-2.45V11h5v-2h-3z"
            fill: false stroke: #x919198 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.IconLibraryOn = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M4 6h16M4 12h10M4 18h7M17 11v7.5a2.5 2.5 0 1 1-2-2.45V11h5v-2h-3z"
            fill: false stroke: #xffffff stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.IconLibrary = mod.widgets.IconLibraryOff

    mod.widgets.IconStatsOn = Vector{
        width: 22 height: 22 viewbox: vec4(0 0 24 24)
        Path{ d: "M4 20V13M10 20V4M16 20V9M22 20V15" fill: false stroke: #xffdc30 stroke_width: 2.4 stroke_linecap: "round" }
    }
    mod.widgets.IconStatsOff = Vector{
        width: 22 height: 22 viewbox: vec4(0 0 24 24)
        Path{ d: "M4 20V13M10 20V4M16 20V9M22 20V15" fill: false stroke: #x919198 stroke_width: 2.4 stroke_linecap: "round" }
    }

    mod.widgets.IconJamOn = Vector{
        width: 22 height: 22 viewbox: vec4(0 0 24 24)
        Path{ d: "M3 10V14M7.5 6V18M12 3V21M16.5 8V16M21 10V14" fill: false stroke: #xffffff stroke_width: 2.4 stroke_linecap: "round" }
    }
    mod.widgets.IconJamOff = Vector{
        width: 22 height: 22 viewbox: vec4(0 0 24 24)
        Path{ d: "M3 10V14M7.5 6V18M12 3V21M16.5 8V16M21 10V14" fill: false stroke: #x919198 stroke_width: 2.4 stroke_linecap: "round" }
    }
    mod.widgets.IconJam = mod.widgets.IconJamOff

    mod.widgets.IconDjOff = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M12 3a9 9 0 1 0 0 18a9 9 0 0 0 0-18zM12 9a3 3 0 1 0 0 6a3 3 0 0 0 0-6z"
            fill: false stroke: #x919198 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.IconDjOn = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M12 3a9 9 0 1 0 0 18a9 9 0 0 0 0-18zM12 9a3 3 0 1 0 0 6a3 3 0 0 0 0-6z"
            fill: false stroke: #xffffff stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.IconDjGold = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{
            d: "M12 3a9 9 0 1 0 0 18a9 9 0 0 0 0-18zM12 9a3 3 0 1 0 0 6a3 3 0 0 0 0-6z"
            fill: false stroke: #xffdc30 stroke_width: 1.9 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.IconSlidersOff = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M4 6h16M4 12h16M4 18h16M9 4v4M15 10v4M11 16v4"
            fill: false stroke: #x919198 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.IconSlidersOn = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M4 6h16M4 12h16M4 18h16M9 4v4M15 10v4M11 16v4"
            fill: false stroke: #xffffff stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.IconSettings = mod.widgets.IconSlidersOff

    mod.widgets.IconChevronRight = Vector{
        width: 16 height: 16 viewbox: vec4(0 0 24 24)
        Path{d: "M9 6l6 6l-6 6" fill: false stroke: #x6c6c78 stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconChevronDown = Vector{
        width: 22 height: 22 viewbox: vec4(0 0 24 24)
        Path{d: "M6 9l6 6l6-6" fill: false stroke: #xe4e4ec stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconLyricsOff = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{d: "M6 4h12a3 3 0 0 1 3 3v8a3 3 0 0 1-3 3h-7l-5 3v-3a3 3 0 0 1-3-3V7a3 3 0 0 1 3-3zM7 9h10M7 13h6" fill: false stroke: #xb4b4c2 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconLyricsOn = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{d: "M6 4h12a3 3 0 0 1 3 3v8a3 3 0 0 1-3 3h-7l-5 3v-3a3 3 0 0 1-3-3V7a3 3 0 0 1 3-3zM7 9h10M7 13h6" fill: false stroke: #xffdc30 stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconLyrics = mod.widgets.IconLyricsOff

    mod.widgets.IconShuffleOff = Vector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M16 3h5v5M4 20L21 3M21 16v5h-5M15 15l6 6M4 4l5 5" fill: false stroke: #x9494a2 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconShuffleOn = Vector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M16 3h5v5M4 20L21 3M21 16v5h-5M15 15l6 6M4 4l5 5" fill: false stroke: #xffdc30 stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconShuffleViolet = Vector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M16 3h5v5M4 20L21 3M21 16v5h-5M15 15l6 6M4 4l5 5" fill: false stroke: #xececef stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconShuffle = mod.widgets.IconShuffleOff

    mod.widgets.IconRepeatOff = Vector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M17 2l4 4l-4 4M3 11V9a4 4 0 0 1 4-4h14M7 22l-4-4l4-4M21 13v2a4 4 0 0 1-4 4H3" fill: false stroke: #x9494a2 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconRepeatOn = Vector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M17 2l4 4l-4 4M3 11V9a4 4 0 0 1 4-4h14M7 22l-4-4l4-4M21 13v2a4 4 0 0 1-4 4H3" fill: false stroke: #xffdc30 stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconRepeat = mod.widgets.IconRepeatOff

    mod.widgets.IconMore = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{d: "M5 12h0.1M12 12h0.1M19 12h0.1" fill: false stroke: #xdcd9e4 stroke_width: 2.8 stroke_linecap: "round"}
    }
    mod.widgets.IconQueue = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{d: "M4 6h16M4 12h12M4 18h8M18 14v6M15 17h6" fill: false stroke: #xf5f5f7 stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconDownload = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{d: "M12 4v11M7 11l5 5l5-5M5 20h14" fill: false stroke: #xf5f5f7 stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconBack = Vector{
        width: 24 height: 24 viewbox: vec4(0 0 24 24)
        Path{d: "M20 12H4M11 5l-7 7 7 7" fill: false stroke: #xfff8ff stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconClose = Vector{
        width: 22 height: 22 viewbox: vec4(0 0 24 24)
        Path{d: "M6 6L18 18M6 18L18 6" fill: false stroke: #xf4ecfc stroke_width: 2.0 stroke_linecap: "round"}
    }
    mod.widgets.IconCheck = Vector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{d: "M5 12.5l4.5 4.5L19 7.5" fill: false stroke: #xffdc30 stroke_width: 2.2 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconPlus = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{d: "M12 5v14M5 12h14" fill: false stroke: #xf5f5f7 stroke_width: 2.0 stroke_linecap: "round"}
    }
    mod.widgets.IconSparkle = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{d: "M12 3l2.2 6.2L20 11.5l-5.8 2.3L12 20l-2.2-6.2L4 11.5l5.8-2.3Z" fill: false stroke: #xffdc30 stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconWave = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{d: "M3 12c2.5-5 5.5-5 8 0s5.5 5 8 0s2-3 2-3" fill: false stroke: #xffdc30 stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconArtwork = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{d: "M9 17V5l11-2v12M9 17a3 2 0 1 1-3-2a3 2 0 0 1 3 2zM20 15a3 2 0 1 1-3-2a3 2 0 0 1 3 2z" fill: false stroke: #xffd58d stroke_width: 1.6 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.Record = Vector{
        width: 44 height: 44 viewbox: vec4(0 0 120 120)
        Path{d: "M60 2a58 58 0 1 0 0 116a58 58 0 1 0 0-116Z" fill: #x372e46 stroke: false}
        Path{d: "M60 8a52 52 0 0 1 49 35L83 52A24 24 0 0 0 60 36ZM60 112A52 52 0 0 1 11 77L37 68A24 24 0 0 0 60 84Z" fill: #xa88be0 stroke: false}
        Path{d: "M15 60A45 45 0 0 1 46 17M105 60A45 45 0 0 1 74 103M24 60A36 36 0 0 1 46 27M96 60A36 36 0 0 1 74 93" fill: false stroke: #x79638f stroke_width: 2 stroke_linecap: "round"}
        Path{d: "M60 39a21 21 0 1 0 0 42a21 21 0 1 0 0-42Z" fill: #xffda8c stroke: false}
        Path{d: "M60 55a5 5 0 1 0 0 10a5 5 0 1 0 0-10Z" fill: #x221a2b stroke: false}
    }
    mod.widgets.IconRecord = mod.widgets.Record
    mod.widgets.Horizon = Vector{
        width: 44 height: 44 viewbox: vec4(0 0 48 48)
        Path{d: "M10 0H38Q48 0 48 10V38Q48 48 38 48H10Q0 48 0 38V10Q0 0 10 0Z" fill: #x773e57 stroke: false}
        Path{d: "M28 6a13 13 0 1 0 0 26a13 13 0 1 0 0-26Z" fill: #xffcf81 stroke: false}
        Path{d: "M0 15Q12 14 23 25T48 32V38Q48 48 38 48H10Q0 48 0 38Z" fill: #xff856f stroke: false}
        Path{d: "M0 37Q14 39 28 28T48 20V38Q48 48 38 48H10Q0 48 0 38Z" fill: #x402649 stroke: false}
    }
    mod.widgets.Pulse = Vector{
        width: 44 height: 44 viewbox: vec4(0 0 48 48)
        Path{d: "M10 0H38Q48 0 48 10V38Q48 48 38 48H10Q0 48 0 38V10Q0 0 10 0Z" fill: #x194e52 stroke: false}
        Path{d: "M8 22V30M16 14V35M24 7V41M32 17V33M40 20V26" fill: false stroke: #x92e4c4 stroke_width: 5 stroke_linecap: "round"}
    }

    // ===== BUTTONS (ZERO OUTER PADDING, FULL-FACE TOUCHPAD, HALF-RADIUS 8.0) =====
    mod.widgets.GlassPill = RoundedView{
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
                draw_text.text_style: theme.font_regular{font_size: 12.5}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 }
    }

    mod.widgets.SubtleBtn = RoundedView{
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
                draw_text.text_style: theme.font_bold{font_size: 13.5}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 }
    }

    mod.widgets.AccentBtn = RoundedView{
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
                draw_text.text_style: theme.font_bold{font_size: 13.5}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 }
    }

    mod.widgets.GoldBtn = RoundedView{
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
                draw_text.text_style: theme.font_bold{font_size: 13.5}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 }
    }

    mod.widgets.VioletBtn = RoundedView{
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
                draw_text.text_style: theme.font_bold{font_size: 13.5}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 }
    }

    mod.widgets.DestructiveBtn = RoundedView{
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
                draw_text.text_style: theme.font_bold{font_size: 13.5}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 }
    }

    // ===== SEGMENTED CONTROLS & CHIPS =====
    mod.widgets.SegBtn = View{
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
                draw_text.text_style: theme.font_regular{font_size: 12.5}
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
                draw_text.text_style: theme.font_bold{font_size: 12.5}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 }
    }

    mod.widgets.SegChip = View{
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
                draw_text.text_style: theme.font_regular{font_size: 11.5}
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
                draw_text.text_style: theme.font_bold{font_size: 11.5}
            }
            indicator_wrap := View{
                width: Fill height: Fill align: Align{x: 0.5 y: 1.0}
                indicator := RoundedView{width: 32 height: 3 draw_bg.color: #xffda8c draw_bg.border_radius: 1.5}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 }
    }

    // ===== STYLED TEXT FIELD (SINGLE UNIFIED INPUT PRIMITIVE) =====
    mod.widgets.TextField = RoundedView{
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
                text_style: theme.font_regular{font_size: 14.0}
            }
            draw_cursor +: { color: #xffcc00 }
        }
    }

    // ===== CARDS, ROWS & SETTINGS PRIMITIVES =====
    mod.widgets.RankingRow = View{
        width: Fill height: Fit
        flow: Right spacing: 8
        align: Align{y: 0.5}
        place := Label{
            width: 22 padding: 0 text: ""
            draw_text.color: #x99999f
            draw_text.text_style: theme.font_regular{font_size: 13.0}
        }
        caption := Label{
            width: Fill padding: 0 text: ""
            max_lines: 2 text_overflow: Ellipsis
            draw_text.color: #xfafafa
            draw_text.text_style: theme.font_bold{font_size: 14.0}
        }
        count := Label{
            width: Fit padding: 0 text: ""
            draw_text.color: #xffdc30
            draw_text.text_style: theme.font_bold{font_size: 14.0}
        }
    }

    mod.widgets.ShelfCard = View{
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
                    mod.widgets.Record{ width: 52 height: 52 }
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
                    draw_text.text_style: theme.font_bold{font_size: 13.0}
                }
                subtitle := Label{
                    width: Fill padding: 0
                    max_lines: 1 text_overflow: Ellipsis
                    text: ""
                    draw_text.color: #x99999f
                    draw_text.text_style: theme.font_regular{font_size: 11.5}
                }
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 }
    }

    mod.widgets.TrackAction = View{
        width: 48 height: 48 flow: Overlay align: Center cursor: MouseCursor.Hand
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 }
    }

    mod.widgets.FlatTrackRow = RoundedView{
        width: Fill height: 72
        margin: Inset{left: 10 right: 10}
        padding: Inset{left: 6 right: 2}
        flow: Right align: Align{y: 0.5}
        draw_bg.color: #x00000000 draw_bg.border_radius: 8.0
        main := View{
            width: Fill height: Fill flow: Overlay cursor: MouseCursor.Hand
            row_content := View{
                width: Fill height: Fill flow: Right spacing: 10
                align: Align{y: 0.5}
                cover_wrap := RoundedView{
                    width: 48 height: 48 flow: Overlay align: Center padding: 1
                    draw_bg.color: #x18181f
                    draw_bg.border_radius: 4.0
                    draw_bg.border_size: 1.0
                    draw_bg.border_color: #x2c2c38
                    disc := View{width: Fit height: Fit mod.widgets.Record{}}
                    horizon := View{visible: false width: Fit height: Fit mod.widgets.Horizon{}}
                    pulse := View{visible: false width: Fit height: Fit mod.widgets.Pulse{}}
                    cover := Image{
                        visible: false
                        width: Fill height: Fill fit: ImageFit.CropToFill
                        draw_bg.border_radius: 3.5
                    }
                }
                info := View{
                    width: Fill height: Fit flow: Down spacing: 4
                    title := Label{
                        width: Fill padding: 0 max_lines: 2 text_overflow: Ellipsis
                        text: "" draw_text.color: #xfff8ff
                        draw_text.text_style: theme.font_bold{font_size: 13.5}
                    }
                    subtitle := Label{
                        width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                        text: "" draw_text.color: #xc3bfca
                        draw_text.text_style: theme.font_regular{font_size: 11.5}
                    }
                }
                meta := Label{
                    width: Fit padding: 0 text: ""
                    draw_text.color: #xbcb8c6
                    draw_text.text_style: theme.font_regular{font_size: 12.0}
                }
            }
            row_pad := mod.widgets.TouchPad{
                width: Fill height: Fill radius: 8.0
                swipe_row: true long_press_menu: true
            }
        }
        like_hit := mod.widgets.TrackAction{
            press_pad.a11y_name: "Отметить трек сердечком"
            heart_off := View{ visible: true width: Fit height: Fit mod.widgets.IconHeartOutline{} }
            heart_on := View{ visible: false width: Fit height: Fit mod.widgets.IconHeartFilled{} }
        }
        more_hit := mod.widgets.TrackAction{
            press_pad.a11y_name: "Действия с треком или плейлистом"
            mod.widgets.IconMore{}
        }
    }

    mod.widgets.PlaylistTrackRow = mod.widgets.FlatTrackRow

    mod.widgets.ActiveTrackRow = mod.widgets.FlatTrackRow{
        draw_bg.color: #x342a3c
        main.row_content.info.title.draw_text.color: #xffdd95
    }

    mod.widgets.CollectionRow = View{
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
                    draw_text.text_style: theme.font_bold{font_size: 14.5}
                }
                sub := Label{
                    width: Fill padding: 0
                    max_lines: 1 text_overflow: Ellipsis
                    text: ""
                    draw_text.color: #x99999f
                    draw_text.text_style: theme.font_regular{font_size: 12.0}
                }
            }
            mod.widgets.IconChevronRight{}
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 7.0 }
    }

    mod.widgets.EmptyRow = View{
        width: Fill height: Fit
        flow: Down spacing: 14
        padding: Inset{left: 24 right: 24 top: 44 bottom: 36}
        align: Align{x: 0.5}
        mod.widgets.Record{width: 100 height: 100}
        empty_label := Label{
            width: Fill padding: 0
            align: Align{x: 0.5}
            text: "Пока пусто"
            draw_text.color: #xc3bfca
            draw_text.text_style: theme.font_regular{font_size: 14.0}
        }
    }

    mod.widgets.LyricsRow = View{
        width: Fill height: Fit flow: Overlay
        padding: Inset{left: 20 right: 20 top: 8 bottom: 8}
        align: Align{x: 0.5 y: 0.5}
        line := Label{
            width: Fill padding: 0
            align: Align{x: 0.5}
            text: ""
            draw_text.color: #x585866
            draw_text.text_style: theme.font_bold{font_size: 17.5}
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 6.0 }
    }
    mod.widgets.LyricRow = mod.widgets.LyricsRow

    mod.widgets.SectionTitle = Label{
        width: Fill padding: Inset{top: 16 bottom: 4} text: ""
        draw_text.color: #xf7f7f8 draw_text.text_style: theme.font_bold{font_size: 18.5}
    }
    mod.widgets.Note = Label{
        width: Fill padding: 0 text: ""
        draw_text.color: #xa0a0a6 draw_text.text_style: theme.font_regular{font_size: 12.0}
    }

    mod.widgets.Preference = View{
        width: Fill height: 56 flow: Overlay cursor: MouseCursor.Hand
        row := View{
            width: Fill height: Fill flow: Right align: Align{y: 0.5} spacing: 8
            name := Label{
                width: Fill padding: 0 max_lines: 2 text_overflow: Ellipsis
                text: "" draw_text.color: #xfff8ff draw_text.text_style: theme.font_regular{font_size: 14.0}
            }
            value := Label{
                width: 100 padding: 0 max_lines: 2 text_overflow: Ellipsis align: Align{x: 1.0}
                text: "" draw_text.color: #xc3bfca draw_text.text_style: theme.font_bold{font_size: 12.5}
            }
            disclosure := View{ width: Fit height: Fit mod.widgets.IconChevronRight{} }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 6.0 }
    }

    mod.widgets.ChoicePreference = mod.widgets.Preference{}
    mod.widgets.ActionPreference = mod.widgets.Preference{
        row.disclosure.visible: false
    }
    mod.widgets.TogglePreference = mod.widgets.Preference{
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
    mod.widgets.DjSwitchRow = mod.widgets.TogglePreference{}

    mod.widgets.SettingsGroup = RoundedView{
        width: Fill height: Fit flow: Down spacing: 0
        padding: Inset{left: 14 right: 12 top: 3 bottom: 3}
        draw_bg.color: #x1d1922
        draw_bg.border_radius: 7.0
        draw_bg.border_size: 1.0
        draw_bg.border_color: #x2d2834
    }
    mod.widgets.SettingsHeading = Label{
        width: Fill padding: Inset{left: 6 top: 14 bottom: 3} text: ""
        draw_text.color: #xffdb94 draw_text.text_style: theme.font_bold{font_size: 13.0}
    }

    mod.widgets.Band = View{
        width: Fill height: 80 flow: Down spacing: 0
        head := View{
            width: Fill height: 28 flow: Right align: Align{y: 0.5}
            padding: Inset{left: 10 right: 10}
            freq := Label{ width: Fill padding: 0 text: "" draw_text.color: #xf7eefb draw_text.text_style: theme.font_bold{font_size: 13.0} }
            db := Label{ width: Fit padding: 0 text: "0" draw_text.color: #xffdd95 draw_text.text_style: theme.font_bold{font_size: 13.0} }
        }
        controls := View{
            width: Fill height: 48 flow: Right align: Align{y: 0.5}
            less := View{
                flow: Overlay align: Center width: 48 height: 48
                RoundedView{
                    width: 36 height: 36 align: Center
                    draw_bg.color: #x302a39 draw_bg.border_radius: 9.0
                    draw_bg.border_size: 1.0 draw_bg.border_color: #x463e52
                    Label{padding: 0 text: "−" draw_text.color: #xfff8ff draw_text.text_style: theme.font_bold{font_size: 16.0}}
                }
                press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 9.0 a11y_name: "Уменьшить на 0,5 дБ" }
            }
            slider := mod.widgets.EqFader{}
            more := View{
                flow: Overlay align: Center width: 48 height: 48
                RoundedView{
                    width: 36 height: 36 align: Center
                    draw_bg.color: #x302a39 draw_bg.border_radius: 9.0
                    draw_bg.border_size: 1.0 draw_bg.border_color: #x463e52
                    Label{padding: 0 text: "+" draw_text.color: #xfff8ff draw_text.text_style: theme.font_bold{font_size: 16.0}}
                }
                press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 9.0 a11y_name: "Увеличить на 0,5 дБ" }
            }
        }
    }

    mod.widgets.NavMarker = RoundedView{
        width: 54 height: 30 align: Center
        draw_bg.color: #x00000000 draw_bg.border_radius: 8.0
    }
    mod.widgets.NavState = View{
        width: Fill height: 58 flow: Down spacing: 4 align: Center
    }
    mod.widgets.NavCaption = Label{
        width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
        align: Align{x: 0.5}
        text: "" draw_text.color: #xc3bfca
        draw_text.text_style: theme.font_bold{font_size: 10.5}
    }
    mod.widgets.TabItem = View{
        width: Fill height: 64
        flow: Overlay
        align: Center
        show_bg: true
        cursor: MouseCursor.Hand
        draw_bg.color: #x00000000
    }

    mod.widgets.ScreenBar = View{
        width: Fill height: 64 flow: Right spacing: 4
        align: Align{y: 0.5}
        padding: Inset{left: 6 right: 8}
    }
    mod.widgets.HeaderIcon = View{
        width: 48 height: 48 flow: Overlay align: Center cursor: MouseCursor.Hand
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 }
    }
    mod.widgets.ScreenTitle = Label{
        width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
        text: "" draw_text.color: #xfff8ff
        draw_text.text_style: theme.font_regular{font_size: 21.0}
    }
    mod.widgets.ScreenKicker = Label{
        width: Fit padding: 0 max_lines: 1 text_overflow: Ellipsis
        text: "" draw_text.color: #xfff8ff
        draw_text.text_style: theme.font_bold{font_size: 15.0}
    }

    mod.widgets.ChoiceButton = RoundedView{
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
                draw_text.text_style: theme.font_bold{font_size: 13.0}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 6.0 }
    }

    mod.widgets.ShadeOption = View{
        width: Fill height: 54 flow: Overlay
        select := mod.widgets.ChoiceButton{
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

    mod.widgets.MiniCard = View{
        width: Fill height: Fill
        flow: Right spacing: 8
        align: Align{y: 0.5}
        cover_wrap := RoundedView{
            width: 42 height: 42 flow: Overlay align: Center padding: 1
            draw_bg.color: #x20202a
            draw_bg.border_radius: 4.0
            draw_bg.border_size: 1.0
            draw_bg.border_color: #x30303c
            placeholder := View{
                visible: true width: Fit height: Fit
                mod.widgets.Record{ width: 26 height: 26 }
            }
            mini_cover := Image{
                visible: false
                width: Fill height: Fill
                fit: ImageFit.CropToFill
                draw_bg.border_radius: 3.5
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
                draw_text.text_style: theme.font_bold{font_size: 12.5}
            }
            mini_artist := Label{
                width: Fill padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #x8e8e9a
                draw_text.text_style: theme.font_regular{font_size: 11.5}
            }
        }
    }

    mod.widgets.ArtCardBase = #(ArtCard::register_widget(vm))
    mod.widgets.ArtCard = set_type_default() do mod.widgets.ArtCardBase{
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
                        let angle = atan2(p.y, p.x)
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

    mod.widgets.CaptionCard = View{
        width: Fill height: Fit
        flow: Down spacing: 4
        np_title := Label{
            width: Fill padding: 0
            max_lines: 2 text_overflow: Ellipsis
            text: ""
            draw_text.color: #xffffff
            draw_text.text_style: theme.font_bold{font_size: 18.0}
        }
        np_artist := Label{
            width: Fill padding: 0
            max_lines: 1 text_overflow: Ellipsis
            text: ""
            draw_text.color: #xccc1d0
            draw_text.text_style: theme.font_regular{font_size: 14.5}
        }
    }
}

#[derive(Script, ScriptHook)]
#[repr(C)]
pub struct DrawMiniProgressBar {
    #[deref]
    draw_super: DrawQuad,
    #[live]
    progress: f32,
    #[live]
    accent: Vec4f,
    #[live]
    track_bg: Vec4f,
}

#[derive(Script, ScriptHook, Widget)]
pub struct MiniProgressBar {
    #[uid]
    uid: WidgetUid,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[redraw]
    #[live]
    draw_bg: DrawMiniProgressBar,
    #[rust]
    area: Area,
}

impl Widget for MiniProgressBar {
    fn handle_event(&mut self, _cx: &mut Cx, _event: &Event, _scope: &mut Scope) {}

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        {
            let snap = render_snapshot().read();
            self.draw_bg.progress = snap.progress_frac;
            self.draw_bg.accent = snap.palette.accent_primary;
            self.draw_bg.track_bg = Vec4f {
                w: 0.35,
                ..snap.palette.border_subtle
            };
        }
        cx.begin_turtle(walk, self.layout);
        let rect = cx.turtle().rect();
        if rect.size.x > 0.0 && rect.size.y > 0.0 {
            self.draw_bg.draw_abs(cx, rect);
        }
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

#[derive(Script, ScriptHook, Widget)]
pub struct ArtCard {
    #[deref]
    view: View,
}

impl Widget for ArtCard {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let rect = cx.peek_walk_turtle(walk);
        let side = if rect.size.x.is_finite() && rect.size.y.is_finite() {
            rect.size.x.min(rect.size.y).max(0.0)
        } else {
            0.0
        };
        if side > 0.0 {
            let mut square_walk = walk;
            square_walk.width = Size::Fixed(side);
            square_walk.height = Size::Fixed(side);
            self.view.draw_walk(cx, scope, square_walk)
        } else {
            self.view.draw_walk(cx, scope, walk)
        }
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }
}
