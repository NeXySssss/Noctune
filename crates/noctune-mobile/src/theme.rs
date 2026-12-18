//! Design tokens, Makepad half-radius geometry contract, and resolved theme palettes.

use makepad_widgets::*;
use noctune_cache::palette::{ACCENT_PRESETS, BG_PRESETS};

/// Minimum interactive touch target size in logical density-independent points.
pub const MIN_TOUCH_DP: f64 = 48.0;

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
}

impl Default for ThemePalette {
    fn default() -> Self {
        Self::resolve("gold", "obsidian")
    }
}

impl ThemePalette {
    pub fn resolve(accent_id: &str, bg_id: &str) -> Self {
        let tone = ACCENT_PRESETS
            .iter()
            .find(|p| p.id == accent_id)
            .unwrap_or(&ACCENT_PRESETS[0]);
        let base = BG_PRESETS
            .iter()
            .find(|p| p.id == bg_id)
            .unwrap_or(&BG_PRESETS[0]);

        let on_accent_hex = contrast_ink(tone.primary_hex);
        let elevated_hex = mix_hex(base.hover_hex, 0xffffff, 0.06);
        let border_subtle_hex = mix_hex(base.card_hex, 0xffffff, 0.12);
        let border_strong_hex = mix_hex(base.hover_hex, 0xffffff, 0.24);
        let accent_surface_hex = mix_hex(base.card_hex, tone.primary_hex, 0.22);

        Self {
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
            text_primary: srgb(0xf5f5f7),
            text_secondary: srgb(0xc3bfca),
            text_muted: srgb(0x8e8e9a),
            danger_bg: srgb(0x52282e),
            danger_fg: srgb(0xffdada),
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
        bg_outer: #x000000
        bg_island: #x121212
        bg_card: #x181818
        bg_hover: #x282828
        bg_input: #x242424
        border_subtle: #x2f2f38
        border_strong: #x4c4c58
        accent_primary: #xffcc00
        on_accent: #x08080a
        text_primary: #xf5f5f7
        text_secondary: #xc3bfca
        text_muted: #x8e8e9a
        danger_bg: #x52282e
        danger_fg: #xffdada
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
                assert!(wcag_contrast_ratio(0xf5f5f7, bg.card_hex) >= 10.0);
                assert!(wcag_contrast_ratio(0xffdada, 0x52282e) >= 7.0);
            }
        }
    }
}
