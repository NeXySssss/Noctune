// Installed beside both the Metal and Direct3D 11 renderers by scripts/prepare.
// Plan in drawable pixels, independent of the device and its texture API.
#[path = "glass_sampling.rs"]
mod sampling;
#[allow(unused_imports)]
pub use sampling::{Lens, MAX_MIP, general_padding};

const ALIGN: u32 = 1 << sampling::MAX_MIP; // GPUI samples levels 0 through 4.
const BUCKET: u32 = 64;

fn axis(extent: u32, start: f32, length: f32, pad: f32, block: u32) -> (u32, u32) {
    // Only the levels the shader reads need the same normalized texel centers.
    // Keep the 16 px grid below even on a shallow read. Every endpoint then
    // aligns to the largest power of two dividing both ALIGN and the extent,
    // so a union stays aligned for the deepest lens sharing that snapshot.
    if extent % block != 0 || !start.is_finite() || !(length > 0.) {
        return (0, extent);
    }
    // Include both neighbors of every bilinear tap at the coarsest level.
    // Reserve one extra block so fractional motion can't resize the texture.
    let margin = pad + ALIGN as f32;
    let needed = length + 2. * margin + ALIGN as f32;
    if !needed.is_finite() || needed >= extent as f32 {
        return (0, extent);
    }
    let size = ((needed.ceil() as u32).div_ceil(BUCKET) * BUCKET).min(extent);
    let origin = ((start - margin) as u32 / ALIGN * ALIGN).min(extent - size);
    (origin, size)
}

/// Return the origin and size of a mip-aligned snapshot in device pixels.
pub fn region(viewport: [u32; 2], bounds: [f32; 4], scale: f32, bend: f32, frost: f32) -> [u32; 4] {
    let pad = sampling::general_padding(scale, bend, frost, 10. * scale);
    let [left, top, width, height] = bounds;
    let (x, w) = axis(viewport[0], left, width, pad, ALIGN);
    let (y, h) = axis(viewport[1], top, height, pad, ALIGN);
    [x, y, w, h]
}

/// Only plan consecutive glass quads within a single GPUI primitive batch.
/// Limit lookahead and keep the dependency set in a single word.
pub const WINDOW: usize = u32::BITS as usize;

type Rect = [u32; 4];

#[derive(Clone, Copy, Default)]
struct Footprint {
    copy: Rect,
    read: [f32; 4],
    write: [f32; 4],
    needs_mips: bool,
}

impl Lens {
    fn footprint(self, viewport: [u32; 2]) -> Footprint {
        let [x, y, w, h] = self.bounds;
        let inward = self.inward_padding();
        let edge = self.edge();
        let write = [x - edge, y - edge, x + w + edge, y + h + edge];
        let block = 1 << self.sampled_mip();
        let copy = if self.transposed_button() {
            [0, 0, viewport[0], viewport[1]]
        } else if block == ALIGN && inward.is_none() {
            region(viewport, self.bounds, self.scale, self.bend, self.frost)
        } else {
            let pad = inward.unwrap_or_else(|| {
                sampling::general_padding(self.scale, self.bend, self.frost, 10. * self.scale)
            });
            let (left, width) = axis(viewport[0], x, w, pad, block);
            let (top, height) = axis(viewport[1], y, h, pad, block);
            [left, top, width, height]
        };
        let [left, top, width, height] = copy;
        let mut read = [
            left as f32,
            top as f32,
            (left + width) as f32,
            (top + height) as f32,
        ];
        // At 1080p the final mip halves 135 rows to 67. Copy that axis
        // intact for exact UVs, but only nearby rows can feed a lookup.
        // Allow three texels for downsampling and linear filtering at the
        // coarsest sampled level. A 1x Regular lens stops at level 3, since
        // the area taps use log2(frost) and its detail sample uses LOD 0.5.
        if let Some(pad) = inward {
            let block = if self.frost <= 8. { 8 } else { ALIGN };
            for i in 0..2 {
                if viewport[i] >= 16 * block && viewport[i] % block == block / 2 {
                    let reach = pad + 3. * block as f32;
                    read[i] = self.bounds[i] - reach;
                    read[i + 2] = self.bounds[i] + self.bounds[i + 2] + reach;
                }
            }
        }
        Footprint {
            copy,
            read,
            write,
            needs_mips: block > 1,
        }
    }
}

