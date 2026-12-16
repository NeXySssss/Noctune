use super::types::*;
use super::YmApp;
use crate::theme;
use gpui::{Context, KeyDownEvent, Pixels, Window};
use ym_api::{
    parse_token_input, Album, Playlist, Track,
};
use ym_core::{updater, CoreNotification};

impl YmApp {
    pub(super) fn track_at_source(&self, source: TrackSource, idx: usize) -> Option<Track> {
        match source {
            TrackSource::LikedAll => self.ui.liked_tracks.get(idx).cloned(),
            TrackSource::LikedFiltered => {
                let q = self.likes_filter.to_lowercase();
                if q.is_empty() {
                    self.ui.liked_tracks.get(idx).cloned()
                } else {
                    self.ui
                        .liked_tracks
                        .iter()
                        .filter(|t| {
                            t.title.to_lowercase().contains(&q)
                                || t.artist_names().to_lowercase().contains(&q)
                                || t.album_title().to_lowercase().contains(&q)
                        })
                        .nth(idx)
                        .cloned()
                }
            }
            TrackSource::History => self.ui.history_tracks.get(idx).cloned(),
            TrackSource::Offline => self.ui.offline_tracks.get(idx).map(|(t, _)| t.clone()),
            TrackSource::Search => self
                .search_result
                .as_ref()
                .and_then(|sr| sr.tracks.as_ref())
                .and_then(|tb| tb.results.get(idx))
                .cloned(),
            TrackSource::ArtistPopular => self
                .artist_detail
                .as_ref()
                .and_then(|a| a.popular_tracks.get(idx))
                .cloned(),
            TrackSource::Album => self
                .album_detail
                .as_ref()
                .and_then(|a| a.all_tracks().into_iter().nth(idx)),
            TrackSource::Playlist => self
                .playlist_detail
                .as_ref()
                .and_then(|p| p.tracks.iter().filter_map(|e| e.track.as_ref()).nth(idx))
                .cloned(),
            TrackSource::HomeChart(bi) => match self.landing_blocks.get(bi) {
                Some(HomeBlock::Chart { tracks, .. }) => tracks.get(idx).cloned(),
                _ => None,
            },
        }
    }

    pub(super) fn open_track_menu_from_source(
        &mut self,
        source: TrackSource,
        idx: usize,
        removable_playlist_kind: Option<u64>,
        pos: gpui::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if let Some(track) = self.track_at_source(source, idx) {
            self.context_menu = Some(TrackContextMenu {
                track,
                index: idx,
                removable_playlist_kind,
                x: f32::from(pos.x),
                y: f32::from(pos.y),
            });
            cx.notify();
        }
    }

    pub(super) fn toggle_like_from_source(&self, source: TrackSource, idx: usize) {
        if let Some(t) = self.track_at_source(source, idx) {
            let c = self.core.clone();
            self.rt.spawn(async move { c.toggle_like_track(t).await });
        }
    }


