use gpui::{rgb, rgba, Hsla, Rgba};
use std::path::Path;

// Spotify Desktop + YouTube Music true dark Bento island palette
pub fn bg_outer() -> Hsla {
    rgb(0x000000).into() // pure black outer gutter & bottom bar
}
pub fn bg_island() -> Hsla {
    rgb(0x121212).into() // rounded panel island (#121212)
}
pub fn bg_card() -> Hsla {
    rgb(0x181818).into() // subtle elevated card
}
pub fn bg_card_hover() -> Hsla {
    rgb(0x282828).into() // crisp hover surface
}
pub fn bg_chip() -> Hsla {
    rgba(0xffffff17).into() // YT Music mood chip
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
    rgb(0x242424).into()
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

// Yandex Music Gold primary accent + vibrant Liked purple/pink gradient + Apple/YT red
pub fn accent_gold() -> Hsla {
    rgb(0xffcc00).into()
}
pub fn accent_gold_hover() -> Hsla {
    rgb(0xffdb4d).into()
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
    let factor = 1.0 - (-speed * dt.max(0.001)).exp();
    cur + (target - cur) * factor
}

#[inline]
pub fn ease_out_cubic(t: f32) -> f32 {
    let x = 1.0 - t.clamp(0.0, 1.0);
    1.0 - x * x * x
}

#[inline]
pub fn ease_out_quint(t: f32) -> f32 {
    let x = 1.0 - t.clamp(0.0, 1.0);
    1.0 - x * x * x * x * x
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
