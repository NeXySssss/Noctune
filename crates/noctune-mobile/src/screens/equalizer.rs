//! 32-band + Preamp Equalizer screen with themed response chart, presets, and +/- 0.5 dB steppers.

use crate::gestures::Contact;
use crate::runtime;
use crate::state::{eq_preset_ru, render_snapshot, ChoiceEntry, ChoiceValue, MobileState, NavRoute, UiAction};
use crate::theme::ThemePalette;
use crate::widgets::primitives::{set_seg_active, set_switch_visual, tint, tint_with_border};
use crate::widgets::seek_bar::eq_band_gain;
use crate::widgets::touch_pad::{contact, tapped};
use makepad_widgets::*;
use noctune_audio::EqSettings;
use noctune_core::PlayerCore;

pub const BANDS: [&[LiveId]; 9] = [
    ids!(band_0),
    ids!(band_1),
    ids!(band_2),
    ids!(band_3),
    ids!(band_4),
    ids!(band_5),
    ids!(band_6),
    ids!(band_7),
    ids!(band_pre),
];

pub const RANGES: [&[LiveId]; 4] = [
    ids!(range_eq_0),
    ids!(range_eq_1),
    ids!(range_eq_2),
    ids!(range_eq_3),
];

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.EqualizerPage = ScrollYView{
        visible: false
        width: Fill height: Fill
        flow: Down

        View{
            width: Fill height: Fit
            padding: Inset{left: 16 right: 16 top: 16 bottom: 36}
            flow: Down spacing: 6

            View{
                width: Fill height: 48 flow: Right align: Align{y: 0.5} spacing: 12
                btn_eq_back := GlassPill{ height: 48 content.label.text: "Назад" }
                Label{padding: 0 text: "Эквалайзер" draw_text.color: #xffffff draw_text.text_style: theme.font_bold{font_size: 18.5}}
            }

            eq_group := SettingsGroup{
                pref_eq := TogglePreference{ row.name.text: "Обработка звука" press_pad.a11y_name: "Обработка звука" }
                eq_div := SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                pref_preset := Preference{ row.name.text: "Пресет" row.value.text: "Ровно" press_pad.a11y_name: "Пресет эквалайзера" }
            }

            eq_plot := HourChart{ equalizer: true height: 64 }
            Note{text: "Диапазон частот"}

            View{
                width: Fill height: Fit flow: Right spacing: 4
                range_eq_0 := SegBtn{ height: 48 idle.lbl.text: "16+" active.lbl.text: "16+" }
                range_eq_1 := SegBtn{ height: 48 idle.lbl.text: "100+" active.lbl.text: "100+" }
                range_eq_2 := SegBtn{ height: 48 idle.lbl.text: "630+" active.lbl.text: "630+" }
                range_eq_3 := SegBtn{ height: 48 idle.lbl.text: "4k+" active.lbl.text: "4k+" }
            }

            band_0 := Band{ controls.slider.slot: 0 }
            band_1 := Band{ controls.slider.slot: 1 }
            band_2 := Band{ controls.slider.slot: 2 }
            band_3 := Band{ controls.slider.slot: 3 }
            band_4 := Band{ controls.slider.slot: 4 }
            band_5 := Band{ controls.slider.slot: 5 }
            band_6 := Band{ controls.slider.slot: 6 }
            band_7 := Band{ controls.slider.slot: 7 }
            band_pre := Band{ head.freq.text: "Предусиление" controls.slider.slot: 8 }

            btn_eq_reset := SubtleBtn{ width: Fill height: 48 content.label.text: "Сбросить эквалайзер" }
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

pub(crate) fn sync(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    core: Option<&PlayerCore>,
) {
    if let Some(core) = core {
        let eq = core.state.read().settings.eq.clone();
        render_snapshot().write().eq_settings = eq.clone();
        sync_eq(ui, cx, state.eq_group, &eq);
    } else {
        let eq = render_snapshot().read().eq_settings.clone();
        sync_eq(ui, cx, state.eq_group, &eq);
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

    tint_with_border(
        cx,
        ui.widget(cx, ids!(eq_group)),
        palette.bg_card,
        palette.border_subtle,
    );
    tint(cx, ui.widget(cx, ids!(eq_div)), palette.border_subtle);
    crate::screens::apply_switch_palette(ui, cx, ids!(pref_eq), palette);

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
        row.label(cx, ids!(db))
            .set_text_color(cx, palette.accent_primary);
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

pub(crate) fn handle_actions(
    ui: &WidgetRef,
    cx: &mut Cx,
    actions: &Actions,
    state: &mut MobileState,
) -> Vec<UiAction> {
    if state.route != NavRoute::Equalizer {
        return Vec::new();
    }
    macro_rules! tap {
        ($id:ident) => {
            tapped(ui.widget(cx, ids!($id)), actions, cx)
        };
    }

    if tap!(btn_eq_back) {
        return vec![UiAction::GoBack];
    }

    let Some(core) = runtime::get_core() else {
        return Vec::new();
    };

    for (i, id) in RANGES.iter().enumerate() {
        if tapped(ui.widget(cx, id), actions, cx) {
            state.eq_group = i;
            render_snapshot().write().eq_group = i;
            let eq = core.state.read().settings.eq.clone();
            sync_eq(ui, cx, i, &eq);
            return vec![UiAction::Redraw];
        }
    }

    for (slot, id) in BANDS.into_iter().enumerate() {
        let row = ui.widget(cx, id);
        let less = tapped(row.widget(cx, ids!(less)), actions, cx);
        if less || tapped(row.widget(cx, ids!(more)), actions, cx) {
            let mut eq = core.state.read().settings.eq.clone();
            let db = eq_band_gain(&eq, state.eq_group, slot) + if less { -0.5 } else { 0.5 };
            if slot == 8 {
                eq.preamp_db = db.clamp(-12.0, 6.0);
            } else {
                eq.set_gain(state.eq_group * 8 + slot, db);
            }
            eq.enabled = true;
            eq.preset_name = "custom".into();
            render_snapshot().write().eq_settings = eq.clone();
            core.set_eq(eq);
            return vec![UiAction::SyncUi];
        }
        if contact(row.widget(cx, ids!(slider)), actions) == Contact::Tap {
            let eq = core.state.read().settings.eq.clone();
            render_snapshot().write().eq_settings = eq.clone();
            sync_eq(ui, cx, state.eq_group, &eq);
            return vec![UiAction::Redraw];
        }
    }

    if tap!(pref_eq) {
        let mut eq = core.state.read().settings.eq.clone();
        eq.enabled = !eq.enabled;
        render_snapshot().write().eq_settings = eq.clone();
        core.set_eq(eq);
        return vec![UiAction::SyncUi];
    }

    if tap!(btn_eq_reset) {
        return vec![UiAction::OpenChoices {
            title: "Сбросить эквалайзер?".into(),
            hint: "Настройки всех 32 полос будут заменены.".into(),
            options: vec![ChoiceEntry::new(ChoiceValue::ResetEq, "Сбросить", false)],
        }];
    }

    if tap!(pref_preset) {
        let name = core.state.read().settings.eq.preset_name.clone();
        return vec![UiAction::OpenChoices {
            title: "Пресет эквалайзера".into(),
            hint: String::new(),
            options: ["flat", "bass", "club", "vocal", "rock", "night"]
                .into_iter()
                .map(|id| {
                    ChoiceEntry::new(
                        ChoiceValue::Preset(id),
                        eq_preset_ru(id),
                        name == id || (id == "flat" && name == "Плоский"),
                    )
                })
                .collect(),
        }];
    }

    Vec::new()
}
