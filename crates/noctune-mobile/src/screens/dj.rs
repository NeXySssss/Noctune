//! DJ Mix settings screen (M10): live crossfade curve, 1-tap style/mode/duration segments, beatmatch, and PlayerRail.

#[path = "classic/dj.rs"]
pub(crate) mod classic;

use crate::runtime;
use crate::screens::{
    apply_player_rail_palette, handle_player_rail_actions, set_player_rail_active,
    PlayerRailTarget,
};
use crate::state::{dj_style_name, MobileState, NavRoute, UiAction};
use crate::theme::ThemePalette;
use crate::widgets::primitives::{set_seg_active, set_switch_visual, tint};
use crate::widgets::touch_pad::tapped;
use makepad_widgets::*;
use noctune_audio::{DjConfig, DjSetMode, DjTransitionStyle};
use noctune_core::{JamRole, PlayerCore, PlayerUiState};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static DJ_CONFIG_SEQ: AtomicU64 = AtomicU64::new(0);
static DJ_CONFIG_APPLY_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static MIX_DISPATCH_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

struct MixDispatchGuard;

impl Drop for MixDispatchGuard {
    fn drop(&mut self) {
        MIX_DISPATCH_IN_FLIGHT.store(false, Ordering::Release);
    }
}

fn can_mix_next(st: &PlayerUiState) -> bool {
    st.jam.role != JamRole::Guest
        && !st.dj_mixing
        && MobileState::current_in_queue(st)
        && st
            .queue_index
            .checked_add(1)
            .is_some_and(|next| next < st.queue.len())
}

const DJ_STYLES: [(&[LiveId], DjTransitionStyle); 5] = [
    (ids!(dj_style_0), DjTransitionStyle::Auto),
    (ids!(dj_style_1), DjTransitionStyle::ClubPhrase),
    (ids!(dj_style_2), DjTransitionStyle::EchoDrop),
    (ids!(dj_style_3), DjTransitionStyle::FilterSweep),
    (ids!(dj_style_4), DjTransitionStyle::RollDrop),
];

const DJ_MODES: [(&[LiveId], DjSetMode); 2] = [
    (ids!(dj_mode_0), DjSetMode::Party),
    (ids!(dj_mode_1), DjSetMode::FullTrack),
];