    pub(super) fn handle_notification(&mut self, n: CoreNotification, cx: &mut Context<Self>) {
        match n {
            CoreNotification::AuthReady(_) => {
                self.auth_required = false;
                self.auth_busy = false;
                self.auth_error = None;
                self.active_field = ActiveField::None;
            }
            CoreNotification::AuthRequired(err) => {
                self.auth_required = true;
                self.auth_busy = false;
                self.auth_error = err;
                self.active_field = ActiveField::AuthToken;
            }
            CoreNotification::LibraryUpdated => {
                // Covers load lazily on demand via `cover_img()` to keep RAM lean.
            }
            CoreNotification::LandingLoaded(l) => {
                let mut parsed = Vec::new();
                for b in &l.blocks {
                    if b.entities.is_empty() {
                        continue;
                    }
                    let title = if b.title.is_empty() {
                        b.block_type.clone()
                    } else {
                        b.title.clone()
                    };
                    match b.block_type.as_str() {
                        "personal-playlists" | "new-playlists" => {
                            let mut items = Vec::new();
                            for e in b.entities.iter().take(10) {
                                let pl_val = e.data.get("data").unwrap_or(&e.data);
                                if let Ok(pl) = serde_json::from_value::<Playlist>(pl_val.clone()) {
                                    self.request_cover(pl.cover_url(300));
                                    items.push(pl);
                                }
                            }
                            if !items.is_empty() {
                                parsed.push(HomeBlock::Playlists { title, items });
                            }
                        }
                        "new-releases" => {
                            let mut items = Vec::new();
                            for e in b.entities.iter().take(10) {
                                if let Ok(alb) = serde_json::from_value::<Album>(e.data.clone()) {
                                    self.request_cover(alb.cover_url(300));
                                    items.push(alb);
                                }
                            }
                            if !items.is_empty() {
                                parsed.push(HomeBlock::Albums { title, items });
                            }
                        }
                        "chart" => {
                            let tracks: Vec<Track> = b
                                .entities
                                .iter()
                                .take(12)
                                .filter_map(|e| {
                                    e.data
                                        .get("track")
                                        .cloned()
                                        .and_then(|v| serde_json::from_value::<Track>(v).ok())
                                })
                                .collect();
                            self.prefetch_tracks(&tracks, 12);
                            if !tracks.is_empty() {
                                parsed.push(HomeBlock::Chart { title, tracks });
                            }
                        }
                        _ => {}
                    }
                }
                self.landing_blocks = parsed;
                self.landing_loaded = true;
            }
            CoreNotification::WaveSettingsLoaded(ws) => self.wave_settings = Some(ws),
            CoreNotification::RotorCatalogLoaded {
                stations,
                dashboard,
                last_wave,
                mood_level,
                energy_level,
            } => {
                self.rotor_stations = stations;
                self.rotor_dashboard = dashboard;
                self.rotor_last_wave = last_wave;
                self.rotor_catalog_loaded = true;
                self.ui.settings.wave_mood_level = mood_level;
                self.ui.settings.wave_energy_level = energy_level;
            }
            CoreNotification::LastWaveUpdated(last) => {
                self.rotor_last_wave = last;
            }
            CoreNotification::AiPlaylistGenerated(gen_pl) => {
                self.ai_pl_generating = false;
                self.ai_pl_saving = false;
                self.ai_pl_error = None;
                self.ai_pl_title_input = gen_pl.title.clone();
                let trs: Vec<Track> = gen_pl.tracks.iter().map(|t| t.track.clone()).collect();
                self.prefetch_tracks(&trs, 24);
                self.ai_pl_result = Some(gen_pl);
            }
            CoreNotification::AiPlaylistFailed(err) => {
                self.ai_pl_generating = false;
                self.ai_pl_error = Some(err);
            }
            CoreNotification::AiPlaylistSaved { .. } => {
                self.ai_pl_saving = false;
            }
            CoreNotification::SearchLoaded(sr) => {
                self.search_loading = false;
                if let Some(ref tb) = sr.tracks {
                    self.prefetch_tracks(&tb.results, 20);
                }
                if let Some(ref ab) = sr.artists {
                    for a in ab.results.iter().take(8) {
                        self.request_cover(a.cover_url(300));
                    }
                }
                if let Some(ref albs) = sr.albums {
                    for a in albs.results.iter().take(10) {
                        self.request_cover(a.cover_url(300));
                    }
                }
                self.search_result = Some(sr);
            }
            CoreNotification::ArtistLoaded(a) => {
                self.detail_loading = false;
                self.request_cover(a.artist.cover_url(400));
                self.prefetch_tracks(&a.popular_tracks, 15);
                for alb in a.albums.iter().take(12) {
                    self.request_cover(alb.cover_url(300));
                }
                for sim in a.similar_artists.iter().take(8) {
                    self.request_cover(sim.cover_url(300));
                }
                self.artist_detail = Some(a);
            }
            CoreNotification::AlbumLoaded(alb) => {
                self.detail_loading = false;
                self.request_cover(alb.cover_url(400));
                let trs = alb.all_tracks();
                self.prefetch_tracks(&trs, 24);
                self.album_detail = Some(alb);
            }
            CoreNotification::PlaylistLoaded(pl) => {
                self.detail_loading = false;
                self.request_cover(pl.cover_url(400));
                let trs: Vec<Track> = pl.tracks.iter().filter_map(|e| e.track.clone()).collect();
                self.prefetch_tracks(&trs, 24);
                self.playlist_rename_input = pl.title.clone();
                self.playlist_detail = Some(pl);
            }
            CoreNotification::LyricsLoaded(lyr) => {
                if self.lyrics_track_id.as_deref() == Some(lyr.track_id.as_str()) {
                    self.lyrics_layouts = Default::default();
                    self.lyrics = Some(lyr);
                    self.lyrics_error = None;
                }
            }
            CoreNotification::LyricsFailed(e) => {
                self.lyrics = None;
                self.lyrics_error = Some(e);
            }
            CoreNotification::CoverReady { url, path } => {
                if self.cover_paths.get(&url) == Some(&path) {
                    return;
                }
                self.cover_paths.insert(url.clone(), path.clone());
                if ["/600x600", "/400x400", "/300x300", "/200x200"]
                    .iter()
                    .any(|size| url.contains(size))
                {
                    let sample = cx.background_executor().spawn(async move {
                        (theme::sample_ambient_color(&path), path)
                    });
                    cx.spawn(async move |this, cx| {
                        let (Some(color), path) = sample.await else { return };
                        let _ = this.update(cx, |this, cx| {
                            if this.cover_paths.get(&url) == Some(&path) {
                                this.cover_ambients.insert(url, color);
                                cx.notify();
                            }
                        });
                    }).detach();
                }
            }
            CoreNotification::DownloadProgress { .. } => {}
            CoreNotification::YnisonUpdated(snap) => {
                if let Some(ref dev) = snap.active_device_name {
                    self.show_toast(format!("Ynison: активно «{dev}»"));
                }
            }
            CoreNotification::UpdateAvailable(info) => {
                self.update_checking = false;
                self.update_status_msg = Some(format!("Доступна версия v{}", info.version));
                self.show_toast(format!("Доступно обновление v{}", info.version));
                self.available_update = Some(info);
            }
            CoreNotification::UpdateUpToDate => {
                self.update_checking = false;
                self.update_status_msg = Some(format!(
                    "Установлена актуальная версия v{}",
                    updater::CURRENT_VERSION
                ));
                self.show_toast("У вас последняя версия");
            }
            CoreNotification::UpdateProgress(frac) => {
                self.update_progress = Some(frac);
            }
            CoreNotification::UpdateFailed(err) => {
                self.update_checking = false;
                self.update_progress = None;
                self.update_status_msg = Some(format!("Ошибка: {err}"));
                self.show_toast(format!("Обновление не удалось: {err}"));
            }
            CoreNotification::Toast(msg) => self.show_toast(msg),
            CoreNotification::RaiseWindow | CoreNotification::ToggleWindow => {
                cx.activate(true);
            }
            CoreNotification::QuitApp => {
                self.core.save_session_now();
                cx.quit();
            }
        }
    }

