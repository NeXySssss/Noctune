//! Mobile GPU Liquid Glass widget engine (`NoctuneGlassPane`) and overlay z-order host
//! (`NoctuneOverlayHost`) for Noctune mobile on Makepad (Android GLES, iOS Metal, Linux OpenGL).
//!
//! # Architecture & Z-Order Contract
//!
//! Makepad's `Window` captures the body pass into a 6-level Gaussian mip pyramid
//! (`scene_texture` + `mip0_texture..mip5_texture`) ONLY on frames where a live glass surface
//! requested it (`request_window_gauss` / `request_window_gauss_held`) or armed the first frame
//! (`arm_gauss_capture`). Overlay draw lists composite in strict tier order:
//!
//! 1. **Body pass** (`shell_view` / `content_area`, and `player_shade` / `now_playing_overlay`
//!    when the full-screen player is open): scrollable feeds, artwork, track rows, and player
//!    backdrop. Captured into `GaussStack` when live glass is visible.
//! 2. **`OverlayTier::Under`** (`NoctuneGlassPane { overlay_under: true }`, e.g.
//!    `LiquidGlassDockPane` and `NowPlayingOverlay` controls `np_top_bar` / `np_rail`): floating
//!    bottom dock + mini-player capsule and player chrome. Paints ABOVE body content (refracting
//!    it live) while staying strictly BELOW all transient overlays in `NoctuneOverlayHost`.
//! 3. **`OverlayTier::Content`** (`NoctuneOverlayHost` via `begin_overlay_reuse`): wraps the
//!    transient modal/sheet/toast/auth stack (`track_actions`, `connect_sheet`, `toast_layer`,
//!    `auth_overlay`, `choice_sheet`). Opens an overlay ONLY when at least one child is visible;
//!    otherwise returns `DrawStep::done()` immediately at zero cost and passes 100% of touches
//!    through to the body pass (`shell_view` or `now_playing_overlay`).
//!    - Any `NoctuneGlassPane` placed INSIDE `NoctuneOverlayHost` sees
//!      `cx.is_drawing_overlay() == true` and paints inline in exact child order while still
//!      sampling `request_window_gauss_held` (`static_backdrop: true`) of whichever body-pass
//!      screen is active (`shell_view` OR `now_playing_overlay`).
//!
//! # Performance & Accessibility Invariants
//!
//! - **Zero idle spin:** The fragment/vertex shaders NEVER read `draw_pass.time`. Tactile press
//!   highlights use an explicit `press_amount` uniform driven by a bounded 110 ms `NextFrame`
//!   decay (or instant step when `reduced_motion` is true) that stops completely at rest.
//! - **Zero GPU capture in Solid mode:** When `solid_mode == true`, `role == Solid`,
//!   `MAKEPAD_NO_GAUSS` is set, or the pane is hidden, `NoctuneGlassPane` draws inline in normal
//!   flow with `opaque_surface = 1.0`, skips all texture fetches in the shader, and NEVER calls
//!   `request_window_gauss`, `request_window_gauss_held`, or `arm_gauss_capture`.
//! - **Identical geometry across modes:** `Sdf2d::box` uses a fixed `0.5dp` hairline inset and
//!   identical `corner_radius` (`2.0 * corner_radius` visual dp) in `Regular`, `Clear`, and
//!   `Solid` so toggling Reduce Transparency shifts zero layout pixels or touch targets.

use crate::theme::{srgb, wcag_contrast_ratio, MobileGlassPalette};
use makepad_widgets::gauss_view::{
    arm_gauss_capture, bind_gauss_snapshot, request_window_gauss, request_window_gauss_held,
    GaussBlurSnapshot,
};
use makepad_widgets::*;
use std::sync::OnceLock;
use std::time::Instant;

const PRESS_FADE_SECS: f32 = 0.11;

/// Material tier for Noctune Mobile Liquid Glass surfaces (`docs/LIQUID_GLASS.md` §2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GlassMaterialRole {
    /// Primary Liquid Glass surface for floating bottom dock + mini-player capsule and
    /// floating `LiquidGlassPlayerRail` capsules.
    ///
    /// Live bicubic B-spline backdrop blur (`blur_level = 3.4`, `edge_blur_level = 0.75`),
    /// visible optical edge lensing (`9.0dp` band, `3.2dp` peak displacement), dark-adaptive
    /// frosted readability scrim (`tint_alpha = 0.52`, `+0.22` over pure `#FFFFFF`, `>= 7.0:1` primary / `>= 4.5:1` secondary),
    /// directional top-lit Fresnel rim (`22%` top, `5%` bottom), faint lower inner shadow,
    /// soft elevation shadow, and `0.5dp` hairline seal.
    #[default]
    Regular,
    /// iOS 26 dark frosted sheet surface for transient modals and sheets
    /// (`TrackActionsSheet`, `ChoiceSheet`, `ConnectSheet`, `ToastBar`).
    ///
    /// Rich frosted diffusion blur (`blur_level = 3.8`, `edge_blur_level = 1.0`) and balanced
    /// frosted tint (`tint_alpha = 0.60`, `adaptive_scrim_boost = 0.16`) so blurred album art
    /// glows softly through the sheet instead of turning into an opaque brick, while primary text
    /// remains `>= 7.0:1`.
    Sheet,
    /// Compact crystal-clear control pill floating over rich full-bleed cover artwork or backdrop
    /// (e.g. Now Playing top-bar actions).
    ///
    /// Lighter blur (`1.6` interior / `0.4` edge), crisp edge lensing (`7.5dp` band, `2.8dp`
    /// displacement), local `28%` dark contrast scrim (`+0.20` over pure white covers), and
    /// crisp visible top Fresnel rim (`0.30`) + hairline seal (`0.16`).
    Clear,
    /// Reduce Transparency / fallback surface (`mobile_reduce_transparency`, `MAKEPAD_NO_GAUSS`,
    /// suspended, or no captured backdrop).
    ///
    /// Opaque theme surface + crisp hairline border with IDENTICAL geometry, radii, padding, and
    /// touch target coordinates, ZERO blur/lens cost, and ZERO window gauss captures.
    Solid,
}

/// Calibrated optical, scrim, rim, and shadow parameters for a [`GlassMaterialRole`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassOpticalParams {
    /// Makepad mip-pyramid interior blur level (`0.0` = sharp scene, `1.0` = mip0 .. `6.0` = mip5).
    pub blur_level: f32,
    /// Sharper mip-pyramid blur level blended toward the refracting edge.
    pub edge_blur_level: f32,
    /// Edge lensing band width inside the rounded boundary, in logical dp.
    pub lensing_width: f32,
    /// Peak glass thickness / Snell refraction scale at the edge boundary, in logical dp.
    pub lensing_strength: f32,
    /// Tangential RGB chromatic dispersion at the curved rim, in logical dp.
    pub dispersion: f32,
    /// Optical color saturation multiplier applied before the readability scrim (`1.0` = neutral).
    pub saturation: f32,
    /// Base readability tint/scrim color (sRGB, straight alpha = 1.0).
    pub tint_color: Vec4f,
    /// Base tint/scrim density over dark/typical backdrops (`0.0..=1.0`).
    pub tint_alpha: f32,
    /// Additional dark-adaptive scrim boost applied smoothly over bright/white backdrops.
    pub adaptive_scrim_boost: f32,
    /// Top-lit directional Fresnel rim alpha along the upper arc (`0.08..=0.14` for glass).
    pub rim_top_alpha: f32,
    /// Subtle reflected Fresnel rim alpha along the lower edge (`0.02..=0.05` for glass).
    pub rim_bottom_alpha: f32,
    /// Directional Fresnel rim band width, in logical dp.
    pub rim_width: f32,
    /// Lower inner shadow alpha giving glass perceived physical thickness.
    pub inner_shadow_alpha: f32,
    /// Lower inner shadow band width, in logical dp.
    pub inner_shadow_band: f32,
    /// Subtle hairline seal alpha closing unlit side edges.
    pub seal_alpha: f32,
    /// Hairline seal width (`0.5dp` standard).
    pub seal_width: f32,
    /// Drop shadow color with alpha.
    pub shadow_color: Vec4f,
    /// Scalar shadow opacity multiplier (`0.0..=1.0`).
    pub shadow_alpha: f32,
    /// Drop shadow geometry support radius, in logical dp.
    pub shadow_radius: f32,
    /// Drop shadow Gaussian sigma, in logical dp.
    pub shadow_sigma: f32,
    /// Drop shadow offset `(x, y)`, in logical dp.
    pub shadow_offset: Vec2f,
    /// `true` when this role renders as an opaque Solid surface without backdrop capture.
    pub opaque: bool,
}

impl GlassMaterialRole {
    /// Returns `true` for [`Self::Solid`].
    #[inline]
    #[must_use]
    pub const fn is_solid(self) -> bool {
        matches!(self, Self::Solid)
    }

    /// Returns calibrated mobile Liquid Glass optical parameters for this role.
    #[inline]
    #[must_use]
    pub const fn params(self) -> GlassOpticalParams {
        match self {
            Self::Regular => GlassOpticalParams {
                blur_level: 1.85,
                edge_blur_level: 0.30,
                lensing_width: 14.0,
                lensing_strength: 12.0,
                dispersion: 1.1,
                saturation: 1.38,
                tint_color: srgb(0x0d101b),
                tint_alpha: 0.34,
                adaptive_scrim_boost: 0.42,
                rim_top_alpha: 0.30,
                rim_bottom_alpha: 0.16,
                rim_width: 1.25,
                inner_shadow_alpha: 0.08,
                inner_shadow_band: 2.5,
                seal_alpha: 0.10,
                seal_width: 0.5,
                shadow_color: Vec4f {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    w: 0.30,
                },
                shadow_alpha: 1.0,
                shadow_radius: 16.0,
                shadow_sigma: 6.0,
                shadow_offset: Vec2f { x: 0.0, y: 5.0 },
                opaque: false,
            },
            Self::Sheet => GlassOpticalParams {
                blur_level: 2.50,
                edge_blur_level: 0.50,
                lensing_width: 12.0,
                lensing_strength: 9.5,
                dispersion: 0.7,
                saturation: 1.28,
                tint_color: srgb(0x0d101b),
                tint_alpha: 0.46,
                adaptive_scrim_boost: 0.32,
                rim_top_alpha: 0.28,
                rim_bottom_alpha: 0.14,
                rim_width: 1.25,
                inner_shadow_alpha: 0.08,
                inner_shadow_band: 2.5,
                seal_alpha: 0.10,
                seal_width: 0.5,
                shadow_color: Vec4f {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    w: 0.34,
                },
                shadow_alpha: 1.0,
                shadow_radius: 18.0,
                shadow_sigma: 7.0,
                shadow_offset: Vec2f { x: 0.0, y: 6.0 },
                opaque: false,
            },
            Self::Clear => GlassOpticalParams {
                blur_level: 0.65,
                edge_blur_level: 0.10,
                lensing_width: 12.0,
                lensing_strength: 14.0,
                dispersion: 1.5,
                saturation: 1.48,
                tint_color: srgb(0x0a0d16),
                tint_alpha: 0.16,
                adaptive_scrim_boost: 0.36,
                rim_top_alpha: 0.38,
                rim_bottom_alpha: 0.20,
                rim_width: 1.25,
                inner_shadow_alpha: 0.06,
                inner_shadow_band: 2.0,
                seal_alpha: 0.14,
                seal_width: 0.5,
                shadow_color: Vec4f {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    w: 0.24,
                },
                shadow_alpha: 1.0,
                shadow_radius: 12.0,
                shadow_sigma: 4.5,
                shadow_offset: Vec2f { x: 0.0, y: 3.0 },
                opaque: false,
            },
            Self::Solid => GlassOpticalParams {
                blur_level: 0.0,
                edge_blur_level: 0.0,
                lensing_width: 0.0,
                lensing_strength: 0.0,
                dispersion: 0.0,
                saturation: 1.0,
                tint_color: srgb(0x141418),
                tint_alpha: 1.0,
                adaptive_scrim_boost: 0.0,
                rim_top_alpha: 0.0,
                rim_bottom_alpha: 0.0,
                rim_width: 0.0,
                inner_shadow_alpha: 0.0,
                inner_shadow_band: 0.0,
                seal_alpha: 0.12,
                seal_width: 0.5,
                shadow_color: Vec4f {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    w: 0.24,
                },
                shadow_alpha: 0.85,
                shadow_radius: 16.0,
                shadow_sigma: 6.0,
                shadow_offset: Vec2f { x: 0.0, y: 5.0 },
                opaque: true,
            },
        }
    }
}

