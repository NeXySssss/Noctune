//! 32-band + Preamp Equalizer screen (M11) with pure OLED response chart, range tabs, compact sliders, and PlayerRail.

#[path = "classic/equalizer.rs"]
pub(crate) mod classic;

use crate::gestures::Contact;
use crate::runtime;
use crate::screens::{
    apply_player_rail_palette, handle_player_rail_actions, set_player_rail_active,
    PlayerRailTarget,
};
use crate::state::{
    eq_preset_ru, render_snapshot, ChoiceEntry, ChoiceValue, MobileState, NavRoute, UiAction,
};
use crate::theme::ThemePalette;
use crate::widgets::primitives::{
    set_seg_active, set_switch_visual, set_tab_visual, tint, PLAYER_RAIL_ITEMS,
};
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

    mod.widgets.EqualizerPageContent = View{
        width: Fill height: Fill
        flow: Down spacing: 0

        ScreenBar{
            padding: Inset{left: 12 right: 12}
            btn_eq_back := HeaderIcon{
                IconBack{} press_pad.a11y_name: "Назад"
            }
            ScreenTitle{ text: "Эквалайзер" }
            btn_eq_reset_top := View{
                width: Fit height: 48
                flow: Overlay align: Center
                cursor: MouseCursor.Hand
                padding: Inset{left: 12 right: 12}
                reset_top_lbl := Label{
                    padding: 0
                    text: "СБРОС"
                    draw_text.color: #x9c9891
                    draw_text.text_style: theme.font_code{font_size: 8.25}
                }
                press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Сбросить эквалайзер" }
            }
        }

        eq_scroll := ScrollYView{
            width: Fill height: Fill
            flow: Down

            eq_scroll_body := View{
                width: Fill height: Fit
                padding: Inset{left: 24 right: 24 top: 2 bottom: 20}
                flow: Down spacing: 4

                eq_group := SettingsGroup{
                    pref_eq := TogglePreference{
                        pref_col.row.title_col.name.text: "Обработка звука"
                        press_pad.a11y_name: "Обработка звука"
                    }
                    pref_preset := Preference{
                        pref_col.row.title_col.name.text: "Пресет"
                        pref_col.row.value.text: "РОВНО"
                        pref_col.row.value.draw_text.color: #xff6b2c
                        press_pad.a11y_name: "Пресет эквалайзера"
                    }
                }

                View{
                    width: Fill height: 96
                    flow: Right spacing: 6
                    padding: Inset{top: 8 bottom: 4}
                    View{
                        width: 34 height: Fill
                        flow: Down
                        eq_axis_top := Label{
                            width: Fill padding: 0 max_lines: 1 text: "+12"
                            draw_text.color: #x8a8680
                            draw_text.text_style: theme.font_code{font_size: 8.25}
                        }
                        Filler{}
                        eq_axis_mid := Label{
                            width: Fill padding: 0 max_lines: 1 text: "0"
                            draw_text.color: #x8a8680
                            draw_text.text_style: theme.font_code{font_size: 8.25}
                        }
                        Filler{}
                        eq_axis_bot := Label{
                            width: Fill padding: 0 max_lines: 1 text: "-12"
                            draw_text.color: #x8a8680
                            draw_text.text_style: theme.font_code{font_size: 8.25}
                        }
                    }
                    eq_plot := HourChart{ equalizer: true width: Fill height: Fill }
                }

                View{
                    width: Fill height: 48 flow: Right spacing: 4
                    range_eq_0 := SegBtn{
                        height: 48
                        idle.lbl.text: "16+"
                        active.lbl.text: "16+"
                        idle.lbl.draw_text.text_style: theme.font_code{font_size: 8.25}
                        active.lbl.draw_text.text_style: theme.font_code{font_size: 8.25}
                        press_pad.a11y_name: "Диапазон 16 Герц и выше"
                    }
                    range_eq_1 := SegBtn{
                        height: 48
                        idle.lbl.text: "100+"
                        active.lbl.text: "100+"
                        idle.lbl.draw_text.text_style: theme.font_code{font_size: 8.25}
                        active.lbl.draw_text.text_style: theme.font_code{font_size: 8.25}
                        press_pad.a11y_name: "Диапазон 100 Герц и выше"
                    }
                    range_eq_2 := SegBtn{
                        height: 48
                        idle.lbl.text: "630+"
                        active.lbl.text: "630+"
                        idle.lbl.draw_text.text_style: theme.font_code{font_size: 8.25}
                        active.lbl.draw_text.text_style: theme.font_code{font_size: 8.25}
                        press_pad.a11y_name: "Диапазон 630 Герц и выше"
                    }
                    range_eq_3 := SegBtn{
                        height: 48
                        idle.lbl.text: "4k+"
                        active.lbl.text: "4k+"
                        idle.lbl.draw_text.text_style: theme.font_code{font_size: 8.25}
                        active.lbl.draw_text.text_style: theme.font_code{font_size: 8.25}
                        press_pad.a11y_name: "Диапазон 4 килогерца и выше"
                    }
                }

                band_0 := Band{ controls.slider.slot: 0 }
                band_1 := Band{ controls.slider.slot: 1 }
                band_2 := Band{ controls.slider.slot: 2 }
                band_3 := Band{ controls.slider.slot: 3 }
                band_4 := Band{ controls.slider.slot: 4 }
                band_5 := Band{ controls.slider.slot: 5 }
                band_6 := Band{ controls.slider.slot: 6 }
                band_7 := Band{ controls.slider.slot: 7 }

                eq_pre_div := SolidView{
                    width: Fill height: 1
                    margin: Inset{top: 6 bottom: 4}
                    draw_bg.color: #xffffff1c
                }

                band_pre := Band{
                    head.freq.text: "Преамп"
                    head.freq.draw_text.color: #xf3efe8
                    controls.slider.slot: 8
                }

                btn_eq_reset := View{
                    width: Fill height: 48
                    flow: Overlay align: Center
                    cursor: MouseCursor.Hand
                    margin: Inset{top: 6}
                    label := Label{
                        padding: 0
                        text: "Сбросить эквалайзер"
                        draw_text.color: #xf06a6a
                        draw_text.text_style: theme.font_regular{font_size: 10.25}
                    }
                    press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Сбросить эквалайзер" }
                }
            }
        }
    }

    mod.widgets.EqualizerPage = View{
        visible: false
        width: Fill height: Fill
        flow: Down spacing: 0
        mod.widgets.EqualizerPageContent{}
        eq_rail := PlayerRail{}
    }
}

