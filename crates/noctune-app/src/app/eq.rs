use super::liquid_glass_views::lg_tabular_nums;
use super::NoctuneApp;
use crate::theme::{self};
use crate::widgets::{
    bar_slider, macos_toggle,
    vertical_eq_slider,
};
use gpui::{
    div, prelude::*, px, rgb, Context, FontWeight, SharedString,
};
use noctune_audio::{EqSettings, EQ_BANDS_HZ, EQ_BAND_LABELS};

impl NoctuneApp {
    // ─────────────────────────── Full-Width 32-Band Studio EQ Console ───────────────────────────

    pub(super) fn render_eq_studio(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let eq = &self.ui.settings.eq;
        let gains_norm = eq.normalized_gains();

        let mut presets = div().flex().flex_wrap().items_center().gap_2();
        for (pi, (name, preamp, gains)) in EqSettings::presets().into_iter().enumerate() {
            let active = eq.preset_name == name;
            let nm = name.to_string();
            presets = presets.child(
                div()
                    .id(SharedString::from(format!("seqp_{pi}")))
                    .px_3p5()
                    .py_1p5()
                    .rounded_full()
                    .cursor_pointer()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .bg(if active {
                        theme::white()
                    } else {
                        theme::bg_chip()
                    })
                    .text_color(if active {
                        theme::text_dark()
                    } else {
                        theme::white()
                    })
                    .hover(|s| {
                        if active {
                            s.bg(theme::white())
                        } else {
                            s.bg(theme::bg_chip_hover())
                        }
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.confirm_reset_eq = false;
                        let next = EqSettings {
                            enabled: nm != "Плоский",
                            preamp_db: preamp,
                            gains_db: gains.to_vec(),
                            preset_name: nm.clone(),
                        };
                        this.core.set_eq(next.clone());
                        this.ui.settings.eq = next;
                        cx.notify();
                    }))
                    .child(name),
            );
        }

        let is_lg = self.is_liquid_glass();
        let card_r = self.lg_card_radius(12.0);
        let rta_r = self.lg_card_cover_radius(8.0);
        let fader_h = self.s(250.0);
        let scale_col_w = self.s(44.0);
        let scale_col = div()
            .w(px(scale_col_w))
            .flex_shrink_0()
            .h(px(fader_h))
            .pr_2()
            .whitespace_nowrap()
            .flex()
            .flex_col()
            .justify_between()
            .items_end()
            .text_xs()
            .text_color(theme::text_muted())
            .when(is_lg, |d| d.font_features(lg_tabular_nums()))
            .child("+12")
            .child("+6")
            .child("0 dB")
            .child("−6")
            .child("−12");

