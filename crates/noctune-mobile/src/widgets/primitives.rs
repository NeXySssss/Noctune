//! Reusable Monolith Makepad DSL primitives, buttons, cards, rows, progress hairline, PlayerRail, and vector icons.

#[path = "classic/primitives.rs"]
pub(crate) mod classic;

use crate::runtime;
use crate::state::render_snapshot;
use crate::theme::{srgba, ThemePalette};
use crate::widgets::touch_pad::{tapped, TouchPad};
use makepad_widgets::makepad_draw::svg::{
    parse_path_data, LineCap, LineJoin, SvgDocument, SvgNode, SvgPaint, SvgPath, SvgStyle,
    Transform2d, ViewBox,
};
use makepad_widgets::makepad_draw::vector::VectorPath;
use makepad_widgets::makepad_draw::DrawSvg;
use makepad_widgets::vector::VectorPathShape;
use makepad_widgets::*;
use noctune_audio::DjTransitionStyle;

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

/// Apply a crisp hairline-bordered rounded card surface in `LiquidGlass` (`palette.is_liquid_glass`),
/// while keeping `Monolith`'s flat borderless style untouched when `!palette.is_liquid_glass`.
pub fn tint_card_surface(
    cx: &mut Cx,
    mut widget: WidgetRef,
    palette: &ThemePalette,
    mono_bg: Vec4f,
    mono_border: Vec4f,
    mono_border_size: f32,
    lg_radius: f32,
) {
    if palette.is_liquid_glass {
        let border = srgba(0xffffff, 0.10);
        script_apply_eval!(cx, widget, {
            draw_bg +: {
                color: #(palette.bg_card)
                border_size: 1.0
                border_color: #(border)
                border_radius: #(lg_radius)
            }
        });
    } else {
        script_apply_eval!(cx, widget, {
            draw_bg +: {
                color: #(mono_bg)
                border_size: #(mono_border_size)
                border_color: #(mono_border)
            }
        });
    }
}

/// Apply `SegBtn` / `SegChip` palette: Monolith keeps flat underlined hairlines; `LiquidGlass`
/// elevates the active tab into an accent-tinted rounded capsule pill.
pub fn apply_seg_palette(cx: &mut Cx, seg: WidgetRef, palette: &ThemePalette) {
    if palette.is_liquid_glass {
        let glass = palette.glass_palette();
        let active_border = srgba(palette.accent_hex, 0.45);
        let mut idle = seg.widget(cx, ids!(idle));
        script_apply_eval!(cx, idle, {
            draw_bg +: {
                color: #(Vec4f::default())
                border_size: 0.0
                border_color: #(Vec4f::default())
            }
        });
        seg.label(cx, ids!(idle.lbl))
            .set_text_color(cx, palette.text_secondary);
        tint(cx, seg.widget(cx, ids!(idle.base_wrap.base_line)), Vec4f::default());

        let mut active = seg.widget(cx, ids!(active));
        if let Some(mut v) = active.as_view().borrow_mut() {
            v.walk.height = Size::Fixed(34.0);
            v.walk.margin.top = 0.0;
            v.walk.margin.bottom = 0.0;
        }
        script_apply_eval!(cx, active, {
            draw_bg +: {
                color: #(glass.liquid_glass_capsule_active_bg)
                border_radius: 10.0
                border_size: 1.0
                border_color: #(active_border)
            }
        });
        seg.label(cx, ids!(active.lbl))
            .set_text_color(cx, palette.ivory);
        tint(cx, seg.widget(cx, ids!(active.base_wrap.base_line)), Vec4f::default());
        seg.view(cx, ids!(active.indicator_wrap))
            .set_visible(cx, false);
    } else {
        let mut idle = seg.widget(cx, ids!(idle));
        script_apply_eval!(cx, idle, {
            draw_bg +: {
                color: #(Vec4f::default())
                border_size: 0.0
                border_color: #(Vec4f::default())
            }
        });
        seg.label(cx, ids!(idle.lbl))
            .set_text_color(cx, palette.text_muted);
        tint(cx, seg.widget(cx, ids!(idle.base_wrap.base_line)), palette.hairline);

        let mut active = seg.widget(cx, ids!(active));
        if let Some(mut v) = active.as_view().borrow_mut() {
            v.walk.height = if matches!(v.walk.width, Size::Fit { .. }) {
                Size::Fixed(48.0)
            } else {
                Size::fill()
            };
            v.walk.margin.top = 0.0;
            v.walk.margin.bottom = 0.0;
        }
        script_apply_eval!(cx, active, {
            draw_bg +: {
                color: #(Vec4f::default())
                border_radius: 0.0
                border_size: 0.0
                border_color: #(Vec4f::default())
            }
        });
        seg.label(cx, ids!(active.lbl))
            .set_text_color(cx, palette.ivory);
        tint(cx, seg.widget(cx, ids!(active.base_wrap.base_line)), palette.hairline);
        seg.view(cx, ids!(active.indicator_wrap))
            .set_visible(cx, true);
        tint(
            cx,
            seg.widget(cx, ids!(active.indicator_wrap.indicator)),
            palette.accent_primary,
        );
    }
}

/// Set an explicit GPU tint color on a [`TintVector`] widget (overriding `Path` fill/stroke
/// directly through `DrawSvg::color` with zero shader recompilation).
pub fn set_vector_tint(cx: &mut Cx, widget: WidgetRef, color: Vec4f) {
    if let Some(mut v) = widget.borrow_mut::<TintVector>() {
        v.set_tint(cx, color);
    }
}

pub fn set_seg_active(ui: &WidgetRef, cx: &mut Cx, id: &[LiveId], active: bool) {
    let seg = ui.view(cx, id);
    seg.view(cx, ids!(idle)).set_visible(cx, !active);
    seg.view(cx, ids!(active)).set_visible(cx, active);
    if let Some(mut pad) = seg.widget(cx, ids!(press_pad)).borrow_mut::<TouchPad>() {
        pad.set_selected_state(active);
    }
}

pub fn set_tab_visual(ui: &WidgetRef, cx: &mut Cx, id: &[LiveId], active: bool) {
    let tab = ui.view(cx, id);
    tab.view(cx, ids!(idle)).set_visible(cx, !active);
    tab.view(cx, ids!(selected)).set_visible(cx, active);
    if let Some(mut pad) = tab.widget(cx, ids!(press_pad)).borrow_mut::<TouchPad>() {
        pad.set_selected_state(active);
    }
}