    pub(super) fn navigate(&mut self, target: Page, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.fullscreen = false;
        if self.page != target {
            self.back_stack.push(self.page.clone());
            if self.back_stack.len() > 30 {
                self.back_stack.remove(0);
            }
            self.forward_stack.clear();
            self.page = target.clone();
            self.page_anim = 0.0;
            self.center_scroll.reset();
        }
        let c = self.core.clone();
        match target {
            Page::Artist(id) => {
                self.detail_loading = true;
                self.artist_detail = None;
                self.rt.spawn(async move { c.load_artist(id).await });
            }
            Page::Album(id) => {
                self.detail_loading = true;
                self.album_detail = None;
                self.rt.spawn(async move { c.load_album(id).await });
            }
            Page::Playlist { owner_uid, kind } => {
                self.detail_loading = true;
                self.playlist_detail = None;
                self.rt
                    .spawn(async move { c.load_playlist(owner_uid, kind).await });
            }
            Page::Home => {
                if !self.landing_loaded {
                    self.rt.spawn(async move { c.load_landing().await });
                }
            }
            Page::Wave | Page::AiPlaylist => {
                if self.wave_settings.is_none() {
                    let c1 = c.clone();
                    self.rt.spawn(async move { c1.load_wave_settings().await });
                }
                if !self.rotor_catalog_loaded {
                    self.rt.spawn(async move { c.load_rotor_catalog().await });
                }
            }
            Page::Collection(CollectionTab::Likes) => {}
            Page::Collection(CollectionTab::Albums) => {
                let albs = self.ui.liked_albums.clone();
                for a in albs.iter().take(30) {
                    self.request_cover(a.cover_url(300));
                }
            }
            Page::Collection(CollectionTab::Artists) => {
                let arts = self.ui.liked_artists.clone();
                for a in arts.iter().take(36) {
                    self.request_cover(a.cover_url(300));
                }
            }
            Page::Collection(CollectionTab::History) => {
                let hist = self.ui.history_tracks.clone();
                self.prefetch_tracks(&hist, 24);
            }
            _ => {}
        }
        cx.notify();
    }

