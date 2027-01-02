use gpui::{GlassFinish, GlassGroupEdge, GlassLens, Hsla, Pixels, Rgba, hsla, px, rgb};
use noctune_cache::GlassMaterialMode;

/// Material tiers aligned with `docs/LIQUID_GLASS.md` and `GlassMaterialMode`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GlassMaterialProfile {
    /// Exception tier for compact controls over large artwork/cover photos where
    /// local darkening preserves icon/control contrast (`>= 3:1`).
    /// Live GPU mode uses a lighter translucent body tint and relies on the
    /// `glass.wgsl` backdrop pass for legibility; `scrim_color` covers
    /// fallback and `increased_contrast` modes.
    Clear,
    /// Primary Liquid Glass tier for navigation and floating panels with text
    /// labels (`>= 4.5:1` WCAG 2.2 AA for `scrim_color` and `fallback_color` even
    /// over worst-case white/black backdrops). In standard live GPU mode,
    /// `gpu_body_color` is intentionally translucent (22% dark / 28% light) and
    /// relies on the `glass.wgsl` frosted backdrop pass for contrast, stepping
    /// up to full `scrim_color` when `increased_contrast` is active.
    #[default]
    Regular,
    /// Opaque theme fallback tier used when Reduce Transparency is active,
    /// GPU Liquid Glass is unavailable, or the user explicitly chooses Solid.
    /// Preserves identical geometry, radii, and padding with zero layout shift.
    Solid,
}

impl From<GlassMaterialMode> for GlassMaterialProfile {
    #[inline]
    fn from(mode: GlassMaterialMode) -> Self {
        match mode {
            GlassMaterialMode::Clear => Self::Clear,
            GlassMaterialMode::Regular => Self::Regular,
            GlassMaterialMode::Solid => Self::Solid,
        }
    }
}

impl From<GlassMaterialProfile> for GlassMaterialMode {
    #[inline]
    fn from(profile: GlassMaterialProfile) -> Self {
        match profile {
            GlassMaterialProfile::Clear => Self::Clear,
            GlassMaterialProfile::Regular => Self::Regular,
            GlassMaterialProfile::Solid => Self::Solid,
        }
    }
}

/// Complete optical, WCAG-calibrated scrim, hairline edge, and opaque fallback
/// parameters for a Liquid Glass surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassParams {
    /// Default corner radius when not overridden by layout style.
    pub radius: Pixels,
    /// Blur/diffusion radius passed to the glass shader.
    pub frost: Pixels,
    /// Edge refraction bend width in logical pixels.
    pub bend: Pixels,
    /// Refraction / tint strength `[0.0, 1.0]`.
    pub strength: f32,
    /// Neutral brightness lift (`-1.0..=1.0`, or tint level in diffused mode).
    pub brightness: f32,
    /// Optional vertical optical center offset.
    pub center_offset: Pixels,
    /// Number of refracting members (`0` = opaque/flat diffused, `1..=3` = refractive lenses).
    pub members: u8,
    /// Calibrated rim, highlight, halo, and saturation multipliers.
    pub finish: GlassFinish,
    /// Edge falloff, filtering, soft shadow, and edge diffusion controls.
    pub group_edge: GlassGroupEdge,
    /// Adaptive scrim alpha painted over live GPU glass on dark themes.
    pub scrim_alpha_dark: f32,
    /// Adaptive scrim alpha painted over live GPU glass on light themes.
    pub scrim_alpha_light: f32,
    /// Opaque/Solid fallback background alpha on dark themes.
    pub fallback_alpha_dark: f32,
    /// Opaque/Solid fallback background alpha on light themes.
    pub fallback_alpha_light: f32,
    /// Subtle hairline edge alpha for Solid/fallback separation on dark themes.
    pub rim_alpha_dark: f32,
    /// Subtle hairline edge alpha for Solid/fallback separation on light themes.
    pub rim_alpha_light: f32,
    /// Base scrim tint RGB (dark mode).
    pub scrim_rgb_dark: u32,
    /// Base scrim tint RGB (light mode).
    pub scrim_rgb_light: u32,
    /// Selects the lighter translucent optical body and sheen calibration used by
    /// [`GlassMaterialProfile::Clear`] in live GPU mode, decoupled from
    /// [`Self::scrim_alpha_dark`] overrides.
    pub clear_tint: bool,
}