/// Returns `true` when `MAKEPAD_NO_GAUSS` is set in the process environment, matching Makepad's
/// own `gauss_view::gauss_disabled()` gate so Solid fallback engages with zero capture attempts.
#[inline]
#[must_use]
pub fn gauss_env_disabled() -> bool {
    static OFF: OnceLock<bool> = OnceLock::new();
    *OFF.get_or_init(|| std::env::var_os("MAKEPAD_NO_GAUSS").is_some())
}

/// Convert a desired visual corner radius in logical dp into Makepad's `Sdf2d::box` half-radius
/// (`corner_radius` / `border_radius`), which renders `2.0 * corner_radius` logical dp visually.
///
/// Non-finite or negative inputs clamp safely to `0.0`.
#[inline]
#[must_use]
pub fn visual_to_half_radius(visual_dp: f32) -> f32 {
    if !visual_dp.is_finite() || visual_dp <= 0.0 {
        return 0.0;
    }
    visual_dp * 0.5
}

/// Compute the Makepad `Sdf2d::box` half-radius (`corner_radius` / `border_radius`) for an inner
/// rounded element inset by `inset_dp` inside an outer container whose **visual** corner radius
/// is `outer_visual_dp`.
///
/// Formula (`docs/LIQUID_GLASS.md` §3):
/// - `inner_visual_dp = max(0.0, outer_visual_dp - max(0.0, inset_dp))`
/// - `half_radius = inner_visual_dp * 0.5`
///
/// Non-finite inputs clamp safely to `0.0`.
#[inline]
#[must_use]
pub fn concentric_half_radius(outer_visual_dp: f32, inset_dp: f32) -> f32 {
    if !outer_visual_dp.is_finite() || !inset_dp.is_finite() {
        return 0.0;
    }
    let inner_visual = (outer_visual_dp - inset_dp.max(0.0)).max(0.0);
    inner_visual * 0.5
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if edge1 <= edge0 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn rgb_to_srgb_luma(rgb: u32) -> f32 {
    let r = ((rgb >> 16) & 0xff) as f32 / 255.0;
    let g = ((rgb >> 8) & 0xff) as f32 / 255.0;
    let b = (rgb & 0xff) as f32 / 255.0;
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

#[inline]
fn vec4_to_rgb(c: Vec4f) -> u32 {
    let r = (c.x.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    let g = (c.y.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    let b = (c.z.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    (r << 16) | (g << 8) | b
}

/// Alpha-blend `tint_rgb` over `backdrop_rgb` in 8-bit sRGB (matching the GPU fragment shader's
/// `mix(sampled.rgb, self.tint_color.rgb, eff_tint_alpha)`).
#[inline]
#[must_use]
pub fn blend_srgb_rgb(backdrop_rgb: u32, tint_rgb: u32, alpha: f32) -> u32 {
    let a = if alpha.is_finite() {
        alpha.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let br = ((backdrop_rgb >> 16) & 0xff) as f32;
    let bg = ((backdrop_rgb >> 8) & 0xff) as f32;
    let bb = (backdrop_rgb & 0xff) as f32;
    let tr = ((tint_rgb >> 16) & 0xff) as f32;
    let tg = ((tint_rgb >> 8) & 0xff) as f32;
    let tb = (tint_rgb & 0xff) as f32;
    let r = (br + (tr - br) * a + 0.5).clamp(0.0, 255.0) as u32;
    let g = (bg + (tg - bg) * a + 0.5).clamp(0.0, 255.0) as u32;
    let b = (bb + (tb - bb) * a + 0.5).clamp(0.0, 255.0) as u32;
    (r << 16) | (g << 8) | b
}

/// CPU mirror of the fragment shader's dark-adaptive readability scrim density over `backdrop_rgb`.
#[inline]
#[must_use]
pub fn effective_scrim_alpha(params: &GlassOpticalParams, backdrop_rgb: u32) -> f32 {
    if params.opaque {
        return 1.0;
    }
    let bg_luma = rgb_to_srgb_luma(backdrop_rgb);
    let tint_luma = 0.2126 * params.tint_color.x
        + 0.7152 * params.tint_color.y
        + 0.0722 * params.tint_color.z;
    let dark_tint_mask = 1.0 - smoothstep(0.25, 0.45, tint_luma);
    let bright_bg = smoothstep(0.22, 0.92, bg_luma);
    (params.tint_alpha + bright_bg * params.adaptive_scrim_boost * dark_tint_mask).clamp(0.0, 0.92)
}

/// Evaluate the worst-case WCAG 2.1 contrast ratio of `fg_rgb` over `role` across extreme
/// pure-white (`#FFFFFF`) and pure-black (`#000000`) backdrops.
#[must_use]
pub fn worst_case_glass_contrast(role: GlassMaterialRole, fg_rgb: u32) -> f32 {
    let params = role.params();
    let tint_rgb = vec4_to_rgb(params.tint_color);
    let alpha_white = effective_scrim_alpha(&params, 0xffffff);
    let alpha_black = effective_scrim_alpha(&params, 0x000000);
    let surface_over_white = blend_srgb_rgb(0xffffff, tint_rgb, alpha_white);
    let surface_over_black = blend_srgb_rgb(0x000000, tint_rgb, alpha_black);
    wcag_contrast_ratio(fg_rgb, surface_over_white)
        .min(wcag_contrast_ratio(fg_rgb, surface_over_black))
}

/// Compute the minimum scrim alpha in `[0.0, 1.0]` needed for `fg_rgb` to reach at least
/// `min_ratio` WCAG 2.1 contrast over `tint_rgb` alpha-blended onto `backdrop_rgb`.
#[must_use]
pub fn min_scrim_alpha_for_contrast(
    fg_rgb: u32,
    tint_rgb: u32,
    backdrop_rgb: u32,
    min_ratio: f32,
) -> f32 {
    if !min_ratio.is_finite() || min_ratio <= 1.0 {
        return 0.0;
    }
    if wcag_contrast_ratio(fg_rgb, backdrop_rgb) >= min_ratio {
        return 0.0;
    }
    if wcag_contrast_ratio(fg_rgb, tint_rgb) < min_ratio {
        return 1.0;
    }
    let mut lo = 0.0_f32;
    let mut hi = 1.0_f32;
    for _ in 0..20 {
        let mid = (lo + hi) * 0.5;
        let blended = blend_srgb_rgb(backdrop_rgb, tint_rgb, mid);
        if wcag_contrast_ratio(fg_rgb, blended) >= min_ratio {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi
}

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.NoctuneGlassPaneBase = #(NoctuneGlassPane::register_widget(vm))
    mod.widgets.NoctuneOverlayHostBase = #(NoctuneOverlayHost::register_widget(vm))

    // Production Apple-inspired Liquid Glass GPU surface for Noctune Mobile.
    //
    // Texture slots 0..=6 match Makepad's `bind_gauss_snapshot` layout verbatim:
    //   slot 0: scene_texture, slots 1..=6: mip0_texture..mip5_texture.
    //
    // PERF LAW: This shader NEVER reads `draw_pass.time`, so idle frames consume zero GPU redraws.
    // Solid / Reduce Transparency mode branches on uniform `live_glass` (zero warp divergence,
    // zero texture fetches) and skips `request_window_gauss` / `arm_gauss_capture` in Rust.
    mod.widgets.NoctuneGlassPane = set_type_default() do mod.widgets.NoctuneGlassPaneBase{
        width: Fill
        height: Fit
        clip_x: false
        clip_y: false
        show_bg: true
        solid_mode: false
        overlay_under: false
        static_backdrop: false
        sample_backdrop: true

        draw_bg +: {
            scene_texture: texture_2d(float)
            mip0_texture: texture_2d(float)
            mip1_texture: texture_2d(float)
            mip2_texture: texture_2d(float)
            mip3_texture: texture_2d(float)
            mip4_texture: texture_2d(float)
            mip5_texture: texture_2d(float)

            has_gauss: uniform(0.0)
            source_size: uniform(vec2(1.0, 1.0))
            source_y_flip: uniform(0.0)

            // Regular profile defaults (pyramid levels 0..6, Snell squircle lensing in logical dp)
            blur_level: uniform(1.85)
            edge_blur_level: uniform(0.30)
            lensing_width: uniform(14.0)
            lensing_strength: uniform(12.0)
            dispersion: uniform(1.1)
            saturation: uniform(1.38)

            // 1.0 = opaque Solid fallback (zero lens/blur, zero texture fetches)
            opaque_surface: uniform(0.0)
            // 1.0 = sample_backdrop:false translucent glass over sibling overlay artwork
            translucent_over_parent: uniform(0.0)
            // Tactile press highlight (0..1), pushed from Rust without `draw_pass.time`
            press_amount: uniform(0.0)

            // Makepad Sdf2d::box renders a VISUAL radius of 2.0 * corner_radius.
            // Default 12.0 -> 24dp visual radius.
            corner_radius: uniform(12.0)
            // Optional bottom corner half-radius override (< 0.0 uses `corner_radius` uniformly).
            bottom_corner_radius: uniform(-1.0)

            // Dark-adaptive readability scrim for live glass
            tint_color: uniform(#x0d101b)
            tint_alpha: uniform(0.34)
            adaptive_scrim_boost: uniform(0.42)

            // Opaque Solid / fallback surface + crisp hairline border
            solid_color: uniform(#x141418)
            solid_border_color: uniform(#xffffff1f)

            // 0.5dp hairline seal for live glass edges
            border_color: uniform(#xffffff)
            border_alpha: uniform(0.10)
            border_width: uniform(0.5)

            // Directional key-lit + opposing exit-caustic rim
            rim_top_alpha: uniform(0.30)
            rim_bottom_alpha: uniform(0.16)
            rim_width: uniform(1.25)

            // Faint lower inner shadow for glass thickness
            inner_shadow_alpha: uniform(0.08)
            inner_shadow_band: uniform(2.5)

            // Static spatial-only banding dither (zero time dependency)
            noise_strength: uniform(0.002)
            layer_opacity: uniform(1.0)

            // Soft elevation shadow
            shadow_color: uniform(#x00000047)
            shadow_alpha: uniform(1.0)
            shadow_radius: uniform(16.0)
            shadow_sigma: uniform(6.0)
            shadow_offset: uniform(vec2(0.0, 5.0))

            rect_size2: varying(vec2(0.0))
            rect_size3: varying(vec2(0.0))
            rect_pos2: varying(vec2(0.0))
            sdf_rect_pos: varying(vec2(0.0))
            sdf_rect_size: varying(vec2(0.0))

            vertex: fn() {
                let min_offset = min(self.shadow_offset, vec2(0.0, 0.0))
                let sr = max(self.shadow_radius, 0.0)
                self.rect_size2 = self.rect_size + 2.0 * vec2(sr, sr)
                self.rect_size3 = self.rect_size2 + abs(self.shadow_offset)
                self.rect_pos2 = self.rect_pos - vec2(sr, sr) + min_offset
                // Constant 0.5dp hairline inset independent of border_width / Solid mode,
                // guaranteeing identical geometry and touch alignment across all roles.
                self.sdf_rect_size = max(self.rect_size - vec2(1.0, 1.0), vec2(1.0, 1.0))
                self.sdf_rect_pos = -min_offset + vec2(sr + 0.5, sr + 0.5)
                return self.clip_and_transform_vertex(self.rect_pos2, self.rect_size3)
            }

            // Bicubic B-spline reconstruction using 4 hardware bilinear taps (C2-smooth,
            // eliminates low-res mip texel lattice across Android GLES / iOS Metal / OpenGL).
            bicubic_h: fn(uv: vec2, size: vec2) -> vec4 {
                let tc = uv * size - 0.5
                let f = fract(tc)
                let tc0 = floor(tc)
                let f2 = f * f
                let f3 = f2 * f
                let omf = 1.0 - f
                let w1 = (f3 * 3.0 - f2 * 6.0 + 4.0) / 6.0
                let g0 = omf * omf * omf / 6.0 + w1
                let h0 = clamp((tc0 - 0.5 + w1 / g0) / size, vec2(0.0, 0.0), vec2(1.0, 1.0))
                let h1 = clamp((tc0 + 1.5 + (f3 / 6.0) / (1.0 - g0)) / size, vec2(0.0, 0.0), vec2(1.0, 1.0))
                return vec4(h0.x, h0.y, h1.x, h1.y)
            }

            bicubic_g0: fn(uv: vec2, size: vec2) -> vec2 {
                let f = fract(uv * size - 0.5)
                let f2 = f * f
                let omf = 1.0 - f
                return omf * omf * omf / 6.0 + (f2 * f * 3.0 - f2 * 6.0 + 4.0) / 6.0
            }

            sample_level: fn(level: float, uv: vec2) -> vec4 {
                let clamped_uv = clamp(uv, vec2(0.0, 0.0), vec2(1.0, 1.0))
                let source_uv = vec2(clamped_uv.x, mix(clamped_uv.y, 1.0 - clamped_uv.y, self.source_y_flip))
                let safe_uv = clamp(source_uv, vec2(0.0, 0.0), vec2(1.0, 1.0))
                if level < 0.5 {
                    return self.scene_texture.sample(safe_uv)
                }
                if level < 1.5 {
                    let size = max(self.mip0_texture.size(), vec2(1.0, 1.0))
                    let h = self.bicubic_h(safe_uv, size)
                    let g0 = self.bicubic_g0(safe_uv, size)
                    let g1 = 1.0 - g0
                    return self.mip0_texture.sample(vec2(h.x, h.y)) * (g0.x * g0.y)
                        + self.mip0_texture.sample(vec2(h.z, h.y)) * (g1.x * g0.y)
                        + self.mip0_texture.sample(vec2(h.x, h.w)) * (g0.x * g1.y)
                        + self.mip0_texture.sample(vec2(h.z, h.w)) * (g1.x * g1.y)
                }
                if level < 2.5 {
                    let size = max(self.mip1_texture.size(), vec2(1.0, 1.0))
                    let h = self.bicubic_h(safe_uv, size)
                    let g0 = self.bicubic_g0(safe_uv, size)
                    let g1 = 1.0 - g0
                    return self.mip1_texture.sample(vec2(h.x, h.y)) * (g0.x * g0.y)
                        + self.mip1_texture.sample(vec2(h.z, h.y)) * (g1.x * g0.y)
                        + self.mip1_texture.sample(vec2(h.x, h.w)) * (g0.x * g1.y)
                        + self.mip1_texture.sample(vec2(h.z, h.w)) * (g1.x * g1.y)
                }
                if level < 3.5 {
                    let size = max(self.mip2_texture.size(), vec2(1.0, 1.0))
                    let h = self.bicubic_h(safe_uv, size)
                    let g0 = self.bicubic_g0(safe_uv, size)
                    let g1 = 1.0 - g0
                    return self.mip2_texture.sample(vec2(h.x, h.y)) * (g0.x * g0.y)
                        + self.mip2_texture.sample(vec2(h.z, h.y)) * (g1.x * g0.y)
                        + self.mip2_texture.sample(vec2(h.x, h.w)) * (g0.x * g1.y)
                        + self.mip2_texture.sample(vec2(h.z, h.w)) * (g1.x * g1.y)
                }
                if level < 4.5 {
                    let size = max(self.mip3_texture.size(), vec2(1.0, 1.0))
                    let h = self.bicubic_h(safe_uv, size)
                    let g0 = self.bicubic_g0(safe_uv, size)
                    let g1 = 1.0 - g0
                    return self.mip3_texture.sample(vec2(h.x, h.y)) * (g0.x * g0.y)
                        + self.mip3_texture.sample(vec2(h.z, h.y)) * (g1.x * g0.y)
                        + self.mip3_texture.sample(vec2(h.x, h.w)) * (g0.x * g1.y)
                        + self.mip3_texture.sample(vec2(h.z, h.w)) * (g1.x * g1.y)
                }
                if level < 5.5 {
                    let size = max(self.mip4_texture.size(), vec2(1.0, 1.0))
                    let h = self.bicubic_h(safe_uv, size)
                    let g0 = self.bicubic_g0(safe_uv, size)
                    let g1 = 1.0 - g0
                    return self.mip4_texture.sample(vec2(h.x, h.y)) * (g0.x * g0.y)
                        + self.mip4_texture.sample(vec2(h.z, h.y)) * (g1.x * g0.y)
                        + self.mip4_texture.sample(vec2(h.x, h.w)) * (g0.x * g1.y)
                        + self.mip4_texture.sample(vec2(h.z, h.w)) * (g1.x * g1.y)
                }
                let size = max(self.mip5_texture.size(), vec2(1.0, 1.0))
                let h = self.bicubic_h(safe_uv, size)
                let g0 = self.bicubic_g0(safe_uv, size)
                let g1 = 1.0 - g0
                return self.mip5_texture.sample(vec2(h.x, h.y)) * (g0.x * g0.y)
                    + self.mip5_texture.sample(vec2(h.z, h.y)) * (g1.x * g0.y)
                    + self.mip5_texture.sample(vec2(h.x, h.w)) * (g0.x * g1.y)
                    + self.mip5_texture.sample(vec2(h.z, h.w)) * (g1.x * g1.y)
            }

            sample_blur: fn(level: float, uv: vec2) -> vec4 {
                let safe_level = clamp(level, 0.0, 6.0)
                if safe_level >= 5.999 {
                    return self.sample_level(6.0, uv)
                }
                let base_level = floor(safe_level)
                let t = safe_level - base_level
                let l1 = base_level
                let l2 = min(base_level + 1.0, 6.0)
                let blend = t * t * (3.0 - 2.0 * t)
                let c1 = self.sample_level(l1, uv)
                let c2 = self.sample_level(l2, uv)
                return c1.mix(c2, blend)
            }

            rounded_edge_normal: fn(shape: float) -> vec2 {
                let gradient = vec2(dFdx(shape), dFdy(shape))
                if length(gradient) > 0.00001 {
                    return normalize(gradient)
                }
                return vec2(0.0, 1.0)
            }

            pixel: fn() {
                let vp = self.pos * self.rect_size3
                let sdf = Sdf2d.viewport(vp)
                let short_side = min(self.sdf_rect_size.x, self.sdf_rect_size.y)
                let max_half_r = max(short_side * 0.25, 0.5)
                let r_top = clamp(self.corner_radius, 0.5, max_half_r)
                let has_bot_r = step(0.0, self.bottom_corner_radius)
                let r_bot = mix(r_top, clamp(self.bottom_corner_radius, 0.0, max_half_r), has_bot_r)
                if self.bottom_corner_radius >= 0.0 {
                    sdf.box_all(
                        self.sdf_rect_pos.x
                        self.sdf_rect_pos.y
                        self.sdf_rect_size.x
                        self.sdf_rect_size.y
                        r_top
                        r_top
                        r_bot
                        r_bot
                    )
                } else {
                    sdf.box(
                        self.sdf_rect_pos.x
                        self.sdf_rect_pos.y
                        self.sdf_rect_size.x
                        self.sdf_rect_size.y
                        r_top
                    )
                }

                // Soft analytical elevation shadow outside the glass boundary
                if sdf.shape > -1.0 && self.shadow_radius > 0.5 && self.shadow_alpha > 0.001 {
                    let sigma = mix(self.shadow_radius * 0.5, self.shadow_sigma, step(0.001, self.shadow_sigma))
                    let lower = self.sdf_rect_pos + self.shadow_offset
                    let upper = self.sdf_rect_pos + self.sdf_rect_size + self.shadow_offset
                    let safe_sigma = max(sigma, 0.5)
                    let mid_y = (lower.y + upper.y) * 0.5
                    let bot_t = smoothstep(mid_y - safe_sigma, mid_y + safe_sigma, vp.y)
                    let shadow_r = mix(r_top, r_bot, bot_t) * 2.0
                    let v = GaussShadow.rounded_box_shadow(
                        lower
                        upper
                        vp
                        safe_sigma
                        shadow_r
                    )
                    sdf.clear(vec4(
                        self.shadow_color.rgb
                        self.shadow_color.a * v * clamp(self.shadow_alpha, 0.0, 1.0)
                    ))
                }

                let depth = max(-sdf.shape, 0.0)
                let press = clamp(self.press_amount, 0.0, 1.0)
                let is_opaque = step(0.5, self.opaque_surface)
                let live_glass = step(0.5, self.has_gauss) * (1.0 - is_opaque)
                let parent_glass = step(0.5, self.translucent_over_parent) * (1.0 - is_opaque) * (1.0 - live_glass)

                if live_glass > 0.5 {
                    let normal = self.rounded_edge_normal(sdf.shape)
                    let band_cap = max(short_side * 0.32, 2.0)
                    let band = min(max(self.lensing_width, 2.0), band_cap)
                    let depth_px = self.lensing_strength * (band / max(self.lensing_width, 1.0)) * (1.0 - 0.15 * press)
                    let edge_t = 1.0 - smoothstep(0.0, band, depth)

                    // Exact algebraic Snell's law refraction over millkivey `soft` squircle bevel.
                    let t_s = clamp(depth / band, 0.002, 0.999)
                    let u_s = 1.0 - t_s
                    let u2 = u_s * u_s
                    let one_minus_u4 = max(1.0 - u2 * u2, 0.00001)
                    let h_s = pow(one_minus_u4, 0.25)
                    let dh_dt = (u_s * u2) / pow(one_minus_u4, 0.75)
                    let slope = dh_dt * (depth_px / band)
                    let inv_len = 1.0 / sqrt(1.0 + slope * slope)
                    let sin_a = slope * inv_len
                    let cos_a = inv_len
                    let sin_b = sin_a / 1.5
                    let cos_b = sqrt(max(1.0 - sin_b * sin_b, 0.000001))
                    let tan_diff = (sin_a * cos_b - cos_a * sin_b) / max(cos_a * cos_b + sin_a * sin_b, 0.0001)
                    let snell_bend = clamp((h_s * depth_px + 0.35 * depth_px) * tan_diff, 0.0, depth_px) * step(depth, band)

                    let src = max(self.source_size, vec2(1.0, 1.0))
                    let screen_pos = self.rect_pos2 + vp
                    // Inward refraction along the negative outward normal.
                    let displaced = screen_pos - normal * snell_bend
                    let q = clamp(displaced / src, vec2(0.0, 0.0), vec2(1.0, 1.0))
                    let level = mix(self.blur_level, self.edge_blur_level, edge_t * edge_t)
                    let sampled = self.sample_blur(level, q)

                    // Tangential RGB chromatic dispersion along the curved bezel.
                    let disp_fade = 1.0 - smoothstep(0.55, 1.0, depth / band)
                    let mut refracted_rgb = sampled.rgb
                    if disp_fade > 0.02 && self.dispersion > 0.01 {
                        let tangent = vec2(-normal.y, normal.x)
                        let d_uv = tangent * (self.dispersion * disp_fade) / src
                        let sr = self.sample_blur(self.edge_blur_level, clamp(q - d_uv, vec2(0.0, 0.0), vec2(1.0, 1.0))).r
                        let sb = self.sample_blur(self.edge_blur_level, clamp(q + d_uv, vec2(0.0, 0.0), vec2(1.0, 1.0))).b
                        refracted_rgb = vec3(sr, sampled.g, sb)
                    }

                    // Optical color vibrancy boost BEFORE dark-adaptive readability scrim.
                    let raw_luma = dot(refracted_rgb, vec3(0.2126, 0.7152, 0.0722))
                    let vibrant_rgb = clamp(mix(vec3(raw_luma, raw_luma, raw_luma), refracted_rgb, max(self.saturation, 0.0)), vec3(0.0, 0.0, 0.0), vec3(1.0, 1.0, 1.0))

                    // Dark-adaptive readability scrim: stays crystal-clear over dark/colorful covers
                    // and smoothly boosts over bright/white covers to maintain >= 4.5:1 / >= 7.0:1 contrast.
                    let bg_luma = dot(vibrant_rgb, vec3(0.2126, 0.7152, 0.0722))
                    let tint_luma = dot(self.tint_color.rgb, vec3(0.2126, 0.7152, 0.0722))
                    let dark_tint_mask = 1.0 - smoothstep(0.25, 0.45, tint_luma)
                    let bright_bg = smoothstep(0.22, 0.92, bg_luma)
                    let eff_tint_alpha = clamp(
                        self.tint_alpha + bright_bg * self.adaptive_scrim_boost * dark_tint_mask,
                        0.0,
                        0.92
                    )
                    let material = mix(vibrant_rgb, self.tint_color.rgb, eff_tint_alpha)

                    // Faint lower inner shadow + directional key (-20 deg) & opposing exit-caustic rim (`millkivey` lightAt)
                    let inner_shadow = (1.0 - smoothstep(0.0, max(self.inner_shadow_band, 0.01), depth))
                        * (0.20 + 0.80 * max(normal.y, 0.0))
                        * self.inner_shadow_alpha
                    let f_dir = dot(normal, normalize(vec2(-0.34, -0.94)))
                    let top_dir = pow(max(f_dir, 0.00001), 1.6)
                    let bot_dir = pow(max(-f_dir, 0.00001), 1.6)
                    let e_rim = depth / max(self.rim_width, 0.5)
                    let re = (e_rim - 0.72) / 0.62
                    let rg = max(e_rim - 0.8, 0.0) / 2.8
                    let rim_line = exp(-(re * re))
                    let rim_glow = exp(-(rg * rg)) * 0.30
                    let rim = rim_line * (top_dir * (self.rim_top_alpha + 0.05 * press) + bot_dir * self.rim_bottom_alpha + 0.04)
                        + rim_glow * (top_dir * self.rim_top_alpha + bot_dir * self.rim_bottom_alpha)
                    let shaded = mix(
                        material * (1.0 - inner_shadow),
                        vec3(1.0, 1.0, 1.0),
                        clamp(rim + press * 0.06, 0.0, 1.0)
                    )
                    let noise = (Math.random_2d(screen_pos) - 0.5) * self.noise_strength
                    let final_rgb = clamp(shaded + noise, vec3(0.0, 0.0, 0.0), vec3(1.0, 1.0, 1.0))

                    // Live captured glass replaces the background at alpha 1.0 (zero ghosting)
                    sdf.fill_keep(vec4(final_rgb, 1.0))
                    if self.border_width > 0.0 && self.border_alpha > 0.001 {
                        sdf.stroke(vec4(self.border_color.rgb, self.border_alpha), self.border_width)
                    }
                } else if parent_glass > 0.5 {
                    // Translucent optical glass over sibling overlay artwork (`sample_backdrop: false`)
                    let normal = self.rounded_edge_normal(sdf.shape)
                    let top_facing = pow(max(dot(normal, normalize(vec2(-0.14, -1.0))), 0.00001), 1.15)
                    let bottom_facing = pow(max(dot(normal, normalize(vec2(0.14, 1.0))), 0.00001), 1.35)
                    let rim_mask = 1.0 - smoothstep(0.0, max(self.rim_width, 0.01), depth)
                    let rim = rim_mask * (
                        top_facing * (self.rim_top_alpha + 0.04 * press)
                        + bottom_facing * self.rim_bottom_alpha
                    )
                    let fill_rgb = mix(self.tint_color.rgb, vec3(1.0, 1.0, 1.0), clamp(press * 0.08, 0.0, 1.0))
                    sdf.fill_keep(vec4(fill_rgb, clamp(self.tint_alpha, 0.0, 0.96)))
                    if rim > 0.001 {
                        sdf.fill_keep(vec4(1.0, 1.0, 1.0, clamp(rim, 0.0, 1.0)))
                    }
                    if self.border_width > 0.0 && self.border_alpha > 0.001 {
                        sdf.stroke(vec4(self.border_color.rgb, self.border_alpha), self.border_width)
                    }
                } else {
                    // Solid / Reduce Transparency / pre-capture fallback: zero texture fetches
                    let solid_rgb = mix(self.solid_color.rgb, vec3(1.0, 1.0, 1.0), press * 0.08)
                    sdf.fill_keep(vec4(solid_rgb, 1.0))
                    if self.border_width > 0.0 && self.solid_border_color.a > 0.001 {
                        sdf.stroke(self.solid_border_color, self.border_width)
                    }
                }

                return sdf.result * clamp(self.layer_opacity, 0.0, 1.0)
            }
        }
    }

    // Floating bottom dock + mini-player capsule (`Regular` role, `OverlayTier::Under`, live scroll refraction).
    mod.widgets.LiquidGlassDockPane = mod.widgets.NoctuneGlassPane{
        overlay_under: true
        static_backdrop: false
        sample_backdrop: true
        draw_bg +: {
            corner_radius: 14.0
            blur_level: 1.85
            edge_blur_level: 0.30
            lensing_width: 14.0
            lensing_strength: 12.0
            dispersion: 1.1
            saturation: 1.38
            tint_color: #x0d101b
            tint_alpha: 0.34
            adaptive_scrim_boost: 0.42
            rim_top_alpha: 0.30
            rim_bottom_alpha: 0.16
            rim_width: 1.25
            inner_shadow_alpha: 0.08
            inner_shadow_band: 2.5
            border_alpha: 0.10
            border_width: 0.5
            shadow_color: #x0000004d
            shadow_radius: 16.0
            shadow_sigma: 6.0
            shadow_offset: vec2(0.0, 5.0)
        }
    }

    // Compact menus & modal sheets (`ConnectSheet`, `TrackActionsSheet`, `ChoiceSheet`):
    // `Sheet` role with `static_backdrop: true` (`request_window_gauss_held`) so the background
    // is captured ONCE on open and NOT re-captured on every tap/drag inside the sheet.
    mod.widgets.LiquidGlassSheetPane = mod.widgets.NoctuneGlassPane{
        overlay_under: false
        static_backdrop: true
        sample_backdrop: true
        draw_bg +: {
            corner_radius: 12.0
            blur_level: 2.50
            edge_blur_level: 0.50
            lensing_width: 12.0
            lensing_strength: 9.5
            dispersion: 0.7
            saturation: 1.28
            tint_color: #x0d101b
            tint_alpha: 0.46
            adaptive_scrim_boost: 0.32
            rim_top_alpha: 0.28
            rim_bottom_alpha: 0.14
            rim_width: 1.25
            inner_shadow_alpha: 0.08
            inner_shadow_band: 2.5
            border_alpha: 0.10
            border_width: 0.5
            shadow_color: #x00000057
            shadow_radius: 18.0
            shadow_sigma: 7.0
            shadow_offset: vec2(0.0, 6.0)
        }
    }

    // Compact control pill over rich full-bleed cover/backdrop (`Clear` role: crystal-clear
    // Snell lensing, subtle chromatic dispersion, directional rim 0.38 & seal 0.14).
    mod.widgets.LiquidGlassClearPill = mod.widgets.NoctuneGlassPane{
        width: Fit
        height: 44
        overlay_under: false
        static_backdrop: false
        sample_backdrop: true
        draw_bg +: {
            corner_radius: 11.0
            blur_level: 0.65
            edge_blur_level: 0.10
            lensing_width: 12.0
            lensing_strength: 14.0
            dispersion: 1.5
            saturation: 1.48
            tint_color: #x0a0d16
            tint_alpha: 0.16
            adaptive_scrim_boost: 0.36
            rim_top_alpha: 0.38
            rim_bottom_alpha: 0.20
            rim_width: 1.25
            inner_shadow_alpha: 0.06
            inner_shadow_band: 2.0
            border_alpha: 0.14
            border_width: 0.5
            shadow_color: #x0000003d
            shadow_radius: 12.0
            shadow_sigma: 4.5
            shadow_offset: vec2(0.0, 3.0)
        }
    }

    // Full-player floating rail capsule (`Regular` role).
    mod.widgets.LiquidGlassRailPane = mod.widgets.NoctuneGlassPane{
        overlay_under: false
        static_backdrop: false
        sample_backdrop: true
        draw_bg +: {
            corner_radius: 13.0
            blur_level: 1.85
            edge_blur_level: 0.30
            lensing_width: 14.0
            lensing_strength: 12.0
            dispersion: 1.1
            saturation: 1.38
            tint_color: #x0d101b
            tint_alpha: 0.34
            adaptive_scrim_boost: 0.42
            rim_top_alpha: 0.30
            rim_bottom_alpha: 0.16
            rim_width: 1.25
            inner_shadow_alpha: 0.08
            inner_shadow_band: 2.5
            border_alpha: 0.10
            border_width: 0.5
            shadow_color: #x00000047
            shadow_radius: 14.0
            shadow_sigma: 5.5
            shadow_offset: vec2(0.0, 4.0)
        }
    }

    // Plain overlay host (`OverlayTier::Content`) wrapping modals, sheets, toasts, auth, and
    // full-screen player so they ALWAYS paint strictly above `NoctuneGlassPane { overlay_under: true }`.
    mod.widgets.NoctuneOverlayHost = set_type_default() do mod.widgets.NoctuneOverlayHostBase{
        width: Fill
        height: Fill
        flow: Overlay
        show_bg: false
    }
}

#[derive(Script, WidgetRef, WidgetSet, WidgetRegister)]
pub struct NoctuneGlassPane {
    #[source]
    source: ScriptObjectRef,
    #[deref]
    pub view: View,
    /// When `true`, renders as an opaque Solid theme surface with crisp hairline border,
    /// zero blur/lens sampling, and zero `request_window_gauss` / `arm_gauss_capture` calls.
    #[live(false)]
    pub solid_mode: bool,
    /// When `true` (e.g. floating bottom dock), opens its overlay via `begin_overlay_under`
    /// (`OverlayTier::Under`) so it refracts scrolling content while staying strictly below
    /// `NoctuneOverlayHost` (`OverlayTier::Content`) and plain overlays.
    #[live(false)]
    pub overlay_under: bool,
    /// When `true` (e.g. `ConnectSheet`, `TrackActionsSheet`, `ChoiceSheet`), uses
    /// `request_window_gauss_held` so the backdrop is captured once on open and held static
    /// across taps and drags inside the sheet.
    #[live(false)]
    pub static_backdrop: bool,
    /// When `true` (default), samples the window's Gaussian backdrop pyramid. Set to `false`
    /// only when the pane floats over sibling artwork rendered inside the same overlay pass
    /// (e.g. inside `NowPlayingOverlay` when `shell_view` is hidden) so it composites translucent
    /// optical glass with Fresnel rim directly over its sibling without sampling an empty body.
    #[live(true)]
    pub sample_backdrop: bool,
    #[rust]
    draw_list: Option<DrawList2d>,
    #[rust]
    overlay_began: Option<u64>,
    #[rust]
    inline_began: Option<u64>,
    #[rust]
    held: Option<GaussBlurSnapshot>,
    #[rust]
    role: GlassMaterialRole,
    #[rust]
    press_amount: f32,
    #[rust]
    press_fade: Option<(NextFrame, Instant)>,
    #[rust]
    inline_body_pass: bool,
}

impl ScriptHook for NoctuneGlassPane {
    fn on_after_apply(
        &mut self,
        vm: &mut ScriptVm,
        apply: &Apply,
        _scope: &mut Scope,
        _value: ScriptValue,
    ) {
        let effective_solid = self.is_effective_solid() || self.inline_body_pass;
        let translucent_parent = !effective_solid && !self.sample_backdrop;
        if effective_solid {
            self.held = None;
        } else if self.view.visible
            && self.sample_backdrop
            && !apply.is_animate()
            && !apply.is_reload()
        {
            vm.with_cx_mut(arm_gauss_capture);
        }
        vm.with_cx_mut(|cx| {
            self.sync_mode_uniforms(cx, effective_solid, translucent_parent);
        });
    }
}

impl NoctuneGlassPane {
    /// Returns the active [`GlassMaterialRole`] configured on this pane.
    #[inline]
    #[must_use]
    pub fn role(&self) -> GlassMaterialRole {
        self.role
    }

    /// Returns `true` when this pane is currently operating in Solid / Reduce Transparency mode
    /// (via `solid_mode`, `GlassMaterialRole::Solid`, or `MAKEPAD_NO_GAUSS`).
    #[inline]
    #[must_use]
    pub fn is_effective_solid(&self) -> bool {
        self.solid_mode || self.role.is_solid() || gauss_env_disabled()
    }

    /// Returns `true` when this pane is temporarily forced to draw inline in the current body
    /// pass (skipping `OverlayTier::Under`) so sibling body overlays such as the sliding player
    /// paint strictly above it while child touch targets remain visible and interactive.
    #[inline]
    #[must_use]
    pub fn is_inline_body_pass(&self) -> bool {
        self.inline_body_pass
    }

    /// Temporarily force inline body-pass drawing (skipping `begin_overlay_under` / gauss capture)
    /// while preserving widget visibility and touch delivery for child controls.
    pub fn set_inline_body_pass(&mut self, cx: &mut Cx, inline: bool) {
        if self.inline_body_pass == inline {
            return;
        }
        self.inline_body_pass = inline;
        if inline {
            self.held = None;
            self.overlay_began = None;
            self.inline_began = None;
            self.sync_mode_uniforms(cx, true, false);
        } else {
            let now_solid = self.is_effective_solid();
            let translucent_parent = !now_solid && !self.sample_backdrop;
            self.sync_mode_uniforms(cx, now_solid, translucent_parent);
            if !now_solid && self.view.visible && self.sample_backdrop {
                arm_gauss_capture(cx);
            }
        }
        cx.redraw_all();
    }

    fn set_uniform_1(&mut self, cx: &mut Cx, id: LiveId, val: f32) {
        let vars = &mut self.view.draw_bg.draw_vars;
        vars.set_uniform(cx, id, &[val]);
        vars.set_uniform_on_area(cx, id, &[val]);
    }

    fn set_uniform_2(&mut self, cx: &mut Cx, id: LiveId, v: Vec2f) {
        let vars = &mut self.view.draw_bg.draw_vars;
        vars.set_uniform(cx, id, &[v.x, v.y]);
        vars.set_uniform_on_area(cx, id, &[v.x, v.y]);
    }

    fn set_uniform_4(&mut self, cx: &mut Cx, id: LiveId, v: Vec4f) {
        let vars = &mut self.view.draw_bg.draw_vars;
        vars.set_uniform(cx, id, &[v.x, v.y, v.z, v.w]);
        vars.set_uniform_on_area(cx, id, &[v.x, v.y, v.z, v.w]);
    }

    fn sync_mode_uniforms(&mut self, cx: &mut Cx, solid: bool, translucent_parent: bool) {
        self.set_uniform_1(cx, live_id!(opaque_surface), if solid { 1.0 } else { 0.0 });
        self.set_uniform_1(
            cx,
            live_id!(translucent_over_parent),
            if translucent_parent { 1.0 } else { 0.0 },
        );
    }

    // Never call `set_uniform_on_area` inside `draw_walk`: Makepad marks `paint_dirty = true`
    // unconditionally on every area uniform write, causing continuous GPU frame spins.
    fn sync_mode_uniforms_draw(&mut self, cx: &mut Cx, solid: bool, translucent_parent: bool) {
        let vars = &mut self.view.draw_bg.draw_vars;
        vars.set_uniform(cx, live_id!(opaque_surface), &[if solid { 1.0 } else { 0.0 }]);
        vars.set_uniform(
            cx,
            live_id!(translucent_over_parent),
            &[if translucent_parent { 1.0 } else { 0.0 }],
        );
    }

    fn request_snapshot(&mut self, cx: &mut Cx2d) -> Option<GaussBlurSnapshot> {
        if self.static_backdrop {
            request_window_gauss_held(cx, &mut self.held)
        } else {
            request_window_gauss(cx)
        }
    }

    /// Switch this pane's optical material role (`Regular`, `Clear`, or `Solid`).
    ///
    /// Preserves custom `solid_color` / `solid_border_color` and `corner_radius` set by the theme
    /// or layout, while updating blur, edge lensing, scrim, directional Fresnel rim, inner shadow,
    /// and elevation shadow uniforms.
    pub fn set_glass_role(&mut self, cx: &mut Cx, role: GlassMaterialRole) {
        let was_solid = self.is_effective_solid();
        self.role = role;
        let params = role.params();
        let now_solid = self.is_effective_solid();
        let translucent_parent = !now_solid && !self.sample_backdrop;

        self.set_uniform_1(cx, live_id!(blur_level), params.blur_level);
        self.set_uniform_1(cx, live_id!(edge_blur_level), params.edge_blur_level);
        self.set_uniform_1(cx, live_id!(lensing_width), params.lensing_width);
        self.set_uniform_1(cx, live_id!(lensing_strength), params.lensing_strength);
        self.set_uniform_1(cx, live_id!(dispersion), params.dispersion);
        self.set_uniform_1(cx, live_id!(saturation), params.saturation);
        self.set_uniform_4(cx, live_id!(tint_color), params.tint_color);
        self.set_uniform_1(cx, live_id!(tint_alpha), params.tint_alpha);
        self.set_uniform_1(
            cx,
            live_id!(adaptive_scrim_boost),
            params.adaptive_scrim_boost,
        );
        self.set_uniform_1(cx, live_id!(rim_top_alpha), params.rim_top_alpha);
        self.set_uniform_1(cx, live_id!(rim_bottom_alpha), params.rim_bottom_alpha);
        self.set_uniform_1(cx, live_id!(rim_width), params.rim_width);
        self.set_uniform_1(cx, live_id!(inner_shadow_alpha), params.inner_shadow_alpha);
        self.set_uniform_1(cx, live_id!(inner_shadow_band), params.inner_shadow_band);
        self.set_uniform_1(cx, live_id!(border_alpha), params.seal_alpha);
        self.set_uniform_1(cx, live_id!(border_width), params.seal_width);
        self.set_uniform_4(cx, live_id!(shadow_color), params.shadow_color);
        self.set_uniform_1(cx, live_id!(shadow_alpha), params.shadow_alpha);
        self.set_uniform_1(cx, live_id!(shadow_radius), params.shadow_radius);
        self.set_uniform_1(cx, live_id!(shadow_sigma), params.shadow_sigma);
        self.set_uniform_2(cx, live_id!(shadow_offset), params.shadow_offset);
        self.sync_mode_uniforms(
            cx,
            now_solid || self.inline_body_pass,
            if self.inline_body_pass {
                false
            } else {
                translucent_parent
            },
        );

        if now_solid || self.inline_body_pass {
            self.held = None;
            self.overlay_began = None;
            self.inline_began = None;
        } else if was_solid && self.view.visible && self.sample_backdrop {
            arm_gauss_capture(cx);
        }

        if was_solid != now_solid {
            cx.redraw_all();
        } else {
            self.redraw(cx);
        }
    }

    /// Enable or disable Solid / Reduce Transparency mode without overwriting DSL/theme optical
    /// parameters (`blur_level`, `tint_color`, `solid_color`, `corner_radius`).
    ///
    /// When `solid` is `true`, clears any held snapshot, disables window gauss requests, and
    /// switches back to inline normal-flow drawing at zero GPU backdrop cost.
    pub fn set_solid_mode(&mut self, cx: &mut Cx, solid: bool) {
        let was_solid = self.is_effective_solid();
        self.solid_mode = solid;
        let now_solid = self.is_effective_solid();
        let translucent_parent = !now_solid && !self.sample_backdrop;
        self.sync_mode_uniforms(
            cx,
            now_solid || self.inline_body_pass,
            if self.inline_body_pass {
                false
            } else {
                translucent_parent
            },
        );

        if now_solid || self.inline_body_pass {
            self.held = None;
            self.overlay_began = None;
            self.inline_began = None;
        } else if was_solid && self.view.visible && self.sample_backdrop {
            arm_gauss_capture(cx);
        }

        if was_solid != now_solid {
            // Crossing overlay <-> normal-flow boundary requires a full pass redraw so Makepad's
            // `Overlay::end` immediately drops or attaches our overlay sub-list cleanly.
            cx.redraw_all();
        }
    }

    /// Toggle whether this pane samples the window's Gaussian backdrop (`true`, default) or
    /// composites translucent optical glass over sibling artwork inside an overlay (`false`).
    pub fn set_sample_backdrop(&mut self, cx: &mut Cx, sample_backdrop: bool) {
        if self.sample_backdrop == sample_backdrop {
            return;
        }
        self.sample_backdrop = sample_backdrop;
        let solid = self.is_effective_solid();
        let translucent_parent = !solid && !self.sample_backdrop;
        self.sync_mode_uniforms(
            cx,
            solid || self.inline_body_pass,
            if self.inline_body_pass {
                false
            } else {
                translucent_parent
            },
        );
        if !sample_backdrop || self.inline_body_pass {
            self.held = None;
        } else if !solid && self.view.visible {
            arm_gauss_capture(cx);
        }
        self.redraw(cx);
    }

    /// Update theme-driven glass tint and Solid fallback surface + hairline border colors.
    pub fn set_tint_and_solid(
        &mut self,
        cx: &mut Cx,
        tint: Vec4f,
        tint_alpha: f32,
        solid_bg: Vec4f,
        solid_border: Vec4f,
    ) {
        let clamped_alpha = if tint_alpha.is_finite() {
            tint_alpha.clamp(0.0, 1.0)
        } else {
            0.56
        };
        self.set_uniform_4(cx, live_id!(tint_color), tint);
        self.set_uniform_1(cx, live_id!(tint_alpha), clamped_alpha);
        self.set_uniform_4(cx, live_id!(solid_color), solid_bg);
        self.set_uniform_4(cx, live_id!(solid_border_color), solid_border);
        self.redraw(cx);
    }

    /// Apply a resolved [`MobileGlassPalette`] for `role` in a single call (wires tint, Solid
    /// fallback surface + hairline border, directional Fresnel rim alphas, and role optical
    /// parameters while respecting active `solid_mode`).
    pub fn apply_glass_palette(
        &mut self,
        cx: &mut Cx,
        palette: &MobileGlassPalette,
        role: GlassMaterialRole,
    ) {
        self.set_glass_role(cx, role);
        let role_params = role.params();
        let (tint, tint_alpha, adaptive_boost) = match role {
            GlassMaterialRole::Clear => (
                srgb(palette.clear_scrim_hex),
                palette.clear_scrim_alpha.clamp(0.0, 0.92),
                palette.clear_adaptive_boost.clamp(0.0, 0.50),
            ),
            GlassMaterialRole::Regular => (
                srgb(palette.regular_tint_hex),
                palette.regular_tint_alpha.clamp(0.0, 0.92),
                palette.regular_adaptive_boost.clamp(0.0, 0.50),
            ),
            GlassMaterialRole::Sheet => (
                srgb(palette.sheet_tint_hex),
                palette.sheet_tint_alpha.clamp(0.0, 0.92),
                palette.sheet_adaptive_boost.clamp(0.0, 0.50),
            ),
            GlassMaterialRole::Solid => (palette.solid_bg, 1.0, 0.0),
        };
        self.set_tint_and_solid(cx, tint, tint_alpha, palette.solid_bg, palette.solid_border);
        self.set_uniform_1(cx, live_id!(adaptive_scrim_boost), adaptive_boost);
        match role {
            GlassMaterialRole::Regular => {
                self.set_rim_alphas(cx, palette.rim_top_alpha, palette.rim_bottom_alpha);
            }
            GlassMaterialRole::Sheet => {
                self.set_rim_alphas(cx, role_params.rim_top_alpha, role_params.rim_bottom_alpha);
            }
            GlassMaterialRole::Clear => {
                self.set_rim_alphas(cx, palette.clear_rim_top_alpha, role_params.rim_bottom_alpha);
                self.set_uniform_1(cx, live_id!(border_alpha), palette.clear_border_alpha);
            }
            GlassMaterialRole::Solid => {}
        }
    }

    /// Set the SDF corner half-radius in logical dp.
    ///
    /// **Makepad `Sdf2d::box` convention:** `Sdf2d::box` renders a **visual** corner radius of
    /// `2.0 * half_radius` logical dp (e.g., pass `12.0` for a `24dp` visual radius, or use
    /// [`visual_to_half_radius`] / [`concentric_half_radius`]).
    pub fn set_corner_radius(&mut self, cx: &mut Cx, half_radius: f32) {
        let clamped = if half_radius.is_finite() {
            half_radius.max(0.5)
        } else {
            12.0
        };
        self.set_uniform_1(cx, live_id!(corner_radius), clamped);
        self.redraw(cx);
    }

    /// Override the directional top-lit and lower-edge Fresnel rim opacities (`0.0..=1.0`).
    pub fn set_rim_alphas(&mut self, cx: &mut Cx, top_alpha: f32, bottom_alpha: f32) {
        let top = if top_alpha.is_finite() {
            top_alpha.clamp(0.0, 1.0)
        } else {
            0.12
        };
        let bottom = if bottom_alpha.is_finite() {
            bottom_alpha.clamp(0.0, 1.0)
        } else {
            0.035
        };
        self.set_uniform_1(cx, live_id!(rim_top_alpha), top);
        self.set_uniform_1(cx, live_id!(rim_bottom_alpha), bottom);
        self.redraw(cx);
    }

    /// Drop any held static backdrop snapshot (`request_window_gauss_held`) so the next visible
    /// frame captures a fresh scene (call on orientation change, resize, theme swap, or sheet open).
    pub fn clear_held_snapshot(&mut self) {
        self.held = None;
    }

    /// Directly set the tactile press highlight (`0.0..=1.0`) without starting a frame timer.
    pub fn set_press_amount(&mut self, cx: &mut Cx, amount: f32) {
        let clamped = if amount.is_finite() {
            amount.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if (self.press_amount - clamped).abs() <= f32::EPSILON {
            return;
        }
        self.press_amount = clamped;
        self.set_uniform_1(cx, live_id!(press_amount), clamped);
        self.redraw(cx);
    }

    /// Drive tactile press feedback cleanly without `draw_pass.time`.
    ///
    /// - When `reduced_motion` is `true`, snaps immediately between `1.0` and `0.0` with zero
    ///   `NextFrame` animations.
    /// - When `reduced_motion` is `false`, engages immediately on press and decays smoothly to
    ///   `0.0` over `110 ms` on release, stopping completely at rest.
    pub fn set_pressed(&mut self, cx: &mut Cx, pressed: bool, reduced_motion: bool) {
        if pressed {
            self.press_fade = None;
            self.set_press_amount(cx, 1.0);
        } else if reduced_motion || self.press_amount <= 0.001 {
            self.press_fade = None;
            self.set_press_amount(cx, 0.0);
        } else {
            self.press_fade = Some((cx.new_next_frame(), Instant::now()));
        }
    }

    fn step_press_fade(&mut self, cx: &mut Cx, event: &Event) {
        let Some((frame, started)) = self.press_fade else {
            return;
        };
        if frame.is_event(event).is_none() {
            return;
        }
        let elapsed = started.elapsed().as_secs_f32();
        if elapsed >= PRESS_FADE_SECS {
            self.press_fade = None;
            self.set_press_amount(cx, 0.0);
        } else {
            let t = 1.0 - (elapsed / PRESS_FADE_SECS).clamp(0.0, 1.0);
            let eased = t * t;
            self.press_fade = Some((cx.new_next_frame(), started));
            self.set_press_amount(cx, eased);
        }
    }
}

impl NoctuneGlassPaneRef {
    pub fn set_glass_role(&self, cx: &mut Cx, role: GlassMaterialRole) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set_glass_role(cx, role);
        }
    }

    pub fn set_solid_mode(&self, cx: &mut Cx, solid: bool) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set_solid_mode(cx, solid);
        }
    }

    pub fn set_inline_body_pass(&self, cx: &mut Cx, inline: bool) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set_inline_body_pass(cx, inline);
        }
    }

    #[must_use]
    pub fn is_inline_body_pass(&self) -> bool {
        self.borrow().is_some_and(|i| i.is_inline_body_pass())
    }

    pub fn set_sample_backdrop(&self, cx: &mut Cx, sample_backdrop: bool) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set_sample_backdrop(cx, sample_backdrop);
        }
    }

    pub fn set_tint_and_solid(
        &self,
        cx: &mut Cx,
        tint: Vec4f,
        tint_alpha: f32,
        solid_bg: Vec4f,
        solid_border: Vec4f,
    ) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set_tint_and_solid(cx, tint, tint_alpha, solid_bg, solid_border);
        }
    }

    pub fn apply_glass_palette(
        &self,
        cx: &mut Cx,
        palette: &MobileGlassPalette,
        role: GlassMaterialRole,
    ) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.apply_glass_palette(cx, palette, role);
        }
    }

    /// Set the SDF corner half-radius (`Sdf2d::box` renders `2.0 * half_radius` logical dp).
    pub fn set_corner_radius(&self, cx: &mut Cx, half_radius: f32) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set_corner_radius(cx, half_radius);
        }
    }

    pub fn set_rim_alphas(&self, cx: &mut Cx, top_alpha: f32, bottom_alpha: f32) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set_rim_alphas(cx, top_alpha, bottom_alpha);
        }
    }

    pub fn clear_held_snapshot(&self) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.clear_held_snapshot();
        }
    }

    pub fn set_press_amount(&self, cx: &mut Cx, amount: f32) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set_press_amount(cx, amount);
        }
    }

    pub fn set_pressed(&self, cx: &mut Cx, pressed: bool, reduced_motion: bool) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set_pressed(cx, pressed, reduced_motion);
        }
    }

    #[must_use]
    pub fn role(&self) -> GlassMaterialRole {
        self.borrow().map_or(GlassMaterialRole::Regular, |i| i.role())
    }

    #[must_use]
    pub fn is_solid_mode(&self) -> bool {
        self.borrow().is_some_and(|i| i.is_effective_solid())
    }

    #[cfg(test)]
    #[must_use]
    pub fn sample_backdrop(&self) -> bool {
        self.borrow().is_some_and(|i| i.sample_backdrop)
    }

    #[cfg(test)]
    #[must_use]
    pub fn overlay_under(&self) -> bool {
        self.borrow().is_some_and(|i| i.overlay_under)
    }

    pub fn set_visible(&self, cx: &mut Cx, visible: bool) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set_visible(cx, visible);
        }
    }

    #[must_use]
    pub fn visible(&self) -> bool {
        self.borrow().is_some_and(|i| i.view.visible)
    }

    pub fn set_walk(&self, cx: &mut Cx, walk: Walk) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.view.walk = walk;
            inner.view.redraw(cx);
        }
    }

    #[must_use]
    pub fn bottom_padding(&self) -> Option<f64> {
        self.borrow().map(|i| i.view.layout.padding.bottom)
    }
}

