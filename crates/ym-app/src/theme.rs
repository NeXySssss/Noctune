use gpui::{rgb, rgba, Hsla, Rgba};
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};

static ACTIVE_ACCENT: AtomicU8 = AtomicU8::new(0);
static ACTIVE_BG: AtomicU8 = AtomicU8::new(0);

#[derive(Debug, Clone, Copy)]
pub struct AccentPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub primary_hex: u32,
    pub hover_hex: u32,
    pub secondary_hex: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct BgPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub outer_hex: u32,
    pub island_hex: u32,
    pub card_hex: u32,
    pub hover_hex: u32,
    pub input_hex: u32,
}

pub const ACCENT_PRESETS: &[AccentPreset] = &[
    AccentPreset {
        id: "gold",
        label: "Золото",
        primary_hex: 0xffcc00,
        hover_hex: 0xffdb4d,
        secondary_hex: 0xd6bcfa,
    },
    AccentPreset {
        id: "spotify",
        label: "Изумруд",
        primary_hex: 0x1ed760,
        hover_hex: 0x3be477,
        secondary_hex: 0x5eead4,
    },
    AccentPreset {
        id: "amethyst",
        label: "Аметист",
        primary_hex: 0xa855f7,
        hover_hex: 0xc084fc,
        secondary_hex: 0xf472b6,
    },
    AccentPreset {
        id: "crimson",
        label: "Рубин",
        primary_hex: 0xff375f,
        hover_hex: 0xff5c7c,
        secondary_hex: 0xfb923c,
    },
    AccentPreset {
        id: "cyber",
        label: "Кибер",
        primary_hex: 0x00d4ff,
        hover_hex: 0x4be2ff,
        secondary_hex: 0x818cf8,
    },
    AccentPreset {
        id: "sunset",
        label: "Закат",
        primary_hex: 0xff7a00,
        hover_hex: 0xff9633,
        secondary_hex: 0xff375f,
    },
    AccentPreset {
        id: "mono",
        label: "Монохром",
        primary_hex: 0xf2f2f2,
        hover_hex: 0xffffff,
        secondary_hex: 0xa3a3a3,
    },
];

pub const BG_PRESETS: &[BgPreset] = &[
    BgPreset {
        id: "obsidian",
        label: "OLED Чёрный",
        outer_hex: 0x000000,
        island_hex: 0x121212,
        card_hex: 0x181818,
        hover_hex: 0x282828,
        input_hex: 0x242424,
    },
    BgPreset {
        id: "graphite",
        label: "Графит",
        outer_hex: 0x0b0c10,
        island_hex: 0x16181f,
        card_hex: 0x1e212b,
        hover_hex: 0x2c303e,
        input_hex: 0x262a36,
    },
    BgPreset {
        id: "midnight",
        label: "Полночь",
        outer_hex: 0x060914,
        island_hex: 0x0e1426,
        card_hex: 0x151d36,
        hover_hex: 0x202c4d,
        input_hex: 0x1b2542,
    },
    BgPreset {
        id: "plum",
        label: "Слива",
        outer_hex: 0x0b0612,
        island_hex: 0x160e21,
        card_hex: 0x201530,
        hover_hex: 0x2f2045,
        input_hex: 0x281b3b,
    },
    BgPreset {
        id: "forest",
        label: "Тёмный лес",
        outer_hex: 0x050c08,
        island_hex: 0x0d1812,
        card_hex: 0x14241b,
        hover_hex: 0x1f3629,
        input_hex: 0x1a2d22,
    },
];

pub fn apply_theme(accent_id: &str, bg_id: &str) {
    let ai = ACCENT_PRESETS
        .iter()
        .position(|p| p.id == accent_id)
        .unwrap_or(0) as u8;
    let bi = BG_PRESETS
        .iter()
        .position(|p| p.id == bg_id)
        .unwrap_or(0) as u8;
    ACTIVE_ACCENT.store(ai, Ordering::Relaxed);
    ACTIVE_BG.store(bi, Ordering::Relaxed);
}

#[inline]
fn cur_accent() -> &'static AccentPreset {
    let i = ACTIVE_ACCENT.load(Ordering::Relaxed) as usize;
    ACCENT_PRESETS.get(i).unwrap_or(&ACCENT_PRESETS[0])
}

#[inline]
fn cur_bg() -> &'static BgPreset {
    let i = ACTIVE_BG.load(Ordering::Relaxed) as usize;
    BG_PRESETS.get(i).unwrap_or(&BG_PRESETS[0])
}