impl Default for GlassParams {
    #[inline]
    fn default() -> Self {
        GlassMaterialProfile::Regular.params()
    }
}

impl GlassMaterialProfile {
    /// Dense popover preset using [`Self::Regular`] so overlays render real
    /// multi-layer Liquid Glass (automatically falling back to [`Self::Solid`]
    /// when `increased_contrast` is enabled or GPU glass is unavailable).
    #[inline]
    #[must_use]
    pub const fn frosted_popover() -> Self {
        Self::Regular
    }

    /// Returns `true` when this profile is the opaque [`Self::Solid`] tier.
    #[inline]
    #[must_use]
    pub const fn is_solid(self) -> bool {
        matches!(self, Self::Solid)
    }

    /// Returns the calibrated [`GlassParams`] for this profile.
    #[must_use]
    pub fn params(self) -> GlassParams {
        match self {
            Self::Clear => GlassParams {
                radius: px(20.0),
                frost: px(1.5),
                bend: px(26.0),
                strength: 0.28,
                brightness: 0.0,
                center_offset: Pixels::ZERO,
                members: 1,
                finish: GlassFinish {
                    rim_width: 1.0,
                    highlight: 1.15,
                    halo: 0.32,
                    saturation: 1.48,
                },
                group_edge: GlassGroupEdge::new(0.28, 0.34).with_diffusion(0.28),
                // Deep neutral scrim (#101116 @ 0.78 dark / #F4F5F8 @ 0.80 light) keeps
                // Clear noticeably lighter/more refractive than Regular (0.86) while
                // still passing WCAG 2.2 AA (>= 4.5:1) even over #FFFFFF / #000000.
                scrim_alpha_dark: 0.78,
                scrim_alpha_light: 0.80,
                fallback_alpha_dark: 1.0,
                fallback_alpha_light: 1.0,
                rim_alpha_dark: 0.08,
                rim_alpha_light: 0.10,
                scrim_rgb_dark: 0x10_1116,
                scrim_rgb_light: 0xF4_F5F8,
                clear_tint: true,
            },
            Self::Regular => GlassParams {
                radius: px(20.0),
                frost: px(5.5),
                bend: px(22.0),
                strength: 0.44,
                brightness: -0.02,
                center_offset: Pixels::ZERO,
                members: 1,
                finish: GlassFinish {
                    rim_width: 1.0,
                    highlight: 1.0,
                    halo: 0.26,
                    saturation: 1.38,
                },
                group_edge: GlassGroupEdge::new(0.40, 0.44).with_diffusion(0.36),
                // Calibrated directly from docs/LIQUID_GLASS.md §3:
                // #23242B @ 86% over #FFFFFF -> #424349, achieving ~5.50:1 on #BFC1CD
                // and >9.1:1 on #F6F6FA (passing WCAG 2.2 AA >= 4.5:1).
                scrim_alpha_dark: 0.86,
                scrim_alpha_light: 0.86,
                fallback_alpha_dark: 1.0,
                fallback_alpha_light: 1.0,
                rim_alpha_dark: 0.06,
                rim_alpha_light: 0.08,
                scrim_rgb_dark: 0x23_242B,
                scrim_rgb_light: 0xF4_F5F8,
                clear_tint: false,
            },
            Self::Solid => GlassParams {
                radius: px(20.0),
                frost: Pixels::ZERO,
                bend: Pixels::ZERO,
                strength: 1.0,
                brightness: 0.0,
                center_offset: Pixels::ZERO,
                members: 0,
                finish: GlassFinish {
                    rim_width: 0.0,
                    highlight: 0.0,
                    halo: 0.0,
                    saturation: 1.0,
                },
                group_edge: GlassGroupEdge::default(),
                scrim_alpha_dark: 1.0,
                scrim_alpha_light: 1.0,
                fallback_alpha_dark: 1.0,
                fallback_alpha_light: 1.0,
                rim_alpha_dark: 0.06,
                rim_alpha_light: 0.08,
                scrim_rgb_dark: 0x23_242B,
                scrim_rgb_light: 0xF4_F5F8,
                clear_tint: false,
            },
        }
    }

