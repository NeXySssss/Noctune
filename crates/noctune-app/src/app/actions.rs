use super::types::*;
use super::NoctuneApp;
use crate::garland::{CatRage, cat_rage_shows_recovery};
use crate::theme;
use gpui::{Context, Hsla, KeyDownEvent, Pixels, Window};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use noctune_api::{
    parse_token_input, Album, Playlist, Track,
};
use noctune_core::{updater, CoreNotification};

const LANDING_TTL: Duration = Duration::from_secs(10 * 60);
const ARTIST_TTL: Duration = Duration::from_secs(5 * 60);
const COVER_PATH_CAP: usize = 512;
const COVER_PATH_EVICT_BATCH: usize = 128;

pub(super) fn evict_oldest_cover_paths(
    cover_paths: &mut HashMap<String, PathBuf>,
    cover_ambients: &mut HashMap<String, Hsla>,
    order: &mut VecDeque<String>,
    requested_covers: &mut HashSet<String>,
    is_protected: impl Fn(&str) -> bool,
) {
    if cover_paths.len() < COVER_PATH_CAP {
        return;
    }
    let mut evicted = 0usize;
    let max_scan = order.len();
    for _ in 0..max_scan {
        if evicted >= COVER_PATH_EVICT_BATCH {
            break;
        }
        let Some(key) = order.pop_front() else {
            break;
        };
        if !cover_paths.contains_key(&key) {
            continue;
        }
        if is_protected(&key) {
            order.push_back(key);
            continue;
        }
        cover_paths.remove(&key);
        cover_ambients.remove(&key);
        requested_covers.remove(&key);
        evicted += 1;
    }
    if evicted == 0 && cover_paths.len() >= COVER_PATH_CAP {
        let to_drop: Vec<String> = cover_paths
            .keys()
            .filter(|k| !is_protected(k))
            .take(COVER_PATH_EVICT_BATCH)
            .cloned()
            .collect();
        for key in to_drop {
            cover_paths.remove(&key);
            cover_ambients.remove(&key);
            requested_covers.remove(&key);
        }
    }
}

