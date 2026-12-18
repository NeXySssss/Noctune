//! A brief, silent New Year's show, drawn without intercepting clicks.
use crate::theme;
use chrono::{Datelike, NaiveDate};
use gpui::{Bounds, Hsla, canvas, fill, point, prelude::*, px, rgb, size};
use std::f32::consts::TAU;
use std::time::Instant;

const SHOW_SECS: f32 = 7.5;

#[derive(Default)]
pub(crate) struct Fireworks {
    last_date: Option<NaiveDate>,
    started: Option<Instant>,
}

impl Fireworks {
    /// Return the year to persist only for the first December 31 show.
    pub(crate) fn check(
        &mut self,
        date: NaiveDate,
        enabled: bool,
        shown: Option<i32>,
    ) -> Option<i32> {
        let previous = self.last_date.replace(date);
        if !enabled {
            self.started = None;
            return None;
        }
        if date.month() == 12 && date.day() == 31 && shown != Some(date.year()) {
            self.started = Some(Instant::now());
            return Some(date.year());
        }
        if date.ordinal() == 1 && previous.is_some() && previous == date.pred_opt() {
            self.started = Some(Instant::now());
        }
        None
    }

    pub(crate) fn elapsed(&self) -> Option<f32> {
        self.started
            .map(|s| s.elapsed().as_secs_f32())
            .filter(|t| *t < SHOW_SECS)
    }
}

pub(crate) fn render(time: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let width = f32::from(bounds.size.width);
            let height = f32::from(bounds.size.height);
            let radius = (width.min(height) * 0.19).min(200.0);
            let mut spark = |x: f32, y: f32, r: f32, color: Hsla| {
                let origin = bounds.origin + point(px(x - r), px(y - r));
                let rect = Bounds::new(origin, size(px(2.0 * r), px(2.0 * r)));
                window.paint_quad(fill(rect, color).corner_radii(px(r)));
            };
            for (start, x, y, tint) in [
                (0., 0.22, 0.31, 0xffc258),
                (0.65, 0.76, 0.28, 0x67deff),
                (1.55, 0.48, 0.23, 0xff779e),
                (2.6, 0.16, 0.38, 0x79ffcc),
                (3.15, 0.82, 0.34, 0xc98bff),
                (4.25, 0.34, 0.28, 0xffbe55),
                (4.52, 0.66, 0.26, 0xffda73),
                (4.97, 0.50, 0.20, 0xfff0cc),
            ] {
                let age = time - start;
                if !(0.0..2.48).contains(&age) {
                    continue;
                }
                let color: Hsla = rgb(tint).into();
                let (cx, cy) = (x * width, y * height);
                if age < 0.68 {
                    for j in 0..10 {
                        let t = (age / 0.68 - j as f32 * 0.015).max(0.0);
                        let fade = 1.0 - j as f32 / 10.0;
                        spark(
                            cx + (x - 0.5) * 90.0 * (1.0 - t),
                            cy + (height * 0.87 - cy) * (1.0 - t) * (1.0 - 0.45 * t),
                            2.2 * fade,
                            theme::with_alpha(color, fade),
                        );
                    }
                    continue;
                }
                let t = (age - 0.68) / 1.8;
                let fade = 1.0 - theme::smoothstep(t);
                for j in 0..48 {
                    let angle = j as f32 * TAU / 48.0 + start;
                    let (dy, dx) = angle.sin_cos();
                    let distance = radius * (0.56 + 0.44 * (j as f32 * 2.23).sin().abs());
                    let c = if j % 4 == 0 { theme::white() } else { color };
                    for tail in 0..4 {
                        let u = (t - tail as f32 * 0.014).max(0.0);
                        let reach = distance * (1.0 - (-3.5 * u).exp());
                        let light = fade * (1.0 - tail as f32 / 4.0);
                        spark(
                            cx + reach * dx,
                            cy + reach * dy + radius * u * u * 0.72,
                            0.65 + 1.5 * light,
                            theme::with_alpha(c, light),
                        );
                    }
                }
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn once_on_december_31_and_again_at_the_year_boundary() {
        let mut show = Fireworks::default();
        let eve = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
        assert_eq!(show.check(eve.pred_opt().unwrap(), true, None), None);
        assert!(show.elapsed().is_none());
        assert_eq!(show.check(eve, true, None), Some(2026));
        assert!(show.elapsed().is_some());
        let mut reopened = Fireworks::default();
        reopened.check(eve, true, Some(2026));
        assert!(reopened.elapsed().is_none());
        reopened.check(eve.succ_opt().unwrap(), true, Some(2026));
        assert!(reopened.elapsed().is_some());
        reopened.check(eve.succ_opt().unwrap(), false, Some(2026));
        assert!(reopened.elapsed().is_none());
    }
}
