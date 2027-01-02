//! Vector QR code matrix widget rendered via Makepad `DrawQuad` cells (zero bitmap dependencies).

use crate::theme::RADIUS_CARD;
use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    set_type_default() do #(DrawQrCell::script_shader(vm)){
        ..mod.draw.DrawQuad
        color: #x08080a
        radius: 0.0
        pixel: fn() {
            if self.radius > 0.01 {
                let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                sdf.box(0.0, 0.0, self.rect_size.x, self.rect_size.y, self.radius)
                sdf.fill(self.color)
                return sdf.result
            }
            return vec4(self.color.rgb * self.color.a, self.color.a)
        }
    }

    mod.widgets.QrCodeViewBase = #(QrCodeView::register_widget(vm))
    mod.widgets.QrCodeView = set_type_default() do mod.widgets.QrCodeViewBase{
        width: 220
        height: 220
        card_radius: 7.0
        quiet_modules: 4
        card_color: #xffffffff
        module_color: #x08080aff
    }
}

#[derive(Script, ScriptHook)]
#[repr(C)]
pub struct DrawQrCell {
    #[deref]
    draw_super: DrawQuad,
    #[live]
    pub color: Vec4f,
    #[live]
    pub radius: f32,
}

#[derive(Script, ScriptHook, Widget)]
pub struct QrCodeView {
    #[uid]
    uid: WidgetUid,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[redraw]
    #[live]
    draw_cell: DrawQrCell,
    #[live]
    pub payload: String,
    #[live]
    pub card_radius: f32,
    #[live]
    pub quiet_modules: usize,
    #[live]
    pub card_color: Vec4f,
    #[live]
    pub module_color: Vec4f,
    #[rust]
    area: Area,
    #[rust]
    cached_payload: String,
    #[rust]
    cached_matrix: Option<(usize, Vec<bool>)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QrDrawGeometry {
    pub card_rect: Rect,
    pub origin_x: f64,
    pub origin_y: f64,
    pub cell_size: f64,
}

/// Compute centered white card bounds and crisp integer-aligned QR module grid geometry.
pub fn qr_layout(rect: Rect, side: usize, quiet_modules: usize) -> Option<QrDrawGeometry> {
    if !rect.pos.x.is_finite()
        || !rect.pos.y.is_finite()
        || !rect.size.x.is_finite()
        || !rect.size.y.is_finite()
        || rect.size.x <= 0.0
        || rect.size.y <= 0.0
        || side == 0
    {
        return None;
    }
    let card_side = rect.size.x.min(rect.size.y);
    let card_rect = Rect {
        pos: dvec2(
            rect.pos.x + (rect.size.x - card_side) * 0.5,
            rect.pos.y + (rect.size.y - card_side) * 0.5,
        ),
        size: dvec2(card_side, card_side),
    };
    let quiet = quiet_modules.max(2) as f64;
    let total_modules = side as f64 + quiet * 2.0;
    let raw_cell = card_side / total_modules;
    let cell_size = if raw_cell >= 1.0 {
        raw_cell.floor()
    } else {
        raw_cell
    };
    let matrix_px = cell_size * side as f64;
    let pad = (card_side - matrix_px) * 0.5;
    let (origin_x, origin_y) = if raw_cell >= 1.0 {
        (
            (card_rect.pos.x + pad).floor(),
            (card_rect.pos.y + pad).floor(),
        )
    } else {
        (card_rect.pos.x + pad, card_rect.pos.y + pad)
    };
    Some(QrDrawGeometry {
        card_rect,
        origin_x,
        origin_y,
        cell_size,
    })
}

fn has_valid_matrix(side: usize, modules: &[bool]) -> bool {
    side > 0
        && side
            .checked_mul(side)
            .is_some_and(|total| modules.len() >= total)
}

/// Merge contiguous dark modules on each row into `(y, start_x, len)` runs to minimize draw calls
/// and prevent hairline seams between adjacent cells.
pub fn merge_row_runs(side: usize, modules: &[bool]) -> Vec<(usize, usize, usize)> {
    if !has_valid_matrix(side, modules) {
        return Vec::new();
    }
    let mut runs = Vec::new();
    for y in 0..side {
        let row = y * side;
        let mut x = 0;
        while x < side {
            if !modules[row + x] {
                x += 1;
                continue;
            }
            let start_x = x;
            while x < side && modules[row + x] {
                x += 1;
            }
            runs.push((y, start_x, x - start_x));
        }
    }
    runs
}

impl QrCodeView {
    pub fn set_payload(&mut self, cx: &mut Cx, payload: impl Into<String>) {
        let next = payload.into();
        if self.payload == next && (next.trim().is_empty() || self.cached_matrix.is_some()) {
            return;
        }
        self.payload = next;
        self.sync_matrix_cache();
        self.area.redraw(cx);
    }