impl WidgetNode for NoctuneGlassPane {
    fn widget_uid(&self) -> WidgetUid {
        self.view.widget_uid()
    }

    fn walk(&mut self, cx: &mut Cx) -> Walk {
        self.view.walk(cx)
    }

    fn area(&self) -> Area {
        self.view.area()
    }

    fn redraw(&mut self, cx: &mut Cx) {
        self.view.redraw(cx);
        if let Some(draw_list) = &self.draw_list {
            draw_list.redraw(cx);
        }
    }

    fn set_scroll_pos(&mut self, cx: &mut Cx, v: Vec2d) {
        self.view.set_scroll_pos(cx, v);
    }

    fn children(&self, visit: &mut dyn FnMut(LiveId, WidgetRef)) {
        self.view.children(visit);
    }

    fn cancel_children_impl(&self, visit: &mut dyn FnMut(LiveId, WidgetRef)) -> bool {
        self.view.cancel_children_impl(visit)
    }

    fn search_scope(&self) -> bool {
        self.view.search_scope()
    }

    fn find_widgets_from_point(&self, cx: &Cx, point: DVec2, found: &mut dyn FnMut(&WidgetRef)) {
        self.view.find_widgets_from_point(cx, point, found);
    }

    fn visible(&self) -> bool {
        self.view.visible()
    }

