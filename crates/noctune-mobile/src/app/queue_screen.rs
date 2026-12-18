use super::*;
use choices::{ChoiceEntry, ChoiceValue};
use noctune_core::PlayerUiState;
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum QueueChoice {
    Save,
    AddRecommendations,
    ShowPlayed(bool),
    ReviewClear,
    Clear { revision: u64, index: usize },
}

pub(super) fn visible_queue_range(
    len: usize,
    index: usize,
    has_current: bool,
    played: bool,
) -> Range<usize> {
    let current = has_current.then_some(index).filter(|&i| i < len);
    if played {
        0..current.unwrap_or_default()
    } else {
        current.map_or(0, |i| i + 1)..len
    }
}

fn current_in_queue(state: &PlayerUiState) -> bool {
    state.current_track.as_ref().is_some_and(|track| {
        state.queue.get(state.queue_index).is_some_and(|queued| queued.id == track.id)
    })
}

pub(super) fn dj_style_name(style: DjTransitionStyle) -> &'static str {
    match style {
        DjTransitionStyle::Auto => "Авто",
        DjTransitionStyle::ClubPhrase => "Обмен басом",
        DjTransitionStyle::EchoDrop => "Затухание с эхом",
        DjTransitionStyle::FilterSweep => "Через фильтр",
        DjTransitionStyle::RollDrop => "Быстрый",
    }
}

impl App {
    pub(super) fn show_played_queue(&mut self, cx: &mut Cx, show: bool) {
        self.queue_show_played = show;
        LISTS.write().queue_show_played = show;
        let list = self.ui.portal_list(cx, ids!(queue_list.list));
        list.stop_scrolling();
        list.set_first_id_and_scroll(0, 0.0);
        self.sync_ui(cx);
        self.ui.redraw(cx);
    }

    pub(super) fn close_queue_form(&mut self, cx: &mut Cx) {
        if self.queue_form_open {
            self.queue_form_open = false;
            self.ui.view(cx, ids!(queue_form)).set_visible(cx, false);
            self.ui.text_input(cx, ids!(queue_name)).set_text(cx, "");
            cx.set_key_focus(Area::Empty);
            self.ui.redraw(cx);
        }
    }