// Dynamic dark Bento island surfaces
pub fn bg_outer() -> Hsla {
    rgb(cur_bg().outer_hex).into()
}
pub fn bg_island() -> Hsla {
    rgb(cur_bg().island_hex).into()
}
pub fn bg_card() -> Hsla {
    rgb(cur_bg().card_hex).into()
}
pub fn bg_card_hover() -> Hsla {
    rgb(cur_bg().hover_hex).into()
}
pub fn bg_recessed() -> Hsla {
    lerp_hsla(bg_outer(), bg_island(), 0.45)
}
pub fn bg_popover() -> Hsla {
    lerp_hsla(bg_card(), bg_card_hover(), 0.35)
}
pub fn bg_chip() -> Hsla {
    rgba(0xffffff17).into()
}
pub fn bg_chip_hover() -> Hsla {
    rgba(0xffffff26).into()
}
pub fn bg_row_hover() -> Hsla {
    rgba(0xffffff12).into()
}
pub fn bg_row_active() -> Hsla {
    rgba(0xffffff1a).into()
}
pub fn bg_input() -> Hsla {
    rgb(cur_bg().input_hex).into()
}
pub fn hairline() -> Hsla {
    rgba(0xffffff14).into()
}

pub fn text_primary() -> Hsla {
    rgb(0xffffff).into()
}
pub fn text_secondary() -> Hsla {
    rgb(0xb3b3b3).into()
}
pub fn text_muted() -> Hsla {
    rgb(0x727272).into()
}
pub fn text_dark() -> Hsla {
    rgb(0x000000).into()
}

