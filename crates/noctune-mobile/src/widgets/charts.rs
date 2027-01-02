//! Themed bar charts for 24-hour listening stats and 32-band EQ response + preamp centerline.

use crate::state::render_snapshot;
use crate::theme::srgba;
use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    set_type_default() do #(DrawHourBar::script_shader(vm)){
        ..mod.draw.DrawQuad
        color: #x08080a
        pixel: fn() {
            let sdf = Sdf2d.viewport(self.pos * self.rect_size)
            let w = self.rect_size.x
            let h = self.rect_size.y
            sdf.box(0.0, 0.0, w, h, min(w, h) * 0.24)
            sdf.fill(self.color)
            return sdf.result
        }
    }

    mod.widgets.HourChartBase = #(HourChart::register_widget(vm))
    mod.widgets.HourChart = set_type_default() do mod.widgets.HourChartBase{
        width: Fill
        height: 68
    }
}

#[derive(Script, ScriptHook)]
#[repr(C)]
pub struct DrawHourBar {
    #[deref]
    draw_super: DrawQuad,
    #[live]
    pub color: Vec4f,
}

#[derive(Script, ScriptHook, Widget)]
pub struct HourChart {
    #[uid]
    uid: WidgetUid,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[redraw]
    #[live]
    draw_bg: DrawHourBar,
    #[live]
    pub equalizer: bool,
    #[rust]
    area: Area,
}

pub fn eq_centerline_y(rect: Rect, db: f32) -> f64 {
    let half_h = (rect.size.y * 0.5 - 2.0).max(1.0);
    let safe_db = if db.is_finite() {
        db.clamp(-12.0, 12.0)
    } else {
        0.0
    };
    let norm = f64::from(safe_db) / 12.0;
    rect.pos.y + rect.size.y * 0.5 - norm * half_h
}

pub fn eq_bar_geometry(rect: Rect, band: usize, gain_db: f32, preamp_db: f32) -> Rect {
    let pitch = rect.size.x / 32.0;
    let safe_gain = if gain_db.is_finite() { gain_db } else { 0.0 };
    let safe_preamp = if preamp_db.is_finite() { preamp_db } else { 0.0 };
    let effective = (f64::from(safe_gain) + f64::from(safe_preamp)).clamp(-12.0, 12.0);
    let half_h = (rect.size.y * 0.5 - 2.0).max(1.0);
    let height = effective / 12.0 * half_h;
    Rect {
        pos: dvec2(
            rect.pos.x + (band as f64 + 0.1) * pitch,
            rect.pos.y + rect.size.y * 0.5 - height.max(0.0) - 1.0,
        ),
        size: dvec2((pitch * 0.8).max(1.0), height.abs() + 2.0),
    }
}

pub fn stats_bar_geometry(rect: Rect, hour: usize, count: u32, peak: u32) -> Option<Rect> {
    if count == 0 || rect.size.x <= 0.0 || rect.size.y <= 0.0 {
        return None;
    }
    let pitch = rect.size.x / 24.0;
    let h = (rect.size.y * f64::from(count) / f64::from(peak.max(1))).max(2.0);
    Some(Rect {
        pos: dvec2(
            rect.pos.x + pitch * (hour as f64 + 0.16),
            rect.pos.y + rect.size.y - h,
        ),
        size: dvec2((pitch * 0.68).max(1.0), h),
    })
}

impl Widget for HourChart {
    fn handle_event(&mut self, _cx: &mut Cx, _event: &Event, _scope: &mut Scope) {}

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        let (palette, counts, eq_group, eq) = {
            let snap = render_snapshot().read();
            (
                snap.palette,
                snap.hourly_counts,
                snap.eq_group,
                self.equalizer.then(|| snap.eq_settings.clone()),
            )
        };

