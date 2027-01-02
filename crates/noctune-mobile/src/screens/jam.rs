//! Noctune Jam screen (M12): matte live session card, 42-bar sync wave, join lobby, and toggle.

#[path = "classic/jam.rs"]
pub(crate) mod classic;

use crate::runtime;
use crate::state::{plural_ru, MobileState, NavRoute, UiAction};
use crate::theme::ThemePalette;
use crate::widgets::{set_switch_visual, tapped, tint, tint_with_border};
use makepad_widgets::*;
use noctune_core::{JamRole, JamSnapshot, PlayerCore};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.JamPage = ScrollYView{
        visible: false
        width: Fill height: Fill
        flow: Down
        show_bg: true
        draw_bg.color: #x08080a

        jam_scroll_body := View{
            width: Fill height: Fit
            padding: Inset{left: 24 right: 24 top: 16 bottom: 32}
            flow: Down spacing: 14

            View{
                width: Fill height: Fit
                flow: Down spacing: 4
                jam_heading := Label{
                    width: Fill padding: 0 text: "Noctune Jam"
                    max_lines: 1 text_overflow: Ellipsis
                    draw_text.color: #xf3efe8
                    draw_text.text_style: theme.font_bold{font_size: 20.0}
                }
                jam_role := Label{
                    width: Fill padding: 0 text: "КОМНАТА НЕ АКТИВНА"
                    max_lines: 1 text_overflow: Ellipsis
                    draw_text.color: #x8a8680
                    draw_text.text_style: theme.font_code{font_size: 8.25}
                }
            }

            jam_live := View{
                width: Fill height: Fit flow: Down spacing: 12
                visible: false

                jam_live_card := RoundedView{
                    width: Fill height: Fit
                    padding: Inset{left: 18 right: 18 top: 16 bottom: 16}
                    draw_bg.color: #x111114
                    draw_bg.border_radius: 8.0
                    draw_bg.border_size: 0.0
                    draw_bg.border_color: #x00000000
                    flow: Down spacing: 12

                    View{
                        width: Fill height: Fit flow: Right spacing: 8 align: Align{y: 0.5}
                        jam_status_dot := RoundedView{
                            width: 7 height: 7
                            draw_bg.color: #x38d9a9
                            draw_bg.border_radius: 1.75
                        }
                        jam_status := Label{
                            width: Fill padding: 0 text: "СВЯЗЬ НАСТРОЕНА · СИНХРОННО"
                            max_lines: 2 text_overflow: Ellipsis
                            draw_text.color: #x38d9a9
                            draw_text.text_style: theme.font_code{font_size: 8.25}
                        }
                    }

                    View{
                        width: Fill height: Fit flow: Down spacing: 4
                        View{
                            width: Fill height: Fit flow: Right spacing: 8 align: Align{y: 0.5}
                            jam_address := Label{
                                width: Fill padding: 0 text: ""
                                max_lines: 2 text_overflow: Ellipsis
                                draw_text.color: #xf3efe8
                                draw_text.text_style: theme.font_code{font_size: 12.25}
                            }
                            btn_jam_copy := RoundedView{
                                flow: Overlay
                                width: Fit height: 48
                                align: Center
                                cursor: MouseCursor.Hand
                                draw_bg.color: #x18181c
                                draw_bg.border_radius: 12.0
                                draw_bg.border_size: 0.0
                                draw_bg.border_color: #x00000000
                                content := View{
                                    width: Fit height: Fill
                                    padding: Inset{left: 12 right: 12}
                                    flow: Right spacing: 6 align: Align{y: 0.5}
                                    IconCopy{}
                                    label := Label{
                                        padding: 0
                                        max_lines: 1 text_overflow: Ellipsis
                                        text: "Код"
                                        draw_text.color: #xf3efe8
                                        draw_text.text_style: theme.font_bold{font_size: 9.75}
                                    }
                                }
                                press_pad := TouchPad{
                                    width: Fill height: Fill radius: 12.0
                                    a11y_name: "Копировать код комнаты"
                                }
                            }
                        }
                        jam_connections := Label{
                            width: Fill padding: 0 text: ""
                            max_lines: 2 text_overflow: Ellipsis
                            draw_text.color: #x9c9891
                            draw_text.text_style: theme.font_regular{font_size: 9.75}
                        }
                    }

                    jam_wave_art := RoundedView{
                        width: Fill height: 28
                        draw_bg +: {
                            border_radius: 0.0
                            accent: #xff6b2c
                            bg: #x111114
                            progress: 0.54
                            pixel: fn() {
                                let w = max(self.rect_size.x, 1.0)
                                let h = max(self.rect_size.y, 1.0)
                                let px = self.pos.x * w
                                let py = self.pos.y * h
                                let count = 42.0
                                let step = w / count
                                let idx = floor(px / step)
                                let local_x = px - idx * step
                                let bar_on = step(0.0, local_x) * step(local_x, 2.0) * step(idx, count - 0.5)
                                let u = idx / count
                                let amp = clamp(
                                    0.18
                                    + 0.44 * pow(sin(u * 3.14159), 0.75)
                                    + 0.22 * abs(sin(idx * 1.17 + 0.4))
                                    + 0.14 * abs(cos(idx * 2.03)),
                                    0.14,
                                    1.0
                                )
                                let bh = max(3.0, h * amp)
                                let top = (h - bh) * 0.5
                                let in_y = step(top, py) * step(py, top + bh)
                                let bar_mask = bar_on * in_y
                                let active = step(idx + 0.5, clamp(self.progress, 0.0, 1.0) * count)
                                let unplayed = mix(self.bg.rgb, vec3(1.0, 1.0, 1.0), 0.14)
                                let bar_col = mix(unplayed, self.accent.rgb, active)
                                let col = mix(self.bg.rgb, bar_col, bar_mask)
                                return vec4(col.x, col.y, col.z, 1.0)
                            }
                        }
                    }

                    jam_card_sep := SolidView{ width: Fill height: 1 draw_bg.color: #xffffff0f }

                    View{
                        width: Fill height: Fit flow: Right spacing: 8
                        btn_jam_queue := IvoryBtn{
                            width: Fill height: 48
                            content.padding: Inset{left: 8 right: 8}
                            content.label.draw_text.text_style: theme.font_bold{font_size: 9.75}
                            content.label.text: "Общая очередь"
                        }
                        btn_leave := DestructiveBtn{
                            width: Fit height: 48
                            content.padding: Inset{left: 14 right: 14}
                            content.label.draw_text.text_style: theme.font_bold{font_size: 9.75}
                            content.label.text: "Завершить"
                        }
                    }
                }

                jam_help := Label{
                    width: Fill padding: 0 text: ""
                    max_lines: 4 text_overflow: Ellipsis
                    draw_text.color: #x9c9891
                    draw_text.text_style: theme.font_regular{font_size: 9.0}
                }

                jam_live_div := SolidView{ width: Fill height: 1 draw_bg.color: #xffffff1c }
            }

            jam_lobby := View{
                width: Fill height: Fit flow: Down spacing: 12

                jam_host_wrap := View{
                    width: Fill height: Fit flow: Down spacing: 8
                    btn_host := IvoryBtn{
                        width: Fill height: 48
                        content.label.text: "Создать комнату"
                    }
                }

                join_title := Label{
                    width: Fill padding: Inset{top: 2} text: "ВОЙТИ ПО КОДУ ИЛИ АДРЕСУ"
                    max_lines: 1 text_overflow: Ellipsis
                    draw_text.color: #x8a8680
                    draw_text.text_style: theme.font_code{font_size: 8.25}
                }

                jam_code_input := TextField{
                    input.empty_text: "Код NOCT-XXXX или ссылка"
                }

                View{
                    width: Fill height: Fit flow: Right spacing: 8
                    btn_join := MatteBtn{
                        width: Fill height: 48
                        content.padding: Inset{left: 6 right: 6}
                        content.label.draw_text.text_style: theme.font_bold{font_size: 9.5}
                        content.label.text: "Присоединиться"
                    }
                    btn_jam_scan_qr := MatteBtn{
                        width: Fill height: 48
                        content.padding: Inset{left: 6 right: 6}
                        content.label.draw_text.text_style: theme.font_bold{font_size: 9.5}
                        content.label.text: "Сканировать QR"
                        press_pad.a11y_name: "Сканировать QR-код комнаты Jam"
                    }
                }
                btn_lan := MatteBtn{
                    width: Fill height: 48
                    content.padding: Inset{left: 10 right: 10}
                    content.label.draw_text.text_style: theme.font_bold{font_size: 9.5}
                    content.label.text: "Создать в локальной сети"
                }
            }

            jam_mod_div := SolidView{ width: Fill height: 1 draw_bg.color: #xffffff0f }

            btn_enable_jam := TogglePreference{
                height: 68
                pref_col.row.title_col.name.text: "Модуль Noctune Jam"
                pref_col.row.title_col.sub.visible: true
                pref_col.row.title_col.sub.max_lines: 2
                pref_col.row.title_col.sub.text: "Зашифрованная комната без регистрации"
                pref_col.pref_div.visible: false
                press_pad.a11y_name: "Модуль Noctune Jam"
            }
        }
    }
}

fn current_jam_address(jam: &JamSnapshot) -> &str {
    if jam.room_code.is_empty() {
        &jam.room_url
    } else {
        &jam.room_code
    }
}

pub(crate) fn sync(ui: &WidgetRef, cx: &mut Cx, state: &MobileState, core: Option<&PlayerCore>) {
    if state.interface == crate::state::MobileInterface::Classic {
        classic::sync(ui, cx, state, core);
        return;
    }
    let (jam, enabled, progress) = if let Some(core) = core {
        let st = core.state.read();
        let frac = if st.duration_secs.is_finite()
            && st.duration_secs > 0.0
            && st.position_secs.is_finite()
        {
            (st.position_secs / st.duration_secs).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (st.jam.clone(), st.settings.modules.jam_enabled, frac)
    } else {
        (JamSnapshot::default(), true, 0.54)
    };

    let active = jam.role != JamRole::Off;
    ui.view(cx, ids!(jam_live)).set_visible(cx, active);
    ui.view(cx, ids!(jam_lobby))
        .set_visible(cx, enabled && !active);
    ui.view(cx, ids!(jam_host_wrap))
        .set_visible(cx, enabled && !active);
    ui.view(cx, ids!(jam_mod_div))
        .set_visible(cx, enabled && !active);
    set_switch_visual(ui, cx, ids!(btn_enable_jam), enabled);

    if active {
        let mut wave = ui.widget(cx, ids!(jam_wave_art));
        script_apply_eval!(cx, wave, {
            draw_bg +: {
                progress: #(progress)
            }
        });
    }

    let role_lbl = ui.label(cx, ids!(jam_role));
    match jam.role {
        JamRole::Off if !enabled => {
            role_lbl.set_text(cx, "МОДУЛЬ ВЫКЛЮЧЕН");
            role_lbl.set_text_color(cx, state.palette.text_muted);
        }
        JamRole::Off => {
            role_lbl.set_text(cx, "КОМНАТА НЕ АКТИВНА");
            role_lbl.set_text_color(cx, state.palette.text_muted);
        }
        JamRole::Host => {
            role_lbl.set_text(cx, "ВЫ ВЕДУЩИЙ · СОВМЕСТНЫЙ ЭФИР");
            role_lbl.set_text_color(cx, state.palette.mint);
        }
        JamRole::Guest => {
            role_lbl.set_text(cx, "ВЫ ГОСТЬ · ОБЩИЙ ЭФИР");
            role_lbl.set_text_color(cx, state.palette.accent_primary);
        }
    }

    let address = current_jam_address(&jam);
    ui.label(cx, ids!(jam_address)).set_text(cx, address);
    ui.view(cx, ids!(btn_jam_copy))
        .set_visible(cx, !address.is_empty());

    let peers_text = plural_ru(jam.peer_count, "участник", "участника", "участников");
    ui.label(cx, ids!(jam_connections))
        .set_text(cx, &format!("Подключений: {peers_text}"));

    let status_text = if jam.p2p_peers > 0 {
        "ПРЯМОЕ СОЕДИНЕНИЕ · СИНХРОННО"
    } else if jam.relay_count > 0 || !jam.room_code.is_empty() || !jam.room_url.is_empty() {
        "СВЯЗЬ НАСТРОЕНА · СИНХРОННО"
    } else {
        "ПОДКЛЮЧЕНИЕ · СИНХРОННО"
    };
    ui.label(cx, ids!(jam_status)).set_text(cx, status_text);

    ui.label(cx, ids!(btn_leave.label)).set_text(
        cx,
        if jam.role == JamRole::Host {
            "Завершить"
        } else {
            "Выйти"
        },
    );
    ui.label(cx, ids!(jam_help)).set_text(
        cx,
        if jam.role == JamRole::Host {
            "Передайте код только участникам комнаты. Гость может предложить трек через меню действий."
        } else {
            "Чтобы предложить трек, откройте меню действий рядом с треком и выберите «Добавить в Jam»."
        },
    );
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    if crate::screens::is_classic(ui, cx) {
        classic::apply_palette(ui, cx, palette);
        return;
    }
    tint(cx, ui.widget(cx, ids!(page_jam)), palette.bg_outer);
    ui.label(cx, ids!(jam_heading))
        .set_text_color(cx, palette.ivory);
    ui.label(cx, ids!(join_title))
        .set_text_color(cx, palette.text_muted);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_host)),
        palette.cta_bg,
        Vec4f::default(),
    );
    ui.label(cx, ids!(btn_host.label))
        .set_text_color(cx, palette.cta_fg);

    crate::widgets::primitives::tint_card_surface(
        cx,
        ui.widget(cx, ids!(btn_join)),
        palette,
        palette.bg_card,
        Vec4f::default(),
        0.0,
        10.0,
    );
    ui.label(cx, ids!(btn_join.label))
        .set_text_color(cx, palette.ivory);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_jam_scan_qr)),
        palette.bg_hover,
        palette.accent_primary,
    );
    ui.label(cx, ids!(btn_jam_scan_qr.label))
        .set_text_color(cx, palette.accent_primary);

    crate::widgets::primitives::tint_card_surface(
        cx,
        ui.widget(cx, ids!(btn_lan)),
        palette,
        palette.bg_card,
        Vec4f::default(),
        0.0,
        10.0,
    );
    ui.label(cx, ids!(btn_lan.label))
        .set_text_color(cx, palette.text_secondary);

    tint(cx, ui.widget(cx, ids!(jam_code_input)), Vec4f::default());
    tint(
        cx,
        ui.widget(cx, ids!(jam_code_input.underline)),
        palette.hairline_hi,
    );

    crate::widgets::primitives::tint_card_surface(
        cx,
        ui.widget(cx, ids!(jam_live_card)),
        palette,
        palette.bg_card,
        Vec4f::default(),
        0.0,
        12.0,
    );
    tint(cx, ui.widget(cx, ids!(jam_status_dot)), palette.mint);
    ui.label(cx, ids!(jam_status))
        .set_text_color(cx, palette.mint);
    ui.label(cx, ids!(jam_address))
        .set_text_color(cx, palette.ivory);
    ui.label(cx, ids!(jam_connections))
        .set_text_color(cx, palette.text_secondary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_jam_copy)),
        palette.bg_hover,
        Vec4f::default(),
    );
    ui.label(cx, ids!(btn_jam_copy.label))
        .set_text_color(cx, palette.ivory);

    let mut wave = ui.widget(cx, ids!(jam_wave_art));
    let accent = palette.accent_primary;
    let bg = palette.bg_card;
    script_apply_eval!(cx, wave, {
        draw_bg +: {
            accent: #(accent)
            bg: #(bg)
        }
    });

    tint(cx, ui.widget(cx, ids!(jam_card_sep)), palette.hairline);
    tint(cx, ui.widget(cx, ids!(jam_live_div)), palette.hairline_hi);
    tint(cx, ui.widget(cx, ids!(jam_mod_div)), palette.hairline);
    ui.label(cx, ids!(jam_help))
        .set_text_color(cx, palette.text_secondary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_jam_queue)),
        palette.cta_bg,
        Vec4f::default(),
    );
    ui.label(cx, ids!(btn_jam_queue.label))
        .set_text_color(cx, palette.cta_fg);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_leave)),
        palette.danger_bg,
        Vec4f::default(),
    );
    ui.label(cx, ids!(btn_leave.label))
        .set_text_color(cx, palette.danger_fg);

    crate::screens::apply_switch_palette(ui, cx, ids!(btn_enable_jam), palette);
    let mod_row = ui.widget(cx, ids!(btn_enable_jam));
    mod_row
        .label(cx, ids!(pref_col.row.title_col.name))
        .set_text_color(cx, palette.ivory);
    mod_row
        .label(cx, ids!(pref_col.row.title_col.sub))
        .set_text_color(cx, palette.text_secondary);
}

