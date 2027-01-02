//! Physical optical model derived from `millkivey/liquid-glass`:
//! squircle `soft` bevel profile, algebraic Snell's law refraction, tangential
//! chromatic dispersion falloff, directional key + exit caustic rim lighting,
//! and outer silhouette hairline shading.

/// Default refractive index for optical crown glass (`n = 1.5`).
pub const GLASS_IOR: f32 = 1.5;

/// Normalized squircle (`soft`) bevel height for `t` in `[0, 1]`:
/// `h(t) = (1 - (1 - t)^4)^(1/4)`.
///
/// Melts into the flat glass top (`t = 1`) with zero visible seam while staying
/// smooth near the outer rim (`t = 0`).
#[inline]
#[must_use]
pub fn squircle_height(t: f32) -> f32 {
    if !t.is_finite() || t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let u = 1.0 - t;
    let u2 = u * u;
    let one_minus_u4 = (1.0 - u2 * u2).max(0.0);
    one_minus_u4.powf(0.25)
}

/// Exact analytical derivative `dh/dt` of [`squircle_height`] for `t` clamped to
/// `(0.002, 0.999)` so the slope stays finite at the vertical outer rim.
#[inline]
#[must_use]
pub fn squircle_slope(t: f32) -> f32 {
    if !t.is_finite() || t >= 1.0 {
        return 0.0;
    }
    let tc = t.clamp(0.002, 0.999);
    let u = 1.0 - tc;
    let u2 = u * u;
    let one_minus_u4 = (1.0 - u2 * u2).max(1e-5);
    (u * u2) / one_minus_u4.powf(0.75)
}

/// Algebraic Snell's law inward refraction displacement in pixels (zero `atan`/`asin`/`tan`).
///
/// Matches `(h * depth + gap) * tan(a - b)` where `sin(a) = ior * sin(b)` and
/// `tan(a) = squircle_slope(d_in / bezel) * (depth / bezel)`, clamped to `depth`.
#[inline]
#[must_use]
pub fn snell_bend_px(d_in: f32, bezel: f32, depth: f32, gap: f32, ior: f32) -> f32 {
    if !d_in.is_finite()
        || !bezel.is_finite()
        || !depth.is_finite()
        || !gap.is_finite()
        || !ior.is_finite()
        || bezel <= 0.0
        || depth <= 0.0
        || d_in >= bezel
        || ior <= 1.0
    {
        return 0.0;
    }
    let t = (d_in.max(0.0) / bezel).clamp(0.002, 0.999);
    let u = 1.0 - t;
    let u2 = u * u;
    let u4 = u2 * u2;
    let one_minus_u4 = (1.0 - u4).max(1e-5);
    let h = one_minus_u4.powf(0.25);
    let dh_dt = (u * u2) / one_minus_u4.powf(0.75);
    let slope = dh_dt * (depth / bezel);
    let inv_len = 1.0 / (1.0 + slope * slope).sqrt();
    let sin_a = slope * inv_len;
    let cos_a = inv_len;
    let sin_b = sin_a / ior;
    let cos_b = (1.0 - sin_b * sin_b).max(1e-6).sqrt();
    let tan_diff = (sin_a * cos_b - cos_a * sin_b) / (cos_a * cos_b + sin_a * sin_b).max(1e-4);
    ((h * depth + gap.max(0.0)) * tan_diff).clamp(0.0, depth)
}

/// Smooth falloff `[0, 1]` for tangential RGB chromatic dispersion along the curved bezel.
#[inline]
#[must_use]
pub fn dispersion_falloff(d_in: f32, band: f32) -> f32 {
    if !d_in.is_finite() || !band.is_finite() || band <= 0.0 || d_in >= band {
        return 0.0;
    }
    let x = ((d_in.max(0.0) / band - 0.58) / 0.42).clamp(0.0, 1.0);
    1.0 - x * x * (3.0 - 2.0 * x)
}