        cx.begin_turtle(walk, self.layout);
        let rect = cx.turtle().rect();
        if rect.size.x > 0.0 && rect.size.y > 0.0 {
            if let Some(eq) = eq {
                // 0 dB hairline
                let zero_y = eq_centerline_y(rect, 0.0);
                self.draw_bg.color = palette.hairline_hi;
                self.draw_bg.draw_abs(
                    cx,
                    Rect {
                        pos: dvec2(rect.pos.x, zero_y - 0.5),
                        size: dvec2(rect.size.x, 1.0),
                    },
                );

                // Preamp reference line when non-zero
                let safe_preamp = if eq.preamp_db.is_finite() {
                    eq.preamp_db
                } else {
                    0.0
                };
                if safe_preamp.abs() > 0.05 {
                    let pre_y = eq_centerline_y(rect, safe_preamp);
                    self.draw_bg.color = Vec4f {
                        w: 0.45,
                        ..palette.mint
                    };
                    self.draw_bg.draw_abs(
                        cx,
                        Rect {
                            pos: dvec2(rect.pos.x, pre_y - 0.5),
                            size: dvec2(rect.size.x, 1.0),
                        },
                    );
                }

                // 32 EQ bands: active 8-band group in accent (#FF6B2C), others in #FFFFFF3A
                let active_col = if eq.enabled {
                    palette.accent_primary
                } else {
                    Vec4f {
                        w: 0.45,
                        ..palette.text_muted
                    }
                };
                let inactive_col = if eq.enabled {
                    srgba(0xffffff, 0.23)
                } else {
                    srgba(0xffffff, 0.12)
                };
                let group_start = eq_group.min(3) * 8;
                let group_end = group_start + 8;
                for i in 0..32 {
                    self.draw_bg.color = if (group_start..group_end).contains(&i) {
                        active_col
                    } else {
                        inactive_col
                    };
                    let gain = eq.gains_db.get(i).copied().unwrap_or_default();
                    let bar = eq_bar_geometry(rect, i, gain, eq.preamp_db);
                    self.draw_bg.draw_abs(cx, bar);
                }
            } else {
                // Monolith 24-hour chart: subtle baseline + amber peak bars + muted baseline bars
                self.draw_bg.color = srgba(0xffffff, 0.08);
                self.draw_bg.draw_abs(
                    cx,
                    Rect {
                        pos: dvec2(rect.pos.x, rect.pos.y + rect.size.y - 1.0),
                        size: dvec2(rect.size.x, 1.0),
                    },
                );

                let peak = counts.iter().copied().max().unwrap_or(0).max(1);
                let peak_col = palette.accent_primary;
                let base_col = srgba(0xffffff, 0.19);
                for (i, &count) in counts.iter().enumerate() {
                    if let Some(bar) = stats_bar_geometry(rect, i, count, peak) {
                        self.draw_bg.color = if count > 0 && u64::from(count) * 100 >= u64::from(peak) * 65 {
                            peak_col
                        } else {
                            base_col
                        };
                        self.draw_bg.draw_abs(cx, bar);
                    }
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
    fn eq_response_bars_clamp_and_include_preamp() {
        let rect = Rect {
            pos: dvec2(0.0, 0.0),
            size: dvec2(320.0, 64.0),
        };
        let zero = eq_centerline_y(rect, 0.0);
        assert!((zero - 32.0).abs() < 1e-6);

        let boosted = eq_bar_geometry(rect, 0, 6.0, 6.0);
        let over = eq_bar_geometry(rect, 0, 12.0, 6.0);
        assert_eq!(boosted.size.y, over.size.y);
        assert!(boosted.pos.y < zero);

        let cut = eq_bar_geometry(rect, 4, -6.0, 0.0);
        assert!(cut.pos.y >= zero - 1.1);
    }

    #[test]
    fn stats_bars_scale_against_peak_and_skip_zero() {
        let rect = Rect {
            pos: dvec2(10.0, 20.0),
            size: dvec2(240.0, 68.0),
        };
        assert!(stats_bar_geometry(rect, 0, 0, 10).is_none());
        let peak_bar = stats_bar_geometry(rect, 12, 10, 10).unwrap();
        let half_bar = stats_bar_geometry(rect, 6, 5, 10).unwrap();
        assert!((peak_bar.size.y - 68.0).abs() < 1e-6);
        assert!((half_bar.size.y - 34.0).abs() < 1e-6);
        assert!((peak_bar.pos.y - 20.0).abs() < 1e-6);
    }

    #[test]
    fn empty_zero_and_negative_chart_bounds_do_not_panic_or_nan() {
        let zero_rect = Rect {
            pos: dvec2(0.0, 0.0),
            size: dvec2(0.0, 0.0),
        };
        let neg_rect = Rect {
            pos: dvec2(0.0, 0.0),
            size: dvec2(-50.0, 68.0),
        };
        let normal_rect = Rect {
            pos: dvec2(0.0, 0.0),
            size: dvec2(240.0, 68.0),
        };
        for hour in 0..24 {
            assert!(stats_bar_geometry(normal_rect, hour, 0, 0).is_none());
            assert!(stats_bar_geometry(zero_rect, hour, 5, 10).is_none());
            assert!(stats_bar_geometry(neg_rect, hour, 5, 10).is_none());
        }
        let max_bar = stats_bar_geometry(normal_rect, 23, u32::MAX, u32::MAX).unwrap();
        assert!(max_bar.size.y.is_finite() && max_bar.size.y <= 68.0);
        assert!(eq_centerline_y(zero_rect, 0.0).is_finite());
        let eq_zero = eq_bar_geometry(zero_rect, 0, 0.0, 0.0);
        assert!(eq_zero.pos.x.is_finite() && eq_zero.size.y.is_finite());

        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let y = eq_centerline_y(normal_rect, bad);
            assert!(y.is_finite(), "eq_centerline_y produced non-finite for {bad}");
            assert!((y - 34.0).abs() < 1e-6, "expected 0 dB fallback for {bad}, got {y}");

            let bar = eq_bar_geometry(normal_rect, 0, bad, 0.0);
            assert!(
                bar.pos.x.is_finite()
                    && bar.pos.y.is_finite()
                    && bar.size.x.is_finite()
                    && bar.size.y.is_finite(),
                "eq_bar_geometry produced non-finite for gain={bad}"
            );
            let bar_pre = eq_bar_geometry(normal_rect, 0, 0.0, bad);
            assert!(
                bar_pre.pos.y.is_finite() && bar_pre.size.y.is_finite(),
                "eq_bar_geometry produced non-finite for preamp={bad}"
            );
        }
        let overflow_bar = eq_bar_geometry(normal_rect, 0, f32::MAX, f32::MAX);
        assert!(overflow_bar.pos.y.is_finite() && overflow_bar.size.y.is_finite());
    }
}