pub fn set_switch_visual(ui: &WidgetRef, cx: &mut Cx, id: &[LiveId], enabled: bool) {
    let control = ui.widget(cx, id);
    control.view(cx, ids!(switch_off)).set_visible(cx, !enabled);
    control.view(cx, ids!(switch_on)).set_visible(cx, enabled);
    if let Some(mut pad) = control.widget(cx, ids!(press_pad)).borrow_mut::<TouchPad>() {
        pad.set_switch_state(enabled);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerRailTarget {
    Player,
    Lyrics,
    Queue,
    Dj,
    Equalizer,
}

pub const PLAYER_RAIL_ITEMS: [(&[LiveId], PlayerRailTarget); 5] = [
    (ids!(rail_player), PlayerRailTarget::Player),
    (ids!(rail_lyrics), PlayerRailTarget::Lyrics),
    (ids!(rail_queue), PlayerRailTarget::Queue),
    (ids!(rail_dj), PlayerRailTarget::Dj),
    (ids!(rail_eq), PlayerRailTarget::Equalizer),
];

pub fn set_player_rail_active(
    ui: &WidgetRef,
    cx: &mut Cx,
    rail_id: &[LiveId],
    active: PlayerRailTarget,
) {
    let rail = ui.widget(cx, rail_id);
    for (item_id, target) in PLAYER_RAIL_ITEMS {
        set_tab_visual(&rail, cx, item_id, target == active);
    }
}

pub fn apply_player_rail_palette(
    ui: &WidgetRef,
    cx: &mut Cx,
    rail_id: &[LiveId],
    palette: &ThemePalette,
) {
    let rail = ui.widget(cx, rail_id);
    if let Some(mut pane) = rail.borrow_mut::<crate::widgets::NoctuneGlassPane>() {
        let glass = palette.glass_palette();
        pane.apply_glass_palette(cx, &glass, crate::widgets::GlassMaterialRole::Regular);
        drop(pane);
        for (item_id, _) in PLAYER_RAIL_ITEMS {
            let item = rail.widget(cx, item_id);
            tint_with_border(
                cx,
                item.widget(cx, ids!(selected.pill)),
                glass.active_pill_bg,
                glass.active_pill_border,
            );
            item.label(cx, ids!(selected.pill.caption))
                .set_text_color(cx, palette.text_primary);
            item.label(cx, ids!(idle.caption))
                .set_text_color(cx, glass.inactive_caption);
        }
        return;
    }
    tint(cx, rail.clone(), palette.bg_outer);
    tint(cx, rail.widget(cx, ids!(rail_hairline)), palette.hairline);
    for (item_id, _) in PLAYER_RAIL_ITEMS {
        let item = rail.widget(cx, item_id);
        item.label(cx, ids!(idle.caption))
            .set_text_color(cx, palette.text_muted);
        item.label(cx, ids!(selected.caption))
            .set_text_color(cx, palette.ivory);
        tint(cx, item.widget(cx, ids!(selected.dot)), palette.accent_primary);
    }
}

pub fn handle_player_rail_actions(
    ui: &WidgetRef,
    cx: &mut Cx,
    rail_id: &[LiveId],
    actions: &Actions,
) -> Option<PlayerRailTarget> {
    let rail = ui.widget(cx, rail_id);
    for (item_id, target) in PLAYER_RAIL_ITEMS {
        if tapped(rail.widget(cx, item_id), actions, cx) {
            return Some(target);
        }
    }
    None
}

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // ===== MINI-PLAYER 2dp TOP HAIRLINE PROGRESS BAR =====
    set_type_default() do #(DrawMiniProgressBar::script_shader(vm)){
        ..mod.draw.DrawQuad
        progress: 0.0
        accent: #xff6b2c
        track_bg: #xffffff1c
        pixel: fn() {
            let sdf = Sdf2d.viewport(self.pos * self.rect_size)
            let w = self.rect_size.x
            let h = self.rect_size.y
            if h > 8.0 {
                let px = self.pos * self.rect_size
                let half = self.rect_size * 0.5
                let radius = min(24.0, min(half.x, half.y))
                let q = abs(px - half) - half + vec2(radius, radius)
                let edge = length(max(q, vec2(0.0, 0.0)))
                let mask = 1.0 - smoothstep(radius - 1.5, radius - 0.5, edge)
                let p = clamp(self.progress, 0.0, 1.0)
                let fill = clamp(p * w - px.x + 0.5, 0.0, 1.0)
                let alpha = fill * mask * 0.22
                return vec4(self.accent.rgb * alpha, alpha)
            }
            let bar_h = min(2.0, h)
            let inset = 0.0
            let bar_w = max(w - inset * 2.0, 1.0)
            let y = 0.0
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

    // ===== DJ CURVE PREVIEW & ENERGY ARC VISUALIZERS =====
    set_type_default() do #(DrawDjCurve::script_shader(vm)){
        ..mod.draw.DrawQuad
        amber: #xff6b2c
        mint: #x38d9a9
        line: #xffffff0f
        style_mode: 0.0
        pixel: fn() {
            let u = clamp(self.pos.x, 0.0, 1.0)
            let v = clamp(self.pos.y, 0.0, 1.0)
            let h = max(self.rect_size.y, 1.0)

            // Smooth fade-out (amber: top-left -> bottom-right) and fade-in (mint: bottom-left -> top-right)
            let s_out = u * u * (3.0 - 2.0 * u)
            let u_safe = max(u, 1e-5)
            let qp = clamp((u - 0.25) / 0.50, 0.0, 1.0)
            let s_phrase = qp * qp * (3.0 - 2.0 * qp)
            let curve_out = if self.style_mode > 3.5 {
                // RollDrop: quick late drop
                let q = clamp((u - 0.35) / 0.50, 0.0, 1.0)
                0.08 + 0.84 * (q * q * (3.0 - 2.0 * q))
            } else if self.style_mode > 2.5 {
                // FilterSweep: gradual early roll-off into steeper low-pass cut
                0.08 + 0.84 * pow(u_safe, 1.65)
            } else if self.style_mode > 1.5 {
                // EchoDrop: gentle early decay with long tail
                0.08 + 0.84 * pow(u_safe, 0.65)
            } else if self.style_mode > 0.5 {
                // ClubPhrase: tight phrase-aligned swap
                0.08 + 0.84 * s_phrase
            } else {
                // Auto: balanced smooth crossfade
                0.08 + 0.84 * s_out
            }
            let curve_in = if self.style_mode > 3.5 {
                let q = clamp((u - 0.25) / 0.50, 0.0, 1.0)
                0.92 - 0.84 * (q * q * (3.0 - 2.0 * q))
            } else if self.style_mode > 2.5 {
                // FilterSweep: early sweeping rise
                0.92 - 0.84 * pow(u_safe, 0.60)
            } else if self.style_mode > 0.5 && self.style_mode <= 1.5 {
                // ClubPhrase: tight phrase-aligned swap
                0.92 - 0.84 * s_phrase
            } else {
                0.92 - 0.84 * s_out
            }

            let px_v = v * h
            let out_dist = abs(px_v - curve_out * h)
            let in_dist = abs(px_v - curve_in * h)
            let base_dist = abs(px_v - h * 0.5)

            let a_base = clamp((1.0 - smoothstep(0.4, 1.2, base_dist)) * self.line.w, 0.0, 1.0)
            let a_out = clamp(1.0 - smoothstep(0.8, 2.2, out_dist), 0.0, 1.0)
            let a_in = clamp(1.0 - smoothstep(0.8, 2.2, in_dist), 0.0, 1.0)

            let c0 = self.line.rgb * a_base
            let c1 = self.amber.rgb * a_out + c0 * (1.0 - a_out)
            let alpha1 = a_out + a_base * (1.0 - a_out)
            let col = c1 * (1.0 - a_in) + self.mint.rgb * a_in
            let alpha = clamp(a_in + alpha1 * (1.0 - a_in), 0.0, 1.0)
            return vec4(min(col, vec3(alpha)), alpha)
        }
    }

    mod.widgets.DjCurveCanvasBase = #(DjCurveCanvas::register_widget(vm))
    mod.widgets.DjCurveCanvas = set_type_default() do mod.widgets.DjCurveCanvasBase{
        width: Fill
        height: 38
    }

    mod.widgets.DjCurveView = RoundedView{
        width: Fill height: 98
        padding: Inset{left: 16 right: 16 top: 10 bottom: 10}
        flow: Down spacing: 4
        draw_bg.color: #x111114
        draw_bg.border_radius: 7.0
        draw_bg.border_size: 0.0
        top_labels := View{
            width: Fill height: Fit flow: Right align: Align{y: 0.5}
            outgoing_lbl := Label{
                width: Fill padding: 0 text: "ТЕКУЩИЙ"
                draw_text.color: #xff6b2c
                draw_text.text_style: theme.font_code{font_size: 8.25}
            }
            incoming_lbl := Label{
                width: Fit padding: 0 text: "СЛЕДУЮЩИЙ"
                draw_text.color: #x38d9a9
                draw_text.text_style: theme.font_code{font_size: 8.25}
            }
        }
        curve := mod.widgets.DjCurveCanvas{ width: Fill height: Fill }
        summary := Label{
            width: Fill padding: 0 text: "АВТО · 8 С · В СЕРЕДИНЕ"
            draw_text.color: #x9c9891
            draw_text.text_style: theme.font_code{font_size: 8.25}
        }
    }

    set_type_default() do #(DrawEnergyBar::script_shader(vm)){
        ..mod.draw.DrawQuad
        color: #xffffff24
        pixel: fn() {
            let sdf = Sdf2d.viewport(self.pos * self.rect_size)
            sdf.box(0.0, 0.0, self.rect_size.x, self.rect_size.y, 1.0)
            sdf.fill(self.color)
            return sdf.result
        }
    }

    mod.widgets.EnergyArcVizBase = #(EnergyArcViz::register_widget(vm))
    mod.widgets.EnergyArcViz = set_type_default() do mod.widgets.EnergyArcVizBase{
        width: Fill
        height: 28
    }

    // ===== DYNAMIC ACCENT / TINTABLE VECTOR & MOTIF WIDGETS =====
    mod.widgets.TintVectorBase = #(TintVector::register_widget(vm))
    mod.widgets.TintVector = set_type_default() do mod.widgets.TintVectorBase{
        width: Fit
        height: Fit
        tint: vec4(-1.0, -1.0, -1.0, -1.0)
        draw_svg +: {}
    }

    mod.widgets.AccentVectorBase = #(AccentVector::register_widget(vm))
    mod.widgets.AccentVector = set_type_default() do mod.widgets.AccentVectorBase{
        width: Fit
        height: Fit
        draw_svg +: {}
    }

    set_type_default() do #(DrawVinylRecord::script_shader(vm)){
        ..mod.draw.DrawQuad
        accent: #xff6b2c
        bg: #x08080a
        pixel: fn() {
            let p = (self.pos - vec2(0.5, 0.5)) * 2.0
            let r = length(p)
            let px = 2.0 / max(min(self.rect_size.x, self.rect_size.y), 1.0)
            let outer = 1.0 - smoothstep(0.96 - px, 0.99, r)
            let rim = (1.0 - smoothstep(0.0, px * 1.4, abs(r - 0.95))) * 0.14
            let groove1 = (1.0 - smoothstep(0.0, px * 1.3, abs(r - 0.72))) * 0.08
            let groove2 = (1.0 - smoothstep(0.0, px * 1.3, abs(r - 0.56))) * 0.06
            let vinyl_col = vec3(0.075, 0.075, 0.090) + vec3(rim + groove1 + groove2)
            let label_mask = 1.0 - smoothstep(0.33 - px, 0.33 + px, r)
            let hole_mask = 1.0 - smoothstep(0.085 - px, 0.085 + px, r)
            let col = mix(vinyl_col, self.accent.rgb, label_mask)
            let final_col = mix(col, self.bg.rgb, hole_mask)
            return vec4(final_col * outer, outer)
        }
    }
    mod.widgets.VinylRecordBase = #(VinylRecord::register_widget(vm))
    mod.widgets.VinylRecord = set_type_default() do mod.widgets.VinylRecordBase{
        width: 44
        height: 44
    }

    set_type_default() do #(DrawArtVinyl::script_shader(vm)){
        ..mod.draw.DrawQuad
        accent: #xff6b2c
        bg: #x08080a
        pixel: fn() {
            let p = (self.pos - vec2(0.5, 0.5)) * self.rect_size / max(min(self.rect_size.x, self.rect_size.y), 1.0)
            let r = length(p)
            let px_safe = if r < 1e-5 { 1.0 } else { p.x }
            let py_safe = if r < 1e-5 { 0.0 } else { p.y }
            let angle = atan2(py_safe, px_safe)
            let edge = 0.445 + 0.018 * cos(12.0 * angle)
            let vinyl = vec3(0.067, 0.067, 0.078)
            let grooves = (0.5 + 0.5 * cos(r * 240.0)) * 0.032
            let disc = vinyl + vec3(grooves) * (1.0 - smoothstep(0.38, 0.39, r))
            let label = mix(self.accent.rgb, disc, smoothstep(0.141, 0.147, r))
            let alpha = 1.0 - smoothstep(edge, edge + 0.006, r)
            return vec4(mix(self.bg.rgb, label, smoothstep(0.023, 0.029, r)) * alpha, alpha)
        }
    }
    mod.widgets.ArtVinylBase = #(ArtVinyl::register_widget(vm))
    mod.widgets.ArtVinyl = set_type_default() do mod.widgets.ArtVinylBase{
        width: Fill
        height: Fill
    }

    set_type_default() do #(DrawHorizonMotif::script_shader(vm)){
        ..mod.draw.DrawQuad
        accent: #xff6b2c
        sky: #x18181c
        hill_far: #x9c9891
        hill_near: #x111114
        pixel: fn() {
            let sdf = Sdf2d.viewport(self.pos * self.rect_size)
            let r = min(self.rect_size.x, self.rect_size.y) * 0.11
            sdf.box(0.0, 0.0, self.rect_size.x, self.rect_size.y, r)
            let uv = self.pos
            let px = 1.0 / max(min(self.rect_size.x, self.rect_size.y), 1.0)
            let sun_d = length(uv - vec2(0.58, 0.38))
            let sun = 1.0 - smoothstep(0.25 - px, 0.25 + px, sun_d)
            let y_far = 0.48 + 0.16 * sin((uv.x - 0.15) * 3.14159)
            let far_m = smoothstep(y_far - px, y_far + px, uv.y)
            let y_near = 0.72 - 0.20 * sin(uv.x * 2.4)
            let near_m = smoothstep(y_near - px, y_near + px, uv.y)
            let c0 = mix(self.sky.rgb, self.accent.rgb, sun)
            let c1 = mix(c0, self.hill_far.rgb, far_m)
            let c2 = mix(c1, self.hill_near.rgb, near_m)
            sdf.fill(vec4(c2, 1.0))
            return sdf.result
        }
    }
    mod.widgets.HorizonMotifBase = #(HorizonMotif::register_widget(vm))
    mod.widgets.HorizonMotif = set_type_default() do mod.widgets.HorizonMotifBase{
        width: 44
        height: 44
    }

    // ===== CRISP MINIMALIST VECTOR ICONS (ZERO EMOJI / ZERO TOFU) =====
    mod.widgets.IconPlayDark = mod.widgets.TintVector{
        width: 22 height: 22 viewbox: vec4(0 0 24 24)
        Path{d: "M7.5 4.8L19.5 12L7.5 19.2Z" fill: #x08080a stroke: false}
    }
    mod.widgets.IconPauseDark = mod.widgets.TintVector{
        width: 22 height: 22 viewbox: vec4(0 0 24 24)
        Path{d: "M6.5 5h4v14h-4zM13.5 5h4v14h-4z" fill: #x08080a stroke: false}
    }
    mod.widgets.IconPlayWhite = mod.widgets.TintVector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M7.5 4.8L19.5 12L7.5 19.2Z" fill: #xf3efe8 stroke: false}
    }
    mod.widgets.IconPauseWhite = mod.widgets.TintVector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M6.5 5h4v14h-4zM13.5 5h4v14h-4z" fill: #xf3efe8 stroke: false}
    }
    mod.widgets.IconPlay = mod.widgets.IconPlayWhite
    mod.widgets.IconPause = mod.widgets.IconPauseWhite
    mod.widgets.IconPlayBig = mod.widgets.TintVector{
        width: 24 height: 24 viewbox: vec4(0 0 24 24)
        Path{d: "M7.5 4.5L19.8 12L7.5 19.5Z" fill: #xf3efe8 stroke: false}
    }
    mod.widgets.IconEqGold = mod.widgets.AccentVector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{d: "M4 13h3v7H4zM10.5 5h3v15h-3zM17 9h3v11h-3z" fill: #xff6b2c stroke: false}
    }
    mod.widgets.IconNext = mod.widgets.TintVector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{d: "M5 5.5L14.5 12L5 18.5ZM16.5 5.5h2.4v13h-2.4z" fill: #xf3efe8 stroke: false}
    }
    mod.widgets.IconPrev = mod.widgets.TintVector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{d: "M19 5.5L9.5 12L19 18.5ZM5.1 5.5h2.4v13H5.1z" fill: #xf3efe8 stroke: false}
    }
    mod.widgets.IconHeartOutline = mod.widgets.TintVector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{
            d: "M12 20.4l-1.45-1.32C5.4 14.36 2 11.28 2 7.5 2 4.42 4.42 2 7.5 2c1.74 0 3.41.81 4.5 2.09C13.09 2.81 14.76 2 16.5 2 19.58 2 22 4.42 22 7.5c0 3.78-3.4 6.86-8.55 11.54L12 20.4z"
            fill: false stroke: #x8a8680 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.IconHeartFilled = mod.widgets.AccentVector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{
            d: "M12 20.4l-1.45-1.32C5.4 14.36 2 11.28 2 7.5 2 4.42 4.42 2 7.5 2c1.74 0 3.41.81 4.5 2.09C13.09 2.81 14.76 2 16.5 2 19.58 2 22 4.42 22 7.5c0 3.78-3.4 6.86-8.55 11.54L12 20.4z"
            fill: #xff6b2c stroke: false
        }
    }
    mod.widgets.IconHeart = mod.widgets.IconHeartOutline

    mod.widgets.IconFolder = mod.widgets.AccentVector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{
            d: "M3 6a2 2 0 0 1 2-2h4.5l2 2.2H19a2 2 0 0 1 2 2V18a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6z"
            fill: false stroke: #xff6b2c stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }

    mod.widgets.IconStats = mod.widgets.AccentVector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{ d: "M4 20V13M10 20V5M16 20V9M21 20V15" fill: false stroke: #xff6b2c stroke_width: 2.3 stroke_linecap: "round" }
    }
    mod.widgets.IconStatsOn = mod.widgets.IconStats
    mod.widgets.IconStatsOff = mod.widgets.TintVector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{ d: "M4 20V13M10 20V5M16 20V9M21 20V15" fill: false stroke: #x8a8680 stroke_width: 2.3 stroke_linecap: "round" }
    }

    mod.widgets.IconSpark = mod.widgets.TintVector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{ d: "M12 2.5L14.3 9.7L21.5 12L14.3 14.3L12 21.5L9.7 14.3L2.5 12L9.7 9.7Z" fill: #xf3efe8 stroke: false }
    }
    mod.widgets.IconSparkDark = mod.widgets.TintVector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{ d: "M12 2.5L14.3 9.7L21.5 12L14.3 14.3L12 21.5L9.7 14.3L2.5 12L9.7 9.7Z" fill: #x08080a stroke: false }
    }
    mod.widgets.IconSparkAmber = mod.widgets.AccentVector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{ d: "M12 2.5L14.3 9.7L21.5 12L14.3 14.3L12 21.5L9.7 14.3L2.5 12L9.7 9.7Z" fill: #xff6b2c stroke: false }
    }
    mod.widgets.IconSparkle = mod.widgets.IconSparkAmber

    mod.widgets.IconWave = mod.widgets.AccentVector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{ d: "M3 10v4M7.5 6.5v11M12 3.5v17M16.5 7v10M21 10.5v3" fill: false stroke: #xff6b2c stroke_width: 2.2 stroke_linecap: "round" }
    }

    mod.widgets.IconCopy = mod.widgets.AccentVector{
        width: 17 height: 17 viewbox: vec4(0 0 24 24)
        Path{
            d: "M9 9h10a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H9a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2zM5 15H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2v1"
            fill: false stroke: #xff6b2c stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }

    mod.widgets.IconMoon = mod.widgets.TintVector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{
            d: "M20 14.8A8.5 8.5 0 0 1 9.2 4a8.5 8.5 0 1 0 10.8 10.8z"
            fill: false stroke: #x9c9891 stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.IconArtist = mod.widgets.TintVector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{
            d: "M12 4a4 4 0 1 0 0 8a4 4 0 0 0 0-8zM5 20a7 7 0 0 1 14 0"
            fill: false stroke: #x9c9891 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.IconAlbum = mod.widgets.TintVector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{
            d: "M12 3a9 9 0 1 0 0 18a9 9 0 0 0 0-18zM12 9a3 3 0 1 0 0 6a3 3 0 0 0 0-6z"
            fill: false stroke: #x9c9891 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }

    mod.widgets.IconHomeOff = mod.widgets.TintVector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M3 10.5L12 3l9 7.5V20a1 1 0 0 1-1 1h-5.5v-6.5h-5V21H4a1 1 0 0 1-1-1z"
            fill: false stroke: #x8a8680 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.IconHomeOn = mod.widgets.TintVector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M3 10.5L12 3l9 7.5V20a1 1 0 0 1-1 1h-5.5v-6.5h-5V21H4a1 1 0 0 1-1-1z"
            fill: false stroke: #xf3efe8 stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.IconHome = mod.widgets.IconHomeOff

    mod.widgets.IconSearchOff = mod.widgets.TintVector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{
            d: "M11 4a7 7 0 1 0 0 14a7 7 0 0 0 0-14zM20 20l-4.2-4.2"
            fill: false stroke: #x8a8680 stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.IconSearchOn = mod.widgets.AccentVector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{
            d: "M11 4a7 7 0 1 0 0 14a7 7 0 0 0 0-14zM20 20l-4.2-4.2"
            fill: false stroke: #xff6b2c stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.IconSearch = mod.widgets.IconSearchOn

    mod.widgets.IconLibraryOff = mod.widgets.TintVector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M4 6h16M4 12h10M4 18h7M17 11v7.5a2.5 2.5 0 1 1-2-2.45V11h5v-2h-3z"
            fill: false stroke: #x8a8680 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.IconLibraryOn = mod.widgets.TintVector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M4 6h16M4 12h10M4 18h7M17 11v7.5a2.5 2.5 0 1 1-2-2.45V11h5v-2h-3z"
            fill: false stroke: #xf3efe8 stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.IconLibrary = mod.widgets.IconLibraryOff

    mod.widgets.IconJamOn = mod.widgets.TintVector{
        width: 22 height: 22 viewbox: vec4(0 0 24 24)
        Path{ d: "M3 10V14M7.5 6V18M12 3V21M16.5 8V16M21 10V14" fill: false stroke: #xf3efe8 stroke_width: 2.4 stroke_linecap: "round" }
    }
    mod.widgets.IconJamOff = mod.widgets.TintVector{
        width: 22 height: 22 viewbox: vec4(0 0 24 24)
        Path{ d: "M3 10V14M7.5 6V18M12 3V21M16.5 8V16M21 10V14" fill: false stroke: #x8a8680 stroke_width: 2.4 stroke_linecap: "round" }
    }
    mod.widgets.IconJam = mod.widgets.IconJamOff

    mod.widgets.IconDjOff = mod.widgets.TintVector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M12 3a9 9 0 1 0 0 18a9 9 0 0 0 0-18zM12 9a3 3 0 1 0 0 6a3 3 0 0 0 0-6z"
            fill: false stroke: #x8a8680 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.IconDjOn = mod.widgets.TintVector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M12 3a9 9 0 1 0 0 18a9 9 0 0 0 0-18zM12 9a3 3 0 1 0 0 6a3 3 0 0 0 0-6z"
            fill: false stroke: #xf3efe8 stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.IconDjGold = mod.widgets.AccentVector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{
            d: "M12 3a9 9 0 1 0 0 18a9 9 0 0 0 0-18zM12 9a3 3 0 1 0 0 6a3 3 0 0 0 0-6z"
            fill: false stroke: #xff6b2c stroke_width: 1.9 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.IconSlidersOff = mod.widgets.TintVector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{
            d: "M4 6h16M4 12h16M4 18h16M9 4v4M15 10v4M11 16v4"
            fill: false stroke: #x9c9891 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.IconSlidersOn = mod.widgets.TintVector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{
            d: "M4 6h16M4 12h16M4 18h16M9 4v4M15 10v4M11 16v4"
            fill: false stroke: #x38d9a9 stroke_width: 1.9 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.IconSettings = mod.widgets.IconSlidersOff

    mod.widgets.IconChevronRight = mod.widgets.TintVector{
        width: 15 height: 15 viewbox: vec4(0 0 24 24)
        Path{d: "M9 6l6 6l-6 6" fill: false stroke: #x8a8680 stroke_width: 1.9 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconChevronRightAmber = mod.widgets.AccentVector{
        width: 15 height: 15 viewbox: vec4(0 0 24 24)
        Path{d: "M9 6l6 6l-6 6" fill: false stroke: #xff6b2c stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconChevronDown = mod.widgets.TintVector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{d: "M6 9l6 6l6-6" fill: false stroke: #x9c9891 stroke_width: 1.9 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconLyricsOff = mod.widgets.TintVector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{d: "M6 4h12a3 3 0 0 1 3 3v8a3 3 0 0 1-3 3h-7l-5 3v-3a3 3 0 0 1-3-3V7a3 3 0 0 1 3-3zM7 9h10M7 13h6" fill: false stroke: #x9c9891 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconLyricsOn = mod.widgets.AccentVector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{d: "M6 4h12a3 3 0 0 1 3 3v8a3 3 0 0 1-3 3h-7l-5 3v-3a3 3 0 0 1-3-3V7a3 3 0 0 1 3-3zM7 9h10M7 13h6" fill: false stroke: #xff6b2c stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconLyrics = mod.widgets.IconLyricsOff

    mod.widgets.IconShuffleOff = mod.widgets.TintVector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{d: "M16 3h5v5M4 20L21 3M21 16v5h-5M15 15l6 6M4 4l5 5" fill: false stroke: #x8a8680 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconShuffleOn = mod.widgets.AccentVector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{d: "M16 3h5v5M4 20L21 3M21 16v5h-5M15 15l6 6M4 4l5 5" fill: false stroke: #xff6b2c stroke_width: 1.9 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconShuffleViolet = mod.widgets.TintVector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{d: "M16 3h5v5M4 20L21 3M21 16v5h-5M15 15l6 6M4 4l5 5" fill: false stroke: #xf3efe8 stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconShuffle = mod.widgets.IconShuffleOff

    mod.widgets.IconRepeatOff = mod.widgets.TintVector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{d: "M17 2l4 4l-4 4M3 11V9a4 4 0 0 1 4-4h14M7 22l-4-4l4-4M21 13v2a4 4 0 0 1-4 4H3" fill: false stroke: #x8a8680 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconRepeatOn = mod.widgets.AccentVector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{d: "M17 2l4 4l-4 4M3 11V9a4 4 0 0 1 4-4h14M7 22l-4-4l4-4M21 13v2a4 4 0 0 1-4 4H3" fill: false stroke: #xff6b2c stroke_width: 1.9 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconRepeat = mod.widgets.IconRepeatOff

    mod.widgets.IconMore = mod.widgets.TintVector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M5 12h0.1M12 12h0.1M19 12h0.1" fill: false stroke: #x8a8680 stroke_width: 2.6 stroke_linecap: "round"}
    }
    mod.widgets.IconMoreDots = mod.widgets.IconMore
    mod.widgets.IconQueue = mod.widgets.TintVector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M4 6h16M4 12h12M4 18h8M18 14v6M15 17h6" fill: false stroke: #x9c9891 stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconPlayNext = mod.widgets.TintVector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M4 6h13M4 12h10M4 18h8M16 14l5 3.5L16 21Z" fill: false stroke: #x9c9891 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconDownload = mod.widgets.TintVector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M12 4v11M7 11l5 5l5-5M5 20h14" fill: false stroke: #x9c9891 stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconDownloadMint = mod.widgets.TintVector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M12 4v11M7 11l5 5l5-5M5 20h14" fill: false stroke: #x38d9a9 stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconBack = mod.widgets.TintVector{
        width: 22 height: 22 viewbox: vec4(0 0 24 24)
        Path{d: "M20 12H4M11 5l-7 7 7 7" fill: false stroke: #xf3efe8 stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconArrowLeft = mod.widgets.IconBack
    mod.widgets.IconArrowRight = mod.widgets.TintVector{
        width: 22 height: 22 viewbox: vec4(0 0 24 24)
        Path{d: "M4 12h16M13 5l7 7-7 7" fill: false stroke: #xf3efe8 stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconArrowUp = mod.widgets.AccentVector{
        width: 16 height: 16 viewbox: vec4(0 0 24 24)
        Path{d: "M12 19V5M6 11l6-6 6 6" fill: false stroke: #xff6b2c stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconClose = mod.widgets.TintVector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M6 6L18 18M6 18L18 6" fill: false stroke: #x9c9891 stroke_width: 1.8 stroke_linecap: "round"}
    }
    mod.widgets.IconCheck = mod.widgets.AccentVector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{d: "M5 12.5l4.5 4.5L19 7.5" fill: false stroke: #xff6b2c stroke_width: 2.2 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconPlus = mod.widgets.TintVector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{d: "M12 5v14M5 12h14" fill: false stroke: #xf3efe8 stroke_width: 2.0 stroke_linecap: "round"}
    }
    mod.widgets.IconTrash = mod.widgets.TintVector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{d: "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13" fill: false stroke: #xf06a6a stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconArtwork = mod.widgets.AccentVector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{d: "M9 17V5l11-2v12M9 17a3 3 0 1 1-3-2a3 3 0 0 1 3 2zM20 15a3 3 0 1 1-3-2a3 3 0 0 1 3 2z" fill: false stroke: #xff6b2c stroke_width: 1.6 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    mod.widgets.IconSpeaker = mod.widgets.TintVector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{
            d: "M6 3h12a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z"
            fill: false stroke: #xf3efe8 stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"
        }
        Path{
            d: "M12 7h0.01M12 11a3.2 3.2 0 1 0 0 6.4a3.2 3.2 0 1 0 0-6.4zM12 14.2h0.01"
            fill: false stroke: #x9c9891 stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    mod.widgets.Record = mod.widgets.VinylRecord
    mod.widgets.IconRecord = mod.widgets.Record
    mod.widgets.Horizon = mod.widgets.HorizonMotif
    mod.widgets.Pulse = Vector{
        width: 44 height: 44 viewbox: vec4(0 0 48 48)
        Path{d: "M10 0H38Q48 0 48 10V38Q48 48 38 48H10Q0 48 0 38V10Q0 0 10 0Z" fill: #x111114 stroke: false}
        Path{d: "M8 22V30M16 14V35M24 7V41M32 17V33M40 20V26" fill: false stroke: #x38d9a9 stroke_width: 5 stroke_linecap: "round"}
    }

    // ===== BUTTONS (MONOLITH PILLS, ZERO HEAVY BORDERS, HALF-RADIUS 12.0 FOR 48dp PILLS) =====
    mod.widgets.IvoryBtn = RoundedView{
        flow: Overlay
        width: Fit height: 48
        padding: 0
        align: Center
        cursor: MouseCursor.Hand
        draw_bg.color: #xf3efe8
        draw_bg.border_radius: 12.0
        draw_bg.border_size: 0.0
        draw_bg.border_color: #x00000000
        content := View{
            width: Fit height: Fill
            padding: Inset{left: 16 right: 16}
            align: Center
            label := Label{
                padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #x08080a
                draw_text.text_style: theme.font_bold{font_size: 11.0}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 12.0 }
    }

    mod.widgets.MatteBtn = RoundedView{
        flow: Overlay
        width: Fit height: 48
        padding: 0
        align: Center
        cursor: MouseCursor.Hand
        draw_bg.color: #x111114
        draw_bg.border_radius: 12.0
        draw_bg.border_size: 0.0
        draw_bg.border_color: #x00000000
        content := View{
            width: Fit height: Fill
            padding: Inset{left: 14 right: 14}
            align: Center
            label := Label{
                padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xf3efe8
                draw_text.text_style: theme.font_bold{font_size: 10.5}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 12.0 }
    }

    mod.widgets.GlassPill = RoundedView{
        flow: Overlay
        width: Fit height: 48
        padding: 0
        align: Center
        cursor: MouseCursor.Hand
        draw_bg.color: #x18181c
        draw_bg.border_radius: 12.0
        draw_bg.border_size: 0.0
        draw_bg.border_color: #x00000000
        content := View{
            width: Fit height: Fill
            padding: Inset{left: 14 right: 14}
            align: Center
            label := Label{
                padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xf3efe8
                draw_text.text_style: theme.font_regular{font_size: 9.5}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 12.0 }
    }

    mod.widgets.SubtleBtn = RoundedView{
        flow: Overlay
        width: Fit height: 48
        padding: 0
        align: Center
        cursor: MouseCursor.Hand
        draw_bg.color: #x18181c
        draw_bg.border_radius: 12.0
        draw_bg.border_size: 0.0
        draw_bg.border_color: #x00000000
        content := View{
            width: Fit height: Fill
            padding: Inset{left: 14 right: 14}
            align: Center
            label := Label{
                padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xf3efe8
                draw_text.text_style: theme.font_bold{font_size: 10.25}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 12.0 }
    }

    mod.widgets.AccentBtn = RoundedView{
        flow: Overlay
        width: Fit height: 48
        padding: 0
        align: Center
        cursor: MouseCursor.Hand
        draw_bg.color: #xf3efe8
        draw_bg.border_radius: 12.0
        draw_bg.border_size: 0.0
        draw_bg.border_color: #x00000000
        content := View{
            width: Fit height: Fill
            padding: Inset{left: 16 right: 16}
            align: Center
            label := Label{
                padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #x08080a
                draw_text.text_style: theme.font_bold{font_size: 11.0}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 12.0 }
    }

    mod.widgets.GoldBtn = RoundedView{
        flow: Overlay
        width: Fit height: 48
        padding: 0
        align: Center
        cursor: MouseCursor.Hand
        draw_bg.color: #x18181c
        draw_bg.border_radius: 12.0
        draw_bg.border_size: 0.0
        draw_bg.border_color: #x00000000
        content := View{
            width: Fit height: Fill
            padding: Inset{left: 14 right: 14}
            align: Center
            label := Label{
                padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xff6b2c
                draw_text.text_style: theme.font_bold{font_size: 10.25}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 12.0 }
    }

    mod.widgets.VioletBtn = RoundedView{
        flow: Overlay
        width: Fit height: 48
        padding: 0
        align: Center
        cursor: MouseCursor.Hand
        draw_bg.color: #x111114
        draw_bg.border_radius: 12.0
        draw_bg.border_size: 0.0
        draw_bg.border_color: #x00000000
        content := View{
            width: Fit height: Fill
            padding: Inset{left: 14 right: 14}
            align: Center
            label := Label{
                padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xf3efe8
                draw_text.text_style: theme.font_bold{font_size: 10.25}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 12.0 }
    }

    mod.widgets.DestructiveBtn = RoundedView{
        flow: Overlay
        width: Fit height: 48
        padding: 0
        align: Center
        cursor: MouseCursor.Hand
        draw_bg.color: #x291619
        draw_bg.border_radius: 12.0
        draw_bg.border_size: 0.0
        draw_bg.border_color: #x00000000
        content := View{
            width: Fit height: Fill
            padding: Inset{left: 14 right: 14}
            align: Center
            label := Label{
                padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xf06a6a
                draw_text.text_style: theme.font_bold{font_size: 10.5}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 12.0 }
    }

    // ===== FRAMELESS SWISS SEGMENTED CONTROLS & CHIPS (2dp AMBER UNDERLINE + 1dp BASELINE) =====
    mod.widgets.SegBtn = View{
        width: Fill height: 48
        flow: Overlay
        align: Center
        show_bg: true
        cursor: MouseCursor.Hand
        draw_bg.color: #x00000000

        idle := RoundedView{
            visible: true flow: Overlay
            width: Fill height: Fill
            align: Center
            padding: Inset{left: 4 right: 4}
            draw_bg.color: #x00000000
            draw_bg.border_radius: 0.0
            draw_bg.border_size: 0.0
            draw_bg.border_color: #x00000000
            lbl := Label{
                padding: 0
                max_lines: 1
                text_overflow: Ellipsis
                text: ""
                draw_text.color: #x8a8680
                draw_text.text_style: theme.font_regular{font_size: 9.5}
            }
            base_wrap := View{
                width: Fill height: Fill align: Align{x: 0.5 y: 1.0}
                base_line := SolidView{ width: Fill height: 1 draw_bg.color: #xffffff0f }
            }
        }
        active := RoundedView{
            visible: false flow: Overlay
            width: Fill height: Fill
            align: Center
            padding: Inset{left: 4 right: 4}
            draw_bg.color: #x00000000
            draw_bg.border_radius: 0.0
            draw_bg.border_size: 0.0
            draw_bg.border_color: #x00000000
            lbl := Label{
                padding: 0
                max_lines: 1
                text_overflow: Ellipsis
                text: ""
                draw_text.color: #xf3efe8
                draw_text.text_style: theme.font_bold{font_size: 9.5}
            }
            base_wrap := View{
                width: Fill height: Fill align: Align{x: 0.5 y: 1.0}
                base_line := SolidView{ width: Fill height: 1 draw_bg.color: #xffffff0f }
            }
            indicator_wrap := View{
                width: Fill height: Fill align: Align{x: 0.5 y: 1.0}
                padding: Inset{bottom: 1}
                indicator := RoundedView{ width: 32 height: 2 draw_bg.color: #xff6b2c draw_bg.border_radius: 0.5 }
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 6.0 a11y_is_tab: true }
    }

    mod.widgets.SegChip = View{
        width: Fit height: 48
        flow: Overlay
        align: Center
        show_bg: true
        cursor: MouseCursor.Hand
        draw_bg.color: #x00000000

        idle := RoundedView{
            visible: true flow: Overlay
            width: Fit height: 48
            padding: Inset{left: 6 right: 6}
            align: Center
            draw_bg.color: #x00000000
            draw_bg.border_radius: 0.0
            draw_bg.border_size: 0.0
            draw_bg.border_color: #x00000000
            lbl := Label{
                padding: 0
                text: ""
                draw_text.color: #x8a8680
                draw_text.text_style: theme.font_regular{font_size: 9.75}
            }
            base_wrap := View{
                width: Fill height: Fill align: Align{x: 0.5 y: 1.0}
                base_line := SolidView{ width: Fill height: 1 draw_bg.color: #xffffff0f }
            }
        }
        active := RoundedView{
            visible: false flow: Overlay
            width: Fit height: 48
            padding: Inset{left: 6 right: 6}
            align: Center
            draw_bg.color: #x00000000
            draw_bg.border_radius: 0.0
            draw_bg.border_size: 0.0
            draw_bg.border_color: #x00000000
            lbl := Label{
                padding: 0
                text: ""
                draw_text.color: #xf3efe8
                draw_text.text_style: theme.font_bold{font_size: 9.75}
            }
            base_wrap := View{
                width: Fill height: Fill align: Align{x: 0.5 y: 1.0}
                base_line := SolidView{ width: Fill height: 1 draw_bg.color: #xffffff0f }
            }
            indicator_wrap := View{
                width: Fill height: Fill align: Align{x: 0.5 y: 1.0}
                padding: Inset{bottom: 1}
                indicator := RoundedView{ width: 32 height: 2 draw_bg.color: #xff6b2c draw_bg.border_radius: 0.5 }
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 6.0 a11y_is_tab: true }
    }

    // ===== FRAMELESS TEXT FIELD (1dp BOTTOM HAIRLINE + AMBER CURSOR) =====
    mod.widgets.TextField = RoundedView{
        width: Fill
        height: 48
        padding: Inset{left: 0 right: 0}
        flow: Down
        spacing: 0
        draw_bg.color: #x00000000
        draw_bg.border_radius: 0.0
        draw_bg.border_size: 0.0
        draw_bg.border_color: #x00000000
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
                color: #xf3efe8
                color_hover: #xf3efe8
                color_focus: #xf3efe8
                color_down: #xf3efe8
                color_empty: #x8a8680
                color_empty_hover: #x8a8680
                color_empty_focus: #x8a8680
                text_style: theme.font_regular{font_size: 11.25}
            }
            draw_cursor +: { color: #xff6b2c }
        }
        underline := SolidView{ width: Fill height: 1 draw_bg.color: #xffffff1c }
    }

    // ===== CARDS, ROWS & SETTINGS PRIMITIVES =====
    mod.widgets.RankingRow = View{
        width: Fill height: Fit
        flow: Down spacing: 0
        row_inner := View{
            width: Fill height: Fit
            padding: Inset{top: 10 bottom: 10}
            flow: Right spacing: 8
            align: Align{y: 0.5}
            place := Label{
                width: 24 padding: 0 text: ""
                draw_text.color: #x8a8680
                draw_text.text_style: theme.font_code{font_size: 8.25}
            }
            caption := Label{
                width: Fill padding: 0 text: ""
                max_lines: 2 text_overflow: Ellipsis
                draw_text.color: #xf3efe8
                draw_text.text_style: theme.font_regular{font_size: 10.25}
            }
            count := Label{
                width: Fit padding: 0 text: ""
                draw_text.color: #x9c9891
                draw_text.text_style: theme.font_code{font_size: 8.25}
            }
        }
        row_div := View{
            width: Fill height: 1 padding: Inset{left: 32}
            SolidView{ width: Fill height: 1 draw_bg.color: #xffffff0f }
        }
    }

    mod.widgets.ShelfCard = View{
        width: 162 height: 196 flow: Overlay
        margin: Inset{right: 12}
        clip_x: false
        View{
            width: 162 height: 196
            flow: Down spacing: 7
            show_bg: true
            draw_bg.color: #x00000000
            art_stage := View{
                width: 162 height: 136 flow: Overlay clip_x: false
                vinyl_peek := View{
                    width: 162 height: 136
                    padding: Inset{left: 22 top: 4}
                    disc := mod.widgets.VinylRecord{
                        width: 128 height: 128
                    }
                }
                art_wrap := RoundedView{
                    width: 136 height: 136 flow: Overlay align: Center padding: 0
                    draw_bg.color: #x111114
                    draw_bg.border_radius: 3.0
                    draw_bg.border_size: 0.0
                    draw_bg.border_color: #x00000000
                    placeholder := View{
                        visible: true width: Fit height: Fit
                        mod.widgets.Record{ width: 52 height: 52 }
                    }
                    art := Image{
                        visible: false
                        width: Fill height: Fill
                        fit: ImageFit.CropToFill
                        draw_bg.border_radius: 3.0
                    }
                }
            }
            View{
                width: Fill height: Fit
                flow: Down spacing: 2
                title := Label{
                    width: Fill padding: 0
                    max_lines: 1 text_overflow: Ellipsis
                    text: ""
                    draw_text.color: #xf3efe8
                    draw_text.text_style: theme.font_bold{font_size: 10.5}
                }
                subtitle := Label{
                    width: Fill padding: 0
                    max_lines: 1 text_overflow: Ellipsis
                    text: ""
                    draw_text.color: #x9c9891
                    draw_text.text_style: theme.font_regular{font_size: 9.0}
                }
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 4.0 }
    }

    mod.widgets.TrackAction = View{
        width: 48 height: 48 flow: Overlay align: Center cursor: MouseCursor.Hand
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 }
    }

    mod.widgets.FlatTrackRow = RoundedView{
        width: Fill height: 58
        margin: 0
        padding: 0
        flow: Overlay
        draw_bg.color: #x00000000 draw_bg.border_radius: 0.0
        lead_bar_wrap := View{
            width: Fit height: Fill padding: Inset{left: 6} align: Align{y: 0.5}
            lead_bar := RoundedView{
                visible: false
                width: 2 height: 22
                draw_bg.color: #xff6b2c
                draw_bg.border_radius: 0.5
            }
        }
        row_shell := View{
            width: Fill height: Fill flow: Down spacing: 0
            row_body := View{
                width: Fill height: Fill flow: Right align: Align{y: 0.5}
                padding: Inset{left: 16 right: 4}
                row_num := Label{
                    width: 22 padding: Inset{right: 4}
                    text: ""
                    draw_text.color: #x8a8680
                    draw_text.text_style: theme.font_code{font_size: 8.25}
                }
                main := View{
                    width: Fill height: Fill flow: Overlay cursor: MouseCursor.Hand
                    row_content := View{
                        width: Fill height: Fill flow: Right spacing: 12
                        align: Align{y: 0.5}
                        cover_wrap := RoundedView{
                            width: 44 height: 44 flow: Overlay align: Center padding: 0
                            draw_bg.color: #x111114
                            draw_bg.border_radius: 2.5
                            draw_bg.border_size: 0.0
                            draw_bg.border_color: #x00000000
                            disc := View{width: Fit height: Fit mod.widgets.Record{ width: 34 height: 34 }}
                            horizon := View{visible: false width: Fit height: Fit mod.widgets.Horizon{ width: 44 height: 44 }}
                            pulse := View{visible: false width: Fit height: Fit mod.widgets.Pulse{ width: 44 height: 44 }}
                            cover := Image{
                                visible: false
                                width: Fill height: Fill fit: ImageFit.CropToFill
                                draw_bg.border_radius: 2.5
                            }
                        }
                        info := View{
                            width: Fill height: Fit flow: Down spacing: 2
                            title := Label{
                                width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                                text: "" draw_text.color: #xf3efe8
                                draw_text.text_style: theme.font_regular{font_size: 11.0}
                            }
                            subtitle := Label{
                                width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                                text: "" draw_text.color: #x9c9891
                                draw_text.text_style: theme.font_regular{font_size: 9.5}
                            }
                        }
                        meta_col := View{
                            width: Fit height: Fit flow: Down spacing: 1 align: Align{x: 1.0}
                            padding: Inset{right: 2}
                            meta := Label{
                                width: Fit padding: 0 text: ""
                                draw_text.color: #x9c9891
                                draw_text.text_style: theme.font_code{font_size: 8.25}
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
                        width: Fill height: Fill radius: 4.0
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
                        width: Fit height: 24
                        padding: Inset{left: 7 right: 7}
                        align: Center
                        draw_bg.color: #x18181c
                        draw_bg.border_radius: 6.0
                        draw_bg.border_size: 1.0
                        draw_bg.border_color: #xff6b2c66
                        lbl := Label{
                            padding: 0
                            max_lines: 1
                            text: "YM ⇄ YT"
                            draw_text.color: #xff6b2c
                            draw_text.text_style: theme.font_code{font_size: 8.25}
                        }
                    }
                    press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 a11y_name: "Переключить источник трека" }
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
            row_divider_wrap := View{
                width: Fill height: 1 padding: Inset{left: 72 right: 16}
                row_divider := SolidView{ width: Fill height: 1 draw_bg.color: #xffffff0f }
            }
        }
    }

    mod.widgets.PlaylistTrackRow = mod.widgets.FlatTrackRow

    mod.widgets.ActiveTrackRow = mod.widgets.FlatTrackRow{
        draw_bg.color: #x00000000
        lead_bar_wrap.lead_bar.visible: true
        row_shell.row_body.row_num.draw_text.color: #xff6b2c
        row_shell.row_body.main.row_content.info.title.draw_text.color: #xf3efe8
        row_shell.row_body.main.row_content.info.title.draw_text.text_style: theme.font_bold{font_size: 11.0}
    }

    mod.widgets.CollectionRow = View{
        width: Fill height: 50 flow: Overlay
        content := View{
            width: Fill height: 50
            padding: Inset{left: 0 right: 0}
            flow: Down spacing: 0
            show_bg: true
            draw_bg.color: #x00000000
            row_top := View{
                width: Fill height: Fill
                flow: Right spacing: 12
                align: Align{y: 0.5}
                icon_box := RoundedView{
                    width: 24 height: 24
                    align: Center
                    draw_bg.color: #x00000000
                    draw_bg.border_radius: 0.0
                    draw_bg.border_size: 0.0
                    draw_bg.border_color: #x00000000
                }
                body := View{
                    width: Fill height: Fit
                    flow: Right spacing: 8 align: Align{y: 0.5}
                    title := Label{
                        width: Fill padding: 0
                        max_lines: 1 text_overflow: Ellipsis
                        text: ""
                        draw_text.color: #xf3efe8
                        draw_text.text_style: theme.font_regular{font_size: 11.0}
                    }
                    sub := Label{
                        width: Fit padding: 0
                        max_lines: 1 text_overflow: Ellipsis
                        text: ""
                        draw_text.color: #x9c9891
                        draw_text.text_style: theme.font_code{font_size: 8.25}
                    }
                }
                mod.widgets.IconChevronRight{}
            }
            div_wrap := View{
                width: Fill height: 1 padding: Inset{left: 36}
                SolidView{ width: Fill height: 1 draw_bg.color: #xffffff0f }
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 4.0 }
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
            draw_text.color: #x9c9891
            draw_text.text_style: theme.font_regular{font_size: 10.5}
        }
    }

    mod.widgets.LyricsRow = View{
        width: Fill height: Fit flow: Overlay
        padding: Inset{left: 24 right: 16 top: 10 bottom: 10}
        align: Align{x: 0.0 y: 0.5}
        show_bg: true
        draw_bg +: {
            active: 0.0
            bar_color: #xff6b2c
            pixel: fn() {
                if self.active < 0.5 {
                    return vec4(0.0, 0.0, 0.0, 0.0)
                }
                let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                let h = max(self.rect_size.y - 16.0, 4.0)
                sdf.box(12.0, 8.0, 2.0, h, 0.5)
                sdf.fill(self.bar_color)
                return sdf.result
            }
        }
        line := Label{
            width: Fill padding: 0
            align: Align{x: 0.0}
            text: ""
            draw_text.color: #xf3efe8
            draw_text.text_style: theme.font_regular{font_size: 14.25}
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 6.0 }
    }
    mod.widgets.LyricRow = mod.widgets.LyricsRow

    mod.widgets.SectionTitle = Label{
        width: Fill padding: Inset{top: 16 bottom: 4} text: ""
        draw_text.color: #x8a8680 draw_text.text_style: theme.font_code{font_size: 8.25}
    }
    mod.widgets.Note = Label{
        width: Fill padding: 0 text: ""
        draw_text.color: #x9c9891 draw_text.text_style: theme.font_regular{font_size: 9.0}
    }

    mod.widgets.Preference = View{
        width: Fill height: 52 flow: Overlay cursor: MouseCursor.Hand
        pref_col := View{
            width: Fill height: Fill flow: Down spacing: 0
            row := View{
                width: Fill height: Fill flow: Right align: Align{y: 0.5} spacing: 8
                title_col := View{
                    width: Fill height: Fit flow: Down spacing: 2
                    name := Label{
                        width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                        text: "" draw_text.color: #xf3efe8 draw_text.text_style: theme.font_regular{font_size: 11.0}
                    }
                    sub := Label{
                        visible: false width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                        text: "" draw_text.color: #x9c9891 draw_text.text_style: theme.font_regular{font_size: 8.75}
                    }
                }
                swatch := RoundedView{
                    visible: false
                    width: 10 height: 10
                    draw_bg.color: #xff6b2c
                    draw_bg.border_radius: 2.5
                    draw_bg.border_size: 1.0
                    draw_bg.border_color: #xffffff4d
                }
                value := Label{
                    width: Fit padding: 0 max_lines: 1 text_overflow: Ellipsis align: Align{x: 1.0}
                    text: "" draw_text.color: #x9c9891 draw_text.text_style: theme.font_code{font_size: 8.25}
                }
                disclosure := View{ width: Fit height: Fit mod.widgets.IconChevronRight{} }
            }
            pref_div := SolidView{ width: Fill height: 1 draw_bg.color: #xffffff0f }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 4.0 }
    }

    mod.widgets.ChoicePreference = mod.widgets.Preference{}
    mod.widgets.ActionPreference = mod.widgets.Preference{
        pref_col.row.disclosure.visible: false
    }
    mod.widgets.TogglePreference = View{
        width: Fill height: 52 flow: Overlay cursor: MouseCursor.Hand
        pref_col := View{
            width: Fill height: Fill flow: Down spacing: 0
            row := View{
                width: Fill height: Fill flow: Right align: Align{y: 0.5} spacing: 8
                title_col := View{
                    width: Fill height: Fit flow: Down spacing: 2
                    name := Label{
                        width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                        text: "" draw_text.color: #xf3efe8 draw_text.text_style: theme.font_regular{font_size: 11.0}
                    }
                    sub := Label{
                        visible: false width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                        text: "" draw_text.color: #x9c9891 draw_text.text_style: theme.font_regular{font_size: 8.75}
                    }
                }
                swatch := RoundedView{
                    visible: false
                    width: 10 height: 10
                    draw_bg.color: #xff6b2c
                    draw_bg.border_radius: 2.5
                    draw_bg.border_size: 1.0
                    draw_bg.border_color: #xffffff4d
                }
                value := Label{
                    visible: false
                    width: Fit padding: 0 max_lines: 1 text_overflow: Ellipsis align: Align{x: 1.0}
                    text: "" draw_text.color: #x9c9891 draw_text.text_style: theme.font_code{font_size: 8.25}
                }
                disclosure := View{ visible: false width: Fit height: Fit mod.widgets.IconChevronRight{} }
                switch_decoration := View{
                    width: Fit height: Fill flow: Right align: Align{x: 1.0 y: 0.5}
                    switch_off := RoundedView{
                        width: 44 height: 24 align: Align{x: 0.0 y: 0.5}
                        padding: Inset{left: 3}
                        draw_bg.color: #xffffff1e draw_bg.border_radius: 6.0
                        draw_bg.border_size: 0.0 draw_bg.border_color: #x00000000
                        RoundedView{ width: 18 height: 18 draw_bg.color: #xf3efe8 draw_bg.border_radius: 4.5 }
                    }
                    switch_on := RoundedView{
                        visible: false width: 44 height: 24 align: Align{x: 1.0 y: 0.5}
                        padding: Inset{right: 3}
                        draw_bg.color: #xff6b2c draw_bg.border_radius: 6.0
                        draw_bg.border_size: 0.0 draw_bg.border_color: #x00000000
                        RoundedView{ width: 18 height: 18 draw_bg.color: #x08080a draw_bg.border_radius: 4.5 }
                    }
                }
            }
            pref_div := SolidView{ width: Fill height: 1 draw_bg.color: #xffffff0f }
        }
        press_pad := mod.widgets.TouchPad{
            width: Fill height: Fill radius: 4.0
            a11y_is_switch: true
        }
    }
    mod.widgets.DjSwitchRow = mod.widgets.TogglePreference{}

    mod.widgets.SettingsGroup = RoundedView{
        width: Fill height: Fit flow: Down spacing: 0
        padding: 0
        draw_bg.color: #x00000000
        draw_bg.border_radius: 0.0
        draw_bg.border_size: 0.0
        draw_bg.border_color: #x00000000
    }
    mod.widgets.SettingsHeading = Label{
        width: Fill padding: Inset{left: 0 top: 16 bottom: 4} text: ""
        draw_text.color: #xff6b2c draw_text.text_style: theme.font_code{font_size: 8.25}
    }

    // ===== COMPACT SINGLE-ROW 48dp MONOLITH EQ BAND =====
    mod.widgets.Band = View{
        width: Fill height: 48 flow: Right spacing: 0 align: Align{y: 0.5}
        head := View{
            width: 62 height: Fill align: Align{x: 0.0 y: 0.5}
            freq := Label{
                width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                text: "" draw_text.color: #x9c9891
                draw_text.text_style: theme.font_code{font_size: 8.25}
            }
        }
        controls := View{
            width: Fill height: Fill flow: Right align: Align{y: 0.5}
            less := View{
                flow: Overlay align: Center width: 48 height: 48
                Label{padding: 0 text: "−" draw_text.color: #x9c9891 draw_text.text_style: theme.font_bold{font_size: 12.0}}
                press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 6.0 a11y_name: "Уменьшить на 0,5 дБ" }
            }
            slider := mod.widgets.EqFader{}
            more := View{
                flow: Overlay align: Center width: 48 height: 48
                Label{padding: 0 text: "+" draw_text.color: #x9c9891 draw_text.text_style: theme.font_bold{font_size: 12.0}}
                press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 6.0 a11y_name: "Увеличить на 0,5 дБ" }
            }
        }
        db := Label{
            width: 62 padding: 0 max_lines: 1 align: Align{x: 1.0}
            text: "0" draw_text.color: #xff6b2c
            draw_text.text_style: theme.font_code{font_size: 8.25}
        }
    }

    mod.widgets.NavState = View{
        width: Fill height: 52 flow: Down spacing: 4 align: Center
    }
    mod.widgets.NavCaption = Label{
        width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
        align: Align{x: 0.5}
        text: "" draw_text.color: #x8a8680
        draw_text.text_style: theme.font_regular{font_size: 9.0}
    }
    mod.widgets.TabItem = View{
        width: Fill height: 48
        flow: Overlay
        align: Center
        show_bg: true
        cursor: MouseCursor.Hand
        draw_bg.color: #x00000000
    }

    // ===== PLAYER RAIL (Плеер · Текст · Очередь · DJ · EQ) =====
    mod.widgets.PlayerRail = SolidView{
        width: Fill height: 52
        flow: Down spacing: 0
        draw_bg.color: #x08080a
        rail_hairline_wrap := View{
            width: Fill height: 1 padding: Inset{left: 24 right: 24}
            rail_hairline := SolidView{ width: Fill height: 1 draw_bg.color: #xffffff0f }
        }
        rail_bar := View{
            width: Fill height: 51
            padding: Inset{left: 16 right: 16}
            flow: Right align: Align{y: 0.5}

            rail_player := mod.widgets.TabItem{
                height: 48
                idle := View{
                    visible: true width: Fill height: Fill flow: Down spacing: 4 align: Align{x: 0.5 y: 0.5}
                    caption := Label{ width: Fill padding: 0 max_lines: 1 align: Align{x: 0.5} text: "Плеер" draw_text.color: #x8a8680 draw_text.text_style: theme.font_regular{font_size: 9.0} }
                }
                selected := View{
                    visible: false width: Fill height: Fill flow: Down spacing: 4 align: Align{x: 0.5 y: 0.5}
                    caption := Label{ width: Fill padding: 0 max_lines: 1 align: Align{x: 0.5} text: "Плеер" draw_text.color: #xf3efe8 draw_text.text_style: theme.font_bold{font_size: 9.0} }
                    dot := RoundedView{ width: 4 height: 4 draw_bg.color: #xff6b2c draw_bg.border_radius: 1.0 }
                }
                press_pad := mod.widgets.TouchPad{ width: Fill height: Fill a11y_is_tab: true a11y_name: "Плеер" }
            }
            rail_lyrics := mod.widgets.TabItem{
                height: 48
                idle := View{
                    visible: true width: Fill height: Fill flow: Down spacing: 4 align: Align{x: 0.5 y: 0.5}
                    caption := Label{ width: Fill padding: 0 max_lines: 1 align: Align{x: 0.5} text: "Текст" draw_text.color: #x8a8680 draw_text.text_style: theme.font_regular{font_size: 9.0} }
                }
                selected := View{
                    visible: false width: Fill height: Fill flow: Down spacing: 4 align: Align{x: 0.5 y: 0.5}
                    caption := Label{ width: Fill padding: 0 max_lines: 1 align: Align{x: 0.5} text: "Текст" draw_text.color: #xf3efe8 draw_text.text_style: theme.font_bold{font_size: 9.0} }
                    dot := RoundedView{ width: 4 height: 4 draw_bg.color: #xff6b2c draw_bg.border_radius: 1.0 }
                }
                press_pad := mod.widgets.TouchPad{ width: Fill height: Fill a11y_is_tab: true a11y_name: "Текст" }
            }
            rail_queue := mod.widgets.TabItem{
                height: 48
                idle := View{
                    visible: true width: Fill height: Fill flow: Down spacing: 4 align: Align{x: 0.5 y: 0.5}
                    caption := Label{ width: Fill padding: 0 max_lines: 1 align: Align{x: 0.5} text: "Очередь" draw_text.color: #x8a8680 draw_text.text_style: theme.font_regular{font_size: 9.0} }
                }
                selected := View{
                    visible: false width: Fill height: Fill flow: Down spacing: 4 align: Align{x: 0.5 y: 0.5}
                    caption := Label{ width: Fill padding: 0 max_lines: 1 align: Align{x: 0.5} text: "Очередь" draw_text.color: #xf3efe8 draw_text.text_style: theme.font_bold{font_size: 9.0} }
                    dot := RoundedView{ width: 4 height: 4 draw_bg.color: #xff6b2c draw_bg.border_radius: 1.0 }
                }
                press_pad := mod.widgets.TouchPad{ width: Fill height: Fill a11y_is_tab: true a11y_name: "Очередь" }
            }
            rail_dj := mod.widgets.TabItem{
                height: 48
                idle := View{
                    visible: true width: Fill height: Fill flow: Down spacing: 4 align: Align{x: 0.5 y: 0.5}
                    caption := Label{ width: Fill padding: 0 max_lines: 1 align: Align{x: 0.5} text: "DJ" draw_text.color: #x8a8680 draw_text.text_style: theme.font_regular{font_size: 9.0} }
                }
                selected := View{
                    visible: false width: Fill height: Fill flow: Down spacing: 4 align: Align{x: 0.5 y: 0.5}
                    caption := Label{ width: Fill padding: 0 max_lines: 1 align: Align{x: 0.5} text: "DJ" draw_text.color: #xf3efe8 draw_text.text_style: theme.font_bold{font_size: 9.0} }
                    dot := RoundedView{ width: 4 height: 4 draw_bg.color: #xff6b2c draw_bg.border_radius: 1.0 }
                }
                press_pad := mod.widgets.TouchPad{ width: Fill height: Fill a11y_is_tab: true a11y_name: "DJ-сведение" }
            }
            rail_eq := mod.widgets.TabItem{
                height: 48
                idle := View{
                    visible: true width: Fill height: Fill flow: Down spacing: 4 align: Align{x: 0.5 y: 0.5}
                    caption := Label{ width: Fill padding: 0 max_lines: 1 align: Align{x: 0.5} text: "EQ" draw_text.color: #x8a8680 draw_text.text_style: theme.font_regular{font_size: 9.0} }
                }
                selected := View{
                    visible: false width: Fill height: Fill flow: Down spacing: 4 align: Align{x: 0.5 y: 0.5}
                    caption := Label{ width: Fill padding: 0 max_lines: 1 align: Align{x: 0.5} text: "EQ" draw_text.color: #xf3efe8 draw_text.text_style: theme.font_bold{font_size: 9.0} }
                    dot := RoundedView{ width: 4 height: 4 draw_bg.color: #xff6b2c draw_bg.border_radius: 1.0 }
                }
                press_pad := mod.widgets.TouchPad{ width: Fill height: Fill a11y_is_tab: true a11y_name: "Эквалайзер" }
            }
        }
    }

    mod.widgets.ScreenBar = View{
        width: Fill height: 48 flow: Right spacing: 4
        align: Align{y: 0.5}
        padding: Inset{left: 12 right: 12}
    }
    mod.widgets.HeaderIcon = View{
        width: 48 height: 48 flow: Overlay align: Center cursor: MouseCursor.Hand
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 8.0 }
    }
    mod.widgets.ScreenTitle = Label{
        width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
        text: "" draw_text.color: #xf3efe8
        draw_text.text_style: theme.font_bold{font_size: 16.5}
    }
    mod.widgets.ScreenKicker = Label{
        width: Fit padding: 0 max_lines: 1 text_overflow: Ellipsis
        text: "" draw_text.color: #x8a8680
        draw_text.text_style: theme.font_code{font_size: 8.25}
    }

    mod.widgets.ChoiceButton = RoundedView{
        flow: Overlay
        width: Fill height: 54
        padding: 0
        align: Align{x: 0.0 y: 0.5}
        cursor: MouseCursor.Hand
        draw_bg.color: #x18181c
        draw_bg.border_radius: 7.0
        draw_bg.border_size: 1.0
        draw_bg.border_color: #x252529
        content := View{
            width: Fill height: Fill
            padding: Inset{left: 16 right: 16}
            flow: Right spacing: 10
            align: Align{x: 0.0 y: 0.5}
            label := Label{
                width: Fill padding: 0
                max_lines: 2 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xf3efe8
                draw_text.text_style: theme.font_bold{font_size: 10.25}
            }
            check_icon := View{
                visible: false width: Fit height: Fit
                mod.widgets.IconCheck{}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 7.0 }
    }

    mod.widgets.ShadeOption = View{
        width: Fill height: 54 flow: Overlay
        select := mod.widgets.ChoiceButton{
            content.padding: Inset{left: 52 right: 16}
        }
        View{
            width: Fill height: Fill align: Align{y: 0.5} padding: Inset{left: 14}
            sample := RoundedView{
                width: 24 height: 24
                draw_bg.color: #xf3efe8 draw_bg.border_radius: 6.0
                draw_bg.border_size: 1.0 draw_bg.border_color: #xffffff30
            }
        }
    }

    mod.widgets.InterfaceOption = RoundedView{
        width: Fill height: 86
        flow: Overlay cursor: MouseCursor.Hand
        draw_bg.color: #x18181c
        draw_bg.border_radius: 7.0
        draw_bg.border_size: 1.0
        draw_bg.border_color: #x252529
        body := View{
            width: Fill height: Fill
            padding: Inset{left: 14 right: 14 top: 10 bottom: 10}
            flow: Right spacing: 14 align: Align{y: 0.5}

            preview_monolith := RoundedView{
                visible: true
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
                visible: false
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
                        draw_text.color: #xf3efe8
                        draw_text.text_style: theme.font_bold{font_size: 11.5}
                    }
                    badge := Label{
                        visible: false
                        width: Fit padding: 0
                        text: "НОВЫЙ"
                        draw_text.color: #xff6b2c
                        draw_text.text_style: theme.font_code{font_size: 8.25}
                    }
                }
                desc := Label{
                    width: Fill padding: 0 max_lines: 2 text_overflow: Ellipsis
                    text: ""
                    draw_text.color: #x9c9891
                    draw_text.text_style: theme.font_regular{font_size: 9.0}
                }
            }

            check_icon := View{
                visible: false width: Fit height: Fit
                mod.widgets.IconCheck{}
            }
        }
        press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 7.0 }
    }

    mod.widgets.MiniCard = View{
        width: Fill height: Fill
        flow: Right spacing: 10
        align: Align{y: 0.5}
        cover_wrap := RoundedView{
            width: 38 height: 38 flow: Overlay align: Center padding: 0
            draw_bg.color: #x111114
            draw_bg.border_radius: 2.0
            draw_bg.border_size: 0.0
            draw_bg.border_color: #x00000000
            placeholder := View{
                visible: true width: Fit height: Fit
                mod.widgets.Record{ width: 24 height: 24 }
            }
            mini_cover := Image{
                visible: false
                width: Fill height: Fill
                fit: ImageFit.CropToFill
                draw_bg.border_radius: 2.0
            }
        }
        View{
            width: Fill height: Fit
            flow: Down spacing: 2
            mini_title := Label{
                width: Fill padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xf3efe8
                draw_text.text_style: theme.font_bold{font_size: 10.5}
            }
            mini_artist := Label{
                width: Fill padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #x9c9891
                draw_text.text_style: theme.font_regular{font_size: 9.0}
            }
        }
    }

    mod.widgets.ArtCardBase = #(ArtCard::register_widget(vm))
    mod.widgets.ArtCard = set_type_default() do mod.widgets.ArtCardBase{
        width: Fill height: Fill
        flow: Overlay align: Center
        art_frame := RoundedView{
            width: Fill height: Fill flow: Overlay align: Center padding: 0
            draw_bg.color: #x111114
            draw_bg.border_radius: 4.0
            draw_bg.border_size: 0.0
            draw_bg.border_color: #x00000000
            np_placeholder := View{
                width: Fill height: Fill align: Center flow: Overlay
                mod.widgets.ArtVinyl{}
            }
            np_cover := Image{
                visible: false
                width: Fill height: Fill
                fit: ImageFit.CropToFill
                draw_bg.border_radius: 4.0
            }
        }
    }

    mod.widgets.CaptionCard = View{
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
                draw_text.color: #xf3efe8
                draw_text.text_style: theme.font_bold{font_size: 18.0}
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
                draw_text.color: #x9c9891
                draw_text.text_style: theme.font_regular{font_size: 11.25}
            }
            press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 6.0 a11y_name: "Открыть артиста" }
        }
    }
}

const NO_TINT_SENTINEL: Vec4f = Vec4f {
    x: -1.0,
    y: -1.0,
    z: -1.0,
    w: -1.0,
};

fn script_color_u32_to_rgba(c: u32) -> (f32, f32, f32, f32) {
    let r = ((c >> 24) & 0xff) as f32 / 255.0;
    let g = ((c >> 16) & 0xff) as f32 / 255.0;
    let b = ((c >> 8) & 0xff) as f32 / 255.0;
    let a = (c & 0xff) as f32 / 255.0;
    (r, g, b, a)
}

fn resolve_vector_paint(value: &ScriptValue) -> Option<SvgPaint> {
    if value.is_nil() {
        return None;
    }
    if let Some(b) = value.as_bool() {
        return (!b).then_some(SvgPaint::None);
    }
    if let Some(c) = value.as_color() {
        let (r, g, b, a) = script_color_u32_to_rgba(c);
        return Some(SvgPaint::Color(r, g, b, a));
    }
    None
}

fn vector_path_to_svg_node(vm: &mut ScriptVm, shape: &VectorPathShape) -> SvgNode {
    let mut style = SvgStyle::default();
    if let Some(fill) = resolve_vector_paint(&shape.fill) {
        style.fill = Some(fill);
    }
    if let Some(stroke) = resolve_vector_paint(&shape.stroke) {
        style.stroke = Some(stroke);
    }
    style.stroke_width = shape.stroke_width.as_number().map_or(0.0, |n| n as f32);
    style.stroke_opacity = shape.stroke_opacity.as_number().map_or(1.0, |n| n as f32);
    style.opacity = shape.opacity.as_number().map_or(1.0, |n| n as f32);
    style.fill_opacity = shape.fill_opacity.unwrap_or(1.0);
    style.stroke_linecap = vm
        .heap()
        .string_with(shape.stroke_linecap, |_, s| match s {
            "round" => LineCap::Round,
            "square" => LineCap::Square,
            _ => LineCap::Butt,
        })
        .unwrap_or(LineCap::Butt);
    style.stroke_linejoin = vm
        .heap()
        .string_with(shape.stroke_linejoin, |_, s| match s {
            "round" => LineJoin::Round,
            "bevel" => LineJoin::Bevel,
            _ => LineJoin::Miter,
        })
        .unwrap_or(LineJoin::Miter);
    style.shader_id = shape.shader_id;

    let mut path = VectorPath::new();
    vm.heap().string_with(shape.d, |_, d| {
        parse_path_data(d, &mut path);
    });

    SvgNode::Path(SvgPath {
        id: None,
        style,
        transform: Transform2d::identity(),
        path,
        animations: Vec::new(),
        animate_transforms: Vec::new(),
    })
}

fn build_vector_svg_doc(
    vm: &mut ScriptVm,
    value: ScriptValue,
    viewbox: Vec4f,
    doc: &mut SvgDocument,
    draw_svg: &mut DrawSvg,
) {
    if viewbox.z > 0.0 || viewbox.w > 0.0 {
        doc.viewbox = Some(ViewBox {
            x: viewbox.x,
            y: viewbox.y,
            width: viewbox.z,
            height: viewbox.w,
        });
        doc.width = Some(viewbox.z);
        doc.height = Some(viewbox.w);
    }
    if let Some(obj) = value.as_object() {
        vm.vec_with(obj, |vm, vec| {
            for kv in vec {
                if let Some(val_obj) = kv.value.as_object()
                    && vm.heap().object_type_id(val_obj)
                        == Some(VectorPathShape::script_type_id_static())
                {
                    let shape = VectorPathShape::script_from_value(vm, kv.value);
                    doc.root.push(vector_path_to_svg_node(vm, &shape));
                }
            }
        });
    }
    draw_svg.set_doc_bounds(doc);
    if let Some(ref vb) = doc.viewbox {
        draw_svg.content_bounds = (vb.x, vb.y, vb.x + vb.width, vb.y + vb.height);
        draw_svg.content_size = dvec2(vb.width as f64, vb.height as f64);
    }
}

fn draw_svg_doc_in_walk(
    cx: &mut Cx2d,
    walk: Walk,
    doc: &mut SvgDocument,
    draw_svg: &mut DrawSvg,
) -> DrawStep {
    if doc.root.is_empty() {
        cx.walk_turtle(walk);
        return DrawStep::done();
    }
    let sw = draw_svg.content_size.x;
    let sh = draw_svg.content_size.y;
    if !sw.is_finite() || !sh.is_finite() || sw <= 0.0 || sh <= 0.0 {
        cx.walk_turtle(walk);
        return DrawStep::done();
    }
    let walk = cx.resolve_walk(walk, ResolveAt::BeforeBegin);
    let walk = Walk {
        width: match walk.width {
            Size::Fit { .. } => Size::Fixed(sw),
            other => other,
        },
        height: match walk.height {
            Size::Fit { .. } => Size::Fixed(sh),
            other => other,
        },
        ..walk
    };
    let rect = cx.walk_turtle(walk);
    draw_svg.svg_doc = Some(std::mem::take(doc));
    draw_svg.has_animations = false;
    draw_svg.render_to_rect(cx, &rect, 0.0);
    *doc = draw_svg.svg_doc.take().unwrap_or_default();
    DrawStep::done()
}

/// Vector icon widget owning [`DrawSvg`] directly so tint colors (`tint: #x...`,
/// `draw_svg.color: #x...`, `draw_svg +: { color: #x... }`, or runtime [`Self::set_tint`])
/// write straight into the GPU `DrawSvg::color` instance attribute with zero VM evals and
/// zero shader recompilation.
#[derive(Script, Widget)]
pub struct TintVector {
    #[uid]
    uid: WidgetUid,
    #[source]
    source: ScriptObjectRef,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[live]
    pub viewbox: Vec4f,
    /// Optional explicit tint override (`vec4(-1,-1,-1,-1)` keeps each `Path`'s authored color
    /// unless `draw_svg.color` itself was overridden).
    #[live(vec4(-1.0, -1.0, -1.0, -1.0))]
    pub tint: Vec4f,
    #[redraw]
    #[live]
    pub draw_svg: DrawSvg,
    #[rust]
    doc: SvgDocument,
    #[rust]
    prev_tint_active: bool,
}

impl TintVector {
    /// Override the rendered icon color directly on the GPU `DrawSvg::color` instance slot.
    pub fn set_tint(&mut self, cx: &mut Cx, color: Vec4f) {
        if self.tint == color && self.draw_svg.color == color {
            return;
        }
        self.tint = color;
        self.prev_tint_active = color.x >= 0.0;
        self.draw_svg.color = color;
        self.draw_svg.draw_super.draw_vars.set_instance_on_area(
            cx,
            live_id!(color),
            &[color.x, color.y, color.z, color.w],
        );
        self.draw_svg.draw_super.redraw(cx);
    }

    /// Clear any explicit tint override so the icon falls back to its authored `Path` colors.
    pub fn clear_tint(&mut self, cx: &mut Cx) {
        self.set_tint(cx, NO_TINT_SENTINEL);
    }

    /// Return the active GPU color slot (`x < 0.0` means authored `Path` colors are used).
    #[must_use]
    pub fn effective_color(&self) -> Vec4f {
        if self.tint.x >= 0.0 {
            self.tint
        } else {
            self.draw_svg.color
        }
    }
}

impl TintVectorRef {
    pub fn set_tint(&self, cx: &mut Cx, color: Vec4f) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set_tint(cx, color);
        }
    }

    pub fn clear_tint(&self, cx: &mut Cx) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.clear_tint(cx);
        }
    }
}

impl ScriptHook for TintVector {
    fn on_before_apply(
        &mut self,
        _vm: &mut ScriptVm,
        apply: &Apply,
        _scope: &mut Scope,
        _value: ScriptValue,
    ) {
        if !apply.is_eval() {
            self.doc = SvgDocument::default();
            self.draw_svg.cache_valid = false;
        }
    }

    fn on_after_apply(
        &mut self,
        vm: &mut ScriptVm,
        apply: &Apply,
        _scope: &mut Scope,
        value: ScriptValue,
    ) {
        if !apply.is_eval() {
            build_vector_svg_doc(vm, value, self.viewbox, &mut self.doc, &mut self.draw_svg);
        }
        let tint_active = self.tint.x >= 0.0;
        if tint_active {
            self.draw_svg.color = self.tint;
        } else if apply.is_eval() && self.prev_tint_active {
            self.draw_svg.color = NO_TINT_SENTINEL;
        }
        self.prev_tint_active = tint_active;
    }
}

impl Widget for TintVector {
    fn handle_event(&mut self, _cx: &mut Cx, _event: &Event, _scope: &mut Scope) {}

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        if self.tint.x >= 0.0 {
            self.draw_svg.color = self.tint;
        }
        draw_svg_doc_in_walk(cx, walk, &mut self.doc, &mut self.draw_svg)
    }
}

/// Vector icon widget that automatically paints in `render_snapshot().palette.accent_primary`
/// via direct `DrawSvg::color` GPU instance coloring (zero `script_apply_eval!`, zero stuck
/// `#ff6b2c` orange when crimson/cyan/emerald/mono accents are active).
#[derive(Script, Widget)]
pub struct AccentVector {
    #[uid]
    uid: WidgetUid,
    #[source]
    source: ScriptObjectRef,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[live]
    pub viewbox: Vec4f,
    #[redraw]
    #[live]
    pub draw_svg: DrawSvg,
    #[rust]
    doc: SvgDocument,
}

impl ScriptHook for AccentVector {
    fn on_before_apply(
        &mut self,
        _vm: &mut ScriptVm,
        apply: &Apply,
        _scope: &mut Scope,
        _value: ScriptValue,
    ) {
        if !apply.is_eval() {
            self.doc = SvgDocument::default();
            self.draw_svg.cache_valid = false;
        }
    }

    fn on_after_apply(
        &mut self,
        vm: &mut ScriptVm,
        apply: &Apply,
        _scope: &mut Scope,
        value: ScriptValue,
    ) {
        if !apply.is_eval() {
            build_vector_svg_doc(vm, value, self.viewbox, &mut self.doc, &mut self.draw_svg);
        }
        self.draw_svg.color = render_snapshot().read().palette.accent_primary;
    }
}

impl Widget for AccentVector {
    fn handle_event(&mut self, _cx: &mut Cx, _event: &Event, _scope: &mut Scope) {}

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        self.draw_svg.color = render_snapshot().read().palette.accent_primary;
        draw_svg_doc_in_walk(cx, walk, &mut self.doc, &mut self.draw_svg)
    }
}

#[derive(Script, ScriptHook)]
#[repr(C)]
pub struct DrawVinylRecord {
    #[deref]
    draw_super: DrawQuad,
    #[live]
    accent: Vec4f,
    #[live]
    bg: Vec4f,
}

#[derive(Script, ScriptHook, Widget)]
pub struct VinylRecord {
    #[uid]
    uid: WidgetUid,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[redraw]
    #[live]
    draw_bg: DrawVinylRecord,
    #[rust]
    area: Area,
}

impl Widget for VinylRecord {
    fn handle_event(&mut self, _cx: &mut Cx, _event: &Event, _scope: &mut Scope) {}

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        let palette = render_snapshot().read().palette;
        self.draw_bg.accent = palette.accent_primary;
        self.draw_bg.bg = palette.bg_outer;
        cx.begin_turtle(walk, self.layout);
        let rect = cx.turtle().rect();
        if rect.size.x > 0.0 && rect.size.y > 0.0 {
            self.draw_bg.draw_abs(cx, rect);
        }
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

#[derive(Script, ScriptHook)]
#[repr(C)]
pub struct DrawArtVinyl {
    #[deref]
    draw_super: DrawQuad,
    #[live]
    accent: Vec4f,
    #[live]
    bg: Vec4f,
}

#[derive(Script, ScriptHook, Widget)]
pub struct ArtVinyl {
    #[uid]
    uid: WidgetUid,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[redraw]
    #[live]
    draw_bg: DrawArtVinyl,
    #[rust]
    area: Area,
}

impl Widget for ArtVinyl {
    fn handle_event(&mut self, _cx: &mut Cx, _event: &Event, _scope: &mut Scope) {}

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        let palette = render_snapshot().read().palette;
        self.draw_bg.accent = palette.accent_primary;
        self.draw_bg.bg = palette.bg_outer;
        cx.begin_turtle(walk, self.layout);
        let rect = cx.turtle().rect();
        if rect.size.x > 0.0 && rect.size.y > 0.0 {
            self.draw_bg.draw_abs(cx, rect);
        }
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

#[derive(Script, ScriptHook)]
#[repr(C)]
pub struct DrawHorizonMotif {
    #[deref]
    draw_super: DrawQuad,
    #[live]
    accent: Vec4f,
    #[live]
    sky: Vec4f,
    #[live]
    hill_far: Vec4f,
    #[live]
    hill_near: Vec4f,
}

#[derive(Script, ScriptHook, Widget)]
pub struct HorizonMotif {
    #[uid]
    uid: WidgetUid,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[redraw]
    #[live]
    draw_bg: DrawHorizonMotif,
    #[rust]
    area: Area,
}

impl Widget for HorizonMotif {
    fn handle_event(&mut self, _cx: &mut Cx, _event: &Event, _scope: &mut Scope) {}

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        let palette = render_snapshot().read().palette;
        self.draw_bg.accent = palette.accent_primary;
        self.draw_bg.sky = palette.bg_hover;
        self.draw_bg.hill_far = palette.text_secondary;
        self.draw_bg.hill_near = palette.bg_card;
        cx.begin_turtle(walk, self.layout);
        let rect = cx.turtle().rect();
        if rect.size.x > 0.0 && rect.size.y > 0.0 {
            self.draw_bg.draw_abs(cx, rect);
        }
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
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
            self.draw_bg.track_bg = snap.palette.hairline_hi;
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

#[derive(Script, ScriptHook)]
#[repr(C)]
pub struct DrawDjCurve {
    #[deref]
    draw_super: DrawQuad,
    #[live]
    amber: Vec4f,
    #[live]
    mint: Vec4f,
    #[live]
    line: Vec4f,
    #[live]
    style_mode: f32,
}

#[derive(Script, ScriptHook, Widget)]
pub struct DjCurveCanvas {
    #[uid]
    uid: WidgetUid,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[redraw]
    #[live]
    draw_bg: DrawDjCurve,
    #[live]
    pub style_mode: f32,
    #[rust]
    area: Area,
}

impl Widget for DjCurveCanvas {
    fn handle_event(&mut self, _cx: &mut Cx, _event: &Event, _scope: &mut Scope) {}

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        let palette = render_snapshot().read().palette;
        let style_mode = runtime::get_core()
            .map(|core| match core.state.read().dj_style {
                DjTransitionStyle::Auto => 0.0,
                DjTransitionStyle::ClubPhrase => 1.0,
                DjTransitionStyle::EchoDrop => 2.0,
                DjTransitionStyle::FilterSweep => 3.0,
                DjTransitionStyle::RollDrop => 4.0,
            })
            .unwrap_or(self.style_mode);
        self.draw_bg.amber = palette.accent_primary;
        self.draw_bg.mint = palette.mint;
        self.draw_bg.line = palette.hairline;
        self.draw_bg.style_mode = style_mode;

        cx.begin_turtle(walk, self.layout);
        let rect = cx.turtle().rect();
        if rect.size.x > 0.0 && rect.size.y > 0.0 {
            self.draw_bg.draw_abs(cx, rect);
        }
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

#[derive(Script, ScriptHook)]
#[repr(C)]
pub struct DrawEnergyBar {
    #[deref]
    draw_super: DrawQuad,
    #[live]
    color: Vec4f,
}

#[derive(Script, ScriptHook, Widget)]
pub struct EnergyArcViz {
    #[uid]
    uid: WidgetUid,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[redraw]
    #[live]
    draw_bg: DrawEnergyBar,
    #[live]
    pub arc: usize,
    #[rust]
    area: Area,
}

impl EnergyArcViz {
    pub fn set_arc(&mut self, cx: &mut Cx, arc: usize) {
        if self.arc != arc {
            self.arc = arc;
            self.area.redraw(cx);
        }
    }

    pub fn profile(arc: usize) -> ([f64; 20], usize, usize) {
        match arc {
            1 => (
                [
                    0.18, 0.22, 0.26, 0.30, 0.34, 0.40, 0.46, 0.52, 0.58, 0.64,
                    0.70, 0.76, 0.82, 0.86, 0.90, 0.94, 0.96, 0.98, 1.00, 0.92,
                ],
                10,
                19,
            ),
            2 => (
                [
                    0.60, 0.66, 0.70, 0.72, 0.74, 0.76, 0.74, 0.72, 0.75, 0.76,
                    0.74, 0.75, 0.76, 0.74, 0.72, 0.74, 0.72, 0.70, 0.66, 0.62,
                ],
                4,
                15,
            ),
            3 => (
                [
                    0.96, 0.92, 0.86, 0.80, 0.74, 0.68, 0.62, 0.56, 0.50, 0.46,
                    0.42, 0.38, 0.34, 0.30, 0.28, 0.26, 0.24, 0.22, 0.20, 0.18,
                ],
                0,
                8,
            ),
            _ => (
                [
                    0.28, 0.36, 0.48, 0.62, 0.78, 0.90, 0.96, 1.00, 0.92, 0.80,
                    0.68, 0.74, 0.86, 0.94, 0.88, 0.72, 0.56, 0.44, 0.34, 0.24,
                ],
                4,
                14,
            ),
        }
    }
}

impl Widget for EnergyArcViz {
    fn handle_event(&mut self, _cx: &mut Cx, _event: &Event, _scope: &mut Scope) {}

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        let palette = render_snapshot().read().palette;
        let (bars, hi_start, hi_end) = Self::profile(self.arc);
        let dim_col = srgba(0xffffff, 0.14);

        cx.begin_turtle(walk, self.layout);
        let rect = cx.turtle().rect();
        if rect.pos.x.is_finite()
            && rect.pos.y.is_finite()
            && rect.size.x.is_finite()
            && rect.size.y.is_finite()
            && rect.size.x > 0.0
            && rect.size.y > 0.0
        {
            let pitch = rect.size.x / 20.0;
            let bar_w = (pitch * 0.64).max(4.0).min(pitch);
            for (i, &amp) in bars.iter().enumerate() {
                let bh = (rect.size.y * amp)
                    .clamp(0.0, rect.size.y)
                    .max(3.0_f64.min(rect.size.y));
                let bx = rect.pos.x + i as f64 * pitch + (pitch - bar_w) * 0.5;
                let by = rect.pos.y + rect.size.y - bh;
                self.draw_bg.color = if (hi_start..=hi_end).contains(&i) {
                    palette.accent_primary
                } else {
                    dim_col
                };
                self.draw_bg.draw_abs(
                    cx,
                    Rect {
                        pos: dvec2(bx, by),
                        size: dvec2(bar_w, bh),
                    },
                );
            }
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

#[cfg(all(test, not(target_os = "android")))]
mod tests {
    use super::*;
    use crate::theme::srgb;

    fn draw_widget_once(cx: &mut Cx, pass: &DrawPass, list: &mut DrawList2d, widget: &WidgetRef) {
        let event = DrawEvent::default();
        let mut draw = CxDraw::new(cx, &event);
        let mut cx2d = Cx2d::new(&mut draw);
        cx2d.begin_pass(pass, None);
        list.begin_always(&mut cx2d);
        cx2d.begin_root_turtle(dvec2(200.0, 200.0), Layout::flow_down());
        let mut scope = Scope::empty();
        let _ = widget.draw_all(&mut cx2d, &mut scope);
        cx2d.end_pass_sized_turtle();
        list.end(&mut cx2d);
        cx2d.end_pass(pass);
    }

    #[test]
    fn accent_and_tint_vectors_upload_exact_gpu_color_instance_without_shader_errors() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();

        let prev_palette = render_snapshot().read().palette;
        let crimson = ThemePalette::liquid_glass("crimson", "graphite");
        render_snapshot().write().palette = crimson;

        let root = cx.with_vm(|vm| {
            makepad_widgets::script_mod(vm);
            crate::theme::script_mod(vm);
            crate::widgets::touch_pad::script_mod(vm);
            crate::widgets::seek_bar::script_mod(vm);
            super::script_mod(vm);
            let _ = makepad_platform::shader_error::take();
            let val = script_eval!(vm, {
                use mod.prelude.widgets.*
                use mod.widgets.*
                View{
                    width: 200 height: 200 flow: Down
                    heart := IconHeartFilled{}
                    wave := IconWave{}
                    search_on := IconSearch{}
                    stats := IconStats{}
                    spark := IconSparkAmber{}
                    check := IconCheck{}
                    folder := IconFolder{}
                    shuffle := IconShuffleOn{}
                    repeat := IconRepeatOn{}
                    chev_amber := IconChevronRightAmber{}
                    chev_light := IconChevronDown{ width: 20 height: 20 draw_svg.color: #xf5f3ee }
                    dots_muted := IconMoreDots{ width: 20 height: 20 tint: #xc6c2bc }
                    dock_home := IconHomeOff{ width: 20 height: 20 tint: #xc6c2bc }
                    chev_default := IconChevronDown{}
                }
            });
            WidgetRef::script_from_value(vm, val)
        });

        let pass = DrawPass::new(&mut cx);
        let mut list = DrawList2d::new(&mut cx);
        draw_widget_once(&mut cx, &pass, &mut list, &root);

        let err = makepad_platform::shader_error::take();
        assert!(err.is_none(), "vector shader failed to compile: {err:?}");

        // 1. Every AccentVector (filled & stroked) uploads exact crimson accent into GPU instance
        //    buffer and parses each Path exactly once (no double-apply duplication).
        for icon_id in [
            ids!(heart),
            ids!(wave),
            ids!(search_on),
            ids!(stats),
            ids!(spark),
            ids!(check),
            ids!(folder),
            ids!(shuffle),
            ids!(repeat),
            ids!(chev_amber),
        ] {
            let icon = root.widget(&cx, icon_id);
            let Some(inner) = icon.borrow::<AccentVector>() else {
                panic!("{icon_id:?} did not instantiate AccentVector");
            };
            assert_eq!(inner.doc.root.len(), 1, "{icon_id:?} duplicated Path nodes");
            let mut gpu_rgba = [0.0f32; 4];
            let ok = inner
                .draw_svg
                .draw_super
                .draw_vars
                .get_instance_on_area(&cx, live_id!(color), &mut gpu_rgba);
            assert!(ok, "{icon_id:?} missing GPU color instance on draw area");
            assert!(
                (gpu_rgba[0] - crimson.accent_primary.x).abs() < 0.01
                    && (gpu_rgba[1] - crimson.accent_primary.y).abs() < 0.01
                    && (gpu_rgba[2] - crimson.accent_primary.z).abs() < 0.01
                    && (gpu_rgba[3] - 1.0).abs() < 0.01,
                "{icon_id:?} GPU color stayed stuck instead of crimson: got {gpu_rgba:?}, expected {:?}",
                crimson.accent_primary
            );
        }

        // 2. Switching accent live to cyan updates AccentVector on the very next draw!
        let cyan = ThemePalette::liquid_glass("cyber", "graphite");
        render_snapshot().write().palette = cyan;
        draw_widget_once(&mut cx, &pass, &mut list, &root);
        {
            let heart = root.widget(&cx, ids!(heart));
            let Some(inner) = heart.borrow::<AccentVector>() else {
                panic!("heart missing AccentVector");
            };
            let mut gpu_rgba = [0.0f32; 4];
            assert!(inner.draw_svg.draw_super.draw_vars.get_instance_on_area(
                &cx,
                live_id!(color),
                &mut gpu_rgba
            ));
            assert!(
                (gpu_rgba[0] - cyan.accent_primary.x).abs() < 0.01
                    && (gpu_rgba[1] - cyan.accent_primary.y).abs() < 0.01
                    && (gpu_rgba[2] - cyan.accent_primary.z).abs() < 0.01,
                "heart failed to switch to cyan: got {gpu_rgba:?}, expected {:?}",
                cyan.accent_primary
            );
        }

        // 3. TintVector supports BOTH `draw_svg.color: #xf5f3ee` AND `tint: #xc6c2bc`,
        //    plus untinted default sentinel (`x < 0.0`) AND runtime `set_vector_tint`.
        let expected_light = srgb(0xf5f3ee);
        {
            let chev = root.widget(&cx, ids!(chev_light));
            let Some(inner) = chev.borrow::<TintVector>() else {
                panic!("chev_light missing TintVector");
            };
            let mut gpu_rgba = [0.0f32; 4];
            assert!(inner.draw_svg.draw_super.draw_vars.get_instance_on_area(
                &cx,
                live_id!(color),
                &mut gpu_rgba
            ));
            assert!(
                (gpu_rgba[0] - expected_light.x).abs() < 0.01
                    && (gpu_rgba[1] - expected_light.y).abs() < 0.01
                    && (gpu_rgba[2] - expected_light.z).abs() < 0.01,
                "IconChevronDown draw_svg.color failed: got {gpu_rgba:?}"
            );
        }
        let expected_muted = srgb(0xc6c2bc);
        for muted_id in [ids!(dots_muted), ids!(dock_home)] {
            let icon = root.widget(&cx, muted_id);
            let Some(inner) = icon.borrow::<TintVector>() else {
                panic!("{muted_id:?} missing TintVector");
            };
            let mut gpu_rgba = [0.0f32; 4];
            assert!(inner.draw_svg.draw_super.draw_vars.get_instance_on_area(
                &cx,
                live_id!(color),
                &mut gpu_rgba
            ));
            assert!(
                (gpu_rgba[0] - expected_muted.x).abs() < 0.01
                    && (gpu_rgba[1] - expected_muted.y).abs() < 0.01
                    && (gpu_rgba[2] - expected_muted.z).abs() < 0.01,
                "{muted_id:?} tint failed: got {gpu_rgba:?}"
            );
        }
        {
            let def = root.widget(&cx, ids!(chev_default));
            let Some(inner) = def.borrow::<TintVector>() else {
                panic!("chev_default missing TintVector");
            };
            let mut gpu_rgba = [0.0f32; 4];
            assert!(inner.draw_svg.draw_super.draw_vars.get_instance_on_area(
                &cx,
                live_id!(color),
                &mut gpu_rgba
            ));
            assert!(
                gpu_rgba[0] < 0.0,
                "untinted TintVector must keep sentinel x < 0.0 so Monolith authored colors stay intact: {gpu_rgba:?}"
            );
        }

        // Runtime `set_vector_tint` updates the area instance immediately.
        let emerald = srgb(0x1ed760);
        let chev_default_ref = root.widget(&cx, ids!(chev_default));
        set_vector_tint(&mut cx, chev_default_ref, emerald);
        {
            let def = root.widget(&cx, ids!(chev_default));
            let Some(inner) = def.borrow::<TintVector>() else {
                panic!("chev_default missing TintVector");
            };
            let mut gpu_rgba = [0.0f32; 4];
            assert!(inner.draw_svg.draw_super.draw_vars.get_instance_on_area(
                &cx,
                live_id!(color),
                &mut gpu_rgba
            ));
            assert!(
                (gpu_rgba[0] - emerald.x).abs() < 0.01
                    && (gpu_rgba[1] - emerald.y).abs() < 0.01
                    && (gpu_rgba[2] - emerald.z).abs() < 0.01,
                "set_vector_tint failed to update GPU area instance: {gpu_rgba:?}"
            );
        }

        let err_after = makepad_platform::shader_error::take();
        assert!(err_after.is_none(), "shader error after vector tint update: {err_after:?}");
        render_snapshot().write().palette = prev_palette;
    }

    #[test]
    fn classic_nav_icons_and_empty_row_vinyl_tint_live_without_stale_orange() {
        let _guard = crate::state::snapshot_test_guard();
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();

        let prev_palette = render_snapshot().read().palette;
        let crimson = ThemePalette::liquid_glass("crimson", "graphite");
        render_snapshot().write().palette = crimson;

        let root = cx.with_vm(|vm| {
            makepad_widgets::script_mod(vm);
            crate::theme::script_mod(vm);
            crate::widgets::touch_pad::script_mod(vm);
            crate::widgets::seek_bar::script_mod(vm);
            super::script_mod(vm);
            super::classic::script_mod(vm);
            let _ = makepad_platform::shader_error::take();
            let val = script_eval!(vm, {
                use mod.prelude.widgets.*
                use mod.widgets.*
                View{
                    width: 200 height: 200 flow: Down
                    lg_home := ClassicIconHomeOff{ width: 20 height: 20 draw_svg.color: #xc6c2bc }
                    lg_search := ClassicIconSearchOff{ width: 19 height: 19 draw_svg.color: #xc6c2bc }
                    lg_lib := ClassicIconLibraryOff{ width: 20 height: 20 draw_svg.color: #xc6c2bc }
                    lg_jam := ClassicIconJamOff{ width: 20 height: 20 draw_svg.color: #xc6c2bc }
                    lg_set := ClassicIconSlidersOff{ width: 20 height: 20 draw_svg.color: #xc6c2bc }
                    classic_home_untinted := ClassicIconHomeOff{}
                    classic_home_on_untinted := ClassicIconHomeOn{}
                    empty := EmptyRow{}
                }
            });
            WidgetRef::script_from_value(vm, val)
        });

        let pass = DrawPass::new(&mut cx);
        let mut list = DrawList2d::new(&mut cx);
        draw_widget_once(&mut cx, &pass, &mut list, &root);

        let expected_silver = srgb(0xc6c2bc);
        for id in [
            ids!(lg_home),
            ids!(lg_search),
            ids!(lg_lib),
            ids!(lg_jam),
            ids!(lg_set),
        ] {
            let icon = root.widget(&cx, id);
            let Some(inner) = icon.borrow::<TintVector>() else {
                panic!("{id:?} must instantiate TintVector so draw_svg.color tints on GPU");
            };
            let mut gpu_rgba = [0.0f32; 4];
            assert!(inner.draw_svg.draw_super.draw_vars.get_instance_on_area(
                &cx,
                live_id!(color),
                &mut gpu_rgba
            ));
            assert!(
                (gpu_rgba[0] - expected_silver.x).abs() < 0.01
                    && (gpu_rgba[1] - expected_silver.y).abs() < 0.01
                    && (gpu_rgba[2] - expected_silver.z).abs() < 0.01,
                "{id:?} did not tint to #xc6c2bc: got {gpu_rgba:?}"
            );
        }

        // Classic untinted icons must preserve sentinel x < 0.0 (authored Path colors intact).
        for id in [ids!(classic_home_untinted), ids!(classic_home_on_untinted)] {
            let icon = root.widget(&cx, id);
            let Some(inner) = icon.borrow::<TintVector>() else {
                panic!("{id:?} must instantiate TintVector");
            };
            let mut gpu_rgba = [0.0f32; 4];
            assert!(inner.draw_svg.draw_super.draw_vars.get_instance_on_area(
                &cx,
                live_id!(color),
                &mut gpu_rgba
            ));
            assert!(
                gpu_rgba[0] < 0.0,
                "untinted Classic icon {id:?} must preserve authored color sentinel: got {gpu_rgba:?}"
            );
        }

        // EmptyRow VinylRecord draws crimson immediately and updates to cyan on next draw.
        let mut found_vinyl = false;
        let empty_w = root.widget(&cx, ids!(empty));
        empty_w.children(&mut |_, child| {
            if let Some(v) = child.borrow::<VinylRecord>() {
                found_vinyl = true;
                assert!(
                    (v.draw_bg.accent.x - crimson.accent_primary.x).abs() < 0.01
                        && (v.draw_bg.accent.y - crimson.accent_primary.y).abs() < 0.01
                        && (v.draw_bg.accent.z - crimson.accent_primary.z).abs() < 0.01,
                    "EmptyRow VinylRecord leaked non-crimson accent: {:?}",
                    v.draw_bg.accent
                );
            }
        });
        assert!(found_vinyl, "EmptyRow must contain VinylRecord");

        let cyan = ThemePalette::liquid_glass("cyber", "graphite");
        render_snapshot().write().palette = cyan;
        draw_widget_once(&mut cx, &pass, &mut list, &root);
        empty_w.children(&mut |_, child| {
            if let Some(v) = child.borrow::<VinylRecord>() {
                assert!(
                    (v.draw_bg.accent.x - cyan.accent_primary.x).abs() < 0.01
                        && (v.draw_bg.accent.y - cyan.accent_primary.y).abs() < 0.01
                        && (v.draw_bg.accent.z - cyan.accent_primary.z).abs() < 0.01,
                    "EmptyRow VinylRecord did not recolor live to cyan: {:?}",
                    v.draw_bg.accent
                );
            }
        });

        render_snapshot().write().palette = prev_palette;
    }
}