    fn set_visible(&mut self, cx: &mut Cx, visible: bool) {
        let was_visible = self.view.visible;
        self.view.set_visible(cx, visible);
        if !visible {
            self.held = None;
            self.overlay_began = None;
            self.inline_began = None;
            self.press_fade = None;
        } else if !was_visible
            && !self.is_effective_solid()
            && !self.inline_body_pass
            && self.sample_backdrop
        {
            arm_gauss_capture(cx);
        }
    }

    fn selection_text_len(&self) -> usize {
        self.view.selection_text_len()
    }

    fn selection_point_to_char_index(&self, cx: &Cx, abs: DVec2) -> Option<usize> {
        self.view.selection_point_to_char_index(cx, abs)
    }

    fn selection_set(&mut self, anchor: usize, cursor: usize) {
        self.view.selection_set(anchor, cursor);
    }

    fn selection_clear(&mut self) {
        self.view.selection_clear();
    }

    fn selection_select_all(&mut self) {
        self.view.selection_select_all();
    }

    fn selection_get_text_for_range(&self, start: usize, end: usize) -> String {
        self.view.selection_get_text_for_range(start, end)
    }

    fn selection_get_full_text(&self) -> String {
        self.view.selection_get_full_text()
    }
}

impl Widget for NoctuneGlassPane {
    fn semantics(&self, cx: &Cx, node: &mut a11y_tree::Node) {
        self.view.semantics(cx, node);
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if matches!(event, Event::WindowGeomChange(_)) && self.held.is_some() {
            self.held = None;
        }
        self.step_press_fade(cx, event);
        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        // Hidden pane: drop stale held snapshot, emit zero overlay or gauss capture requests.
        if !self.view.visible {
            self.held = None;
            self.overlay_began = None;
            self.inline_began = None;
            return DrawStep::done();
        }

        // Solid / Reduce Transparency / MAKEPAD_NO_GAUSS / inline-body-pass mode: draw inline
        // in the current body pass (strictly below sibling player_shade / now_playing_overlay),
        // never open an overlay tier and never request a window gauss capture.
        if self.is_effective_solid() || self.inline_body_pass {
            self.held = None;
            self.overlay_began = None;
            self.inline_began = None;
            self.sync_mode_uniforms_draw(cx.cx, true, false);
            bind_gauss_snapshot(&mut self.view.draw_bg.draw_vars, cx, None);
            return self.view.draw_walk(cx, scope, walk);
        }

        // Translucent-over-parent mode (e.g. control pill over full-bleed cover inside an overlay
        // while `shell_view` is hidden): draw inline without sampling the body pass.
        if !self.sample_backdrop {
            self.held = None;
            self.overlay_began = None;
            self.inline_began = None;
            self.sync_mode_uniforms_draw(cx.cx, false, true);
            bind_gauss_snapshot(&mut self.view.draw_bg.draw_vars, cx, None);
            return self.view.draw_walk(cx, scope, walk);
        }

        // Live GPU Liquid Glass mode.
        if cx.is_drawing_overlay() {
            // Already inside an overlay (e.g. `NoctuneOverlayHost`): draw inline in exact child
            // paint order while still sampling the window's Gaussian pyramid.
            let resuming = self.inline_began == Some(cx.cx.redraw_id);
            if !resuming {
                self.sync_mode_uniforms_draw(cx.cx, false, false);
                let snapshot = self.request_snapshot(cx);
                bind_gauss_snapshot(&mut self.view.draw_bg.draw_vars, cx, snapshot);
                self.inline_began = Some(cx.cx.redraw_id);
            }
            let step = self.view.draw_walk(cx, scope, walk);
            if step.is_done() {
                self.inline_began = None;
            }
            step
        } else {
            // In normal flow (e.g. floating bottom dock with `overlay_under: true`): open our own
            // overlay draw list so the window captures what lies behind us and composites us above
            // the body pass (`OverlayTier::Under` stays strictly below `NoctuneOverlayHost`).
            // If no window overlay scope is active (e.g. headless draw tests without `Window`),
            // fall back cleanly to inline Solid drawing instead of panicking.
            if !cx.has_overlay() {
                self.sync_mode_uniforms_draw(cx.cx, true, false);
                bind_gauss_snapshot(&mut self.view.draw_bg.draw_vars, cx, None);
                return self.view.draw_walk(cx, scope, walk);
            }

            let resuming = self.overlay_began == Some(cx.cx.redraw_id);
            {
                let draw_list = self.draw_list.get_or_insert_with(|| DrawList2d::new(cx));
                if resuming {
                    draw_list.resume_overlay(cx);
                } else {
                    if self.overlay_under {
                        draw_list.begin_overlay_under(cx);
                    } else {
                        draw_list.begin_overlay_reuse(cx);
                    }
                    self.overlay_began = Some(cx.cx.redraw_id);
                }
            }
            if !resuming {
                self.sync_mode_uniforms_draw(cx.cx, false, false);
                let snapshot = self.request_snapshot(cx);
                bind_gauss_snapshot(&mut self.view.draw_bg.draw_vars, cx, snapshot);
            }
            let step = self.view.draw_walk(cx, scope, walk);
            if let Some(draw_list) = self.draw_list.as_mut() {
                draw_list.end(cx);
            }
            if step.is_done() {
                self.overlay_began = None;
            }
            step
        }
    }
}

