use super::*;
use crate::widgets::tint_with_border;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.ClassicEqualizerPage = ScrollYView{
        visible: false
        width: Fill height: Fill
        flow: Down

        View{
            width: Fill height: Fit
            padding: Inset{left: 16 right: 16 top: 16 bottom: 36}
            flow: Down spacing: 6

            View{
                width: Fill height: 48 flow: Right align: Align{y: 0.5} spacing: 12
                btn_eq_back := ClassicGlassPill{ height: 48 content.label.text: "Назад" }
                eq_title := Label{padding: 0 text: "Эквалайзер" draw_text.color: #xffffff draw_text.text_style: theme.font_bold{font_size: 14.0}}
            }

            eq_group := ClassicSettingsGroup{
                pref_eq := ClassicTogglePreference{ row.name.text: "Обработка звука" press_pad.a11y_name: "Обработка звука" }
                eq_div := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                pref_preset := ClassicPreference{ row.name.text: "Пресет" row.value.text: "Ровно" press_pad.a11y_name: "Пресет эквалайзера" }
            }

            eq_plot := HourChart{ equalizer: true height: 64 }
            eq_range_note := ClassicNote{text: "Диапазон частот"}

            View{
                width: Fill height: Fit flow: Right spacing: 4
                range_eq_0 := ClassicSegBtn{ height: 48 idle.lbl.text: "16+" active.lbl.text: "16+" }
                range_eq_1 := ClassicSegBtn{ height: 48 idle.lbl.text: "100+" active.lbl.text: "100+" }
                range_eq_2 := ClassicSegBtn{ height: 48 idle.lbl.text: "630+" active.lbl.text: "630+" }
                range_eq_3 := ClassicSegBtn{ height: 48 idle.lbl.text: "4k+" active.lbl.text: "4k+" }
            }

            band_0 := ClassicBand{ controls.slider.slot: 0 }
            band_1 := ClassicBand{ controls.slider.slot: 1 }
            band_2 := ClassicBand{ controls.slider.slot: 2 }
            band_3 := ClassicBand{ controls.slider.slot: 3 }
            band_4 := ClassicBand{ controls.slider.slot: 4 }
            band_5 := ClassicBand{ controls.slider.slot: 5 }
            band_6 := ClassicBand{ controls.slider.slot: 6 }
            band_7 := ClassicBand{ controls.slider.slot: 7 }
            band_pre := ClassicBand{ head.freq.text: "Предусиление" controls.slider.slot: 8 }

            btn_eq_reset := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "Сбросить эквалайзер" }
        }
    }
}

pub(crate) fn sync_eq(ui: &WidgetRef, cx: &mut Cx, eq_group: usize, eq: &EqSettings) {
    set_switch_visual(ui, cx, ids!(pref_eq), eq.enabled);
    ui.label(cx, ids!(pref_preset.value))
        .set_text(cx, eq_preset_ru(&eq.preset_name));
    ui.widget(cx, ids!(eq_plot)).redraw(cx);

    for (i, id) in RANGES.iter().enumerate() {
        set_seg_active(ui, cx, id, eq_group == i);
    }

    for (slot, id) in BANDS.iter().enumerate() {
        let row = ui.widget(cx, id);
        if slot < 8 {
            let label = noctune_audio::dsp::EQ_BAND_LABELS
                .get(eq_group * 8 + slot)
                .copied()
                .unwrap_or("")
                .replace('.', ",");
            let formatted = match label.strip_suffix('k') {
                Some(khz) => format!("{khz} кГц"),
                None => format!("{label} Гц"),
            };
            row.label(cx, ids!(freq)).set_text(cx, &formatted);
        }
        let gain = eq_band_gain(eq, eq_group, slot);
        row.label(cx, ids!(db))
            .set_text(cx, &format!("{gain:+.1} дБ").replace('.', ","));
        row.redraw(cx);
    }
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_eq_back)),
        palette.bg_elevated,
        palette.border_subtle,
    );
    ui.label(cx, ids!(btn_eq_back.label))
        .set_text_color(cx, palette.text_primary);
    ui.label(cx, ids!(eq_title))
        .set_text_color(cx, palette.text_primary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(eq_group)),
        palette.bg_card,
        palette.border_subtle,
    );
    tint(cx, ui.widget(cx, ids!(eq_div)), palette.border_subtle);
    crate::screens::apply_switch_palette(ui, cx, ids!(pref_eq), palette);
    ui.label(cx, ids!(pref_eq.row.name))
        .set_text_color(cx, palette.text_primary);
    ui.label(cx, ids!(pref_preset.row.name))
        .set_text_color(cx, palette.text_primary);
    ui.label(cx, ids!(pref_preset.row.value))
        .set_text_color(cx, palette.accent_primary);
    ui.label(cx, ids!(eq_range_note))
        .set_text_color(cx, palette.text_secondary);

    for id in RANGES {
        let seg = ui.widget(cx, id);
        tint_with_border(
            cx,
            seg.widget(cx, ids!(idle)),
            palette.bg_card,
            palette.border_subtle,
        );
        seg.label(cx, ids!(idle.lbl))
            .set_text_color(cx, palette.text_secondary);
        tint_with_border(
            cx,
            seg.widget(cx, ids!(active)),
            palette.accent_surface,
            palette.accent_primary,
        );
        seg.label(cx, ids!(active.lbl))
            .set_text_color(cx, palette.text_primary);
    }

    for id in BANDS {
        let row = ui.widget(cx, id);
        row.label(cx, ids!(freq))
            .set_text_color(cx, palette.text_primary);
        row.label(cx, ids!(db))
            .set_text_color(cx, palette.accent_primary);
        for btn_id in [ids!(less), ids!(more)] {
            let btn = row.widget(cx, btn_id);
            tint_with_border(
                cx,
                btn.widget(cx, ids!(btn_bg)),
                palette.bg_elevated,
                palette.border_subtle,
            );
            btn.label(cx, ids!(btn_bg.lbl))
                .set_text_color(cx, palette.text_primary);
        }
        row.widget(cx, ids!(slider)).redraw(cx);
    }

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_eq_reset)),
        palette.bg_hover,
        palette.border_subtle,
    );
    ui.label(cx, ids!(btn_eq_reset.label))
        .set_text_color(cx, palette.text_primary);
    ui.widget(cx, ids!(eq_plot)).redraw(cx);
}
