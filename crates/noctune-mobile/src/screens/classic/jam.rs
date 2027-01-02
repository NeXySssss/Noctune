use super::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.ClassicJamPage = ScrollYView{
        visible: false
        width: Fill height: Fill
        flow: Down
        View{
            width: Fill height: Fit
            padding: Inset{left: 18 right: 18 top: 12 bottom: 32}
            flow: Down spacing: 14

            jam_heading := Label{
                width: Fill padding: 0 text: "Noctune Jam"
                max_lines: 1 text_overflow: Ellipsis
                draw_text.color: #xfafafa
                draw_text.text_style: theme.font_bold{font_size: 23.0}
            }
            jam_role := Label{
                width: Fill padding: 0 text: "Слушайте вместе"
                max_lines: 1 text_overflow: Ellipsis
                draw_text.color: #xffcc00
                draw_text.text_style: theme.font_bold{font_size: 12.0}
            }

            jam_lobby := View{
                width: Fill height: Fit flow: Down spacing: 10
                btn_host := ClassicAccentBtn{ width: Fill height: 48 content.label.text: "Создать комнату" }
                btn_lan := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "Создать в локальной сети" }
                join_title := Label{
                    width: Fill padding: 0 text: "Войти по коду или адресу"
                    max_lines: 1 text_overflow: Ellipsis
                    draw_text.color: #xfafafa
                    draw_text.text_style: theme.font_bold{font_size: 11.25}
                }
                jam_code_input := ClassicTextField{
                    input.empty_text: "NOCT-XXXX-XXXX или ws://…"
                }
                View{
                    width: Fill height: Fit flow: Right spacing: 8
                    btn_join := ClassicVioletBtn{ width: Fill height: 48 content.label.text: "Присоединиться" }
                    btn_jam_scan_qr := ClassicSubtleBtn{
                        width: Fill height: 48
                        content.label.text: "Сканировать QR"
                        press_pad.a11y_name: "Сканировать QR-код комнаты Jam"
                    }
                }
            }

            jam_live := View{
                width: Fill height: Fit flow: Down spacing: 12
                visible: false
                jam_live_card := RoundedView{
                    width: Fill height: Fit
                    padding: Inset{left: 16 right: 16 top: 16 bottom: 16}
                    draw_bg.color: #x181820
                    draw_bg.border_radius: 7.0
                    draw_bg.border_size: 1.0
                    draw_bg.border_color: #x2c2c38
                    flow: Down spacing: 10

                    View{
                        width: Fill height: Fit flow: Right spacing: 10 align: Align{y: 0.5}
                        jam_address := Label{
                            width: Fill padding: 0 text: ""
                            max_lines: 3 text_overflow: Ellipsis
                            draw_text.color: #xf5f5f7
                            draw_text.text_style: theme.font_bold{font_size: 15.75}
                        }
                        btn_jam_copy := ClassicSubtleBtn{
                            width: Fit height: 48
                            content.label.text: "Копировать"
                            press_pad.a11y_name: "Копировать код комнаты"
                        }
                    }

                    jam_connections := Label{
                        width: Fill padding: 0 text: ""
                        max_lines: 2 text_overflow: Ellipsis
                        draw_text.color: #xc3bfca
                        draw_text.text_style: theme.font_bold{font_size: 9.75}
                    }

                    jam_wave_art := RoundedView{
                        width: Fill height: 68
                        draw_bg +: {
                            border_radius: 5.0
                            accent: #xffcc00
                            bg: #x181820
                            pixel: fn() {
                                let u = self.pos.x
                                let v = self.pos.y
                                let a = 0.52 + 0.26 * sin(u * 5.2 + 0.55)
                                let b = 0.58 - 0.20 * cos(u * 4.8)
                                let w1 = smoothstep(a - 0.03, a + 0.03, v)
                                let w2 = smoothstep(b - 0.03, b + 0.03, v)
                                let c1 = mix(self.bg.xyz, self.accent.xyz * 0.42 + self.bg.xyz * 0.58, w1)
                                let c2 = mix(c1, self.accent.xyz * 0.72 + self.bg.xyz * 0.28, w2 * 0.65)
                                let fade = smoothstep(0.0, 0.08, u) * (1.0 - smoothstep(0.92, 1.0, u))
                                let col = mix(self.bg.xyz, c2, fade * (1.0 - smoothstep(0.84, 1.0, v)))
                                return vec4(col.x, col.y, col.z, 1.0)
                            }
                        }
                    }
                }

                jam_status := Label{
                    width: Fill padding: 0 text: ""
                    max_lines: 4 text_overflow: Ellipsis
                    draw_text.color: #x8e8e9a
                    draw_text.text_style: theme.font_bold{font_size: 9.75}
                }
                btn_jam_queue := ClassicAccentBtn{ width: Fill height: 48 content.label.text: "Общая очередь" }
                btn_leave := ClassicDestructiveBtn{ width: Fill height: 48 content.label.text: "Выйти" }
                jam_help := Label{
                    width: Fill padding: 0 text: ""
                    max_lines: 4 text_overflow: Ellipsis
                    draw_text.color: #xc3bfca
                    draw_text.text_style: theme.font_bold{font_size: 9.75}
                }
            }

            btn_enable_jam := ClassicSubtleBtn{ width: Fill height: 48 content.label.text: "Включить Jam" }
        }
    }
}