#[inline]
fn srgb_luminance(c: Hsla) -> f32 {
    let r: Rgba = c.into();
    let lin = |x: f32| {
        if x <= 0.03928 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(r.r) + 0.7152 * lin(r.g) + 0.0722 * lin(r.b)
}

fn contrast_ratio(a: f32, b: f32) -> f32 {
    let (hi, lo) = if a > b { (a, b) } else { (b, a) };
    (hi + 0.05) / (lo + 0.05)
}

/// Accessible ink color for solid `accent_gold()` fills across all accent presets.
pub fn text_on_accent() -> Hsla {
    let bg = srgb_luminance(accent_gold());
    if contrast_ratio(bg, srgb_luminance(text_dark()))
        >= contrast_ratio(bg, srgb_luminance(white()))
    {
        text_dark()
    } else {
        white()
    }
}

// Dynamic primary accent + hover + secondary accent
pub fn accent_gold() -> Hsla {
    rgb(cur_accent().primary_hex).into()
}
pub fn accent_gold_hover() -> Hsla {
    rgb(cur_accent().hover_hex).into()
}
pub fn accent_secondary() -> Hsla {
    rgb(cur_accent().secondary_hex).into()
}
pub fn liked_purple() -> Hsla {
    rgb(0x5b3ff8).into()
}
pub fn liked_pink() -> Hsla {
    rgb(0xc850c0).into()
}
pub fn heart_red() -> Hsla {
    rgb(0xff375f).into()
}
pub fn badge_green() -> Hsla {
    rgb(0x1ed760).into()
}
pub fn danger_red() -> Hsla {
    rgb(0xf15e6c).into()
}
pub fn white() -> Hsla {
    rgb(0xffffff).into()
}

pub fn format_mmss(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    let m = total / 60;
    let s = total % 60;
    format!("{m}:{s:02}")
}

/// Smooth exponential frame-rate-independent lerp toward `target`.
#[inline]
pub fn damp(cur: f32, target: f32, speed: f32, dt: f32) -> f32 {
    let factor = 1.0 - (-speed * dt.max(0.0)).exp();
    cur + (target - cur) * factor
}

#[inline]
pub fn ease_out_cubic(t: f32) -> f32 {
    let x = 1.0 - t.clamp(0.0, 1.0);
    1.0 - x * x * x
}

#[inline]
pub fn ease_in_out_cubic(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    if x < 0.5 {
        4.0 * x * x * x
    } else {
        1.0 - (-2.0 * x + 2.0).powi(3) / 2.0
    }
}

#[inline]
pub fn smoothstep(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Keep linear progress so reversing an animation never resets its position.
pub fn advance(progress: &mut f32, forward: bool, dt: f32, duration: f32) -> bool {
    let step = dt / duration;
    if forward {
        *progress = (*progress + step).min(1.0);
        *progress < 1.0
    } else {
        *progress = (*progress - step).max(0.0);
        *progress > 0.0
    }
}

/// Blend two colors smoothly in linear RGBA space (avoids muddy HSL hue wrap artifacts).
pub fn lerp_hsla(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let ra: Rgba = a.into();
    let rb: Rgba = b.into();
    let k = t.clamp(0.0, 1.0);
    Rgba {
        r: ra.r + (rb.r - ra.r) * k,
        g: ra.g + (rb.g - ra.g) * k,
        b: ra.b + (rb.b - ra.b) * k,
        a: ra.a + (rb.a - ra.a) * k,
    }
    .into()
}

pub fn color_dist(a: Hsla, b: Hsla) -> f32 {
    let ra: Rgba = a.into();
    let rb: Rgba = b.into();
    (ra.r - rb.r)
        .abs()
        .max((ra.g - rb.g).abs())
        .max((ra.b - rb.b).abs())
}

pub fn with_alpha(c: Hsla, a: f32) -> Hsla {
    let mut r: Rgba = c.into();
    r.a = a.clamp(0.0, 1.0);
    r.into()
}

/// Gently breathe luminance of an ambient color for living Fullscreen backgrounds.
pub fn breathe_color(c: Hsla, phase: f32, amount: f32) -> Hsla {
    let r: Rgba = c.into();
    let mul = 1.0 + phase.sin() * amount;
    Rgba {
        r: (r.r * mul).clamp(0.04, 0.72),
        g: (r.g * mul).clamp(0.04, 0.72),
        b: (r.b * mul).clamp(0.04, 0.75),
        a: r.a,
    }
    .into()
}

/// Fast dominant color extraction for Spotify/YT Music style album/playlist header gradients.
pub fn sample_ambient_color(path: &Path) -> Option<Hsla> {
    let img = image::open(path).ok()?;
    let small = img.thumbnail_exact(16, 16).to_rgb8();
    let (mut r_sum, mut g_sum, mut b_sum, mut count) = (0u64, 0u64, 0u64, 0u64);
    for p in small.pixels() {
        r_sum += p[0] as u64;
        g_sum += p[1] as u64;
        b_sum += p[2] as u64;
        count += 1;
    }
    if count == 0 {
        return None;
    }
    let r = (r_sum as f32 / count as f32 / 255.0 * 0.55).clamp(0.08, 0.45);
    let g = (g_sum as f32 / count as f32 / 255.0 * 0.55).clamp(0.08, 0.45);
    let b = (b_sum as f32 / count as f32 / 255.0 * 0.55).clamp(0.08, 0.48);
    Some(
        Rgba {
            r,
            g,
            b,
            a: 1.0,
        }
        .into(),
    )
}

/// Pick the right Russian plural form for any integer (1 трек, 2 трека, 5 треков).
pub fn plural_ru<'a>(n: i64, one: &'a str, few: &'a str, many: &'a str) -> &'a str {
    let abs = n.unsigned_abs();
    let rem100 = abs % 100;
    let rem10 = abs % 10;
    if (11..=14).contains(&rem100) {
        many
    } else if rem10 == 1 {
        one
    } else if (2..=4).contains(&rem10) {
        few
    } else {
        many
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_on_accent_meets_contrast_for_all_presets() {
        for preset in ACCENT_PRESETS {
            apply_theme(preset.id, "obsidian");
            let fg_lum = srgb_luminance(text_on_accent());
            let bg_lum = srgb_luminance(accent_gold());
            let (hi, lo) = if fg_lum > bg_lum {
                (fg_lum, bg_lum)
            } else {
                (bg_lum, fg_lum)
            };
            let ratio = (hi + 0.05) / (lo + 0.05);
            assert!(
                ratio >= 4.5,
                "preset {} contrast ratio too low: {ratio:.2}",
                preset.id
            );
        }
        apply_theme("gold", "obsidian");
    }

    #[test]
    fn motion_is_independent_of_refresh_rate() {
        for hz in [30, 60, 120, 144, 240] {
            let mut progress = 0.0;
            for _ in 0..hz / 2 {
                advance(&mut progress, true, 1.0 / hz as f32, 1.0);
            }
            assert!((smoothstep(progress) - 0.5).abs() < 0.0001, "{hz} Hz");
        }
    }

    #[test]
    fn reversal_preserves_position_and_settles() {
        let mut progress = 0.0;
        assert!(advance(&mut progress, true, 0.08, 0.2));
        let mid = progress;
        assert!(advance(&mut progress, false, 0.0, 0.2));
        assert_eq!(progress, mid);
        assert!(advance(&mut progress, false, 0.02, 0.2));
        assert!(progress < mid);
        assert!(!advance(&mut progress, false, 0.4, 0.2));
        assert_eq!(progress, 0.0);
        assert!(!advance(&mut progress, true, 0.4, 0.2));
        assert_eq!(progress, 1.0);
    }
}
