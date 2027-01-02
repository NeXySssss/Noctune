//! Design tokens, Makepad half-radius geometry contract, and resolved theme palettes.

use makepad_widgets::*;
use noctune_cache::palette::{ACCENT_PRESETS, BG_PRESETS};

/// Minimum interactive touch target size in logical density-independent points.
pub const MIN_TOUCH_DP: f64 = 48.0;

/// Makepad's text layouter (`makepad-draw/src/text/layouter.rs`) treats `font_size` as
/// typographic points (72 pt/in) and scales to logical pixels (96 lpx/in = Android dp)
/// by `96.0 / 72.0 = 4/3`.
pub const MAKEPAD_PT_TO_DP: f64 = 96.0 / 72.0;

/// Minimum visual text size in logical density-independent pixels (dp / lpx).
pub const MIN_FONT_DP: f64 = 11.0;

/// Convert desired visual text size in dp (lpx) into Makepad `font_size` in points.
pub const fn dp_to_font_pt(dp: f64) -> f64 {
    dp * 72.0 / 96.0
}

/// Minimum Makepad `font_size` (in pt) that still renders at `>= MIN_FONT_DP` dp.
pub const MIN_FONT_PT: f64 = dp_to_font_pt(MIN_FONT_DP);

/// Makepad's `Sdf2d::box` renders corners of `2.0 * border_radius` logical points.
/// Convert a desired visual corner radius in points into the corresponding SDF `border_radius`.
pub const fn half_radius(visual_pt: f64) -> f64 {
    visual_pt * 0.5
}

pub const RADIUS_CARD: f64 = half_radius(14.0);
pub const RADIUS_INPUT: f64 = half_radius(12.0);
pub const RADIUS_BUTTON: f64 = half_radius(16.0);
pub const RADIUS_PILL: f64 = half_radius(24.0);
pub const RADIUS_THUMB: f64 = half_radius(10.0);
pub const RADIUS_ART_SM: f64 = half_radius(8.0);
pub const RADIUS_ART_LG: f64 = half_radius(16.0);
/// Floating Liquid Glass dock visual corner radius (28 dp, within the 26-30 dp spec).
pub const RADIUS_DOCK: f64 = half_radius(28.0);

pub const fn srgb(rgb: u32) -> Vec4f {
    Vec4f {
        x: ((rgb >> 16) & 0xff) as f32 / 255.0,
        y: ((rgb >> 8) & 0xff) as f32 / 255.0,
        z: (rgb & 0xff) as f32 / 255.0,
        w: 1.0,
    }
}

pub const fn srgba(rgb: u32, alpha: f32) -> Vec4f {
    Vec4f {
        x: ((rgb >> 16) & 0xff) as f32 / 255.0,
        y: ((rgb >> 8) & 0xff) as f32 / 255.0,
        z: (rgb & 0xff) as f32 / 255.0,
        w: alpha,
    }
}

pub const fn mix_hex(a: u32, b: u32, t: f32) -> u32 {
    let t = if t < 0.0 {
        0.0
    } else if t > 1.0 {
        1.0
    } else {
        t
    };
    let ar = ((a >> 16) & 0xff) as f32;
    let ag = ((a >> 8) & 0xff) as f32;
    let ab = (a & 0xff) as f32;
    let br = ((b >> 16) & 0xff) as f32;
    let bg = ((b >> 8) & 0xff) as f32;
    let bb = (b & 0xff) as f32;
    let r = (ar + (br - ar) * t + 0.5) as u32;
    let g = (ag + (bg - ag) * t + 0.5) as u32;
    let bl = (ab + (bb - ab) * t + 0.5) as u32;
    (r << 16) | (g << 8) | bl
}

