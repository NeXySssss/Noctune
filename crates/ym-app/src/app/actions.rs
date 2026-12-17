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

    pub(super) fn open_track_context_menu(
        &mut self,
        track: Track,
        index: usize,
        removable_playlist_kind: Option<u64>,
        pos: gpui::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.close_all_popovers();
        self.context_menu = Some(TrackContextMenu {
            track,
            index,
            removable_playlist_kind,
            x: f32::from(pos.x),
            y: f32::from(pos.y),
        });
        cx.notify();
    }

    pub(super) fn open_current_track_menu(
        &mut self,
        pos: gpui::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if let Some(track) = self.ui.current_track.clone() {
            let idx = self.ui.queue_index;
            self.open_track_context_menu(track, idx, None, pos, cx);
        }
    }

    pub(super) fn open_lib_context_menu(
        &mut self,
        menu: LibraryContextMenu,
        cx: &mut Context<Self>,
    ) {
        self.close_all_popovers();
        self.lib_context_menu = Some(menu);
        cx.notify();
    }

    pub(super) fn open_artist_context_menu(
        &mut self,
        artist_id: String,
        artist_name: String,
        cover_url: Option<String>,
        pos: gpui::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if artist_id.is_empty() {
            return;
        }
        self.close_all_popovers();
        self.artist_context_menu = Some(ArtistContextMenu {
            artist_id,
            artist_name,
            cover_url,
            x: f32::from(pos.x),
            y: f32::from(pos.y),
        });
        cx.notify();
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
            self.open_track_context_menu(track, idx, removable_playlist_kind, pos, cx);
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
            CoreNotification::AuthReady(acc) => {
                self.cancel_auth_flows();
                self.auth_required = false;
                self.auth_busy = false;
                self.auth_error = None;
                self.profile_refreshing = false;
                self.active_field = ActiveField::None;
                self.holiday_tree_synced_after_auth = false;
                self.request_cover(acc.avatar_url());
            }
            CoreNotification::AccountUpdated(acc) => {
                self.profile_refreshing = false;
                self.request_cover(acc.avatar_url());
                self.show_toast("Данные аккаунта и Плюса обновлены");
            }
            CoreNotification::AccountUpdateFailed(err) => {
                self.profile_refreshing = false;
                self.show_toast(format!("Не удалось обновить профиль: {err}"));
            }
            CoreNotification::AuthRequired(err) => {
                self.auth_required = true;
                self.auth_busy = false;
                self.auth_error = err;
                if self.auth_qr.is_none() && self.auth_device.is_none() && !self.auth_flow_loading
                {
                    self.start_active_auth_flow(false, cx);
                }
                self.active_field = if self.auth_tab == super::auth::AuthTab::Token {
                    ActiveField::AuthToken
                } else {
                    ActiveField::None
                };
            }
            CoreNotification::LibraryUpdated => {
                // Covers load lazily on demand via `cover_img()` to keep RAM lean.
                if self.tree_visible && !self.holiday_tree_synced_after_auth {
                    self.holiday_tree_synced_after_auth = true;
                    self.core
                        .load_holiday_tree_artists(crate::holiday_tree::MAX_ORNAMENTS);
                }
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
            CoreNotification::MultivibeRoomsLoaded(rooms) => {
                for r in &rooms {
                    for av in r.avatar_urls(100) {
                        self.request_cover(Some(av));
                    }
                }
                self.ui.multivibe_rooms = rooms;
            }
            CoreNotification::MultivibeRoomCreated(room) => {
                let url = room.invite_url();
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(url));
                self.show_toast("Ссылка «Моя волна на двоих» скопирована — отправь другу!");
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
            CoreNotification::AiPlaylistSaveFailed(err) => {
                self.ai_pl_saving = false;
                self.show_toast(err);
            }
            CoreNotification::SearchLoaded(sr) => {
                self.search_loading = false;
                if let Some(ref tb) = sr.tracks {
                    self.prefetch_tracks(&tb.results, 20);
                }
                if let Some(ref ab) = sr.artists {
                    for a in ab.results.iter().take(8) {
                        self.request_cover(a.cover_url(200));
                    }
                }
                if let Some(ref albs) = sr.albums {
                    for a in albs.results.iter().take(10) {
                        self.request_cover(a.cover_url(200));
                    }
                }
                self.search_result = Some(sr);
            }
            CoreNotification::ArtistLoaded(a) => {
                self.detail_loading = false;
                self.request_cover(a.artist.cover_url(300));
                self.prefetch_tracks(&a.popular_tracks, 15);
                for alb in a.albums.iter().take(12) {
                    self.request_cover(alb.cover_url(200));
                }
                for sim in a.similar_artists.iter().take(8) {
                    self.request_cover(sim.cover_url(200));
                }
                self.artist_detail = Some(a);
            }
            CoreNotification::AlbumLoaded(alb) => {
                self.detail_loading = false;
                self.request_cover(alb.cover_url(300));
                let trs = alb.all_tracks();
                self.prefetch_tracks(&trs, 24);
                self.album_detail = Some(alb);
            }
            CoreNotification::PlaylistLoaded(pl) => {
                self.detail_loading = false;
                self.request_cover(pl.cover_url(300));
                let trs: Vec<Track> = pl.tracks.iter().filter_map(|e| e.track.clone()).collect();
                self.prefetch_tracks(&trs, 24);
                self.playlist_rename_input = pl.title.clone();
                self.playlist_detail = Some(pl);
            }
            CoreNotification::LyricsLoaded(lyr) => {
                if self.lyrics_track_id.as_deref() == Some(lyr.track_id.as_str()) {
                    self.lyrics_layouts = Default::default();
                    let should_auto_translate = self.lyrics_translate_enabled
                        && self.ui.settings.modules.lyrics_plus
                        && self.lyrics_translations_track_id.as_deref()
                            != Some(lyr.track_id.as_str());
                    let tid = lyr.track_id.clone();
                    let lines: Vec<String> = if should_auto_translate {
                        lyr.lines.iter().map(|l| l.text.clone()).collect()
                    } else {
                        Vec::new()
                    };
                    self.lyrics = Some(lyr);
                    self.lyrics_error = None;
                    if should_auto_translate && !lines.is_empty() {
                        self.lyrics_translating = true;
                        let c = self.core.clone();
                        self.rt.spawn(async move {
                            c.translate_lyrics(tid, lines).await;
                        });
                    }
                }
            }
            CoreNotification::LyricsFailed(e) => {
                self.lyrics = None;
                self.lyrics_error = Some(e);
            }
            CoreNotification::TrackCreditsLoaded { track_id, credits } => {
                self.track_credits_loading = false;
                if self.ui.current_track.as_ref().map(|t| t.id.as_str()) == Some(track_id.as_str()) {
                    self.track_credits_id = Some(track_id);
                    self.track_credits = credits;
                }
            }
            CoreNotification::LyricsTranslated {
                track_id,
                translations,
            } => {
                if self.lyrics_track_id.as_deref() == Some(track_id.as_str()) {
                    self.lyrics_translations_track_id = Some(track_id);
                    self.lyrics_translations = translations;
                    self.lyrics_layouts = Default::default();
                }
                self.lyrics_translating = false;
            }
            CoreNotification::LyricsTranslationFailed => {
                self.lyrics_translating = false;
                self.lyrics_translate_enabled = false;
            }
            CoreNotification::ListeningStatsLoaded(report) => {
                self.stats_loading = false;
                self.stats_report = Some(report);
                if self.tree_visible {
                    self.core
                        .load_holiday_tree_artists(crate::holiday_tree::MAX_ORNAMENTS);
                }
            }
            CoreNotification::HolidayTreeArtistsLoaded(artists) => {
                for artist in &artists {
                    self.request_cover(artist.cover_url.clone());
                }
                self.holiday_tree_artists = artists;
                self.holiday_tree_loaded = true;
            }
            CoreNotification::JamUpdated(snap) => {
                self.ui.jam = snap;
            }
            CoreNotification::CoverReady { url, path } => {
                if self.cover_paths.get(&url) == Some(&path) {
                    return;
                }
                if self.cover_paths.len() >= 2000 {
                    self.cover_paths.clear();
                    self.cover_ambients.clear();
                    self.requested_covers.borrow_mut().clear();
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
                if let Some(handle) = self.pip_window.take() {
                    if let Ok(mut guard) = self.pip_snapshot.write() {
                        guard.closed = true;
                    }
                    let _ = handle;
                }
                self.core.save_session_now();
                cx.quit();
            }
        }
    }

    pub(super) fn navigate(&mut self, target: Page, cx: &mut Context<Self>) {
        self.close_all_popovers();
        self.confirm_delete_playlist = None;
        self.confirm_logout = false;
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
                    self.request_cover(a.cover_url(200));
                }
            }
            Page::Collection(CollectionTab::Artists) => {
                let arts = self.ui.liked_artists.clone();
                for a in arts.iter().take(36) {
                    self.request_cover(a.cover_url(200));
                }
            }
            Page::Collection(CollectionTab::History) => {
                let hist = self.ui.history_tracks.clone();
                self.prefetch_tracks(&hist, 24);
            }
            Page::Stats => {
                self.stats_loading = true;
                self.core.load_listening_stats(self.stats_days);
            }
            Page::Modules => {
                let m = &self.ui.settings.modules;
                if self.module_wled_input.is_empty() && !m.wled_url.is_empty() {
                    self.module_wled_input = m.wled_url.clone();
                }
                if self.module_ha_url_input.is_empty() && !m.ha_url.is_empty() {
                    self.module_ha_url_input = m.ha_url.clone();
                }
                if self.module_ha_token_input.is_empty() && !m.ha_token.is_empty() {
                    self.module_ha_token_input = m.ha_token.clone();
                }
                if self.module_ha_entity_input.is_empty() && !m.ha_entity.is_empty() {
                    self.module_ha_entity_input = m.ha_entity.clone();
                }
                if self.module_jam_url_input.is_empty() && !m.jam_last_url.is_empty() {
                    self.module_jam_url_input = m.jam_last_url.clone();
                }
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
        self.artist_context_menu = None;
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
                    s.save_wave_preset_full(ym_cache::WavePresetDraft {
                        name: n,
                        seeds,
                        subtitle,
                        cover_url,
                        session_id: sid,
                        saved_feedbacks: fbs,
                        incognito: incog,
                        ai_content_reduced: ai_red,
                    });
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
            InputModal::RenameMultivibeRoom { room_id } => {
                if !value.is_empty() {
                    let c = self.core.clone();
                    self.rt
                        .spawn(async move { c.rename_multivibe_room(room_id, value).await });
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
            InputModal::AddTrackTag { track_id, .. } => {
                if !value.is_empty() {
                    for tag in value.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
                        self.core.add_track_tag(&track_id, tag);
                    }
                    self.show_toast(format!("Тег добавлен: {value}"));
                }
            }
            InputModal::SetLocalAudioOverride { track_id, .. } => {
                if value.is_empty() {
                    self.core.clear_local_audio_override(&track_id);
                } else {
                    let expanded = super::modules::expand_tilde(&value)
                        .to_string_lossy()
                        .to_string();
                    self.core.set_local_audio_override(track_id, expanded);
                }
            }
            InputModal::AddBookmark => {
                self.core.add_current_bookmark(value);
            }
        }
        cx.notify();
    }

    pub(super) fn toggle_pip_lyrics(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.pip_window.take() {
            let was_open = handle
                .update(cx, |_, window, _| {
                    window.remove_window();
                })
                .is_ok();
            if was_open {
                cx.notify();
                return;
            }
        }
        self.ensure_lyrics_for_current();
        self.sync_pip_snapshot();
        let task = crate::lyrics_pip::open_pip_lyrics_window(
            self.core.clone(),
            self.rt.clone(),
            self.pip_snapshot.clone(),
            cx,
        );
        cx.spawn(async move |this, cx| {
            if let Ok(handle) = task.await {
                let _ = this.update(cx, |this, cx| {
                    this.pip_window = Some(handle);
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub(super) fn sync_pip_snapshot(&self) {
        let mut snap = self
            .pip_snapshot
            .write()
            .unwrap_or_else(|e| e.into_inner());
        snap.revision = snap.revision.wrapping_add(1);
        if let Some(ref tr) = self.ui.current_track {
            snap.track_title = tr.display_title();
            snap.track_artist = tr.artist_names();
        } else {
            snap.track_title.clear();
            snap.track_artist.clear();
        }
        snap.duration_secs = self.ui.duration_secs;
        snap.is_playing = self.ui.is_playing;
        snap.playback_speed = self.ui.playback_speed;
        snap.lyrics = self.lyrics.clone();
        snap.translations = if self.lyrics_translate_enabled
            && self.lyrics_translations_track_id.as_deref() == self.lyrics_track_id.as_deref()
        {
            Some(self.lyrics_translations.clone())
        } else {
            None
        };
    }

    pub(super) fn ensure_credits_for_current(&mut self) {
        if !self.ui.settings.modules.dj_info_credits {
            return;
        }
        let Some(tid) = self.ui.current_track.as_ref().map(|t| t.id.clone()) else {
            return;
        };
        if tid.starts_with("generative:") {
            return;
        }
        if self.track_credits_id.as_deref() == Some(tid.as_str()) {
            return;
        }
        self.track_credits_id = Some(tid.clone());
        self.track_credits.clear();
        self.track_credits_loading = true;
        let c = self.core.clone();
        self.rt.spawn(async move {
            c.load_track_credits(tid).await;
        });
    }

    pub(super) fn request_lyrics_translation(&mut self, cx: &mut Context<Self>) {
        if self.lyrics_translate_enabled {
            self.lyrics_translate_enabled = false;
            self.sync_pip_snapshot();
            cx.notify();
            return;
        }
        self.lyrics_translate_enabled = true;
        let Some(ref lyr) = self.lyrics else {
            self.ensure_lyrics_for_current();
            cx.notify();
            return;
        };
        if self.lyrics_translations_track_id.as_deref() == Some(lyr.track_id.as_str())
            && self.lyrics_translations.len() == lyr.lines.len()
        {
            self.sync_pip_snapshot();
            cx.notify();
            return;
        }
        let tid = lyr.track_id.clone();
        let lines: Vec<String> = lyr.lines.iter().map(|l| l.text.clone()).collect();
        self.lyrics_translating = true;
        let c = self.core.clone();
        self.rt.spawn(async move {
            c.translate_lyrics(tid, lines).await;
        });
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

    pub(super) fn is_default_wave_active(&self) -> bool {
        self.ui.wave_active
            && !self.ui.wave_generative_active
            && (self.active_wave_seeds.is_empty()
                || (self.active_wave_seeds.len() == 1
                    && self.active_wave_seeds[0] == "user:onyourwave"))
    }

    pub(super) fn start_default_wave(&mut self, cx: &mut Context<Self>) {
        if self.is_default_wave_active() && self.ui.current_track.is_some() {
            self.core.toggle_play_pause();
            cx.notify();
        } else {
            self.selected_wave_seeds.clear();
            self.wave_base_seed = None;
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
            self.cancel_auth_flows();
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

        // Ctrl+K / Cmd+K -> Power Bar Spotlight Command Palette
        if (ks.modifiers.control || ks.modifiers.platform)
            && (key == "k" || key == "л")
            && self.ui.settings.modules.power_bar
            && !self.auth_required
        {
            self.power_bar_open = !self.power_bar_open;
            if self.power_bar_open {
                self.power_bar_query.clear();
                self.power_bar_selected = 0;
                self.close_all_popovers();
                self.active_field = ActiveField::PowerBar;
            } else if self.active_field == ActiveField::PowerBar {
                self.active_field = ActiveField::None;
            }
            cx.notify();
            return;
        }
        // Ctrl+F -> focus search bar
        if (ks.modifiers.control || ks.modifiers.platform) && (key == "f" || key == "а") {
            self.power_bar_open = false;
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
            self.power_bar_open = false;
            self.power_bar_query.clear();
            self.power_bar_selected = 0;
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
                if let Some(item) = cx.read_from_clipboard()
                    && let Some(txt) = item.text() {
                        let clean = txt.replace(['\r', '\n'], " ");
                        self.active_text_mut().push_str(&clean);
                        cx.notify();
                    }
                return;
            }
            match key {
                "up" if self.active_field == ActiveField::PowerBar => {
                    self.power_bar_move_selection(-1, cx);
                }
                "down" if self.active_field == ActiveField::PowerBar => {
                    self.power_bar_move_selection(1, cx);
                }
                "backspace" => {
                    self.active_text_mut().pop();
                    if self.active_field == ActiveField::PowerBar {
                        self.power_bar_selected = 0;
                    }
                    if self.active_field == ActiveField::LikesFilter
                        || self.active_field == ActiveField::WaveStationSearch
                    {
                        self.center_scroll.reset();
                    }
                    cx.notify();
                }
                "enter" => match self.active_field {
                    ActiveField::PowerBar => self.power_bar_confirm(cx),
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
                    ActiveField::MultivibeJoin => {
                        self.submit_multivibe_or_jam_join(cx);
                    }
                    ActiveField::AiPlaylistPrompt => self.trigger_ai_playlist_generate(cx),
                    ActiveField::AiPlaylistGenreSearch => {
                        self.active_field = ActiveField::None;
                        cx.notify();
                    }
                    ActiveField::AiPlaylistTitle => {
                        self.active_field = ActiveField::None;
                        cx.notify();
                    }
                    ActiveField::ModuleWledUrl
                    | ActiveField::ModuleHaUrl
                    | ActiveField::ModuleHaToken
                    | ActiveField::ModuleHaEntity => {
                        self.save_lights();
                        self.active_field = ActiveField::None;
                        self.show_toast("Настройки подсветки сохранены");
                        cx.notify();
                    }
                    ActiveField::ModuleJamUrl => {
                        let url = self.module_jam_url_input.trim().to_string();
                        if !url.is_empty() {
                            self.core.join_jam_room(url);
                        }
                        self.active_field = ActiveField::None;
                        cx.notify();
                    }
                    ActiveField::ModuleBackupPath => {
                        self.active_field = ActiveField::None;
                        self.import_backup(cx);
                    }
                    ActiveField::ModuleCombineTitle => {
                        self.active_field = ActiveField::None;
                        cx.notify();
                    }
                    ActiveField::ModuleUncensorManifest => {
                        let u = self.module_uncensor_manifest_input.trim().to_string();
                        self.active_field = ActiveField::None;
                        if !u.is_empty() {
                            let is_remote = u.starts_with("http://") || u.starts_with("https://");
                            if is_remote && !self.ui.settings.modules.uncensor_external_warn_acked {
                                self.pending_uncensor_manifest = Some((truncate(&u, 32), u));
                            } else {
                                let mut next = self.ui.settings.modules.effective_uncensor_manifest_urls();
                                if !next.iter().any(|x| x == &u) {
                                    next.push(u);
                                }
                                self.ui.settings.modules.uncensor_manifest_urls = next;
                                self.ui.settings.modules.uncensor_manifest_url.clear();
                                self.module_uncensor_manifest_input.clear();
                                let saved = self.ui.settings.modules.uncensor_manifest_urls.clone();
                                self.core.mutate_modules(|m| {
                                    m.uncensor_manifest_urls = saved;
                                    m.uncensor_manifest_url.clear();
                                });
                                let c = self.core.clone();
                                self.rt.spawn(async move { c.reload_uncensor_manifests(true).await });
                            }
                        }
                        cx.notify();
                    }
                    _ => {
                        self.active_field = ActiveField::None;
                        cx.notify();
                    }
                },
                _ => {
                    if !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform
                        && let Some(ref ch) = ks.key_char
                            && !ch.chars().any(|c| c.is_control()) {
                                self.active_text_mut().push_str(ch);
                                if self.active_field == ActiveField::PowerBar {
                                    self.power_bar_selected = 0;
                                }
                                if self.active_field == ActiveField::LikesFilter
                                    || self.active_field == ActiveField::WaveStationSearch
                                {
                                    self.center_scroll.reset();
                                }
                                cx.notify();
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
                    let target = if self.ui.duration_secs > 0.0 {
                        (self.live_pos_secs + 5.0).min(self.ui.duration_secs)
                    } else {
                        self.live_pos_secs + 5.0
                    };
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
            ActiveField::MultivibeJoin => &mut self.multivibe_join_input,
            ActiveField::AiPlaylistPrompt => &mut self.ai_pl_prompt,
            ActiveField::AiPlaylistGenreSearch => &mut self.ai_pl_genre_query,
            ActiveField::AiPlaylistTitle => &mut self.ai_pl_title_input,
            ActiveField::NewPlaylist => &mut self.new_playlist_name,
            ActiveField::RenamePlaylist => &mut self.playlist_rename_input,
            ActiveField::AuthToken => &mut self.token_input,
            ActiveField::ModalInput => &mut self.modal_input,
            ActiveField::PowerBar => &mut self.power_bar_query,
            ActiveField::ModuleWledUrl => &mut self.module_wled_input,
            ActiveField::ModuleHaUrl => &mut self.module_ha_url_input,
            ActiveField::ModuleHaToken => &mut self.module_ha_token_input,
            ActiveField::ModuleHaEntity => &mut self.module_ha_entity_input,
            ActiveField::ModuleJamUrl => &mut self.module_jam_url_input,
            ActiveField::ModuleBackupPath => &mut self.module_backup_path_input,
            ActiveField::ModuleCombineTitle => &mut self.combine_title_input,
            ActiveField::ModuleUncensorManifest => &mut self.module_uncensor_manifest_input,
            ActiveField::None => &mut self.search_query,
        }
    }

}
