//! Festive interactive New Year tree for the Home page:
//! a playful hand-crafted GPUI vector spruce with "My Wave" on the star
//! and the user's most-listened artists hanging as glossy glass baubles.
use crate::theme;
use gpui::{
    Bounds, BoxShadow, Hsla, PathBuilder, Pixels, Window, canvas, fill, hsla, point, prelude::*,
    px, rgb, size,
};
use std::f32::consts::{FRAC_PI_2, TAU};

pub(crate) const CANVAS_W: f32 = 310.0;
pub(crate) const CANVAS_H: f32 = 404.0;
pub(crate) const MAX_ORNAMENTS: usize = 8;

pub(crate) const STAR_CENTER: (f32, f32) = (162.0, 48.0);
pub(crate) const STAR_SIZE: f32 = 66.0;
const FACE_CENTER: (f32, f32) = (156.0, 114.0);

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

/// 8 carefully spaced bauble positions inside the tree canopy, ranked #1 (top) -> #8 (bottom).
pub(crate) const ORNAMENTS: [OrnamentSlot; MAX_ORNAMENTS] = [
    OrnamentSlot { x: 155.0, y: 168.0, diameter: 54.0, rim_hex: 0xffd24c }, // #1 gold favorite
    OrnamentSlot { x: 102.0, y: 214.0, diameter: 48.0, rim_hex: 0xff5a6e }, // #2 crimson
    OrnamentSlot { x: 208.0, y: 218.0, diameter: 48.0, rim_hex: 0x45e0c8 }, // #3 mint
    OrnamentSlot { x: 76.0,  y: 274.0, diameter: 46.0, rim_hex: 0xb37dff }, // #4 violet
    OrnamentSlot { x: 154.0, y: 266.0, diameter: 48.0, rim_hex: 0xff9b3d }, // #5 amber
    OrnamentSlot { x: 232.0, y: 276.0, diameter: 46.0, rim_hex: 0x55b8ff }, // #6 sky
    OrnamentSlot { x: 110.0, y: 326.0, diameter: 44.0, rim_hex: 0xff72b6 }, // #7 berry pink
    OrnamentSlot { x: 202.0, y: 328.0, diameter: 44.0, rim_hex: 0x7ce868 }, // #8 festive lime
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

struct GiftSpec {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    box_hex: u32,
    ribbon_hex: u32,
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
    let oval = |x: f32, y: f32, w: f32, h: f32, color: Hsla| {
        let rw = w * scale;
        let rh = h * scale;
        let origin = at(x, y) - point(px(rw * 0.5), px(rh * 0.5));
        fill(Bounds::new(origin, size(px(rw), px(rh))), color)
            .corner_radii(px(rw.min(rh) * 0.5))
    };

    // 1. Warm radial glow behind the star topper (pulses gently when My Wave plays)
    let star_pulse = if wave_playing {
        0.78 + 0.22 * (clock * 2.8).sin()
    } else if hover == Some(TreeHover::Star) {
        0.85
    } else {
        0.48
    };
    window.paint_quad(oval(
        STAR_CENTER.0,
        STAR_CENTER.1,
        118.0,
        118.0,
        hsla(44.0 / 360.0, 0.96, 0.58, 0.14 * star_pulse),
    ));
    window.paint_quad(oval(
        STAR_CENTER.0,
        STAR_CENTER.1,
        74.0,
        74.0,
        hsla(42.0 / 360.0, 0.98, 0.66, 0.20 * star_pulse),
    ));

    // 2. Soft snowy ground mound under the tree
    window.paint_quad(oval(155.0, 384.0, 248.0, 34.0, hsla(212.0 / 360.0, 0.35, 0.84, 0.16)));
    window.paint_quad(oval(155.0, 389.0, 210.0, 22.0, hsla(210.0 / 360.0, 0.42, 0.93, 0.20)));

    // 3. Slightly crooked trunk & cheerful festive pot
    let mut trunk = PathBuilder::fill();
    trunk.move_to(at(144.0, 336.0));
    trunk.line_to(at(166.0, 336.0));
    trunk.line_to(at(169.0, 366.0));
    trunk.line_to(at(142.0, 366.0));
    trunk.close();
    if let Ok(path) = trunk.build() {
        window.paint_path(path, rgb(0x6b3e26));
    }

    let mut pot = PathBuilder::fill();
    pot.move_to(at(127.0, 361.0));
    pot.line_to(at(184.0, 361.0));
    pot.line_to(at(176.0, 392.0));
    pot.line_to(at(135.0, 392.0));
    pot.close();
    if let Ok(path) = pot.build() {
        window.paint_path(path, rgb(0xc93545));
    }
    window.paint_quad(oval(155.5, 362.0, 62.0, 10.0, rgb(0xe44658).into()));
    window.paint_quad(oval(155.5, 376.0, 44.0, 4.0, hsla(45.0 / 360.0, 0.95, 0.66, 0.85)));

    // 4. Four playful asymmetric evergreen tiers (drawn bottom -> top)
    // Tier 4 (bottom, wide & fluffy)
    paint_tier(
        window,
        &at,
        &[
            (155.0, 250.0),
            (276.0, 344.0),
            (236.0, 353.0),
            (196.0, 343.0),
            (155.0, 355.0),
            (114.0, 343.0),
            (74.0, 353.0),
            (32.0, 342.0),
        ],
        (rgb(0x134733).into(), rgb(0x1c6648).into()),
        &[(40.0, 338.0, 26.0), (268.0, 340.0, 26.0)],
        &oval,
    );
    // Tier 3
    paint_tier(
        window,
        &at,
        &[
            (155.0, 186.0),
            (260.0, 286.0),
            (224.0, 294.0),
            (188.0, 284.0),
            (155.0, 294.0),
            (122.0, 284.0),
            (86.0, 294.0),
            (48.0, 285.0),
        ],
        (rgb(0x18553d).into(), rgb(0x237855).into()),
        &[(55.0, 281.0, 23.0), (253.0, 282.0, 23.0)],
        &oval,
    );
    // Tier 2
    paint_tier(
        window,
        &at,
        &[
            (156.0, 128.0),
            (238.0, 224.0),
            (208.0, 231.0),
            (180.0, 222.0),
            (155.0, 231.0),
            (130.0, 222.0),
            (102.0, 231.0),
            (72.0, 223.0),
        ],
        (rgb(0x1d6447).into(), rgb(0x2a8c62).into()),
        &[(78.0, 219.0, 20.0), (232.0, 220.0, 20.0)],
        &oval,
    );
    // Tier 1 (top, slightly bent to the right under the heavy My Wave star!)
    let mut crown_shadow = PathBuilder::fill();
    crown_shadow.move_to(at(162.0, 62.0));
    crown_shadow.curve_to(at(214.0, 162.0), at(182.0, 102.0));
    crown_shadow.line_to(at(186.0, 168.0));
    crown_shadow.line_to(at(156.0, 160.0));
    crown_shadow.line_to(at(124.0, 168.0));
    crown_shadow.line_to(at(98.0, 160.0));
    crown_shadow.curve_to(at(162.0, 62.0), at(128.0, 100.0));
    crown_shadow.close();
    if let Ok(path) = crown_shadow.build() {
        window.paint_path(path, rgb(0x227452));
    }
    let mut crown_light = PathBuilder::fill();
    crown_light.move_to(at(162.0, 64.0));
    crown_light.curve_to(at(206.0, 152.0), at(180.0, 102.0));
    crown_light.line_to(at(178.0, 157.0));
    crown_light.line_to(at(155.0, 150.0));
    crown_light.line_to(at(130.0, 157.0));
    crown_light.line_to(at(104.0, 151.0));
    crown_light.curve_to(at(162.0, 64.0), at(132.0, 100.0));
    crown_light.close();
    if let Ok(path) = crown_light.build() {
        window.paint_path(path, rgb(0x319d6e));
    }
    window.paint_quad(oval(104.0, 156.0, 18.0, 7.0, hsla(208.0 / 360.0, 0.35, 0.94, 0.85)));
    window.paint_quad(oval(206.0, 157.0, 18.0, 7.0, hsla(208.0 / 360.0, 0.35, 0.94, 0.85)));

    // 5. Looping gold tinsel ribbons draped across tiers
    for (p0, ctrl, p1) in [
        ((106.0, 146.0), (158.0, 168.0), (206.0, 148.0)),
        ((78.0, 204.0), (156.0, 232.0), (232.0, 206.0)),
        ((52.0, 270.0), (156.0, 304.0), (256.0, 272.0)),
    ] {
        let mut tinsel = PathBuilder::stroke(px(2.4 * scale));
        tinsel.move_to(at(p0.0, p0.1));
        tinsel.curve_to(at(p1.0, p1.1), at(ctrl.0, ctrl.1));
        if let Ok(path) = tinsel.build() {
            window.paint_path(path, hsla(45.0 / 360.0, 0.85, 0.65, 0.36));
        }
    }

    // 6. Twinkling micro-lights scattered on the foliage
    let fairy_lights: [(f32, f32, f32); 14] = [
        (134.0, 96.0, 46.0),
        (178.0, 99.0, 348.0),
        (120.0, 148.0, 174.0),
        (190.0, 146.0, 42.0),
        (148.0, 198.0, 272.0),
        (82.0, 196.0, 44.0),
        (228.0, 198.0, 352.0),
        (132.0, 240.0, 196.0),
        (184.0, 244.0, 48.0),
        (60.0, 254.0, 128.0),
        (248.0, 256.0, 326.0),
        (62.0, 322.0, 45.0),
        (156.0, 336.0, 352.0),
        (246.0, 322.0, 184.0),
    ];
    for (idx, (lx, ly, hue_deg)) in fairy_lights.iter().enumerate() {
        let speed = if music_playing { 2.4 } else { 1.1 };
        let twinkle = 0.45 + 0.55 * (clock * speed + idx as f32 * 1.17).sin().abs();
        let h = hue_deg / 360.0;
        window.paint_quad(oval(*lx, *ly, 11.0, 11.0, hsla(h, 0.95, 0.62, 0.22 * twinkle)));
        window.paint_quad(oval(*lx, *ly, 4.4, 4.4, hsla(h, 0.96, 0.72, 0.68 + 0.30 * twinkle)));
    }

    // 7. Playful expressive face on the upper crown (glances toward hovered ornament/star!)
    let (look_x, look_y) = match hover {
        Some(TreeHover::Star) => (0.6, -2.0),
        Some(TreeHover::Artist(i)) => ORNAMENTS.get(i).map_or((0.0, 0.0), |slot| {
            let dx = (slot.x - FACE_CENTER.0).clamp(-80.0, 80.0) / 80.0;
            let dy = (slot.y - FACE_CENTER.1).clamp(-80.0, 80.0) / 80.0;
            (dx * 1.8, dy * 1.4)
        }),
        None => (0.0, 0.0),
    };
    let happy_squint = wave_playing || hover == Some(TreeHover::Star);
    // Rosy cheeks
    window.paint_quad(oval(FACE_CENTER.0 - 16.0, FACE_CENTER.1 + 5.5, 8.0, 4.6, hsla(352.0 / 360.0, 0.85, 0.68, 0.55)));
    window.paint_quad(oval(FACE_CENTER.0 + 16.0, FACE_CENTER.1 + 5.5, 8.0, 4.6, hsla(352.0 / 360.0, 0.85, 0.68, 0.55)));
    // Eyes
    for side in [-1.0_f32, 1.0_f32] {
        let ex = FACE_CENTER.0 + side * 10.0;
        let ey = FACE_CENTER.1;
        if happy_squint {
            let mut arc = PathBuilder::stroke(px(2.1 * scale));
            arc.move_to(at(ex - 4.0, ey + 1.0));
            arc.curve_to(at(ex + 4.0, ey + 1.0), at(ex, ey - 4.2));
            if let Ok(path) = arc.build() {
                window.paint_path(path, rgb(0x13261d));
            }
        } else {
            window.paint_quad(oval(ex, ey, 6.2, 6.8, rgb(0x13261d).into()));
            window.paint_quad(oval(ex + look_x - 1.1, ey + look_y - 1.3, 2.2, 2.2, rgb(0xffffff).into()));
        }
    }
    // Cheeky little grin
    let mut smile = PathBuilder::stroke(px(1.9 * scale));
    let smile_dip = if happy_squint { 10.0 } else { 7.6 };
    smile.move_to(at(FACE_CENTER.0 - 5.5, FACE_CENTER.1 + 5.0));
    smile.curve_to(
        at(FACE_CENTER.0 + 6.0, FACE_CENTER.1 + 4.6),
        at(FACE_CENTER.0 + 0.5, FACE_CENTER.1 + smile_dip),
    );
    if let Ok(path) = smile.build() {
        window.paint_path(path, rgb(0x13261d));
    }

    // 8. Wrapped gift boxes peeking out under the lower branches
    for gift in [
        GiftSpec { x: 76.0, y: 360.0, w: 34.0, h: 26.0, box_hex: 0x3b82f6, ribbon_hex: 0xffd24c },
        GiftSpec { x: 200.0, y: 362.0, w: 36.0, h: 24.0, box_hex: 0x9333ea, ribbon_hex: 0xff72b6 },
        GiftSpec { x: 114.0, y: 372.0, w: 26.0, h: 19.0, box_hex: 0x10b981, ribbon_hex: 0xfff1a8 },
    ] {
        paint_gift(window, &at, &gift, scale);
    }

    // 9. Strings & golden ornament caps sitting right on top of every bauble
    for (idx, slot) in ORNAMENTS.iter().take(ornament_count).enumerate() {
        let r = slot.diameter * 0.5;
        let top_y = slot.y - r;
        let hovered = hover == Some(TreeHover::Artist(idx));
        let lift = if hovered { -2.0 } else { 0.0 };
        let mut hook = PathBuilder::stroke(px(1.35 * scale));
        hook.move_to(at(slot.x, top_y - 11.0));
        hook.line_to(at(slot.x, top_y - 3.5 + lift));
        if let Ok(path) = hook.build() {
            window.paint_path(path, hsla(44.0 / 360.0, 0.85, 0.72, 0.78));
        }
        window.paint_quad(oval(
            slot.x,
            top_y - 2.0 + lift,
            10.5,
            5.5,
            rgb(0xe8b842).into(),
        ));
        window.paint_quad(oval(
            slot.x - 1.5,
            top_y - 2.6 + lift,
            4.2,
            2.0,
            rgb(0xfff0aa).into(),
        ));
    }
}

fn paint_tier(
    window: &mut Window,
    at: &impl Fn(f32, f32) -> gpui::Point<Pixels>,
    pts: &[(f32, f32)],
    colors: (Hsla, Hsla),
    snow_caps: &[(f32, f32, f32)],
    oval: &impl Fn(f32, f32, f32, f32, Hsla) -> gpui::PaintQuad,
) {
    let (shadow_color, light_color) = colors;
    if pts.len() < 3 {
        return;
    }
    let mut back = PathBuilder::fill();
    back.move_to(at(pts[0].0, pts[0].1));
    for &(x, y) in &pts[1..] {
        back.line_to(at(x, y));
    }
    back.close();
    if let Ok(path) = back.build() {
        window.paint_path(path, shadow_color);
    }

    let mut front = PathBuilder::fill();
    front.move_to(at(pts[0].0, pts[0].1 + 2.0));
    for &(x, y) in &pts[1..] {
        front.line_to(at(pts[0].0 + (x - pts[0].0) * 0.94, y - 6.0));
    }
    front.close();
    if let Ok(path) = front.build() {
        window.paint_path(path, light_color);
    }

    for &(sx, sy, sw) in snow_caps {
        window.paint_quad(oval(
            sx,
            sy,
            sw,
            7.5,
            hsla(208.0 / 360.0, 0.35, 0.94, 0.82),
        ));
    }
}

fn paint_gift(
    window: &mut Window,
    at: &impl Fn(f32, f32) -> gpui::Point<Pixels>,
    gift: &GiftSpec,
    scale: f32,
) {
    let &GiftSpec { x, y, w, h, box_hex, ribbon_hex } = gift;
    let rect = Bounds::new(at(x, y), size(px(w * scale), px(h * scale)));
    window.paint_quad(fill(rect, rgb(box_hex)).corner_radii(px(3.5 * scale)));
    // Vertical ribbon
    let v_rib = Bounds::new(
        at(x + w * 0.5 - 2.2, y),
        size(px(4.4 * scale), px(h * scale)),
    );
    window.paint_quad(fill(v_rib, rgb(ribbon_hex)));
    // Horizontal ribbon
    let h_rib = Bounds::new(
        at(x, y + h * 0.42),
        size(px(w * scale), px(3.8 * scale)),
    );
    window.paint_quad(fill(h_rib, rgb(ribbon_hex)));
    // Little bow loops on top
    for side in [-1.0_f32, 1.0_f32] {
        let bx = x + w * 0.5 + side * 4.5;
        let by = y - 2.0;
        let bow = Bounds::new(
            at(bx - 4.0, by - 3.0),
            size(px(8.0 * scale), px(6.0 * scale)),
        );
        window.paint_quad(fill(bow, rgb(ribbon_hex)).corner_radii(px(3.0 * scale)));
    }
}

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
        1.0 + 0.055 * (clock * 3.2).sin()
    } else if hovered {
        1.07
    } else {
        1.0
    };
    let outer_r = (w.min(h) * 0.46) * pulse;
    let inner_r = outer_r * 0.48;

    let glow_r = outer_r * 0.72;
    let glow_rect = Bounds::new(
        point(px(cx - glow_r), px(cy - glow_r)),
        size(px(glow_r * 2.0), px(glow_r * 2.0)),
    );
    let glow_alpha = if wave_playing {
        0.58
    } else if hovered {
        0.48
    } else {
        0.30
    };
    window.paint_drop_shadows(
        glow_rect,
        px(glow_r).into(),
        &[BoxShadow {
            color: hsla(44.0 / 360.0, 0.98, 0.58, glow_alpha),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(16.0 * scale),
            spread_radius: px(3.0 * scale),
            inset: false,
        }],
    );

    let mut star = PathBuilder::fill();
    for i in 0..10 {
        let angle = -FRAC_PI_2 + i as f32 * (TAU / 10.0);
        let r = if i % 2 == 0 { outer_r } else { inner_r };
        let pt = point(px(cx + angle.cos() * r), px(cy + angle.sin() * r));
        if i == 0 {
            star.move_to(pt);
        } else {
            star.line_to(pt);
        }
    }
    star.close();
    if let Ok(path) = star.build() {
        let base = if wave_playing {
            theme::accent_gold()
        } else if hovered {
            rgb(0xffdd57).into()
        } else {
            rgb(0xf5bf2e).into()
        };
        window.paint_path(path, base);
    }

    // Inner bright highlight star
    let mut inner_star = PathBuilder::fill();
    for i in 0..10 {
        let angle = -FRAC_PI_2 + i as f32 * (TAU / 10.0);
        let r = (if i % 2 == 0 { outer_r } else { inner_r }) * 0.72;
        let pt = point(
            px(cx + angle.cos() * r),
            px(cy - 1.0 * scale + angle.sin() * r),
        );
        if i == 0 {
            inner_star.move_to(pt);
        } else {
            inner_star.line_to(pt);
        }
    }
    inner_star.close();
    if let Ok(path) = inner_star.build() {
        window.paint_path(path, hsla(48.0 / 360.0, 0.98, 0.74, 0.55));
    }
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
    fn ornaments_fit_inside_canvas_without_overlapping_each_other_star_or_face() {
        for (i, a) in ORNAMENTS.iter().enumerate() {
            let ra = a.diameter * 0.5;
            assert!(a.x - ra >= 20.0 && a.x + ra <= CANVAS_W - 20.0, "slot {i} x out of bounds");
            assert!(a.y - ra >= 120.0 && a.y + ra <= CANVAS_H - 40.0, "slot {i} y out of bounds");

            // Clear of the face on the top tier
            let df = ((a.x - FACE_CENTER.0).powi(2) + (a.y - FACE_CENTER.1).powi(2)).sqrt();
            assert!(df >= ra + 16.0, "slot {i} overlaps tree face (dist={df})");

            // Clear of the wave star on top
            let ds = ((a.x - STAR_CENTER.0).powi(2) + (a.y - STAR_CENTER.1).powi(2)).sqrt();
            assert!(ds >= ra + STAR_SIZE * 0.5 + 10.0, "slot {i} overlaps wave star (dist={ds})");

            // Clear of every other ornament with visible breathing room
            for (j, b) in ORNAMENTS.iter().enumerate().skip(i + 1) {
                let rb = b.diameter * 0.5;
                let d = ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt();
                assert!(
                    d >= ra + rb + 10.0,
                    "slots {i} and {j} overlap or touch (dist={d}, min={})",
                    ra + rb + 10.0
                );
            }
        }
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