fn intersects(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

fn union(a: Rect, b: Rect) -> Rect {
    let x = a[0].min(b[0]);
    let y = a[1].min(b[1]);
    [
        x,
        y,
        (a[0] + a[2]).max(b[0] + b[2]) - x,
        (a[1] + a[3]).max(b[1] + b[3]) - y,
    ]
}

fn area(rect: Rect) -> u64 {
    u64::from(rect[2]) * u64::from(rect[3])
}

pub struct Pass {
    pub copy: Rect,
    pub mask: u32,
    // The cached texture may contain lower levels from an earlier frame.
    pub needs_mips: bool,
}

impl Pass {
    pub fn indices(&self) -> impl Iterator<Item = usize> {
        let mut mask = self.mask;
        std::iter::from_fn(move || {
            if mask == 0 {
                return None;
            }
            let i = mask.trailing_zeros();
            mask &= mask - 1;
            Some(i as usize)
        })
    }
}

/// Schedule only lenses independent of every earlier, still pending lens.
/// A later write must not change an earlier read, even when the earlier
/// lens could not fit this pass. A pass never copies more than separate draws.
///
/// Plans at most `WINDOW` lenses per call because `Pass::mask` is a `u32`;
/// callers with more lenses must chunk by `WINDOW`.
pub fn plan(viewport: [u32; 2], lenses: impl Iterator<Item = Lens>) -> impl Iterator<Item = Pass> {
    let mut inputs = [Footprint::default(); WINDOW];
    let mut len = 0;
    for lens in lenses.take(WINDOW) {
        inputs[len] = lens.footprint(viewport);
        len += 1;
    }
    let mut blocked = [0_u32; WINDOW];
    for (i, next) in inputs[..len].iter().enumerate() {
        for (j, prev) in inputs[..i].iter().enumerate() {
            if intersects(next.read, prev.write)
                || intersects(prev.read, next.write)
                || intersects(next.write, prev.write)
            {
                blocked[i] |= 1 << j;
            }
        }
    }
    let mut pending = if len == WINDOW {
        u32::MAX
    } else {
        (1_u32 << len) - 1
    };
    std::iter::from_fn(move || {
        if pending == 0 {
            return None;
        }
        let first = pending.trailing_zeros() as usize;
        let mut pass = Pass {
            copy: inputs[first].copy,
            mask: 1 << first,
            needs_mips: inputs[first].needs_mips,
        };
        for (i, input) in inputs[..len].iter().enumerate().skip(first + 1) {
            if pending & (1 << i) == 0 || blocked[i] & pending != 0 {
                continue;
            }
            let combined = union(pass.copy, input.copy);
            if area(combined) <= area(pass.copy) + area(input.copy) {
                pass.copy = combined;
                pass.mask |= 1 << i;
                pass.needs_mips |= input.needs_mips;
            }
        }
        pending &= !pass.mask;
        Some(pass)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_region_covers_all_taps_and_preserves_mip_phase() {
        for extent in [1, 17, 640, 1080, 1920, 3840] {
            for pad in [1., 13.25, 115., 275.5] {
                let len = 95.5;
                let width = axis(extent, 0., len, pad, ALIGN).1;
                for step in -95..=extent as i32 {
                    let left = step as f32 + 0.25;
                    let (start, size) = axis(extent, left, len, pad, ALIGN);
                    assert_eq!(size, width);
                    assert!(start + size <= extent);
                    if extent % ALIGN != 0 {
                        assert_eq!((start, size), (0, extent));
                    } else {
                        assert_eq!((start | size) % ALIGN, 0);
                    }
                    assert!(start == 0 || start as f32 <= left - pad - 16.);
                    assert!(
                        start + size == extent || (start + size) as f32 >= left + len + pad + 16.
                    );
                }
            }
        }
    }

    fn circle(x: f32, y: f32) -> Lens {
        Lens {
            bounds: [x, y, 96., 96.],
            scale: 2.,
            bend: 90.,
            frost: 16.,
            strength: 0.5,
            radius: 48.,
            flags: 0,
            single: true,
            active: true,
            shadow: false,
        }
    }

    #[test]
    fn shallow_crops_preserve_every_sampled_mip_even_at_the_far_edge() {
        // Fractional LOD reads both neighbors. A custom finish can change
        // the highest level without changing the strength preset.
        for (strength, frost, block) in [
            (0., 0.9, 1),
            (0.01, 0.9, 2),
            (0., 1.01, 2),
            (0.2, 2.01, 4),
            (0.5, 8., 8),
            (0.5, 8.01, 16),
        ] {
            let lens = Lens {
                strength,
                frost,
                ..circle(700., 100.)
            };
            assert_eq!(1 << lens.sampled_mip(), block);
            for height in 1072..=1088 {
                for y in [-22.25, 407.5, height as f32 - 42.25] {
                    let lens = Lens {
                        strength,
                        frost,
                        ..circle(700., y)
                    };
                    let [_, top, _, size] = lens.footprint([1920, height]).copy;
                    if height % block == 0 {
                        assert!(size < height);
                        assert_eq!(top % block, 0);
                        assert_eq!(size % block, 0);
                        assert!(top == 0 || top as f32 <= y - frost - block as f32);
                        assert!(
                            top + size == height
                                || (top + size) as f32 >= y + 96. + frost + block as f32
                        );
                    } else {
                        assert_eq!((top, size), (0, height));
                    }
                }
            }
        }
    }

    #[test]
    fn mixed_depth_union_and_secondary_rays_keep_their_phase() {
        let clear = Lens {
            strength: 0.,
            bend: 0.,
            frost: 0.9,
            ..circle(500., 1008.)
        };
        let regular = Lens {
            frost: 8.,
            ..circle(500., 768.)
        };
        let viewport = [1920, 1080];
        let passes: Vec<_> = plan(viewport, [regular, clear].into_iter()).collect();
        assert_eq!(passes.len(), 1);
        assert!(passes[0].needs_mips);
        let [_, y, _, h] = passes[0].copy;
        assert_eq!((y % 8, h % 8, y + h), (0, 0, 1080));
        for unsafe_crop in [
            Lens { flags: 2, ..clear },
            Lens {
                single: false,
                ..clear
            },
            Lens {
                active: false,
                ..clear
            },
        ] {
            assert_eq!(unsafe_crop.footprint(viewport).copy[3], 1080);
            assert!(
                plan(viewport, [unsafe_crop].into_iter())
                    .next()
                    .unwrap()
                    .needs_mips
            );
        }
    }

    #[test]
    fn filtering_follows_pass_members_even_when_the_planner_skips_a_draw() {
        let clear = Lens {
            strength: 0.,
            frost: 0.9,
            ..circle(480., 300.)
        };
        let far = Lens {
            bounds: [800., 300., 96., 96.],
            ..clear
        };
        let detail = Lens {
            strength: 0.01,
            ..far
        };
        let blocked = Lens {
            strength: 1.,
            frost: 60.,
            ..clear
        };
        // The overlapping Frosted lens cannot join the first snapshot. Its
        // depth must neither force extra work nor be lost when it runs next.
        let schedule = |lenses: &[Lens]| {
            plan([1920, 1080], lenses.iter().copied())
                .map(|p| (p.mask, p.needs_mips))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            schedule(&[clear, blocked, far]),
            [(0b101, false), (0b010, true)]
        );
        assert_eq!(schedule(&[clear, detail]), [(3, true)]);
        assert_eq!(schedule(&[detail, clear]), [(3, true)]);
    }

    #[test]
    fn frame_study_keeps_neighbors_in_order_and_shares_across_rows() {
        for viewport in [[1920, 1080], [3840, 2160]] {
            let grid = (0..24).map(|i| {
                circle(
                    viewport[0] as f32 / 2. - 440. + (i % 8) as f32 * 112.,
                    viewport[1] as f32 / 2. - 216. + (i / 8) as f32 * 168.,
                )
            });
            let passes: Vec<_> = plan(viewport, grid).collect();
            assert_eq!(passes.len(), 8);
            for (col, pass) in passes.iter().enumerate() {
                assert_eq!(pass.indices().collect::<Vec<_>>(), [col, col + 8, col + 16]);
            }
        }
    }

    #[test]
    fn cannot_overtake_a_pending_reflection_or_shadow() {
        let viewport = [1920, 1080];
        let a = circle(400., 100.);
        let b = circle(400., 268.);
        let mut reflective = b;
        reflective.flags = 2;
        let shadow = Lens {
            shadow: true,
            single: false,
            ..b
        };
        for barrier in [
            reflective,
            shadow,
            Lens { active: false, ..b },
            Lens { bend: -40., ..b },
        ] {
            // Only the first and third circles can share, but the second
            // must sample the first and be sampled by the third.
            for run in [[a, barrier, b], [b, barrier, a]] {
                let masks: Vec<_> = plan(viewport, run.into_iter()).map(|p| p.mask).collect();
                assert_eq!(masks, [1, 2, 4]);
            }
        }
        // No shortcut when both axes have fractional mip phase.
        assert_eq!(plan([1919, 1079], [a, b].into_iter()).count(), 2);
    }

    #[test]
    fn full_window_keeps_every_draw_once_and_bounds_the_copy_cost() {
        let viewport = [3840, 2160];
        let inputs = std::array::from_fn::<_, WINDOW, _>(|i| {
            let mut lens = circle((i % 4) as f32 * 640. + 16.5, (i / 4) as f32 * 176. + 32.25);
            if i % 7 == 0 {
                lens.flags = 2;
            }
            lens
        });
        let mut drawn = 0;
        for pass in plan(viewport, inputs.into_iter()) {
            assert_eq!(pass.mask & drawn, 0);
            drawn |= pass.mask;
            let mut cost = 0;
            for i in pass.indices() {
                let copy = inputs[i].footprint(viewport).copy;
                assert_eq!(union(pass.copy, copy), pass.copy);
                cost += area(copy);
            }
            assert!(area(pass.copy) <= cost);
        }
        assert_eq!(drawn, u32::MAX);
    }

    #[test]
    fn over_window_does_not_panic_and_caps_at_window() {
        let viewport = [3840, 2160];
        let inputs = (0..WINDOW + 8)
            .map(|i| circle((i % 4) as f32 * 640. + 16.5, (i / 4) as f32 * 176. + 32.25));
        let mut drawn = 0;
        let mut count = 0;
        for pass in plan(viewport, inputs) {
            assert_eq!(pass.mask & drawn, 0);
            drawn |= pass.mask;
            count += pass.indices().count();
        }
        assert_eq!(count, WINDOW);
        assert_eq!(drawn, u32::MAX);
    }

    #[test]
    fn inward_padding_falls_back_when_bend_exceeds_min_dimension() {
        let within = circle(500., 300.);
        assert!(within.inward_padding().is_some());

        let exact = Lens {
            bend: 96.,
            ..within
        };
        assert!(exact.inward_padding().is_some());

        let over_bend = Lens {
            bend: 96.5,
            ..within
        };
        assert!(over_bend.inward_padding().is_none());

        let wide_over_height = Lens {
            bounds: [500., 300., 200., 60.],
            radius: 30.,
            bend: 61.,
            ..within
        };
        assert!(wide_over_height.inward_padding().is_none());

        let nan_width = Lens {
            bounds: [500., 300., f32::NAN, 96.],
            ..within
        };
        assert!(nan_width.inward_padding().is_none());

        let viewport = [1920, 1080];
        let expected = region(
            viewport,
            over_bend.bounds,
            over_bend.scale,
            over_bend.bend,
            over_bend.frost,
        );
        assert_eq!(over_bend.footprint(viewport).copy, expected);
    }
}