pub(crate) fn handle_actions(
    ui: &WidgetRef,
    cx: &mut Cx,
    actions: &Actions,
    state: &mut MobileState,
) -> Vec<UiAction> {
    let mut out = Vec::new();
    if state.route != NavRoute::Jam {
        return out;
    }
    let core = runtime::get_core();

    if tapped(ui.widget(cx, ids!(btn_enable_jam)), actions, cx) {
        if let Some(core) = core {
            let was_enabled = core.state.read().settings.modules.jam_enabled;
            let active = core.state.read().jam.role != JamRole::Off;
            if was_enabled && active {
                core.stop_jam();
            }
            core.mutate_modules(|m| m.jam_enabled = !m.jam_enabled);
            out.push(UiAction::SyncUi);
        }
        return out;
    }

    if tapped(ui.widget(cx, ids!(btn_host)), actions, cx) {
        if let Some(core) = core {
            if let Some(code) = core.start_jam_host() {
                if !code.is_empty() {
                    out.push(UiAction::ShowToast(format!("Комната создана: {code}")));
                }
                out.push(UiAction::SyncUi);
            }
        }
        return out;
    }

    if tapped(ui.widget(cx, ids!(btn_lan)), actions, cx) {
        if let Some(core) = core {
            core.start_jam_lan_host();
            out.push(UiAction::SyncUi);
        }
        return out;
    }

    if tapped(ui.widget(cx, ids!(btn_jam_scan_qr)), actions, cx) {
        out.push(UiAction::OpenQrScanner);
        return out;
    }

    let join_submitted = tapped(ui.widget(cx, ids!(btn_join)), actions, cx)
        || ui
            .text_input(cx, ids!(jam_code_input.input))
            .returned(actions)
            .is_some();
    if join_submitted {
        let raw_code = ui
            .text_input(cx, ids!(jam_code_input.input))
            .text()
            .trim()
            .to_owned();
        if raw_code.is_empty() {
            out.push(UiAction::ShowToast("Введите код или адрес комнаты".into()));
        } else if let Some(core) = core {
            let code = noctune_cache::parse_jam_pairing_input(&raw_code).unwrap_or(raw_code);
            cx.set_key_focus(Area::Empty);
            cx.hide_text_ime();
            core.join_jam_room(code);
            ui.text_input(cx, ids!(jam_code_input.input))
                .set_text(cx, "");
            out.push(UiAction::SyncUi);
        }
        return out;
    }

    if tapped(ui.widget(cx, ids!(btn_jam_copy)), actions, cx) {
        if let Some(core) = core {
            let addr = {
                let st = core.state.read();
                current_jam_address(&st.jam).to_owned()
            };
            if !addr.is_empty() {
                out.push(UiAction::CopyToClipboard(addr));
                out.push(UiAction::ShowToast("Код комнаты скопирован".into()));
            }
        }
        return out;
    }

    if tapped(ui.widget(cx, ids!(btn_leave)), actions, cx) {
        if let Some(core) = core {
            core.stop_jam();
            out.push(UiAction::SyncUi);
        }
        return out;
    }

    if tapped(ui.widget(cx, ids!(btn_jam_queue)), actions, cx) {
        out.push(UiAction::Navigate(NavRoute::Queue));
        return out;
    }

    out
}