        let mut faders_inner = div()
            .flex()
            .flex_shrink_0()
            .min_w_full()
            .items_start()
            .gap(px(4.0))
            .pb_2()
            .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                if this.eq_faders_scroll.on_wheel(ev) {
                    this.trackpad_nav.note_horizontal_scroll();
                    cx.stop_propagation();
                    cx.notify();
                }
            }));

        for i in 0..EQ_BANDS_HZ.len() {
            let label = EQ_BAND_LABELS[i];
            let db = gains_norm[i];
            let disp_db = if db.abs() < 0.05 { 0.0 } else { db };
            let norm = ((db + 12.0) / 24.0).clamp(0.0, 1.0);
            let active_band = db.abs() > 0.1;

            faders_inner = faders_inner.child(
                div()
                    .flex_shrink_0()
                    .w(self.spx(34.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id(SharedString::from(format!("seq_db_{i}")))
                            .px_0p5()
                            .rounded(px(4.))
                            .whitespace_nowrap()
                            .text_size(self.spx(10.0))
                            .when(is_lg, |d| d.font_features(lg_tabular_nums()))
                            .font_weight(if active_band {
                                FontWeight::BOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if db > 0.1 {
                                theme::accent_gold()
                            } else if db < -0.1 {
                                rgb(0x4ea8ff).into()
                            } else {
                                theme::text_muted()
                            })
                            .hover(|s| s.bg(theme::bg_chip()).text_color(theme::white()))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.confirm_reset_eq = false;
                                let cur_db = this
                                    .ui
                                    .settings
                                    .eq
                                    .normalized_gains()
                                    .get(i)
                                    .copied()
                                    .unwrap_or(0.0);
                                if cur_db.abs() < 0.05 {
                                    return;
                                }
                                let mut next = this.ui.settings.eq.clone();
                                next.set_gain(i, 0.0);
                                next.preset_name = "Свой".into();
                                this.core.set_eq(next.clone());
                                this.ui.settings.eq = next;
                                cx.notify();
                            }))
                            .child(format!("{:+.1}", disp_db)),
                    )
                    .child(vertical_eq_slider(
                        SharedString::from(format!("seq_f_{i}")),
                        norm,
                        fader_h,
                        active_band,
                        cx.listener(move |this, &ratio: &f32, _, cx| {
                            this.confirm_reset_eq = false;
                            let next_db =
                                (((ratio * 24.0 - 12.0) * 10.0).round() / 10.0).clamp(-12.0, 12.0);
                            let cur_db = this
                                .ui
                                .settings
                                .eq
                                .normalized_gains()
                                .get(i)
                                .copied()
                                .unwrap_or(0.0);
                            if this.ui.settings.eq.enabled && (next_db - cur_db).abs() < 0.05 {
                                return;
                            }
                            let mut next = this.ui.settings.eq.clone();
                            next.set_gain(i, next_db);
                            next.enabled = true;
                            next.preset_name = "Свой".into();
                            this.core.set_eq(next.clone());
                            this.ui.settings.eq = next;
                            cx.notify();
                        }),
                    ))
                    .child(
                        div()
                            .text_size(self.spx(10.0))
                            .when(is_lg, |d| d.font_features(lg_tabular_nums()))
                            .text_color(theme::text_secondary())
                            .child(label),
                    ),
            );
        }

        let faders_row = div()
            .id("eq_studio_faders_scroll")
            .flex_1()
            .min_w_0()
            .flex()
            .overflow_x_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.eq_faders_scroll)
            .child(faders_inner);

        let preamp_norm = ((eq.preamp_db + 12.0) / 18.0).clamp(0.0, 1.0);

        div()
            .flex()
            .flex_col()
            .gap_5()
            .px_6()
            .pb_8()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_2xl()
                                    .font_weight(FontWeight::EXTRA_BOLD)
                                    .text_color(theme::white())
                                    .child("32-полосный эквалайзер"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child("32-полосный графический эквалайзер (16 Гц — 20 кГц) • Зажми ЛКМ и веди по фейдерам, чтобы рисовать АЧХ • Клик по числу dB сбрасывает полосу в 0"),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child({
                                let confirming = self.confirm_reset_eq;
                                let red = theme::danger_red();
                                div()
                                    .id("seq_reset_all")
                                    .px_3()
                                    .py_1p5()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .whitespace_nowrap()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .bg(if confirming { red } else { theme::bg_chip() })
                                    .text_color(theme::white())
                                    .hover(move |s| {
                                        s.bg(if confirming {
                                            red
                                        } else {
                                            theme::bg_chip_hover()
                                        })
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.confirm_reset_eq {
                                            this.confirm_reset_eq = false;
                                            let mut next = EqSettings::flat();
                                            next.enabled = this.ui.settings.eq.enabled;
                                            this.core.set_eq(next.clone());
                                            this.ui.settings.eq = next;
                                            this.show_toast("Эквалайзер сброшен");
                                        } else {
                                            this.confirm_reset_eq = true;
                                            this.show_toast(
                                                "Нажми «Точно сбросить?» ещё раз, чтобы обнулить эквалайзер",
                                            );
                                        }
                                        cx.notify();
                                    }))
                                    .child(if confirming {
                                        "Точно сбросить?"
                                    } else {
                                        "Сбросить в 0"
                                    })
                            })
                            .child(
                                div()
                                    .id("seq_toggle")
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.confirm_reset_eq = false;
                                        let mut next = this.ui.settings.eq.clone();
                                        next.ensure_32();
                                        next.enabled = !next.enabled;
                                        this.core.set_eq(next.clone());
                                        this.ui.settings.eq = next;
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(if eq.enabled {
                                                theme::accent_gold()
                                            } else {
                                                theme::text_muted()
                                            })
                                            .child(if eq.enabled { "ВКЛ" } else { "ВЫКЛ" }),
                                    )
                                    .child(macos_toggle("seq_eq_toggle", eq.enabled)),
                            ),
                    ),
            )
            .child(
                div()
                    .p_4()
                    .rounded(px(card_r))
                    .bg(theme::bg_card())
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(presets)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .w(self.spx(72.))
                                    .whitespace_nowrap()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::text_secondary())
                                    .child("Усиление"),
                            )
                            .child(bar_slider(
                                "seq_preamp_sl",
                                preamp_norm,
                                self.s(18.0),
                                theme::white(),
                                theme::bg_chip(),
                                Some(self.s(240.0)),
                                cx.listener(|this, &ratio: &f32, _, cx| {
                                    this.confirm_reset_eq = false;
                                    let next_db = (((ratio * 18.0 - 12.0) * 10.0).round() / 10.0)
                                        .clamp(-12.0, 6.0);
                                    let cur_db = this.ui.settings.eq.preamp_db;
                                    if this.ui.settings.eq.enabled
                                        && (next_db - cur_db).abs() < 0.05
                                    {
                                        return;
                                    }
                                    let mut next = this.ui.settings.eq.clone();
                                    next.ensure_32();
                                    next.preamp_db = next_db;
                                    next.enabled = true;
                                    next.preset_name = "Свой".into();
                                    this.core.set_eq(next.clone());
                                    this.ui.settings.eq = next;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .id("seq_preamp_rst")
                                    .px_2()
                                    .py_1()
                                    .rounded(px(6.))
                                    .bg(theme::bg_chip())
                                    .hover(|s| {
                                        s.bg(theme::bg_chip_hover())
                                            .text_color(theme::accent_gold())
                                    })
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .cursor_pointer()
                                    .text_color(theme::white())
                                    .when(is_lg, |d| d.font_features(lg_tabular_nums()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.confirm_reset_eq = false;
                                        if this.ui.settings.eq.preamp_db.abs() < 0.05 {
                                            return;
                                        }
                                        let mut next = this.ui.settings.eq.clone();
                                        next.ensure_32();
                                        next.preamp_db = 0.0;
                                        next.preset_name = "Свой".into();
                                        this.core.set_eq(next.clone());
                                        this.ui.settings.eq = next;
                                        cx.notify();
                                    }))
                                    .child(if eq.preamp_db.abs() > 0.05 {
                                        format!("{:+.1} dB · сброс", eq.preamp_db)
                                    } else {
                                        format!("{:+.1} dB", eq.preamp_db)
                                    }),
                            ),
                    ),
            )
            .child(
                div()
                    .p_5()
                    .rounded(px(card_r))
                    .bg(theme::bg_card())
                    .flex()
                    .flex_col()
                    .gap_3()
                    .when(self.ui.settings.modules.visualizer, |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(div().w(px(scale_col_w)).flex_shrink_0())
                                .child(
                                    div()
                                        .relative()
                                        .flex_1()
                                        .min_w_0()
                                        .h(self.spx(54.))
                                        .rounded(px(rta_r))
                                        .bg(theme::bg_recessed())
                                        .overflow_hidden()
                                        .child(crate::visualizer::render_eq_rta(
                                            &self.visualizer_state,
                                            theme::accent_gold(),
                                        )),
                                ),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap_2()
                            .when(!eq.enabled, |d| d.opacity(0.45))
                            .child(div().pt(self.spx(22.)).child(scale_col))
                            .child(faders_row),
                    ),
            )
    }

}
