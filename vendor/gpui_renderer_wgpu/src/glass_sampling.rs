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
        // In glass_fragment a Regular capsule bends inward by at most one
        // radius. Its normal has the sign of the local coordinate on each
        // axis, so no displaced center can cross the opposite edge. Exclude
        // reflections, joins, custom centers and uncapped activation states.
        let inward = self.single
            && self.active
            && self.flags == 0
            && self.strength == 0.5
            && self.bend > 0.
            && w.is_finite()
            && h.is_finite()
            && self.radius.is_finite()
            && self.scale.is_finite()
            && self.bend.is_finite()
            && self.frost.is_finite()
            && self.radius >= 0.5 * w.min(h);
        inward.then(|| {
            let scale = self.scale.max(0.);
            let frost = self.frost.max(0.);
            let short_half = (0.5 * w.min(h)).max(scale);
            let min_bezel = 4. * scale;
            let bezel = if min_bezel <= short_half {
                (0.88 * self.bend).clamp(min_bezel, short_half)
            } else {
                short_half
            };
            let min_inward_shift =
                snell_squircle_bend(0.75 * bezel, bezel, self.bend, 0.42 * self.bend, 1.5);
            // Match glass.wgsl's Vogel spiral spread (1.45 * frost) plus max tangential dispersion (2.15 * scale).
            let tap_reach = (1.45 * frost + 2.15 * scale).max(4. * scale);
            self.edge() + (tap_reach - min_inward_shift).max(0.)
        })
    }
}

fn snell_squircle_bend(d_in: f32, bezel: f32, depth_px: f32, gap_px: f32, ior: f32) -> f32 {
    if !(bezel > 0.0 && depth_px > 0.0) || d_in >= bezel {
        return 0.0;
    }
    let t = (d_in.max(0.0) / bezel).clamp(0.002, 0.999);
    let u = 1.0 - t;
    let u2 = u * u;
    let u4 = u2 * u2;
    let one_minus_u4 = (1.0 - u4).max(1e-5);
    let h = one_minus_u4.powf(0.25);
    let dh_dt = (u * u2) / one_minus_u4.powf(0.75);
    let slope = dh_dt * (depth_px / bezel);
    let inv_len = 1.0 / (1.0 + slope * slope).sqrt();
    let sin_a = slope * inv_len;
    let cos_a = inv_len;
    let sin_b = sin_a / ior;
    let cos_b = (1.0 - sin_b * sin_b).max(1e-6).sqrt();
    let tan_diff = (sin_a * cos_b - cos_a * sin_b) / (cos_a * cos_b + sin_a * sin_b).max(1e-4);
    ((h * depth_px + gap_px) * tan_diff).clamp(0.0, depth_px)
}

pub fn general_padding(scale: f32, bend: f32, frost: f32, outset: f32) -> f32 {
    // Minifying rays can pass half a pixel beyond a 1 px half-size.
    let reach = if bend < 0. { -1.5 * bend } else { bend };
    // Groups use 1.5 times the frost. Button contrast reaches 4 pt.
    (1. + reach + (1.5 * frost).max(4. * scale)).max(outset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inward_padding_covers_vogel_spiral_and_dispersion_for_large_frost() {
        let lens = Lens {
            bounds: [100., 100., 96., 96.],
            scale: 2.,
            bend: 20.,
            frost: 40.,
            strength: 0.5,
            radius: 48.,
            flags: 0,
            single: true,
            active: true,
            shadow: false,
        };
        let pad = lens.inward_padding().expect("regular capsule uses inward padding");
        let bezel = (0.88 * lens.bend).clamp(4. * lens.scale, 48.);
        let inward_shift =
            snell_squircle_bend(0.75 * bezel, bezel, lens.bend, 0.42 * lens.bend, 1.5);
        let expected_min = lens.edge() + (1.45 * lens.frost + 2.15 * lens.scale - inward_shift);
        assert!(pad >= expected_min - 1e-4, "pad={pad}, expected>={expected_min}");
    }
}
