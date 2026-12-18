use super::*;

#[derive(Clone, PartialEq)]
pub(super) enum ChoiceValue {
    Accent(&'static str),
    Background(&'static str),
    Fade(u8),
    LyricsOffset(i32),
    CoverLimit(u64),
    ClearCovers,
    DjTransition(DjTransitionStyle),
    DjMode(DjSetMode),
    DjDuration(u8),
    MovePlaylist(String, Option<String>),
    NewPlaylistFolder(String),
}

#[derive(Clone)]
pub(super) struct ChoiceEntry {
    value: ChoiceValue,
    label: String,
    current: bool,
}

impl ChoiceEntry {
    pub(super) fn new(value: ChoiceValue, label: impl Into<String>, current: bool) -> Self {
        Self { value, label: label.into(), current }
    }
}

#[derive(Script, ScriptHook, Widget)]
pub struct ChoiceList {
    #[deref]
    view: View,
}

impl Widget for ChoiceList {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let options = LISTS.read().choice_entries.clone();
        while let Some(step) = self.view.draw_walk(cx, scope, walk).step() {
            if let Some(mut list) = step.as_portal_list().borrow_mut() {
                list.set_item_range(cx, 0, options.len());
                while let Some(index) = list.next_visible_item(cx) {
                    let Some(option) = options.get(index) else { continue };
                    let template = match (&option.value, option.current) {
                        (ChoiceValue::ClearCovers, _) => id!(Destructive),
                        (_, true) => id!(Current),
                        _ => id!(Option),
                    };
                    let item = list.item(cx, index, template);
                    let text = if option.current {
                        format!("✓  {}", option.label)
                    } else {
                        option.label.clone()
                    };
                    item.set_text(cx, &text);
                    item.draw_all_unscoped(cx);
                }
            }
        }
        DrawStep::done()
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }
}

impl App {
    pub(super) fn open_choices(
        &mut self,
        cx: &mut Cx,
        title: &str,
        hint: &str,
        options: Vec<ChoiceEntry>,
    ) {
        if options.is_empty() { return; }
        let current = options.iter().position(|row| row.current).unwrap_or_default();
        LISTS.write().choice_entries = Arc::new(options);
        self.choice_open = true;
        self.choice_height = 0.0;
        self.resize_choices(cx);
        self.ui.label(cx, ids!(choice_title)).set_text(cx, title);
        self.ui.label(cx, ids!(choice_hint)).set_text(cx, hint);
        self.ui.label(cx, ids!(choice_hint)).set_visible(cx, !hint.is_empty());
        self.ui.view(cx, ids!(choice_sheet)).set_visible(cx, true);
        let list = self.ui.portal_list(cx, ids!(choice_list.list));
        list.stop_scrolling();
        list.set_first_id_and_scroll(current.saturating_sub(2), 0.0);
        self.ui.redraw(cx);
    }

    pub(super) fn resize_choices(&mut self, cx: &mut Cx) {
        let available = self.ui.widget(cx, ids!(shell_view)).area().rect(cx).size.y;
        let count = LISTS.read().choice_entries.len();
        let wanted = 180.0 + 54.0 * count as f64;
        let height = wanted.min((available - 24.0).max(190.0)).min(510.0);
        if (height - self.choice_height).abs() >= 1.0 {
            self.choice_height = height;
            let mut panel = self.ui.widget(cx, ids!(choice_panel));
            script_apply_eval!(cx, panel, {height: #(height)});
        }
    }

    pub(super) fn close_choices(&mut self, cx: &mut Cx) {
        self.choice_open = false;
        self.ui.view(cx, ids!(choice_sheet)).set_visible(cx, false);
        LISTS.write().choice_entries = Arc::new(Vec::new());
        self.ui.redraw(cx);
    }

    pub(super) fn choice_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        if self.ui.button(cx, ids!(choice_cancel)).clicked(actions)
            || contact(self.ui.widget(cx, ids!(choice_scrim.press_pad)), actions) == Contact::Tap
        {
            self.close_choices(cx);
            return;
        }
        let list = self.ui.portal_list(cx, ids!(choice_list.list));
        for (index, item) in list.items_with_actions(actions) {
            if !item.as_button().clicked(actions) { continue; }
            let selected = LISTS.read().choice_entries.get(index).map(|row| (row.value.clone(), row.current));
            if let Some((value, current)) = selected {
                self.close_choices(cx);
                if !current { self.apply_choice(cx, value); }
                return;
            }
        }
    }
}

#[cfg(all(test, not(target_os = "android")))]
mod tests {
    use super::*;

    #[test]
    fn mobile_script_builds_navigation_and_choice_sheet() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        let mut app = cx.with_vm(|vm| {
            let value = <App as AppMain>::script_mod(vm);
            assert!(value.as_object().is_some(), "mobile script did not create an app");
            App::script_from_value(vm, value)
        });
        for id in [
            ids!(nav_search.press_pad) as &[LiveId],
            ids!(nav_library.press_pad),
            ids!(choice_list.list),
            ids!(choice_cancel),
        ] {
            assert_ne!(app.ui.widget(&mut cx, id).widget_uid(), WidgetUid(0));
        }
        assert!(!app.ui.view(&mut cx, ids!(choice_sheet)).visible());
        app.open_choices(
            &mut cx,
            "Плавный переход",
            "",
            vec![ChoiceEntry::new(ChoiceValue::Fade(0), "Выключен", true)],
        );
        assert!(app.ui.view(&mut cx, ids!(choice_sheet)).visible());
        assert!(app.go_back(&mut cx));
        assert!(LISTS.read().choice_entries.is_empty());
        assert!(!app.ui.view(&mut cx, ids!(choice_sheet)).visible());
    }
}
