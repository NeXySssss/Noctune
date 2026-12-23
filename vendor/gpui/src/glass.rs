use crate::Pixels;

/// A single paint request, in logical points. The window supplies device scale,
/// appearance, activation, opacity and clipping when it records the primitive.
#[derive(Clone, Copy, Debug)]
#[allow(missing_docs)]
pub struct GlassLens {
    pub radius: Pixels,
    pub frost: Pixels,
    pub bend: Pixels,
    pub strength: f32,
    pub brightness: f32,
    pub center_offset: Pixels,
    pub spacing: Pixels,
    pub members: u8,
    pub vertical: bool,
    pub diameters: [f32; 3],
    pub button: bool,
    pub finish: GlassFinish,
    pub group_edge: GlassGroupEdge,
    // NOCTUNE: allow app theme dark/light polarity to drive the glass shader even when the OS
    // desktop portal reports Light appearance on Linux X11/Wayland.
    pub dark_override: Option<bool>,
}

impl Default for GlassLens {
    fn default() -> Self {
        Self {
            radius: Pixels::ZERO,
            frost: Pixels::ZERO,
            bend: Pixels::ZERO,
            strength: 0.5,
            brightness: 0.0,
            center_offset: Pixels::ZERO,
            spacing: Pixels::ZERO,
            members: 1,
            vertical: false,
            diameters: [0.; 3],
            button: false,
            finish: GlassFinish::default(),
            group_edge: GlassGroupEdge::default(),
            dark_override: None,
        }
    }
}

impl GlassLens {
    /// A flat, diffused background with no refracting members. Zero members
    /// selects this branch across all backends.
    /// Strength is the tint opacity and brightness is the neutral tint level.
    pub fn standard_material(
        radius: Pixels,
        blur: Pixels,
        tint: f32,
        opacity: f32,
        saturation: f32,
    ) -> Self {
        Self {
            radius,
            frost: blur,
            bend: Pixels::ZERO,
            strength: opacity,
            brightness: tint,
            center_offset: Pixels::ZERO,
            spacing: Pixels::ZERO,
            members: 0,
            vertical: false,
            diameters: [0.; 3],
            button: false,
            finish: GlassFinish {
                saturation,
                ..GlassFinish::default()
            },
            group_edge: GlassGroupEdge::default(),
            dark_override: None,
        }
    }
}

/// Dimensionless multipliers for the calibrated material. Each channel is neutral at one.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct GlassFinish {
    /// Scale of the reflection's inward falloff, independent of coverage.
    pub rim_width: f32,
    /// Directional reflection intensity.
    pub highlight: f32,
    /// Broad reflected glow intensity.
    pub halo: f32,
    /// Chroma relative to the rendered face's luminance.
    pub saturation: f32,
}

impl Default for GlassFinish {
    fn default() -> Self {
        Self {
            rim_width: 1.,
            highlight: 1.,
            halo: 1.,
            saturation: 1.,
        }
    }
}

/// Independent group effects. Each byte covers the unit interval.
/// Zero preserves the original sample. One selects the calibrated treatment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct GlassGroupEdge {
    /// Normalized change to the ray's falloff.
    pub falloff: u8,
    /// Normalized contribution of the broader detail sample.
    pub filtering: u8,
    /// Amount of the soft shadow below a group, independent of refraction.
    pub shadow: u8,
    /// Spread of the reflected color and the refracted edge footprint.
    pub diffusion: u8,
}

impl GlassGroupEdge {
    /// Quantize profile values once, before recording on any backend.
    pub fn new(falloff: f32, filtering: f32) -> Self {
        let pack = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
        Self {
            falloff: pack(falloff),
            filtering: pack(filtering),
            ..Self::default()
        }
    }

    /// Diffuse only the edge of a refracting group. This does not change
    /// the width of its silhouette or the blur of the interior.
    pub fn with_diffusion(mut self, amount: f32) -> Self {
        self.diffusion = (amount.clamp(0., 1.) * 255.).round() as u8;
        self
    }

    /// Set the shadow blend without changing the refraction settings.
    pub fn with_shadow(mut self, amount: f32) -> Self {
        self.shadow = (amount.clamp(0., 1.) * 255.).round() as u8;
        self
    }

    /// Return the shadow blend in the shader's unit interval.
    pub fn shadow_strength(self) -> f32 {
        f32::from(self.shadow) / 255.
    }

    /// Extra device pixels needed to paint the soft shadow. Keep the
    /// support in sync with the distance cutoff in the fragment shaders.
    pub fn shadow_outset(self, scale: f32) -> f32 {
        if self.shadow == 0 {
            0.
        } else {
            (10. * scale).ceil()
        }
    }

    /// The two refraction controls in the range 0 through 1.
    pub fn normalized(self) -> [f32; 2] {
        [self.falloff, self.filtering].map(|v| f32::from(v) / 255.)
    }
}