    pub(super) fn sync_queue_screen(&self, cx: &mut Cx, st: &PlayerUiState) {
        let has_current = current_in_queue(st);
        LISTS.write().queue_has_current = has_current;
        if !matches!(self.tab, Some(MobileTab::Queue | MobileTab::DjMix)) {
            return;
        }
        let count = visible_queue_range(
            st.queue.len(), st.queue_index, has_current, self.queue_show_played,
        ).len();
        let guest = st.jam.role == JamRole::Guest;
        let has_actions = self.queue_show_played || (has_current && st.queue_index > 0)
            || (!guest && (st.account.is_some() || (has_current && st.queue_index + 1 < st.queue.len())));
        self.ui.view(cx, ids!(btn_queue_more)).set_visible(cx, has_actions);
        self.ui.view(cx, ids!(btn_queue_dj)).set_visible(cx, !guest);
        self.ui.view(cx, ids!(dj_body)).set_visible(cx, !guest);
        self.ui.view(cx, ids!(dj_guest_help)).set_visible(cx, guest);
        self.ui.view(cx, ids!(queue_now)).set_visible(cx, st.current_track.is_some() && !self.queue_show_played);
        self.ui.view(cx, ids!(btn_queue_upcoming)).set_visible(cx, self.queue_show_played);
        if self.tab == Some(MobileTab::Queue) && !self.queue_show_played && st.current_track.is_some() {
            self.ui.view(cx, ids!(mini_player)).set_visible(cx, false);
        }
        if let Some(track) = &st.current_track {
            let state = if st.is_buffering { "Загрузка" }
                else if st.is_playing { "Сейчас играет" }
                else { "На паузе" };
            self.ui.label(cx, ids!(queue_now_state)).set_text(cx, state);
            self.ui.label(cx, ids!(queue_now_title)).set_text(cx, &track.display_title());
            self.ui.label(cx, ids!(queue_now_artist)).set_text(cx, &track.artist_names());
            self.ui.view(cx, ids!(btn_queue_transport)).set_visible(cx, !guest);
            self.ui.view(cx, ids!(queue_play_icon)).set_visible(cx, !st.is_playing);
            self.ui.view(cx, ids!(queue_pause_icon)).set_visible(cx, st.is_playing);
        }
        self.ui.label(cx, ids!(queue_list_title)).set_text(cx,
            if self.queue_show_played { "Уже прозвучали" } else { "Далее" });
        self.ui.label(cx, ids!(queue_count_label)).set_text(cx, &count.to_string());

        let upcoming = visible_queue_range(st.queue.len(), st.queue_index, has_current, false).len();
        let ready = st.current_track.is_some() && upcoming > 0 && !st.dj_mixing;
        self.ui.view(cx, ids!(btn_dj_mix_now)).set_visible(cx, ready);
        self.ui.view(cx, ids!(btn_sort_mix)).set_visible(cx, upcoming > 1);
        for (row, selected) in [(ids!(btn_dj_toggle), st.dj_enabled), (ids!(btn_dj_bpm), st.dj_beatmatch)] {
            let control = self.ui.widget(cx, row);
            control.view(cx, ids!(switch_off)).set_visible(cx, !selected);
            control.view(cx, ids!(switch_on)).set_visible(cx, selected);
        }
        self.ui.label(cx, ids!(btn_dj_style.value)).set_text(cx, dj_style_name(st.dj_style));
        self.ui.label(cx, ids!(btn_dj_mode.value)).set_text(cx, match st.dj_set_mode {
            DjSetMode::Party => "В середине",
            DjSetMode::FullTrack => "В конце",
        });
        self.ui.label(cx, ids!(btn_seconds.value)).set_text(cx, &format!("{:.0} с", st.dj_transition_secs));
        let status = if st.dj_mixing { "Идёт переход между треками" }
            else if !ready { "Добавьте следующий трек в очередь, чтобы запустить сведение." }
            else { "Можно начать переход, не дожидаясь конца трека." };
        self.ui.label(cx, ids!(dj_status_label)).set_text(cx, status);
    }

    fn open_queue_menu(&mut self, cx: &mut Cx, st: &PlayerUiState) {
        let mut options = Vec::new();
        let has_current = current_in_queue(st);
        if st.jam.role != JamRole::Guest {
            if st.account.is_some() && !st.queue.is_empty() {
                options.push(ChoiceEntry::new(ChoiceValue::Queue(QueueChoice::Save), "Сохранить как плейлист", false));
            }
            if st.account.is_some() {
                options.push(ChoiceEntry::new(ChoiceValue::Queue(QueueChoice::AddRecommendations), "Добавить рекомендации", false));
            }
        }
        if self.queue_show_played || (has_current && st.queue_index > 0) {
            options.push(ChoiceEntry::new(
                ChoiceValue::Queue(QueueChoice::ShowPlayed(!self.queue_show_played)),
                if self.queue_show_played { "Показать следующие треки" } else { "Показать уже сыгранные" },
                false,
            ));
        }
        if st.jam.role != JamRole::Guest && has_current && st.queue_index + 1 < st.queue.len() {
            options.push(ChoiceEntry::new(ChoiceValue::Queue(QueueChoice::ReviewClear), "Убрать следующие треки…", false));
        }
        if options.is_empty() {
            self.show_toast(cx, "Нет доступных действий для этой очереди");
        } else {
            self.open_choices(cx, "Действия с очередью", "", options);
        }
    }