/// Plain overlay host (`OverlayTier::Content`) wrapping the mobile modal/sheet/player/toast/auth
/// stack (`player_shade`, `now_playing_overlay`, `track_actions`, `connect_sheet`, `toast_layer`,
/// `auth_overlay`, `choice_sheet`).
///
/// - When all children are hidden, `draw_walk` returns `DrawStep::done()` immediately at zero cost
///   without opening an overlay draw list, and pointer/touch events & hit queries pass 100%
///   through to `shell_view` underneath.
/// - When at least one child is visible, opens a single `OverlayTier::Content` draw list via
///   `DrawList2d::begin_overlay_reuse` (with `resume_overlay` support for deferred `PortalList`
///   walks inside sheets), guaranteeing every modal, sheet, toast, auth view, and full-screen
///   player paints strictly ABOVE `NoctuneGlassPane { overlay_under: true }` (`OverlayTier::Under`).
#[derive(Script, WidgetRef, WidgetSet, WidgetRegister)]
pub struct NoctuneOverlayHost {
    #[source]
    source: ScriptObjectRef,
    #[deref]
    pub view: View,
    #[rust]
    draw_list: Option<DrawList2d>,
    #[rust]
    overlay_began: Option<u64>,
}

impl ScriptHook for NoctuneOverlayHost {}

