#[cfg(test)]
use super::types::Page;
use super::NoctuneApp;
use crate::theme;
use gpui::{div, linear_color_stop, linear_gradient, prelude::*, px, rgb, FontFeatures, Hsla};
use noctune_cache::LayoutMode;
#[cfg(test)]
use noctune_glass::{composite_over, outer_radius, wcag_contrast_ratio};
use noctune_glass::{inner_radius, GlassMaterialProfile, GlassTokens};
use std::sync::{Arc, LazyLock};

/// Canonical Liquid Glass content-view geometry and concentric radius tokens.
pub(super) struct LgViewTokens;

impl LgViewTokens {
    /// Floating top capsule height (`LG_CAPSULE_H` in `liquid_glass.rs`).
    pub const TOP_CAPSULE_H: f32 = 44.0;
    /// Top margin of floating capsules (`LG_MARGIN` in `liquid_glass.rs`).
    pub const TOP_CAPSULE_MARGIN: f32 = 14.0;
    /// Extra breathing room below the top capsule before hero text/controls start.
    pub const HERO_BELOW_CAPSULE_GAP: f32 = 16.0;
    /// Floating bottom dock height (`LG_DOCK_H` in `liquid_glass.rs`).
    #[cfg(test)]
    pub const BOTTOM_DOCK_H: f32 = 74.0;
    /// Floating bottom dock bottom offset (`LG_DOCK_BOTTOM` in `liquid_glass.rs`).
    #[cfg(test)]
    pub const BOTTOM_DOCK_MARGIN: f32 = 16.0;
    /// Floating visualizer capsule height + gap above dock.
    #[cfg(test)]
    pub const BOTTOM_VIZ_H: f32 = 56.0;
    #[cfg(test)]
    pub const BOTTOM_VIZ_GAP: f32 = 10.0;
    /// Remote Connect banner height + gap above dock.
    #[cfg(test)]
    pub const BOTTOM_REMOTE_H: f32 = 28.0;
    #[cfg(test)]
    pub const BOTTOM_REMOTE_GAP: f32 = 8.0;
    /// Extra scroll clearance above the floating bottom dock so the last row is always clickable.
    #[cfg(test)]
    pub const BOTTOM_CLICK_MARGIN: f32 = 24.0;

    /// Outer corner radius for content cards (`Home`, `Collection`, `Search`, `Wave`, `Stats`, `Eq`).
    pub const CARD_RADIUS: f32 = GlassTokens::CARD_RADIUS; // 16.0
    /// Standard inner padding for card thumbnails (`16.0 - 6.0 = 10.0` concentric cover radius).
    pub const CARD_COVER_PAD: f32 = GlassTokens::INSET_SM; // 6.0
    /// Larger hero/spotlight card outer radius (`20.0 - 8.0 = 12.0` concentric cover radius).
    pub const HERO_CARD_RADIUS: f32 = 20.0;
    pub const HERO_CARD_COVER_PAD: f32 = GlassTokens::INSET_MD; // 8.0
    /// Concentric radius for standalone hero artwork (`Album` / `Playlist` / `Likes`).
    pub const HERO_ARTWORK_RADIUS: f32 = 14.0;
    /// Concentric radius for quick-access horizontal tiles (`14.0 - 4.0 = 10.0`).
    pub const QUICK_TILE_RADIUS: f32 = 14.0;
    pub const QUICK_TILE_COVER_RADIUS: f32 = 10.0;
    /// Concentric radius for calm opaque/tonal track rows and inner track covers.
    pub const TRACK_ROW_RADIUS: f32 = 10.0;
    pub const TRACK_ROW_COVER_RADIUS: f32 = 6.0;
}

/// Shared OpenType tabular figures (`tnum`) so timestamps, BPM, dB readouts, and counts never jitter.
#[inline]
pub(super) fn lg_tabular_nums() -> FontFeatures {
    static TNUM: LazyLock<FontFeatures> =
        LazyLock::new(|| FontFeatures(Arc::new(vec![("tnum".into(), 1)])));
    TNUM.clone()
}

