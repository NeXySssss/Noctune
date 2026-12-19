use super::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.ClassicTrackActionsSheet = SolidView{
        visible: false
        width: Fill height: Fill
        flow: Down
        draw_bg.color: #x00000099

        actions_scrim := View{
            flow: Overlay
            width: Fill height: Fill show_bg: true
            draw_bg.color: #x00000000
            press_pad := mod.widgets.TouchPad{ a11y_name: "Закрыть меню действий" }
        }

        track_actions_panel := RoundedView{
            width: Fill height: Fit
            flow: Down spacing: 6
            draw_bg.border_radius: 12.0
            draw_bg.border_size: 1.0
            draw_bg.border_color: #x342f3c
            draw_bg.color: #x211e26
            padding: Inset{
                top: 20
                bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 12.0
                left: mod.widgets.SAFE_INSET_PAD_LEFT + 18.0
                right: mod.widgets.SAFE_INSET_PAD_RIGHT + 18.0
            }
            View{
                width: Fill height: Fit flow: Down spacing: 8
                action_title := Label{
                    width: Fill padding: 0 max_lines: 2 text_overflow: Ellipsis
                    text: "" draw_text.color: #xffffff
                    draw_text.text_style: theme.font_bold{font_size: 21.0}
                }
                action_artist := Label{
                    width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                    text: "" draw_text.color: #xb7b4cd
                    draw_text.text_style: theme.font_regular{font_size: 15.0}
                }
                btn_send_jam := ClassicVioletBtn{ visible: false width: Fill height: 50 content.label.text: "Добавить в Jam" }
                btn_next_up := ClassicAccentBtn{ width: Fill height: 50 content.label.text: "Играть следующим" }
                btn_append := ClassicSubtleBtn{ width: Fill height: 50 content.label.text: "В конец очереди" }
                btn_track_like := ClassicSubtleBtn{ visible: false width: Fill height: 50 content.label.text: "В избранное" }
                btn_save_track := ClassicSubtleBtn{ width: Fill height: 50 content.label.text: "Скачать для офлайна" }
                btn_remove_entry := ClassicDestructiveBtn{ width: Fill height: 50 content.label.text: "Убрать из очереди" }
                btn_actions_back := ClassicGlassPill{ width: Fill height: 48 content.label.text: "Отмена" }
            }
        }
    }

    mod.widgets.ClassicToastBar = View{
        width: Fill height: Fill
        align: Align{x: 0.5 y: 1.0}
        padding: Inset{
            top: mod.widgets.SAFE_INSET_PAD_TOP
            left: mod.widgets.SAFE_INSET_PAD_LEFT + 16.0
            right: mod.widgets.SAFE_INSET_PAD_RIGHT + 16.0
            bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM
        }

        toast_bar := RoundedView{
            visible: false
            width: Fill height: Fit
            margin: Inset{bottom: 82.0}
            padding: Inset{left: 14 right: 14 top: 10 bottom: 10}
            draw_bg.color: #x1b1b24
            draw_bg.border_radius: 7.0
            draw_bg.border_size: 1.0
            draw_bg.border_color: #x343444
            toast_label := Label{
                width: Fill padding: 0
                max_lines: 2 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xf5f5f7
                draw_text.text_style: theme.font_regular{font_size: 12.5}
            }
        }
    }

    mod.widgets.ClassicAuthOverlay = SolidView{
        visible: false
        width: Fill height: Fill
        flow: Down spacing: 16
        align: Center
        draw_bg.color: #x000000
        padding: Inset{
            left: mod.widgets.SAFE_INSET_PAD_LEFT + 22.0
            right: mod.widgets.SAFE_INSET_PAD_RIGHT + 22.0
            top: mod.widgets.SAFE_INSET_PAD_TOP + 32.0
            bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 32.0
        }

        auth_card := RoundedView{
            width: Fill height: Fit
            padding: Inset{left: 20 right: 20 top: 24 bottom: 24}
            flow: Down spacing: 14
            draw_bg.color: #x161618
            draw_bg.border_radius: 8.5
            draw_bg.border_size: 1.0
            draw_bg.border_color: #x2c2c38

            Label{
                padding: 0
                text: "Noctune"
                draw_text.color: #xffffff
                draw_text.text_style: theme.font_bold{font_size: 24.0}
            }
            Label{
                width: Fill padding: 0
                text: "Подтвердите вход в Яндексе и вернитесь в Noctune. Пароль остаётся у Яндекса."
                draw_text.color: #xc3c3c9
                draw_text.text_style: theme.font_regular{font_size: 13.0}
            }
            btn_login := ClassicAccentBtn{ width: Fill height: 50 content.label.text: "Войти через Яндекс" }
            login_hint := Label{
                width: Fill padding: 0 text: ""
                draw_text.color: #xffd426
                draw_text.text_style: theme.font_bold{font_size: 15.0}
            }
            btn_local := ClassicSubtleBtn{ visible: false width: Fill height: 48 content.label.text: "Открыть скачанные треки" }
            btn_open_oauth := ClassicSubtleBtn{ visible: false width: Fill height: 48 content.label.text: "Открыть Яндекс ещё раз" }
            btn_auth_close := ClassicGlassPill{ visible: false width: Fill height: 48 content.label.text: "Закрыть" press_pad.a11y_name: "Закрыть окно входа" }
            auth_error := Label{
                width: Fill padding: 0
                text: ""
                draw_text.color: #xff453a
                draw_text.text_style: theme.font_regular{font_size: 12.5}
            }
        }
    }

    mod.widgets.ClassicChoiceSheet = View{
        visible: false
        width: Fill height: Fill
        flow: Down

        choice_scrim := SolidView{
            width: Fill height: Fill flow: Overlay
            draw_bg.color: #x00000000
            press_pad := mod.widgets.TouchPad{ a11y_name: "Закрыть выбор" }
        }

        choice_panel := RoundedView{
            width: Fill height: 420
            flow: Overlay
            draw_bg.color: #x211e26
            draw_bg.border_radius: 12.0
            draw_bg.border_size: 1.0
            draw_bg.border_color: #x342f3c
            padding: Inset{
                top: 0
                bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 12.0
                left: mod.widgets.SAFE_INSET_PAD_LEFT + 16.0
                right: mod.widgets.SAFE_INSET_PAD_RIGHT + 16.0
            }

            View{
                width: Fill height: Fill
                padding: Inset{top: 26}
                flow: Down spacing: 8
                choice_title := Label{
                    width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                    text: "" draw_text.color: #xfff8ff
                    draw_text.text_style: theme.font_bold{font_size: 17.0}
                }
                choice_hint := ClassicNote{}
                choice_list := mod.widgets.ClassicChoiceList{}
                choice_cancel := mod.widgets.ClassicChoiceButton{
                    height: 48
                    content.align: Center
                    content.label.width: Fit
                    content.label.text: "Отмена"
                    draw_bg.color: #x3a3149
                }
            }

            // >= 48dp drag grip touch area positioned cleanly at the top edge
            choice_grip := View{
                width: Fill height: 48 flow: Overlay
                align: Align{x: 0.5 y: 0.30}
                RoundedView{width: 36 height: 4 draw_bg.color: #x9d94a6 draw_bg.border_radius: 1.0}
                press_pad := mod.widgets.TouchPad{pull_player: true a11y_name: "Потяните вниз, чтобы закрыть"}
            }
        }
    }
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    tint_with_border(
        cx,
        ui.widget(cx, ids!(toast_bar)),
        palette.bg_elevated,
        palette.border_strong,
    );
    ui.label(cx, ids!(toast_label))
        .set_text_color(cx, palette.text_primary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(choice_panel)),
        palette.bg_elevated,
        palette.border_subtle,
    );
    tint_with_border(
        cx,
        ui.widget(cx, ids!(choice_cancel)),
        palette.bg_hover,
        palette.border_subtle,
    );
    ui.label(cx, ids!(choice_cancel.label))
        .set_text_color(cx, palette.text_primary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(track_actions_panel)),
        palette.bg_elevated,
        palette.border_subtle,
    );
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_send_jam)),
        palette.accent_surface,
        palette.accent_secondary,
    );
    ui.label(cx, ids!(btn_send_jam.label))
        .set_text_color(cx, palette.text_primary);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_next_up)),
        palette.accent_primary,
        palette.accent_hover,
    );
    ui.label(cx, ids!(btn_next_up.label))
        .set_text_color(cx, palette.on_accent);
    for id in [ids!(btn_append), ids!(btn_track_like), ids!(btn_save_track)] {
        tint_with_border(
            cx,
            ui.widget(cx, id),
            palette.bg_hover,
            palette.border_subtle,
        );
        ui.label(cx, &[id[0], id!(label)])
            .set_text_color(cx, palette.text_primary);
    }
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_remove_entry)),
        palette.danger_bg,
        palette.danger_fg,
    );
    ui.label(cx, ids!(btn_remove_entry.label))
        .set_text_color(cx, palette.danger_fg);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_actions_back)),
        palette.bg_card,
        palette.border_subtle,
    );
    ui.label(cx, ids!(btn_actions_back.label))
        .set_text_color(cx, palette.text_primary);

    tint(cx, ui.widget(cx, ids!(auth_overlay)), palette.bg_outer);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(auth_card)),
        palette.bg_card,
        palette.border_subtle,
    );
    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_login)),
        palette.accent_primary,
        palette.accent_hover,
    );
    ui.label(cx, ids!(btn_login.label))
        .set_text_color(cx, palette.on_accent);
    ui.label(cx, ids!(login_hint))
        .set_text_color(cx, palette.accent_primary);
    for id in [ids!(btn_local), ids!(btn_open_oauth), ids!(btn_auth_close)] {
        tint_with_border(
            cx,
            ui.widget(cx, id),
            palette.bg_hover,
            palette.border_subtle,
        );
        ui.label(cx, &[id[0], id!(label)])
            .set_text_color(cx, palette.text_primary);
    }
}