    pub(super) fn apply_queue_choice(&mut self, cx: &mut Cx, choice: QueueChoice) {
        let Some(core) = runtime::get_core() else { return };
        if let QueueChoice::ShowPlayed(show) = choice {
            self.show_played_queue(cx, show);
            return;
        }
        if core.state.read().jam.role == JamRole::Guest {
            self.show_toast(cx, "Очередью управляет ведущий Jam");
            return;
        }
        match choice {
            QueueChoice::Save => {
                self.queue_form_open = true;
                self.ui.view(cx, ids!(queue_form)).set_visible(cx, true);
                self.ui.redraw(cx);
            }
            QueueChoice::AddRecommendations => {
                self.show_toast(cx, "Добавляем рекомендации…");
                runtime::spawn(async move { core.inject_smart_shuffle_tracks(None).await; });
            }
            QueueChoice::ReviewClear => {
                let (revision, index, wave, count) = {
                    let st = core.state.read();
                    (
                        st.queue_revision,
                        st.queue_index,
                        st.wave_active || st.wave_generative_active,
                        if current_in_queue(&st) { st.queue.len() - st.queue_index - 1 } else { 0 },
                    )
                };
                if count == 0 { return; }
                let hint = if wave {
                    "Текущий трек останется. Моя волна остановится после него."
                } else {
                    "Текущий трек и уже сыгранные останутся."
                };
                self.open_choices(cx, "Убрать следующие треки?", hint, vec![ChoiceEntry::new(
                    ChoiceValue::Queue(QueueChoice::Clear { revision, index }),
                    format!("Убрать треки ({count})"), false,
                )]);
            }
            QueueChoice::Clear { revision, index } => {
                if core.clear_upcoming_queue_at(revision, index).is_some() {
                    self.rebuild_lists();
                    self.sync_ui(cx);
                    self.show_toast(cx, "Следующие треки убраны");
                } else {
                    self.show_toast(cx, "Очередь уже изменилась. Откройте меню снова.");
                }
            }
            QueueChoice::ShowPlayed(_) => {}
        }
    }

    pub(super) fn mix_next_track(&mut self, cx: &mut Cx) {
        let Some(core) = runtime::get_core() else { return };
        let available = {
            let st = core.state.read();
            st.jam.role != JamRole::Guest && !st.dj_mixing && current_in_queue(&st)
                && st.queue_index + 1 < st.queue.len()
        };
        if available {
            self.show_toast(cx, "Сводим следующий трек…");
            runtime::spawn(async move { core.trigger_dj_mix_now().await; });
        } else {
            self.show_toast(cx, "Нет доступного следующего трека для сведения");
        }
    }