fn srgb_channel_to_linear(channel: u8) -> f32 {
    let v = f32::from(channel) / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

pub fn relative_luminance(rgb: u32) -> f32 {
    let r = srgb_channel_to_linear(((rgb >> 16) & 0xff) as u8);
    let g = srgb_channel_to_linear(((rgb >> 8) & 0xff) as u8);
    let b = srgb_channel_to_linear((rgb & 0xff) as u8);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

pub fn wcag_contrast_ratio(fg_rgb: u32, bg_rgb: u32) -> f32 {
    let l1 = relative_luminance(fg_rgb);
    let l2 = relative_luminance(bg_rgb);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

/// Choose dark or light foreground ink maximizing WCAG 2.1 contrast against `bg_rgb`.
pub fn contrast_ink(bg_rgb: u32) -> u32 {
    const DARK_INK: u32 = 0x08080a;
    const LIGHT_INK: u32 = 0xffffff;
    if wcag_contrast_ratio(DARK_INK, bg_rgb) >= wcag_contrast_ratio(LIGHT_INK, bg_rgb) {
        DARK_INK
    } else {
        LIGHT_INK
    }
}

/// Lift `fg_rgb` toward white until it meets `min_ratio` WCAG 2.1 contrast against `bg_rgb`.
pub fn ensure_contrast_aa(fg_rgb: u32, bg_rgb: u32, min_ratio: f32) -> u32 {
    if wcag_contrast_ratio(fg_rgb, bg_rgb) >= min_ratio {
        return fg_rgb;
    }
    let mut lo = 0.0f32;
    let mut hi = 1.0f32;
    for _ in 0..18 {
        let mid = (lo + hi) * 0.5;
        let candidate = mix_hex(fg_rgb, 0xffffff, mid);
        if wcag_contrast_ratio(candidate, bg_rgb) >= min_ratio {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    mix_hex(fg_rgb, 0xffffff, hi)
}

/// Alpha-composite `fg_rgb` at `fg_alpha` over opaque `bg_rgb` in sRGB space.
pub const fn composite_srgb(fg_rgb: u32, fg_alpha: f32, bg_rgb: u32) -> u32 {
    mix_hex(bg_rgb, fg_rgb, fg_alpha)
}

/// Glass material palette for Noctune Mobile Liquid Glass panels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MobileGlassPalette {
    pub regular_tint_hex: u32,
    pub regular_tint_alpha: f32,
    pub regular_adaptive_boost: f32,
    pub regular_tint: Vec4f,
    pub sheet_tint_hex: u32,
    pub sheet_tint_alpha: f32,
    pub sheet_adaptive_boost: f32,
    pub sheet_tint: Vec4f,
    pub clear_scrim_hex: u32,
    pub clear_scrim_alpha: f32,
    pub clear_adaptive_boost: f32,
    pub clear_scrim: Vec4f,
    pub clear_rim_top_alpha: f32,
    pub clear_border_alpha: f32,
    pub solid_bg_hex: u32,
    pub solid_bg: Vec4f,
    pub solid_border_hex: u32,
    pub solid_border: Vec4f,
    pub active_pill_bg: Vec4f,
    pub active_pill_border: Vec4f,
    /// Translucent tonal fill for nested cards and rows inside frosted glass sheets.
    pub glass_inner_card_bg: Vec4f,
    /// Hairline border for nested cards and rows inside frosted glass sheets.
    pub glass_inner_card_border: Vec4f,
    /// Inactive segmented capsule fill for Liquid Glass pill controls.
    pub liquid_glass_capsule_bg: Vec4f,
    /// Active segmented capsule fill for Liquid Glass pill controls.
    pub liquid_glass_capsule_active_bg: Vec4f,
    pub inactive_caption_hex: u32,
    pub inactive_caption: Vec4f,
    pub divider_hairline: Vec4f,
    pub rim_top_alpha: f32,
    pub rim_bottom_alpha: f32,
    pub rim_top: Vec4f,
    pub rim_bottom: Vec4f,
}

fn vec4_to_rgb_hex(c: Vec4f) -> u32 {
    let r = (c.x * 255.0 + 0.5).clamp(0.0, 255.0) as u32;
    let g = (c.y * 255.0 + 0.5).clamp(0.0, 255.0) as u32;
    let b = (c.z * 255.0 + 0.5).clamp(0.0, 255.0) as u32;
    (r << 16) | (g << 8) | b
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThemePalette {
    pub accent_id: &'static str,
    pub bg_id: &'static str,
    pub accent_hex: u32,
    pub bg_outer_hex: u32,
    pub on_accent_hex: u32,
    pub bg_outer: Vec4f,
    pub bg_island: Vec4f,
    pub bg_card: Vec4f,
    pub bg_hover: Vec4f,
    pub bg_input: Vec4f,
    pub bg_elevated: Vec4f,
    pub border_subtle: Vec4f,
    pub border_strong: Vec4f,
    pub accent_primary: Vec4f,
    pub accent_hover: Vec4f,
    pub accent_secondary: Vec4f,
    pub accent_surface: Vec4f,
    pub on_accent: Vec4f,
    pub text_primary: Vec4f,
    pub text_secondary: Vec4f,
    pub text_muted: Vec4f,
    pub danger_bg: Vec4f,
    pub danger_fg: Vec4f,
    pub ivory: Vec4f,
    pub mint: Vec4f,
    pub hairline: Vec4f,
    pub hairline_hi: Vec4f,
    pub cta_bg: Vec4f,
    pub cta_fg: Vec4f,
    pub is_liquid_glass: bool,
}

impl Default for ThemePalette {
    fn default() -> Self {
        Self::resolve("amber", "monolith")
    }
}

impl ThemePalette {
    pub fn classic(accent_id: &str, bg_id: &str) -> Self {
        let mut palette = Self::resolve(accent_id, bg_id);
        let base_accent = ACCENT_PRESETS
            .iter()
            .find(|p| p.id == palette.accent_id)
            .map_or(palette.accent_hex, |p| p.primary_hex);
        let (card, hover) = BG_PRESETS
            .iter()
            .find(|p| p.id == palette.bg_id)
            .map_or(
                (vec4_to_rgb_hex(palette.bg_card), vec4_to_rgb_hex(palette.bg_hover)),
                |p| (p.card_hex, p.hover_hex),
            );

        // Keep base Classic literal `srgb(0x...)` assignments first for
        // `scripts/check-mobile-ui.rs`'s static contrast parser, then lift
        // non-monolith tokens via `ensure_contrast_aa` against `hover`.
        palette.border_subtle = srgb(mix_hex(card, 0xffffff, 0.12));
        palette.text_primary = srgb(0xf5f5f7);
        palette.text_secondary = srgb(0xc3bfca);
        palette.text_muted = srgb(0x8e8e9a);
        palette.danger_bg = srgb(0x52282e);
        palette.danger_fg = srgb(0xffdada);

        let accent_hex = if palette.bg_id == "monolith" {
            base_accent
        } else {
            let lifted_primary = ensure_contrast_aa(0xf5f5f7, hover, 4.6);
            let lifted_secondary = ensure_contrast_aa(0xc3bfca, hover, 4.6);
            let lifted_muted = ensure_contrast_aa(0x8e8e9a, hover, 4.6);
            let lifted_danger_fg = ensure_contrast_aa(0xffdada, hover, 4.6);
            if lifted_primary != 0xf5f5f7 {
                palette.text_primary = srgb(lifted_primary);
            }
            if lifted_secondary != 0xc3bfca {
                palette.text_secondary = srgb(lifted_secondary);
            }
            if lifted_muted != 0x8e8e9a {
                palette.text_muted = srgb(lifted_muted);
            }
            if lifted_danger_fg != 0xffdada {
                palette.danger_fg = srgb(lifted_danger_fg);
            }
            ensure_contrast_aa(base_accent, hover, 4.6)
        };

        palette.accent_hex = accent_hex;
        palette.accent_primary = srgb(accent_hex);
        palette.accent_surface = srgb(mix_hex(card, accent_hex, 0.22));
        palette.on_accent_hex = contrast_ink(accent_hex);
        palette.on_accent = srgb(palette.on_accent_hex);
        palette
    }

    pub fn resolve(accent_id: &str, bg_id: &str) -> Self {
        let tone = ACCENT_PRESETS
            .iter()
            .find(|p| p.id == accent_id)
            .unwrap_or(&ACCENT_PRESETS[0]);
        let base = BG_PRESETS
            .iter()
            .find(|p| p.id == bg_id)
            .unwrap_or(&BG_PRESETS[0]);

        if base.id == "monolith" {
            let on_accent_hex = contrast_ink(tone.primary_hex);
            let elevated_hex = mix_hex(base.hover_hex, 0xffffff, 0.06);
            let border_subtle_hex = mix_hex(base.card_hex, 0xffffff, 0.06);
            let border_strong_hex = mix_hex(base.hover_hex, 0xffffff, 0.16);
            let accent_surface_hex = mix_hex(base.card_hex, tone.primary_hex, 0.22);
            return Self {
                accent_id: tone.id,
                bg_id: base.id,
                accent_hex: tone.primary_hex,
                bg_outer_hex: base.outer_hex,
                on_accent_hex,
                bg_outer: srgb(base.outer_hex),
                bg_island: srgb(base.island_hex),
                bg_card: srgb(base.card_hex),
                bg_hover: srgb(base.hover_hex),
                bg_input: srgb(base.input_hex),
                bg_elevated: srgb(elevated_hex),
                border_subtle: srgb(border_subtle_hex),
                border_strong: srgb(border_strong_hex),
                accent_primary: srgb(tone.primary_hex),
                accent_hover: srgb(tone.hover_hex),
                accent_secondary: srgb(tone.secondary_hex),
                accent_surface: srgb(accent_surface_hex),
                on_accent: srgb(on_accent_hex),
                text_primary: srgb(0xf3efe8),
                text_secondary: srgb(0x9c9891),
                text_muted: srgb(0x8a8680),
                danger_bg: srgb(0x291619),
                danger_fg: srgb(0xf06a6a),
                ivory: srgb(0xf3efe8),
                mint: srgb(0x38d9a9),
                hairline: srgba(0xffffff, 0.06),
                hairline_hi: srgba(0xffffff, 0.11),
                cta_bg: srgb(0xf3efe8),
                cta_fg: srgb(0x08080a),
                is_liquid_glass: false,
            };
        }

        let surface_ref = base.hover_hex;
        let accent_hex = ensure_contrast_aa(tone.primary_hex, surface_ref, 4.6);
        let text_primary_hex = ensure_contrast_aa(0xf3efe8, surface_ref, 4.6);
        let text_secondary_hex = ensure_contrast_aa(0x9c9891, surface_ref, 4.6);
        let text_muted_hex = ensure_contrast_aa(0x8a8680, surface_ref, 4.6);
        let danger_fg_hex = ensure_contrast_aa(0xf06a6a, surface_ref, 4.6);

        let on_accent_hex = contrast_ink(accent_hex);
        let elevated_hex = mix_hex(base.hover_hex, 0xffffff, 0.06);
        let border_subtle_hex = mix_hex(base.card_hex, 0xffffff, 0.06);
        let border_strong_hex = mix_hex(base.hover_hex, 0xffffff, 0.16);
        let accent_surface_hex = mix_hex(base.card_hex, accent_hex, 0.22);

        Self {
            accent_id: tone.id,
            bg_id: base.id,
            accent_hex,
            bg_outer_hex: base.outer_hex,
            on_accent_hex,
            bg_outer: srgb(base.outer_hex),
            bg_island: srgb(base.island_hex),
            bg_card: srgb(base.card_hex),
            bg_hover: srgb(base.hover_hex),
            bg_input: srgb(base.input_hex),
            bg_elevated: srgb(elevated_hex),
            border_subtle: srgb(border_subtle_hex),
            border_strong: srgb(border_strong_hex),
            accent_primary: srgb(accent_hex),
            accent_hover: srgb(tone.hover_hex),
            accent_secondary: srgb(tone.secondary_hex),
            accent_surface: srgb(accent_surface_hex),
            on_accent: srgb(on_accent_hex),
            text_primary: srgb(text_primary_hex),
            text_secondary: srgb(text_secondary_hex),
            text_muted: srgb(text_muted_hex),
            danger_bg: srgb(0x291619),
            danger_fg: srgb(danger_fg_hex),
            ivory: srgb(0xf3efe8),
            mint: srgb(0x38d9a9),
            hairline: srgba(0xffffff, 0.06),
            hairline_hi: srgba(0xffffff, 0.11),
            cta_bg: srgb(0xf3efe8),
            cta_fg: srgb(0x08080a),
            is_liquid_glass: false,
        }
    }

    pub fn liquid_glass(accent_id: &str, bg_id: &str) -> Self {
        let tone = ACCENT_PRESETS
            .iter()
            .find(|p| p.id == accent_id)
            .unwrap_or(&ACCENT_PRESETS[0]);
        let base = BG_PRESETS
            .iter()
            .find(|p| p.id == bg_id)
            .unwrap_or(&BG_PRESETS[2]); // default to "graphite"

        // Refined Apple iOS 26 OLED dark ambient palette: luminous midnight-slate canvas
        // with clear tonal hierarchy across elevated cards and pill surfaces (never flat #08080a).
        let (outer_hex, island_hex, card_hex, hover_hex, input_hex) = match base.id {
            "monolith" | "obsidian" => (0x101420, 0x181e2e, 0x20283b, 0x293248, 0x232b3f),
            "graphite" => (0x121520, 0x1a1f2e, 0x22283a, 0x2b3246, 0x252c3e),
            _ => (
                mix_hex(base.outer_hex, base.island_hex, 0.55),
                mix_hex(base.island_hex, base.card_hex, 0.45),
                mix_hex(base.card_hex, 0xffffff, 0.04),
                mix_hex(base.hover_hex, 0xffffff, 0.04),
                mix_hex(base.input_hex, 0xffffff, 0.04),
            ),
        };

        let solid_bg_hex = mix_hex(island_hex, 0xffffff, 0.05);
        // Pick the lightest card/hover/solid surface so AA checks hold across every container.
        let surface_ref = if relative_luminance(solid_bg_hex) > relative_luminance(hover_hex) {
            solid_bg_hex
        } else {
            hover_hex
        };

        let accent_hex = ensure_contrast_aa(tone.primary_hex, surface_ref, 4.6);
        let text_primary_hex = ensure_contrast_aa(0xf5f3ee, surface_ref, 7.0);
        let text_secondary_hex = ensure_contrast_aa(0xc8c4be, surface_ref, 4.6);
        let text_muted_hex = ensure_contrast_aa(0x9e9a94, surface_ref, 4.6);
        let danger_fg_hex = ensure_contrast_aa(0xf27474, surface_ref, 4.6);

        let on_accent_hex = contrast_ink(accent_hex);
        let elevated_hex = mix_hex(hover_hex, 0xffffff, 0.06);
        let border_subtle_hex = mix_hex(card_hex, 0xffffff, 0.12);
        let border_strong_hex = mix_hex(hover_hex, 0xffffff, 0.22);
        let accent_surface_hex = mix_hex(card_hex, accent_hex, 0.24);

        Self {
            accent_id: tone.id,
            bg_id: base.id,
            accent_hex,
            bg_outer_hex: outer_hex,
            on_accent_hex,
            bg_outer: srgb(outer_hex),
            bg_island: srgb(island_hex),
            bg_card: srgb(card_hex),
            bg_hover: srgb(hover_hex),
            bg_input: srgb(input_hex),
            bg_elevated: srgb(elevated_hex),
            border_subtle: srgb(border_subtle_hex),
            border_strong: srgb(border_strong_hex),
            accent_primary: srgb(accent_hex),
            accent_hover: srgb(tone.hover_hex),
            accent_secondary: srgb(tone.secondary_hex),
            accent_surface: srgb(accent_surface_hex),
            on_accent: srgb(on_accent_hex),
            text_primary: srgb(text_primary_hex),
            text_secondary: srgb(text_secondary_hex),
            text_muted: srgb(text_muted_hex),
            danger_bg: srgb(0x2e171b),
            danger_fg: srgb(danger_fg_hex),
            ivory: srgb(0xf5f3ee),
            mint: srgb(0x38d9a9),
            hairline: srgba(0xffffff, 0.10),
            hairline_hi: srgba(0xffffff, 0.16),
            cta_bg: srgb(0xf5f3ee),
            cta_fg: srgb(outer_hex),
            is_liquid_glass: true,
        }
    }

    /// Resolve calibrated Regular / Sheet / Clear / Solid glass tokens for this palette.
    pub fn glass_palette(&self) -> MobileGlassPalette {
        let island_hex = vec4_to_rgb_hex(self.bg_island);
        // Luminous dark-frosted glass backing: visibly translucent (~52% dock / ~60% sheet) over
        // dark & colorful covers so blurred artwork refracts and glows softly through the glass,
        // while smooth adaptive boost over pure #FFFFFF preserves WCAG AA (>= 4.5:1 / primary >= 7.0:1).
        let regular_tint_hex = mix_hex(island_hex, 0x0a0d16, 0.62);
        let regular_tint_alpha = 0.34_f32;
        let regular_adaptive_boost = 0.42_f32;
        let sheet_tint_hex = mix_hex(island_hex, 0x0b0e18, 0.58);
        let sheet_tint_alpha = 0.46_f32;
        let sheet_adaptive_boost = 0.32_f32;
        let clear_scrim_hex = 0x0a0d16;
        let clear_scrim_alpha = 0.16_f32;
        let clear_adaptive_boost = 0.36_f32;
        let clear_rim_top_alpha = 0.38_f32;
        let clear_border_alpha = 0.14_f32;
        let solid_bg_hex = mix_hex(island_hex, 0xffffff, 0.05);
        let solid_border_hex = mix_hex(solid_bg_hex, 0xffffff, 0.14);
        let worst_regular_alpha = (regular_tint_alpha + regular_adaptive_boost).clamp(0.0, 0.92);
        let worst_regular_bg = composite_srgb(regular_tint_hex, worst_regular_alpha, 0xffffff);
        let inactive_caption_hex = ensure_contrast_aa(0xc6c2bc, worst_regular_bg, 4.6);
        let rim_top_alpha = 0.30_f32;
        let rim_bottom_alpha = 0.16_f32;

        MobileGlassPalette {
            regular_tint_hex,
            regular_tint_alpha,
            regular_adaptive_boost,
            regular_tint: srgba(regular_tint_hex, regular_tint_alpha),
            sheet_tint_hex,
            sheet_tint_alpha,
            sheet_adaptive_boost,
            sheet_tint: srgba(sheet_tint_hex, sheet_tint_alpha),
            clear_scrim_hex,
            clear_scrim_alpha,
            clear_adaptive_boost,
            clear_scrim: srgba(clear_scrim_hex, clear_scrim_alpha),
            clear_rim_top_alpha,
            clear_border_alpha,
            solid_bg_hex,
            solid_bg: srgb(solid_bg_hex),
            solid_border_hex,
            solid_border: srgb(solid_border_hex),
            active_pill_bg: srgba(0xffffff, 0.15),
            active_pill_border: srgba(0xffffff, 0.20),
            glass_inner_card_bg: srgba(0xffffff, 0.085),
            glass_inner_card_border: srgba(0xffffff, 0.14),
            liquid_glass_capsule_bg: srgba(0xffffff, 0.09),
            liquid_glass_capsule_active_bg: srgba(self.accent_hex, 0.24),
            inactive_caption_hex,
            inactive_caption: srgb(inactive_caption_hex),
            divider_hairline: srgba(0xffffff, 0.12),
            rim_top_alpha,
            rim_bottom_alpha,
            rim_top: srgba(0xffffff, rim_top_alpha),
            rim_bottom: srgba(0xffffff, rim_bottom_alpha),
        }
    }

    pub fn key(&self) -> (u32, u32) {
        (self.accent_hex, self.bg_outer_hex)
    }
}

script_mod! {
    mod.noctune = {
        min_touch: 48.0
        radius_card: 7.0
        radius_input: 6.0
        radius_button: 8.0
        radius_pill: 12.0
        radius_thumb: 5.0
        radius_art_sm: 4.0
        radius_art_lg: 8.0
        bg_outer: #x08080a
        bg_island: #x08080a
        bg_card: #x111114
        bg_hover: #x18181c
        bg_input: #x18181c
        border_subtle: #x1f1f22
        border_strong: #x3d3d40
        accent_primary: #xff6b2c
        on_accent: #x08080a
        text_primary: #xf3efe8
        text_secondary: #x9c9891
        text_muted: #x8a8680
        danger_bg: #x291619
        danger_fg: #xf06a6a
        ivory: #xf3efe8
        mint: #x38d9a9
        hairline: #xffffff0f
        hairline_hi: #xffffff1c
        cta_bg: #xf3efe8
        cta_fg: #x08080a
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_radius_tokens_match_double_sdf_rule() {
        assert_eq!(half_radius(14.0), RADIUS_CARD);
        assert_eq!(half_radius(12.0), RADIUS_INPUT);
        assert_eq!(half_radius(16.0), RADIUS_BUTTON);
        assert_eq!(half_radius(24.0), RADIUS_PILL);
        assert_eq!(half_radius(10.0), RADIUS_THUMB);
        assert_eq!(half_radius(8.0), RADIUS_ART_SM);
        assert_eq!(half_radius(16.0), RADIUS_ART_LG);
        assert_eq!(MIN_TOUCH_DP, 48.0);
        assert!((MIN_FONT_PT * MAKEPAD_PT_TO_DP - MIN_FONT_DP).abs() < 1e-6);
        assert!((dp_to_font_pt(14.0) - 10.5).abs() < 1e-6);
    }

    #[test]
    fn all_presets_meet_wcag_aa_on_accent_contrast() {
        for accent in ACCENT_PRESETS {
            for bg in BG_PRESETS {
                let p = ThemePalette::resolve(accent.id, bg.id);
                let ratio = wcag_contrast_ratio(p.on_accent_hex, p.accent_hex);
                assert!(
                    ratio >= 4.5,
                    "preset {}/{} contrast too low: {:.2}",
                    accent.id,
                    bg.id,
                    ratio
                );
            }
        }
    }

    #[test]
    fn dark_accent_selects_white_ink() {
        assert_eq!(contrast_ink(0x221144), 0xffffff);
        assert_eq!(contrast_ink(0xffcc00), 0x08080a);
    }

    #[test]
    fn unknown_preset_falls_back_cleanly() {
        let p = ThemePalette::resolve("nonexistent", "unknown");
        assert_eq!(p.accent_id, ACCENT_PRESETS[0].id);
        assert_eq!(p.bg_id, BG_PRESETS[0].id);
    }

    #[test]
    fn all_resolved_palette_tokens_are_finite_with_optimal_ink_and_valid_borders() {
        for accent in ACCENT_PRESETS {
            for bg in BG_PRESETS {
                let p = ThemePalette::resolve(accent.id, bg.id);
                let alt_ink = if p.on_accent_hex == 0xffffff {
                    0x08080a
                } else {
                    0xffffff
                };
                assert!(
                    wcag_contrast_ratio(p.on_accent_hex, p.accent_hex)
                        >= wcag_contrast_ratio(alt_ink, p.accent_hex)
                );
                for c in [
                    p.bg_outer,
                    p.bg_island,
                    p.bg_card,
                    p.bg_hover,
                    p.bg_input,
                    p.bg_elevated,
                    p.border_subtle,
                    p.border_strong,
                    p.accent_primary,
                    p.accent_hover,
                    p.accent_secondary,
                    p.accent_surface,
                    p.on_accent,
                    p.text_primary,
                    p.text_secondary,
                    p.text_muted,
                    p.danger_bg,
                    p.danger_fg,
                    p.ivory,
                    p.mint,
                    p.hairline,
                    p.hairline_hi,
                    p.cta_bg,
                    p.cta_fg,
                ] {
                    assert!(
                        c.x.is_finite()
                            && c.y.is_finite()
                            && c.z.is_finite()
                            && c.w.is_finite()
                            && (0.0..=1.0).contains(&c.x)
                            && (0.0..=1.0).contains(&c.y)
                            && (0.0..=1.0).contains(&c.z)
                            && (0.0..=1.0).contains(&c.w)
                    );
                }
                assert_ne!(p.border_subtle, p.bg_card);
                assert_ne!(p.border_strong, p.bg_hover);
                assert!(p.border_strong.x >= p.border_subtle.x);
                assert!(p.border_strong.y >= p.border_subtle.y);
                assert!(p.border_strong.z >= p.border_subtle.z);
                assert!(wcag_contrast_ratio(0xf3efe8, bg.card_hex) >= 10.0);
                assert!(wcag_contrast_ratio(0xf06a6a, 0x291619) >= 5.0);
            }
        }
        for fg in [0xf3efe8, 0x9c9891, 0x8a8680, 0xff6b2c, 0x38d9a9, 0xf06a6a] {
            assert!(wcag_contrast_ratio(fg, 0x08080a) >= 5.0);
            assert!(wcag_contrast_ratio(fg, 0x111114) >= 5.0);
        }
    }

    fn vec4_to_rgb(c: Vec4f) -> u32 {
        let r = (c.x * 255.0 + 0.5).clamp(0.0, 255.0) as u32;
        let g = (c.y * 255.0 + 0.5).clamp(0.0, 255.0) as u32;
        let b = (c.z * 255.0 + 0.5).clamp(0.0, 255.0) as u32;
        (r << 16) | (g << 8) | b
    }

    #[test]
    fn all_presets_meet_wcag_aa_across_all_surfaces_and_monolith_tokens_exact() {
        let mono = ThemePalette::resolve("amber", "monolith");
        assert_eq!(vec4_to_rgb(mono.text_primary), 0xf3efe8);
        assert_eq!(vec4_to_rgb(mono.text_secondary), 0x9c9891);
        assert_eq!(vec4_to_rgb(mono.text_muted), 0x8a8680);
        assert_eq!(vec4_to_rgb(mono.danger_fg), 0xf06a6a);
        assert_eq!(vec4_to_rgb(mono.accent_primary), 0xff6b2c);

        for accent in ACCENT_PRESETS {
            for bg in BG_PRESETS {
                let p = ThemePalette::resolve(accent.id, bg.id);
                let surfaces = if bg.id == "monolith" {
                    vec![bg.outer_hex, bg.card_hex]
                } else {
                    vec![bg.outer_hex, bg.card_hex, bg.hover_hex]
                };
                let min_ratio = if bg.id == "monolith" && accent.id == "amber" {
                    5.0
                } else {
                    4.5
                };
                for surface in surfaces {
                    for (name, color) in [
                        ("text_primary", p.text_primary),
                        ("text_secondary", p.text_secondary),
                        ("text_muted", p.text_muted),
                        ("danger_fg", p.danger_fg),
                    ] {
                        let ratio = wcag_contrast_ratio(vec4_to_rgb(color), surface);
                        assert!(
                            ratio >= min_ratio,
                            "{}/{} {name} on {surface:#08x} ratio {ratio:.2} < {min_ratio}",
                            accent.id,
                            bg.id
                        );
                    }
                    if bg.id != "monolith" {
                        let accent_ratio = wcag_contrast_ratio(p.accent_hex, surface);
                        assert!(
                            accent_ratio >= 4.5,
                            "{}/{} accent_primary on {surface:#08x} ratio {accent_ratio:.2} < 4.5",
                            accent.id,
                            bg.id
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn liquid_glass_palette_meets_wcag_aa_including_white_backdrop() {
        assert_eq!(half_radius(28.0), RADIUS_DOCK);
        for accent in ACCENT_PRESETS {
            for bg in BG_PRESETS {
                let p = ThemePalette::liquid_glass(accent.id, bg.id);
                let glass = p.glass_palette();

                // Liquid Glass never crushes the outer backdrop to pure black and stays
                // distinctly separated from Monolith's #08080a OLED canvas.
                assert!(p.is_liquid_glass);
                assert_ne!(p.bg_outer_hex, 0x000000);
                assert_ne!(p.bg_outer_hex, 0x08080a);
                // Spec ranges for millkivey/liquid-glass optical alphas, directional rims, and inner tokens.
                assert!((0.30..=0.38).contains(&glass.regular_tint_alpha));
                assert!((0.42..=0.50).contains(&glass.sheet_tint_alpha));
                assert!((0.12..=0.20).contains(&glass.clear_scrim_alpha));
                assert!((0.26..=0.34).contains(&glass.rim_top_alpha));
                assert!((0.12..=0.20).contains(&glass.rim_bottom_alpha));
                assert!((0.34..=0.42).contains(&glass.clear_rim_top_alpha));
                assert!((0.12..=0.16).contains(&glass.clear_border_alpha));
                assert!(glass.glass_inner_card_bg.w > 0.05 && glass.glass_inner_card_bg.w < 0.15);
                assert!(glass.glass_inner_card_border.w > 0.10 && glass.glass_inner_card_border.w < 0.20);
                assert!(glass.liquid_glass_capsule_bg.w > 0.05 && glass.liquid_glass_capsule_bg.w < 0.16);
                assert!(glass.liquid_glass_capsule_active_bg.w > 0.18 && glass.liquid_glass_capsule_active_bg.w < 0.35);

                // on_accent >= 4.5:1
                let on_accent_ratio = wcag_contrast_ratio(p.on_accent_hex, p.accent_hex);
                assert!(
                    on_accent_ratio >= 4.5,
                    "LG {}/{} on_accent ratio {on_accent_ratio:.2} < 4.5",
                    accent.id,
                    bg.id
                );

                // text_primary, text_secondary, text_muted >= 4.5:1 on bg_card, bg_hover, solid_bg_hex.
                for (sname, surface) in [
                    ("bg_card", vec4_to_rgb(p.bg_card)),
                    ("bg_hover", vec4_to_rgb(p.bg_hover)),
                    ("solid_bg", glass.solid_bg_hex),
                ] {
                    for (tname, color) in [
                        ("text_primary", p.text_primary),
                        ("text_secondary", p.text_secondary),
                        ("text_muted", p.text_muted),
                    ] {
                        let ratio = wcag_contrast_ratio(vec4_to_rgb(color), surface);
                        assert!(
                            ratio >= 4.5,
                            "LG {}/{} {tname} on {sname} ({surface:#08x}) ratio {ratio:.2} < 4.5",
                            accent.id,
                            bg.id
                        );
                    }
                }

                // Worst-case Regular tint (base + adaptive boost) composited over pure white #FFFFFF.
                let worst_regular_alpha =
                    (glass.regular_tint_alpha + glass.regular_adaptive_boost).clamp(0.0, 0.92);
                let worst_bg =
                    composite_srgb(glass.regular_tint_hex, worst_regular_alpha, 0xffffff);
                let primary_on_white = wcag_contrast_ratio(vec4_to_rgb(p.text_primary), worst_bg);
                let secondary_on_white =
                    wcag_contrast_ratio(vec4_to_rgb(p.text_secondary), worst_bg);
                let inactive_on_white =
                    wcag_contrast_ratio(glass.inactive_caption_hex, worst_bg);
                assert!(
                    primary_on_white >= 7.0,
                    "LG {}/{} text_primary on white-backed Regular ({worst_bg:#08x}) ratio {primary_on_white:.2} < 7.0",
                    accent.id,
                    bg.id
                );
                assert!(
                    secondary_on_white >= 4.5,
                    "LG {}/{} text_secondary on white-backed Regular ({worst_bg:#08x}) ratio {secondary_on_white:.2} < 4.5",
                    accent.id,
                    bg.id
                );
                assert!(
                    inactive_on_white >= 4.5,
                    "LG {}/{} inactive_caption on white-backed Regular ({worst_bg:#08x}) ratio {inactive_on_white:.2} < 4.5",
                    accent.id,
                    bg.id
                );

                // Worst-case Sheet tint (base + adaptive boost) composited over pure white #FFFFFF.
                let worst_sheet_alpha =
                    (glass.sheet_tint_alpha + glass.sheet_adaptive_boost).clamp(0.0, 0.92);
                let worst_sheet_bg =
                    composite_srgb(glass.sheet_tint_hex, worst_sheet_alpha, 0xffffff);
                let sheet_primary =
                    wcag_contrast_ratio(vec4_to_rgb(p.text_primary), worst_sheet_bg);
                let sheet_secondary =
                    wcag_contrast_ratio(vec4_to_rgb(p.text_secondary), worst_sheet_bg);
                assert!(
                    sheet_primary >= 7.0,
                    "LG {}/{} text_primary on white-backed Sheet ({worst_sheet_bg:#08x}) ratio {sheet_primary:.2} < 7.0",
                    accent.id,
                    bg.id
                );
                assert!(
                    sheet_secondary >= 4.5,
                    "LG {}/{} text_secondary on white-backed Sheet ({worst_sheet_bg:#08x}) ratio {sheet_secondary:.2} < 4.5",
                    accent.id,
                    bg.id
                );

                // Clear scrim (base + adaptive boost) over pure white #FFFFFF keeps icons >= 3.0:1 AA.
                let clear_worst_alpha =
                    (glass.clear_scrim_alpha + glass.clear_adaptive_boost).clamp(0.0, 0.92);
                let clear_worst =
                    composite_srgb(glass.clear_scrim_hex, clear_worst_alpha, 0xffffff);
                let clear_icon_ratio = wcag_contrast_ratio(0xf5f3ee, clear_worst);
                assert!(
                    clear_icon_ratio >= 3.0,
                    "LG clear scrim white icon ratio {clear_icon_ratio:.2} < 3.0"
                );
            }
        }
    }

    #[test]
    fn classic_palette_meets_wcag_aa_and_syncs_accent_surface() {
        let mono = ThemePalette::classic("amber", "monolith");
        assert!(!mono.is_liquid_glass);
        assert_eq!(vec4_to_rgb(mono.text_primary), 0xf5f5f7);
        assert_eq!(vec4_to_rgb(mono.text_secondary), 0xc3bfca);
        assert_eq!(vec4_to_rgb(mono.text_muted), 0x8e8e9a);
        assert_eq!(vec4_to_rgb(mono.danger_bg), 0x52282e);
        assert_eq!(vec4_to_rgb(mono.danger_fg), 0xffdada);
        assert_eq!(mono.accent_hex, 0xff6b2c);
        assert_eq!(vec4_to_rgb(mono.accent_primary), 0xff6b2c);

        for accent in ACCENT_PRESETS {
            for bg in BG_PRESETS {
                let p = ThemePalette::classic(accent.id, bg.id);
                assert!(!p.is_liquid_glass);
                assert_eq!(vec4_to_rgb(p.accent_primary), p.accent_hex);
                assert_eq!(
                    vec4_to_rgb(p.accent_surface),
                    mix_hex(bg.card_hex, p.accent_hex, 0.22),
                    "classic {}/{} accent_surface out of sync with accent_primary",
                    accent.id,
                    bg.id
                );

                let on_accent_ratio = wcag_contrast_ratio(p.on_accent_hex, p.accent_hex);
                assert!(
                    on_accent_ratio >= 4.5,
                    "classic {}/{} on_accent ratio {on_accent_ratio:.2} < 4.5",
                    accent.id,
                    bg.id
                );
                let alt_ink = if p.on_accent_hex == 0xffffff {
                    0x08080a
                } else {
                    0xffffff
                };
                assert!(
                    on_accent_ratio >= wcag_contrast_ratio(alt_ink, p.accent_hex),
                    "classic {}/{} on_accent ink is suboptimal",
                    accent.id,
                    bg.id
                );

                let danger_ratio =
                    wcag_contrast_ratio(vec4_to_rgb(p.danger_fg), vec4_to_rgb(p.danger_bg));
                assert!(
                    danger_ratio >= 4.5,
                    "classic {}/{} danger_fg on danger_bg ratio {danger_ratio:.2} < 4.5",
                    accent.id,
                    bg.id
                );

                let surfaces = if bg.id == "monolith" {
                    vec![bg.outer_hex, bg.card_hex]
                } else {
                    vec![bg.outer_hex, bg.card_hex, bg.hover_hex]
                };
                for surface in surfaces {
                    for (name, color) in [
                        ("text_primary", p.text_primary),
                        ("text_secondary", p.text_secondary),
                        ("text_muted", p.text_muted),
                        ("danger_fg", p.danger_fg),
                    ] {
                        let ratio = wcag_contrast_ratio(vec4_to_rgb(color), surface);
                        assert!(
                            ratio >= 4.5,
                            "classic {}/{} {name} on {surface:#08x} ratio {ratio:.2} < 4.5",
                            accent.id,
                            bg.id
                        );
                    }
                    if bg.id != "monolith" {
                        let accent_ratio = wcag_contrast_ratio(p.accent_hex, surface);
                        assert!(
                            accent_ratio >= 4.5,
                            "classic {}/{} accent_primary on {surface:#08x} ratio {accent_ratio:.2} < 4.5",
                            accent.id,
                            bg.id
                        );
                    }
                }
            }
        }
    }
}