impl NoctuneOverlayHost {
    /// Returns `true` if this host is visible and at least one direct child overlay is visible.
    #[inline]
    #[must_use]
    pub fn has_visible_child(&self) -> bool {
        self.view.visible && self.view.children.iter().any(|(_, child)| child.visible())
    }
}

impl NoctuneOverlayHostRef {
    #[must_use]
    pub fn has_visible_child(&self) -> bool {
        self.borrow().is_some_and(|i| i.has_visible_child())
    }
}

impl WidgetNode for NoctuneOverlayHost {
    fn widget_uid(&self) -> WidgetUid {
        self.view.widget_uid()
    }

    fn walk(&mut self, cx: &mut Cx) -> Walk {
        self.view.walk(cx)
    }

    fn area(&self) -> Area {
        if !self.has_visible_child() {
            return Area::Empty;
        }
        self.view.area()
    }

    fn redraw(&mut self, cx: &mut Cx) {
        self.view.redraw(cx);
        if let Some(draw_list) = &self.draw_list {
            draw_list.redraw(cx);
        }
    }

    fn set_scroll_pos(&mut self, cx: &mut Cx, v: Vec2d) {
        self.view.set_scroll_pos(cx, v);
    }

    fn children(&self, visit: &mut dyn FnMut(LiveId, WidgetRef)) {
        self.view.children(visit);
    }

