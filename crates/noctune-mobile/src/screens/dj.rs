//! DJ Mix settings screen: transition style, set mode, duration, beatmatch, and instant mix.

use crate::runtime;
use crate::state::{dj_style_name, ChoiceEntry, ChoiceValue, MobileState, NavRoute, UiAction};
use crate::theme::ThemePalette;
use crate::widgets::primitives::{set_switch_visual, tint, tint_with_border};
use crate::widgets::touch_pad::tapped;
use makepad_widgets::*;
use noctune_audio::{DjConfig, DjSetMode, DjTransitionStyle};
use noctune_core::{JamRole, PlayerCore, PlayerUiState};

const DJ_DIVIDERS: [&[LiveId]; 4] = [
    ids!(dj_div_0),
    ids!(dj_div_1),
    ids!(dj_div_2),
    ids!(dj_div_3),
];

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.DjPage = View{
        visible: false
        width: Fill height: Fill
        flow: Down

        ScreenBar{
            btn_dj_back := HeaderIcon{
                IconBack{} press_pad.a11y_name: "К очереди"
            }
            ScreenTitle{ text: "DJ-сведение" }
        }

        dj_guest_help := Note{
            visible: false
            padding: Inset{left: 16 right: 16 top: 20}
            text: "Сведением управляет ведущий Jam."
        }

        dj_body := ScrollYView{
            width: Fill height: Fill flow: Down
            View{
                width: Fill height: Fit flow: Down spacing: 10
                padding: Inset{left: 16 right: 16 top: 8 bottom: 24}
                Note{ text: "Настройте, как один трек переходит в другой." }

                dj_card := RoundedView{
                    width: Fill height: Fit flow: Down
                    padding: Inset{left: 12 right: 12 top: 2 bottom: 2}
                    draw_bg.color: #x211e26
                    draw_bg.border_radius: 7.0
                    draw_bg.border_size: 1.0
                    draw_bg.border_color: #x302b38

                    btn_dj_toggle := DjSwitchRow{
                        row.name.text: "Автосведение"
                        press_pad.a11y_name: "Автоматическое сведение"
                    }
                    dj_div_0 := SolidView{ width: Fill height: 1 draw_bg.color: #x35313b }
                    btn_dj_style := Preference{
                        row.name.text: "Тип перехода"
                        row.value.text: "Авто"
                    }
                    dj_div_1 := SolidView{ width: Fill height: 1 draw_bg.color: #x35313b }
                    btn_dj_mode := Preference{
                        row.name.text: "Начало"
                        row.value.text: "В середине"
                    }
                    dj_div_2 := SolidView{ width: Fill height: 1 draw_bg.color: #x35313b }
                    btn_seconds := Preference{
                        row.name.text: "Длительность"
                        row.value.width: 64
                        row.value.text: "8 с"
                    }
                    dj_div_3 := SolidView{ width: Fill height: 1 draw_bg.color: #x35313b }
                    btn_dj_bpm := DjSwitchRow{
                        row.name.text: "Выровнять темп"
                        press_pad.a11y_name: "Синхронизация темпа"
                    }
                }

                SectionTitle{ text: "Очередь" }
                btn_dj_mix_now := AccentBtn{ width: Fill content.label.text: "Свести со следующим треком" }
                btn_sort_mix := SubtleBtn{ width: Fill content.label.text: "Подобрать порядок треков" }
                dj_status_label := Note{ text: "" }
            }
        }
    }
}

pub(crate) fn sync_state(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    st: &PlayerUiState,
) {
    if state.route != NavRoute::DjMix {
        return;
    }
    let guest = st.jam.role == JamRole::Guest;
    ui.view(cx, ids!(dj_body)).set_visible(cx, !guest);
    ui.label(cx, ids!(dj_guest_help)).set_visible(cx, guest);

    let has_current = MobileState::current_in_queue(st);
    let upcoming = MobileState::visible_queue_range(st.queue.len(), st.queue_index, has_current, false).len();
    let ready = st.current_track.is_some() && upcoming > 0 && !st.dj_mixing;

    ui.view(cx, ids!(btn_dj_mix_now)).set_visible(cx, ready);
    ui.view(cx, ids!(btn_sort_mix)).set_visible(cx, upcoming > 1);
    set_switch_visual(ui, cx, ids!(btn_dj_toggle), st.dj_enabled);
    set_switch_visual(ui, cx, ids!(btn_dj_bpm), st.dj_beatmatch);

    ui.label(cx, ids!(btn_dj_style.value))
        .set_text(cx, dj_style_name(st.dj_style));
    ui.label(cx, ids!(btn_dj_mode.value)).set_text(
        cx,
        match st.dj_set_mode {
            DjSetMode::Party => "В середине",
            DjSetMode::FullTrack => "В конце",
        },
    );
    ui.label(cx, ids!(btn_seconds.value))
        .set_text(cx, &format!("{:.0} с", st.dj_transition_secs));
    let status = if st.dj_mixing {
        "Идёт переход между треками"
    } else if !ready {
        "Добавьте следующий трек в очередь, чтобы запустить сведение."
    } else {
        "Можно начать переход, не дожидаясь конца трека."
    };
    ui.label(cx, ids!(dj_status_label)).set_text(cx, status);
}

pub(crate) fn sync(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    core: Option<&PlayerCore>,
) {
    if let Some(core) = core {
        let st = core.state.read();
        sync_state(ui, cx, state, &st);
    }
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    tint_with_border(
        cx,
        ui.widget(cx, ids!(dj_card)),
        palette.bg_card,
        palette.border_subtle,
    );
    for id in DJ_DIVIDERS {
        tint(cx, ui.widget(cx, id), palette.border_subtle);
    }
    crate::screens::apply_switch_palette(ui, cx, ids!(btn_dj_toggle), palette);
    crate::screens::apply_switch_palette(ui, cx, ids!(btn_dj_bpm), palette);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_dj_mix_now)),
        palette.accent_primary,
        palette.accent_hover,
    );
    ui.label(cx, ids!(btn_dj_mix_now.label))
        .set_text_color(cx, palette.on_accent);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_sort_mix)),
        palette.bg_hover,
        palette.border_subtle,
    );
    ui.label(cx, ids!(btn_sort_mix.label))
        .set_text_color(cx, palette.text_primary);
}

