//! Mobile controls for the existing AI playlist and Rotor APIs.
use super::*;
use super::choices::{ChoiceEntry, ChoiceValue};

impl App {
    pub(super) fn open_studio(&mut self, cx: &mut Cx, ai: bool) {
        self.studio.ai = ai;
        if self.studio.stations.is_empty() && !self.studio.loading {
            if let Some(core) = runtime::get_core() {
                self.studio.loading = true;
                runtime::spawn(async move { core.load_rotor_catalog().await; });
            }
        }
        self.set_tab(cx, MobileTab::Studio);
    }

    pub(super) fn sync_studio(&self, cx: &mut Cx) {
        let Some(core) = runtime::get_core() else { return };
        let st = core.state.read().clone();
        let s = &self.studio;
        let req = &s.request;
        let cfg = &st.settings;
        let ui = &self.ui;
        macro_rules! text_at {
            ($id:ident, $v:expr) => { ui.label(cx, ids!($id)).set_text(cx, $v) };
        }
        macro_rules! caption {
            ($id:ident, $v:expr) => { ui.label(cx, ids!($id.label)).set_text(cx, $v) };
        }
        ui.view(cx, ids!(ai_options)).set_visible(cx, s.ai);
        ui.view(cx, ids!(mix_options)).set_visible(cx, !s.ai);
        ui.view(cx, ids!(wave_extras)).set_visible(cx, !s.ai);
        ui.view(cx, ids!(ai_result)).set_visible(cx, s.ai && s.result.is_some());
        text_at!(studio_title, if s.ai { "AI-плейлист" } else { "Микшер волны" });
        caption!(studio_switch, if s.ai { "К волне" } else { "AI-плейлист" });
        for (id, value) in [(ids!(opt_balance_0), 0), (ids!(opt_balance_1), 35), (ids!(opt_balance_2), 70), (ids!(opt_balance_3), 100)] {
            set_seg_active(ui, cx, id, s.request.familiarity_pct == value);
        }
        for (id, value) in [(ids!(opt_length_0), 15), (ids!(opt_length_1), 25), (ids!(opt_length_2), 40), (ids!(opt_length_3), 60)] {
            set_seg_active(ui, cx, id, s.request.track_count == value);
        }
        for (id, value) in [(ids!(opt_arc_0), EnergyArc::Wave), (ids!(opt_arc_1), EnergyArc::BuildUp), (ids!(opt_arc_2), EnergyArc::Steady), (ids!(opt_arc_3), EnergyArc::ChillDown)] {
            set_seg_active(ui, cx, id, s.request.energy_arc == value);
        }
        for (id, value) in [(ids!(opt_tempo_0), BpmBand::Any), (ids!(opt_tempo_1), BpmBand::Slow), (ids!(opt_tempo_2), BpmBand::Medium), (ids!(opt_tempo_3), BpmBand::Fast)] {
            set_seg_active(ui, cx, id, s.request.bpm_band == value);
        }
        for (id, value) in [(ids!(opt_diversity_0), 0), (ids!(opt_diversity_1), 1), (ids!(opt_diversity_2), 2), (ids!(opt_diversity_3), 3)] {
            set_seg_active(ui, cx, id, s.diversity == value);
        }
        for (id, value) in [(ids!(opt_lang_0), 0), (ids!(opt_lang_1), 1), (ids!(opt_lang_2), 2), (ids!(opt_lang_3), 3)] {
            set_seg_active(ui, cx, id, s.language == value);
        }
        for (id, value) in [(ids!(opt_mood_0), 0), (ids!(opt_mood_1), 1), (ids!(opt_mood_2), 2)] {
            set_seg_active(ui, cx, id, s.mood == value);
        }
        for (id, value) in [(ids!(opt_energy_0), 0), (ids!(opt_energy_1), 1), (ids!(opt_energy_2), 2)] {
            set_seg_active(ui, cx, id, s.energy == value);
        }
        for (id, enabled) in [
            (ids!(mix_private), cfg.wave_incognito),
            (ids!(mix_child), cfg.wave_child_safe),
            (ids!(reduce_ai), if s.ai { req.ai_content_reduced } else { cfg.wave_ai_reduced }),
            (ids!(clean), if s.ai { !req.allow_explicit } else { !cfg.wave_allow_explicit }),
            (ids!(anchor), s.anchor),
        ] { self.show_switch(cx, id, enabled); }
        ui.widget(cx, ids!(anchor)).set_visible(cx, st.current_track.is_some());
        let chosen = s.selected.iter().map(|(_, label)| label.as_str()).collect::<Vec<_>>().join(" · ");
        text_at!(chosen, if chosen.is_empty() { "Нажмите жанр, чтобы добавить его в микс" } else { &chosen });
        let count = s.matches().count();
        ui.view(cx, ids!(station_pages)).set_visible(cx, count > 4);
        ui.view(cx, ids!(station_reset)).set_visible(cx, !s.selected.is_empty());
        ui.label(cx, ids!(chosen)).set_visible(cx, count > 0 || !s.selected.is_empty());
        let mut items = s.matches().skip(s.page * 4);
        for id in [ids!(station_0), ids!(station_1), ids!(station_2), ids!(station_3)] {
            let item = items.next();
            let button = ui.view(cx, id);
            button.set_visible(cx, item.is_some());
            if let Some(item) = item {
                let key = item.seed();
                let mark = if s.selected.iter().any(|(seed, _)| seed == &key) { "✓" } else { "+" };
                button.label(cx, ids!(label)).set_text(cx, &format!("{mark} {}", item.station.name));
            }
        }
        let total = if s.loading { "Загружаем станции…".into() }
            else if count == 0 { "Нет результатов. Измените запрос или повторите поиск.".into() }
            else { format!("Станций: {count} · страница {} из {}", s.page+1, count.div_ceil(4)) };
        text_at!(station_total, &total);
        ui.view(cx, ids!(studio_restart)).set_visible(cx, !s.ai);
        caption!(studio_start, if !s.ai { "Запустить микс" } else if s.busy { "Собираем…" } else { "Собрать плейлист" });
        text_at!(studio_status, if s.ai { &s.status } else { "Пресеты сохраняют уже запущенную волну" });
        caption!(result_save, if s.saving { "Сохраняем…" } else { "Сохранить в плейлисты" });
        ui.view(cx, ids!(last_station)).set_visible(cx, s.last_wave.is_some());
        if let Some(last) = &s.last_wave {
            caption!(last_station, &format!("Продолжить: {}", last.name));
        }
        let preset = cfg.wave_presets.iter().chain(cfg.recent_waves.iter()).nth(s.preset);
        caption!(preset_next, &preset.map(|p| format!("{}  ›", p.name)).unwrap_or_else(|| "Пока нет волн".into()));
        ui.view(cx, ids!(preset_next)).set_visible(cx, preset.is_some());
        text_at!(presets_title, if preset.is_some() { "Пресеты и недавние" } else { "Сохранить волну" });
        ui.view(cx, ids!(preset_play)).set_visible(cx, preset.is_some());
        ui.view(cx, ids!(room_next)).set_visible(cx, st.multivibe_rooms.len() > 1);
        let room = st.multivibe_rooms.get(s.room);
        ui.view(cx, ids!(room_play)).set_visible(cx, room.is_some_and(|r| r.is_ready()));
        let info = room.map(|r| format!("{} · {} · {}", r.display_name(),
            if r.is_ready() { "Готова" } else { "Ожидаем участника" }, r.invite_url()))
            .unwrap_or_else(|| "Создайте комнату или войдите по приглашению".into());
        text_at!(room_info, &info);
    }

