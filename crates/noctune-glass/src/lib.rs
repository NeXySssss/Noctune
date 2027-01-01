#![deny(clippy::unwrap_used)]

pub mod concentric;
pub mod optics;
pub mod profile;
pub mod scope;
pub mod surface;

pub use concentric::{GlassTokens, inner_pixels, inner_radius, outer_pixels, outer_radius};
pub use gpui::{GlassFinish, GlassGroupEdge, GlassLens};
pub use noctune_cache::GlassMaterialMode;
pub use optics::{
    GLASS_IOR, dispersion_falloff, outer_hairline, rim_light_intensity, snell_bend_px,
    squircle_height, squircle_slope,
};
pub use profile::{GlassMaterialProfile, GlassParams, composite_over, wcag_contrast_ratio};
pub use scope::{
    GlassScope, GlassScopeGuard, nested_glass_prevented_count, reset_nested_glass_prevented_count,
};
pub use surface::{GlassGroup, GlassGroupSpec, GlassSurface, glass_group, glass_surface};

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::px;

    #[test]
    fn glass_finish_and_group_edge_pack_cleanly() {
        let finish = GlassFinish::default();
        assert!((finish.rim_width - 1.0).abs() < f32::EPSILON);
        assert!((finish.highlight - 1.0).abs() < f32::EPSILON);
        assert!((finish.halo - 1.0).abs() < f32::EPSILON);
        assert!((finish.saturation - 1.0).abs() < f32::EPSILON);

        let edge = GlassGroupEdge::new(0.5, 1.0)
            .with_diffusion(0.25)
            .with_shadow(0.5);
        let [falloff, filtering] = edge.normalized();
        assert!((falloff - 128.0 / 255.0).abs() < 0.01);
        assert!((filtering - 1.0).abs() < f32::EPSILON);
        assert!((edge.shadow_strength() - 128.0 / 255.0).abs() < 0.01);
        assert!(edge.shadow_outset(2.0) >= 20.0);

        let standard = GlassLens::standard_material(px(16.0), px(24.0), 0.12, 0.7, 1.1);
        assert_eq!(standard.members, 0);
        assert_eq!(standard.radius, px(16.0));
        assert_eq!(standard.frost, px(24.0));
    }
}
