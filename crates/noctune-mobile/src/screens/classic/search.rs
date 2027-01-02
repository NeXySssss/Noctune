use super::*;
use crate::widgets::tint_with_border;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.ClassicSearchPage = View{
        visible: false
        width: Fill height: Fill
        flow: Down spacing: 0

        ClassicScreenBar{
            padding: Inset{left: 12 right: 16}
            btn_search_back := ClassicHeaderIcon{
                ClassicIconBack{}
                press_pad.a11y_name: "Назад"
            }
            search_title := ClassicScreenTitle{
                text: "Поиск"
                draw_text.text_style: theme.font_bold{font_size: 18.75}
            }
        }

        search_field := ClassicTextField{
            width: Fill
            height: 52
            margin: Inset{left: 16 right: 16 top: 0 bottom: 4}
            padding: Inset{left: 14 right: 4}
            draw_bg.border_radius: 7.0
            input.empty_text: "Трек, артист или альбом"
            input.return_key_type: Search

            btn_search_clear := ClassicHeaderIcon{
                visible: false
                ClassicIconClose{}
                press_pad.a11y_name: "Очистить"
            }
        }

        View{
            width: Fill height: 54
            flow: Right spacing: 0
            padding: Inset{left: 12 right: 12}
            filter_0 := ClassicSegChip{ idle.lbl.text: "Треки" active.lbl.text: "Треки" press_pad.a11y_name: "Треки" }
            Filler{}
            filter_1 := ClassicSegChip{ idle.lbl.text: "Артисты" active.lbl.text: "Артисты" press_pad.a11y_name: "Артисты" }
            Filler{}
            filter_2 := ClassicSegChip{ idle.lbl.text: "Альбомы" active.lbl.text: "Альбомы" press_pad.a11y_name: "Альбомы" }
            Filler{}
            filter_3 := ClassicSegChip{ idle.lbl.text: "Плейлисты" active.lbl.text: "Плейлисты" press_pad.a11y_name: "Плейлисты" }
        }

        search_status_label := Label{
            visible: false
            width: Fill
            padding: Inset{left: 16 right: 16 top: 4 bottom: 4}
            max_lines: 1 text_overflow: Ellipsis
            text: ""
            draw_text.color: #x88889a
            draw_text.text_style: theme.font_bold{font_size: 8.25}
        }

        search_list := ClassicSearchList{}
    }
}

pub(crate) fn sync(ui: &WidgetRef, cx: &mut Cx, state: &MobileState, core: Option<&PlayerCore>) {
    let mode = core
        .map(|c| c.state.read().settings.effective_provider_mode())
        .unwrap_or(state.provider_mode);
    super::sync_search_placeholder(ui, cx, mode);
    for (i, id) in [
        ids!(filter_0),
        ids!(filter_1),
        ids!(filter_2),
        ids!(filter_3),
    ]
    .into_iter()
    .enumerate()
    {
        set_seg_active(ui, cx, id, i == state.search_filter);
    }
    let input_text = ui.text_input(cx, ids!(search_field.input)).text();
    let has_text = !input_text.is_empty();
    ui.view(cx, ids!(btn_search_clear))
        .set_visible(cx, has_text);
    // Classic Search is pushed from Home: always keep its Back button visible.
    ui.view(cx, ids!(btn_search_back)).set_visible(cx, true);

    let (in_progress, has_response, has_entries) = {
        let snap = render_snapshot().read();
        (
            snap.search_in_progress,
            snap.search_has_response,
            !snap.search_entries.is_empty(),
        )
    };
    let q_trimmed = if !state.search_query.trim().is_empty() {
        state.search_query.trim()
    } else {
        input_text.trim()
    };
    let show_status = !q_trimmed.is_empty() && (in_progress || has_response);
    let status_lbl = ui.label(cx, ids!(search_status_label));
    status_lbl.set_visible(cx, show_status);
    if show_status {
        let q_up = q_trimmed.to_uppercase();
        let unified_active = state
            .unified_search
            .as_ref()
            .is_some_and(|u| u.query.trim().eq_ignore_ascii_case(q_trimmed));
        let text =
            super::format_search_status(&q_up, in_progress, has_entries, mode, unified_active);
        status_lbl.set_text(cx, &text);
    }
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    ui.label(cx, ids!(search_title))
        .set_text_color(cx, palette.text_primary);
    ui.label(cx, ids!(search_status_label))
        .set_text_color(cx, palette.text_secondary);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(search_field)),
        palette.bg_input,
        palette.border_subtle,
    );
    let mut input = ui.widget(cx, ids!(search_field.input));
    script_apply_eval!(cx, input, {
        draw_text +: {
            color: #(palette.text_primary),
            color_hover: #(palette.text_primary),
            color_focus: #(palette.text_primary),
            color_down: #(palette.text_primary),
            color_empty: #(palette.text_muted),
            color_empty_hover: #(palette.text_muted),
            color_empty_focus: #(palette.text_muted),
        }
        draw_cursor +: { color: #(palette.accent_primary) }
    });
    for id in [
        ids!(filter_0),
        ids!(filter_1),
        ids!(filter_2),
        ids!(filter_3),
    ] {
        let chip = ui.view(cx, id);
        chip.label(cx, ids!(idle.lbl))
            .set_text_color(cx, palette.text_secondary);
        chip.label(cx, ids!(active.lbl))
            .set_text_color(cx, palette.accent_primary);
        tint(
            cx,
            chip.widget(cx, ids!(active.indicator_wrap.indicator)),
            palette.accent_primary,
        );
    }
}