    fn cancel_children_impl(&self, visit: &mut dyn FnMut(LiveId, WidgetRef)) -> bool {
        if !self.has_visible_child() {
            return false;
        }
        self.view.cancel_children_impl(visit)
    }

    fn search_scope(&self) -> bool {
        self.view.search_scope()
    }

    fn point_hits_area(&self, cx: &Cx, point: DVec2) -> bool {
        if !self.has_visible_child() {
            return false;
        }
        let area = self.view.area();
        area.is_valid(cx) && area.clipped_rect(cx).contains(point)
    }

    fn find_widgets_from_point(&self, cx: &Cx, point: DVec2, found: &mut dyn FnMut(&WidgetRef)) {
        if !self.has_visible_child() {
            return;
        }
        for (_, child) in &self.view.children {
            if child.visible() {
                child.find_widgets_from_point(cx, point, found);
            }
        }
    }

    fn visible(&self) -> bool {
        self.view.visible()
    }

    fn set_visible(&mut self, cx: &mut Cx, visible: bool) {
        self.view.set_visible(cx, visible);
        if !visible {
            self.overlay_began = None;
        }
    }

    fn selection_text_len(&self) -> usize {
        self.view.selection_text_len()
    }

    fn selection_point_to_char_index(&self, cx: &Cx, abs: DVec2) -> Option<usize> {
        self.view.selection_point_to_char_index(cx, abs)
    }

    fn selection_set(&mut self, anchor: usize, cursor: usize) {
        self.view.selection_set(anchor, cursor);
    }

    fn selection_clear(&mut self) {
        self.view.selection_clear();
    }

    fn selection_select_all(&mut self) {
        self.view.selection_select_all();
    }

    fn selection_get_text_for_range(&self, start: usize, end: usize) -> String {
        self.view.selection_get_text_for_range(start, end)
    }

    fn selection_get_full_text(&self) -> String {
        self.view.selection_get_full_text()
    }
}