    pub(super) fn go_back(&mut self, cx: &mut Context<Self>) {
        if let Some(prev) = self.back_stack.pop() {
            self.forward_stack.push(self.page.clone());
            self.page = prev;
            self.page_anim = 0.0;
            self.center_scroll.reset();
            cx.notify();
        }
    }

    pub(super) fn go_forward(&mut self, cx: &mut Context<Self>) {
        if let Some(next) = self.forward_stack.pop() {
            self.back_stack.push(self.page.clone());
            self.page = next;
            self.page_anim = 0.0;
            self.center_scroll.reset();
            cx.notify();
        }
    }

    pub(super) fn submit_search(&mut self, cx: &mut Context<Self>) {
        let q = self.search_query.trim().to_string();
        if q.is_empty() {
            return;
        }
        if self.page != Page::Search {
            self.back_stack.push(self.page.clone());
            self.page = Page::Search;
            self.page_anim = 0.0;
            self.center_scroll.reset();
        }
        self.search_loading = true;
        let kind = self.search_tab.api_type().to_string();
        let c = self.core.clone();
        self.rt.spawn(async move { c.search(q, kind).await });
        cx.notify();
    }

    pub(super) fn item_display_name(&self, key: &str, original: &str) -> String {
        self.ui.settings.display_name(key, original).to_string()
    }

    pub(super) fn close_all_popovers(&mut self) {
        self.context_menu = None;
        self.lib_context_menu = None;
        self.folder_popover = None;
        self.folder_context_menu = None;
    }

    pub(super) fn open_input_modal(
        &mut self,
        modal: InputModal,
        initial_text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_all_popovers();
        self.modal_input = initial_text;
        self.input_modal = Some(modal);
        self.active_field = ActiveField::ModalInput;
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    pub(super) fn submit_input_modal(&mut self, cx: &mut Context<Self>) {
        let Some(modal) = self.input_modal.take() else {
            self.active_field = ActiveField::None;
            return;
        };
        let value = self.modal_input.trim().to_string();
        self.modal_input.clear();
        self.active_field = ActiveField::None;

        match modal {
            InputModal::RenameLibraryItem {
                key,
                original_title,
            } => {
                if value.is_empty() || value == original_title {
                    self.core.mutate_settings(|s| {
                        s.custom_names.remove(&key);
                    });
                    self.show_toast("Название сброшено");
                } else {
                    let v = value.clone();
                    self.core.mutate_settings(|s| {
                        s.set_custom_name(&key, &v);
                    });
                    self.show_toast(format!("Переименовано в «{value}»"));
                }
            }
            InputModal::CreateFolder { initial_item } => {
                let name = if value.is_empty() {
                    "Новая папка".to_string()
                } else {
                    value
                };
                let n = name.clone();
                self.core.mutate_settings(|s| {
                    s.create_folder(&n, initial_item);
                });
                self.show_toast(format!("Папка «{name}» создана"));
            }
            InputModal::RenameFolder { folder_id } => {
                if !value.is_empty() {
                    let v = value.clone();
                    self.core.mutate_settings(|s| {
                        if let Some(f) = s.folders.iter_mut().find(|f| f.id == folder_id) {
                            f.name = v;
                        }
                    });
                    self.show_toast(format!("Папка переименована в «{value}»"));
                }
            }
            InputModal::SaveWavePreset {
                seeds,
                subtitle,
                cover_url,
                capture_live_session,
            } => {
                let name = if value.is_empty() {
                    "Мой пресет волны".to_string()
                } else {
                    value
                };
                let n = name.clone();
                let (sid, fbs, incog, ai_red) = if capture_live_session {
                    self.core.snapshot_active_wave_for_preset()
                } else {
                    (
                        None,
                        Vec::new(),
                        self.ui.settings.wave_incognito,
                        self.ui.settings.wave_ai_reduced,
                    )
                };
                let fb_cnt = fbs.len();
                self.core.mutate_settings(|s| {
                    s.save_wave_preset_full(n, seeds, subtitle, cover_url, sid, fbs, incog, ai_red);
                });
                if capture_live_session && fb_cnt > 0 {
                    self.show_toast(format!(
                        "Разогретый пресет «{name}» сохранён ({fb_cnt} сигналов)"
                    ));
                } else {
                    self.show_toast(format!("Пресет «{name}» сохранён"));
                }
            }
            InputModal::RenameWavePreset { preset_id } => {
                if !value.is_empty() {
                    let v = value.clone();
                    self.core.mutate_settings(|s| {
                        if let Some(p) = s.wave_presets.iter_mut().find(|p| p.id == preset_id) {
                            p.name = v;
                        }
                    });
                    self.show_toast(format!("Пресет переименован в «{value}»"));
                }
            }
            InputModal::SaveQueueAsPlaylist => {
                let name = if value.is_empty() {
                    if self.ui.wave_active && !self.ui.wave_title.is_empty() {
                        self.ui.wave_title.clone()
                    } else {
                        "Очередь Noctune".to_string()
                    }
                } else {
                    value
                };
                self.show_toast(format!("Создаю плейлист «{name}»..."));
                let c = self.core.clone();
                self.rt
                    .spawn(async move { c.save_queue_to_playlist(name).await });
            }
        }
        cx.notify();
    }

    pub(super) fn open_save_current_wave_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let seeds = if !self.ui.wave_seeds.is_empty() {
            self.ui.wave_seeds.clone()
        } else if !self.active_wave_seeds.is_empty() {
            self.active_wave_seeds.clone()
        } else {
            vec!["user:onyourwave".to_string()]
        };
        let sub = if !self.active_wave_subtitle.is_empty() {
            self.active_wave_subtitle.clone()
        } else {
            self.describe_wave_seeds(&seeds)
        };
        let default_name = if !self.ui.wave_title.is_empty() {
            self.ui.wave_title.clone()
        } else if !self.active_wave_title.is_empty() {
            self.active_wave_title.clone()
        } else {
            sub.clone()
        };
        let cover = self
            .active_wave_cover
            .clone()
            .or_else(|| self.ui.current_track.as_ref().and_then(|t| t.cover_url(300)));
        self.open_input_modal(
            InputModal::SaveWavePreset {
                seeds,
                subtitle: sub,
                cover_url: cover,
                capture_live_session: self.ui.wave_active,
            },
            default_name,
            window,
            cx,
        );
    }