    pub(super) fn studio_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        let Some(core) = runtime::get_core() else { return };
        macro_rules! hit {
            ($id:ident) => { tapped(self.ui.widget(cx, ids!($id)), actions, cx) };
        }
        if hit!(studio_back) { self.set_tab(cx, MobileTab::Home); return; }
        if hit!(studio_switch) { self.open_studio(cx, !self.studio.ai); return; }
        let guest = core.state.read().jam.role == JamRole::Guest;
        let s = &mut self.studio;
        for (id, value) in [
            (ids!(example_drive), "Ночной драйв 90-х"), (ids!(example_focus), "Фокус без слов"),
            (ids!(example_run), "Тренировка 130+ BPM"), (ids!(example_indie), "Грустный инди")
        ] {
            if tapped(self.ui.widget(cx, id), actions, cx) {
                self.ui.text_input(cx, ids!(ai_prompt)).set_text(cx, value);
            }
        }
        for (id, value) in [(ids!(opt_balance_0), 0), (ids!(opt_balance_1), 35), (ids!(opt_balance_2), 70), (ids!(opt_balance_3), 100)] {
            if tapped(self.ui.widget(cx, id), actions, cx) { s.request.familiarity_pct = value; }
        }
        for (id, value) in [(ids!(opt_length_0), 15), (ids!(opt_length_1), 25), (ids!(opt_length_2), 40), (ids!(opt_length_3), 60)] {
            if tapped(self.ui.widget(cx, id), actions, cx) { s.request.track_count = value; }
        }
        for (id, value) in [(ids!(opt_arc_0), EnergyArc::Wave), (ids!(opt_arc_1), EnergyArc::BuildUp), (ids!(opt_arc_2), EnergyArc::Steady), (ids!(opt_arc_3), EnergyArc::ChillDown)] {
            if tapped(self.ui.widget(cx, id), actions, cx) { s.request.energy_arc = value; }
        }
        for (id, value) in [(ids!(opt_tempo_0), BpmBand::Any), (ids!(opt_tempo_1), BpmBand::Slow), (ids!(opt_tempo_2), BpmBand::Medium), (ids!(opt_tempo_3), BpmBand::Fast)] {
            if tapped(self.ui.widget(cx, id), actions, cx) { s.request.bpm_band = value; }
        }
        for (id, value) in [(ids!(opt_diversity_0), 0), (ids!(opt_diversity_1), 1), (ids!(opt_diversity_2), 2), (ids!(opt_diversity_3), 3)] {
            if tapped(self.ui.widget(cx, id), actions, cx) { s.diversity = value; }
        }
        for (id, value) in [(ids!(opt_lang_0), 0), (ids!(opt_lang_1), 1), (ids!(opt_lang_2), 2), (ids!(opt_lang_3), 3)] {
            if tapped(self.ui.widget(cx, id), actions, cx) { s.language = value; }
        }
        for (id, value) in [(ids!(opt_mood_0), 0), (ids!(opt_mood_1), 1), (ids!(opt_mood_2), 2)] {
            if tapped(self.ui.widget(cx, id), actions, cx) { s.mood = value; }
        }
        for (id, value) in [(ids!(opt_energy_0), 0), (ids!(opt_energy_1), 1), (ids!(opt_energy_2), 2)] {
            if tapped(self.ui.widget(cx, id), actions, cx) { s.energy = value; }
        }
        if hit!(anchor) { s.anchor = !s.anchor; }
        let (reduce, clean, private, child) = (hit!(reduce_ai), hit!(clean), hit!(mix_private), hit!(mix_child));
        if s.ai {
            if reduce { s.request.ai_content_reduced = !s.request.ai_content_reduced; }
            if clean { s.request.allow_explicit = !s.request.allow_explicit; }
        } else if reduce || clean || private || child {
            let (a,b,c,d) = {
                let st = core.state.read();
                let cfg = &st.settings;
                (cfg.wave_ai_reduced, cfg.wave_incognito, cfg.wave_allow_explicit, cfg.wave_child_safe)
            };
            core.set_wave_options(a ^ reduce, b ^ private, c ^ clean, d ^ child);
        }
        if hit!(station_find) {
            s.query = self.ui.text_input(cx, ids!(station_query)).text().trim().to_lowercase();
            s.page = 0;
            if s.stations.is_empty() && !s.loading {
                s.loading = true;
                let c = core.clone();
                runtime::spawn(async move { c.load_rotor_catalog().await; });
            }
        }
        if hit!(station_reset) { s.selected.clear(); }
        if hit!(station_prev) { s.page = s.page.saturating_sub(1); }
        if hit!(station_next) && (s.page+1)*4 < s.matches().count() { s.page += 1; }
        for (i,id) in [ids!(station_0), ids!(station_1), ids!(station_2), ids!(station_3)].into_iter().enumerate() {
            if tapped(self.ui.widget(cx, id), actions, cx) {
                let choice = s.matches().nth(s.page*4+i).map(|a| (a.seed(), a.station.name.clone()));
                if let Some(pair) = choice {
                    if let Some(pos) = s.selected.iter().position(|p| p.0 == pair.0) { s.selected.remove(pos); }
                    else { s.selected.push(pair); }
                }
            }
        }
        for (id, stream) in [(ids!(gen_focus), "generative:focus"), (ids!(gen_relax), "generative:relax"),
                             (ids!(gen_energy), "generative:energy"), (ids!(gen_lucky), "generative:lucky")] {
            if tapped(self.ui.widget(cx, id), actions, cx) {
                if guest { self.show_toast(cx, "Сейчас играет Jam ведущего"); return; }
                runtime::spawn(async move { core.start_generative_stream(stream.into()).await; });
                self.set_tab(cx, MobileTab::Home);
                return;
            }
        }
        if hit!(last_station) {
            if guest { self.show_toast(cx, "Сейчас играет Jam ведущего"); return; }
            if let Some(last) = s.last_wave.clone() {
                let mut seeds = last.seeds;
                if seeds.is_empty() && !last.station_id.is_empty() { seeds.push(last.station_id); }
                if seeds.is_empty() { self.show_toast(cx, "Нет сохранённых параметров волны"); return; }
                runtime::spawn(async move { core.start_wave(seeds, last.name).await; });
                self.set_tab(cx, MobileTab::Home);
            }
            return;
        }
        if hit!(studio_start) {
            let mut seeds: Vec<String> = s.selected.iter().map(|p| p.0.clone()).collect();
            if s.anchor {
                let cur = core.state.read().current_track.clone();
                let Some(t) = cur.filter(|t| !t.id.starts_with("generative:")) else {
                    self.show_toast(cx, "Сначала включите трек"); return;
                };
                seeds.push(format!("track:{}", t.id));
            }
            if s.ai {
                if s.busy || s.saving { return; }
                let mut req = s.request.clone();
                req.prompt = self.ui.text_input(cx, ids!(ai_prompt)).text().trim().to_owned();
                if req.prompt.is_empty() && seeds.is_empty() { self.show_toast(cx, "Введите описание или выберите жанр"); return; }
                req.extra_seeds = seeds;
                s.busy = true;
                s.result = None;
                s.status = "Подбираем треки…".into();
                let stations = s.stations.clone();
                runtime::spawn(async move { core.generate_ai_playlist(req, stations).await; });
            } else {
                if guest { self.show_toast(cx, "Сейчас играет Jam ведущего"); return; }
                if seeds.is_empty() { seeds.push("user:onyourwave".into()); }
                for filter in [
                    ["","settingDiversity:favorite","settingDiversity:discover","settingDiversity:popular"][s.diversity],
                    ["","settingLanguage:russian","settingLanguage:not-russian","settingLanguage:without-words"][s.language],
                    ["","settingMoodEnergy:sad","settingMoodEnergy:fun"][s.mood],
                    ["","settingMoodEnergy:calm","settingMoodEnergy:active"][s.energy],
                ] {
                    if !filter.is_empty() { seeds.push(filter.to_owned()); }
                }
                runtime::spawn(async move { core.start_wave(seeds, "Мой микс".into()).await; });
                self.set_tab(cx, MobileTab::Home);
                return;
            }
        } else if hit!(result_open) {
            if let Some((title,tracks)) = s.result.clone() { self.open_collection(cx, title, tracks); }
            return;
        } else if hit!(result_save) && !s.saving {
            if let Some((title,tracks)) = s.result.clone() {
                s.saving = true;
                runtime::spawn(async move { core.save_tracks_as_playlist(title, tracks).await; });
            }
        } else if hit!(room_create) {
            runtime::spawn(async move { core.create_multivibe_room().await; });
        } else if hit!(room_reload) {
            s.room = 0;
            runtime::spawn(async move { core.refresh_multivibe_rooms().await; });
        } else if hit!(room_join) {
            let url = self.ui.text_input(cx, ids!(room_input)).text().trim().to_owned();
            if url.is_empty() { self.show_toast(cx, "Вставьте приглашение"); return; }
            runtime::spawn(async move { core.enter_multivibe_room(url).await; });
        } else if hit!(room_next) {
            let options = core.state.read().multivibe_rooms.iter().enumerate().map(|(i, r)|
                ChoiceEntry::new(ChoiceValue::Room(r.invite_url().to_string()), r.display_name(), i == s.room)).collect();
            self.open_choices(cx, "Комнаты", "", options);
            return;
        } else if hit!(room_play) || hit!(preset_play) {
            if guest { self.show_toast(cx, "Сейчас играет Jam ведущего"); return; }
            if hit!(room_play) {
                let room = core.state.read().multivibe_rooms.get(s.room).cloned();
                if let Some(r) = room.filter(|r| r.is_ready()) {
                    runtime::spawn(async move { core.start_wave(r.seeds().to_vec(), r.display_name()).await; });
                } else { self.show_toast(cx, "Волна ещё не готова"); return; }
            } else {
                let preset = {
                    let st = core.state.read();
                    st.settings.wave_presets.iter().chain(st.settings.recent_waves.iter()).nth(s.preset).cloned()
                };
                if let Some(p) = preset { runtime::spawn(async move { core.start_wave_preset(p).await; }); }
                else { self.show_toast(cx, "Сначала запустите волну"); return; }
            }
            self.set_tab(cx, MobileTab::Home);
            return;
        } else if hit!(preset_next) {
            let st = core.state.read();
            let options: Vec<_> = st.settings.wave_presets.iter().chain(st.settings.recent_waves.iter())
                .enumerate().map(|(i, p)| ChoiceEntry::new(ChoiceValue::Wave(p.id.clone()), &p.name, i == s.preset)).collect();
            drop(st);
            if options.is_empty() { self.show_toast(cx, "Сначала запустите волну"); }
            else { self.open_choices(cx, "Мои волны", "", options); }
            return;
        } else if hit!(preset_save) {
            let name = self.ui.text_input(cx, ids!(preset_name)).text().trim().to_owned();
            let seeds = core.state.read().wave_seeds.clone();
            if name.is_empty() || seeds.is_empty() || !core.state.read().wave_active {
                self.show_toast(cx, "Включите волну и укажите имя"); return;
            }
            let (session_id, saved_feedbacks, incognito, ai_content_reduced) = core.snapshot_active_wave_for_preset();
            core.mutate_settings(|cfg| {
                cfg.save_wave_preset_full(noctune_cache::WavePresetDraft {
                    name, seeds, subtitle: String::new(), cover_url: None, session_id,
                    saved_feedbacks, incognito, ai_content_reduced,
                });
            });
            s.preset = 0;
            self.show_toast(cx, "Пресет сохранён");
        }
        self.sync_studio(cx);
        self.ui.redraw(cx);
    }
}