pub(super) fn should_notify_update_toast(
    version: &str,
    last_notified: Option<&str>,
    dismissed: Option<&str>,
) -> bool {
    last_notified != Some(version) && dismissed != Some(version)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RageKeyAction {
    PassThrough,
    Quit,
    Appease,
    Block,
}

pub(super) fn classify_cat_rage_key(
    rage: CatRage,
    key: &str,
    ctrl: bool,
    platform: bool,
    alt: bool,
) -> RageKeyAction {
    if matches!(rage, CatRage::Calm) {
        return RageKeyAction::PassThrough;
    }
    if platform && !ctrl && !alt && matches!(key, "q" | "й") {
        return RageKeyAction::Quit;
    }
    if alt && !ctrl && !platform && key == "f4" {
        return RageKeyAction::Quit;
    }
    if cat_rage_shows_recovery(rage)
        && !ctrl
        && !platform
        && !alt
        && matches!(key, "enter" | "escape")
    {
        return RageKeyAction::Appease;
    }
    RageKeyAction::Block
}

impl NoctuneApp {
    pub(super) fn ensure_ambient_for_url(&mut self, url: &str, cx: &mut Context<Self>) {
        if !self.is_ambient_cover_url(url)
            || self.cover_ambients.contains_key(url)
            || self.sampling_ambients.contains(url)
        {
            return;
        }
        let Some(path) = self.cover_paths.get(url).cloned() else {
            return;
        };
        let url_owned = url.to_string();
        self.sampling_ambients.insert(url_owned.clone());
        let sample = cx
            .background_executor()
            .spawn(async move { (theme::sample_ambient_color(&path), path) });
        cx.spawn(async move |this, cx| {
            let (color_opt, path) = sample.await;
            let _ = this.update(cx, |this, cx| {
                this.sampling_ambients.remove(&url_owned);
                if let Some(color) = color_opt
                    && this.cover_paths.get(&url_owned) == Some(&path)
                {
                    this.cover_ambients.insert(url_owned, color);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn ensure_ambient_for_current_track(&mut self, cx: &mut Context<Self>) {
        let Some(ref cur) = self.ui.current_track else {
            return;
        };
        let urls: Vec<String> = [600, 400, 300, 200, 100]
            .iter()
            .filter_map(|&sz| cur.cover_url(sz))
            .collect();
        for u in &urls {
            if self.cover_ambients.contains_key(u) {
                return;
            }
            if self.cover_paths.contains_key(u) {
                self.ensure_ambient_for_url(u, cx);
                return;
            }
        }
    }

    fn active_ambient_cover_urls(&self) -> HashSet<String> {
        let mut urls = HashSet::new();
        if let Some(ref tr) = self.ui.current_track {
            for sz in [600, 400, 300, 200, 100] {
                if let Some(u) = tr.cover_url(sz) {
                    urls.insert(u);
                }
            }
        }
        if let Some(u) = self.album_detail.as_ref().and_then(|a| a.cover_url(300)) {
            urls.insert(u);
        }
        if let Some(u) = self.playlist_detail.as_ref().and_then(|p| p.cover_url(300)) {
            urls.insert(u);
        }
        if let Some(u) = self
            .artist_detail
            .as_ref()
            .and_then(|a| a.artist.cover_url(300))
        {
            urls.insert(u);
        }
        if let Some(u) = self.active_profile_avatar_url() {
            urls.insert(u);
        }
        urls
    }

    fn insert_cover_path(&mut self, url: String, path: PathBuf) {
        if self.cover_paths.contains_key(&url) {
            self.cover_paths.insert(url.clone(), path);
            self.cover_ambients.remove(&url);
            return;
        }
        if self.cover_paths.len() >= COVER_PATH_CAP {
            let protected = self.active_ambient_cover_urls();
            let mut req = self.requested_covers.borrow_mut();
            evict_oldest_cover_paths(
                &mut self.cover_paths,
                &mut self.cover_ambients,
                &mut self.cover_path_order,
                &mut req,
                |k| protected.contains(k),
            );
        }
        self.cover_paths.insert(url.clone(), path);
        self.cover_path_order.push_back(url);
    }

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
                            t.display_title().to_lowercase().contains(&q)
                                || t.artist_names().to_lowercase().contains(&q)
                                || t.album_title().to_lowercase().contains(&q)
                        })
                        .nth(idx)
                        .cloned()
                }
            }
            TrackSource::History => self.ui.history_tracks.get(idx).cloned(),
            TrackSource::Offline => self.ui.offline_tracks.get(idx).map(|(t, _)| t.clone()),
            TrackSource::Search => {
                if let Some(unified) = self.active_unified_search() {
                    unified
                        .tracks
                        .get(idx)
                        .and_then(|g| g.active_track().cloned())
                } else {
                    self.search_result
                        .as_ref()
                        .and_then(|sr| sr.tracks.as_ref())
                        .and_then(|tb| tb.results.get(idx))
                        .cloned()
                }
            }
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
            queue_index: None,
            queue_revision: None,
            x: f32::from(pos.x),
            y: f32::from(pos.y),
        });
        cx.notify();
    }

    pub(super) fn open_queue_track_context_menu(
        &mut self,
        track: Track,
        queue_index: usize,
        queue_revision: u64,
        pos: gpui::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.close_all_popovers();
        self.context_menu = Some(TrackContextMenu {
            track,
            index: queue_index,
            removable_playlist_kind: None,
            queue_index: Some(queue_index),
            queue_revision: Some(queue_revision),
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


    pub(super) fn provider_mode(&self) -> noctune_core::MusicProviderMode {
        self.ui.settings.effective_provider_mode()
    }

    pub(super) fn is_youtube_only(&self) -> bool {
        self.provider_mode().is_youtube_only()
    }

    pub(super) fn is_yt_ui_enabled(&self) -> bool {
        self.provider_mode().uses_youtube() && self.ui.settings.yt_music.enabled
    }

    pub(super) fn is_yt_authenticated(&self) -> bool {
        let yt = &self.ui.settings.yt_music;
        !yt.cookie_header.trim().is_empty() || !yt.oauth_token.trim().is_empty()
    }

    pub(super) fn active_profile_avatar_url(&self) -> Option<String> {
        if self.is_youtube_only() {
            let url = self.ui.settings.yt_music.account_avatar_url.trim();
            (!url.is_empty()).then(|| url.to_string())
        } else {
            self.ui.account.as_ref().and_then(|a| a.avatar_url())
        }
    }

    pub(super) fn active_profile_display_label(&self) -> String {
        if self.is_youtube_only() {
            let name = self.ui.settings.yt_music.account_name.trim();
            if !name.is_empty() {
                name.to_string()
            } else if self.is_yt_authenticated() {
                "YouTube Music".to_string()
            } else {
                "YT Гость".to_string()
            }
        } else {
            self.ui
                .account
                .as_ref()
                .map(|a| a.account.login.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Яндекс".into())
        }
    }

    pub(super) fn search_placeholder(&self) -> &'static str {
        match self.provider_mode() {
            noctune_core::MusicProviderMode::YoutubeOnly => "Поиск в YouTube Music...",
            noctune_core::MusicProviderMode::YandexOnly => "Поиск в Яндекс Музыке...",
            noctune_core::MusicProviderMode::Hybrid => "Поиск треков, артистов, YT Music...",
        }
    }

    pub(super) fn wave_label(&self) -> &'static str {
        if self.is_youtube_only() {
            "YouTube-волна"
        } else {
            "Моя волна"
        }
    }

    pub(super) fn wave_label_acc(&self) -> &'static str {
        if self.is_youtube_only() {
            "YouTube-волну"
        } else {
            "Мою волну"
        }
    }

    pub(super) fn wave_label_gen(&self) -> &'static str {
        if self.is_youtube_only() {
            "YouTube-волны"
        } else {
            "Моей волны"
        }
    }

    pub(super) fn is_editable_local_playlist(&self, owner: u64, kind: u64) -> bool {
        owner == 0 && self.core.cache().get_hybrid_playlist_by_kind(kind).is_some()
    }

    pub(super) fn track_origin_badge(
        &self,
        track: &Track,
        active_id: Option<&str>,
    ) -> Option<(&'static str, bool)> {
        origin_badge_for_track_in_mode(
            track,
            active_id,
            self.ui.current_playback_origin,
            &self.ui.quality_badge,
            self.is_youtube_only(),
        )
    }

    pub(super) fn quality_badge_color(&self) -> gpui::Hsla {
        let is_yt = self.ui.current_playback_origin.is_youtube()
            || self.ui.quality_badge.starts_with("YT");
        let is_flac = !is_yt && self.ui.quality_badge.contains("FLAC");
        if is_yt {
            theme::danger_red()
        } else if is_flac {
            theme::badge_green()
        } else {
            theme::accent_gold()
        }
    }

    pub(super) fn clear_search(&mut self, cx: &mut Context<Self>) {
        self.active_field = ActiveField::Search;
        self.input_select_all = false;
        self.search_query.clear();
        self.search_result = None;
        self.unified_search = None;
        self.ui.unified_search = None;
        self.search_error = None;
        self.search_loading = false;
        self.search_loading_more = false;
        self.core.state.write().unified_search = None;
        cx.notify();
    }

    pub(super) fn set_provider_mode(
        &mut self,
        mode: noctune_core::MusicProviderMode,
        cx: &mut Context<Self>,
    ) {
        self.ui.settings.set_provider_mode(mode);
        self.auth_provider_mode = mode;
        if mode.is_yandex_only() {
            self.unified_search = None;
        }
        if mode.is_youtube_only() {
            if self.auth_required {
                self.page = Page::Home;
            }
            self.auth_required = false;
            self.auth_busy = false;
            self.cancel_auth_flows();
            self.auth_error = None;
        }
        self.core.switch_provider_mode(mode);
        self.show_toast(format!("Режим: {}", mode.label_ru()));
        cx.notify();
    }

    pub(super) fn handle_notification(&mut self, n: CoreNotification, cx: &mut Context<Self>) {
        match n {
            CoreNotification::AuthReady(acc) => {
                self.cancel_auth_flows();
                self.auth_required = false;
                self.auth_busy = false;
                self.auth_error = None;
                self.token_input.clear();
                self.profile_refreshing = false;
                self.active_field = ActiveField::None;
                self.holiday_tree_synced_after_auth = false;
                if !self.auth_provider_mode.is_youtube_only()
                    && self.ui.settings.effective_provider_mode() != self.auth_provider_mode
                {
                    let chosen = self.auth_provider_mode;
                    self.ui.settings.set_provider_mode(chosen);
                    let c = self.core.clone();
                    self.rt.spawn(async move {
                        c.set_provider_mode(chosen).await;
                    });
                }
                let avatar = acc.avatar_url();
                self.request_cover(avatar.clone());
                if let Some(ref u) = avatar {
                    self.ensure_ambient_for_url(u, cx);
                }
            }
            CoreNotification::AccountUpdated(acc) => {
                self.profile_refreshing = false;
                let avatar = acc.avatar_url();
                self.request_cover(avatar.clone());
                if let Some(ref u) = avatar {
                    self.ensure_ambient_for_url(u, cx);
                }
                self.show_toast("Данные аккаунта и Плюса обновлены");
            }
            CoreNotification::AccountUpdateFailed(err) => {
                self.profile_refreshing = false;
                self.show_toast(format!("Не удалось обновить профиль: {err}"));
            }
            CoreNotification::AuthRequired(err) => {
                if self.is_youtube_only() {
                    return;
                }
                // Wipe previous account's UI state so switching accounts never leaks old pages/data.
                self.auth_required = true;
                self.auth_busy = false;
                self.auth_error = err;
                self.token_input.clear();
                self.page = Page::Home;
                self.back_stack.clear();
                self.forward_stack.clear();
                self.landing_blocks.clear();
                self.landing_loaded = false;
                self.landing_fetched_at = None;
                self.landing_refreshing = false;
                self.landing_error = None;
                self.artist_detail = None;
                self.artist_fetched_at = None;
                self.artist_refreshing = false;
                self.artist_albums_loading = false;
                self.artist_popular_albums.clear();
                self.artist_popular_pager = None;
                self.artist_popular_loaded = false;
                self.artist_popular_loading = false;
                self.album_detail = None;
                self.playlist_detail = None;
                self.detail_loading = false;
                self.detail_error = None;
                self.search_result = None;
                self.unified_search = None;
                self.search_page = 0;
                self.search_exhausted = false;
                self.search_loading_more = false;
                self.search_error = None;
                self.search_query.clear();
                self.yt_versions_modal = None;
                self.yt_import_modal_open = false;
                self.yt_import_busy = false;
                self.yt_import_error = None;
                self.yt_check_busy = false;
                self.stats_report = None;
                self.stats_resolved_tracks.clear();
                self.ai_pl_result = None;
                self.ai_pl_saved_playlist = None;
                self.lyrics = None;
                self.lyrics_track_id = None;
                self.lyrics_error = None;
                self.fullscreen = false;
                self.power_bar_open = false;
                self.close_all_popovers();
                if self.auth_provider_mode.is_youtube_only() {
                    let cur = self.ui.settings.effective_provider_mode();
                    self.auth_provider_mode = if cur.is_youtube_only() {
                        noctune_core::MusicProviderMode::Hybrid
                    } else {
                        cur
                    };
                }
                if !self.auth_provider_mode.is_youtube_only()
                    && self.auth_qr.is_none()
                    && self.auth_device.is_none()
                    && !self.auth_flow_loading
                {
                    self.start_active_auth_flow(false, cx);
                }
                self.active_field = if !self.auth_provider_mode.is_youtube_only()
                    && self.auth_tab == super::auth::AuthTab::Token
                {
                    ActiveField::AuthToken
                } else {
                    ActiveField::None
                };
            }
            CoreNotification::LibraryUpdated => {
                // Covers load lazily on demand via `cover_img()` to keep RAM lean.
                if self.tree_visible
                    && self.page == Page::Home
                    && !self.holiday_tree_synced_after_auth
                {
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
                                    items.push(pl);
                                }
                            }
                            if !items.is_empty() {
                                parsed.push(HomeBlock::Playlists { title, items });
                            }
                        }
                        "new-releases" => {
                            let mut items = Vec::new();
                            for e in &b.entities {
                                if let Ok(alb) = serde_json::from_value::<Album>(e.data.clone()) {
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
                            if !tracks.is_empty() {
                                parsed.push(HomeBlock::Chart { title, tracks });
                            }
                        }
                        _ => {}
                    }
                }
                self.home_shelf_scrolls.resize_with(parsed.len(), SmoothScrollX::new);
                for scroll in &mut self.home_shelf_scrolls {
                    scroll.reset();
                }
                self.landing_blocks = parsed;
                self.landing_loaded = true;
                self.landing_fetched_at = Some(Instant::now());
                self.landing_refreshing = false;
                self.landing_error = None;
            }
            CoreNotification::LandingLoadFailed(err) => {
                self.landing_loaded = true;
                self.landing_refreshing = false;
                self.landing_error = Some(err);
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
            CoreNotification::YtWaveHubLoaded { sections, mixes } => {
                self.yt_wave_sections = sections;
                self.yt_wave_mixes = mixes;
                self.yt_wave_hub_loaded = true;
                self.yt_wave_hub_loading = false;
            }
            CoreNotification::YtMoodGenreCategoryLoaded {
                title,
                browse_id,
                params,
                shelves,
            } => {
                let matches_active = self.yt_wave_active_category.as_ref().is_some_and(
                    |(t, b, p)| t == &title && b == &browse_id && p == &params,
                );
                if matches_active {
                    self.yt_wave_category_shelves = shelves;
                    self.yt_wave_category_loading = false;
                    self.yt_wave_category_error = None;
                }
            }
            CoreNotification::YtMoodGenreCategoryFailed { title, error } => {
                if self
                    .yt_wave_active_category
                    .as_ref()
                    .is_some_and(|(t, _, _)| t == &title)
                {
                    self.yt_wave_category_loading = false;
                    self.yt_wave_category_error = Some(error);
                }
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
            CoreNotification::AiPlaylistGenerated(mut gen_pl) => {
                self.ai_pl_generating = false;
                self.ai_pl_saving = false;
                self.ai_pl_params_dirty = false;
                self.ai_pl_saved_playlist = None;
                self.ai_pl_error = None;
                if !self.ai_pl_title_dirty || self.ai_pl_title_input.trim().is_empty() {
                    self.ai_pl_title_input = gen_pl.title.clone();
                    self.ai_pl_title_dirty = false;
                }
                // Preserve any user-pinned tracks from the previous result at the top without duplicates.
                if !self.ai_pl_pinned_track_ids.is_empty()
                    && let Some(ref prev) = self.ai_pl_result
                {
                    let mut kept: Vec<_> = prev
                        .tracks
                        .iter()
                        .filter(|t| self.ai_pl_pinned_track_ids.contains(&t.track.id))
                        .cloned()
                        .collect();
                    if !kept.is_empty() {
                        let kept_ids: std::collections::HashSet<String> =
                            kept.iter().map(|t| t.track.id.clone()).collect();
                        let limit = gen_pl.tracks.len().max(kept.len());
                        for t in gen_pl.tracks.drain(..) {
                            if kept.len() >= limit {
                                break;
                            }
                            if !kept_ids.contains(&t.track.id) {
                                kept.push(t);
                            }
                        }
                        gen_pl.tracks = kept;
                    }
                }
                let trs: Vec<Track> = gen_pl.tracks.iter().map(|t| t.track.clone()).collect();
                self.prefetch_tracks(&trs, 24);
                self.ai_pl_result = Some(gen_pl);
            }
            CoreNotification::AiPlaylistFailed(err) => {
                self.ai_pl_generating = false;
                self.ai_pl_error = Some(err);
            }
            CoreNotification::AiPlaylistSaved {
                owner_uid, kind, ..
            } => {
                self.ai_pl_saving = false;
                self.ai_pl_saved_playlist = Some((owner_uid, kind));
            }
            CoreNotification::AiPlaylistSaveFailed(err) => {
                self.ai_pl_saving = false;
                self.show_toast(err);
            }
            CoreNotification::PlaylistDeleted { owner_uid, kind } => {
                if self
                    .playlist_detail
                    .as_ref()
                    .is_some_and(|p| p.owner_uid() == owner_uid && p.kind == kind)
                {
                    self.playlist_detail = None;
                }
                let is_deleted = |e: &HistoryEntry| {
                    matches!(
                        e.page,
                        Page::Playlist {
                            owner_uid: o,
                            kind: k
                        } if o == owner_uid && k == kind
                    )
                };
                self.back_stack.retain(|e| !is_deleted(e));
                self.forward_stack.retain(|e| !is_deleted(e));
                if matches!(
                    self.page,
                    Page::Playlist {
                        owner_uid: o,
                        kind: k
                    } if o == owner_uid && k == kind
                ) {
                    self.page = Page::Collection(CollectionTab::Playlists);
                    self.activate_page(false, false, cx);
                }
            }
            CoreNotification::DislikedTrack { track, was_liked } => {
                let msg = if was_liked {
                    format!("«{}» скрыт и убран из любимых", track.display_title())
                } else {
                    format!("«{}» скрыт из рекомендаций", track.display_title())
                };
                self.show_toast_with_undo(msg, ToastUndoAction::Dislike { track, was_liked });
            }
            CoreNotification::UnlikedTrack { track } => {
                let msg = format!("«{}» убран из любимых", track.display_title());
                self.show_toast_with_undo(msg, ToastUndoAction::Unlike { track });
            }
            CoreNotification::StatsTracksResolved(tracks) => {
                self.prefetch_tracks(&tracks, 24);
                for tr in tracks {
                    self.stats_resolved_tracks.insert(tr.id.clone(), tr);
                }
            }
            CoreNotification::SearchLoaded(sr) => {
                let cur_q = self.search_query.trim();
                let resp_q = sr.text.trim();
                if cur_q.is_empty()
                    || (!resp_q.is_empty() && resp_q.to_lowercase() != cur_q.to_lowercase())
                {
                    return;
                }
                self.search_loading = false;
                self.search_loading_more = false;
                self.search_page = 0;
                self.search_exhausted = false;
                self.search_error = None;
                if let Some(ref tb) = sr.tracks {
                    self.prefetch_tracks(&tb.results, 20);
                }
                if let Some(ref ab) = sr.artists {
                    for a in ab.results.iter().take(8) {
                        self.request_cover(a.cover_url(200));
                    }
                }
                if let Some(ref albs) = sr.albums {
                    for a in albs.results.iter().take(16) {
                        self.request_cover(a.cover_url(200));
                    }
                }
                self.search_result = Some(sr);
            }
            CoreNotification::SearchFailed { error: err, .. } => {
                self.search_loading = false;
                self.search_loading_more = false;
                self.search_error = Some(err);
            }
            CoreNotification::SearchPageLoaded {
                query,
                kind,
                page,
                response,
            } => {
                self.search_loading_more = false;
                if self.search_query.trim() == query && self.search_tab.api_type() == kind {
                    let mut prefetch_tracks_list = Vec::new();
                    let mut prefetch_covers = Vec::new();
                    let mut added_count = 0usize;
                    if let Some(ref mut cur) = self.search_result {
                        if let Some(next) = response.tracks {
                            let bucket = cur.tracks.get_or_insert_default();
                            bucket.total = next.total.max(bucket.total);
                            if next.per_page > 0 {
                                bucket.per_page = next.per_page;
                            }
                            let mut existing: HashSet<String> =
                                bucket.results.iter().map(|t| t.id.clone()).collect();
                            let added: Vec<Track> = next
                                .results
                                .into_iter()
                                .filter(|t| existing.insert(t.id.clone()))
                                .collect();
                            added_count += added.len();
                            prefetch_tracks_list.extend(added.iter().take(12).cloned());
                            bucket.results.extend(added);
                        }
                        if let Some(next) = response.artists {
                            let bucket = cur.artists.get_or_insert_default();
                            bucket.total = next.total.max(bucket.total);
                            if next.per_page > 0 {
                                bucket.per_page = next.per_page;
                            }
                            let mut existing: HashSet<String> =
                                bucket.results.iter().map(|a| a.id.clone()).collect();
                            for a in next.results {
                                if existing.insert(a.id.clone()) {
                                    if prefetch_covers.len() < 16
                                        && let Some(u) = a.cover_url(200)
                                    {
                                        prefetch_covers.push(u);
                                    }
                                    bucket.results.push(a);
                                    added_count += 1;
                                }
                            }
                        }
                        if let Some(next) = response.albums {
                            let bucket = cur.albums.get_or_insert_default();
                            bucket.total = next.total.max(bucket.total);
                            if next.per_page > 0 {
                                bucket.per_page = next.per_page;
                            }
                            let mut existing: HashSet<String> =
                                bucket.results.iter().map(|a| a.id.clone()).collect();
                            for a in next.results {
                                if existing.insert(a.id.clone()) {
                                    if prefetch_covers.len() < 16
                                        && let Some(u) = a.cover_url(200)
                                    {
                                        prefetch_covers.push(u);
                                    }
                                    bucket.results.push(a);
                                    added_count += 1;
                                }
                            }
                        }
                        if let Some(next) = response.playlists {
                            let bucket = cur.playlists.get_or_insert_default();
                            bucket.total = next.total.max(bucket.total);
                            if next.per_page > 0 {
                                bucket.per_page = next.per_page;
                            }
                            let mut existing: HashSet<(u64, u64)> = bucket
                                .results
                                .iter()
                                .map(|p| (p.owner_uid(), p.kind))
                                .collect();
                            for p in next.results {
                                if existing.insert((p.owner_uid(), p.kind)) {
                                    if prefetch_covers.len() < 16
                                        && let Some(u) = p.cover_url(200)
                                    {
                                        prefetch_covers.push(u);
                                    }
                                    bucket.results.push(p);
                                    added_count += 1;
                                }
                            }
                        }
                    } else {
                        added_count = 1;
                        self.search_result = Some(response);
                    }
                    if added_count == 0 {
                        self.search_exhausted = true;
                    }
                    if !prefetch_tracks_list.is_empty() {
                        self.prefetch_tracks(&prefetch_tracks_list, 12);
                    }
                    for url in prefetch_covers {
                        self.request_cover(Some(url));
                    }
                    self.search_page = page;
                }
            }
            CoreNotification::SearchPageFailed(_) => {
                self.search_loading_more = false;
            }
            CoreNotification::ArtistLoaded(a) => {
                let matches_page = matches!(
                    &self.page,
                    Page::Artist(id)
                        if id == &a.artist.id || a.source_id.as_deref() == Some(id.as_str())
                );
                if matches_page {
                    if matches!(&self.page, Page::Artist(id) if id != &a.artist.id) {
                        self.page = Page::Artist(a.artist.id.clone());
                    }
                    self.detail_loading = false;
                    self.artist_refreshing = false;
                    self.artist_albums_loading = false;
                    self.artist_popular_albums.clear();
                    self.artist_popular_pager = None;
                    self.artist_popular_loaded = false;
                    self.artist_popular_loading = false;
                    self.detail_error = None;
                    self.artist_fetched_at = Some(Instant::now());
                    let cover_300 = a.artist.cover_url(300);
                    let track_covers: Vec<Option<String>> = a
                        .popular_tracks
                        .iter()
                        .take(15)
                        .map(|t| t.cover_url(100))
                        .collect();
                    let last_release_covers: Vec<Option<String>> = a
                        .last_releases
                        .iter()
                        .take(4)
                        .map(|alb| alb.cover_url(300))
                        .collect();
                    let album_covers: Vec<Option<String>> = a
                        .albums
                        .iter()
                        .take(24)
                        .map(|alb| alb.cover_url(200))
                        .collect();
                    let need_rating_refresh = self.artist_album_sort == ArtistAlbumSort::Popular
                        && a.albums_pager.as_ref().is_some_and(|p| p.has_more());
                    let artist_id = a.artist.id.clone();
                    // Commit detail BEFORE requesting covers so synchronous/cached CoverReady
                    // sees `artist_detail` in `is_ambient_cover_url`.
                    self.artist_detail = Some(a);
                    self.request_cover(cover_300.clone());
                    if let Some(ref u) = cover_300 {
                        self.ensure_ambient_for_url(u, cx);
                    }
                    for u in track_covers {
                        self.request_cover(u);
                    }
                    for u in last_release_covers {
                        self.request_cover(u);
                    }
                    for u in album_covers {
                        self.request_cover(u);
                    }
                    if need_rating_refresh {
                        self.artist_popular_loading = true;
                        let c = self.core.clone();
                        self.rt.spawn(async move {
                            c.load_artist_albums_page(artist_id, 0, "rating".to_string())
                                .await;
                        });
                    }
                }
            }
            CoreNotification::ArtistLoadFailed { artist_id, error } => {
                if matches!(&self.page, Page::Artist(id) if id == &artist_id) {
                    self.detail_loading = false;
                    self.artist_refreshing = false;
                    self.artist_albums_loading = false;
                    self.artist_popular_loading = false;
                    if self.artist_detail.is_none() {
                        self.detail_error = Some(error);
                    }
                }
            }
            CoreNotification::ArtistAlbumsPageLoaded {
                artist_id,
                sort_by,
                page,
                mut pager,
                albums,
            } => {
                let mut prefetch_covers = Vec::new();
                if let Some(ref mut cur) = self.artist_detail
                    && cur.artist.id == artist_id
                {
                    if sort_by == "rating" {
                        self.artist_popular_loading = false;
                        self.artist_popular_loaded = true;
                        if page == 0 {
                            self.artist_popular_albums.clear();
                        }
                        let mut existing: HashSet<String> = self
                            .artist_popular_albums
                            .iter()
                            .map(|a| a.id.clone())
                            .collect();
                        let mut added = 0usize;
                        for alb in albums {
                            if alb.id.is_empty() || existing.insert(alb.id.clone()) {
                                if prefetch_covers.len() < 16
                                    && let Some(u) = alb.cover_url(200)
                                {
                                    prefetch_covers.push(u);
                                }
                                self.artist_popular_albums.push(alb);
                                added += 1;
                            }
                        }
                        if added == 0 && page > 0 {
                            pager.total = self.artist_popular_albums.len() as u32;
                        }
                        self.artist_popular_pager = Some(pager);
                    } else {
                        self.artist_albums_loading = false;
                        let mut existing: HashSet<String> =
                            cur.albums.iter().map(|a| a.id.clone()).collect();
                        let mut added = 0usize;
                        for alb in albums {
                            if alb.id.is_empty() || existing.insert(alb.id.clone()) {
                                if prefetch_covers.len() < 16
                                    && let Some(u) = alb.cover_url(200)
                                {
                                    prefetch_covers.push(u);
                                }
                                cur.albums.push(alb);
                                added += 1;
                            }
                        }
                        if added == 0 && page > 0 {
                            pager.total = cur.albums.len() as u32;
                        }
                        cur.albums_pager = Some(pager);
                    }
                }
                for url in prefetch_covers {
                    self.request_cover(Some(url));
                }
            }
            CoreNotification::ArtistAlbumsPageFailed {
                artist_id,
                sort_by,
                ..
            } => {
                if self
                    .artist_detail
                    .as_ref()
                    .is_some_and(|a| a.artist.id == artist_id)
                {
                    if sort_by == "rating" {
                        self.artist_popular_loading = false;
                    } else {
                        self.artist_albums_loading = false;
                    }
                }
            }
            CoreNotification::AlbumLoaded(alb) => {
                if matches!(&self.page, Page::Album(id) if id == &alb.id) {
                    self.detail_loading = false;
                    self.detail_error = None;
                    let cover_300 = alb.cover_url(300);
                    let track_covers: Vec<Option<String>> = alb
                        .all_tracks()
                        .into_iter()
                        .take(24)
                        .map(|t| t.cover_url(100))
                        .collect();
                    self.album_detail = Some(alb);
                    self.request_cover(cover_300.clone());
                    if let Some(ref u) = cover_300 {
                        self.ensure_ambient_for_url(u, cx);
                    }
                    for u in track_covers {
                        self.request_cover(u);
                    }
                }
            }
            CoreNotification::AlbumLoadFailed { album_id, error } => {
                if matches!(&self.page, Page::Album(id) if id == &album_id) {
                    self.detail_loading = false;
                    self.detail_error = Some(error);
                }
            }
            CoreNotification::PlaylistLoaded(pl) => {
                if matches!(&self.page, Page::Playlist { owner_uid, kind } if *owner_uid == pl.owner_uid() && *kind == pl.kind) {
                    self.detail_loading = false;
                    self.detail_error = None;
                    let cover_300 = pl.cover_url(300).or_else(|| {
                        pl.tracks
                            .iter()
                            .filter_map(|e| e.track.as_ref())
                            .find_map(|t| t.cover_url(300))
                    });
                    let track_covers: Vec<Option<String>> = pl
                        .tracks
                        .iter()
                        .filter_map(|e| e.track.as_ref())
                        .take(24)
                        .map(|t| t.cover_url(100))
                        .collect();
                    self.playlist_rename_input = pl.title.clone();
                    self.playlist_detail = Some(pl);
                    self.request_cover(cover_300.clone());
                    if let Some(ref u) = cover_300 {
                        self.ensure_ambient_for_url(u, cx);
                    }
                    for u in track_covers {
                        self.request_cover(u);
                    }
                }
            }
            CoreNotification::PlaylistLoadFailed {
                owner_uid,
                kind,
                error,
            } => {
                if matches!(&self.page, Page::Playlist { owner_uid: o, kind: k } if *o == owner_uid && *k == kind) {
                    self.detail_loading = false;
                    self.detail_error = Some(error);
                }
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
                    if self.pip_window.is_some() {
                        self.sync_pip_snapshot();
                    }
                }
            }
            CoreNotification::LyricsFailed { track_id, error } => {
                if self.lyrics_track_id.as_deref() == Some(track_id.as_str()) {
                    self.lyrics = None;
                    self.lyrics_error = Some(error);
                    if self.pip_window.is_some() {
                        self.sync_pip_snapshot();
                    }
                }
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
            }
            CoreNotification::ListeningStatsLoaded(report) => {
                self.stats_loading = false;
                // Batch-resolve any Top / Most-Skipped track IDs not already in local lists so
                // clicking or right-clicking any track in Stats always works reliably.
                let mut missing_ids = Vec::new();
                for id in report
                    .top_tracks
                    .iter()
                    .map(|t| &t.track_id)
                    .chain(report.most_skipped.iter().map(|t| &t.track_id))
                {
                    let have_local = self.stats_resolved_tracks.contains_key(id)
                        || self.ui.liked_tracks.iter().any(|t| &t.id == id)
                        || self.ui.history_tracks.iter().any(|t| &t.id == id)
                        || self.ui.queue.iter().any(|t| &t.id == id)
                        || self.ui.offline_tracks.iter().any(|(t, _)| &t.id == id);
                    if !have_local && !missing_ids.iter().any(|x| x == id) {
                        missing_ids.push(id.clone());
                    }
                }
                if !missing_ids.is_empty() {
                    let c = self.core.clone();
                    self.rt.spawn(async move {
                        c.fetch_tracks_by_ids(missing_ids).await;
                    });
                }
                self.stats_report = Some(report);
                if self.tree_visible {
                    self.core
                        .load_holiday_tree_artists(crate::holiday_tree::MAX_ORNAMENTS);
                }
            }
            CoreNotification::CloudSyncUpdated(status) => {
                let finished_now = self.ui.cloud_sync.syncing && !status.syncing;
                let has_err = status.last_error.is_some();
                self.ui.cloud_sync = status;
                if finished_now && !has_err {
                    self.ui.settings.yt_music = self.core.state.read().settings.yt_music.clone();
                    if self.auth_required
                        && self.auth_provider_mode.is_youtube_only()
                        && self.is_yt_authenticated()
                    {
                        self.set_provider_mode(noctune_core::MusicProviderMode::YoutubeOnly, cx);
                    } else if self.page == Page::Stats {
                        self.reload_stats(self.stats_days, cx);
                    }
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
            CoreNotification::ConnectUpdated(snap) => {
                self.ui.connect = snap;
                self.sync_connect_inputs_from_snapshot();
            }
            CoreNotification::CoverReady { url, path } => {
                if self.cover_paths.get(&url) == Some(&path) {
                    if self.is_ambient_cover_url(&url) && !self.cover_ambients.contains_key(&url) {
                        self.ensure_ambient_for_url(&url, cx);
                    }
                    return;
                }
                self.insert_cover_path(url.clone(), path);
                self.ensure_ambient_for_url(&url, cx);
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
                if self.update_banner_dismissed_ver.as_deref() != Some(info.version.as_str()) {
                    self.update_banner_dismissed_ver = None;
                }
                if should_notify_update_toast(
                    &info.version,
                    self.last_notified_update_ver.as_deref(),
                    self.update_banner_dismissed_ver.as_deref(),
                ) {
                    self.last_notified_update_ver = Some(info.version.clone());
                    if self.news.open && self.news.releases.is_empty() {
                        self.load_news(info.tag.clone(), cx);
                    }
                }
                self.available_update = Some(info);
            }
            CoreNotification::UpdatePendingBuild(ver) => {
                self.update_checking = false;
                let msg = format!(
                    "Вышла v{ver}, но сборка для этой ОС ещё готовится — попробуй чуть позже"
                );
                self.update_status_msg = Some(msg.clone());
                self.show_toast(msg);
            }
            CoreNotification::UpdateUpToDate => {
                self.update_checking = false;
                self.update_status_msg = Some(format!(
                    "Установлена актуальная версия v{}",
                    updater::CURRENT_VERSION
                ));
                self.show_toast("У тебя последняя версия");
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
            CoreNotification::YtStatusUpdated { status, text } => {
                if let Some(started) = self.yt_check_started_at.take() {
                    if matches!(status, noctune_core::YtTransportStatus::Unavailable { .. }) {
                        self.yt_last_rtt_ms = None;
                    } else {
                        self.yt_last_rtt_ms = Some(started.elapsed().as_millis().min(99_999) as u32);
                    }
                } else if matches!(status, noctune_core::YtTransportStatus::Unavailable { .. }) {
                    self.yt_last_rtt_ms = None;
                }
                self.ui.yt_transport_status = status;
                self.ui.yt_transport_status_text = text.clone();
                if !text.is_empty() {
                    self.yt_status_text = text;
                } else {
                    self.yt_status_text = self.ui.yt_transport_status.ui_label();
                }
                self.yt_check_busy = false;
            }
            CoreNotification::YtVersionsLoaded { track_id, versions } => {
                if let Some(ref mut modal) = self.yt_versions_modal
                    && modal.track.id == track_id
                {
                    modal.loading = false;
                    modal.versions = versions;
                    modal.error = None;
                }
            }
            CoreNotification::YtVersionsFailed { track_id, error } => {
                if let Some(ref mut modal) = self.yt_versions_modal
                    && modal.track.id == track_id
                {
                    modal.loading = false;
                    modal.error = Some(error);
                }
            }
            CoreNotification::UnifiedSearchLoaded(unified) => {
                let cur_q = self.search_query.trim();
                let resp_q = unified.query.trim();
                if cur_q.is_empty()
                    || (!resp_q.is_empty() && resp_q.to_lowercase() != cur_q.to_lowercase())
                {
                    return;
                }
                let tracks: Vec<Track> = unified
                    .tracks
                    .iter()
                    .filter_map(|g| g.active_track().cloned())
                    .collect();
                self.prefetch_tracks(&tracks, 24);
                self.unified_search = Some(unified.clone());
                self.ui.unified_search = Some(unified);
                self.search_loading = false;
                self.search_loading_more = false;
                self.search_error = None;
            }
            CoreNotification::HybridPlaylistImported(pl) => {
                self.yt_import_busy = false;
                self.yt_import_error = None;
                self.yt_import_modal_open = false;
                self.yt_import_url_buf.clear();
                if self.active_field == ActiveField::YtPlaylistImport {
                    self.active_field = ActiveField::None;
                }
                let owner_uid = pl.owner_uid();
                let kind = pl.kind;
                self.ui
                    .playlists
                    .retain(|p| !(p.owner_uid() == owner_uid && p.kind == kind));
                self.ui.playlists.insert(0, pl.clone());
                let imported_cover = pl.cover_url(300).or_else(|| {
                    pl.tracks
                        .iter()
                        .filter_map(|e| e.track.as_ref())
                        .find_map(|t| t.cover_url(300))
                });
                self.playlist_detail = Some(pl);
                if let Some(ref u) = imported_cover {
                    self.request_cover(Some(u.clone()));
                    self.ensure_ambient_for_url(u, cx);
                }
                self.navigate(Page::Playlist { owner_uid, kind }, cx);
            }
            CoreNotification::HybridPlaylistImportFailed(err) => {
                self.yt_import_busy = false;
                self.yt_import_error = Some(err);
            }
            CoreNotification::ProviderModeChanged(mode) => {
                let was_auth = self.auth_required;
                self.ui.settings.set_provider_mode(mode);
                self.auth_provider_mode = mode;
                if mode.is_youtube_only() {
                    self.auth_required = false;
                    self.auth_busy = false;
                    self.cancel_auth_flows();
                    self.auth_error = None;
                }
                self.landing_loaded = false;
                self.landing_fetched_at = None;
                self.landing_error = None;
                self.landing_blocks.clear();
                self.rotor_catalog_loaded = false;
                self.rotor_stations.clear();
                self.rotor_dashboard.clear();
                self.rotor_last_wave = None;
                self.yt_wave_sections.clear();
                self.yt_wave_mixes.clear();
                self.yt_wave_hub_loaded = false;
                self.yt_wave_hub_loading = false;
                self.yt_wave_active_category = None;
                self.yt_wave_category_shelves.clear();
                self.yt_wave_category_loading = false;
                self.yt_wave_category_error = None;
                self.search_result = None;
                self.unified_search = None;
                self.ui.unified_search = None;
                self.search_error = None;
                self.core.state.write().unified_search = None;
                self.artist_detail = None;
                self.artist_fetched_at = None;
                self.album_detail = None;
                self.playlist_detail = None;
                self.ai_pl_result = None;
                self.ai_pl_saved_playlist = None;
                self.back_stack.clear();
                self.forward_stack.clear();

                let on_disabled_entity = match &self.page {
                    Page::Artist(id) | Page::Album(id) => {
                        let is_yt = id.starts_with(noctune_api::YT_ID_PREFIX);
                        (mode.is_youtube_only() && !is_yt) || (mode.is_yandex_only() && is_yt)
                    }
                    Page::Playlist { owner_uid, .. } => {
                        let is_yt = *owner_uid == 0;
                        (mode.is_youtube_only() && !is_yt) || (mode.is_yandex_only() && is_yt)
                    }
                    _ => false,
                };
                if (was_auth && mode.is_youtube_only()) || on_disabled_entity {
                    self.page = Page::Home;
                    self.activate_page(true, false, cx);
                } else if matches!(
                    self.page,
                    Page::Home
                        | Page::Wave
                        | Page::AiPlaylist
                        | Page::Artist(_)
                        | Page::Album(_)
                        | Page::Playlist { .. }
                ) {
                    self.activate_page(true, false, cx);
                }
                self.sync_pip_snapshot();
                cx.notify();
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

    fn activate_page(
        &mut self,
        force_reload: bool,
        preserve_tag_filter: bool,
        cx: &mut Context<Self>,
    ) {
        self.close_all_popovers();
        self.active_field = ActiveField::None;
        self.input_select_all = false;
        self.creating_playlist = false;
        self.new_playlist_name.clear();
        self.confirm_delete_playlist = None;
        self.confirm_delete_preset = None;
        self.confirm_exit_multivibe = None;
        self.confirm_delete_folder = None;
        self.confirm_reset_eq = false;
        self.confirm_clear_offline = false;
        self.confirm_import_backup = false;
        self.confirm_logout = false;
        self.confirm_yt_logout = false;
        self.fullscreen = false;
        self.track_sort = TrackSortMode::Default;
        self.track_sort_asc = true;
        self.playlist_filter.clear();
        self.offline_filter.clear();
        if !preserve_tag_filter {
            self.track_tag_filter = None;
        }
        if !self.settings_open {
            self.cache_scan = None;
            self.settings_overlay = None;
        }
        let c = self.core.clone();
        match self.page.clone() {
            Page::Artist(id) => {
                let same = self
                    .artist_detail
                    .as_ref()
                    .is_some_and(|a| a.artist.id == id);
                let fresh = same
                    && !force_reload
                    && self
                        .artist_fetched_at
                        .is_some_and(|t| t.elapsed() < ARTIST_TTL);
                if fresh {
                    self.detail_loading = false;
                    self.artist_refreshing = false;
                    self.detail_error = None;
                    if let Some(u) = self
                        .artist_detail
                        .as_ref()
                        .and_then(|a| a.artist.cover_url(300))
                    {
                        self.ensure_ambient_for_url(&u, cx);
                    }
                } else if same {
                    self.detail_loading = false;
                    self.detail_error = None;
                    if let Some(u) = self
                        .artist_detail
                        .as_ref()
                        .and_then(|a| a.artist.cover_url(300))
                    {
                        self.ensure_ambient_for_url(&u, cx);
                    }
                    if !self.artist_refreshing {
                        self.artist_refreshing = true;
                        self.rt.spawn(async move { c.load_artist(id).await });
                    }
                } else {
                    self.detail_loading = true;
                    self.artist_refreshing = false;
                    self.artist_albums_loading = false;
                    self.artist_popular_albums.clear();
                    self.artist_popular_pager = None;
                    self.artist_popular_loaded = false;
                    self.artist_popular_loading = false;
                    self.artist_album_sort = ArtistAlbumSort::Newest;
                    self.artist_album_filter = ReleaseFilter::All;
                    self.detail_error = None;
                    self.artist_detail = None;
                    self.artist_fetched_at = None;
                    self.rt.spawn(async move { c.load_artist(id).await });
                }
            }
            Page::Album(id) => {
                let already = !force_reload
                    && self.album_detail.as_ref().is_some_and(|a| a.id == id);
                if already {
                    self.detail_loading = false;
                    self.detail_error = None;
                    if let Some(u) = self.album_detail.as_ref().and_then(|a| a.cover_url(300)) {
                        self.ensure_ambient_for_url(&u, cx);
                    }
                } else {
                    self.detail_loading = true;
                    self.detail_error = None;
                    self.album_detail = None;
                    self.rt.spawn(async move { c.load_album(id).await });
                }
            }
            Page::Playlist { owner_uid, kind } => {
                let already = !force_reload
                    && self
                        .playlist_detail
                        .as_ref()
                        .is_some_and(|p| p.owner_uid() == owner_uid && p.kind == kind);
                if already {
                    self.detail_loading = false;
                    self.detail_error = None;
                    if let Some(u) = self.playlist_detail.as_ref().and_then(|p| {
                        p.cover_url(300).or_else(|| {
                            p.tracks
                                .iter()
                                .filter_map(|e| e.track.as_ref())
                                .find_map(|t| t.cover_url(300))
                        })
                    }) {
                        self.ensure_ambient_for_url(&u, cx);
                    }
                } else {
                    self.detail_loading = true;
                    self.detail_error = None;
                    self.playlist_detail = None;
                    self.rt
                        .spawn(async move { c.load_playlist(owner_uid, kind).await });
                }
            }
            Page::Home => {
                if self.tree_visible && !self.holiday_tree_loaded && !self.auth_required {
                    self.core
                        .load_holiday_tree_artists(crate::holiday_tree::MAX_ORNAMENTS);
                }
                let stale = self
                    .landing_fetched_at
                    .is_none_or(|t| t.elapsed() >= LANDING_TTL);
                if !self.landing_refreshing
                    && (force_reload || !self.landing_loaded || self.landing_error.is_some() || stale)
                {
                    self.landing_error = None;
                    self.landing_refreshing = true;
                    self.rt.spawn(async move { c.load_landing().await });
                }
            }
            Page::Wave | Page::AiPlaylist => {
                if self.is_youtube_only() {
                    if !self.yt_wave_hub_loading && (force_reload || !self.yt_wave_hub_loaded) {
                        self.yt_wave_hub_loading = true;
                        self.rt.spawn(async move { c.load_yt_wave_hub().await });
                    }
                } else {
                    if self.wave_settings.is_none() {
                        let c1 = c.clone();
                        self.rt.spawn(async move { c1.load_wave_settings().await });
                    }
                    if !self.rotor_catalog_loaded {
                        self.rt.spawn(async move { c.load_rotor_catalog().await });
                    }
                }
            }
            Page::Settings => {
                if self.cache_scan.is_none() {
                    self.scan_cache_usage(cx);
                }
            }
            Page::Collection(
                CollectionTab::Albums | CollectionTab::Artists | CollectionTab::History,
            ) => {
                // Covers load lazily on demand via `cover_img()` when rendered.
            }
            Page::Stats => {
                if force_reload || self.stats_report.is_none() {
                    self.stats_loading = true;
                    self.core.load_listening_stats(self.stats_days);
                }
            }
            Page::Modules => {
                if let Some(exp) = self.expanded_module {
                    let needed_tab = match exp {
                        "speed_pitch" | "ab_loop" | "sleep_timer" | "uncensor" => ModulesTab::Audio,
                        "power_bar" | "visualizer" | "pip_lyrics" | "lyrics_plus" | "cat_jam" => {
                            ModulesTab::Visual
                        }
                        "listening_stats" | "tagify" | "queue_time" | "dj_info_credits"
                        | "playlist_tools" | "bookmarks" | "trashbin" => ModulesTab::Library,
                        "jam" | "dynamic_lights" | "backup" => ModulesTab::Sync,
                        _ => ModulesTab::All,
                    };
                    if self.modules_tab != ModulesTab::All && self.modules_tab != needed_tab {
                        self.modules_tab = needed_tab;
                    }
                }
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
            Page::Profile => {
                if let Some(u) = self.active_profile_avatar_url() {
                    self.ensure_ambient_for_url(&u, cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn snapshot_history_entry(&self) -> HistoryEntry {
        HistoryEntry {
            page: self.page.clone(),
            scroll_y: f32::from(self.center_scroll.offset().y),
            search_tab: self.search_tab,
            track_tag_filter: self.track_tag_filter.clone(),
        }
    }

    pub(super) fn reload_current_page(&mut self, cx: &mut Context<Self>) {
        self.activate_page(true, true, cx);
    }

    pub(super) fn open_settings(
        &mut self,
        overlay: Option<SettingsOverlay>,
        cx: &mut Context<Self>,
    ) {
        self.close_all_popovers();
        self.fullscreen = false;
        self.settings_open = true;
        self.settings_overlay = overlay;
        self.settings_scroll.reset();
        self.settings_overlay_scroll.reset();
        if self.cache_scan.is_none() {
            self.scan_cache_usage(cx);
        }
        self.sync_connect_inputs_from_snapshot();
        let sync_cfg = self.core.cloud_sync_config();
        if !matches!(
            self.active_field,
            ActiveField::SyncWebDavUrl
                | ActiveField::SyncWebDavUser
                | ActiveField::SyncWebDavPass
                | ActiveField::SyncWebDavDir
                | ActiveField::SyncNostrKey
        ) {
            self.sync_backend = sync_cfg.backend;
            self.sync_auto = sync_cfg.auto_sync;
            self.sync_profile = sync_cfg.sync_profile;
            self.sync_yt_auth = sync_cfg.sync_yt_auth;
            self.sync_webdav_url = sync_cfg.webdav_url;
            self.sync_webdav_user = sync_cfg.webdav_username;
            self.sync_webdav_pass = sync_cfg.webdav_password;
            self.sync_webdav_dir = sync_cfg.webdav_remote_dir;
            self.sync_nostr_key = sync_cfg.nostr_sync_key;
        }
        cx.notify();
    }

    pub(super) fn close_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_open = false;
        self.settings_overlay = None;
        self.settings_search.clear();
        self.cache_scan = None;
        self.confirm_clear_offline = false;
        self.confirm_logout = false;
        self.confirm_yt_logout = false;
        if matches!(
            self.active_field,
            ActiveField::SettingsSearch
                | ActiveField::YtProxyUrl
                | ActiveField::YtGatewayPort
                | ActiveField::YtCookieImport
                | ActiveField::ConnectDeviceName
                | ActiveField::ConnectRelayUrl
                | ActiveField::ConnectSpakeCode
                | ActiveField::ConnectPairUri
                | ActiveField::SyncWebDavUrl
                | ActiveField::SyncWebDavUser
                | ActiveField::SyncWebDavPass
                | ActiveField::SyncWebDavDir
                | ActiveField::SyncNostrKey
        ) {
            self.active_field = ActiveField::None;
        }
        cx.notify();
    }

    pub(super) fn navigate(&mut self, target: Page, cx: &mut Context<Self>) {
        if target == Page::Settings {
            self.open_settings(None, cx);
            return;
        }
        if self.settings_open {
            self.settings_open = false;
            self.settings_overlay = None;
            self.settings_search.clear();
            self.cache_scan = None;
        }
        let changed = self.page != target;
        if changed {
            let entry = self.snapshot_history_entry();
            self.back_stack.push(entry);
            if self.back_stack.len() > 30 {
                self.back_stack.remove(0);
            }
            self.forward_stack.clear();
            self.page = target;
            self.page_anim = 0.0;
            self.center_scroll.reset();
            self.activate_page(false, false, cx);
        } else {
            // Re-clicking active nav item smoothly glides back to top without losing filters/state.
            self.close_all_popovers();
            self.fullscreen = false;
            self.center_scroll.scroll_to_smooth(0.0);
            cx.notify();
        }
    }

    pub(super) fn go_back(&mut self, cx: &mut Context<Self>) {
        if self.settings_open {
            self.close_settings(cx);
            return;
        }
        if let Some(prev) = self.back_stack.pop() {
            let cur = self.snapshot_history_entry();
            self.forward_stack.push(cur);
            self.page = prev.page;
            self.search_tab = prev.search_tab;
            self.track_tag_filter = prev.track_tag_filter;
            self.page_anim = 0.0;
            self.center_scroll.set_y(prev.scroll_y);
            self.activate_page(false, true, cx);
        }
    }

    pub(super) fn go_forward(&mut self, cx: &mut Context<Self>) {
        if self.settings_open {
            self.settings_open = false;
            self.settings_overlay = None;
            self.cache_scan = None;
        }
        if let Some(next) = self.forward_stack.pop() {
            let cur = self.snapshot_history_entry();
            self.back_stack.push(cur);
            self.page = next.page;
            self.search_tab = next.search_tab;
            self.track_tag_filter = next.track_tag_filter;
            self.page_anim = 0.0;
            self.center_scroll.set_y(next.scroll_y);
            self.activate_page(false, true, cx);
        }
    }

    pub(crate) fn active_unified_search(&self) -> Option<&noctune_core::UnifiedSearchResponse> {
        let mode = self.provider_mode();
        if mode.is_yandex_only() || !self.ui.settings.yt_music.enabled {
            return None;
        }
        if !mode.is_youtube_only() && !self.ui.settings.yt_music.unified_search {
            return None;
        }
        if !matches!(self.search_tab, SearchTab::All | SearchTab::Tracks) {
            return None;
        }
        self.unified_search.as_ref().filter(|u| !u.query.is_empty())
    }

    pub(crate) fn open_yt_versions(&mut self, track: Track, cx: &mut Context<Self>) {
        self.close_all_popovers();
        self.yt_versions_modal = Some(YtVersionsModalState {
            track: track.clone(),
            loading: true,
            versions: Vec::new(),
            error: None,
        });
        let c = self.core.clone();
        self.rt.spawn(async move {
            c.load_yt_versions(track).await;
        });
        cx.notify();
    }

    pub(crate) fn close_yt_versions(&mut self, cx: &mut Context<Self>) {
        self.yt_versions_modal = None;
        cx.notify();
    }

    pub(crate) fn play_yt_version(
        &mut self,
        yt_track: noctune_core::YtTrack,
        cx: &mut Context<Self>,
    ) {
        let c = self.core.clone();
        self.rt.spawn(async move {
            c.play_yt_version(yt_track).await;
        });
        self.yt_versions_modal = None;
        cx.notify();
    }

    pub(crate) fn queue_yt_version(
        &mut self,
        yt_track: noctune_core::YtTrack,
        next: bool,
        cx: &mut Context<Self>,
    ) {
        let c = self.core.clone();
        self.rt.spawn(async move {
            c.queue_yt_version(yt_track, next).await;
        });
        cx.notify();
    }

    pub(crate) fn pin_yt_version(
        &mut self,
        ym_track_id: String,
        yt_track: noctune_core::YtTrack,
        cx: &mut Context<Self>,
    ) {
        let c = self.core.clone();
        self.rt.spawn(async move {
            c.pin_yt_version(ym_track_id, yt_track).await;
        });
        cx.notify();
    }

    pub(crate) fn unpin_yt_version(&mut self, ym_track_id: String, cx: &mut Context<Self>) {
        let c = self.core.clone();
        self.rt.spawn(async move {
            c.unpin_yt_version(&ym_track_id).await;
        });
        cx.notify();
    }

    pub(crate) fn switch_unified_source(&mut self, canonical_key: &str, cx: &mut Context<Self>) {
        if self.core.switch_unified_search_source(canonical_key).is_some() {
            let snap = self.core.state.read().unified_search.clone();
            self.unified_search = snap.clone();
            self.ui.unified_search = snap;
            cx.notify();
        }
    }

    pub(crate) fn open_yt_playlist_import(&mut self, cx: &mut Context<Self>) {
        self.close_all_popovers();
        self.yt_import_modal_open = true;
        self.yt_import_busy = false;
        self.yt_import_error = None;
        self.active_field = ActiveField::YtPlaylistImport;
        self.input_select_all = !self.yt_import_url_buf.is_empty();
        cx.notify();
    }

    pub(crate) fn close_yt_playlist_import(&mut self, cx: &mut Context<Self>) {
        self.yt_import_modal_open = false;
        self.yt_import_busy = false;
        self.yt_import_error = None;
        if self.active_field == ActiveField::YtPlaylistImport {
            self.active_field = ActiveField::None;
        }
        cx.notify();
    }

    pub(crate) fn submit_yt_playlist_import(&mut self, url: String, cx: &mut Context<Self>) {
        let trimmed = url.trim().to_string();
        if trimmed.is_empty() {
            self.yt_import_error = Some("Укажи ссылку или ID плейлиста YouTube Music".to_string());
            cx.notify();
            return;
        }
        self.yt_import_url_buf = trimmed.clone();
        self.yt_import_busy = true;
        self.yt_import_error = None;
        if self.active_field == ActiveField::YtPlaylistImport {
            self.active_field = ActiveField::None;
        }
        let c = self.core.clone();
        self.rt.spawn(async move {
            c.import_yt_playlist(trimmed).await;
        });
        cx.notify();
    }

    pub(crate) fn check_yt_connectivity(&mut self, cx: &mut Context<Self>) {
        if self.yt_check_busy {
            return;
        }
        self.yt_check_busy = true;
        self.yt_check_started_at = Some(Instant::now());
        self.yt_status_text = "YT: проверка соединения...".to_string();
        let c = self.core.clone();
        self.rt.spawn(async move {
            let _ = c.check_yt_connectivity().await;
        });
        cx.notify();
    }

    pub(crate) fn save_yt_proxy(&mut self, raw: String, cx: &mut Context<Self>) {
        let trimmed = raw.trim().to_string();
        self.yt_proxy_buf = trimmed.clone();
        self.core.set_yt_proxy(trimmed);
        if self.active_field == ActiveField::YtProxyUrl {
            self.active_field = ActiveField::None;
        }
        cx.notify();
    }

    pub(crate) fn save_yt_gateway_port(&mut self, raw: String, cx: &mut Context<Self>) {
        let trimmed = raw.trim();
        let Ok(port) = trimmed.parse::<u16>() else {
            self.show_toast("Порт LAN-шлюза должен быть числом от 1024 до 65535");
            return;
        };
        if port < 1024 {
            self.show_toast("Порт LAN-шлюза должен быть не ниже 1024");
            return;
        }
        self.yt_gateway_port_buf = port.to_string();
        let host_enabled = self.ui.settings.yt_music.lan_gateway_host_enabled;
        self.core.set_yt_lan_gateway_host(host_enabled, port);
        if self.active_field == ActiveField::YtGatewayPort {
            self.active_field = ActiveField::None;
        }
        self.show_toast(format!("Порт LAN-шлюза сохранён: {port}"));
        cx.notify();
    }

    pub(crate) fn yt_login_from_browser(
        &mut self,
        browser: Option<noctune_core::BrowserKind>,
        cx: &mut Context<Self>,
    ) {
        if self.yt_auth_busy {
            return;
        }
        let target_label = browser.map_or("браузерах", |b| b.label());
        self.yt_auth_busy = true;
        self.yt_auth_error = None;
        self.yt_auth_status_msg = Some(format!(
            "Ищу активную сессию YouTube в {target_label} и проверяю аккаунт…"
        ));
        let core = self.core.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.rt.spawn(async move {
            let res = core.yt_login_from_browser(browser).await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.await {
                let _ = this.update(cx, |this, cx| {
                    this.yt_auth_busy = false;
                    this.ui.settings.yt_music = this.core.state.read().settings.yt_music.clone();
                    match res {
                        Ok(info) => {
                            this.yt_auth_error = None;
                            this.yt_auth_status_msg = Some(format!("Подключён: {}", info.name));
                            this.yt_auth_show_manual = false;
                            this.yt_cookie_buf.clear();
                            this.request_cover(this.active_profile_avatar_url());
                            if this.auth_required && this.auth_provider_mode.is_youtube_only() {
                                this.set_provider_mode(
                                    noctune_core::MusicProviderMode::YoutubeOnly,
                                    cx,
                                );
                            }
                        }
                        Err(err) => {
                            this.yt_auth_status_msg = None;
                            this.yt_auth_error = Some(err);
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn yt_verify_account(&mut self, cx: &mut Context<Self>) {
        if self.yt_auth_busy {
            return;
        }
        self.yt_auth_busy = true;
        self.yt_auth_error = None;
        self.yt_auth_status_msg = Some("Проверяю сессию YouTube Music…".to_string());
        let core = self.core.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.rt.spawn(async move {
            let res = core.yt_verify_account().await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.await {
                let _ = this.update(cx, |this, cx| {
                    this.yt_auth_busy = false;
                    this.ui.settings.yt_music = this.core.state.read().settings.yt_music.clone();
                    match res {
                        Ok(info) => {
                            this.yt_auth_error = None;
                            this.yt_auth_status_msg =
                                Some(format!("Сессия активна: {}", info.name));
                        }
                        Err(err) => {
                            this.yt_auth_status_msg = None;
                            this.yt_auth_error = Some(err);
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn yt_import_personal_library(&mut self, cx: &mut Context<Self>) {
        if self.yt_library_sync_busy {
            return;
        }
        self.yt_library_sync_busy = true;
        self.yt_auth_error = None;
        self.yt_auth_status_msg =
            Some("Загружаю «Мне нравится» и личные плейлисты YouTube Music…".to_string());
        let core = self.core.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.rt.spawn(async move {
            let res = core.yt_import_personal_library().await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.await {
                let _ = this.update(cx, |this, cx| {
                    this.yt_library_sync_busy = false;
                    match res {
                        Ok(cnt) => {
                            this.yt_auth_error = None;
                            this.yt_auth_status_msg = Some(format!(
                                "Импортировано {cnt} плейлист(ов) в Коллекцию"
                            ));
                        }
                        Err(err) => {
                            this.yt_auth_status_msg = None;
                            this.yt_auth_error = Some(err);
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn save_yt_cookies(&mut self, raw: String, cx: &mut Context<Self>) {
        let trimmed = raw.trim().to_string();
        if trimmed.is_empty() {
            self.clear_yt_cookies(cx);
            return;
        }
        if self.yt_auth_busy {
            return;
        }
        self.yt_auth_busy = true;
        self.yt_auth_error = None;
        self.yt_auth_status_msg = Some("Проверяю данные входа YouTube Music…".to_string());
        if self.active_field == ActiveField::YtCookieImport {
            self.active_field = ActiveField::None;
        }
        let core = self.core.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.rt.spawn(async move {
            let res = core.yt_login_with_input(trimmed).await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.await {
                let _ = this.update(cx, |this, cx| {
                    this.yt_auth_busy = false;
                    this.ui.settings.yt_music = this.core.state.read().settings.yt_music.clone();
                    match res {
                        Ok(info) => {
                            this.yt_auth_error = None;
                            this.yt_auth_status_msg = Some(format!("Подключён: {}", info.name));
                            this.yt_auth_show_manual = false;
                            this.yt_cookie_buf.clear();
                            this.request_cover(this.active_profile_avatar_url());
                            if this.auth_required && this.auth_provider_mode.is_youtube_only() {
                                this.set_provider_mode(
                                    noctune_core::MusicProviderMode::YoutubeOnly,
                                    cx,
                                );
                            }
                        }
                        Err(err) => {
                            this.yt_auth_status_msg = None;
                            this.yt_auth_error = Some(err);
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn clear_yt_cookies(&mut self, cx: &mut Context<Self>) {
        self.confirm_yt_logout = false;
        self.yt_cookie_buf.clear();
        self.yt_auth_busy = false;
        self.yt_auth_error = None;
        self.yt_auth_status_msg = None;
        self.yt_auth_show_qr = false;
        self.core.clear_yt_cookies();
        self.ui.settings.yt_music = self.core.state.read().settings.yt_music.clone();
        let sync_cfg = self.core.cloud_sync_config();
        if sync_cfg.is_configured() && sync_cfg.auto_sync && sync_cfg.sync_yt_auth {
            let c = self.core.clone();
            self.rt.spawn(async move {
                c.run_cloud_sync(true).await;
            });
        }
        if self.active_field == ActiveField::YtCookieImport {
            self.active_field = ActiveField::None;
        }
        cx.notify();
    }

    pub(super) fn submit_search(&mut self, cx: &mut Context<Self>) {
        self.active_field = ActiveField::None;
        self.input_select_all = false;
        self.fullscreen = false;
        let q = self.search_query.trim().to_string();
        if q.is_empty() {
            self.search_result = None;
            self.unified_search = None;
            self.search_error = None;
            self.search_loading = false;
            cx.notify();
            return;
        }
        if self.page != Page::Search {
            self.navigate(Page::Search, cx);
        }
        self.search_loading = true;
        self.search_loading_more = false;
        self.search_page = 0;
        self.search_exhausted = false;
        self.search_error = None;
        self.unified_search = None;
        let kind = self.search_tab.api_type().to_string();
        let c = self.core.clone();
        self.rt.spawn(async move { c.search_page(q, kind, 0).await });
        cx.notify();
    }

    pub(super) fn load_more_search(&mut self, cx: &mut Context<Self>) {
        if self.search_loading || self.search_loading_more || self.search_exhausted {
            return;
        }
        let q = self.search_query.trim().to_string();
        if q.is_empty() {
            return;
        }
        let next_page = self.search_page + 1;
        let kind = self.search_tab.api_type().to_string();
        self.search_loading_more = true;
        let c = self.core.clone();
        self.rt
            .spawn(async move { c.search_page(q, kind, next_page).await });
        cx.notify();
    }

    pub(super) fn set_artist_album_sort(
        &mut self,
        sort: ArtistAlbumSort,
        cx: &mut Context<Self>,
    ) {
        self.artist_album_sort = sort;
        if sort == ArtistAlbumSort::Popular
            && !self.artist_popular_loaded
            && !self.artist_popular_loading
            && let Some(ref info) = self.artist_detail
            && info.albums_pager.as_ref().is_some_and(|p| p.has_more())
        {
            let artist_id = info.artist.id.clone();
            self.artist_popular_loading = true;
            let c = self.core.clone();
            self.rt.spawn(async move {
                c.load_artist_albums_page(artist_id, 0, "rating".to_string())
                    .await;
            });
        }
        cx.notify();
    }

    pub(super) fn load_more_artist_albums(&mut self, cx: &mut Context<Self>) {
        let Some(ref info) = self.artist_detail else {
            return;
        };
        let use_rating =
            self.artist_album_sort == ArtistAlbumSort::Popular && self.artist_popular_loaded;
        let (loading, pager_opt, sort_by) = if use_rating {
            (
                self.artist_popular_loading,
                self.artist_popular_pager.as_ref(),
                "rating",
            )
        } else {
            (
                self.artist_albums_loading,
                info.albums_pager.as_ref(),
                "year",
            )
        };
        if loading {
            return;
        }
        let Some(pager) = pager_opt else {
            return;
        };
        if !pager.has_more() {
            return;
        }
        let artist_id = info.artist.id.clone();
        let next_page = pager.page + 1;
        if use_rating {
            self.artist_popular_loading = true;
        } else {
            self.artist_albums_loading = true;
        }
        let c = self.core.clone();
        let sort_by = sort_by.to_string();
        self.rt.spawn(async move {
            c.load_artist_albums_page(artist_id, next_page, sort_by)
                .await;
        });
        cx.notify();
    }

    /// Submit a fresh query from the topbar Search box (resets `search_tab` to `All` so an
    /// earlier `Stats → Artist` jump never silently narrows subsequent searches).
    pub(super) fn submit_search_from_topbar(&mut self, cx: &mut Context<Self>) {
        self.search_tab = SearchTab::All;
        self.submit_search(cx);
    }

    pub(super) fn perform_toast_undo(&mut self, cx: &mut Context<Self>) {
        let Some(action) = self.toast_undo.take() else {
            return;
        };
        self.toast_text = None;
        self.toast_ttl_secs = 0.0;
        match action {
            ToastUndoAction::Dislike { track, was_liked } => {
                let c = self.core.clone();
                self.rt
                    .spawn(async move { c.undo_dislike_track(track, was_liked).await });
            }
            ToastUndoAction::Unlike { track } => {
                let c = self.core.clone();
                self.rt.spawn(async move { c.toggle_like_track(track).await });
                self.show_toast("Трек возвращён в любимые");
            }
            ToastUndoAction::ClearQueue { upcoming } => {
                self.core.restore_upcoming_queue(upcoming);
                self.show_toast("Очередь восстановлена");
            }
            ToastUndoAction::RemoveQueueTrack { track } => {
                self.core.restore_upcoming_queue(vec![track]);
                self.show_toast("Трек возвращён в очередь");
            }
            ToastUndoAction::AiPlaylistRemove { track, index } => {
                if let Some(ref mut gen_pl) = self.ai_pl_result {
                    let pos = index.min(gen_pl.tracks.len());
                    gen_pl.tracks.insert(pos, track);
                    self.ai_pl_saved_playlist = None;
                    self.show_toast("Трек возвращён в подборку");
                }
            }
        }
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
        self.connect_popover = None;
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
                // If renaming an owned YM or editable local/hybrid playlist, rename directly (clearing any old local alias).
                let my_uid = self.ui.account.as_ref().map(|a| a.account.uid);
                let own_pl_kind = key
                    .strip_prefix("pl:")
                    .and_then(|rest| rest.split_once(':'))
                    .and_then(|(u, k)| {
                        let uid: u64 = u.parse().ok()?;
                        let kind: u64 = k.parse().ok()?;
                        (Some(uid) == my_uid || self.is_editable_local_playlist(uid, kind))
                            .then_some(kind)
                    });
                if let Some(kind) = own_pl_kind {
                    if !value.is_empty() && value != original_title {
                        let c = self.core.clone();
                        self.rt.spawn(async move { c.rename_playlist(kind, value).await });
                    }
                } else if value.is_empty() || value == original_title {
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
                    s.save_wave_preset_full(noctune_cache::WavePresetDraft {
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
        snap.lyrics_loading = self.ui.current_track.is_some()
            && self.lyrics.is_none()
            && self.lyrics_error.is_none();
        snap.lyrics_error = self.lyrics_error.clone();
        snap.can_translate = self.ui.settings.modules.lyrics_plus && !self.is_youtube_only();
        snap.translate_enabled = self.lyrics_translate_enabled;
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
        if tid.starts_with("generative:") || tid.starts_with(noctune_api::YT_ID_PREFIX) {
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
            self.lyrics_translating = false;
            self.lyrics_layouts = Default::default();
            if self.pip_window.is_some() {
                self.sync_pip_snapshot();
            }
            cx.notify();
            return;
        }
        self.lyrics_translate_enabled = true;
        self.lyrics_layouts = Default::default();
        let Some(ref lyr) = self.lyrics else {
            self.ensure_lyrics_for_current();
            cx.notify();
            return;
        };
        if self.lyrics_translations_track_id.as_deref() == Some(lyr.track_id.as_str())
            && self.lyrics_translations.len() == lyr.lines.len()
        {
            if self.pip_window.is_some() {
                self.sync_pip_snapshot();
            }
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
        self.active_wave_preset_id = None;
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

    /// Unified launcher for saved `WavePreset`s across Home, Wave, and MobileHub: preserves
    /// warmed-up `session_id`, `saved_feedbacks`, `incognito`, and `ai_content_reduced`, AND
    /// keeps active UI metadata + active highlight in sync everywhere.
    pub(super) fn launch_wave_preset(
        &mut self,
        preset: noctune_cache::WavePreset,
        cx: &mut Context<Self>,
    ) {
        self.close_all_popovers();
        self.active_wave_preset_id = Some(preset.id.clone());
        self.active_wave_seeds = preset.seeds.clone();
        self.active_wave_title = preset.name.clone();
        self.active_wave_subtitle = if preset.subtitle.is_empty() {
            self.describe_wave_seeds(&preset.seeds)
        } else {
            preset.subtitle.clone()
        };
        self.active_wave_cover = preset.cover_url.clone();
        self.show_toast(format!("Запускаю пресет «{}»...", preset.name));
        let c = self.core.clone();
        self.rt.spawn(async move { c.start_wave_preset(preset).await });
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
            let wave_title = self.wave_label().to_string();
            self.start_wave_full(
                vec!["user:onyourwave".into()],
                wave_title,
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
                            t.display_title().to_lowercase().contains(&q)
                                || t.artist_names().to_lowercase().contains(&q)
                                || t.album_title().to_lowercase().contains(&q)
                                || self
                                    .ui
                                    .track_tags
                                    .get(&t.id)
                                    .is_some_and(|tags| {
                                        tags.iter().any(|tg| tg.to_lowercase().contains(&q))
                                    })
                        })
                        .cloned()
                        .collect()
                }
            }
            TrackSource::History => self.ui.history_tracks.clone(),
            TrackSource::Offline => {
                let q = self.offline_filter.trim().to_lowercase();
                self.ui
                    .offline_tracks
                    .iter()
                    .map(|(t, _)| t)
                    .filter(|t| {
                        q.is_empty()
                            || t.display_title().to_lowercase().contains(&q)
                            || t.artist_names().to_lowercase().contains(&q)
                            || t.album_title().to_lowercase().contains(&q)
                    })
                    .cloned()
                    .collect()
            }
            TrackSource::Search => {
                if let Some(unified) = self.active_unified_search() {
                    unified
                        .tracks
                        .iter()
                        .filter_map(|g| g.active_track().cloned())
                        .collect()
                } else {
                    self.search_result
                        .as_ref()
                        .and_then(|sr| sr.tracks.as_ref())
                        .map(|tb| tb.results.clone())
                        .unwrap_or_default()
                }
            }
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
            TrackSource::Playlist => {
                let q = self.playlist_filter.trim().to_lowercase();
                self.playlist_detail
                    .as_ref()
                    .map(|p| {
                        p.tracks
                            .iter()
                            .filter_map(|e| e.track.as_ref())
                            .filter(|t| {
                                q.is_empty()
                                    || t.display_title().to_lowercase().contains(&q)
                                    || t.artist_names().to_lowercase().contains(&q)
                                    || t.album_title().to_lowercase().contains(&q)
                                    || self.ui.track_tags.get(&t.id).is_some_and(|tags| {
                                        tags.iter().any(|tg| tg.to_lowercase().contains(&q))
                                    })
                            })
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default()
            }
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
        let base = self.tracks_for_source(source);
        let tracks: Vec<Track> = if self.has_active_track_view_transform()
            && matches!(source, TrackSource::LikedFiltered | TrackSource::Playlist)
        {
            self.apply_track_sort_and_tag_filter(&base)
                .into_iter()
                .map(|(_, t)| t)
                .collect()
        } else {
            base
        };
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
        let base = self.tracks_for_source(source);
        let tracks: Vec<Track> = if self.has_active_track_view_transform()
            && matches!(source, TrackSource::LikedFiltered | TrackSource::Playlist)
        {
            self.apply_track_sort_and_tag_filter(&base)
                .into_iter()
                .map(|(_, t)| t)
                .collect()
        } else {
            base
        };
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

    pub(super) fn play_shuffled(&mut self, tracks: Vec<Track>, cx: &mut Context<Self>) {
        if tracks.is_empty() {
            return;
        }
        let c = self.core.clone();
        self.rt
            .spawn(async move { c.play_queue_shuffled(tracks).await });
        cx.notify();
    }

    pub(super) fn submit_token(&mut self, cx: &mut Context<Self>) {
        if self.auth_busy {
            return;
        }
        if let Some(tok) = parse_token_input(&self.token_input) {
            self.cancel_auth_flows();
            self.auth_busy = true;
            self.auth_error = None;
            let epoch = self.auth_epoch;
            let c = self.core.clone();
            let rx = self.rt.spawn(async move { c.login_with_token(tok).await });
            cx.spawn(async move |this, cx| {
                if let Ok(Err(e)) = rx.await {
                    let _ = this.update(cx, |this, cx| {
                        if this.auth_epoch == epoch {
                            this.auth_busy = false;
                            this.auth_error = Some(e.to_string());
                            cx.notify();
                        }
                    });
                }
            })
            .detach();
        } else {
            self.auth_error = Some("Вставь токен y0_... или URL после редиректа".into());
        }
        cx.notify();
    }

    pub(super) fn handle_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.ui.settings.modules.debug_hud
            && ev.keystroke.key.eq_ignore_ascii_case("f8")
            && !ev.keystroke.modifiers.control
            && !ev.keystroke.modifiers.alt
            && !ev.keystroke.modifiers.platform
            && !ev.keystroke.modifiers.shift
        {
            if !ev.is_held {
                self.toggle_debug_hud(window, cx);
            }
            cx.stop_propagation();
            return;
        }
        let ks = &ev.keystroke;
        let key_lower = ks.key.to_lowercase();
        let key = key_lower.as_str();
        let cmd = ks.modifiers.control || ks.modifiers.platform;

        match classify_cat_rage_key(
            self.garland.cat_rage(),
            key,
            ks.modifiers.control,
            ks.modifiers.platform,
            ks.modifiers.alt,
        ) {
            RageKeyAction::PassThrough => {}
            RageKeyAction::Quit => {
                self.core.save_session_now();
                cx.quit();
                return;
            }
            RageKeyAction::Appease => {
                self.garland.appease_cat();
                self.show_toast("Кот принял рыбку и починил интерфейс");
                cx.notify();
                return;
            }
            RageKeyAction::Block => return,
        }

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
        if cmd
            && !ks.modifiers.alt
            && (key == "k" || key == "л")
            && self.ui.settings.modules.power_bar
            && !self.auth_required
        {
            self.power_bar_open = !self.power_bar_open;
            if self.power_bar_open {
                self.power_bar_query.clear();
                self.power_bar_selected = 0;
                self.power_bar_scroll.scroll_to_item(0);
                self.close_all_popovers();
                self.input_modal = None;
                self.playlist_picker_track = None;
                self.active_field = ActiveField::PowerBar;
                self.input_select_all = false;
            } else if self.active_field == ActiveField::PowerBar {
                self.active_field = ActiveField::None;
                self.input_select_all = false;
            }
            cx.notify();
            return;
        }
        // Ctrl+F -> focus search bar (in Settings without open overlay, focuses SettingsSearch!)
        if cmd && !ks.modifiers.alt && (key == "f" || key == "а") && !self.auth_required {
            self.power_bar_open = false;
            self.power_bar_query.clear();
            self.input_modal = None;
            self.playlist_picker_track = None;
            self.close_all_popovers();
            self.fullscreen = false;
            if self.settings_open && self.settings_overlay.is_none() {
                self.active_field = ActiveField::SettingsSearch;
                self.input_select_all = !self.settings_search.is_empty();
            } else {
                self.active_field = ActiveField::Search;
                self.input_select_all = !self.search_query.is_empty();
            }
            cx.notify();
            return;
        }
        // UI Scaling hotkeys: Ctrl + / Ctrl - / Ctrl 0
        if cmd && !ks.modifiers.alt {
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
        // Alt+Left / Alt+Right and macOS Cmd+[ / Cmd+] browser-style history navigation
        let can_nav_keys = !self.auth_required
            && !self.settings_open
            && self.active_field == ActiveField::None
            && self.input_modal.is_none()
            && self.playlist_picker_track.is_none();
        if can_nav_keys {
            let nav_back = (ks.modifiers.alt && !cmd && key == "left")
                || (cmd && !ks.modifiers.alt && (key == "[" || key == "х"));
            let nav_forward = (ks.modifiers.alt && !cmd && key == "right")
                || (cmd && !ks.modifiers.alt && (key == "]" || key == "ъ"));
            if nav_back {
                self.go_back(cx);
                return;
            }
            if nav_forward {
                self.go_forward(cx);
                return;
            }
        }
        // Layered Escape: dismiss topmost surface only, never nuke Fullscreen from behind a modal.
        if key == "escape" {
            self.input_select_all = false;
            if self.news.open {
                self.close_news();
            } else if self.power_bar_open {
                self.close_power_bar();
            } else if self.yt_versions_modal.is_some() {
                self.yt_versions_modal = None;
            } else if self.yt_import_modal_open {
                self.yt_import_modal_open = false;
                self.yt_import_busy = false;
                self.yt_import_error = None;
                if self.active_field == ActiveField::YtPlaylistImport {
                    self.active_field = ActiveField::None;
                }
            } else if self.input_modal.is_some() {
                self.input_modal = None;
                self.active_field = ActiveField::None;
            } else if self.playlist_picker_track.is_some() {
                self.playlist_picker_track = None;
                self.playlist_picker_new_name.clear();
                if self.active_field == ActiveField::PlaylistPickerNew {
                    self.active_field = ActiveField::None;
                }
            } else if self.context_menu.is_some()
                || self.lib_context_menu.is_some()
                || self.artist_context_menu.is_some()
                || self.folder_context_menu.is_some()
            {
                self.context_menu = None;
                self.lib_context_menu = None;
                self.artist_context_menu = None;
                self.folder_context_menu = None;
            } else if self.folder_popover.is_some() {
                self.folder_popover = None;
            } else if self.connect_popover.is_some() {
                self.connect_popover = None;
            } else if self.settings_open {
                if self.settings_overlay.take().is_some() {
                    if matches!(
                        self.active_field,
                        ActiveField::YtProxyUrl
                            | ActiveField::YtGatewayPort
                            | ActiveField::YtCookieImport
                            | ActiveField::ConnectDeviceName
                            | ActiveField::ConnectRelayUrl
                            | ActiveField::ConnectSpakeCode
                            | ActiveField::ConnectPairUri
                            | ActiveField::SyncWebDavUrl
                            | ActiveField::SyncWebDavUser
                            | ActiveField::SyncWebDavPass
                            | ActiveField::SyncWebDavDir
                            | ActiveField::SyncNostrKey
                    ) {
                        self.active_field = ActiveField::None;
                    }
                } else if self.active_field != ActiveField::None {
                    self.active_field = ActiveField::None;
                } else {
                    self.close_settings(cx);
                    return;
                }
            } else if self.creating_playlist {
                self.creating_playlist = false;
                self.new_playlist_name.clear();
                self.active_field = ActiveField::None;
            } else if self.active_field != ActiveField::None {
                self.active_field = ActiveField::None;
            } else if self.fullscreen {
                self.fullscreen = false;
            }
            cx.notify();
            return;
        }
        if key == "f11"
            && !self.auth_required
            && self.input_modal.is_none()
            && self.yt_versions_modal.is_none()
            && !self.yt_import_modal_open
            && !self.settings_open
        {
            self.fullscreen = !self.fullscreen;
            if self.fullscreen {
                self.ensure_lyrics_for_current();
            }
            cx.notify();
            return;
        }
        // Tab / Shift+Tab keyboard focus cycling across active view inputs (trapped inside modals).
        if key == "tab" && !self.auth_required && !cmd && !ks.modifiers.alt {
            self.handle_tab_focus(ks.modifiers.shift, window, cx);
            return;
        }

        // If typing in an active text input, handle UTF-8 text editing + Ctrl+A/C/X/V/Backspace!
        if self.active_field != ActiveField::None {
            if cmd && !ks.modifiers.alt {
                match key {
                    "a" | "ф" => {
                        self.input_select_all = !self.active_text_mut().is_empty();
                        cx.notify();
                        return;
                    }
                    "c" | "с" => {
                        let txt = self.active_text_mut().clone();
                        if !txt.is_empty() {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(txt));
                        }
                        return;
                    }
                    "x" | "ч" => {
                        let txt = self.active_text_mut().clone();
                        if !txt.is_empty() {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(txt));
                            self.active_text_mut().clear();
                            self.input_select_all = false;
                            self.on_active_input_edited();
                            cx.notify();
                        }
                        return;
                    }
                    "v" | "м" => {
                        if let Some(item) = cx.read_from_clipboard()
                            && let Some(txt) = item.text()
                        {
                            let clean: String = txt
                                .chars()
                                .map(|c| if c == '\r' || c == '\n' || c == '\t' { ' ' } else { c })
                                .filter(|c| !c.is_control())
                                .collect();
                            if self.input_select_all {
                                self.active_text_mut().clear();
                                self.input_select_all = false;
                            }
                            self.active_text_mut().push_str(&clean);
                            self.on_active_input_edited();
                            cx.notify();
                        }
                        return;
                    }
                    "backspace" => {
                        if self.input_select_all {
                            self.active_text_mut().clear();
                            self.input_select_all = false;
                        } else {
                            let s = self.active_text_mut();
                            while s.ends_with(char::is_whitespace) {
                                s.pop();
                            }
                            while let Some(c) = s.chars().last() {
                                if c.is_whitespace() {
                                    break;
                                }
                                s.pop();
                            }
                        }
                        self.on_active_input_edited();
                        cx.notify();
                        return;
                    }
                    _ => {}
                }
            }
            match key {
                "up" if self.active_field == ActiveField::PowerBar => {
                    self.power_bar_move_selection(-1, cx);
                }
                "down" if self.active_field == ActiveField::PowerBar => {
                    self.power_bar_move_selection(1, cx);
                }
                "backspace" | "delete" => {
                    if self.input_select_all {
                        self.active_text_mut().clear();
                        self.input_select_all = false;
                    } else {
                        self.active_text_mut().pop();
                    }
                    self.on_active_input_edited();
                    cx.notify();
                }
                "enter" => {
                    self.input_select_all = false;
                    match self.active_field {
                        ActiveField::PowerBar => self.power_bar_confirm(cx),
                        ActiveField::Search => self.submit_search_from_topbar(cx),
                        ActiveField::PlaylistPickerNew => {
                            let name = self.playlist_picker_new_name.trim().to_string();
                            if !name.is_empty()
                                && let Some(tr) = self.playlist_picker_track.take()
                            {
                                self.playlist_picker_new_name.clear();
                                self.active_field = ActiveField::None;
                                let c = self.core.clone();
                                self.rt.spawn(async move {
                                    c.create_playlist_with_track(name, tr).await
                                });
                                cx.notify();
                            }
                        }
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
                                    self.rt.spawn(async move {
                                        c.rename_playlist(kind, new_title).await
                                    });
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
                        ActiveField::ConnectDeviceName => {
                            self.submit_connect_device_name(cx);
                        }
                        ActiveField::ConnectRelayUrl => {
                            self.submit_connect_relay_url(cx);
                        }
                        ActiveField::ConnectSpakeCode => {
                            self.submit_connect_spake_code(cx);
                        }
                        ActiveField::ConnectPairUri => {
                            self.submit_connect_pair_uri(cx);
                        }
                        ActiveField::ModuleUncensorManifest => {
                            let u = self.module_uncensor_manifest_input.trim().to_string();
                            self.active_field = ActiveField::None;
                            if !u.is_empty() {
                                let is_remote =
                                    u.starts_with("http://") || u.starts_with("https://");
                                if is_remote && !self.ui.settings.modules.uncensor_external_warn_acked
                                {
                                    self.pending_uncensor_manifest = Some((truncate(&u, 32), u));
                                } else {
                                    let mut next = self
                                        .ui
                                        .settings
                                        .modules
                                        .effective_uncensor_manifest_urls();
                                    if !next.iter().any(|x| x == &u) {
                                        next.push(u.clone());
                                    }
                                    self.ui.settings.modules.prefer_original_tracks = true;
                                    self.ui.settings.modules.uncensor_manifest_urls = next;
                                    self.ui.settings.modules.uncensor_manifest_url.clear();
                                    self.module_uncensor_manifest_input.clear();
                                    self.core.add_uncensor_manifest_url(u);
                                }
                            }
                            cx.notify();
                        }
                        ActiveField::YtProxyUrl => {
                            let val = self.yt_proxy_buf.clone();
                            self.save_yt_proxy(val, cx);
                        }
                        ActiveField::YtGatewayPort => {
                            let val = self.yt_gateway_port_buf.clone();
                            self.save_yt_gateway_port(val, cx);
                        }
                        ActiveField::YtCookieImport => {
                            let val = self.yt_cookie_buf.clone();
                            self.save_yt_cookies(val, cx);
                        }
                        ActiveField::YtPlaylistImport => {
                            let val = self.yt_import_url_buf.clone();
                            self.submit_yt_playlist_import(val, cx);
                        }
                        ActiveField::SettingsSearch => {
                            self.active_field = ActiveField::None;
                            cx.notify();
                        }
                        _ => {
                            self.active_field = ActiveField::None;
                            cx.notify();
                        }
                    }
                }
                _ => {
                    if !cmd
                        && !ks.modifiers.alt
                        && let Some(ref ch) = ks.key_char
                        && !ch.chars().any(|c| c.is_control())
                    {
                        if self.input_select_all {
                            self.active_text_mut().clear();
                            self.input_select_all = false;
                        }
                        self.active_text_mut().push_str(ch);
                        if self.active_field == ActiveField::PowerBar {
                            self.power_bar_selected = 0;
                            self.power_bar_scroll.scroll_to_item(0);
                        }
                        if self.active_field == ActiveField::AiPlaylistTitle {
                            self.ai_pl_title_dirty = true;
                        }
                        if matches!(
                            self.active_field,
                            ActiveField::LikesFilter
                                | ActiveField::PlaylistFilter
                                | ActiveField::OfflineFilter
                        ) {
                            self.center_scroll.reset();
                        } else if self.active_field == ActiveField::SettingsSearch {
                            self.settings_scroll.reset();
                        }
                        cx.notify();
                    }
                }
            }
            return;
        }

        // Global playback shortcuts only when no modifiers, no auth screen, and no blocking modal/menu
        let modal_blocking = self.input_modal.is_some()
            || self.yt_versions_modal.is_some()
            || self.yt_import_modal_open
            || self.playlist_picker_track.is_some()
            || self.context_menu.is_some()
            || self.lib_context_menu.is_some()
            || self.artist_context_menu.is_some()
            || self.folder_context_menu.is_some()
            || self.folder_popover.is_some()
            || self.connect_popover.is_some()
            || self.settings_open;
        if !self.auth_required && !cmd && !ks.modifiers.alt && !modal_blocking {
            match key {
                "space" => {
                    if self.ui.current_track.is_some() {
                        self.core.toggle_play_pause();
                        cx.notify();
                    } else {
                        self.start_default_wave(cx);
                    }
                }
                "k" | "л" => {
                    if self.fullscreen {
                        self.karaoke_focus = !self.karaoke_focus;
                        self.lyrics_user_cooldown = 0.0;
                        cx.notify();
                    }
                }
                "right" => {
                    if self.ui.current_track.is_some() {
                        let target = if self.ui.duration_secs > 0.0 {
                            (self.live_pos_secs + 5.0).min(self.ui.duration_secs)
                        } else {
                            self.live_pos_secs + 5.0
                        };
                        self.live_pos_secs = target;
                        self.ui.position_secs = target;
                        self.lyrics_user_cooldown = 0.0;
                        let c = self.core.clone();
                        self.rt.spawn(async move { c.seek_secs(target).await });
                        cx.notify();
                    }
                }
                "left" => {
                    if self.ui.current_track.is_some() {
                        let target = (self.live_pos_secs - 5.0).max(0.0);
                        self.live_pos_secs = target;
                        self.ui.position_secs = target;
                        self.lyrics_user_cooldown = 0.0;
                        let c = self.core.clone();
                        self.rt.spawn(async move { c.seek_secs(target).await });
                        cx.notify();
                    }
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

    fn focusable_fields_for_current_view(&self) -> Vec<ActiveField> {
        if self.connect_popover.is_some() {
            return vec![
                ActiveField::ConnectDeviceName,
                ActiveField::ConnectRelayUrl,
                ActiveField::ConnectSpakeCode,
                ActiveField::ConnectPairUri,
            ];
        }
        if self.settings_open {
            if let Some(ov) = self.settings_overlay {
                return match ov {
                    SettingsOverlay::YouTube => {
                        if self.is_yt_ui_enabled() {
                            vec![ActiveField::YtCookieImport, ActiveField::None]
                        } else {
                            vec![ActiveField::None]
                        }
                    }
                    SettingsOverlay::YouTubeTransport => vec![
                        ActiveField::YtProxyUrl,
                        ActiveField::YtGatewayPort,
                        ActiveField::None,
                    ],
                    SettingsOverlay::Connect => vec![
                        ActiveField::ConnectDeviceName,
                        ActiveField::ConnectRelayUrl,
                        ActiveField::ConnectSpakeCode,
                        ActiveField::ConnectPairUri,
                        ActiveField::None,
                    ],
                    SettingsOverlay::CloudSync => vec![
                        ActiveField::SyncWebDavUrl,
                        ActiveField::SyncWebDavDir,
                        ActiveField::SyncWebDavUser,
                        ActiveField::SyncWebDavPass,
                        ActiveField::SyncNostrKey,
                        ActiveField::None,
                    ],
                    SettingsOverlay::Integrations
                    | SettingsOverlay::Seasonal
                    | SettingsOverlay::Storage
                    | SettingsOverlay::System => vec![ActiveField::None],
                };
            }
            return vec![ActiveField::SettingsSearch, ActiveField::None];
        }
        let mut fields = vec![ActiveField::Search];
        match self.page {
            Page::Collection(CollectionTab::Likes) => fields.push(ActiveField::LikesFilter),
            Page::Collection(CollectionTab::Playlists) if self.creating_playlist => {
                fields.push(ActiveField::NewPlaylist);
            }
            Page::Collection(CollectionTab::Offline) => fields.push(ActiveField::OfflineFilter),
            Page::Playlist { .. } => fields.push(ActiveField::PlaylistFilter),
            Page::Wave => {
                fields.push(ActiveField::WaveStationSearch);
                if !self.is_youtube_only() {
                    fields.push(ActiveField::MultivibeJoin);
                }
            }
            Page::AiPlaylist => {
                fields.push(ActiveField::AiPlaylistPrompt);
                fields.push(ActiveField::AiPlaylistGenreSearch);
                fields.push(ActiveField::AiPlaylistTitle);
            }
            Page::Modules => {
                fields.extend_from_slice(&[
                    ActiveField::ModuleWledUrl,
                    ActiveField::ModuleHaUrl,
                    ActiveField::ModuleHaToken,
                    ActiveField::ModuleHaEntity,
                    ActiveField::ModuleJamUrl,
                    ActiveField::ModuleBackupPath,
                    ActiveField::ModuleCombineTitle,
                ]);
                if !self.is_youtube_only() {
                    fields.push(ActiveField::ModuleUncensorManifest);
                }
            }
            _ => {}
        }
        fields.push(ActiveField::None);
        fields
    }

    fn handle_tab_focus(
        &mut self,
        reverse: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window, cx);
        self.input_select_all = false;
        if self.power_bar_open {
            self.power_bar_move_selection(if reverse { -1 } else { 1 }, cx);
            return;
        }
        if self.yt_import_modal_open {
            self.active_field = ActiveField::YtPlaylistImport;
            cx.notify();
            return;
        }
        if self.input_modal.is_some() {
            self.active_field = ActiveField::ModalInput;
            cx.notify();
            return;
        }
        if self.playlist_picker_track.is_some() {
            self.active_field = ActiveField::PlaylistPickerNew;
            cx.notify();
            return;
        }
        if self.yt_versions_modal.is_some() {
            cx.notify();
            return;
        }
        let fields = self.focusable_fields_for_current_view();
        self.active_field = cycle_focus_field(self.active_field, &fields, reverse);
        cx.notify();
    }

    fn on_active_input_edited(&mut self) {
        match self.active_field {
            ActiveField::PowerBar => {
                self.power_bar_selected = 0;
                self.power_bar_scroll.scroll_to_item(0);
            }
            ActiveField::LikesFilter
            | ActiveField::PlaylistFilter
            | ActiveField::OfflineFilter => {
                self.center_scroll.reset();
            }
            ActiveField::SettingsSearch => {
                self.settings_scroll.reset();
            }
            ActiveField::AiPlaylistTitle => {
                self.ai_pl_title_dirty = true;
                self.ai_pl_saved_playlist = None;
            }
            ActiveField::YtPlaylistImport => {
                self.yt_import_error = None;
            }
            _ => {}
        }
    }

    pub(super) fn active_text_mut(&mut self) -> &mut String {
        match self.active_field {
            ActiveField::Search => &mut self.search_query,
            ActiveField::LikesFilter => &mut self.likes_filter,
            ActiveField::PlaylistFilter => &mut self.playlist_filter,
            ActiveField::OfflineFilter => &mut self.offline_filter,
            ActiveField::PlaylistPickerNew => &mut self.playlist_picker_new_name,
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
            ActiveField::SyncWebDavUrl => &mut self.sync_webdav_url,
            ActiveField::SyncWebDavUser => &mut self.sync_webdav_user,
            ActiveField::SyncWebDavPass => &mut self.sync_webdav_pass,
            ActiveField::SyncWebDavDir => &mut self.sync_webdav_dir,
            ActiveField::SyncNostrKey => &mut self.sync_nostr_key,
            ActiveField::ConnectDeviceName => &mut self.connect_device_name_input,
            ActiveField::ConnectRelayUrl => &mut self.connect_relay_url_input,
            ActiveField::ConnectSpakeCode => &mut self.connect_spake_code_input,
            ActiveField::ConnectPairUri => &mut self.connect_pair_uri_input,
            ActiveField::YtProxyUrl => &mut self.yt_proxy_buf,
            ActiveField::YtGatewayPort => &mut self.yt_gateway_port_buf,
            ActiveField::YtCookieImport => &mut self.yt_cookie_buf,
            ActiveField::YtPlaylistImport => &mut self.yt_import_url_buf,
            ActiveField::SettingsSearch => &mut self.settings_search,
            ActiveField::None => &mut self.search_query,
        }
    }

    pub(super) fn build_cloud_sync_config(&self) -> noctune_cache::CloudSyncConfig {
        let prev = self.core.cloud_sync_config();
        noctune_cache::CloudSyncConfig {
            backend: self.sync_backend,
            auto_sync: self.sync_auto,
            sync_profile: self.sync_profile,
            sync_yt_auth: self.sync_yt_auth,
            yt_auth_e2e_key: prev.yt_auth_e2e_key,
            webdav_url: self.sync_webdav_url.trim().to_string(),
            webdav_username: self.sync_webdav_user.trim().to_string(),
            webdav_password: self
                .sync_webdav_pass
                .trim_matches(['\r', '\n'])
                .to_string(),
            webdav_remote_dir: self.sync_webdav_dir.trim().to_string(),
            nostr_sync_key: self.sync_nostr_key.trim().to_string(),
            nostr_relays: prev.nostr_relays,
            last_sync_ts: prev.last_sync_ts,
            last_sync_summary: prev.last_sync_summary,
        }
    }

    pub(super) fn toggle_sync_yt_auth(&mut self, cx: &mut Context<Self>) {
        self.sync_yt_auth = !self.sync_yt_auth;
        let cfg = self.build_cloud_sync_config();
        if let Err(e) = self.core.save_cloud_sync_config(cfg) {
            self.show_toast(format!("Не удалось сохранить настройку синка: {e}"));
            cx.notify();
            return;
        }
        let saved = self.core.cloud_sync_config();
        if self.sync_yt_auth {
            if saved.is_configured() {
                if saved.backend == noctune_cache::CloudSyncBackend::WebDav {
                    self.show_toast(
                        "E2E-синхронизация входа YT включена — для других WebDAV-устройств обнови QR / Код переноса",
                    );
                }
                let c = self.core.clone();
                self.rt.spawn(async move {
                    c.run_cloud_sync(false).await;
                });
            } else {
                self.show_toast(
                    "Включено — настрой облачную синхронизацию (По ключу или WebDAV) ниже",
                );
            }
        } else {
            self.show_toast("Синхронизация входа YouTube Music выключена");
        }
        cx.notify();
    }

    pub(super) fn apply_pasted_sync_pairing(&mut self, raw: &str, cx: &mut Context<Self>) {
        let Some(cfg) = noctune_cache::CloudSyncConfig::from_pairing_input(raw) else {
            self.show_toast("В буфере нет кода переноса синхронизации (noctune://sync?…)");
            cx.notify();
            return;
        };
        self.sync_backend = cfg.backend;
        self.sync_auto = cfg.auto_sync;
        self.sync_profile = cfg.sync_profile;
        self.sync_yt_auth = cfg.sync_yt_auth;
        self.sync_webdav_url = cfg.webdav_url.clone();
        self.sync_webdav_user = cfg.webdav_username.clone();
        self.sync_webdav_pass = cfg.webdav_password.clone();
        self.sync_webdav_dir = cfg.webdav_remote_dir.clone();
        self.sync_nostr_key = cfg.nostr_sync_key.clone();
        match self.core.save_cloud_sync_config(cfg) {
            Ok(()) => {
                self.show_toast("Синхронизация подключена — обновляю данные…");
                let c = self.core.clone();
                self.rt.spawn(async move {
                    c.run_cloud_sync(false).await;
                });
            }
            Err(e) => {
                self.show_toast(format!("Не удалось сохранить синк: {e}"));
            }
        }
        cx.notify();
    }
}

fn cycle_focus_field(
    current: ActiveField,
    fields: &[ActiveField],
    reverse: bool,
) -> ActiveField {
    if fields.is_empty() {
        return ActiveField::None;
    }
    match fields.iter().position(|&f| f == current) {
        Some(idx) => {
            let next_idx = if reverse {
                if idx == 0 {
                    fields.len() - 1
                } else {
                    idx - 1
                }
            } else {
                (idx + 1) % fields.len()
            };
            fields[next_idx]
        }
        None => {
            if reverse {
                fields[fields.len() - 1]
            } else {
                fields[0]
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ActiveField, COVER_PATH_CAP, COVER_PATH_EVICT_BATCH, RageKeyAction,
        classify_cat_rage_key, cycle_focus_field, evict_oldest_cover_paths,
        should_notify_update_toast,
    };
    use crate::garland::CatRage;
    use gpui::rgb;
    use std::collections::{HashMap, HashSet, VecDeque};
    use std::path::PathBuf;

    #[test]
    fn cover_path_eviction_is_soft_fifo_and_preserves_ambient_urls() {
        let mut paths = HashMap::new();
        let mut ambients = HashMap::new();
        let mut order = VecDeque::new();
        let mut requested = HashSet::new();
        for i in 0..COVER_PATH_CAP {
            let url = format!("https://avatars.yandex.net/cover/{i}/100x100");
            paths.insert(url.clone(), PathBuf::from(format!("/tmp/c_{i}.jpg")));
            order.push_back(url.clone());
            requested.insert(url);
        }
        let protected = "https://avatars.yandex.net/cover/0/100x100";
        ambients.insert(protected.to_string(), rgb(0x336699).into());

        evict_oldest_cover_paths(
            &mut paths,
            &mut ambients,
            &mut order,
            &mut requested,
            |k| k == protected,
        );

        assert_eq!(paths.len(), COVER_PATH_CAP - COVER_PATH_EVICT_BATCH);
        assert!(paths.contains_key(protected));
        assert!(ambients.contains_key(protected));
        assert!(requested.contains(protected));
        // Oldest non-protected keys 1..=128 should have been evicted while newer keys remain.
        assert!(!paths.contains_key("https://avatars.yandex.net/cover/1/100x100"));
        assert!(!requested.contains("https://avatars.yandex.net/cover/1/100x100"));
        assert!(paths.contains_key("https://avatars.yandex.net/cover/511/100x100"));
        assert!(requested.contains("https://avatars.yandex.net/cover/511/100x100"));
    }

    #[test]
    fn update_toast_does_not_repeat_for_notified_or_dismissed_version() {
        assert!(should_notify_update_toast("1.5.0", None, None));
        assert!(!should_notify_update_toast("1.5.0", Some("1.5.0"), None));
        assert!(!should_notify_update_toast("1.5.0", None, Some("1.5.0")));
        assert!(should_notify_update_toast("1.6.0", Some("1.5.0"), Some("1.5.0")));
    }

    #[test]
    fn cat_rage_blocks_navigation_and_media_hotkeys_but_allows_exit_and_recovery() {
        assert_eq!(
            classify_cat_rage_key(CatRage::Calm, "space", false, false, false),
            RageKeyAction::PassThrough
        );

        let slashing = CatRage::Slashing {
            elapsed: 0.4,
            seed: 42,
        };
        assert_eq!(
            classify_cat_rage_key(slashing, "q", false, true, false),
            RageKeyAction::Quit
        );
        assert_eq!(
            classify_cat_rage_key(slashing, "f4", false, false, true),
            RageKeyAction::Quit
        );
        for (key, ctrl, platform, alt) in [
            ("space", false, false, false),
            ("k", true, false, false),
            ("f", true, false, false),
            ("f11", false, false, false),
            ("left", false, false, true),
            ("right", false, false, false),
            ("m", false, false, false),
            ("l", false, false, false),
            ("enter", false, false, false),
            ("escape", false, false, false),
        ] {
            assert_eq!(
                classify_cat_rage_key(slashing, key, ctrl, platform, alt),
                RageKeyAction::Block,
                "key {key} should be blocked during Slashing"
            );
        }

        let shattered_early = CatRage::Shattered {
            elapsed: 0.05,
            seed: 42,
        };
        assert_eq!(
            classify_cat_rage_key(shattered_early, "enter", false, false, false),
            RageKeyAction::Block
        );

        let shattered_ready = CatRage::Shattered {
            elapsed: 0.5,
            seed: 42,
        };
        assert_eq!(
            classify_cat_rage_key(shattered_ready, "enter", false, false, false),
            RageKeyAction::Appease
        );
        assert_eq!(
            classify_cat_rage_key(shattered_ready, "escape", false, false, false),
            RageKeyAction::Appease
        );
        assert_eq!(
            classify_cat_rage_key(shattered_ready, "q", false, true, false),
            RageKeyAction::Quit
        );
        assert_eq!(
            classify_cat_rage_key(shattered_ready, "f4", false, false, true),
            RageKeyAction::Quit
        );
        assert_eq!(
            classify_cat_rage_key(shattered_ready, "space", false, false, false),
            RageKeyAction::Block
        );
        assert_eq!(
            classify_cat_rage_key(shattered_ready, "k", true, false, false),
            RageKeyAction::Block
        );
    }

    #[test]
    fn tab_focus_cycles_forward_and_backward_with_wrap() {
        let fields = [
            ActiveField::Search,
            ActiveField::YtProxyUrl,
            ActiveField::YtGatewayPort,
            ActiveField::None,
        ];
        assert_eq!(
            cycle_focus_field(ActiveField::None, &fields, false),
            ActiveField::Search
        );
        assert_eq!(
            cycle_focus_field(ActiveField::Search, &fields, false),
            ActiveField::YtProxyUrl
        );
        assert_eq!(
            cycle_focus_field(ActiveField::YtProxyUrl, &fields, true),
            ActiveField::Search
        );
        assert_eq!(
            cycle_focus_field(ActiveField::Search, &fields, true),
            ActiveField::None
        );
        assert_eq!(
            cycle_focus_field(ActiveField::LikesFilter, &fields, false),
            ActiveField::Search
        );
        assert_eq!(
            cycle_focus_field(ActiveField::LikesFilter, &fields, true),
            ActiveField::None
        );
    }
}