/// Secondary text ink calibrated to `#BFC1CD` (meets WCAG 2.2 AA `>= 4.5:1` over worst-case scrims).
#[inline]
pub(super) fn lg_secondary_ink() -> Hsla {
    rgb(0xbfc1cd).into()
}

/// Canonical hero-bleed page classification.
///
/// Matches `liquid_glass.rs`: hero-bleed pages start at `y = 0` under floating top capsules
/// with an adaptive contrast scrim; non-hero dense utility views start cleanly below the top capsule.
#[cfg(test)]
#[inline]
pub(super) fn is_hero_bleed_page(page: &Page) -> bool {
    matches!(
        page,
        Page::Home
            | Page::Wave
            | Page::Album(_)
            | Page::Artist(_)
            | Page::Playlist { .. }
            | Page::Profile
    )
}

/// Concentric inner cover corner radius inside a card of `card_radius` with `padding`.
#[inline]
pub(super) fn lg_concentric_cover_radius(card_radius: f32, padding: f32) -> f32 {
    inner_radius(card_radius, padding).max(4.0)
}

/// Concentric outer card radius wrapping a cover of `cover_radius` with `padding`.
#[cfg(test)]
#[inline]
pub(super) fn lg_concentric_card_radius(cover_radius: f32, padding: f32) -> f32 {
    outer_radius(cover_radius, padding)
}

/// Top padding required inside a hero-bleed page so interactive hero controls and titles
/// start cleanly below the floating top glass capsules while the hero backdrop bleeds to `y = 0`.
#[inline]
pub(super) fn compute_hero_top_clearance(top_inset: f32, ui_scale: f32) -> f32 {
    let scale = if ui_scale.is_finite() {
        ui_scale.clamp(0.75, 1.50)
    } else {
        1.0
    };
    let inset = if top_inset.is_finite() {
        top_inset.max(0.0)
    } else {
        0.0
    };
    inset
        + LgViewTokens::TOP_CAPSULE_MARGIN
        + LgViewTokens::TOP_CAPSULE_H * scale
        + LgViewTokens::HERO_BELOW_CAPSULE_GAP
}

/// Bottom scroll clearance required so the very last row/button in any scrollable content view
/// can scroll completely above the floating Now Playing dock (+ optional visualizer + remote banner).
#[cfg(test)]
#[inline]
pub(super) fn compute_bottom_scroll_clearance(
    ui_scale: f32,
    viz_open: bool,
    remote_banner_open: bool,
) -> f32 {
    let scale = if ui_scale.is_finite() {
        ui_scale.clamp(0.75, 1.50)
    } else {
        1.0
    };
    let viz_h = if viz_open {
        LgViewTokens::BOTTOM_VIZ_H * scale + LgViewTokens::BOTTOM_VIZ_GAP
    } else {
        0.0
    };
    let remote_h = if remote_banner_open {
        LgViewTokens::BOTTOM_REMOTE_H * scale + LgViewTokens::BOTTOM_REMOTE_GAP
    } else {
        0.0
    };
    LgViewTokens::BOTTOM_DOCK_MARGIN
        + LgViewTokens::BOTTOM_DOCK_H * scale
        + viz_h
        + remote_h
        + LgViewTokens::BOTTOM_CLICK_MARGIN
}