    pub(super) fn describe_wave_seeds(&self, seeds: &[String]) -> String {
        let mut labels = Vec::new();
        for s in seeds {
            if s == "user:onyourwave" {
                continue;
            }
            if s.starts_with("track:") {
                labels.push("По треку".to_string());
            } else if s.starts_with("artist:") {
                labels.push("По артисту".to_string());
            } else if s.starts_with("album:") {
                labels.push("По альбому".to_string());
            } else if s.starts_with("playlist:") {
                labels.push("По плейлисту".to_string());
            } else {
                let known = match s.as_str() {
                    "moodEnergy:active" | "settingMoodEnergy:active" => Some("Бодрое"),
                    "moodEnergy:fun" | "settingMoodEnergy:fun" => Some("Весёлое"),
                    "moodEnergy:calm" | "settingMoodEnergy:calm" => Some("Спокойное"),
                    "moodEnergy:sad" | "settingMoodEnergy:sad" => Some("Грустное"),
                    "diversity:favorite" | "settingDiversity:favorite" => Some("Любимое"),
                    "diversity:discover" | "settingDiversity:discover" => Some("Незнакомое"),
                    "diversity:popular" | "settingDiversity:popular" => Some("Популярное"),
                    "language:russian" | "settingLanguage:russian" => Some("Русский"),
                    "language:not-russian" | "settingLanguage:not-russian" => Some("Иностранный"),
                    "language:without-words" | "settingLanguage:without-words" => Some("Без слов"),
                    _ => None,
                };
                if let Some(k) = known {
                    labels.push(k.to_string());
                } else if let Some(st) = self.rotor_stations.iter().find(|st| st.seed() == *s) {
                    labels.push(st.station.name.clone());
                } else if let Some(ref ws) = self.wave_settings {
                    if let Some(found) = ws
                        .blocks
                        .iter()
                        .flat_map(|b| b.items.iter())
                        .find(|it| it.id.seed_str() == *s)
                    {
                        labels.push(found.name.clone());
                    } else if let Some((_, rhs)) = s.split_once(':') {
                        labels.push(rhs.to_string());
                    }
                } else if let Some((_, rhs)) = s.split_once(':') {
                    labels.push(rhs.to_string());
                }
            }
        }
        if labels.is_empty() {
            "Персональная волна".to_string()
        } else {
            labels.join(" • ")
        }
    }