pub(crate) fn sync(ui: &WidgetRef, cx: &mut Cx, _state: &MobileState, core: Option<&PlayerCore>) {
    let (jam, enabled) = if let Some(core) = core {
        let st = core.state.read();
        (st.jam.clone(), st.settings.modules.jam_enabled)
    } else {
        (JamSnapshot::default(), true)
    };

    let active = jam.role != JamRole::Off;
    ui.view(cx, ids!(jam_live)).set_visible(cx, active);
    ui.view(cx, ids!(jam_lobby))
        .set_visible(cx, enabled && !active);
    ui.view(cx, ids!(btn_enable_jam)).set_visible(cx, !active);
    ui.label(cx, ids!(btn_enable_jam.label)).set_text(
        cx,
        if enabled {
            "Отключить модуль Jam"
        } else {
            "Включить Jam"
        },
    );

    ui.label(cx, ids!(jam_role)).set_text(
        cx,
        match jam.role {
            JamRole::Off if !enabled => "Модуль выключен",
            JamRole::Off => "Слушайте вместе",
            JamRole::Host => "Вы ведущий",
            JamRole::Guest => "Вы гость",
        },
    );

    let address = current_jam_address(&jam);
    ui.label(cx, ids!(jam_address)).set_text(cx, address);
    ui.view(cx, ids!(btn_jam_copy))
        .set_visible(cx, !address.is_empty());

    let peers_text = plural_ru(jam.peer_count, "участник", "участника", "участников");
    ui.label(cx, ids!(jam_connections))
        .set_text(cx, &format!("Подключений: {peers_text}"));
    ui.label(cx, ids!(jam_status)).set_text(
        cx,
        &format!(
            "{}   ·   P2P: {}   ·   Реле: {}",
            jam.status, jam.p2p_peers, jam.relay_count
        ),
    );
    ui.label(cx, ids!(btn_leave.label)).set_text(
        cx,
        if jam.role == JamRole::Host {
            "Завершить Jam"
        } else {
            "Выйти из комнаты"
        },
    );
    ui.label(cx, ids!(jam_help)).set_text(
        cx,
        if jam.role == JamRole::Host {
            "Передайте код или адрес только участникам комнаты."
        } else {
            "Чтобы предложить трек, нажмите ••• рядом с ним и выберите «Добавить в Jam»."
        },
    );
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    ui.label(cx, ids!(jam_heading))
        .set_text_color(cx, palette.text_primary);
    ui.label(cx, ids!(jam_role))
        .set_text_color(cx, palette.accent_primary);
    ui.label(cx, ids!(join_title))
        .set_text_color(cx, palette.text_primary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_host)),
        palette.accent_primary,
        palette.accent_hover,
    );
    ui.label(cx, ids!(btn_host.label))
        .set_text_color(cx, palette.on_accent);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_lan)),
        palette.bg_hover,
        palette.border_subtle,
    );
    ui.label(cx, ids!(btn_lan.label))
        .set_text_color(cx, palette.text_primary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(jam_code_input)),
        palette.bg_input,
        palette.border_subtle,
    );
    let mut input = ui.widget(cx, ids!(jam_code_input.input));
    let text_fg = palette.text_primary;
    let empty_fg = palette.text_muted;
    let cursor_fg = palette.accent_primary;
    script_apply_eval!(cx, input, {
        draw_text +: {
            color: #(text_fg)
            color_hover: #(text_fg)
            color_focus: #(text_fg)
            color_down: #(text_fg)
            color_empty: #(empty_fg)
            color_empty_hover: #(empty_fg)
            color_empty_focus: #(empty_fg)
        }
        draw_cursor +: { color: #(cursor_fg) }
    });

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_join)),
        palette.accent_surface,
        palette.accent_secondary,
    );
    ui.label(cx, ids!(btn_join.label))
        .set_text_color(cx, palette.text_primary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_jam_scan_qr)),
        palette.bg_hover,
        palette.accent_primary,
    );
    ui.label(cx, ids!(btn_jam_scan_qr.label))
        .set_text_color(cx, palette.accent_primary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(jam_live_card)),
        palette.bg_card,
        palette.border_subtle,
    );
    ui.label(cx, ids!(jam_address))
        .set_text_color(cx, palette.text_primary);
    ui.label(cx, ids!(jam_connections))
        .set_text_color(cx, palette.text_secondary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_jam_copy)),
        palette.bg_hover,
        palette.border_strong,
    );
    ui.label(cx, ids!(btn_jam_copy.label))
        .set_text_color(cx, palette.text_primary);

    let mut wave = ui.widget(cx, ids!(jam_wave_art));
    let accent = palette.accent_primary;
    let bg = palette.bg_card;
    script_apply_eval!(cx, wave, {
        draw_bg +: {
            accent: #(accent)
            bg: #(bg)
        }
    });

    ui.label(cx, ids!(jam_status))
        .set_text_color(cx, palette.text_muted);
    ui.label(cx, ids!(jam_help))
        .set_text_color(cx, palette.text_secondary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_jam_queue)),
        palette.accent_primary,
        palette.accent_hover,
    );
    ui.label(cx, ids!(btn_jam_queue.label))
        .set_text_color(cx, palette.on_accent);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_leave)),
        palette.danger_bg,
        palette.danger_fg,
    );
    ui.label(cx, ids!(btn_leave.label))
        .set_text_color(cx, palette.danger_fg);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_enable_jam)),
        palette.bg_hover,
        palette.border_subtle,
    );
    ui.label(cx, ids!(btn_enable_jam.label))
        .set_text_color(cx, palette.text_primary);
}