const DJ_DURATIONS: [(&[LiveId], u8); 3] = [
    (ids!(dj_dur_0), 6),
    (ids!(dj_dur_1), 8),
    (ids!(dj_dur_2), 12),
];

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.DjPageContent = View{
        width: Fill height: Fill
        flow: Down spacing: 0

        ScreenBar{
            height: 52
            padding: Inset{left: 12 right: 12}
            btn_dj_back := HeaderIcon{
                IconBack{} press_pad.a11y_name: "К очереди"
            }
            Filler{}
        }

        dj_stage := View{
            width: Fill height: Fill
            flow: Overlay
            clip_x: true clip_y: true

            dj_guest_help := Note{
                visible: false
                width: Fill
                padding: Inset{left: 24 right: 24 top: 20}
                text: "Сведением управляет ведущий Jam."
            }

            dj_body := ScrollYView{
                width: Fill height: Fill flow: Down
                clip_x: true clip_y: true
                dj_scroll_body := View{
                    width: Fill height: Fit flow: Down spacing: 5
                    padding: Inset{left: 24 right: 24 top: 0 bottom: 24}

                    dj_title := Label{
                        width: Fill padding: 0
                        text: "DJ-сведение"
                        draw_text.color: #xf3efe8
                        draw_text.text_style: theme.font_bold{font_size: 19.5}
                    }
                    dj_subtitle := Label{
                        width: Fill padding: Inset{bottom: 2}
                        text: "Настройте, как один трек переходит в другой"
                        draw_text.color: #x9c9891
                        draw_text.text_style: theme.font_regular{font_size: 9.5}
                    }

                    dj_curve := mod.widgets.DjCurveView{ height: 86 }

                    btn_dj_toggle := DjSwitchRow{
                        pref_col.row.title_col.name.text: "Автосведение"
                        press_pad.a11y_name: "Автоматическое сведение"
                    }

                    dj_kicker_style := SectionTitle{
                        padding: Inset{top: 4 bottom: 0}
                        text: "ТИП ПЕРЕХОДА"
                    }
                    View{
                        width: Fill height: 48 flow: Right spacing: 4
                        dj_style_0 := SegBtn{
                            height: 48
                            idle.padding: Inset{left: 2 right: 2}
                            active.padding: Inset{left: 2 right: 2}
                            idle.lbl.text: "Авто"
                            active.lbl.text: "Авто"
                            idle.lbl.draw_text.text_style: theme.font_regular{font_size: 9.0}
                            active.lbl.draw_text.text_style: theme.font_bold{font_size: 9.0}
                            press_pad.a11y_name: "Тип перехода: Авто"
                        }
                        dj_style_1 := SegBtn{
                            height: 48
                            idle.padding: Inset{left: 2 right: 2}
                            active.padding: Inset{left: 2 right: 2}
                            idle.lbl.text: "Обмен басом"
                            active.lbl.text: "Обмен басом"
                            idle.lbl.draw_text.text_style: theme.font_regular{font_size: 9.0}
                            active.lbl.draw_text.text_style: theme.font_bold{font_size: 9.0}
                            press_pad.a11y_name: "Тип перехода: Обмен басом"
                        }
                        dj_style_2 := SegBtn{
                            height: 48
                            idle.padding: Inset{left: 2 right: 2}
                            active.padding: Inset{left: 2 right: 2}
                            idle.lbl.text: "Эхо"
                            active.lbl.text: "Эхо"
                            idle.lbl.draw_text.text_style: theme.font_regular{font_size: 9.0}
                            active.lbl.draw_text.text_style: theme.font_bold{font_size: 9.0}
                            press_pad.a11y_name: "Тип перехода: Затухание с эхом"
                        }
                    }
                    View{
                        width: Fill height: 48 flow: Right spacing: 4
                        dj_style_3 := SegBtn{
                            height: 48
                            idle.padding: Inset{left: 2 right: 2}
                            active.padding: Inset{left: 2 right: 2}
                            idle.lbl.text: "Через фильтр"
                            active.lbl.text: "Через фильтр"
                            idle.lbl.draw_text.text_style: theme.font_regular{font_size: 9.0}
                            active.lbl.draw_text.text_style: theme.font_bold{font_size: 9.0}
                            press_pad.a11y_name: "Тип перехода: Через фильтр"
                        }
                        dj_style_4 := SegBtn{
                            height: 48
                            idle.padding: Inset{left: 2 right: 2}
                            active.padding: Inset{left: 2 right: 2}
                            idle.lbl.text: "Быстрый"
                            active.lbl.text: "Быстрый"
                            idle.lbl.draw_text.text_style: theme.font_regular{font_size: 9.0}
                            active.lbl.draw_text.text_style: theme.font_bold{font_size: 9.0}
                            press_pad.a11y_name: "Тип перехода: Быстрый"
                        }
                    }

                    dj_kicker_mode := SectionTitle{
                        padding: Inset{top: 4 bottom: 0}
                        text: "КОГДА НАЧИНАТЬ ПЕРЕХОД"
                    }
                    View{
                        width: Fill height: 48 flow: Right spacing: 4
                        dj_mode_0 := SegBtn{
                            height: 48
                            idle.padding: Inset{left: 2 right: 2}
                            active.padding: Inset{left: 2 right: 2}
                            idle.lbl.text: "В середине трека"
                            active.lbl.text: "В середине трека"
                            idle.lbl.draw_text.text_style: theme.font_regular{font_size: 8.75}
                            active.lbl.draw_text.text_style: theme.font_bold{font_size: 8.75}
                            press_pad.a11y_name: "Начинать в середине трека"
                        }
                        dj_mode_1 := SegBtn{
                            height: 48
                            idle.padding: Inset{left: 2 right: 2}
                            active.padding: Inset{left: 2 right: 2}
                            idle.lbl.text: "В конце трека"
                            active.lbl.text: "В конце трека"
                            idle.lbl.draw_text.text_style: theme.font_regular{font_size: 8.75}
                            active.lbl.draw_text.text_style: theme.font_bold{font_size: 8.75}
                            press_pad.a11y_name: "Начинать в конце трека"
                        }
                    }

                    dj_kicker_dur := SectionTitle{
                        padding: Inset{top: 4 bottom: 0}
                        text: "ДЛИТЕЛЬНОСТЬ"
                    }
                    View{
                        width: Fill height: 48 flow: Right spacing: 6
                        dj_dur_0 := SegBtn{
                            height: 48
                            idle.lbl.text: "6 с"
                            active.lbl.text: "6 с"
                            idle.lbl.draw_text.text_style: theme.font_code{font_size: 8.25}
                            active.lbl.draw_text.text_style: theme.font_code{font_size: 8.25}
                            press_pad.a11y_name: "Длительность 6 секунд"
                        }
                        dj_dur_1 := SegBtn{
                            height: 48
                            idle.lbl.text: "8 с"
                            active.lbl.text: "8 с"
                            idle.lbl.draw_text.text_style: theme.font_code{font_size: 8.25}
                            active.lbl.draw_text.text_style: theme.font_code{font_size: 8.25}
                            press_pad.a11y_name: "Длительность 8 секунд"
                        }
                        dj_dur_2 := SegBtn{
                            height: 48
                            idle.lbl.text: "12 с"
                            active.lbl.text: "12 с"
                            idle.lbl.draw_text.text_style: theme.font_code{font_size: 8.25}
                            active.lbl.draw_text.text_style: theme.font_code{font_size: 8.25}
                            press_pad.a11y_name: "Длительность 12 секунд"
                        }
                    }

                    btn_dj_bpm := DjSwitchRow{
                        pref_col.row.title_col.name.text: "Выровнять темп"
                        pref_col.pref_div.visible: false
                        press_pad.a11y_name: "Синхронизация темпа"
                    }

                    dj_div := SolidView{
                        width: Fill height: 1
                        draw_bg.color: #xffffff1c
                    }

                    dj_status_label := Label{
                        width: Fill
                        padding: Inset{top: 6 bottom: 4}
                        max_lines: 2 text_overflow: Ellipsis
                        text: ""
                        draw_text.color: #x8a8680
                        draw_text.text_style: theme.font_code{font_size: 8.25}
                    }

                    btn_dj_mix_now := IvoryBtn{
                        width: Fill height: 48
                        content.label.text: "Свести со следующим треком"
                        press_pad.a11y_name: "Свести со следующим треком"
                    }
                    btn_sort_mix := MatteBtn{
                        width: Fill height: 48
                        content.label.text: "Подобрать порядок треков"
                        press_pad.a11y_name: "Подобрать порядок треков"
                    }
                }
            }
        }
    }

    mod.widgets.DjPage = View{
        visible: false
        width: Fill height: Fill
        flow: Down spacing: 0
        mod.widgets.DjPageContent{}
        dj_rail := PlayerRail{}
    }
}