    /// Builds a [`gpui::GlassLens`] for this profile using the given corner radius.
    #[inline]
    #[must_use]
    pub fn lens(self, radius: Pixels) -> GlassLens {
        self.params().to_lens(Some(radius), false)
    }

    /// Computes the adaptive scrim color layered over GPU-rendered glass.
    #[inline]
    #[must_use]
    pub fn scrim_color(self, dark_mode: bool, increased_contrast: bool) -> Hsla {
        self.params().scrim_color(dark_mode, increased_contrast)
    }

    /// Computes the translucent smoked/frosted glass body layer composited over live
    /// GPU-refracted output so real-time refraction, frost blur, and chromatic dispersion
    /// remain visibly multi-layered rather than painted over by a flat opaque quad.
    #[inline]
    #[must_use]
    pub fn gpu_body_color(self, dark_mode: bool, increased_contrast: bool) -> Hsla {
        self.params().gpu_body_color(dark_mode, increased_contrast)
    }

    /// Computes the opaque Solid fallback surface color when GPU glass is inactive
    /// or Reduce Transparency is enabled.
    #[inline]
    #[must_use]
    pub fn fallback_color(self, dark_mode: bool, increased_contrast: bool) -> Hsla {
        self.params().fallback_color(dark_mode, increased_contrast)
    }

    /// Computes the subtle neutral hairline separation border color for Solid/fallback surfaces.
    #[inline]
    #[must_use]
    pub fn rim_color(self, dark_mode: bool, increased_contrast: bool) -> Hsla {
        self.params().rim_color(dark_mode, increased_contrast)
    }
}

impl GlassParams {
    /// Converts these parameters into a [`gpui::GlassLens`] request.
    #[must_use]
    pub fn to_lens(self, radius_override: Option<Pixels>, button: bool) -> GlassLens {
        let radius = radius_override.unwrap_or(self.radius);
        if self.members == 0 {
            let mut lens = GlassLens::standard_material(
                radius,
                self.frost,
                self.brightness,
                self.strength,
                self.finish.saturation,
            );
            lens.finish = self.finish;
            lens.group_edge = self.group_edge;
            lens.button = button;
            lens.center_offset = self.center_offset;
            return lens;
        }

        GlassLens {
            radius,
            frost: self.frost,
            bend: self.bend,
            strength: self.strength,
            brightness: self.brightness,
            center_offset: self.center_offset,
            // Negative spacing on a 1-member lens selects SwiftUI continuous superellipse
            // corners and the luminous continuous specular rim crest in `glass.wgsl`.
            spacing: if self.members == 1 {
                px(-1.0)
            } else {
                Pixels::ZERO
            },
            members: self.members.min(3),
            vertical: false,
            diameters: [0.0; 3],
            button,
            finish: self.finish,
            group_edge: self.group_edge,
            dark_override: None,
        }
    }

    /// Computes the translucent optical body tint layered on top of the live GPU `glass.wgsl`
    /// refraction/frost pass. Unlike the worst-case fallback `scrim_color` (which is 78–86%
    /// opaque and verified for `>= 4.5:1` WCAG 2.2 AA against pure white/black backdrops),
    /// this keeps 72–88% of the real-time optical refraction & vibrancy visible in
    /// standard mode (relying on the `glass.wgsl` backdrop pass for contrast) and steps up
    /// to full `scrim_color` when `increased_contrast` is active.
    #[must_use]
    pub fn gpu_body_color(&self, dark_mode: bool, increased_contrast: bool) -> Hsla {
        if self.members == 0 || increased_contrast {
            return self.scrim_color(dark_mode, increased_contrast);
        }
        let (hex, alpha) = match (dark_mode, self.clear_tint) {
            (true, true) => (0x0C_0E15, 0.12),
            (true, false) => (0x12_141C, 0.22),
            (false, true) => (0xFA_FBFE, 0.16),
            (false, false) => (0xF6_F7FB, 0.28),
        };
        let mut rgba = rgb(hex);
        rgba.a = alpha;
        Hsla::from(rgba)
    }

