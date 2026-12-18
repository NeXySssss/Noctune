use super::*;

#[derive(Clone, PartialEq)]
pub(super) enum LibraryMode { Play, Random, Smart, Dj }

#[derive(Clone, PartialEq)]
pub(super) enum ChoiceValue {
    Library(LibraryMode),
    Quality(AudioQuality),
    Preset(&'static str),
    Coat(noctune_cache::settings::CatCoat),
    Room(String),
    Wave(String),
    Logout,
    ResetEq,
    ResetColors,
    TrackWave,
    MixNow,
    SleepMenu,
    SleepAfterTrack,
    SleepMinutes(Option<u64>),
    Accent(&'static str),
    Background(&'static str),
    Fade(u8),
    LyricsOffset(i32),
    CoverLimit(u64),
    ClearCovers,
    Queue(queue_screen::QueueChoice),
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
                        (ChoiceValue::Accent(_) | ChoiceValue::Background(_), _) => id!(Shade),
                        (ChoiceValue::Logout | ChoiceValue::ResetEq | ChoiceValue::ResetColors | ChoiceValue::ClearCovers | ChoiceValue::Queue(queue_screen::QueueChoice::Clear { .. } | queue_screen::QueueChoice::ReviewClear), _) => id!(Destructive),
                        (_, true) => id!(Current),
                        _ => id!(Option),
                    };
                    let item = list.item(cx, index, template);
                    let text = if option.current {
                        format!("✓  {}", option.label)
                    } else {
                        option.label.clone()
                    };
                    if template == id!(Shade) {
                        use noctune_cache::palette::{ACCENT_PRESETS, BG_PRESETS};
                        let color = match option.value {
                            ChoiceValue::Accent(id) => ACCENT_PRESETS.iter().find(|p| p.id == id).map(|p| p.primary_hex),
                            ChoiceValue::Background(id) => BG_PRESETS.iter().find(|p| p.id == id).map(|p| p.outer_hex),
                            _ => None,
                        };
                        let sample = item.widget(cx, ids!(sample));
                        tint(cx, sample, srgb(color.unwrap_or(0)));
                        item.widget(cx, ids!(select)).set_text(cx, &text);
                    } else {
                        item.set_text(cx, &text);
                    }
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

pub(super) struct SheetMotion {
    start: std::time::Instant,
    frame: NextFrame,
    from: f64,
    closing: bool,
}

fn eased(t: f64) -> f64 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

impl App {
    fn place_sheet(&self, cx: &mut Cx, offset: f64) {
        let panel = self.ui.widget(cx, ids!(choice_panel));
        let mut walk = panel.walk(cx);
        walk.margin.top = offset;
        walk.margin.bottom = -offset;
        panel.as_view().set_walk(cx, walk);
        self.ui.redraw(cx);
    }

    fn animate_sheet(&mut self, cx: &mut Cx, from: f64, closing: bool) {
        if REDUCE_MOTION.load(std::sync::atomic::Ordering::Relaxed) {
            if closing { self.close_choices(cx); } else { self.place_sheet(cx, 0.0); }
            return;
        }
        self.place_sheet(cx, from);
        self.sheet_motion = Some(SheetMotion {
            start: std::time::Instant::now(), frame: cx.new_next_frame(), from, closing,
        });
    }

    pub(super) fn sheet_frame(&mut self, cx: &mut Cx, ne: &NextFrameEvent) {
        let Some(m) = &mut self.sheet_motion else { return };
        if !ne.set.contains(&m.frame) { return; }
        let closing = m.closing;
        let t = m.start.elapsed().as_secs_f64() / if closing { 0.14 } else { 0.21 };
        let end = if closing { self.choice_height } else { 0.0 };
        let y = m.from + (end - m.from) * eased(t);
        if t >= 1.0 {
            self.sheet_motion = None;
            if closing { self.close_choices(cx); return; }
        } else {
            m.frame = cx.new_next_frame();
        }
        self.place_sheet(cx, y);
    }

    pub(super) fn dismiss_sheet(&mut self, cx: &mut Cx) {
        if self.sheet_motion.as_ref().is_some_and(|m| m.closing) { return; }
        let offset = self.ui.widget(cx, ids!(choice_panel)).walk(cx).margin.top;
        self.animate_sheet(cx, offset, true);
    }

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
        cx.set_key_focus(Area::Empty);
        cx.hide_text_ime();
        self.choice_open = true;
        self.choice_height = 0.0;
        self.ui.label(cx, ids!(choice_title)).set_text(cx, title);
        self.ui.label(cx, ids!(choice_hint)).set_text(cx, hint);
        self.ui.label(cx, ids!(choice_hint)).set_visible(cx, !hint.is_empty());
        self.resize_choices(cx);
        self.ui.view(cx, ids!(choice_sheet)).set_visible(cx, true);
        let list = self.ui.portal_list(cx, ids!(choice_list.list));
        list.stop_scrolling();
        list.set_first_id_and_scroll(current.saturating_sub(2), 0.0);
        self.animate_sheet(cx, self.choice_height, false);
    }

    pub(super) fn resize_choices(&mut self, cx: &mut Cx) {
        let surface = if self.now_playing_open { ids!(now_playing_overlay) } else { ids!(shell_view) };
        let available = self.ui.widget(cx, surface).area().rect(cx).size.y;
        let count = LISTS.read().choice_entries.len();
        let wanted = (if self.ui.label(cx, ids!(choice_hint)).visible() { 192.0 } else { 144.0 }) + 56.0 * count as f64;
        let height = wanted.min((available - 24.0).max(190.0)).min(590.0);
        if (height - self.choice_height).abs() >= 1.0 {
            self.choice_height = height;
            let mut panel = self.ui.widget(cx, ids!(choice_panel));
            script_apply_eval!(cx, panel, {height: #(height)});
        }
    }

    pub(super) fn close_choices(&mut self, cx: &mut Cx) {
        self.sheet_motion = None;
        self.choice_open = false;
        self.ui.view(cx, ids!(choice_sheet)).set_visible(cx, false);
        LISTS.write().choice_entries = Arc::new(Vec::new());
        self.ui.redraw(cx);
    }

    pub(super) fn choice_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        if self.sheet_motion.as_ref().is_some_and(|m| m.closing) { return; }
        match contact(self.ui.widget(cx, ids!(choice_grip.press_pad)), actions) {
            // With reduced motion TouchPad emits a discrete swipe on lift.
            Contact::Down => {
                self.dismiss_sheet(cx);
                return;
            }
            Contact::Pull(dy) => {
                self.sheet_motion = None;
                self.place_sheet(cx, (dy as f64).clamp(0.0, self.choice_height));
                return;
            }
            Contact::Release(dy) => {
                let from = self.ui.widget(cx, ids!(choice_panel)).walk(cx).margin.top;
                self.animate_sheet(cx, from, dy as f64 > (self.choice_height * 0.24).clamp(48.0, 90.0));
                return;
            }
            _ => {}
        }
        if self.ui.button(cx, ids!(choice_cancel)).clicked(actions)
            || contact(self.ui.widget(cx, ids!(choice_scrim.press_pad)), actions) == Contact::Tap
        {
            self.dismiss_sheet(cx);
            return;
        }
        let list = self.ui.portal_list(cx, ids!(choice_list.list));
        for (index, item) in list.items_with_actions(actions) {
            if !item.as_button().clicked(actions) && !item.button(cx, ids!(select)).clicked(actions) { continue; }
            let selected = LISTS.read().choice_entries.get(index).map(|row| (row.value.clone(), row.current));
            if let Some((value, current)) = selected {
                if current { self.dismiss_sheet(cx); return; }
                self.close_choices(cx);
                self.apply_choice(cx, value);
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
        assert!(app.sheet_motion.is_some());
        assert!(app.go_back(&mut cx));
        REDUCE_MOTION.store(true, std::sync::atomic::Ordering::Relaxed);
        app.open_choices(&mut cx, "Звук", "", vec![ChoiceEntry::new(ChoiceValue::Fade(0), "Выкл", true)]);
        assert!(app.sheet_motion.is_none());
        app.dismiss_sheet(&mut cx);
        REDUCE_MOTION.store(false, std::sync::atomic::Ordering::Relaxed);
        assert!(LISTS.read().choice_entries.is_empty());
        assert!(!app.ui.view(&mut cx, ids!(choice_sheet)).visible());
    }
}


#[test]
fn sheet_easing_is_bounded_and_monotonic() {
    assert_eq!(eased(-0.2), 0.0);
    assert_eq!(eased(1.2), 1.0);
    for i in 0..100 { assert!(eased(i as f64 / 100.0) <= eased((i + 1) as f64 / 100.0)); }
}