/// Computes `(top_stop, mid_scrim, bottom_scrim)` for full-bleed Liquid Glass hero headers.
///
/// The top stop carries subtle album/artist ambient tint while capping brightness so text
/// in the lower hero region always meets WCAG 2.2 AA (`>= 4.5:1`) even over worst-case white backdrops.
pub(super) fn adaptive_hero_scrim_stops(
    tint: Hsla,
    bg_outer: Hsla,
    dark_mode: bool,
) -> (Hsla, Hsla, Hsla) {
    if dark_mode {
        // Preserve album/playlist/artist cover hue & vibrancy while capping luminance so text
        // in the hero region always meets WCAG 2.2 AA (>= 4.5:1) even over white backdrops.
        let mut safe_tint = theme::lerp_hsla(rgb(0x14_151b).into(), tint, 0.70);
        safe_tint.l = (0.09 + tint.l * 0.09).clamp(0.09, 0.18);
        safe_tint.s = safe_tint.s.min(0.80);
        let top_stop = theme::with_alpha(theme::lerp_hsla(bg_outer, safe_tint, 0.78), 0.92);
        let mid_scrim = theme::with_alpha(theme::lerp_hsla(bg_outer, safe_tint, 0.36), 0.90);
        let bottom_scrim = theme::with_alpha(bg_outer, 0.0);
        (top_stop, mid_scrim, bottom_scrim)
    } else {
        let mut safe_tint = theme::lerp_hsla(rgb(0xf4_f5f8).into(), tint, 0.35);
        safe_tint.l = (0.85 + tint.l * 0.08).clamp(0.84, 0.95);
        safe_tint.s = safe_tint.s.min(0.60);
        let top_stop = theme::with_alpha(theme::lerp_hsla(bg_outer, safe_tint, 0.50), 0.92);
        let mid_scrim = theme::with_alpha(theme::lerp_hsla(bg_outer, safe_tint, 0.25), 0.90);
        let bottom_scrim = theme::with_alpha(bg_outer, 0.0);
        (top_stop, mid_scrim, bottom_scrim)
    }
}

/// Computes WCAG contrast ratio of `foreground` over `scrim` composited on `worst_backdrop`.
#[cfg(test)]
#[inline]
pub(super) fn worst_case_scrim_contrast(
    foreground: Hsla,
    scrim: Hsla,
    worst_backdrop: Hsla,
) -> f32 {
    let effective_bg = composite_over(scrim, worst_backdrop);
    wcag_contrast_ratio(foreground, effective_bg)
}

/// Computes `(pad_unscaled, cover_size_unscaled)` so left == top == right padding for every
/// square media card across both `LiquidGlass` (`6px` concentric inset) and Classic (`10px`
/// inset) at every `ui_scale` (`pad * 2 + cover == card_w`).
#[inline]
pub(super) fn compute_card_inner_geometry(card_w_unscaled: f32, is_lg: bool) -> (f32, f32) {
    let pad = if is_lg {
        LgViewTokens::CARD_COVER_PAD
    } else {
        10.0
    };
    let cover = (card_w_unscaled - pad * 2.0).max(32.0);
    (pad, cover)
}

impl NoctuneApp {
    /// Returns `(pad_unscaled, cover_size_unscaled)` matching `card_w_unscaled` symmetrically
    /// for the active theme so cards never have asymmetric right-side whitespace.
    #[inline]
    pub(super) fn card_pad_and_cover(&self, card_w_unscaled: f32) -> (f32, f32) {
        compute_card_inner_geometry(card_w_unscaled, self.is_liquid_glass())
    }
    /// Returns the active desktop glass material profile calibrated from settings
    /// (without needing `&Window` in content view builders; `GlassSurface` handles
    /// `increased_contrast` and unsupported-GPU `Solid` fallback automatically during paint).
    #[inline]
    pub(super) fn lg_view_glass_profile(&self) -> GlassMaterialProfile {
        GlassMaterialProfile::from(self.ui.settings.desktop_glass_material)
    }

    /// Top clearance for hero-bleed headers (`Home`, `Album`, `Artist`, `Playlist`, `Wave`, `Profile`).
    #[inline]
    pub(super) fn lg_hero_top_clearance(&self) -> f32 {
        compute_hero_top_clearance(self.top_inset(), self.ui_scale)
    }