    /// Vertical internal specular sheen stops (`top_sheen`, `bottom_shade`) that give live
    /// GPU glass curved physical lens thickness without masking the shader's directional rim.
    #[must_use]
    pub fn gpu_sheen_colors(&self, dark_mode: bool) -> (Hsla, Hsla) {
        let is_clear = self.clear_tint;
        if dark_mode {
            let top = hsla(0.0, 0.0, 1.0, if is_clear { 0.05 } else { 0.04 });
            let bottom = hsla(0.0, 0.0, 0.0, if is_clear { 0.04 } else { 0.05 });
            (top, bottom)
        } else {
            let top = hsla(0.0, 0.0, 1.0, if is_clear { 0.18 } else { 0.14 });
            let bottom = hsla(0.0, 0.0, 0.0, if is_clear { 0.03 } else { 0.04 });
            (top, bottom)
        }
    }

    /// Whisper-subtle optical hairline painted *after* the translucent glass body so the
    /// shader's directional rim + exit caustic + outer hairline shine unobstructed.
    #[must_use]
    pub fn gpu_optical_rim_color(&self, dark_mode: bool, increased_contrast: bool) -> Hsla {
        if dark_mode {
            let base = 0.05;
            hsla(0.0, 0.0, 1.0, if increased_contrast { base + 0.14 } else { base })
        } else {
            let base = 0.12;
            hsla(0.0, 0.0, 1.0, if increased_contrast { base + 0.14 } else { base })
        }
    }

    /// Computes the adaptive WCAG-calibrated scrim color layered over GPU-rendered glass.
    #[must_use]
    pub fn scrim_color(&self, dark_mode: bool, increased_contrast: bool) -> Hsla {
        let base_alpha = if dark_mode {
            self.scrim_alpha_dark
        } else {
            self.scrim_alpha_light
        };
        let alpha = if increased_contrast {
            if base_alpha >= 0.99 {
                1.0
            } else {
                (base_alpha + 0.14).clamp(0.0, 0.96)
            }
        } else {
            base_alpha.clamp(0.0, 1.0)
        };
        let hex = if dark_mode {
            self.scrim_rgb_dark
        } else {
            self.scrim_rgb_light
        };
        let mut rgba = rgb(hex);
        rgba.a = alpha;
        Hsla::from(rgba)
    }

    /// Computes the opaque Solid theme surface color when GPU glass is inactive
    /// or Reduce Transparency is enabled (zero layout shift, guaranteed contrast).
    #[must_use]
    pub fn fallback_color(&self, dark_mode: bool, increased_contrast: bool) -> Hsla {
        let base_alpha = if dark_mode {
            self.fallback_alpha_dark
        } else {
            self.fallback_alpha_light
        };
        let alpha = if increased_contrast {
            1.0
        } else {
            base_alpha.clamp(0.0, 1.0)
        };
        let hex = if dark_mode {
            self.scrim_rgb_dark
        } else {
            self.scrim_rgb_light
        };
        let mut rgba = rgb(hex);
        rgba.a = alpha;
        Hsla::from(rgba)
    }

    /// Computes a subtle neutral hairline separation color (not a bright white box outline).
    #[must_use]
    pub fn rim_color(&self, dark_mode: bool, increased_contrast: bool) -> Hsla {
        let base_alpha = if dark_mode {
            self.rim_alpha_dark
        } else {
            self.rim_alpha_light
        };
        let alpha = if increased_contrast {
            (base_alpha + 0.10).clamp(0.0, 0.40)
        } else {
            base_alpha.clamp(0.0, 1.0)
        };
        if dark_mode {
            hsla(0.0, 0.0, 1.0, alpha)
        } else {
            hsla(0.0, 0.0, 0.0, alpha)
        }
    }
}