    pub(super) fn start_wave_full(
        &mut self,
        seeds: Vec<String>,
        title: String,
        subtitle: Option<String>,
        cover_url: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.close_all_popovers();
        let sub = subtitle.unwrap_or_else(|| self.describe_wave_seeds(&seeds));
        self.active_wave_seeds = seeds.clone();
        self.active_wave_title = title.clone();
        self.active_wave_subtitle = sub.clone();
        self.active_wave_cover = cover_url.clone();

        let rec_title = title.clone();
        let rec_seeds = seeds.clone();
        self.core.mutate_settings(|s| {
            s.record_recent_wave(rec_title, rec_seeds, sub, cover_url);
        });

        self.show_toast(format!("Запускаю «{title}»..."));
        let c = self.core.clone();
        self.rt.spawn(async move { c.start_wave(seeds, title).await });
        cx.notify();
    }

    pub(super) fn start_wave(&mut self, seeds: Vec<String>, title: String, cx: &mut Context<Self>) {
        self.start_wave_full(seeds, title, None, None, cx);
    }

    pub(super) fn start_default_wave(&mut self, cx: &mut Context<Self>) {
        if self.ui.wave_active && self.ui.current_track.is_some() {
            self.core.toggle_play_pause();
            cx.notify();
        } else {
            self.start_wave_full(
                vec!["user:onyourwave".into()],
                "Моя волна".into(),
                Some("Персональный поток".into()),
                None,
                cx,
            );
        }
    }

    pub(super) fn tracks_for_source(&self, source: TrackSource) -> Vec<Track> {
        match source {
            TrackSource::LikedAll => self.ui.liked_tracks.clone(),
            TrackSource::LikedFiltered => {
                let q = self.likes_filter.to_lowercase();
                if q.is_empty() {
                    self.ui.liked_tracks.clone()
                } else {
                    self.ui
                        .liked_tracks
                        .iter()
                        .filter(|t| {
                            t.title.to_lowercase().contains(&q)
                                || t.artist_names().to_lowercase().contains(&q)
                                || t.album_title().to_lowercase().contains(&q)
                        })
                        .cloned()
                        .collect()
                }
            }
            TrackSource::History => self.ui.history_tracks.clone(),
            TrackSource::Offline => self
                .ui
                .offline_tracks
                .iter()
                .map(|(t, _)| t.clone())
                .collect(),
            TrackSource::Search => self
                .search_result
                .as_ref()
                .and_then(|sr| sr.tracks.as_ref())
                .map(|tb| tb.results.clone())
                .unwrap_or_default(),
            TrackSource::ArtistPopular => self
                .artist_detail
                .as_ref()
                .map(|a| a.popular_tracks.clone())
                .unwrap_or_default(),
            TrackSource::Album => self
                .album_detail
                .as_ref()
                .map(|a| a.all_tracks())
                .unwrap_or_default(),
            TrackSource::Playlist => self
                .playlist_detail
                .as_ref()
                .map(|p| p.tracks.iter().filter_map(|e| e.track.clone()).collect())
                .unwrap_or_default(),
            TrackSource::HomeChart(bi) => match self.landing_blocks.get(bi) {
                Some(HomeBlock::Chart { tracks, .. }) => tracks.clone(),
                _ => Vec::new(),
            },
        }
    }

    pub(super) fn play_source(
        &mut self,
        source: TrackSource,
        start_index: usize,
        shuffle: bool,
        cx: &mut Context<Self>,
    ) {
        let tracks = self.tracks_for_source(source);
        if tracks.is_empty() {
            return;
        }
        if shuffle {
            self.play_shuffled(tracks, cx);
        } else {
            self.play_list(tracks, start_index, cx);
        }
    }

    pub(super) fn play_source_smart_shuffle(
        &mut self,
        source: TrackSource,
        seed_hint: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let tracks = self.tracks_for_source(source);
        if tracks.is_empty() {
            return;
        }
        self.right_open = true;
        self.right_tab = RightTab::Queue;
        let c = self.core.clone();
        self.rt
            .spawn(async move { c.play_queue_smart_shuffle(tracks, seed_hint).await });
        cx.notify();
    }