pub(crate) fn sync_state(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    st: &PlayerUiState,
) {
    if state.interface == crate::state::MobileInterface::Classic {
        classic::sync_state(ui, cx, state, st);
        return;
    }
    if state.route != NavRoute::DjMix {
        return;
    }
    let guest = st.jam.role == JamRole::Guest;
    ui.view(cx, ids!(dj_body)).set_visible(cx, !guest);
    ui.label(cx, ids!(dj_guest_help)).set_visible(cx, guest);

    set_player_rail_active(ui, cx, ids!(dj_rail), PlayerRailTarget::Dj);

    if guest {
        return;
    }

    let has_current = MobileState::current_in_queue(st);
    let upcoming =
        MobileState::visible_queue_range(st.queue.len(), st.queue_index, has_current, false).len();
    let mixing = st.dj_mixing || MIX_DISPATCH_IN_FLIGHT.load(Ordering::Acquire);
    let ready = can_mix_next(st) && !mixing;

    ui.view(cx, ids!(btn_dj_mix_now)).set_visible(cx, ready);
    ui.view(cx, ids!(btn_sort_mix)).set_visible(cx, upcoming > 1);
    set_switch_visual(ui, cx, ids!(btn_dj_toggle), st.dj_enabled);
    set_switch_visual(ui, cx, ids!(btn_dj_bpm), st.dj_beatmatch);

    for (id, style) in DJ_STYLES {
        set_seg_active(ui, cx, id, st.dj_style == style);
    }
    for (id, mode) in DJ_MODES {
        set_seg_active(ui, cx, id, st.dj_set_mode == mode);
    }
    for (id, secs) in DJ_DURATIONS {
        set_seg_active(ui, cx, id, (st.dj_transition_secs - f32::from(secs)).abs() < 0.5);
    }

    let mode_upper = match st.dj_set_mode {
        DjSetMode::Party => "В СЕРЕДИНЕ",
        DjSetMode::FullTrack => "В КОНЦЕ",
    };
    let summary = format!(
        "{} · {:.0} С · {}",
        dj_style_name(st.dj_style).to_uppercase(),
        st.dj_transition_secs,
        mode_upper
    );
    ui.label(cx, ids!(dj_curve.summary)).set_text(cx, &summary);
    ui.widget(cx, ids!(dj_curve.curve)).redraw(cx);

    let status = if mixing {
        "ОЧЕРЕДЬ · ИДЁТ ПЕРЕХОД МЕЖДУ ТРЕКАМИ"
    } else if !ready {
        "ОЧЕРЕДЬ · ДОБАВЬТЕ СЛЕДУЮЩИЙ ТРЕК ДЛЯ СВЕДЕНИЯ"
    } else {
        "ОЧЕРЕДЬ · МОЖНО НАЧАТЬ ПЕРЕХОД СЕЙЧАС"
    };
    ui.label(cx, ids!(dj_status_label)).set_text(cx, status);
}