/// Directional key-lamp (`-22°`) plus opposing exit-caustic rim intensity matching
/// `millkivey/liquid-glass` `lightAt`.
#[inline]
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn rim_light_intensity(
    d_in: f32,
    normal_x: f32,
    normal_y: f32,
    scale: f32,
    rim_width: f32,
    shine: f32,
    back: f32,
    side: f32,
    glow: f32,
) -> f32 {
    if !d_in.is_finite()
        || !normal_x.is_finite()
        || !normal_y.is_finite()
        || !scale.is_finite()
        || !rim_width.is_finite()
        || !shine.is_finite()
        || !back.is_finite()
        || !side.is_finite()
        || !glow.is_finite()
        || d_in < -0.5
        || scale <= 0.0
    {
        return 0.0;
    }
    // Lamp at -22° from top (outward normal facing upper-left).
    const LX: f32 = -0.374_606_6;
    const LY: f32 = -0.927_183_87;
    let f = normal_x * LX + normal_y * LY;
    let lit = (if f > 0.0 { 1.0 } else { back.max(0.0) }) * f.abs().powf(1.6);
    if !lit.is_finite() {
        return 0.0;
    }
    let rw = rim_width.max(0.5);
    let denom = scale * rw;
    if !denom.is_finite() || denom <= 0.0 {
        return 0.0;
    }
    let e = d_in.max(0.0) / denom;
    let side_c = side.clamp(0.0, 1.0);
    let line_gauss = (-((e - 0.72) / 0.62).powi(2)).exp();
    let line = shine.clamp(0.0, 1.0) * line_gauss * (side_c + (1.0 - side_c) * lit);
    let glow_gauss = (-((e - 0.8).max(0.0) / 2.8).powi(2)).exp();
    let halo = glow.clamp(0.0, 1.0) * glow_gauss * lit;
    let cover = (d_in + 0.5).clamp(0.0, 1.0);
    let out = (line + halo - line * halo) * cover;
    if out.is_finite() { out } else { 0.0 }
}