fn band_db_color(palette: &ThemePalette, slot: usize, gain: f32) -> Vec4f {
    if slot == 8 {
        palette.mint
    } else if gain.is_finite() && gain.abs() >= 0.05 {
        palette.accent_primary
    } else {
        palette.ivory
    }
}

pub(crate) fn sync_eq(ui: &WidgetRef, cx: &mut Cx, eq_group: usize, eq: &EqSettings) {
    if crate::screens::is_classic(ui, cx) {
        classic::sync_eq(ui, cx, eq_group, eq);
        return;
    }
    let palette = render_snapshot().read().palette;
    set_switch_visual(ui, cx, ids!(pref_eq), eq.enabled);
    let preset_lbl = ui.label(cx, ids!(pref_preset.value));
    preset_lbl.set_text(cx, &eq_preset_ru(&eq.preset_name).to_uppercase());
    preset_lbl.set_text_color(cx, palette.accent_primary);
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
        let db_lbl = row.label(cx, ids!(db));
        db_lbl.set_text(cx, &format!("{gain:+.1} дБ").replace('.', ","));
        db_lbl.set_text_color(cx, band_db_color(&palette, slot, gain));
        row.redraw(cx);
    }
    set_player_rail_active(ui, cx, ids!(eq_rail), PlayerRailTarget::Equalizer);
    let rail = ui.widget(cx, ids!(eq_rail));
    for (item_id, target) in PLAYER_RAIL_ITEMS {
        set_tab_visual(&rail, cx, item_id, target == PlayerRailTarget::Equalizer);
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
    if crate::screens::is_classic(ui, cx) {
        classic::apply_palette(ui, cx, palette);
        return;
    }
    ui.label(cx, ids!(btn_eq_reset_top.reset_top_lbl))
        .set_text_color(cx, palette.text_secondary);

    let mut eq_group = ui.widget(cx, ids!(eq_group));
    if palette.is_liquid_glass {
        let border = crate::theme::srgba(0xffffff, 0.10);
        script_apply_eval!(cx, eq_group, {
            draw_bg +: {
                color: #(palette.bg_card)
                border_radius: 12.0
                border_size: 1.0
                border_color: #(border)
            }
        });
        if let Some(mut v) = eq_group.as_view().borrow_mut() {
            v.layout.padding = Inset {
                top: 2.0,
                right: 14.0,
                bottom: 2.0,
                left: 14.0,
            };
        }
    } else {
        script_apply_eval!(cx, eq_group, {
            draw_bg +: {
                color: #(Vec4f::default())
                border_radius: 0.0
                border_size: 0.0
                border_color: #(Vec4f::default())
            }
        });
        if let Some(mut v) = eq_group.as_view().borrow_mut() {
            v.layout.padding = Inset::default();
        }
    }

    crate::screens::apply_switch_palette(ui, cx, ids!(pref_eq), palette);
    tint(
        cx,
        ui.widget(cx, ids!(pref_eq.pref_col.pref_div)),
        palette.hairline,
    );
    tint(
        cx,
        ui.widget(cx, ids!(pref_preset.pref_col.pref_div)),
        palette.hairline,
    );
    ui.label(cx, ids!(pref_preset.value))
        .set_text_color(cx, palette.accent_primary);

    for id in [ids!(eq_axis_top), ids!(eq_axis_mid), ids!(eq_axis_bot)] {
        ui.label(cx, id).set_text_color(cx, palette.text_muted);
    }

    for id in RANGES {
        crate::widgets::primitives::apply_seg_palette(cx, ui.widget(cx, id), palette);
    }

    tint(cx, ui.widget(cx, ids!(eq_pre_div)), palette.hairline_hi);

    let (eq_group, eq) = {
        let snap = render_snapshot().read();
        (snap.eq_group, snap.eq_settings.clone())
    };
    for (slot, id) in BANDS.into_iter().enumerate() {
        let row = ui.widget(cx, id);
        let gain = eq_band_gain(&eq, eq_group, slot);
        row.label(cx, ids!(db))
            .set_text_color(cx, band_db_color(palette, slot, gain));
        row.label(cx, ids!(freq)).set_text_color(
            cx,
            if slot == 8 {
                palette.ivory
            } else {
                palette.text_secondary
            },
        );
        row.widget(cx, ids!(slider)).redraw(cx);
    }

    ui.label(cx, ids!(btn_eq_reset.label))
        .set_text_color(cx, palette.danger_fg);
    ui.widget(cx, ids!(eq_plot)).redraw(cx);
    apply_player_rail_palette(ui, cx, ids!(eq_rail), palette);
}

fn confirm_reset_eq() -> UiAction {
    UiAction::OpenChoices {
        title: "Сбросить эквалайзер?".into(),
        hint: "Настройки всех 32 полос будут заменены.".into(),
        options: vec![ChoiceEntry::new(ChoiceValue::ResetEq, "Сбросить", false)],
    }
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
    if let Some(target) = handle_player_rail_actions(ui, cx, ids!(eq_rail), actions) {
        return vec![UiAction::SwitchPlayerRail(target)];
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

    if tap!(btn_eq_reset) || tap!(btn_eq_reset_top) {
        return vec![confirm_reset_eq()];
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