pub(crate) fn apply_dj_update(f: impl FnOnce(&mut DjConfig)) {
    if let Some(core) = runtime::get_core() {
        let mut cfg = {
            let st = core.state.read();
            DjConfig {
                enabled: st.dj_enabled,
                style: st.dj_style,
                set_mode: st.dj_set_mode,
                transition_secs: st.dj_transition_secs,
                beatmatch: st.dj_beatmatch,
            }
        };
        f(&mut cfg);
        runtime::spawn(async move {
            core.set_dj_config(
                cfg.enabled,
                cfg.style,
                cfg.set_mode,
                cfg.transition_secs,
                cfg.beatmatch,
            )
            .await;
        });
    }
}

pub(crate) fn mix_next_track() -> UiAction {
    let Some(core) = runtime::get_core() else {
        return UiAction::ShowToast("Нет доступного следующего трека для сведения".into());
    };
    let available = {
        let st = core.state.read();
        st.jam.role != JamRole::Guest
            && !st.dj_mixing
            && MobileState::current_in_queue(&st)
            && st.queue_index + 1 < st.queue.len()
    };
    if available {
        runtime::spawn(async move {
            core.trigger_dj_mix_now().await;
        });
        UiAction::ShowToast("Сводим следующий трек…".into())
    } else {
        UiAction::ShowToast("Нет доступного следующего трека для сведения".into())
    }
}

pub(crate) fn handle_actions(
    ui: &WidgetRef,
    cx: &mut Cx,
    actions: &Actions,
    state: &mut MobileState,
) -> Vec<UiAction> {
    if state.route != NavRoute::DjMix {
        return Vec::new();
    }
    macro_rules! tap {
        ($id:ident) => {
            tapped(ui.widget(cx, ids!($id)), actions, cx)
        };
    }

    if tap!(btn_dj_back) {
        return vec![UiAction::GoBack];
    }

    let Some(core) = runtime::get_core() else {
        return Vec::new();
    };
    if core.state.read().jam.role == JamRole::Guest {
        return Vec::new();
    }

    if tap!(btn_dj_toggle) {
        apply_dj_update(|cfg| cfg.enabled = !cfg.enabled);
        state.playback_stamp = None;
        return vec![UiAction::SyncUi];
    }
    if tap!(btn_dj_bpm) {
        apply_dj_update(|cfg| cfg.beatmatch = !cfg.beatmatch);
        state.playback_stamp = None;
        return vec![UiAction::SyncUi];
    }
    if tap!(btn_dj_mix_now) {
        return vec![mix_next_track()];
    }
    if tap!(btn_sort_mix) {
        let core = core.clone();
        runtime::spawn(async move {
            core.sort_queue_for_dj_mix().await;
        });
        return Vec::new();
    }
    if tap!(btn_dj_style) {
        use DjTransitionStyle::*;
        let current = core.state.read().dj_style;
        return vec![UiAction::OpenChoices {
            title: "Тип перехода".into(),
            hint: String::new(),
            options: [Auto, ClubPhrase, EchoDrop, FilterSweep, RollDrop]
                .into_iter()
                .map(|style| {
                    ChoiceEntry::new(
                        ChoiceValue::DjTransition(style),
                        dj_style_name(style),
                        style == current,
                    )
                })
                .collect(),
        }];
    }
    if tap!(btn_dj_mode) {
        let current = core.state.read().dj_set_mode;
        return vec![UiAction::OpenChoices {
            title: "Когда начинать переход".into(),
            hint: String::new(),
            options: [
                (DjSetMode::Party, "В середине трека"),
                (DjSetMode::FullTrack, "В конце трека"),
            ]
            .into_iter()
            .map(|(mode, label)| ChoiceEntry::new(ChoiceValue::DjMode(mode), label, mode == current))
            .collect(),
        }];
    }
    if tap!(btn_seconds) {
        let current = core.state.read().dj_transition_secs;
        return vec![UiAction::OpenChoices {
            title: "Длина перехода".into(),
            hint: String::new(),
            options: [6, 8, 12]
                .into_iter()
                .map(|seconds| {
                    ChoiceEntry::new(
                        ChoiceValue::DjDuration(seconds),
                        format!("{seconds} с"),
                        f32::from(seconds) == current,
                    )
                })
                .collect(),
        }];
    }

    Vec::new()
}