/// Composites a foreground [`Hsla`] color over an opaque background [`Hsla`] in sRGB
/// space using Porter-Duff `source-over` blending.
#[must_use]
pub fn composite_over(foreground: Hsla, background: Hsla) -> Hsla {
    let fg = foreground.to_rgb();
    let bg = background.to_rgb();
    let a = fg.a.clamp(0.0, 1.0);
    let out = Rgba {
        r: fg.r * a + bg.r * (1.0 - a),
        g: fg.g * a + bg.g * (1.0 - a),
        b: fg.b * a + bg.b * (1.0 - a),
        a: 1.0,
    };
    Hsla::from(out)
}

/// Computes the WCAG 2.2 contrast ratio (`1.0..=21.0`) between two [`Hsla`] colors.
#[must_use]
pub fn wcag_contrast_ratio(foreground: Hsla, background: Hsla) -> f32 {
    let fg_l = relative_luminance(foreground.to_rgb());
    let bg_l = relative_luminance(background.to_rgb());
    let (lighter, darker) = if fg_l >= bg_l {
        (fg_l, bg_l)
    } else {
        (bg_l, fg_l)
    };
    (lighter + 0.05) / (darker + 0.05)
}

#[inline]
fn srgb_to_linear(channel: f32) -> f32 {
    let c = channel.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
fn relative_luminance(rgba: Rgba) -> f32 {
    0.2126 * srgb_to_linear(rgba.r)
        + 0.7152 * srgb_to_linear(rgba.g)
        + 0.0722 * srgb_to_linear(rgba.b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_converts_roundtrip_with_settings_mode() {
        for (mode, profile) in [
            (GlassMaterialMode::Clear, GlassMaterialProfile::Clear),
            (GlassMaterialMode::Regular, GlassMaterialProfile::Regular),
            (GlassMaterialMode::Solid, GlassMaterialProfile::Solid),
        ] {
            assert_eq!(GlassMaterialProfile::from(mode), profile);
            assert_eq!(GlassMaterialMode::from(profile), mode);
        }
        assert_eq!(
            GlassMaterialProfile::frosted_popover(),
            GlassMaterialProfile::Regular
        );
        assert!(GlassMaterialProfile::Solid.is_solid());
        assert!(!GlassMaterialProfile::Regular.is_solid());
    }

    #[test]
    fn profiles_produce_distinct_optical_lenses() {
        let clear = GlassMaterialProfile::Clear.lens(px(18.0));
        let regular = GlassMaterialProfile::Regular.lens(px(18.0));
        let solid = GlassMaterialProfile::Solid.lens(px(18.0));

        assert_eq!(clear.members, 1);
        assert_eq!(regular.members, 1);
        assert_eq!(solid.members, 0);
        assert!(clear.frost < regular.frost);
        assert!(regular.finish.halo <= 0.30);
        assert!(clear.finish.halo <= 0.35);
        assert_eq!(clear.radius, px(18.0));
    }

    #[test]
    fn wcag_2_2_contrast_passes_against_worst_case_backdrops() {
        // Covers fallback and `increased_contrast` modes (`scrim_color` / `fallback_color`).
        // Standard live GPU mode uses translucent `gpu_body_color` and relies on the
        // `glass.wgsl` backdrop pass for contrast.
        let white_bg = Hsla::from(rgb(0xFF_FFFF));
        let black_bg = Hsla::from(rgb(0x00_0000));
        let gray_bg = Hsla::from(rgb(0x80_8080));

        let dark_primary = Hsla::from(rgb(0xF6_F6FA));
        let dark_secondary = Hsla::from(rgb(0xBF_C1CD));
        let light_primary = Hsla::from(rgb(0x18_1920));
        let light_secondary = Hsla::from(rgb(0x4A_4D58));

        assert!(
            GlassMaterialProfile::Clear.scrim_color(true, false).a
                < GlassMaterialProfile::Regular.scrim_color(true, false).a
        );
        assert!(
            GlassMaterialProfile::Clear.scrim_color(false, false).a
                < GlassMaterialProfile::Regular.scrim_color(false, false).a
        );

        for backdrop in [white_bg, black_bg, gray_bg] {
            for profile in [
                GlassMaterialProfile::Clear,
                GlassMaterialProfile::Regular,
                GlassMaterialProfile::Solid,
            ] {
                let dark_surface = composite_over(profile.scrim_color(true, false), backdrop);
                assert!(
                    wcag_contrast_ratio(dark_primary, dark_surface) >= 4.5,
                    "dark primary failed for {profile:?} over {backdrop:?}"
                );
                assert!(
                    wcag_contrast_ratio(dark_secondary, dark_surface) >= 4.5,
                    "dark secondary failed for {profile:?} over {backdrop:?}"
                );

                let light_surface = composite_over(profile.scrim_color(false, false), backdrop);
                assert!(
                    wcag_contrast_ratio(light_primary, light_surface) >= 4.5,
                    "light primary failed for {profile:?} over {backdrop:?}"
                );
                assert!(
                    wcag_contrast_ratio(light_secondary, light_surface) >= 4.5,
                    "light secondary failed for {profile:?} over {backdrop:?}"
                );

                let fb_dark = composite_over(profile.fallback_color(true, false), backdrop);
                assert!(wcag_contrast_ratio(dark_secondary, fb_dark) >= 4.5);
                let fb_light = composite_over(profile.fallback_color(false, false), backdrop);
                assert!(wcag_contrast_ratio(light_secondary, fb_light) >= 4.5);
            }
        }
    }

    #[test]
    fn increased_contrast_boosts_scrim_and_hairline() {
        let regular = GlassMaterialProfile::Regular;
        let scrim = regular.scrim_color(true, false);
        let scrim_hc = regular.scrim_color(true, true);
        let rim = regular.rim_color(true, false);
        let rim_hc = regular.rim_color(true, true);

        assert!(scrim_hc.a > scrim.a);
        assert!(rim_hc.a > rim.a);
        assert!(rim.a <= 0.10);
    }

    #[test]
    fn gpu_multi_layer_glass_stays_translucent_and_enables_continuous_corners() {
        let clear = GlassMaterialProfile::Clear;
        let regular = GlassMaterialProfile::Regular;

        // Single-member optical lenses activate glass.wgsl's continuous superellipse & crest.
        assert!(f32::from(clear.lens(px(20.0)).spacing) < 0.0);
        assert!(f32::from(regular.lens(px(20.0)).spacing) < 0.0);

        // Live GPU glass body stays genuinely translucent so real Snell refraction shines through.
        let clear_body = clear.gpu_body_color(true, false);
        let regular_body = regular.gpu_body_color(true, false);
        assert!(clear_body.a < regular_body.a);
        assert!(clear_body.a <= 0.15);
        assert!(regular_body.a <= 0.25);

        // Increased contrast cleanly restores high-opacity accessibility scrim.
        let regular_hc = regular.gpu_body_color(true, true);
        assert!(regular_hc.a >= 0.85);
    }

    #[test]
    fn custom_scrim_alpha_does_not_reclassify_gpu_tint_tier() {
        let mut regular_lower_scrim = GlassMaterialProfile::Regular.params();
        regular_lower_scrim.scrim_alpha_dark = 0.70;
        assert!(!regular_lower_scrim.clear_tint);
        assert_eq!(
            regular_lower_scrim.gpu_body_color(true, false),
            GlassMaterialProfile::Regular.gpu_body_color(true, false)
        );
        assert_eq!(
            regular_lower_scrim.gpu_sheen_colors(true),
            GlassMaterialProfile::Regular.params().gpu_sheen_colors(true)
        );

        let mut clear_higher_scrim = GlassMaterialProfile::Clear.params();
        clear_higher_scrim.scrim_alpha_dark = 0.90;
        assert!(clear_higher_scrim.clear_tint);
        assert_eq!(
            clear_higher_scrim.gpu_body_color(true, false),
            GlassMaterialProfile::Clear.gpu_body_color(true, false)
        );
        assert_eq!(
            clear_higher_scrim.gpu_sheen_colors(true),
            GlassMaterialProfile::Clear.params().gpu_sheen_colors(true)
        );
    }
}
