// Optical bounds in device pixels, shared by Metal, D3D11 and wgpu.
// Texture allocation, mip alignment and draw order belong to the renderer.
pub const MAX_MIP: u32 = 4;

#[derive(Clone, Copy)]
pub struct Lens {
    pub bounds: [f32; 4],
    pub scale: f32,
    pub bend: f32,
    pub frost: f32,
    pub strength: f32,
    pub radius: f32,
    pub flags: u8,
    pub single: bool,
    pub active: bool,
    pub shadow: bool,
}

// Shared wire layout of the portable shader, D3D11 and Metal replay.
impl From<&[f32; 28]> for Lens {
    fn from(p: &[f32; 28]) -> Self {
        Self {
            bounds: [p[0] - p[2], p[1] - p[3], 2. * p[2], 2. * p[3]],
            scale: p[5],
            bend: p[6],
            frost: p[7],
            strength: p[8],
            radius: p[4],
            flags: p[19] as u8,
            single: p[15] == 1. && p[13] == 0. && p[16] == 0.,
            active: p[10] == 0. && p[11] == 0.,
            shadow: p[27] != 0.,
        }
    }
}

impl Lens {
    /// Last level a shader tap can reach, including the second trilinear neighbor.
    /// Single active surfaces use log2(max(frost, 1)) and, above Clear, a
    /// detail tap at 0.5. Reflections, contrast and group rays can reach deeper.
    pub fn sampled_mip(&self) -> u32 {
        if !self.active || !self.single || self.flags != 0 || !self.frost.is_finite() {
            return MAX_MIP;
        }
        if self.strength == 0. && self.frost <= 1. {
            0
        } else if self.frost <= 2. {
            1
        } else if self.frost <= 4. {
            2
        } else if self.frost <= 8. {
            3
        } else {
            MAX_MIP
        }
    }

    pub fn transposed_button(&self) -> bool {
        // A custom vertical button transposes its contrast probes. The
        // horizontal probe distance can exceed the unrotated lens bounds.
        self.flags & 3 == 3
    }

    pub fn edge(&self) -> f32 {
        // Include the exterior shadow or keyline and fractional coverage.
        (self.scale * if self.shadow { 10. } else { 1. }).ceil() + 1.
    }

    pub fn inward_padding(&self) -> Option<f32> {
        let [_, _, w, h] = self.bounds;
        // In glass_metal.metal, snell_squircle_bend clamps displacement to
        // material.bend rather than the radius or half-size. Exclude cases
        // where bend exceeds min(w, h) (or dimensions are non-finite) so a
        // displaced sample cannot overshoot the opposite edge and read outside
        // the inward-cropped snapshot.
        let inward = self.single
            && self.active
            && self.flags == 0
            && self.strength == 0.5
            && self.bend > 0.
            && w.is_finite()
            && h.is_finite()
            && self.bend <= w.min(h)
            && self.radius >= 0.5 * w.min(h);
        inward.then(|| self.edge() + self.frost.max(4. * self.scale))
    }
}

pub fn general_padding(scale: f32, bend: f32, frost: f32, outset: f32) -> f32 {
    // Minifying rays can pass half a pixel beyond a 1 px half-size.
    let reach = if bend < 0. { -1.5 * bend } else { bend };
    // Groups use 1.5 times the frost. Button contrast reaches 4 pt.
    (1. + reach + (1.5 * frost).max(4. * scale)).max(outset)
}