    pub fn set_matrix(&mut self, cx: &mut Cx, side: usize, modules: Vec<bool>) {
        self.payload.clear();
        self.cached_payload.clear();
        if has_valid_matrix(side, &modules) {
            self.cached_matrix = Some((side, modules));
        } else {
            self.cached_matrix = None;
        }
        self.area.redraw(cx);
    }

    pub fn clear(&mut self, cx: &mut Cx) {
        self.payload.clear();
        self.cached_payload.clear();
        self.cached_matrix = None;
        self.area.redraw(cx);
    }

    fn sync_matrix_cache(&mut self) {
        if self.payload == self.cached_payload {
            return;
        }
        let trimmed = self.payload.trim();
        self.cached_matrix = if trimmed.is_empty() {
            None
        } else {
            noctune_api::auth::encode_qr_matrix(trimmed)
        };
        self.cached_payload.clone_from(&self.payload);
    }
}

impl QrCodeViewRef {
    pub fn set_payload(&self, cx: &mut Cx, payload: impl Into<String>) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set_payload(cx, payload);
        }
    }

    pub fn set_matrix(&self, cx: &mut Cx, side: usize, modules: Vec<bool>) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set_matrix(cx, side, modules);
        }
    }

    pub fn clear(&self, cx: &mut Cx) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.clear(cx);
        }
    }
}

impl Widget for QrCodeView {
    fn handle_event(&mut self, _cx: &mut Cx, _event: &Event, _scope: &mut Scope) {}

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        self.sync_matrix_cache();

        cx.begin_turtle(walk, self.layout);
        let rect = cx.turtle().rect();
        if rect.pos.x.is_finite()
            && rect.pos.y.is_finite()
            && rect.size.x.is_finite()
            && rect.size.y.is_finite()
            && rect.size.x > 0.0
            && rect.size.y > 0.0
        {
            let card_side = rect.size.x.min(rect.size.y);
            let card_rect = Rect {
                pos: dvec2(
                    rect.pos.x + (rect.size.x - card_side) * 0.5,
                    rect.pos.y + (rect.size.y - card_side) * 0.5,
                ),
                size: dvec2(card_side, card_side),
            };
            let card_col = if self.card_color.w > 0.01 {
                self.card_color
            } else {
                Vec4f {
                    x: 1.0,
                    y: 1.0,
                    z: 1.0,
                    w: 1.0,
                }
            };
            let module_col = if self.module_color.w > 0.01 {
                self.module_color
            } else {
                Vec4f {
                    x: 0.031,
                    y: 0.031,
                    z: 0.039,
                    w: 1.0,
                }
            };
            let radius = if self.card_radius > 0.0 {
                self.card_radius
            } else {
                RADIUS_CARD as f32
            };

            self.draw_cell.color = card_col;
            self.draw_cell.radius = radius;
            self.draw_cell.draw_abs(cx, card_rect);

            if let Some((side, ref modules)) = self.cached_matrix
                && let Some(geom) = qr_layout(rect, side, self.quiet_modules)
            {
                self.draw_cell.color = module_col;
                self.draw_cell.radius = 0.0;
                for (y, start_x, run_len) in merge_row_runs(side, modules) {
                    self.draw_cell.draw_abs(
                        cx,
                        Rect {
                            pos: dvec2(
                                geom.origin_x + start_x as f64 * geom.cell_size,
                                geom.origin_y + y as f64 * geom.cell_size,
                            ),
                            size: dvec2(run_len as f64 * geom.cell_size, geom.cell_size),
                        },
                    );
                }
            }
        }
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_layout_centers_square_and_preserves_quiet_zone() {
        let rect = Rect {
            pos: dvec2(10.0, 20.0),
            size: dvec2(260.0, 220.0),
        };
        let geom = qr_layout(rect, 37, 4).expect("valid layout");
        assert_eq!(geom.card_rect.size, dvec2(220.0, 220.0));
        assert!((geom.card_rect.pos.x - 30.0).abs() < 1e-6);
        assert!((geom.card_rect.pos.y - 20.0).abs() < 1e-6);
        // 37 + 8 = 45 -> floor(220/45) = 4.0
        assert!((geom.cell_size - 4.0).abs() < 1e-6);
        let matrix_span = geom.cell_size * 37.0;
        let quiet_left = geom.origin_x - geom.card_rect.pos.x;
        let quiet_right =
            (geom.card_rect.pos.x + geom.card_rect.size.x) - (geom.origin_x + matrix_span);
        assert!(quiet_left >= 8.0);
        assert!(quiet_right >= 8.0);
    }

