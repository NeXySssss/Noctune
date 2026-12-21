use gpui::{Pixels, px};

/// Computes the concentric inner corner radius for a child element inset by
/// `padding` inside a parent container with `outer_radius`.
///
/// Formula: `max(0.0, outer_radius - max(0.0, padding))`.
/// Non-finite inputs clamp safely to `0.0`.
#[inline]
#[must_use]
pub fn inner_radius(outer_radius: f32, padding: f32) -> f32 {
    if !outer_radius.is_finite() || !padding.is_finite() {
        return 0.0;
    }
    (outer_radius - padding.max(0.0)).max(0.0)
}

/// Computes the concentric outer corner radius for a parent container wrapping
/// a child with `inner_radius` separated by `padding`.
///
/// Formula: `max(0.0, inner_radius) + max(0.0, padding)`.
/// Non-finite inputs clamp safely to `0.0`.
#[inline]
#[must_use]
pub fn outer_radius(inner_radius: f32, padding: f32) -> f32 {
    if !inner_radius.is_finite() || !padding.is_finite() {
        return 0.0;
    }
    inner_radius.max(0.0) + padding.max(0.0)
}

/// Computes concentric inner corner radius directly in GPUI [`Pixels`].
#[inline]
#[must_use]
pub fn inner_pixels(outer: Pixels, padding: Pixels) -> Pixels {
    px(inner_radius(f32::from(outer), f32::from(padding)))
}

/// Computes concentric outer corner radius directly in GPUI [`Pixels`].
#[inline]
#[must_use]
pub fn outer_pixels(inner: Pixels, padding: Pixels) -> Pixels {
    px(outer_radius(f32::from(inner), f32::from(padding)))
}

/// Canonical Apple-style Liquid Glass design tokens used across Noctune desktop.
pub struct GlassTokens;

impl GlassTokens {
    /// Standard sidebar / outer floating shell radius in logical pixels.
    pub const SHELL_RADIUS: f32 = 20.0;
    /// Standard floating pill / transport capsule radius in logical pixels.
    pub const PILL_RADIUS: f32 = 24.0;
    /// Standard card / popover radius in logical pixels.
    pub const CARD_RADIUS: f32 = 16.0;
    /// Standard concentric inset padding between shell and inner tile.
    pub const INSET_SM: f32 = 6.0;
    /// Standard concentric inset padding for medium containers.
    pub const INSET_MD: f32 = 8.0;
    /// Standard concentric inset padding for large containers.
    pub const INSET_LG: f32 = 12.0;

    /// Specular rim border thickness in logical pixels.
    pub const RIM_WIDTH: f32 = 1.0;

    /// Default group spacing between sibling glass pills in logical pixels.
    pub const GROUP_SPACING: f32 = 6.0;

    /// Corner radius for small concentric inner tiles (`SHELL_RADIUS - INSET_MD`).
    #[inline]
    #[must_use]
    pub fn inner_tile_radius() -> f32 {
        inner_radius(Self::SHELL_RADIUS, Self::INSET_MD)
    }

    /// Corner radius for compact controls nested inside a card (`CARD_RADIUS - INSET_SM`).
    #[inline]
    #[must_use]
    pub fn inner_control_radius() -> f32 {
        inner_radius(Self::CARD_RADIUS, Self::INSET_SM)
    }

    /// Returns [`Self::SHELL_RADIUS`] as GPUI [`Pixels`].
    #[inline]
    #[must_use]
    pub fn shell_radius_px() -> Pixels {
        px(Self::SHELL_RADIUS)
    }

    /// Returns [`Self::PILL_RADIUS`] as GPUI [`Pixels`].
    #[inline]
    #[must_use]
    pub fn pill_radius_px() -> Pixels {
        px(Self::PILL_RADIUS)
    }

    /// Returns [`Self::CARD_RADIUS`] as GPUI [`Pixels`].
    #[inline]
    #[must_use]
    pub fn card_radius_px() -> Pixels {
        px(Self::CARD_RADIUS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concentric_inner_and_outer_roundtrip() {
        let outer = 20.0;
        let pad = 8.0;
        let inner = inner_radius(outer, pad);
        assert!((inner - 12.0).abs() < f32::EPSILON);
        assert!((outer_radius(inner, pad) - outer).abs() < f32::EPSILON);
    }

    #[test]
    fn concentric_clamps_underflow_and_non_finite() {
        assert!((inner_radius(4.0, 10.0) - 0.0).abs() < f32::EPSILON);
        assert!((inner_radius(-5.0, 2.0) - 0.0).abs() < f32::EPSILON);
        assert!((inner_radius(10.0, -3.0) - 10.0).abs() < f32::EPSILON);
        assert!((outer_radius(-5.0, 8.0) - 8.0).abs() < f32::EPSILON);
        assert!((inner_radius(f32::NAN, 4.0) - 0.0).abs() < f32::EPSILON);
        assert!((outer_radius(f32::INFINITY, 4.0) - 0.0).abs() < f32::EPSILON);
    }

    #[test]
    fn concentric_pixel_helpers_match_scalar() {
        assert_eq!(inner_pixels(px(16.0), px(6.0)), px(10.0));
        assert_eq!(outer_pixels(px(10.0), px(6.0)), px(16.0));
        assert!((GlassTokens::inner_tile_radius() - 12.0).abs() < f32::EPSILON);
        assert!((GlassTokens::inner_control_radius() - 10.0).abs() < f32::EPSILON);
    }
}
