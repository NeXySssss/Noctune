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
            press_pad := mod.widgets.TouchPad{ press_feedback: false a11y_name: "Закрыть меню действий" }
        }

        track_actions_panel := RoundedView{
            width: Fill height: 480
            flow: Down spacing: 8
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
                width: Fill height: Fit flow: Down spacing: 4
                action_title := Label{
                    width: Fill padding: 0 max_lines: 2 text_overflow: Ellipsis
                    text: "" draw_text.color: #xffffff
                    draw_text.text_style: theme.font_bold{font_size: 15.75}
                }
                action_artist := Label{
                    width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                    text: "" draw_text.color: #xb7b4cd
                    draw_text.text_style: theme.font_regular{font_size: 11.25}
                }
            }
            actions_scroll := ScrollYView{
                width: Fill height: Fill
                flow: Down
                View{
                    width: Fill height: Fit flow: Down spacing: 8
                    btn_send_jam := ClassicVioletBtn{ visible: false width: Fill height: 50 content.label.text: "Добавить в Jam" }
                    btn_next_up := ClassicAccentBtn{ width: Fill height: 50 content.label.text: "Играть следующим" }
                    btn_append := ClassicSubtleBtn{ width: Fill height: 50 content.label.text: "В конец очереди" }
                    btn_track_like := ClassicSubtleBtn{ visible: false width: Fill height: 50 content.label.text: "В избранное" }
                    btn_save_track := ClassicSubtleBtn{ width: Fill height: 50 content.label.text: "Скачать для офлайна" }
                    btn_track_uncensor := ClassicSubtleBtn{ width: Fill height: 50 content.label.text: "Оригинал / Explicit" }
                    btn_remove_entry := ClassicDestructiveBtn{ width: Fill height: 50 content.label.text: "Убрать из очереди" }
                }
            }
            btn_actions_back := ClassicGlassPill{ width: Fill height: 48 content.label.text: "Отмена" }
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
                draw_text.text_style: theme.font_regular{font_size: 9.5}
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
            press_pad := mod.widgets.TouchPad{ press_feedback: false a11y_name: "Закрыть выбор" }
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
                    draw_text.text_style: theme.font_bold{font_size: 12.75}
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
    for id in [
        ids!(btn_append),
        ids!(btn_track_like),
        ids!(btn_save_track),
        ids!(btn_track_uncensor),
    ] {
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

    super::apply_auth_overlay_palette(ui, cx, palette, true);
}
