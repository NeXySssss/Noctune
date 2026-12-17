//! Sleek symmetrical New Year spruce for the Home page:
//! layered Bezier foliage with volumetric gradients, soft Gaussian-blurred fairy lights,
//! a faceted gold "My Wave" star topper, and 6 glossy circular baubles for the user's top artists.
use gpui::{
    Bounds, BoxShadow, Hsla, PathBuilder, Pixels, Window, canvas, fill, hsla, linear_color_stop,
    linear_gradient, point, prelude::*, px, rgb, size,
};
use std::f32::consts::{FRAC_PI_2, TAU};

pub(crate) const CANVAS_W: f32 = 340.0;
pub(crate) const CANVAS_H: f32 = 276.0;
pub(crate) const MAX_ORNAMENTS: usize = 6;

pub(crate) const CENTER_X: f32 = CANVAS_W * 0.5;
pub(crate) const STAR_CENTER: (f32, f32) = (CENTER_X, 30.0);
pub(crate) const STAR_SIZE: f32 = 46.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TreeHover {
    Star,
    Artist(usize),
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct OrnamentSlot {
    pub x: f32,
    pub y: f32,
    pub diameter: f32,
    pub rim_hex: u32,
}

/// Strictly symmetrical 1 - 2 - 3 pyramid inside the spruce silhouette.
pub(crate) const ORNAMENTS: [OrnamentSlot; MAX_ORNAMENTS] = [
    OrnamentSlot { x: 170.0, y: 96.0,  diameter: 46.0, rim_hex: 0xf0c24b }, // #1 gold
    OrnamentSlot { x: 132.0, y: 152.0, diameter: 44.0, rim_hex: 0xd96b78 }, // #2 muted ruby
    OrnamentSlot { x: 208.0, y: 152.0, diameter: 44.0, rim_hex: 0x67b9b0 }, // #3 frosted teal
    OrnamentSlot { x: 96.0,  y: 210.0, diameter: 44.0, rim_hex: 0x9b86d6 }, // #4 soft amethyst
    OrnamentSlot { x: 170.0, y: 212.0, diameter: 44.0, rim_hex: 0xe2a854 }, // #5 champagne gold
    OrnamentSlot { x: 244.0, y: 210.0, diameter: 44.0, rim_hex: 0x6ea4d8 }, // #6 winter ice
];

#[derive(Clone, Copy)]
struct TreePaintState {
    scale: f32,
    clock: f32,
    wave_playing: bool,
    music_playing: bool,
    ornament_count: usize,
    hover: Option<TreeHover>,
}

struct BoughSpec {
    top_y: f32,
    bot_y: f32,
    half_w: f32,
    lobes: usize,
    top_hex: u32,
    bot_hex: u32,
    frost_alpha: f32,
}

struct BoughBounds {
    cx: f32,
    top_y: f32,
    bot_y: f32,
    half_w: f32,
    lobes: usize,
}

pub(crate) fn render_tree_backdrop(
    scale: f32,
    clock: f32,
    wave_playing: bool,
    music_playing: bool,
    ornament_count: usize,
    hover: Option<TreeHover>,
) -> impl IntoElement {
    let state = TreePaintState {
        scale,
        clock,
        wave_playing,
        music_playing,
        ornament_count: ornament_count.min(MAX_ORNAMENTS),
        hover,
    };
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            paint_tree(window, bounds, state);
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

pub(crate) fn render_wave_star(
    scale: f32,
    clock: f32,
    wave_playing: bool,
    hovered: bool,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            paint_star(window, bounds, scale, clock, wave_playing, hovered);
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

fn paint_tree(window: &mut Window, bounds: Bounds<Pixels>, state: TreePaintState) {
    let TreePaintState {
        scale,
        clock,
        wave_playing,
        music_playing,
        ornament_count,
        hover,
    } = state;

    let at = |x: f32, y: f32| bounds.origin + point(px(x * scale), px(y * scale));
    let cx = CENTER_X;

    // 1. Subtle blurred ground shadow beneath the spruce (no harsh geometric plates)
    let shadow_rect = Bounds::new(at(cx - 88.0, 260.0), size(px(176.0 * scale), px(8.0 * scale)));
    window.paint_drop_shadows(
        shadow_rect,
        px(4.0 * scale).into(),
        &[BoxShadow {
            color: hsla(0.0, 0.0, 0.0, 0.52),
            offset: point(px(0.0), px(2.0 * scale)),
            blur_radius: px(16.0 * scale),
            spread_radius: px(2.0 * scale),
            inset: false,
        }],
    );

    // 2. Clean tapered dark wood trunk with vertical shading
    let mut trunk = PathBuilder::fill();
    trunk.move_to(at(cx - 9.0, 240.0));
    trunk.line_to(at(cx + 9.0, 240.0));
    trunk.line_to(at(cx + 12.0, 266.0));
    trunk.line_to(at(cx - 12.0, 266.0));
    trunk.close();
    if let Ok(path) = trunk.build() {
        window.paint_path(
            path,
            linear_gradient(
                90.0,
                linear_color_stop(rgb(0x281911), 0.0),
                linear_color_stop(rgb(0x4b3122), 0.5),
            ),
        );
    }

    // 3. Six symmetrical overlapping evergreen bough tiers (curved drooping branches + cast shadows)
    let boughs = [
        BoughSpec { top_y: 194.0, bot_y: 250.0, half_w: 132.0, lobes: 7, top_hex: 0x0f2d23, bot_hex: 0x1a4837, frost_alpha: 0.16 },
        BoughSpec { top_y: 162.0, bot_y: 218.0, half_w: 112.0, lobes: 7, top_hex: 0x113327, bot_hex: 0x1e523f, frost_alpha: 0.18 },
        BoughSpec { top_y: 130.0, bot_y: 186.0, half_w: 92.0,  lobes: 5, top_hex: 0x133a2c, bot_hex: 0x225d47, frost_alpha: 0.20 },
        BoughSpec { top_y: 100.0, bot_y: 152.0, half_w: 72.0,  lobes: 5, top_hex: 0x164232, bot_hex: 0x26684f, frost_alpha: 0.22 },
        BoughSpec { top_y: 72.0,  bot_y: 118.0, half_w: 52.0,  lobes: 3, top_hex: 0x194a38, bot_hex: 0x2a7357, frost_alpha: 0.24 },
        BoughSpec { top_y: 44.0,  bot_y: 86.0,  half_w: 32.0,  lobes: 3, top_hex: 0x1d533f, bot_hex: 0x308061, frost_alpha: 0.26 },
    ];
    for (ti, bough) in boughs.iter().enumerate() {
        // Soft drop shadow cast onto the lower tier
        if ti > 0 {
            paint_bough_shape(
                window,
                &at,
                BoughBounds {
                    cx,
                    top_y: bough.top_y + 5.0,
                    bot_y: bough.bot_y + 6.0,
                    half_w: bough.half_w * 0.96,
                    lobes: bough.lobes,
                },
                hsla(160.0 / 360.0, 0.55, 0.04, 0.42).into(),
            );
        }
        // Main foliage silhouette with deep emerald gradient
        paint_bough_shape(
            window,
            &at,
            BoughBounds {
                cx,
                top_y: bough.top_y,
                bot_y: bough.bot_y,
                half_w: bough.half_w,
                lobes: bough.lobes,
            },
            linear_gradient(
                180.0,
                linear_color_stop(rgb(bough.top_hex), 0.0),
                linear_color_stop(rgb(bough.bot_hex), 1.0),
            ),
        );
        // Subtle lit inner needle ridge for 3D conical volume
        paint_bough_shape(
            window,
            &at,
            BoughBounds {
                cx,
                top_y: bough.top_y + 2.0,
                bot_y: bough.bot_y - 7.0,
                half_w: bough.half_w * 0.62,
                lobes: bough.lobes.max(3),
            },
            linear_gradient(
                180.0,
                linear_color_stop(hsla(152.0 / 360.0, 0.42, 0.42, 0.20), 0.0),
                linear_color_stop(hsla(152.0 / 360.0, 0.42, 0.30, 0.0), 1.0),
            ),
        );
        // Delicate frosted edge sheen along the two outer bough curves (no cartoon blobs)
        for side in [-1.0_f32, 1.0_f32] {
            let mut frost = PathBuilder::stroke(px(1.25 * scale));
            frost.move_to(at(cx + side * bough.half_w * 0.48, bough.top_y + (bough.bot_y - bough.top_y) * 0.55));
            frost.curve_to(
                at(cx + side * bough.half_w, bough.bot_y - 3.0),
                at(cx + side * bough.half_w * 0.72, bough.bot_y - 9.0),
            );
            if let Ok(path) = frost.build() {
                window.paint_path(path, hsla(205.0 / 360.0, 0.35, 0.90, bough.frost_alpha));
            }
        }
    }

    // 4. Delicate draped garland cords
    for (y_l, y_r, half_w, sag) in [
        (82.0, 92.0, 34.0, 12.0),
        (124.0, 138.0, 66.0, 16.0),
        (174.0, 188.0, 98.0, 20.0),
        (226.0, 236.0, 122.0, 18.0),
    ] {
        let mut cord = PathBuilder::stroke(px(1.1 * scale));
        cord.move_to(at(cx - half_w, y_l));
        cord.curve_to(
            at(cx + half_w, y_r),
            at(cx, (y_l + y_r) * 0.5 + sag),
        );
        if let Ok(path) = cord.build() {
            window.paint_path(path, hsla(42.0 / 360.0, 0.55, 0.65, 0.24));
        }
    }

    // 5. Warm designer fairy lights with real blurred halos via paint_drop_shadows
    let lights: [(f32, f32, f32); 16] = [
        (154.0, 74.0, 42.0),
        (188.0, 78.0, 36.0),
        (126.0, 114.0, 44.0),
        (170.0, 130.0, 38.0),
        (214.0, 116.0, 46.0),
        (100.0, 152.0, 38.0),
        (170.0, 172.0, 44.0),
        (240.0, 154.0, 40.0),
        (78.0,  194.0, 44.0),
        (134.0, 192.0, 34.0),
        (206.0, 192.0, 46.0),
        (262.0, 194.0, 38.0),
        (64.0,  238.0, 42.0),
        (134.0, 240.0, 46.0),
        (206.0, 240.0, 38.0),
        (276.0, 238.0, 44.0),
    ];
    let twinkle_speed = if music_playing { 2.0 } else { 0.9 };
    for (idx, &(lx, ly, hue_deg)) in lights.iter().enumerate() {
        let phase = (clock * twinkle_speed + idx as f32 * 1.37).sin();
        let power = 0.52 + 0.48 * (0.5 + 0.5 * phase);
        let h = hue_deg / 360.0;
        let r = 2.1 * scale;
        let dot = Bounds::new(at(lx, ly) - point(px(r), px(r)), size(px(r * 2.0), px(r * 2.0)));
        window.paint_drop_shadows(
            dot,
            px(r).into(),
            &[BoxShadow {
                color: hsla(h, 0.95, 0.62, 0.48 * power),
                offset: point(px(0.0), px(0.0)),
                blur_radius: px(8.0 * scale),
                spread_radius: px(1.5 * scale),
                inset: false,
            }],
        );
        window.paint_quad(fill(dot, hsla(h, 0.92, 0.80, 0.72 + 0.28 * power)).corner_radii(px(r)));
    }

    // 6. Subtle ornament strings, metallic caps & soft cast shadows on the foliage
    for (idx, slot) in ORNAMENTS.iter().take(ornament_count).enumerate() {
        let r = slot.diameter * 0.5;
        let hovered = hover == Some(TreeHover::Artist(idx));
        let lift = if hovered { -1.5 } else { 0.0 };
        let top_y = slot.y - r + lift;

        // Soft cast shadow behind the bauble so it floats naturally over the pine needles
        let shadow_r = r * 0.92 * scale;
        let shadow_box = Bounds::new(
            at(slot.x, slot.y + 2.0) - point(px(shadow_r), px(shadow_r)),
            size(px(shadow_r * 2.0), px(shadow_r * 2.0)),
        );
        window.paint_drop_shadows(
            shadow_box,
            px(shadow_r).into(),
            &[BoxShadow {
                color: hsla(0.0, 0.0, 0.0, 0.44),
                offset: point(px(0.0), px(3.0 * scale)),
                blur_radius: px(9.0 * scale),
                spread_radius: px(0.0),
                inset: false,
            }],
        );

        // Thin gold hanging thread + brushed metal cap
        let mut thread = PathBuilder::stroke(px(1.0 * scale));
        thread.move_to(at(slot.x, top_y - 8.5));
        thread.line_to(at(slot.x, top_y - 3.0));
        if let Ok(path) = thread.build() {
            window.paint_path(path, hsla(44.0 / 360.0, 0.65, 0.72, 0.65));
        }
        let cap = Bounds::new(
            at(slot.x - 4.0, top_y - 3.5),
            size(px(8.0 * scale), px(4.2 * scale)),
        );
        window.paint_quad(
            fill(
                cap,
                linear_gradient(
                    90.0,
                    linear_color_stop(rgb(0xa87e2c), 0.0),
                    linear_color_stop(rgb(0xf5d67b), 0.55),
                ),
            )
            .corner_radii(px(1.5 * scale)),
        );
    }

    // 7. Gentle ambient warm aura behind the star topper (true Gaussian blur, no concentric rings)
    let aura_r = 14.0 * scale;
    let aura_rect = Bounds::new(
        at(STAR_CENTER.0, STAR_CENTER.1) - point(px(aura_r), px(aura_r)),
        size(px(aura_r * 2.0), px(aura_r * 2.0)),
    );
    let aura_alpha = if wave_playing {
        0.44 + 0.14 * (clock * 2.6).sin()
    } else if hover == Some(TreeHover::Star) {
        0.48
    } else {
        0.26
    };
    window.paint_drop_shadows(
        aura_rect,
        px(aura_r).into(),
        &[BoxShadow {
            color: hsla(43.0 / 360.0, 0.95, 0.56, aura_alpha),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(28.0 * scale),
            spread_radius: px(4.0 * scale),
            inset: false,
        }],
    );
}

fn paint_bough_shape(
    window: &mut Window,
    at: &impl Fn(f32, f32) -> gpui::Point<Pixels>,
    b: BoughBounds,
    fill_bg: gpui::Background,
) {
    let BoughBounds {
        cx,
        top_y,
        bot_y,
        half_w,
        lobes,
    } = b;
    let mut path = PathBuilder::fill();
    // Graceful concave pine slope down the right edge
    path.move_to(at(cx, top_y));
    path.curve_to(
        at(cx + half_w, bot_y - 3.0),
        at(cx + half_w * 0.42, top_y + (bot_y - top_y) * 0.68),
    );
    // Scalloped drooping branch tips from right to left
    let count = lobes.max(3);
    let step = (half_w * 2.0) / count as f32;
    for i in 0..count {
        let rx = cx + half_w - i as f32 * step;
        let lx = rx - step;
        let mid_x = (rx + lx) * 0.5;
        let dist_norm = ((mid_x - cx).abs() / half_w.max(1.0)).clamp(0.0, 1.0);
        // Center dips slightly lower than outer tips for natural spruce droop
        let sag = 6.0 * (1.0 - 0.35 * dist_norm);
        let tip_y = bot_y - 3.0 * dist_norm;
        path.curve_to(at(lx, tip_y), at(mid_x, bot_y + sag));
    }
    // Symmetrical concave pine slope back up the left edge
    path.curve_to(
        at(cx, top_y),
        at(cx - half_w * 0.42, top_y + (bot_y - top_y) * 0.68),
    );
    path.close();
    if let Ok(built) = path.build() {
        window.paint_path(built, fill_bg);
    }
}

/// Faceted metallic 5-point star (alternating lit & shaded facets, zero flat clipart look).
fn paint_star(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    scale: f32,
    clock: f32,
    wave_playing: bool,
    hovered: bool,
) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    let cx = f32::from(bounds.origin.x) + w * 0.5;
    let cy = f32::from(bounds.origin.y) + h * 0.5;
    let pulse = if wave_playing {
        1.0 + 0.045 * (clock * 3.0).sin()
    } else if hovered {
        1.06
    } else {
        1.0
    };
    let outer_r = (w.min(h) * 0.47) * pulse;
    let inner_r = outer_r * 0.42;

    let mut verts = [(0.0_f32, 0.0_f32); 10];
    for (i, slot) in verts.iter_mut().enumerate() {
        let angle = -FRAC_PI_2 + i as f32 * (TAU / 10.0);
        let r = if i % 2 == 0 { outer_r } else { inner_r };
        *slot = (cx + angle.cos() * r, cy + angle.sin() * r);
    }

    let lit: Hsla = if wave_playing || hovered {
        rgb(0xffe57f).into()
    } else {
        rgb(0xf4cf65).into()
    };
    let shade: Hsla = if wave_playing || hovered {
        rgb(0xd49520).into()
    } else {
        rgb(0xb87e1b).into()
    };

    for i in 0..10 {
        let (x1, y1) = verts[i];
        let (x2, y2) = verts[(i + 1) % 10];
        let mut facet = PathBuilder::fill();
        facet.move_to(point(px(cx), px(cy)));
        facet.line_to(point(px(x1), px(y1)));
        facet.line_to(point(px(x2), px(y2)));
        facet.close();
        if let Ok(path) = facet.build() {
            window.paint_path(path, if i % 2 == 0 { lit } else { shade });
        }
    }

    // Subtle crisp metallic core backing behind the Wave glyph
    let core_r = 10.5 * scale * pulse;
    let core = Bounds::new(
        point(px(cx - core_r), px(cy - core_r)),
        size(px(core_r * 2.0), px(core_r * 2.0)),
    );
    window.paint_quad(fill(core, hsla(42.0 / 360.0, 0.92, 0.56, 0.72)).corner_radii(px(core_r)));
}

pub(crate) fn artist_initials(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().filter(|w| !w.is_empty()).collect();
    match words.as_slice() {
        [] => "♪".to_string(),
        [single] => single.chars().take(2).collect::<String>().to_uppercase(),
        [first, second, ..] => {
            let mut out = String::new();
            if let Some(c) = first.chars().next() {
                out.push(c);
            }
            if let Some(c) = second.chars().next() {
                out.push(c);
            }
            out.to_uppercase()
        }
    }
}

pub(crate) fn format_artist_badge(plays: u32, from_history: bool) -> String {
    if plays == 0 {
        return "В любимых исполнителях".to_string();
    }
    let word = if from_history {
        ru_plural(plays, "прослушивание", "прослушивания", "прослушиваний")
    } else {
        ru_plural(plays, "любимый трек", "любимых трека", "любимых треков")
    };
    format!("{plays} {word}")
}

fn ru_plural(n: u32, one: &'static str, few: &'static str, many: &'static str) -> &'static str {
    let mod100 = n % 100;
    let mod10 = n % 10;
    if (11..=14).contains(&mod100) {
        many
    } else if mod10 == 1 {
        one
    } else if (2..=4).contains(&mod10) {
        few
    } else {
        many
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ornaments_form_symmetrical_non_overlapping_pyramid() {
        for (i, a) in ORNAMENTS.iter().enumerate() {
            let ra = a.diameter * 0.5;
            assert!(a.x - ra >= 20.0 && a.x + ra <= CANVAS_W - 20.0, "slot {i} x out of bounds");
            assert!(a.y - ra >= 64.0 && a.y + ra <= CANVAS_H - 30.0, "slot {i} y out of bounds");

            let ds = ((a.x - STAR_CENTER.0).powi(2) + (a.y - STAR_CENTER.1).powi(2)).sqrt();
            assert!(
                ds >= ra + STAR_SIZE * 0.5 + 12.0,
                "slot {i} too close to star (dist={ds})"
            );

            for (j, b) in ORNAMENTS.iter().enumerate().skip(i + 1) {
                let rb = b.diameter * 0.5;
                let d = ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt();
                assert!(
                    d >= ra + rb + 16.0,
                    "slots {i} and {j} too close (dist={d}, min={})",
                    ra + rb + 16.0
                );
            }
        }
        // Horizontal symmetry around CENTER_X
        assert!((ORNAMENTS[0].x - CENTER_X).abs() < 0.01);
        assert!(((ORNAMENTS[1].x + ORNAMENTS[2].x) * 0.5 - CENTER_X).abs() < 0.01);
        assert!((ORNAMENTS[4].x - CENTER_X).abs() < 0.01);
        assert!(((ORNAMENTS[3].x + ORNAMENTS[5].x) * 0.5 - CENTER_X).abs() < 0.01);
    }

    #[test]
    fn artist_badge_uses_correct_russian_plurals() {
        assert_eq!(format_artist_badge(1, true), "1 прослушивание");
        assert_eq!(format_artist_badge(2, true), "2 прослушивания");
        assert_eq!(format_artist_badge(5, true), "5 прослушиваний");
        assert_eq!(format_artist_badge(11, true), "11 прослушиваний");
        assert_eq!(format_artist_badge(21, true), "21 прослушивание");
        assert_eq!(format_artist_badge(3, false), "3 любимых трека");
        assert_eq!(format_artist_badge(0, false), "В любимых исполнителях");
    }

    #[test]
    fn artist_initials_handle_unicode_and_multiword_names() {
        assert_eq!(artist_initials("ЛСП"), "ЛС");
        assert_eq!(artist_initials("Три дня дождя"), "ТД");
        assert_eq!(artist_initials("VIOLENT VIRA"), "VV");
        assert_eq!(artist_initials("   "), "♪");
    }
}