pub(crate) fn sync(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    core: Option<&PlayerCore>,
) {
    if state.interface == crate::state::MobileInterface::Classic {
        classic::sync(ui, cx, state, core);
        return;
    }
    if let Some(core) = core {
        let st = core.state.read();
        sync_state(ui, cx, state, &st);
    } else if state.route == NavRoute::DjMix {
        set_player_rail_active(ui, cx, ids!(dj_rail), PlayerRailTarget::Dj);
    }
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    if crate::screens::is_classic(ui, cx) {
        classic::apply_palette(ui, cx, palette);
        return;
    }
    ui.label(cx, ids!(dj_guest_help))
        .set_text_color(cx, palette.text_secondary);
    ui.label(cx, ids!(dj_title)).set_text_color(cx, palette.ivory);
    ui.label(cx, ids!(dj_subtitle))
        .set_text_color(cx, palette.text_secondary);

    crate::widgets::primitives::tint_card_surface(
        cx,
        ui.widget(cx, ids!(dj_curve)),
        palette,
        palette.bg_card,
        Vec4f::default(),
        0.0,
        12.0,
    );
    ui.label(cx, ids!(dj_curve.top_labels.outgoing_lbl))
        .set_text_color(cx, palette.accent_primary);
    ui.label(cx, ids!(dj_curve.top_labels.incoming_lbl))
        .set_text_color(cx, palette.mint);
    ui.label(cx, ids!(dj_curve.summary))
        .set_text_color(cx, palette.text_secondary);
    ui.widget(cx, ids!(dj_curve.curve)).redraw(cx);

    for id in [
        ids!(dj_kicker_style),
        ids!(dj_kicker_mode),
        ids!(dj_kicker_dur),
    ] {
        ui.label(cx, id).set_text_color(cx, palette.text_muted);
    }

    for id in DJ_STYLES
        .iter()
        .map(|(id, _)| *id)
        .chain(DJ_MODES.iter().map(|(id, _)| *id))
        .chain(DJ_DURATIONS.iter().map(|(id, _)| *id))
    {
        crate::widgets::primitives::apply_seg_palette(cx, ui.widget(cx, id), palette);
    }

    crate::screens::apply_switch_palette(ui, cx, ids!(btn_dj_toggle), palette);
    tint(
        cx,
        ui.widget(cx, ids!(btn_dj_toggle.pref_col.pref_div)),
        palette.hairline,
    );
    crate::screens::apply_switch_palette(ui, cx, ids!(btn_dj_bpm), palette);

    tint(cx, ui.widget(cx, ids!(dj_div)), palette.hairline_hi);
    ui.label(cx, ids!(dj_status_label))
        .set_text_color(cx, palette.text_muted);

    tint(cx, ui.widget(cx, ids!(btn_dj_mix_now)), palette.cta_bg);
    ui.label(cx, ids!(btn_dj_mix_now.label))
        .set_text_color(cx, palette.cta_fg);

    crate::widgets::primitives::tint_card_surface(
        cx,
        ui.widget(cx, ids!(btn_sort_mix)),
        palette,
        palette.bg_card,
        Vec4f::default(),
        0.0,
        10.0,
    );
    ui.label(cx, ids!(btn_sort_mix.label))
        .set_text_color(cx, palette.ivory);

    apply_player_rail_palette(ui, cx, ids!(dj_rail), palette);
}