impl Widget for NoctuneOverlayHost {
    fn semantics(&self, cx: &Cx, node: &mut a11y_tree::Node) {
        self.view.semantics(cx, node);
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if !self.view.visible {
            return;
        }
        // When all overlay children are hidden, pass 100% of pointer/touch/scroll/hover events
        // through to `shell_view` underneath with zero interception.
        if event.requires_visibility() && !self.has_visible_child() {
            return;
        }
        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        if !self.has_visible_child() {
            self.overlay_began = None;
            return DrawStep::done();
        }
        if cx.is_drawing_overlay() || !cx.has_overlay() {
            return self.view.draw_walk(cx, scope, walk);
        }
        {
            let draw_list = self.draw_list.get_or_insert_with(|| DrawList2d::new(cx));
            if self.overlay_began == Some(cx.cx.redraw_id) {
                draw_list.resume_overlay(cx);
            } else {
                draw_list.begin_overlay_reuse(cx);
                self.overlay_began = Some(cx.cx.redraw_id);
            }
        }
        let step = self.view.draw_walk(cx, scope, walk);
        if let Some(draw_list) = self.draw_list.as_mut() {
            draw_list.end(cx);
        }
        if step.is_done() {
            self.overlay_began = None;
        }
        step
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glass_material_role_optical_parameters_obey_mobile_spec() {
        let regular = GlassMaterialRole::Regular.params();
        let sheet = GlassMaterialRole::Sheet.params();
        let clear = GlassMaterialRole::Clear.params();
        let solid = GlassMaterialRole::Solid.params();

        // Regular: crystal squircle Snell lensing (14dp band, 12dp depth, 1.1dp dispersion,
        // 1.38 saturation, 1.85/0.30 blur, 0.34+0.42 adaptive scrim, 0.30/0.16 directional rim)
        assert!(!regular.opaque);
        assert!((1.6..=2.1).contains(&regular.blur_level));
        assert!((0.2..=0.4).contains(&regular.edge_blur_level));
        assert!(regular.edge_blur_level < regular.blur_level);
        assert!((12.0..=16.0).contains(&regular.lensing_width));
        assert!((10.0..=14.0).contains(&regular.lensing_strength));
        assert!((0.8..=1.4).contains(&regular.dispersion));
        assert!((1.25..=1.5).contains(&regular.saturation));
        assert!((0.30..=0.38).contains(&regular.tint_alpha));
        assert!((0.26..=0.34).contains(&regular.rim_top_alpha));
        assert!((0.12..=0.20).contains(&regular.rim_bottom_alpha));
        assert!(regular.rim_top_alpha > regular.rim_bottom_alpha);
        assert!((regular.seal_width - 0.5).abs() < 1e-4);

        // Sheet: balanced frosted sheet (blur 2.50, edge 0.50, tint 0.46 + 0.32)
        assert!(!sheet.opaque);
        assert!(sheet.blur_level >= regular.blur_level);
        assert!((2.2..=2.8).contains(&sheet.blur_level));
        assert!((0.4..=0.65).contains(&sheet.edge_blur_level));
        assert!((0.42..=0.50).contains(&sheet.tint_alpha));
        assert!((0.28..=0.36).contains(&sheet.adaptive_scrim_boost));
        assert!((0.24..=0.32).contains(&sheet.rim_top_alpha));
        assert!((0.10..=0.18).contains(&sheet.rim_bottom_alpha));

        // Clear: crystal control pill over full-bleed cover (blur 0.65, tint 0.16 + 0.36, rim 0.38 / seal 0.14)
        assert!(!clear.opaque);
        assert!(clear.blur_level < regular.blur_level);
        assert!((0.5..=0.8).contains(&clear.blur_level));
        assert!((0.05..=0.2).contains(&clear.edge_blur_level));
        assert!((10.0..=14.0).contains(&clear.lensing_width));
        assert!((12.0..=16.0).contains(&clear.lensing_strength));
        assert!((1.2..=1.8).contains(&clear.dispersion));
        assert!((0.12..=0.20).contains(&clear.tint_alpha));
        assert!((0.34..=0.42).contains(&clear.rim_top_alpha));
        assert!((0.16..=0.24).contains(&clear.rim_bottom_alpha));
        assert!((0.12..=0.16).contains(&clear.seal_alpha));
        assert!(clear.rim_top_alpha > clear.rim_bottom_alpha);

        // Solid: opaque fallback, zero optical displacement, zero blur, zero dispersion, zero rim
        assert!(solid.opaque);
        assert_eq!(solid.lensing_strength, 0.0);
        assert_eq!(solid.lensing_width, 0.0);
        assert_eq!(solid.blur_level, 0.0);
        assert_eq!(solid.dispersion, 0.0);
        assert_eq!(solid.saturation, 1.0);
        assert_eq!(solid.rim_top_alpha, 0.0);
        assert_eq!(solid.rim_bottom_alpha, 0.0);
        assert!(solid.seal_alpha > regular.seal_alpha);
    }

    #[test]
    fn worst_case_contrast_and_adaptive_scrim_meet_wcag_aa() {
        const TEXT_PRIMARY: u32 = 0xf5f3ee;
        const TEXT_SECONDARY: u32 = 0xc8c4be;
        const TEXT_INACTIVE: u32 = 0xc6c2bc;
        const WHITE_COVER: u32 = 0xffffff;
        const DARK_COVER: u32 = 0x101218;

        let regular = GlassMaterialRole::Regular.params();
        let sheet = GlassMaterialRole::Sheet.params();
        let clear = GlassMaterialRole::Clear.params();

        // Dark-adaptive scrim stays crystal-clear over dark art and ramps up over pure white
        let reg_dark_alpha = effective_scrim_alpha(&regular, DARK_COVER);
        let reg_white_alpha = effective_scrim_alpha(&regular, WHITE_COVER);
        assert!(
            (reg_dark_alpha - 0.34).abs() < 0.02,
            "Regular over dark art should stay visibly translucent (~0.34), got {reg_dark_alpha}"
        );
        assert!(
            reg_white_alpha > reg_dark_alpha + 0.35,
            "Regular over pure white should boost scrim density: dark={reg_dark_alpha}, white={reg_white_alpha}"
        );

        let sheet_dark_alpha = effective_scrim_alpha(&sheet, DARK_COVER);
        let sheet_white_alpha = effective_scrim_alpha(&sheet, WHITE_COVER);
        assert!((sheet_dark_alpha - 0.46).abs() < 0.02);
        assert!((sheet_white_alpha - 0.78).abs() < 0.02);

        let clear_dark_alpha = effective_scrim_alpha(&clear, DARK_COVER);
        let clear_white_alpha = effective_scrim_alpha(&clear, WHITE_COVER);
        assert!((clear_dark_alpha - 0.16).abs() < 0.02);
        assert!(clear_white_alpha > clear_dark_alpha + 0.30);

        // Regular guarantees >= 4.5:1 for primary, secondary, and inactive dock captions even over #FFFFFF
        let reg_primary = worst_case_glass_contrast(GlassMaterialRole::Regular, TEXT_PRIMARY);
        let reg_secondary = worst_case_glass_contrast(GlassMaterialRole::Regular, TEXT_SECONDARY);
        let reg_inactive = worst_case_glass_contrast(GlassMaterialRole::Regular, TEXT_INACTIVE);
        assert!(
            reg_primary >= 7.0,
            "Regular primary contrast over worst backdrop must clear AAA: {reg_primary:.2}"
        );
        assert!(
            reg_secondary >= 4.5,
            "Regular secondary contrast over #FFFFFF must meet >= 4.5:1 AA: {reg_secondary:.2}"
        );
        assert!(
            reg_inactive >= 4.5,
            "Regular inactive caption contrast over #FFFFFF must meet >= 4.5:1 AA: {reg_inactive:.2}"
        );

        // Sheet guarantees >= 7.0:1 primary and >= 4.5:1 secondary even over #FFFFFF
        let sheet_primary = worst_case_glass_contrast(GlassMaterialRole::Sheet, TEXT_PRIMARY);
        let sheet_secondary = worst_case_glass_contrast(GlassMaterialRole::Sheet, TEXT_SECONDARY);
        assert!(sheet_primary >= 7.0, "Sheet primary: {sheet_primary:.2}");
        assert!(sheet_secondary >= 4.5, "Sheet secondary: {sheet_secondary:.2}");

        // Clear guarantees >= 3.0:1 WCAG AA UI-component contrast for bright icons over #FFFFFF
        let clear_icon = worst_case_glass_contrast(GlassMaterialRole::Clear, TEXT_PRIMARY);
        assert!(
            clear_icon >= 3.0,
            "Clear bright icon contrast over #FFFFFF must meet >= 3.0:1 AA: {clear_icon:.2}"
        );

        // Solid guarantees >= 4.5:1 for primary and secondary text regardless of backdrop
        let solid_primary = worst_case_glass_contrast(GlassMaterialRole::Solid, TEXT_PRIMARY);
        let solid_secondary = worst_case_glass_contrast(GlassMaterialRole::Solid, TEXT_SECONDARY);
        assert!(solid_primary >= 12.0, "Solid primary: {solid_primary:.2}");
        assert!(solid_secondary >= 6.0, "Solid secondary: {solid_secondary:.2}");

        // Binary-searched minimum scrim density satisfies the requested target contrast
        let req_alpha = min_scrim_alpha_for_contrast(0x9c9891, 0x0f0f13, WHITE_COVER, 4.5);
        assert!((0.80..=0.90).contains(&req_alpha), "req_alpha={req_alpha}");
        let achieved = wcag_contrast_ratio(
            0x9c9891,
            blend_srgb_rgb(WHITE_COVER, 0x0f0f13, req_alpha),
        );
        assert!(achieved >= 4.5, "achieved contrast={achieved:.3}");
    }

    #[test]
    fn concentric_half_radius_math_obeys_makepad_doubled_sdf_convention() {
        // Outer visual 24dp with 8dp inset -> inner visual 16dp -> Makepad half-radius 8.0
        assert!((concentric_half_radius(24.0, 8.0) - 8.0).abs() < f32::EPSILON);
        // Outer visual 26dp dock capsule with 6dp inset -> inner visual 20dp -> half-radius 10.0
        assert!((concentric_half_radius(26.0, 6.0) - 10.0).abs() < f32::EPSILON);
        // visual_to_half_radius matches 0.5x scaling
        assert!((visual_to_half_radius(24.0) - 12.0).abs() < f32::EPSILON);
        assert!((visual_to_half_radius(28.0) - 14.0).abs() < f32::EPSILON);

        // Clamping: underflow, negative, and non-finite inputs clamp cleanly to 0.0
        assert_eq!(concentric_half_radius(6.0, 12.0), 0.0);
        assert_eq!(concentric_half_radius(-4.0, 2.0), 0.0);
        assert!((concentric_half_radius(20.0, -3.0) - 10.0).abs() < f32::EPSILON);
        assert_eq!(concentric_half_radius(f32::NAN, 4.0), 0.0);
        assert_eq!(concentric_half_radius(24.0, f32::INFINITY), 0.0);
        assert_eq!(visual_to_half_radius(-2.0), 0.0);
        assert_eq!(visual_to_half_radius(f32::NAN), 0.0);
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn glass_templates_compile_without_shader_errors_and_preserve_runtime_controls() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        let built = cx.with_vm(|vm| {
            makepad_widgets::script_mod(vm);
            crate::theme::script_mod(vm);
            super::script_mod(vm);
            let _ = makepad_platform::shader_error::take();
            let widgets = vm.module(id!(widgets));
            let names = [
                "NoctuneGlassPane",
                "LiquidGlassDockPane",
                "LiquidGlassSheetPane",
                "LiquidGlassClearPill",
                "LiquidGlassRailPane",
                "NoctuneOverlayHost",
            ];
            let mut refs = Vec::with_capacity(names.len());
            for name in names {
                let value = vm.value(widgets, LiveId::from_str(name));
                assert!(value.as_object().is_some(), "missing template {name}");
                refs.push(WidgetRef::script_from_value(vm, value));
            }
            refs
        });

        let shader_err = makepad_platform::shader_error::take();
        assert!(
            shader_err.is_none(),
            "glass template shader failed to compile: {shader_err:?}"
        );

        // Verify template flags & shader uniforms on all 5 NoctuneGlassPane templates
        let dock_ref = &built[1];
        let sheet_ref = &built[2];
        let clear_ref = &built[3];
        let host_ref = &built[5];

        {
            let Some(dock) = dock_ref.borrow::<NoctuneGlassPane>() else {
                panic!("LiquidGlassDockPane did not instantiate NoctuneGlassPane");
            };
            assert!(dock.overlay_under, "dock must use OverlayTier::Under");
            assert!(!dock.static_backdrop, "dock must refract scrolling content live");
            assert!(!dock.solid_mode);
            if let Some(shader_id) = dock.view.draw_bg.draw_vars.draw_shader_id {
                assert!(
                    !cx.draw_shaders.shaders[shader_id.index].mapping.uses_time,
                    "PERF LAW VIOLATION: NoctuneGlassPane shader must never read draw_pass.time"
                );
            }
            for uniform_id in [
                live_id!(has_gauss),
                live_id!(source_size),
                live_id!(source_y_flip),
                live_id!(blur_level),
                live_id!(edge_blur_level),
                live_id!(lensing_width),
                live_id!(lensing_strength),
                live_id!(dispersion),
                live_id!(saturation),
                live_id!(opaque_surface),
                live_id!(press_amount),
                live_id!(corner_radius),
                live_id!(tint_color),
                live_id!(tint_alpha),
                live_id!(adaptive_scrim_boost),
                live_id!(solid_color),
                live_id!(solid_border_color),
                live_id!(rim_top_alpha),
                live_id!(rim_bottom_alpha),
            ] {
                assert!(
                    dock.view.draw_bg.draw_vars.uniform_range(&cx, uniform_id).is_some(),
                    "NoctuneGlassPane shader missing uniform {uniform_id}"
                );
            }
        }

        {
            let Some(sheet) = sheet_ref.borrow::<NoctuneGlassPane>() else {
                panic!("LiquidGlassSheetPane did not instantiate NoctuneGlassPane");
            };
            assert!(!sheet.overlay_under);
            assert!(
                sheet.static_backdrop,
                "sheet must hold backdrop snapshot via request_window_gauss_held"
            );
        }

        // Verify runtime API on NoctuneGlassPaneRef works cleanly without panics
        let pane_ref = NoctuneGlassPaneRef(clear_ref.clone());
        pane_ref.set_glass_role(&mut cx, GlassMaterialRole::Clear);
        assert_eq!(pane_ref.role(), GlassMaterialRole::Clear);
        let glass_pal = crate::theme::ThemePalette::liquid_glass("amber", "graphite").glass_palette();
        for (role, expected_alpha, expected_rim) in [
            (
                GlassMaterialRole::Regular,
                glass_pal.regular_tint_alpha,
                glass_pal.rim_top_alpha,
            ),
            (
                GlassMaterialRole::Sheet,
                glass_pal.sheet_tint_alpha,
                GlassMaterialRole::Sheet.params().rim_top_alpha,
            ),
            (
                GlassMaterialRole::Clear,
                glass_pal.clear_scrim_alpha,
                glass_pal.clear_rim_top_alpha,
            ),
        ] {
            pane_ref.apply_glass_palette(&mut cx, &glass_pal, role);
            assert_eq!(pane_ref.role(), role);
            let mut got_alpha = [0.0f32; 1];
            let mut got_rim = [0.0f32; 1];
            if let Some(inner) = pane_ref.borrow() {
                inner
                    .view
                    .draw_bg
                    .draw_vars
                    .get_uniform(&mut cx, live_id!(tint_alpha), &mut got_alpha);
                inner
                    .view
                    .draw_bg
                    .draw_vars
                    .get_uniform(&mut cx, live_id!(rim_top_alpha), &mut got_rim);
            }
            assert!(
                (got_alpha[0] - expected_alpha).abs() < 1e-4,
                "{role:?} tint_alpha clobbered: got {}, expected {expected_alpha}",
                got_alpha[0]
            );
            assert!(
                (got_rim[0] - expected_rim).abs() < 1e-4,
                "{role:?} rim_top_alpha clobbered: got {}, expected {expected_rim}",
                got_rim[0]
            );
        }
        pane_ref.apply_glass_palette(&mut cx, &glass_pal, GlassMaterialRole::Regular);
        assert_eq!(pane_ref.role(), GlassMaterialRole::Regular);
        pane_ref.set_solid_mode(&mut cx, true);
        assert!(pane_ref.is_solid_mode());
        pane_ref.set_solid_mode(&mut cx, false);
        assert_eq!(pane_ref.is_solid_mode(), gauss_env_disabled());
        assert!(!pane_ref.is_inline_body_pass());
        pane_ref.set_inline_body_pass(&mut cx, true);
        assert!(pane_ref.is_inline_body_pass());
        pane_ref.set_inline_body_pass(&mut cx, false);
        assert!(!pane_ref.is_inline_body_pass());
        pane_ref.set_tint_and_solid(
            &mut cx,
            srgb(0x101014),
            0.42,
            srgb(0x16161b),
            Vec4f {
                x: 1.0,
                y: 1.0,
                z: 1.0,
                w: 0.14,
            },
        );
        pane_ref.set_corner_radius(&mut cx, concentric_half_radius(28.0, 4.0));
        pane_ref.set_rim_alphas(&mut cx, 0.12, 0.035);
        pane_ref.set_pressed(&mut cx, true, true);
        pane_ref.set_pressed(&mut cx, false, true);
        pane_ref.clear_held_snapshot();

        // Verify NoctuneOverlayHost reports empty/pass-through when no children are visible
        let Some(host) = host_ref.borrow::<NoctuneOverlayHost>() else {
            panic!("NoctuneOverlayHost did not instantiate NoctuneOverlayHost");
        };
        assert!(!host.has_visible_child());
        assert_eq!(host.area(), Area::Empty);
        assert!(!host.point_hits_area(&cx, dvec2(100.0, 100.0)));
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn overlay_host_tracks_child_visibility_and_passes_through_when_empty() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        let root = cx.with_vm(|vm| {
            makepad_widgets::script_mod(vm);
            crate::theme::script_mod(vm);
            super::script_mod(vm);
            let val = script_eval!(vm, {
                use mod.prelude.widgets.*
                use mod.widgets.*
                View{
                    width: 390 height: 844 flow: Overlay
                    host := NoctuneOverlayHost{
                        sheet_a := View{ visible: false width: Fill height: Fill }
                        sheet_b := LiquidGlassSheetPane{ visible: false width: Fill height: 320 }
                    }
                }
            });
            WidgetRef::script_from_value(vm, val)
        });

        let host = root.noctune_overlay_host(&cx, ids!(host));
        assert!(!host.has_visible_child());
        assert_eq!(host.area(), Area::Empty);

        // Showing a child activates the overlay host
        root.view(&cx, ids!(sheet_a)).set_visible(&mut cx, true);
        assert!(host.has_visible_child());

        // Hiding sheet_a and showing a LiquidGlassSheetPane child keeps host active
        root.view(&cx, ids!(sheet_a)).set_visible(&mut cx, false);
        assert!(!host.has_visible_child());
        root.noctune_glass_pane(&cx, ids!(sheet_b)).set_visible(&mut cx, true);
        assert!(host.has_visible_child());

        // Hiding all children returns host to zero-cost pass-through
        root.noctune_glass_pane(&cx, ids!(sheet_b)).set_visible(&mut cx, false);
        assert!(!host.has_visible_child());
        assert_eq!(host.area(), Area::Empty);
    }
}