    /// Extra top height added to hero headers in `LiquidGlass` compared to `Classic`'s `pt_4()` (`16px`).
    /// Used to keep virtualized track-list scroll offsets aligned when `hero_bleed` is active.
    #[inline]
    pub(super) fn lg_hero_extra_top_unscaled(&self) -> f32 {
        let extra = self.lg_hero_top_clearance() - self.s(16.0);
        (extra / self.ui_scale.max(0.75)).max(0.0)
    }

    /// Full-bleed atmospheric hero backdrop wrapper starting at `y = 0` for `LiquidGlass`.
    /// Falls back cleanly to a plain pass-through container outside `LayoutMode::LiquidGlass`.
    pub(super) fn lg_hero_band(&self, tint: Hsla, content: gpui::Div) -> gpui::Div {
        if self.layout_mode() != LayoutMode::LiquidGlass {
            return content;
        }
        let dark = self.glass_dark_mode();
        let (top_stop, mid_scrim, bottom_scrim) =
            adaptive_hero_scrim_stops(tint, theme::bg_outer(), dark);
        div()
            .relative()
            .w_full()
            .pt(px(self.lg_hero_top_clearance()))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .bottom(px(48.0))
                    .bg(linear_gradient(
                        180.0,
                        linear_color_stop(top_stop, 0.0),
                        linear_color_stop(mid_scrim, 1.0),
                    )),
            )
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(px(48.0))
                    .bg(linear_gradient(
                        180.0,
                        linear_color_stop(mid_scrim, 0.0),
                        linear_color_stop(bottom_scrim, 1.0),
                    )),
            )
            .child(content)
    }

    /// Card outer radius (`16px` in Liquid Glass, `fallback_px` in Classic/RightPlayer/MobileHub).
    #[inline]
    pub(super) fn lg_card_radius(&self, fallback_px: f32) -> f32 {
        if self.is_liquid_glass() {
            LgViewTokens::CARD_RADIUS
        } else {
            fallback_px
        }
    }

    /// Concentric inner cover radius matching `lg_card_radius` + card padding.
    #[inline]
    pub(super) fn lg_card_cover_radius(&self, fallback_px: f32) -> f32 {
        if self.is_liquid_glass() {
            lg_concentric_cover_radius(LgViewTokens::CARD_RADIUS, LgViewTokens::CARD_COVER_PAD)
        } else {
            fallback_px
        }
    }

    /// Spotlight / hero card outer radius (`20px` in Liquid Glass, `fallback_px` otherwise).
    #[inline]
    pub(super) fn lg_hero_card_radius(&self, fallback_px: f32) -> f32 {
        if self.is_liquid_glass() {
            LgViewTokens::HERO_CARD_RADIUS
        } else {
            fallback_px
        }
    }

    /// Concentric inner cover radius inside a `HERO_CARD_RADIUS` card (`12px` in Liquid Glass).
    #[inline]
    pub(super) fn lg_hero_card_cover_radius(&self, fallback_px: f32) -> f32 {
        if self.is_liquid_glass() {
            lg_concentric_cover_radius(
                LgViewTokens::HERO_CARD_RADIUS,
                LgViewTokens::HERO_CARD_COVER_PAD,
            )
        } else {
            fallback_px
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::liquid_glass::compute_liquid_glass_geometry;
    use crate::app::types::CollectionTab;
    use noctune_glass::{GlassScope, nested_glass_prevented_count, reset_nested_glass_prevented_count};

    #[test]
    fn hero_bleed_classification_covers_all_page_variants_consistently() {
        let hero_pages = [
            Page::Home,
            Page::Wave,
            Page::Album("alb1".into()),
            Page::Artist("art1".into()),
            Page::Playlist {
                owner_uid: 1,
                kind: 3,
            },
            Page::Profile,
        ];
        for p in &hero_pages {
            assert!(is_hero_bleed_page(p), "expected hero bleed for {p:?}");
            let geom = compute_liquid_glass_geometry(
                1380.0,
                1.0,
                264.0,
                340.0,
                0.0,
                1.0,
                0.0,
                0.0,
                false,
                false,
                is_hero_bleed_page(p),
            );
            assert_eq!(
                geom.content_top_pad, 0.0,
                "hero bleed page {p:?} must start at y = 0"
            );
            assert!(
                compute_hero_top_clearance(0.0, 1.0) >= geom.top_scrim_h,
                "hero top clearance must clear floating top capsules"
            );
        }

        let dense_pages = [
            Page::AiPlaylist,
            Page::Search,
            Page::Collection(CollectionTab::Likes),
            Page::Collection(CollectionTab::Playlists),
            Page::Collection(CollectionTab::Albums),
            Page::Collection(CollectionTab::Artists),
            Page::Collection(CollectionTab::History),
            Page::Collection(CollectionTab::Offline),
            Page::Modules,
            Page::Stats,
            Page::Eq,
            Page::Settings,
        ];
        for p in &dense_pages {
            assert!(!is_hero_bleed_page(p), "expected non-hero for {p:?}");
            let geom = compute_liquid_glass_geometry(
                1380.0,
                1.0,
                264.0,
                340.0,
                0.0,
                1.0,
                0.0,
                0.0,
                false,
                false,
                is_hero_bleed_page(p),
            );
            assert!(
                geom.content_top_pad >= LgViewTokens::TOP_CAPSULE_MARGIN + LgViewTokens::TOP_CAPSULE_H,
                "dense page {p:?} must start cleanly below top capsule"
            );
        }
    }

    #[test]
    fn concentric_card_and_cover_radii_follow_apple_hig_math() {
        let card_cover_r = lg_concentric_cover_radius(
            LgViewTokens::CARD_RADIUS,
            LgViewTokens::CARD_COVER_PAD,
        );
        assert!((card_cover_r - 10.0).abs() < f32::EPSILON);
        assert!(
            (lg_concentric_card_radius(card_cover_r, LgViewTokens::CARD_COVER_PAD)
                - LgViewTokens::CARD_RADIUS)
                .abs()
                < f32::EPSILON
        );

        let hero_cover_r = lg_concentric_cover_radius(
            LgViewTokens::HERO_CARD_RADIUS,
            LgViewTokens::HERO_CARD_COVER_PAD,
        );
        assert!((hero_cover_r - 12.0).abs() < f32::EPSILON);
        assert!(
            (lg_concentric_card_radius(hero_cover_r, LgViewTokens::HERO_CARD_COVER_PAD)
                - LgViewTokens::HERO_CARD_RADIUS)
                .abs()
                < f32::EPSILON
        );
    }

    #[test]
    fn bottom_scroll_clearance_exceeds_floating_dock_stack_at_all_scales() {
        for scale in [0.75_f32, 1.0, 1.25, 1.50] {
            for viz in [false, true] {
                for remote in [false, true] {
                    let clearance = compute_bottom_scroll_clearance(scale, viz, remote);
                    let geom = compute_liquid_glass_geometry(
                        1280.0, scale, 264.0, 340.0, 0.0, 0.0, 0.0, 0.0, viz, remote,
                        false,
                    );
                    let min_dock_stack = LgViewTokens::BOTTOM_DOCK_MARGIN
                        + LgViewTokens::BOTTOM_DOCK_H * scale
                        + if viz {
                            LgViewTokens::BOTTOM_VIZ_H * scale + LgViewTokens::BOTTOM_VIZ_GAP
                        } else {
                            0.0
                        }
                        + if remote {
                            LgViewTokens::BOTTOM_REMOTE_H * scale + LgViewTokens::BOTTOM_REMOTE_GAP
                        } else {
                            0.0
                        };
                    assert!(
                        clearance >= min_dock_stack + LgViewTokens::BOTTOM_CLICK_MARGIN - 0.1,
                        "clearance {clearance} < required dock stack {min_dock_stack} at scale={scale}"
                    );
                    assert!(
                        (clearance - geom.content_bottom_pad).abs() < 0.1,
                        "view clearance {clearance} must match shell bottom pad {}",
                        geom.content_bottom_pad
                    );
                }
            }
        }
    }

    #[test]
    fn adaptive_hero_scrim_meets_wcag_contrast_over_worst_case_backdrops() {
        let white_bg: Hsla = rgb(0xff_ffff).into();
        let black_bg: Hsla = rgb(0x00_0000).into();
        let bright_tint: Hsla = rgb(0xff_f200).into();
        let dark_tint: Hsla = rgb(0x10_1424).into();

        let dark_bg_outer: Hsla = rgb(0x12_1318).into();
        let dark_primary: Hsla = rgb(0xf6_f6fa).into();
        let dark_secondary = lg_secondary_ink();

        for tint in [bright_tint, dark_tint, white_bg, black_bg] {
            let (top_stop, mid_scrim, _) = adaptive_hero_scrim_stops(tint, dark_bg_outer, true);
            for scrim in [top_stop, mid_scrim] {
                for backdrop in [white_bg, black_bg] {
                    let c_pri = worst_case_scrim_contrast(dark_primary, scrim, backdrop);
                    let c_sec = worst_case_scrim_contrast(dark_secondary, scrim, backdrop);
                    assert!(
                        c_pri >= 4.5,
                        "primary hero text contrast {c_pri:.2} < 4.5 over {backdrop:?}"
                    );
                    assert!(
                        c_sec >= 4.5,
                        "secondary hero text contrast {c_sec:.2} < 4.5 over {backdrop:?}"
                    );
                }
            }
        }

        let light_bg_outer: Hsla = rgb(0xf4_f5f8).into();
        let light_primary: Hsla = rgb(0x18_1920).into();
        let light_secondary: Hsla = rgb(0x4a_4d58).into();
        for tint in [bright_tint, dark_tint, white_bg, black_bg] {
            let (top_stop, mid_scrim, _) = adaptive_hero_scrim_stops(tint, light_bg_outer, false);
            for scrim in [top_stop, mid_scrim] {
                for backdrop in [white_bg, black_bg] {
                    let c_pri = worst_case_scrim_contrast(light_primary, scrim, backdrop);
                    let c_sec = worst_case_scrim_contrast(light_secondary, scrim, backdrop);
                    assert!(
                        c_pri >= 4.5,
                        "light primary hero contrast {c_pri:.2} < 4.5 over {backdrop:?}"
                    );
                    assert!(
                        c_sec >= 4.5,
                        "light secondary hero contrast {c_sec:.2} < 4.5 over {backdrop:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn zero_nested_glass_invariant_prevents_double_refraction() {
        reset_nested_glass_prevented_count();
        let entered_outer = GlassScope::with(|outer_ok| {
            assert!(outer_ok);
            GlassScope::with(|inner_ok| {
                assert!(!inner_ok, "nested glass inside outer glass must be denied");
                outer_ok
            })
        });
        assert!(entered_outer);
        assert_eq!(nested_glass_prevented_count(), 1);
        assert!(!GlassScope::is_active());
    }

    #[test]
    fn card_inner_geometry_keeps_exact_left_right_symmetry_across_themes() {
        for card_w in [148.0f32, 164.0, 176.0, 178.0] {
            for is_lg in [false, true] {
                let (pad, cover) = compute_card_inner_geometry(card_w, is_lg);
                assert!(
                    (pad * 2.0 + cover - card_w).abs() < 1e-4,
                    "asymmetric card geometry for width={card_w} is_lg={is_lg}: pad={pad}, cover={cover}"
                );
            }
        }
    }
}