/// Subtle dark hairline wrapping the glass silhouette (`millkivey/liquid-glass` `shadeAt`).
#[inline]
#[must_use]
pub fn outer_hairline(distance: f32, scale: f32, shade: f32) -> f32 {
    if !distance.is_finite() || !scale.is_finite() || !shade.is_finite() || scale <= 0.0 {
        return 0.0;
    }
    let d = distance / scale;
    if !d.is_finite() || !(-1.5..=2.0).contains(&d) {
        return 0.0;
    }
    let out = shade.clamp(0.0, 1.0) * (-((d + 0.2) / 0.55).powi(2)).exp();
    if out.is_finite() { out } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trig_snell_bend_px(d_in: f32, bezel: f32, depth: f32, gap: f32, ior: f32) -> f32 {
        let t = (d_in / bezel).clamp(0.002, 0.999);
        let h = squircle_height(t);
        let slope = squircle_slope(t) * (depth / bezel);
        let a = slope.atan();
        let b = (a.sin() / ior).asin();
        ((h * depth + gap) * (a - b).tan()).clamp(0.0, depth)
    }

    #[test]
    fn algebraic_snell_matches_trig_formula() {
        for &d_in in &[0.1, 0.5, 1.0, 2.5, 5.0, 8.0, 12.0, 16.0, 19.0] {
            let alg = snell_bend_px(d_in, 20.0, 22.0, 9.24, GLASS_IOR);
            let trig = trig_snell_bend_px(d_in, 20.0, 22.0, 9.24, GLASS_IOR);
            assert!(
                (alg - trig).abs() < 1e-4,
                "d_in={d_in}: algebraic={alg} vs trig={trig}"
            );
        }
    }

    #[test]
    fn squircle_and_snell_are_monotone_and_seamless() {
        assert_eq!(squircle_height(0.0), 0.0);
        assert_eq!(squircle_height(1.0), 1.0);
        assert!(squircle_slope(0.999) < 0.01);
        assert_eq!(snell_bend_px(20.0, 20.0, 22.0, 9.0, GLASS_IOR), 0.0);
        assert_eq!(snell_bend_px(25.0, 20.0, 22.0, 9.0, GLASS_IOR), 0.0);

        let near = snell_bend_px(1.0, 20.0, 22.0, 9.0, GLASS_IOR);
        let mid = snell_bend_px(8.0, 20.0, 22.0, 9.0, GLASS_IOR);
        let far = snell_bend_px(18.0, 20.0, 22.0, 9.0, GLASS_IOR);
        assert!(near >= mid && mid > far && far > 0.0);
    }

    #[test]
    fn dispersion_and_rim_lighting_behave_physically() {
        assert!((dispersion_falloff(0.0, 18.0) - 1.0).abs() < 1e-5);
        assert!((dispersion_falloff(9.0, 18.0) - 1.0).abs() < 1e-5);
        assert_eq!(dispersion_falloff(18.0, 18.0), 0.0);

        let lit_top = rim_light_intensity(0.72, -0.37, -0.93, 1.0, 1.0, 0.4, 0.72, 0.14, 0.16);
        let lit_side = rim_light_intensity(0.72, 1.0, 0.0, 1.0, 1.0, 0.4, 0.72, 0.14, 0.16);
        let lit_bot = rim_light_intensity(0.72, 0.37, 0.93, 1.0, 1.0, 0.4, 0.72, 0.14, 0.16);
        assert!(lit_top > lit_bot && lit_bot > lit_side);

        assert!(outer_hairline(-0.2, 1.0, 0.26) > outer_hairline(1.2, 1.0, 0.26));
        assert_eq!(outer_hairline(3.0, 1.0, 0.26), 0.0);
    }

    #[test]
    fn rim_light_and_outer_hairline_guard_non_finite_inputs() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(rim_light_intensity(bad, 0.0, -1.0, 1.0, 1.0, 0.4, 0.72, 0.14, 0.16), 0.0);
            assert_eq!(rim_light_intensity(0.7, bad, -1.0, 1.0, 1.0, 0.4, 0.72, 0.14, 0.16), 0.0);
            assert_eq!(rim_light_intensity(0.7, 0.0, bad, 1.0, 1.0, 0.4, 0.72, 0.14, 0.16), 0.0);
            assert_eq!(rim_light_intensity(0.7, 0.0, -1.0, bad, 1.0, 0.4, 0.72, 0.14, 0.16), 0.0);
            assert_eq!(rim_light_intensity(0.7, 0.0, -1.0, 1.0, bad, 0.4, 0.72, 0.14, 0.16), 0.0);
            assert_eq!(rim_light_intensity(0.7, 0.0, -1.0, 1.0, 1.0, bad, 0.72, 0.14, 0.16), 0.0);
            assert_eq!(rim_light_intensity(0.7, 0.0, -1.0, 1.0, 1.0, 0.4, bad, 0.14, 0.16), 0.0);
            assert_eq!(rim_light_intensity(0.7, 0.0, -1.0, 1.0, 1.0, 0.4, 0.72, bad, 0.16), 0.0);
            assert_eq!(rim_light_intensity(0.7, 0.0, -1.0, 1.0, 1.0, 0.4, 0.72, 0.14, bad), 0.0);

            assert_eq!(outer_hairline(bad, 1.0, 0.26), 0.0);
            assert_eq!(outer_hairline(0.0, bad, 0.26), 0.0);
            assert_eq!(outer_hairline(0.0, 1.0, bad), 0.0);
        }

        // Extreme finite inputs must not overflow into Inf/NaN.
        assert_eq!(
            rim_light_intensity(0.7, f32::MAX, f32::MAX, 1.0, 1.0, 0.0, 0.72, 0.14, 0.0),
            0.0
        );
        assert_eq!(
            rim_light_intensity(0.7, 0.0, -1.0, f32::MAX, f32::MAX, 0.4, 0.72, 0.14, 0.16),
            0.0
        );
        assert_eq!(outer_hairline(f32::MAX, f32::MIN_POSITIVE, 0.26), 0.0);
    }
}