    pub(super) fn queue_screen_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        macro_rules! tapped_queue {
            ($id:ident) => { tapped(self.ui.widget(cx, ids!($id)), actions, cx) };
        }
        let Some(core) = runtime::get_core() else { return false };
        if self.tab == Some(MobileTab::Queue) {
            if tapped_queue!(btn_queue_upcoming) {
                self.show_played_queue(cx, false);
            } else if tapped_queue!(btn_queue_transport) && core.state.read().jam.role != JamRole::Guest {
                core.toggle_play_pause();
                self.sync_ui(cx);
            } else if tapped_queue!(btn_queue_player) {
                self.slide_player(cx, true);
                self.sync_ui(cx);
            } else if tapped_queue!(btn_queue_more) {
                self.open_queue_menu(cx, &core.state.read());
            } else if tapped_queue!(btn_queue_dj) && core.state.read().jam.role != JamRole::Guest {
                self.set_tab(cx, MobileTab::DjMix);
            } else if self.queue_form_open && tapped_queue!(btn_cancel_queue) {
                self.close_queue_form(cx);
            } else if self.queue_form_open && (tapped_queue!(btn_confirm_queue) ||
                self.ui.text_input(cx, ids!(queue_name)).returned(actions).is_some()) {
                let input = self.ui.text_input(cx, ids!(queue_name));
                let name = input.text().trim().to_owned();
                if name.is_empty() {
                    self.show_toast(cx, "Введите название плейлиста");
                } else if core.state.read().jam.role != JamRole::Guest {
                    input.set_text(cx, "");
                    self.close_queue_form(cx);
                    self.show_toast(cx, "Сохраняем очередь…");
                    runtime::spawn(async move { core.save_queue_to_playlist(name).await; });
                }
            } else {
                return false;
            }
        } else if self.tab == Some(MobileTab::DjMix) && core.state.read().jam.role != JamRole::Guest {
            if tapped_queue!(btn_dj_toggle) {
                self.apply_dj_update(|cfg| cfg.enabled = !cfg.enabled);
                self.playback_stamp = None;
            } else if tapped_queue!(btn_dj_bpm) {
                self.apply_dj_update(|cfg| cfg.beatmatch = !cfg.beatmatch);
                self.playback_stamp = None;
            } else if tapped_queue!(btn_dj_mix_now) {
                self.mix_next_track(cx);
            } else if tapped_queue!(btn_sort_mix) {
                runtime::spawn(async move { core.sort_queue_for_dj_mix().await; });
            } else if tapped_queue!(btn_dj_style) {
                use DjTransitionStyle::*;
                let current = core.state.read().dj_style;
                self.open_choices(cx, "Тип перехода", "", [Auto, ClubPhrase, EchoDrop, FilterSweep, RollDrop]
                    .into_iter().map(|style| ChoiceEntry::new(
                        ChoiceValue::DjTransition(style), dj_style_name(style), style == current,
                    )).collect());
            } else if tapped_queue!(btn_dj_mode) {
                let current = core.state.read().dj_set_mode;
                self.open_choices(cx, "Когда начинать переход", "", [
                    (DjSetMode::Party, "В середине трека"), (DjSetMode::FullTrack, "В конце трека"),
                ].into_iter().map(|(mode, label)| ChoiceEntry::new(
                    ChoiceValue::DjMode(mode), label, mode == current,
                )).collect());
            } else if tapped_queue!(btn_seconds) {
                let current = core.state.read().dj_transition_secs;
                self.open_choices(cx, "Длина перехода", "", [6, 8, 12].into_iter().map(|seconds|
                    ChoiceEntry::new(ChoiceValue::DjDuration(seconds), format!("{seconds} с"), f32::from(seconds) == current),
                ).collect());
            } else {
                return false;
            }
        } else {
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::visible_queue_range;

    #[test]
    fn upcoming_and_played_ranges_exclude_current_track() {
        assert_eq!(visible_queue_range(5, 2, true, false), 3..5);
        assert_eq!(visible_queue_range(5, 2, true, true), 0..2);
        assert_eq!(visible_queue_range(1, 0, true, false), 1..1);
        assert_eq!(visible_queue_range(0, 99, true, false), 0..0);
        assert_eq!(visible_queue_range(4, 99, true, false), 0..4);
        assert_eq!(visible_queue_range(4, 1, false, false), 0..4);
        assert_eq!(visible_queue_range(4, 1, false, true), 0..0);
    }
}

#[cfg(all(test, target_os = "linux"))]
impl App {
    pub(super) fn queue_preview_fixture(&mut self, cx: &mut Cx) -> bool {
        let Ok(scene) = std::env::var("NOCTUNE_TEST_QUEUE_SCENE") else { return false };
        let queue: Vec<Track> = [
            ("Nocturne in Blue", "Mira Vale"),
            ("После дождя", "Тихий берег"),
            ("Северный свет", "Контур"),
            ("Ночной поезд через пустой город", "Маяк"),
            ("Теплее", "Линии"),
            ("Огни на воде", "Береговые волны"),
            ("Lunar Signals", "Sienna Fields"),
        ].into_iter().enumerate().map(|(i, (title, artist))| Track {
            id: i.to_string(),
            title: title.into(),
            artists: vec![noctune_api::Artist { name: artist.into(), ..Default::default() }],
            duration_ms: 194_000 + i as u64 * 8_000,
            ..Default::default()
        }).collect();

        let st = PlayerUiState {
            current_track: queue.first().cloned(),
            is_playing: true,
            dj_enabled: true,
            dj_transition_secs: 8.0,
            dj_beatmatch: true,
            queue,
            ..Default::default()
        };
        {
            let mut lists = LISTS.write();
            lists.queue_index = st.queue_index;
            lists.queue_entries = Arc::new(st.queue.iter().enumerate().map(|(i, track)| ListEntry {
                title: track.display_title(),
                subtitle: track.artist_names(),
                meta: fmt_time(track.duration_secs()),
                is_ai: false,
                cover_url: None,
                is_liked: i == 2,
                can_like: true,
                action: EntryAction::JumpQueue { index: i, revision: st.queue_revision },
            }).collect());
        }
        self.set_tab(cx, if scene == "dj" { MobileTab::DjMix } else { MobileTab::Queue });
        self.sync_queue_screen(cx, &st);
        self.apply_palette(cx, "gold", "");
        match scene.as_str() {
            "studio" | "ai" => {
                runtime::isolated_preview_core();
                self.studio.ai = scene == "ai";
                self.set_tab(cx, MobileTab::Studio);
            }
            "controls" => {
                runtime::isolated_preview_core();
                self.set_tab(cx, MobileTab::Settings);
                self.sync_ui(cx);
            }
            "settings" | "eq" | "colors" | "quality" | "reduced" => {
                let mut settings = noctune_cache::AppSettings::default();
                settings.mobile_reduce_motion = scene == "reduced";
                self.set_tab(cx, if scene == "eq" { MobileTab::Equalizer } else { MobileTab::Settings });
                self.sync_preferences(cx, &settings);
                if scene == "colors" || scene == "reduced" { self.color_picker(cx, &settings.theme_accent); }
                if scene == "quality" { self.quality_picker(cx, settings.quality); }
            }
            "player" | "timer" => {
                if scene == "timer" {
                    runtime::isolated_preview_core();
                    runtime::get_core().unwrap().state.write().current_track = Some(st.queue[3].clone());
                }
                LISTS.write().progress_frac = 0.38;
                self.ui.label(cx, ids!(np_pos_label)).set_text(cx, "1:23");
                self.ui.label(cx, ids!(np_dur_label)).set_text(cx, "3:38");
                self.now_playing_open = true;
                self.ui.view(cx, ids!(shell_view)).set_visible(cx, false);
                self.ui.view(cx, ids!(now_playing_overlay)).set_visible(cx, true);
                self.ui.label(cx, ids!(caption_current.np_title)).set_text(cx, &st.queue[3].title);
                self.ui.label(cx, ids!(caption_current.np_artist)).set_text(cx, "Маяк");
                self.ui.label(cx, ids!(np_eq.label)).set_text(cx, "EQ");
            }
            "library" => {
                self.set_tab(cx, MobileTab::Library);
                let mut lists = LISTS.write();
                let tracks = Arc::new(st.queue.clone());
                lists.current_track_id = Some(tracks[0].id.clone());
                lists.library_entries = Arc::new(lists.queue_entries.iter().cloned().enumerate()
                    .map(|(index, mut row)| {
                        row.action = EntryAction::PlayTrackInList { tracks: tracks.clone(), index };
                        row
                    }).collect());
            }
            "search" => self.set_tab(cx, MobileTab::Search),
            "home" => {
                self.set_tab(cx, MobileTab::Home);
                self.ui.view(cx, ids!(playlists_section)).set_visible(cx, false);
            }
            _ => {}
        }
        self.ui.redraw(cx);
        true
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
#[ignore = "Launches the actual Makepad application with example data for offscreen visual checks"]
fn render_queue_preview() {
    assert!(std::env::var_os("NOCTUNE_TEST_QUEUE_SCENE").is_some());
    makepad_widgets::run_app(super::app_main);
}