    pub(super) fn play_source_dj_mix(&mut self, source: TrackSource, cx: &mut Context<Self>) {
        let tracks = self.tracks_for_source(source);
        if tracks.is_empty() {
            return;
        }
        self.right_open = true;
        self.right_tab = RightTab::Queue;
        self.show_toast("AI DJ-микс запущен — подбираю переходы...");
        let c = self.core.clone();
        self.rt
            .spawn(async move { c.play_queue_dj_mix(tracks, 0).await });
        cx.notify();
    }

    pub(super) fn play_list(&mut self, tracks: Vec<Track>, start_index: usize, cx: &mut Context<Self>) {
        let c = self.core.clone();
        self.rt
            .spawn(async move { c.play_queue(tracks, start_index, false).await });
        cx.notify();
    }

    pub(super) fn play_shuffled(&mut self, mut tracks: Vec<Track>, cx: &mut Context<Self>) {
        if tracks.len() > 1 {
            let mut x = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(1);
            for i in (1..tracks.len()).rev() {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                let j = (x as usize) % (i + 1);
                tracks.swap(i, j);
            }
        }
        self.play_list(tracks, 0, cx);
    }

    pub(super) fn submit_token(&mut self, cx: &mut Context<Self>) {
        if let Some(tok) = parse_token_input(&self.token_input) {
            self.auth_busy = true;
            self.auth_error = None;
            let c = self.core.clone();
            self.rt.spawn(async move {
                if let Err(e) = c.login_with_token(tok).await {
                    c.emit(CoreNotification::AuthRequired(Some(e.to_string())));
                }
            });
        } else {
            self.auth_error = Some("Вставь токен y0_... или URL после редиректа".into());
        }
        cx.notify();
    }

    pub(super) fn handle_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let key = ks.key.as_str();

        // macOS standard Cmd+Q / Cmd+H / Cmd+W (including Russian layout equivalents)
        if ks.modifiers.platform && !ks.modifiers.control && !ks.modifiers.alt {
            match key {
                "q" | "й" => {
                    self.core.save_session_now();
                    cx.quit();
                    return;
                }
                "h" | "р" => {
                    cx.hide();
                    return;
                }
                "w" | "ц" => {
                    self.core.save_session_now();
                    window.remove_window();
                    return;
                }
                _ => {}
            }
        }

        // Ctrl+F -> focus search bar
        if (ks.modifiers.control || ks.modifiers.platform) && (key == "f" || key == "а") {
            self.active_field = ActiveField::Search;
            self.fullscreen = false;
            cx.notify();
            return;
        }
        // UI Scaling hotkeys: Ctrl + / Ctrl - / Ctrl 0
        if ks.modifiers.control || ks.modifiers.platform {
            match key {
                "=" | "+" => {
                    self.set_ui_scale(self.ui_scale + 0.05, cx);
                    return;
                }
                "-" | "_" => {
                    self.set_ui_scale(self.ui_scale - 0.05, cx);
                    return;
                }
                "0" => {
                    self.set_ui_scale(1.0, cx);
                    return;
                }
                _ => {}
            }
        }
        // Alt+Left / Alt+Right browser-style history navigation
        if ks.modifiers.alt && key == "left" {
            self.go_back(cx);
            return;
        }
        if ks.modifiers.alt && key == "right" {
            self.go_forward(cx);
            return;
        }
        if key == "escape" {
            self.fullscreen = false;
            self.playlist_picker_track = None;
            self.close_all_popovers();
            self.input_modal = None;
            self.active_field = ActiveField::None;
            cx.notify();
            return;
        }
        if key == "f11" {
            self.fullscreen = !self.fullscreen;
            if self.fullscreen {
                self.ensure_lyrics_for_current();
            }
            cx.notify();
            return;
        }