    #[test]
    fn qr_layout_rejects_empty_and_non_finite_rects() {
        let empty = Rect {
            pos: dvec2(0.0, 0.0),
            size: dvec2(0.0, 220.0),
        };
        let nan_rect = Rect {
            pos: dvec2(0.0, 0.0),
            size: dvec2(f64::NAN, 220.0),
        };
        assert!(qr_layout(empty, 25, 4).is_none());
        assert!(qr_layout(nan_rect, 25, 4).is_none());
        assert!(
            qr_layout(
                Rect {
                    pos: dvec2(0.0, 0.0),
                    size: dvec2(200.0, 200.0),
                },
                0,
                4,
            )
            .is_none()
        );
    }

    #[test]
    fn merge_row_runs_coalesces_adjacent_dark_modules() {
        #[rustfmt::skip]
        let modules = vec![
            true,  true,  false, true,
            false, true,  true,  true,
            false, false, false, false,
            true,  false, true,  false,
        ];
        let runs = merge_row_runs(4, &modules);
        assert_eq!(
            runs,
            vec![
                (0, 0, 2),
                (0, 3, 1),
                (1, 1, 3),
                (3, 0, 1),
                (3, 2, 1),
            ]
        );
    }

    #[test]
    fn merge_row_runs_rejects_overflowing_and_undersized_matrices() {
        let wrap_to_zero = 1usize << (usize::BITS / 2);
        assert!(!has_valid_matrix(0, &[]));
        assert!(!has_valid_matrix(2, &[true, false, true]));
        assert!(!has_valid_matrix(wrap_to_zero, &[]));
        assert!(!has_valid_matrix(wrap_to_zero, &[true]));
        assert!(!has_valid_matrix(usize::MAX, &[]));
        assert!(!has_valid_matrix(usize::MAX, &[true]));
        assert!(merge_row_runs(0, &[]).is_empty());
        assert!(merge_row_runs(2, &[true, false, true]).is_empty());
        assert!(merge_row_runs(wrap_to_zero, &[]).is_empty());
        assert!(merge_row_runs(wrap_to_zero, &[true]).is_empty());
        assert!(merge_row_runs(usize::MAX, &[]).is_empty());
        assert!(merge_row_runs(usize::MAX, &[true]).is_empty());
    }

    #[test]
    fn connect_v2_qr_renders_and_roundtrips_through_rqrr() {
        let uri = "noctune-connect://v2/pair?r=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA&relay=wss%3A%2F%2Fconnect.example.com%2Fv1%2Fws&n=Desktop";
        let (side, modules) =
            noctune_api::auth::encode_qr_matrix(uri).expect("encode_qr_matrix");
        let rect = Rect {
            pos: dvec2(0.0, 0.0),
            size: dvec2(240.0, 240.0),
        };
        let geom = qr_layout(rect, side, 4).expect("qr_layout");
        let w = 240usize;
        let h = 240usize;
        let mut luma = vec![255u8; w * h];
        for (y, start_x, len) in merge_row_runs(side, &modules) {
            let x0 = (geom.origin_x + start_x as f64 * geom.cell_size).round() as usize;
            let x1 = (geom.origin_x + (start_x + len) as f64 * geom.cell_size).round() as usize;
            let y0 = (geom.origin_y + y as f64 * geom.cell_size).round() as usize;
            let y1 = (geom.origin_y + (y + 1) as f64 * geom.cell_size).round() as usize;
            for py in y0..y1.min(h) {
                for px in x0..x1.min(w) {
                    luma[py * w + px] = 0;
                }
            }
        }
        let decoded = crate::qr_scan::decode_qr_grayscale(&luma, w, h, w).expect("rqrr decode");
        assert_eq!(decoded, uri);
    }
}