pub(crate) fn apply_dj_update(f: impl FnOnce(&mut DjConfig)) {
    if let Some(core) = runtime::get_core() {
        let is_local = !core.playback_target().is_remote();
        let cfg = {
            let mut st = core.state.write();
            let mut cfg = DjConfig {
                enabled: st.dj_enabled,
                style: st.dj_style,
                set_mode: st.dj_set_mode,
                transition_secs: st.dj_transition_secs,
                beatmatch: st.dj_beatmatch,
            };
            f(&mut cfg);
            cfg.transition_secs = if cfg.transition_secs.is_finite() {
                cfg.transition_secs.clamp(4.0, 16.0)
            } else {
                8.0
            };
            st.dj_enabled = cfg.enabled;
            st.dj_style = cfg.style;
            st.dj_set_mode = cfg.set_mode;
            st.dj_transition_secs = cfg.transition_secs;
            st.dj_beatmatch = cfg.beatmatch;
            if is_local {
                st.settings.dj_enabled = cfg.enabled;
                st.settings.dj_style = cfg.style.as_str_id().to_string();
                st.settings.dj_set_mode = cfg.set_mode.as_str_id().to_string();
                st.settings.dj_transition_secs = cfg.transition_secs;
                st.settings.dj_beatmatch = cfg.beatmatch;
            }
            cfg
        };
        let seq = DJ_CONFIG_SEQ.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        runtime::spawn(async move {
            let _guard = DJ_CONFIG_APPLY_LOCK.lock().await;
            if DJ_CONFIG_SEQ.load(Ordering::Acquire) != seq {
                return;
            }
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
        can_mix_next(&st)
    };
    if !available {
        return UiAction::ShowToast("Нет доступного следующего трека для сведения".into());
    }
    if MIX_DISPATCH_IN_FLIGHT
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return UiAction::ShowToast("Переход уже запускается…".into());
    }
    runtime::spawn(async move {
        let _guard = MixDispatchGuard;
        core.trigger_dj_mix_now().await;
    });
    UiAction::ShowToast("Сводим следующий трек…".into())
}

pub(crate) fn handle_actions(
    ui: &WidgetRef,
    cx: &mut Cx,
    actions: &Actions,
    state: &mut MobileState,
) -> Vec<UiAction> {
    if state.interface == crate::state::MobileInterface::Classic {
        return classic::handle_actions(ui, cx, actions, state);
    }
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
    if let Some(target) = handle_player_rail_actions(ui, cx, ids!(dj_rail), actions) {
        return vec![UiAction::SwitchPlayerRail(target)];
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
    for (id, style) in DJ_STYLES {
        if tapped(ui.widget(cx, id), actions, cx) {
            apply_dj_update(|cfg| cfg.style = style);
            state.playback_stamp = None;
            return vec![UiAction::SyncUi];
        }
    }
    for (id, mode) in DJ_MODES {
        if tapped(ui.widget(cx, id), actions, cx) {
            apply_dj_update(|cfg| cfg.set_mode = mode);
            state.playback_stamp = None;
            return vec![UiAction::SyncUi];
        }
    }
    for (id, secs) in DJ_DURATIONS {
        if tapped(ui.widget(cx, id), actions, cx) {
            apply_dj_update(|cfg| cfg.transition_secs = f32::from(secs));
            state.playback_stamp = None;
            return vec![UiAction::SyncUi];
        }
    }
    if tap!(btn_dj_mix_now) {
        state.playback_stamp = None;
        return vec![mix_next_track(), UiAction::SyncUi];
    }
    if tap!(btn_sort_mix) {
        let core = core.clone();
        runtime::spawn(async move {
            core.sort_queue_for_dj_mix().await;
        });
        return vec![UiAction::ShowToast("Подбираем порядок треков…".into())];
    }

    Vec::new()
}