        // If typing in an active text input, handle UTF-8 text editing + Ctrl+V paste!
        if self.active_field != ActiveField::None {
            if (ks.modifiers.control || ks.modifiers.platform) && (key == "v" || key == "м") {
                if let Some(item) = cx.read_from_clipboard() {
                    if let Some(txt) = item.text() {
                        self.active_text_mut().push_str(&txt);
                        cx.notify();
                    }
                }
                return;
            }
            match key {
                "backspace" => {
                    self.active_text_mut().pop();
                    if self.active_field == ActiveField::LikesFilter
                        || self.active_field == ActiveField::WaveStationSearch
                    {
                        self.center_scroll.reset();
                    }
                    cx.notify();
                }
                "enter" => match self.active_field {
                    ActiveField::Search => self.submit_search(cx),
                    ActiveField::AuthToken => self.submit_token(cx),
                    ActiveField::NewPlaylist => {
                        let name = self.new_playlist_name.trim().to_string();
                        if !name.is_empty() {
                            self.creating_playlist = false;
                            self.new_playlist_name.clear();
                            self.active_field = ActiveField::None;
                            let c = self.core.clone();
                            self.rt.spawn(async move { c.create_playlist(name).await });
                            cx.notify();
                        }
                    }
                    ActiveField::RenamePlaylist => {
                        if let Some(kind) = self.playlist_detail.as_ref().map(|p| p.kind) {
                            let new_title = self.playlist_rename_input.trim().to_string();
                            if !new_title.is_empty() {
                                self.active_field = ActiveField::None;
                                let c = self.core.clone();
                                self.rt
                                    .spawn(async move { c.rename_playlist(kind, new_title).await });
                                cx.notify();
                            }
                        }
                    }
                    ActiveField::ModalInput => self.submit_input_modal(cx),
                    ActiveField::AiPlaylistPrompt => self.trigger_ai_playlist_generate(cx),
                    ActiveField::AiPlaylistGenreSearch => {
                        self.active_field = ActiveField::None;
                        cx.notify();
                    }
                    ActiveField::AiPlaylistTitle => {
                        self.active_field = ActiveField::None;
                        cx.notify();
                    }
                    _ => {
                        self.active_field = ActiveField::None;
                        cx.notify();
                    }
                },
                _ => {
                    if !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform {
                        if let Some(ref ch) = ks.key_char {
                            if !ch.chars().any(|c| c.is_control()) {
                                self.active_text_mut().push_str(ch);
                                if self.active_field == ActiveField::LikesFilter
                                    || self.active_field == ActiveField::WaveStationSearch
                                {
                                    self.center_scroll.reset();
                                }
                                cx.notify();
                            }
                        }
                    }
                }
            }
            return;
        }

        // Global playback shortcuts when no text input is focused
        if !self.auth_required {
            match key {
                "space" => {
                    self.core.toggle_play_pause();
                    cx.notify();
                }
                "k" | "л" => {
                    if self.fullscreen {
                        self.karaoke_focus = !self.karaoke_focus;
                        self.lyrics_user_cooldown = 0.0;
                        cx.notify();
                    }
                }
                "right" => {
                    let target = self.live_pos_secs + 5.0;
                    self.live_pos_secs = target;
                    let c = self.core.clone();
                    self.rt.spawn(async move { c.seek_secs(target).await });
                }
                "left" => {
                    let target = (self.live_pos_secs - 5.0).max(0.0);
                    self.live_pos_secs = target;
                    let c = self.core.clone();
                    self.rt.spawn(async move { c.seek_secs(target).await });
                }
                "m" | "ь" => {
                    self.core.toggle_mute();
                    cx.notify();
                }
                "l" | "д" => {
                    if let Some(cur) = self.ui.current_track.clone() {
                        let c = self.core.clone();
                        self.rt.spawn(async move { c.toggle_like_track(cur).await });
                    }
                }
                _ => {}
            }
        }
    }

    pub(super) fn active_text_mut(&mut self) -> &mut String {
        match self.active_field {
            ActiveField::Search => &mut self.search_query,
            ActiveField::LikesFilter => &mut self.likes_filter,
            ActiveField::WaveStationSearch => &mut self.wave_station_search,
            ActiveField::AiPlaylistPrompt => &mut self.ai_pl_prompt,
            ActiveField::AiPlaylistGenreSearch => &mut self.ai_pl_genre_query,
            ActiveField::AiPlaylistTitle => &mut self.ai_pl_title_input,
            ActiveField::NewPlaylist => &mut self.new_playlist_name,
            ActiveField::RenamePlaylist => &mut self.playlist_rename_input,
            ActiveField::AuthToken => &mut self.token_input,
            ActiveField::ModalInput => &mut self.modal_input,
            ActiveField::None => &mut self.search_query,
        }
    }

}
