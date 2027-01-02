use crate::{
    jam, lights, stats, CombineMode, CoreNotification, JamRole, JamWireMessage, PlayerCore,
    PlayerUiState,
};
use anyhow::{Context, Result};
use chrono::{Local, Utc};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use uuid::Uuid;
use noctune_api::Track;
use noctune_audio::{AudioCommand, DjConfig, DjSetMode, DjTransitionStyle};
use noctune_cache::{ModulesConfig, NoctuneBackup, TrackBookmark};
use noctune_connect_proto::{ConnectUncensorPolicy, RemotePlaybackCmd};

pub(crate) fn clear_uncensor_ui_state(st: &mut PlayerUiState) {
    st.uncensor_manifest_count = 0;
    st.uncensor_manifest_albums_count = 0;
    st.uncensor_manifest_lyrics_count = 0;
    st.uncensor_manifest_ids.clear();
    st.uncensor_manifest_ids.shrink_to_fit();
    st.uncensor_manifest_statuses.clear();
    st.uncensor_manifest_statuses.shrink_to_fit();
}

impl PlayerCore {
    /// 32-band real-time FFT spectrum from the audio engine (`0.0..=1.0`).
    pub fn spectrum(&self) -> [f32; 32] {
        self.audio.spectrum()
    }

    /// Lock-free audio-thread beat onset counters and adaptive linear `[bass, mid, high]` energy.
    pub fn audio_beat(&self) -> noctune_audio::AudioBeatSnapshot {
        self.audio.audio_beat()
    }

    /// Mutate and persist `settings.modules` atomically, notifying listeners and
    /// lazily loading/releasing module memory caches when modules are toggled.
    pub fn mutate_modules(&self, f: impl FnOnce(&mut ModulesConfig)) {
        let (
            tagify_before,
            tagify_after,
            uncensor_before,
            uncensor_after,
            uncensor_changed,
            settings_to_save,
        ) = {
            let mut st = self.state.write();
            let before_tagify = st.settings.modules.tagify;
            let before_uncensor = st.settings.modules.prefer_original_tracks;
            let before_urls = st.settings.modules.effective_uncensor_manifest_urls();
            let before_overrides = st.settings.modules.uncensor_track_overrides.clone();
            f(&mut st.settings.modules);
            let after_tagify = st.settings.modules.tagify;
            let after_uncensor = st.settings.modules.prefer_original_tracks;
            let after_urls = st.settings.modules.effective_uncensor_manifest_urls();
            let changed_uncensor = before_uncensor != after_uncensor
                || before_urls != after_urls
                || before_overrides != st.settings.modules.uncensor_track_overrides;
            if before_tagify && !after_tagify {
                st.track_tags.clear();
                st.track_tags.shrink_to_fit();
                st.track_ratings.clear();
                st.track_ratings.shrink_to_fit();
            }
            let settings_to_save = st.settings.clone();
            (
                before_tagify,
                after_tagify,
                before_uncensor,
                after_uncensor,
                changed_uncensor,
                settings_to_save,
            )
        };
        self.save_settings_async_if_persistent(settings_to_save);
        if !tagify_before && tagify_after {
            let tags = self.cache.load_all_tags();
            let ratings = self.cache.load_all_ratings();
            let mut st = self.state.write();
            st.track_tags = tags;
            st.track_ratings = ratings;
        }
        if uncensor_changed {
            self.sync_local_uncensor_change_to_connect();
        }
        if !self.effective_uncensor_enabled() {
            self.uncensor_manifest_gen
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            {
                let mut c = self.uncensor_cache.write();
                c.clear();
                c.shrink_to_fit();
            }
            *self.uncensor_manifest.write() = None;
            self.loaded_uncensor_manifest_urls.write().clear();
            if uncensor_before && !uncensor_after {
                let mut st = self.state.write();
                clear_uncensor_ui_state(&mut st);
                let has_manual = st.current_track.as_ref().is_some_and(|cur| {
                    st.settings.modules.local_audio_overrides.contains_key(&cur.id)
                        || st
                            .settings
                            .modules
                            .uncensor_track_overrides
                            .get(&cur.id)
                            .is_some_and(|rep| rep != &cur.id)
                });
                if !has_manual {
                    st.current_track_uncensor_badge = None;
                }
            }
        }
        if uncensor_before != uncensor_after {
            self.clear_preload_sync();
        }
        self.sync_audio_spectrum_needed();
        self.mark_sync_dirty();
        self.emit(CoreNotification::LibraryUpdated);
    }

    /// Adjust real-time playback speed (`0.5..=2.0`) and pitch shift (`-6.0..=6.0` semitones).
    pub fn set_speed_pitch(&self, speed: f32, pitch_semitones: f32) {
        let speed = if speed.is_finite() {
            speed.clamp(0.5, 2.0)
        } else {
            1.0
        };
        if self.playback_target().is_remote() {
            self.record_user_action();
            self.send_remote_cmd(RemotePlaybackCmd::SetSpeedPitch { speed_pitch: speed });
            return;
        }
        self.set_speed_pitch_local(speed, pitch_semitones);
    }

    pub(crate) fn set_speed_pitch_local(&self, speed: f32, pitch_semitones: f32) {
        self.clear_clock_sync_state_only();
        let speed = if speed.is_finite() {
            speed.clamp(0.5, 2.0)
        } else {
            1.0
        };
        let pitch_semitones = if pitch_semitones.is_finite() {
            pitch_semitones.clamp(-6.0, 6.0)
        } else {
            0.0
        };
        self.audio.send(AudioCommand::SetSpeedPitch {
            speed,
            pitch_semitones,
        });
        {
            let mut st = self.state.write();
            st.playback_speed = speed;
            st.pitch_semitones = pitch_semitones;
        }
        self.publish_connect_state();
    }

    /// Cycle A–B loop points: Off -> set A -> set B (if live_pos > A + 0.5s, else clear A) -> Off.
    pub fn cycle_ab_loop(&self) {
        let live_pos = self.live_position_secs();
        let mut st = self.state.write();
        match (st.ab_loop_a, st.ab_loop_b) {
            (None, _) => {
                st.ab_loop_a = Some(live_pos);
                st.ab_loop_b = None;
            }
            (Some(a), None) => {
                if live_pos > a + 0.5 {
                    st.ab_loop_b = Some(live_pos);
                } else {
                    st.ab_loop_a = None;
                }
            }
            (Some(_), Some(_)) => {
                st.ab_loop_a = None;
                st.ab_loop_b = None;
            }
        }
    }

    /// Clear any active A–B loop markers.
    pub fn clear_ab_loop(&self) {
        let mut st = self.state.write();
        st.ab_loop_a = None;
        st.ab_loop_b = None;
    }

    /// Arm or cancel the countdown sleep timer (in minutes), restoring any fade-out volume.
    pub fn set_sleep_timer_mins(&self, mins: Option<u64>) {
        let end_ts = mins.map(|m| {
            let secs = m.saturating_mul(60).min(i64::MAX as u64) as i64;
            Utc::now().timestamp().saturating_add(secs)
        });
        {
            let mut st = self.state.write();
            st.sleep_timer_end_ts = end_ts;
            st.sleep_extra_tracks = 0;
            st.sleep_after_current = false;
        }
        if let Some(orig_vol) = self.sleep_fade_orig_vol.write().take() {
            self.audio.send(AudioCommand::SetVolume(orig_vol));
        }
    }

    /// Toggle "pause after current track finishes" sleep mode.
    pub fn set_sleep_after_current(&self, enabled: bool) {
        self.set_sleep_tracks(u32::from(enabled));
    }

    pub fn set_sleep_tracks(&self, tracks: u32) {
        let enabled = tracks > 0;
        {
            let mut st = self.state.write();
            st.sleep_after_current = tracks == 1;
            st.sleep_extra_tracks = tracks.saturating_sub(1);
            if enabled {
                st.sleep_timer_end_ts = None;
            }
        }
        if enabled {
            if let Some(orig_vol) = self.sleep_fade_orig_vol.write().take() {
                self.audio.send(AudioCommand::SetVolume(orig_vol));
            }
            // Drop any preloaded next track so AudioEngine stops cleanly after the current track.
            if tracks == 1 {
                self.clear_preload_sync();
            }
        }
    }

    pub fn is_track_blocked_in_state(st: &PlayerUiState, track: &Track) -> bool {
        let mods = &st.settings.modules;
        if !mods.trashbin {
            return false;
        }
        if mods.blocked_tracks.iter().any(|id| id == &track.id) {
            return true;
        }
        if mods.blocked_artists.is_empty() {
            return false;
        }
        for artist in &track.artists {
            let name = artist.name.trim();
            if name.is_empty() {
                continue;
            }
            let name_lower = name.to_lowercase();
            if mods
                .blocked_artists
                .iter()
                .any(|blocked| blocked.trim().to_lowercase() == name_lower)
            {
                return true;
            }
        }
        false
    }

    pub fn block_artist(self: &Arc<Self>, artist: String) {
        let trimmed = artist.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let lower = trimmed.to_lowercase();
        let (settings_to_save, cur_blocked) = {
            let mut st = self.state.write();
            let exists = st
                .settings
                .modules
                .blocked_artists
                .iter()
                .any(|a| a.trim().to_lowercase() == lower);
            let settings_to_save = if !exists {
                st.settings.modules.blocked_artists.push(trimmed.clone());
                Some(st.settings.clone())
            } else {
                None
            };
            let cur_blocked = st
                .current_track
                .as_ref()
                .is_some_and(|t| Self::is_track_blocked_in_state(&st, t));
            (settings_to_save, cur_blocked)
        };
        if let Some(settings) = settings_to_save {
            self.save_settings_async_if_persistent(settings);
            self.clear_preload_sync();
            let me = self.clone();
            self.rt_handle.spawn(async move {
                if cur_blocked {
                    me.next_track().await;
                } else {
                    me.maybe_preload_next().await;
                }
            });
            self.emit(CoreNotification::LibraryUpdated);
            self.emit(CoreNotification::Toast(format!(
                "Артист «{trimmed}» добавлен в чёрный список"
            )));
        }
    }

    pub fn unblock_artist(&self, artist: &str) {
        let lower = artist.trim().to_lowercase();
        if lower.is_empty() {
            return;
        }
        let settings_to_save = {
            let mut st = self.state.write();
            let before = st.settings.modules.blocked_artists.len();
            st.settings
                .modules
                .blocked_artists
                .retain(|a| a.trim().to_lowercase() != lower);
            (st.settings.modules.blocked_artists.len() != before).then(|| st.settings.clone())
        };
        if let Some(settings) = settings_to_save {
            self.save_settings_async_if_persistent(settings);
        }
        self.emit(CoreNotification::LibraryUpdated);
    }

    pub fn block_track(self: &Arc<Self>, track_id: String, label: Option<String>) {
        let trimmed = track_id.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let (settings_to_save, cur_blocked) = {
            let mut st = self.state.write();
            let resolved_label = label
                .filter(|s| !s.trim().is_empty())
                .or_else(|| {
                    st.current_track
                        .iter()
                        .chain(st.queue.iter())
                        .chain(st.liked_tracks.iter())
                        .chain(st.history_tracks.iter())
                        .find(|t| t.id == trimmed)
                        .map(|t| format!("{} — {}", t.artist_names(), t.display_title()))
                });
            let settings_to_save = if !st
                .settings
                .modules
                .blocked_tracks
                .iter()
                .any(|id| id == &trimmed)
            {
                st.settings.modules.blocked_tracks.push(trimmed.clone());
                if let Some(lbl) = resolved_label {
                    st.settings
                        .modules
                        .blocked_track_labels
                        .insert(trimmed, lbl);
                }
                Some(st.settings.clone())
            } else {
                None
            };
            let cur_blocked = st
                .current_track
                .as_ref()
                .is_some_and(|t| Self::is_track_blocked_in_state(&st, t));
            (settings_to_save, cur_blocked)
        };
        if let Some(settings) = settings_to_save {
            self.save_settings_async_if_persistent(settings);
            self.clear_preload_sync();
            let me = self.clone();
            self.rt_handle.spawn(async move {
                if cur_blocked {
                    me.next_track().await;
                } else {
                    me.maybe_preload_next().await;
                }
            });
            self.emit(CoreNotification::LibraryUpdated);
            self.emit(CoreNotification::Toast(
                "Трек добавлен в чёрный список".into(),
            ));
        }
    }

    pub fn unblock_track(&self, track_id: &str) {
        let trimmed = track_id.trim();
        if trimmed.is_empty() {
            return;
        }
        let settings_to_save = {
            let mut st = self.state.write();
            let before = st.settings.modules.blocked_tracks.len();
            st.settings
                .modules
                .blocked_tracks
                .retain(|id| id != trimmed);
            let label_removed = st
                .settings
                .modules
                .blocked_track_labels
                .remove(trimmed)
                .is_some();
            (st.settings.modules.blocked_tracks.len() != before || label_removed)
                .then(|| st.settings.clone())
        };
        if let Some(settings) = settings_to_save {
            self.save_settings_async_if_persistent(settings);
        }
        self.emit(CoreNotification::LibraryUpdated);
        self.emit(CoreNotification::Toast(
            "Трек возвращён из чёрного списка".into(),
        ));
    }

    pub fn add_track_tag(&self, track_id: &str, tag: &str) {
        let trimmed = tag.trim();
        if track_id.is_empty() || trimmed.is_empty() {
            return;
        }
        let _ = self.cache.add_track_tag(track_id, trimmed);
        self.mark_sync_dirty();
        {
            let mut st = self.state.write();
            let entry = st.track_tags.entry(track_id.to_string()).or_default();
            if !entry.iter().any(|t| t == trimmed) {
                entry.push(trimmed.to_string());
                entry.sort();
            }
        }
        self.emit(CoreNotification::LibraryUpdated);
    }

    pub fn remove_track_tag(&self, track_id: &str, tag: &str) {
        let trimmed = tag.trim();
        if track_id.is_empty() || trimmed.is_empty() {
            return;
        }
        let _ = self.cache.remove_track_tag(track_id, trimmed);
        self.mark_sync_dirty();
        {
            let mut st = self.state.write();
            if let Some(entry) = st.track_tags.get_mut(track_id) {
                entry.retain(|t| t != trimmed);
                if entry.is_empty() {
                    st.track_tags.remove(track_id);
                }
            }
        }
        self.emit(CoreNotification::LibraryUpdated);
    }

    pub fn set_track_rating(&self, track_id: &str, rating: u8) {
        if track_id.is_empty() {
            return;
        }
        let _ = self.cache.set_track_rating(track_id, rating);
        self.mark_sync_dirty();
        {
            let mut st = self.state.write();
            if rating == 0 {
                st.track_ratings.remove(track_id);
            } else {
                st.track_ratings.insert(track_id.to_string(), rating.min(5));
            }
        }
        self.emit(CoreNotification::LibraryUpdated);
    }

    pub fn add_current_bookmark(&self, note: String) {
        let pos = self.live_position_secs();
        let (saved_title, settings_to_save) = {
            let mut st = self.state.write();
            let Some(track) = st.current_track.clone() else {
                drop(st);
                self.emit(CoreNotification::Toast(
                    "Нет активного трека для закладки".into(),
                ));
                return;
            };
            let title = track.display_title();
            st.settings.modules.bookmarks.push(TrackBookmark {
                id: Uuid::new_v4().to_string(),
                track,
                position_secs: pos.max(0.0),
                note: note.trim().to_string(),
                created_at: Utc::now().timestamp(),
            });
            let settings_to_save = st.settings.clone();
            (title, settings_to_save)
        };
        self.save_settings_async_if_persistent(settings_to_save);
        self.emit(CoreNotification::LibraryUpdated);
        self.emit(CoreNotification::Toast(format!(
            "Закладка сохранена: {saved_title}"
        )));
    }

    pub fn remove_bookmark(&self, id: &str) {
        let settings_to_save = {
            let mut st = self.state.write();
            let before = st.settings.modules.bookmarks.len();
            st.settings.modules.bookmarks.retain(|b| b.id != id);
            (st.settings.modules.bookmarks.len() != before).then(|| st.settings.clone())
        };
        if let Some(settings) = settings_to_save {
            self.save_settings_async_if_persistent(settings);
        }
        self.emit(CoreNotification::LibraryUpdated);
    }

    pub async fn jump_to_bookmark(self: &Arc<Self>, bm: TrackBookmark) {
        let (blocked, is_cur_loaded, queue_match) = {
            let st = self.state.read();
            let blocked = Self::is_track_blocked_in_state(&st, &bm.track);
            let cur_matches = st
                .current_track
                .as_ref()
                .map(|t| t.id == bm.track.id)
                .unwrap_or(false);
            let audio_matches = self.audio.snapshot().track_id.as_deref() == Some(bm.track.id.as_str());
            let q_idx = st.queue.iter().position(|t| t.id == bm.track.id);
            let loaded = if self.playback_target().is_remote() {
                cur_matches
            } else {
                cur_matches && audio_matches
            };
            (blocked, loaded, q_idx)
        };
        if blocked {
            self.emit(CoreNotification::Toast(
                "Трек в чёрном списке модуля Trashbin".into(),
            ));
            return;
        }

        if is_cur_loaded {
            self.seek_secs(bm.position_secs).await;
            if !self.state.read().is_playing {
                self.play();
            }
            return;
        }

        if let Some(idx) = queue_match {
            if self.playback_target().is_remote() {
                self.jump_to_queue_index(idx).await;
                if bm.position_secs.is_finite() && bm.position_secs > 0.0 {
                    // Remote Seek executes synchronously while JumpToQueueItem loads the track
                    // asynchronously from 0.0s; wait for the remote snapshot to switch to the
                    // target track and finish buffering before sending Seek.
                    let target_id = bm.track.id.clone();
                    let deadline =
                        tokio::time::Instant::now() + std::time::Duration::from_secs(5);
                    let mut saw_target = false;
                    while tokio::time::Instant::now() < deadline {
                        if !self.playback_target().is_remote() {
                            break;
                        }
                        let (matches_target, buffering) = {
                            let st = self.state.read();
                            (
                                st.current_track
                                    .as_ref()
                                    .is_some_and(|t| t.id == target_id),
                                st.is_buffering,
                            )
                        };
                        if matches_target {
                            saw_target = true;
                            if !buffering {
                                self.seek_secs(bm.position_secs).await;
                                break;
                            }
                        } else if saw_target {
                            // User navigated away before the bookmark seek landed.
                            break;
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                    }
                }
                return;
            }
            self.state.write().queue_index = idx;
            self.play_current_index_at(true, bm.position_secs).await;
            self.sync_mobile_browse_tree();
        } else {
            self.play_queue_at(vec![bm.track], 0, bm.position_secs).await;
        }
    }

    pub async fn load_track_credits(&self, track_id: String) {
        if track_id.starts_with(noctune_api::YT_ID_PREFIX)
            || crate::uncensor::is_synthetic_track_id(&track_id)
        {
            self.emit(CoreNotification::TrackCreditsLoaded {
                track_id,
                credits: Vec::new(),
            });
            return;
        }
        let Some(cli) = self.client() else {
            self.emit(CoreNotification::TrackCreditsLoaded {
                track_id,
                credits: Vec::new(),
            });
            return;
        };
        match cli.get_track_credits(&track_id).await {
            Ok(credits) => {
                self.emit(CoreNotification::TrackCreditsLoaded { track_id, credits });
            }
            Err(e) => {
                tracing::warn!("Failed to load track credits for {track_id}: {e:#}");
                self.emit(CoreNotification::TrackCreditsLoaded {
                    track_id,
                    credits: Vec::new(),
                });
            }
        }
    }

    pub async fn translate_lyrics(&self, track_id: String, lines: Vec<String>) {
        let Some(cli) = self.client() else {
            self.emit(CoreNotification::LyricsTranslationFailed);
            self.emit(CoreNotification::Toast("Сначала войди в аккаунт".into()));
            return;
        };
        let lang = {
            let st = self.state.read();
            let raw = st.settings.modules.lyrics_translate_lang.trim();
            if raw.is_empty() {
                "ru".to_string()
            } else {
                raw.to_string()
            }
        };
        match cli.translate_lyrics_lines(&lines, &lang).await {
            Ok(translations) => {
                self.emit(CoreNotification::LyricsTranslated {
                    track_id,
                    translations,
                });
            }
            Err(e) => {
                self.emit(CoreNotification::LyricsTranslationFailed);
                self.emit(CoreNotification::Toast(format!(
                    "Ошибка перевода текста: {e}"
                )));
            }
        }
    }

    pub fn load_listening_stats(self: &Arc<Self>, days: Option<i64>) {
        let since_ts = days
            .map(|d| Utc::now().timestamp().saturating_sub(d.max(0).saturating_mul(86_400)))
            .unwrap_or(0);
        let me = self.clone();
        self.rt_handle.spawn_blocking(move || {
            let events = me.cache.load_play_events(since_ts, 100_000);
            let report = stats::build_stats_report(&events);
            me.emit(CoreNotification::ListeningStatsLoaded(report));
        });
    }

    /// Build the top-listened artists for the Home Holiday Tree (history first, then likes),
    /// emitting local matches immediately and enriching missing portraits/IDs in the background.
    pub fn load_holiday_tree_artists(self: &Arc<Self>, limit: usize) {
        let me = self.clone();
        self.rt_handle.spawn(async move {
            let cache = me.cache.clone();
            let events = tokio::task::spawn_blocking(move || cache.load_play_events(0, 100_000))
                .await
                .unwrap_or_default();
            let (liked_artists, liked_tracks, history_tracks, queue) = {
                let st = me.state.read();
                (
                    st.liked_artists.clone(),
                    st.liked_tracks.clone(),
                    st.history_tracks.clone(),
                    st.queue.clone(),
                )
            };
            let (mut items, needs_portrait) = build_holiday_tree_candidates(
                &events,
                &liked_artists,
                &liked_tracks,
                &history_tracks,
                &queue,
                limit,
            );
            me.emit(CoreNotification::HolidayTreeArtistsLoaded(items.clone()));

            let cli_opt = me.client();
            let yt_enabled = me.is_youtube_enabled();
            let mut join_set = tokio::task::JoinSet::new();
            for (idx, item) in items.iter().enumerate() {
                let need_id = item.artist_id.is_empty();
                let need_face = needs_portrait.get(idx).copied().unwrap_or(false);
                if !need_id && !need_face {
                    continue;
                }
                let cli_opt = cli_opt.clone();
                let yt = me.yt.clone();
                let id = item.artist_id.clone();
                let name = item.name.clone();
                join_set.spawn(async move {
                    if !need_id && id.starts_with(noctune_api::YT_ID_PREFIX) {
                        if yt_enabled
                            && let Ok(detail) = yt.client().get_artist(&id).await
                        {
                            return (idx, Some(id), detail.cover_url);
                        }
                        return (idx, None, None);
                    }
                    let Some(cli) = cli_opt else {
                        if yt_enabled
                            && need_id
                            && let Ok(res) = yt
                                .client()
                                .search(&name, noctune_ytmusic::YtSearchFilter::Artists)
                                .await
                        {
                            let needle = name.trim().to_lowercase();
                            let picked = res
                                .artists
                                .iter()
                                .find(|a| a.name.trim().to_lowercase() == needle)
                                .or_else(|| res.artists.first());
                            if let Some(artist) = picked
                                && !artist.browse_id.trim().is_empty()
                            {
                                return (
                                    idx,
                                    Some(format!(
                                        "{}{}",
                                        noctune_api::YT_ID_PREFIX,
                                        artist.browse_id.trim()
                                    )),
                                    artist.cover_url.clone(),
                                );
                            }
                        }
                        return (idx, None, None);
                    };
                    if !need_id {
                        if let Ok(info) = cli.get_artist_brief(&id).await {
                            let cov = info.artist.cover_url(200);
                            return (idx, Some(info.artist.id), cov);
                        }
                    } else if let Ok(res) = cli.search(&name, "artist", 0).await
                        && let Some(bucket) = res.artists
                    {
                        let needle = name.trim().to_lowercase();
                        let picked = bucket
                            .results
                            .iter()
                            .find(|a| a.name.trim().to_lowercase() == needle)
                            .or_else(|| bucket.results.first());
                        if let Some(artist) = picked {
                            return (idx, Some(artist.id.clone()), artist.cover_url(200));
                        }
                    }
                    (idx, None, None)
                });
            }

            let mut changed = false;
            while let Some(res) = join_set.join_next().await {
                let Ok((idx, resolved_id, resolved_cover)) = res else {
                    continue;
                };
                if let Some(entry) = items.get_mut(idx) {
                    if entry.artist_id.is_empty()
                        && let Some(id) = resolved_id
                        && !id.is_empty()
                    {
                        entry.artist_id = id;
                        changed = true;
                    }
                    if let Some(url) = resolved_cover
                        && entry.cover_url.as_deref() != Some(url.as_str())
                    {
                        entry.cover_url = Some(url);
                        changed = true;
                    }
                }
            }
            if changed {
                me.emit(CoreNotification::HolidayTreeArtistsLoaded(items));
            }
        });
    }

    /// Resolve an artist by name and start Yandex or YouTube Wave for that artist when no ID was cached yet.
    pub fn start_artist_wave_by_name(self: &Arc<Self>, artist_name: String) {
        let me = self.clone();
        self.rt_handle.spawn(async move {
            let needle = artist_name.trim().to_lowercase();
            let Some(cli) = me.client() else {
                if me.is_youtube_enabled() {
                    if let Ok(res) = me
                        .yt
                        .client()
                        .search(&artist_name, noctune_ytmusic::YtSearchFilter::Artists)
                        .await
                    {
                        let picked = res
                            .artists
                            .iter()
                            .find(|a| a.name.trim().to_lowercase() == needle)
                            .or_else(|| res.artists.first());
                        if let Some(art) = picked
                            && !art.browse_id.trim().is_empty()
                        {
                            let cid = art
                                .browse_id
                                .trim()
                                .strip_prefix(noctune_api::YT_ID_PREFIX)
                                .unwrap_or(art.browse_id.trim());
                            let name = if art.name.trim().is_empty() {
                                artist_name.clone()
                            } else {
                                art.name.clone()
                            };
                            me.start_wave(
                                vec![format!("artist:yt:{cid}")],
                                format!("Похоже на {name}"),
                            )
                            .await;
                            return;
                        }
                    }
                    if let Ok(sr) = me
                        .yt
                        .client()
                        .search(&artist_name, noctune_ytmusic::YtSearchFilter::Songs)
                        .await
                        && let Some(first) = sr.tracks.first()
                        && !first.video_id.trim().is_empty()
                    {
                        me.start_wave(
                            vec![format!("track:yt:{}", first.video_id.trim())],
                            format!("Похоже на {artist_name}"),
                        )
                        .await;
                        return;
                    }
                    me.emit(CoreNotification::Toast(format!(
                        "Не удалось найти исполнителя «{artist_name}»"
                    )));
                }
                return;
            };
            let resolved = cli.search(&artist_name, "artist", 0).await.ok().and_then(|r| {
                let bucket = r.artists?;
                bucket
                    .results
                    .iter()
                    .find(|a| a.name.trim().to_lowercase() == needle)
                    .or_else(|| bucket.results.first())
                    .map(|a| (a.id.clone(), a.name.clone()))
            });
            if let Some((id, name)) = resolved
                && !id.is_empty()
            {
                me.start_wave(vec![format!("artist:{id}")], format!("Похоже на {name}"))
                    .await;
            } else {
                me.emit(CoreNotification::Toast(format!(
                    "Не удалось найти исполнителя «{artist_name}»"
                )));
            }
        });
    }

    pub(crate) fn reload_current_track_if_matching(self: &Arc<Self>, track_id: &str) {
        if self.playback_target().is_remote() {
            return;
        }
        let reload_info = {
            let st = self.state.read();
            let is_cur = st
                .current_track
                .as_ref()
                .is_some_and(|t| t.id == track_id)
                && st
                    .queue
                    .get(st.queue_index)
                    .is_some_and(|t| t.id == track_id);
            is_cur.then_some(st.is_playing)
        };
        if let Some(was_playing) = reload_info {
            let pos = self.live_position_secs();
            let expected_id = track_id.to_string();
            let me = self.clone();
            self.rt_handle.spawn(async move {
                let still_matching = {
                    let st = me.state.read();
                    st.current_track
                        .as_ref()
                        .is_some_and(|t| t.id == expected_id)
                        && st
                            .queue
                            .get(st.queue_index)
                            .is_some_and(|t| t.id == expected_id)
                };
                if still_matching {
                    me.play_current_index_at(was_playing, pos).await;
                }
            });
        }
    }

    /// Effective Uncensor toggle taking `uncensor_mode` (`Inherit` / `ForceOn` / `ForceOff`)
    /// and any in-memory Connect-inherited policy into account.
    pub fn effective_uncensor_enabled(&self) -> bool {
        match self.uncensor_mode {
            crate::UncensorInheritanceMode::ForceOff => false,
            crate::UncensorInheritanceMode::ForceOn => true,
            crate::UncensorInheritanceMode::Inherit => {
                if let Some(ref inherited) = *self.inherited_uncensor_policy.read() {
                    inherited.enabled
                } else {
                    self.state.read().settings.modules.prefer_original_tracks
                }
            }
        }
    }

    /// Return the active loaded replacement manifest, strictly suppressed when Uncensor is
    /// disabled or while operating in `YoutubeOnly` mode.
    pub(crate) fn active_uncensor_manifest(
        &self,
    ) -> Option<Arc<crate::uncensor::ReplacementManifest>> {
        if !self.effective_uncensor_enabled() || self.is_youtube_only() {
            return None;
        }
        self.uncensor_manifest.read().clone()
    }

    /// Effective Uncensor manifest URLs (remote HTTP(S) or configured local manifests),
    /// respecting `uncensor_mode` and any in-memory Connect-inherited policy.
    pub fn effective_uncensor_manifest_urls(&self) -> Vec<String> {
        let append_unique = |out: &mut Vec<String>, iter: &[String]| {
            for raw in iter {
                let t = raw.trim();
                if !t.is_empty() && !out.iter().any(|existing| existing == t) {
                    out.push(t.to_string());
                }
            }
        };
        match self.uncensor_mode {
            crate::UncensorInheritanceMode::ForceOff => Vec::new(),
            crate::UncensorInheritanceMode::ForceOn => {
                let mut out = Vec::new();
                append_unique(&mut out, &self.configured_uncensor_manifests);
                let local = self
                    .state
                    .read()
                    .settings
                    .modules
                    .effective_uncensor_manifest_urls();
                append_unique(&mut out, &local);
                out
            }
            crate::UncensorInheritanceMode::Inherit => {
                if let Some(ref inherited) = *self.inherited_uncensor_policy.read() {
                    if !inherited.enabled {
                        return Vec::new();
                    }
                    let mut out = Vec::new();
                    append_unique(&mut out, &inherited.manifest_urls);
                    append_unique(&mut out, &self.configured_uncensor_manifests);
                    out
                } else {
                    let mut out = Vec::new();
                    append_unique(&mut out, &self.configured_uncensor_manifests);
                    let local = self
                        .state
                        .read()
                        .settings
                        .modules
                        .effective_uncensor_manifest_urls();
                    append_unique(&mut out, &local);
                    out
                }
            }
        }
    }

    /// Effective per-track Yandex catalog override (`replacement_id`, optional label),
    /// respecting `uncensor_mode` and any in-memory Connect-inherited policy.
    pub(crate) fn effective_uncensor_track_override(
        &self,
        track_id: &str,
    ) -> (Option<String>, Option<String>) {
        match self.uncensor_mode {
            crate::UncensorInheritanceMode::ForceOff => (None, None),
            crate::UncensorInheritanceMode::ForceOn => {
                let st = self.state.read();
                (
                    st.settings
                        .modules
                        .uncensor_track_overrides
                        .get(track_id)
                        .cloned(),
                    st.settings
                        .modules
                        .uncensor_track_override_labels
                        .get(track_id)
                        .cloned(),
                )
            }
            crate::UncensorInheritanceMode::Inherit => {
                if let Some(ref inherited) = *self.inherited_uncensor_policy.read() {
                    (inherited.track_overrides.get(track_id).cloned(), None)
                } else {
                    let st = self.state.read();
                    (
                        st.settings
                            .modules
                            .uncensor_track_overrides
                            .get(track_id)
                            .cloned(),
                        st.settings
                            .modules
                            .uncensor_track_override_labels
                            .get(track_id)
                            .cloned(),
                    )
                }
            }
        }
    }

    /// Build a sanitized [`ConnectUncensorPolicy`] describing this device's active uncensor
    /// configuration for Noctune Connect (`StateSnapshot`, `PlayTrackList`, `StartWave`,
    /// `SetUncensor`). Strictly strips local filesystem paths and caps sizes.
    pub fn build_connect_uncensor_policy(&self) -> ConnectUncensorPolicy {
        if self.uncensor_mode == crate::UncensorInheritanceMode::Inherit
            && self.playback_target().is_local()
        {
            let inherited_snapshot = self
                .inherited_uncensor_policy
                .read()
                .as_ref()
                .map(|p| (p.enabled, p.track_overrides.clone()));
            if let Some((enabled, track_overrides)) = inherited_snapshot {
                return ConnectUncensorPolicy {
                    enabled,
                    manifest_urls: self.effective_uncensor_manifest_urls(),
                    track_overrides,
                }
                .sanitized();
            }
        }

        let enabled = match self.uncensor_mode {
            crate::UncensorInheritanceMode::ForceOff => false,
            crate::UncensorInheritanceMode::ForceOn => true,
            crate::UncensorInheritanceMode::Inherit => {
                self.state.read().settings.modules.prefer_original_tracks
            }
        };
        let manifest_urls = if enabled {
            self.effective_uncensor_manifest_urls()
        } else {
            Vec::new()
        };
        let track_overrides = if self.uncensor_mode == crate::UncensorInheritanceMode::ForceOff {
            std::collections::BTreeMap::new()
        } else {
            let st = self.state.read();
            let mut out = std::collections::BTreeMap::new();
            // Prioritize current track and active queue tracks first so they are never evicted by cap.
            if let Some(cur) = st.current_track.as_ref()
                && let Some(rep) = st.settings.modules.uncensor_track_overrides.get(&cur.id)
            {
                out.insert(cur.id.clone(), rep.clone());
            }
            for tr in &st.queue {
                if out.len() >= noctune_connect_proto::MAX_CONNECT_UNCENSOR_OVERRIDES {
                    break;
                }
                if let Some(rep) = st.settings.modules.uncensor_track_overrides.get(&tr.id) {
                    out.entry(tr.id.clone()).or_insert_with(|| rep.clone());
                }
            }
            for (k, v) in &st.settings.modules.uncensor_track_overrides {
                if out.len() >= noctune_connect_proto::MAX_CONNECT_UNCENSOR_OVERRIDES {
                    break;
                }
                out.entry(k.clone()).or_insert_with(|| v.clone());
            }
            out
        };

        ConnectUncensorPolicy {
            enabled,
            manifest_urls,
            track_overrides,
        }
        .sanitized()
    }

    /// Snapshot of any active Connect-inherited Uncensor policy (for diagnostics/tests).
    pub fn inherited_uncensor_policy(&self) -> Option<ConnectUncensorPolicy> {
        self.inherited_uncensor_policy.read().clone()
    }

    pub(crate) fn sync_local_uncensor_change_to_connect(&self) {
        *self.inherited_uncensor_policy.write() = None;
        if self.playback_target().is_remote() {
            self.send_remote_cmd(RemotePlaybackCmd::SetUncensor {
                policy: self.build_connect_uncensor_policy(),
            });
        } else {
            self.publish_connect_state();
        }
    }

    /// Apply a remote controller's [`ConnectUncensorPolicy`] in memory without modifying local
    /// `settings.json` or local audio file overrides. Returns `true` if effective uncensor
    /// resolution changed.
    pub(crate) async fn apply_inherited_uncensor_policy(
        &self,
        policy: ConnectUncensorPolicy,
        await_manifests: bool,
    ) -> bool {
        if self.uncensor_mode != crate::UncensorInheritanceMode::Inherit {
            return false;
        }
        let clean = policy.sanitized();
        let prev_enabled = self.effective_uncensor_enabled();
        let prev_urls = self.effective_uncensor_manifest_urls();
        let prev_overrides = self
            .inherited_uncensor_policy
            .read()
            .as_ref()
            .map(|p| p.track_overrides.clone())
            .unwrap_or_else(|| {
                self.state
                    .read()
                    .settings
                    .modules
                    .uncensor_track_overrides
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect()
            });

        *self.inherited_uncensor_policy.write() = Some(clean.clone());

        let new_enabled = self.effective_uncensor_enabled();
        let new_urls = self.effective_uncensor_manifest_urls();
        let overrides_changed = prev_overrides != clean.track_overrides;
        let changed = prev_enabled != new_enabled || prev_urls != new_urls || overrides_changed;

        if changed {
            let mut c = self.uncensor_cache.write();
            c.clear();
            c.shrink_to_fit();
            drop(c);
            self.clear_preload_sync();
        }

        if !new_enabled || new_urls.is_empty() {
            self.uncensor_manifest_gen
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            *self.uncensor_manifest.write() = None;
            self.loaded_uncensor_manifest_urls.write().clear();
            {
                let mut st = self.state.write();
                clear_uncensor_ui_state(&mut st);
            }
            self.emit(CoreNotification::LibraryUpdated);
        } else {
            let already_loaded = *self.loaded_uncensor_manifest_urls.read() == new_urls
                && self.uncensor_manifest.read().is_some();
            let recently_failed = self.last_uncensor_manifest_fail.lock().as_ref().is_some_and(
                |(urls, at)| *urls == new_urls && at.elapsed() < std::time::Duration::from_secs(30),
            );
            if !already_loaded && !recently_failed {
                if await_manifests {
                    match tokio::time::timeout(
                        std::time::Duration::from_millis(1500),
                        self.reload_uncensor_manifests(false),
                    )
                    .await
                    {
                        Ok(()) => {}
                        Err(_) => {
                            *self.last_uncensor_manifest_fail.lock() =
                                Some((new_urls, std::time::Instant::now()));
                            tracing::warn!(
                                "Uncensor manifest reload timed out after 1500ms; cooling down 30s"
                            );
                        }
                    }
                } else {
                    self.reload_uncensor_manifests(false).await;
                }
            }
        }

        changed
    }

    /// Enable or disable automatic Uncensor replacement (`prefer_original_tracks`),
    /// reloading configured manifests on enable, and releasing RAM caches + reloading any
    /// auto-replaced currently playing track on disable so stale badges/audio clear immediately.
    pub fn set_uncensor_enabled(self: &Arc<Self>, enabled: bool) {
        let was_effective_enabled = self.effective_uncensor_enabled();
        let had_inherited = self.inherited_uncensor_policy.read().is_some();
        let (local_changed, auto_replaced_cur) = {
            let st = self.state.read();
            let local_changed = st.settings.modules.prefer_original_tracks != enabled;
            let auto_replaced_cur = if !enabled {
                st.current_track.as_ref().and_then(|cur| {
                    let has_manual = st.settings.modules.local_audio_overrides.contains_key(&cur.id)
                        || st
                            .settings
                            .modules
                            .uncensor_track_overrides
                            .get(&cur.id)
                            .is_some_and(|rep| rep != &cur.id);
                    (st.current_track_uncensor_badge.is_some() && !has_manual)
                        .then(|| cur.id.clone())
                })
            } else {
                None
            };
            (local_changed, auto_replaced_cur)
        };
        self.mutate_modules(|m| m.prefer_original_tracks = enabled);
        if had_inherited && !local_changed {
            self.sync_local_uncensor_change_to_connect();
        }
        if !enabled && was_effective_enabled && !local_changed && !self.effective_uncensor_enabled()
        {
            self.uncensor_manifest_gen
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            {
                let mut c = self.uncensor_cache.write();
                c.clear();
                c.shrink_to_fit();
            }
            *self.uncensor_manifest.write() = None;
            self.loaded_uncensor_manifest_urls.write().clear();
            {
                let mut st = self.state.write();
                clear_uncensor_ui_state(&mut st);
                let has_manual = st.current_track.as_ref().is_some_and(|cur| {
                    st.settings.modules.local_audio_overrides.contains_key(&cur.id)
                        || st
                            .settings
                            .modules
                            .uncensor_track_overrides
                            .get(&cur.id)
                            .is_some_and(|rep| rep != &cur.id)
                });
                if !has_manual {
                    st.current_track_uncensor_badge = None;
                }
            }
            self.clear_preload_sync();
            self.emit(CoreNotification::LibraryUpdated);
        }
        if enabled {
            let has_manifests = !self.effective_uncensor_manifest_urls().is_empty();
            if has_manifests {
                let me = self.clone();
                self.rt_handle.spawn(async move {
                    me.reload_uncensor_manifests(false).await;
                });
            }
        } else if let Some(tid) = auto_replaced_cur {
            self.reload_current_track_if_matching(&tid);
        }
    }

    pub fn set_local_audio_override(&self, track_id: String, path: String) {
        let tid = track_id.trim().to_string();
        let clean_path = path.trim().to_string();
        if tid.is_empty() || clean_path.is_empty() {
            return;
        }
        let settings_to_save = {
            let mut st = self.state.write();
            st.settings.modules.uncensor_track_overrides.remove(&tid);
            st.settings
                .modules
                .uncensor_track_override_labels
                .remove(&tid);
            st.settings
                .modules
                .local_audio_overrides
                .insert(tid.clone(), clean_path.clone());
            st.settings.clone()
        };
        self.save_settings_async_if_persistent(settings_to_save);
        self.uncensor_cache.write().remove(&tid);
        self.clear_preload_sync();
        self.emit(CoreNotification::LibraryUpdated);
        self.emit(CoreNotification::Toast(format!(
            "Локальный аудиофайл привязан: {clean_path}"
        )));
    }

    /// Bind a local audio file to `track_id` and immediately reload playback if it is currently playing.
    pub fn apply_local_audio_override(self: &Arc<Self>, track_id: String, path: String) {
        let tid = track_id.trim().to_string();
        self.set_local_audio_override(tid.clone(), path);
        self.reload_current_track_if_matching(&tid);
    }

    pub fn clear_local_audio_override(&self, track_id: &str) {
        let settings_to_save = {
            let mut st = self.state.write();
            let existed = st
                .settings
                .modules
                .local_audio_overrides
                .remove(track_id)
                .is_some();
            existed.then(|| st.settings.clone())
        };
        if let Some(settings) = settings_to_save {
            self.save_settings_async_if_persistent(settings);
            self.uncensor_cache.write().remove(track_id);
            self.clear_preload_sync();
            self.emit(CoreNotification::LibraryUpdated);
            self.emit(CoreNotification::Toast(
                "Локальная подмена аудио удалена".into(),
            ));
        }
    }

    /// Bind an explicit Yandex catalog track ID (`replacement_id`) for `track_id`, replacing
    /// any local override and immediately reloading playback if `track_id` is currently loaded.
    pub fn set_uncensor_track_override(
        self: &Arc<Self>,
        track_id: String,
        replacement_id: String,
        label: Option<String>,
    ) {
        let tid = track_id.trim().to_string();
        let rep = replacement_id.trim().to_string();
        if tid.is_empty() || rep.is_empty() {
            return;
        }
        let clean_label = label
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let settings_to_save = {
            let mut st = self.state.write();
            st.settings.modules.local_audio_overrides.remove(&tid);
            st.settings
                .modules
                .uncensor_track_overrides
                .insert(tid.clone(), rep.clone());
            if let Some(ref lbl) = clean_label {
                st.settings
                    .modules
                    .uncensor_track_override_labels
                    .insert(tid.clone(), lbl.clone());
            } else {
                st.settings
                    .modules
                    .uncensor_track_override_labels
                    .remove(&tid);
            }
            st.settings.clone()
        };
        self.save_settings_async_if_persistent(settings_to_save);
        self.uncensor_cache.write().remove(&tid);
        self.clear_preload_sync();
        self.sync_local_uncensor_change_to_connect();
        self.emit(CoreNotification::LibraryUpdated);
        let msg = if rep == tid {
            "Закреплена исходная версия трека".to_string()
        } else if let Some(lbl) = clean_label {
            format!("Применена версия: {lbl}")
        } else {
            "Выбрана оригинальная версия трека".to_string()
        };
        self.emit(CoreNotification::Toast(msg));
        self.reload_current_track_if_matching(&tid);
    }

    /// Revert a track back to its original Yandex catalog version.
    /// When `pin_original_if_auto` is true and auto-uncensor is active, pins `track_id -> track_id`
    /// so automatic replacement won't immediately substitute it again.
    pub fn revert_track_uncensor(self: &Arc<Self>, track_id: &str, pin_original_if_auto: bool) {
        let tid = track_id.trim().to_string();
        if tid.is_empty() {
            return;
        }
        let (unpinned, settings_to_save) = {
            let mut st = self.state.write();
            st.settings.modules.local_audio_overrides.remove(&tid);
            let prev_catalog = st.settings.modules.uncensor_track_overrides.remove(&tid);
            st.settings
                .modules
                .uncensor_track_override_labels
                .remove(&tid);
            let was_pinned = prev_catalog.as_deref() == Some(tid.as_str());
            if pin_original_if_auto
                && st.settings.modules.prefer_original_tracks
                && !was_pinned
            {
                st.settings
                    .modules
                    .uncensor_track_overrides
                    .insert(tid.clone(), tid.clone());
            }
            (was_pinned, st.settings.clone())
        };
        self.save_settings_async_if_persistent(settings_to_save);
        self.uncensor_cache.write().remove(&tid);
        self.clear_preload_sync();
        self.sync_local_uncensor_change_to_connect();
        self.emit(CoreNotification::LibraryUpdated);
        self.emit(CoreNotification::Toast(
            if unpinned {
                "Закрепление снято — снова работает автоподбор"
            } else {
                "Возвращена исходная версия трека"
            }
            .into(),
        ));
        self.reload_current_track_if_matching(&tid);
    }

    /// Configure the custom local audio directory (empty resets to platform default).
    pub fn set_local_audio_dir(&self, dir: String) {
        let clean = dir.trim().to_string();
        let settings_to_save = {
            let mut st = self.state.write();
            st.settings.modules.local_audio_dir = clean;
            st.settings.clone()
        };
        self.save_settings_async_if_persistent(settings_to_save);
        self.emit(CoreNotification::LibraryUpdated);
    }

    /// Number of entries currently cached in the in-memory auto-uncensor lookup cache.
    pub fn uncensor_cache_len(&self) -> usize {
        self.uncensor_cache.read().len()
    }

    /// Release the in-memory auto-uncensor search cache without touching manual overrides.
    pub fn clear_uncensor_cache(&self) {
        let mut c = self.uncensor_cache.write();
        c.clear();
        c.shrink_to_fit();
        drop(c);
        self.clear_preload_sync();
        self.emit(CoreNotification::LibraryUpdated);
        self.emit(CoreNotification::Toast(
            "Кэш автоподбора очищен".into(),
        ));
    }

    /// Remove all manual local & catalog track overrides and clear the in-memory uncensor cache.
    pub fn clear_all_uncensor_overrides(self: &Arc<Self>) {
        let (cur_affected, settings_to_save) = {
            let mut st = self.state.write();
            let cur_id = st.current_track.as_ref().map(|t| t.id.clone());
            let had_override = cur_id.as_ref().is_some_and(|id| {
                st.settings.modules.local_audio_overrides.contains_key(id)
                    || st.settings.modules.uncensor_track_overrides.contains_key(id)
            });
            st.settings.modules.local_audio_overrides.clear();
            st.settings.modules.uncensor_track_overrides.clear();
            st.settings.modules.uncensor_track_override_labels.clear();
            (had_override.then_some(cur_id).flatten(), st.settings.clone())
        };
        self.save_settings_async_if_persistent(settings_to_save);
        {
            let mut c = self.uncensor_cache.write();
            c.clear();
            c.shrink_to_fit();
        }
        self.clear_preload_sync();
        self.sync_local_uncensor_change_to_connect();
        self.emit(CoreNotification::LibraryUpdated);
        self.emit(CoreNotification::Toast(
            "Все ручные подмены треков сброшены".into(),
        ));
        if let Some(tid) = cur_affected {
            self.reload_current_track_if_matching(&tid);
        }
    }

    /// Disconnect all configured external/local replacement manifests and release manifest RAM.
    pub fn clear_all_uncensor_manifests(self: &Arc<Self>) {
        let (manifest_playing_cur, settings_to_save) = {
            let mut st = self.state.write();
            st.settings.modules.uncensor_manifest_urls.clear();
            st.settings.modules.uncensor_manifest_url.clear();
            let cur = st.current_track.as_ref().and_then(|cur| {
                let from_manifest = st
                    .current_track_uncensor_badge
                    .as_deref()
                    .is_some_and(|b| b.eq_ignore_ascii_case("UNCENSOR"));
                let has_manual = st.settings.modules.local_audio_overrides.contains_key(&cur.id)
                    || st
                        .settings
                        .modules
                        .uncensor_track_overrides
                        .get(&cur.id)
                        .is_some_and(|rep| rep != &cur.id);
                (from_manifest && !has_manual).then(|| cur.id.clone())
            });
            (cur, st.settings.clone())
        };
        self.save_settings_async_if_persistent(settings_to_save);
        self.sync_local_uncensor_change_to_connect();
        self.mark_sync_dirty();
        let still_active =
            self.effective_uncensor_enabled() && !self.effective_uncensor_manifest_urls().is_empty();
        if !still_active {
            self.uncensor_manifest_gen
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            {
                let mut st = self.state.write();
                clear_uncensor_ui_state(&mut st);
            }
            *self.uncensor_manifest.write() = None;
            self.loaded_uncensor_manifest_urls.write().clear();
            self.clear_preload_sync();
            self.emit(CoreNotification::LibraryUpdated);
            self.emit(CoreNotification::Toast("Все базы подмен отключены".into()));
            if let Some(tid) = manifest_playing_cur {
                self.reload_current_track_if_matching(&tid);
            }
            return;
        }
        self.clear_preload_sync();
        self.emit(CoreNotification::LibraryUpdated);
        let me = self.clone();
        self.rt_handle.spawn(async move {
            me.reload_uncensor_manifests(true).await;
            if let Some(tid) = manifest_playing_cur {
                let still_replaced = {
                    let st = me.state.read();
                    st.uncensor_manifest_ids.contains(&tid)
                };
                if !still_replaced {
                    me.reload_current_track_if_matching(&tid);
                }
            }
        });
    }

    /// Search Yandex Music catalog for original / explicit / alternative editions of `track`.
    pub async fn search_uncensor_candidates(
        &self,
        track: &Track,
    ) -> anyhow::Result<Vec<crate::uncensor::UncensorCandidate>> {
        let cli = self
            .client()
            .ok_or_else(|| anyhow::anyhow!("Не авторизован"))?;
        crate::uncensor::search_original_candidates(&cli, track).await
    }

    pub fn add_uncensor_manifest_url(self: &Arc<Self>, url: String) {
        let trimmed = url.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let settings_to_save = {
            let mut st = self.state.write();
            st.settings.modules.prefer_original_tracks = true;
            let mut list = st.settings.modules.effective_uncensor_manifest_urls();
            if !list.iter().any(|u| u == &trimmed) {
                list.push(trimmed);
            }
            st.settings.modules.uncensor_manifest_urls = list;
            st.settings.modules.uncensor_manifest_url.clear();
            st.settings.clone()
        };
        self.save_settings_async_if_persistent(settings_to_save);
        self.clear_preload_sync();
        self.sync_local_uncensor_change_to_connect();
        self.mark_sync_dirty();
        self.emit(CoreNotification::LibraryUpdated);
        let me = self.clone();
        self.rt_handle.spawn(async move {
            me.reload_uncensor_manifests(true).await;
        });
    }

    pub fn remove_uncensor_manifest_url(self: &Arc<Self>, url: &str) {
        let target = url.trim().to_string();
        let (manifest_playing_cur, settings_to_save) = {
            let mut st = self.state.write();
            let mut list = st.settings.modules.effective_uncensor_manifest_urls();
            list.retain(|u| u != &target);
            st.settings.modules.uncensor_manifest_urls = list;
            st.settings.modules.uncensor_manifest_url.clear();
            let cur_from_manifest = st.current_track.as_ref().and_then(|cur| {
                let from_manifest = st
                    .current_track_uncensor_badge
                    .as_deref()
                    .is_some_and(|b| b.eq_ignore_ascii_case("UNCENSOR"));
                let has_manual = st.settings.modules.local_audio_overrides.contains_key(&cur.id)
                    || st
                        .settings
                        .modules
                        .uncensor_track_overrides
                        .get(&cur.id)
                        .is_some_and(|rep| rep != &cur.id);
                (from_manifest && !has_manual).then(|| cur.id.clone())
            });
            (cur_from_manifest, st.settings.clone())
        };
        self.save_settings_async_if_persistent(settings_to_save);
        self.sync_local_uncensor_change_to_connect();
        self.mark_sync_dirty();
        let still_active =
            self.effective_uncensor_enabled() && !self.effective_uncensor_manifest_urls().is_empty();
        if !still_active {
            self.uncensor_manifest_gen
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            {
                let mut st = self.state.write();
                clear_uncensor_ui_state(&mut st);
            }
            *self.uncensor_manifest.write() = None;
            self.loaded_uncensor_manifest_urls.write().clear();
            self.clear_preload_sync();
            self.emit(CoreNotification::LibraryUpdated);
            self.emit(CoreNotification::Toast("Листы подмен отключены".into()));
            if let Some(tid) = manifest_playing_cur {
                self.reload_current_track_if_matching(&tid);
            }
            return;
        }
        self.clear_preload_sync();
        self.emit(CoreNotification::LibraryUpdated);
        let me = self.clone();
        self.rt_handle.spawn(async move {
            me.reload_uncensor_manifests(true).await;
            if let Some(tid) = manifest_playing_cur {
                let still_replaced = {
                    let st = me.state.read();
                    st.uncensor_manifest_ids.contains(&tid)
                };
                if !still_replaced {
                    me.reload_current_track_if_matching(&tid);
                }
            }
        });
    }

    pub fn set_uncensor_external_warn_acked(&self, acked: bool) {
        let settings_to_save = {
            let mut st = self.state.write();
            st.settings.modules.uncensor_external_warn_acked = acked;
            st.settings.clone()
        };
        self.save_settings_async_if_persistent(settings_to_save);
    }

    pub async fn reload_uncensor_manifests(&self, notify_toast: bool) {
        let my_gen = self
            .uncensor_manifest_gen
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1;
        let enabled = self.effective_uncensor_enabled();
        let urls = self.effective_uncensor_manifest_urls();
        if !enabled || urls.is_empty() {
            *self.uncensor_manifest.write() = None;
            self.loaded_uncensor_manifest_urls.write().clear();
            {
                let mut st = self.state.write();
                clear_uncensor_ui_state(&mut st);
            }
            self.emit(CoreNotification::LibraryUpdated);
            if notify_toast && urls.is_empty() {
                self.emit(CoreNotification::Toast("Листы подмен очищены".into()));
            }
            return;
        }
        let (merged, statuses) = crate::uncensor::load_manifests(&self.http, &urls).await;
        // Guard against a newer reload/clear/toggle superseding this in-flight download.
        let still_current = self
            .uncensor_manifest_gen
            .load(std::sync::atomic::Ordering::Acquire)
            == my_gen
            && self.effective_uncensor_enabled()
            && self.effective_uncensor_manifest_urls() == urls;
        if !still_current {
            return;
        }
        let total = merged.unique_track_count();
        let albums_count = merged.restored_album_count();
        let lyrics_count = merged.restored_lyrics_count();
        let has_content = merged.has_any_content();
        let ok_count = statuses.iter().filter(|s| s.error.is_none()).count();
        let err_count = statuses.len().saturating_sub(ok_count);
        let ui_statuses: Vec<(String, usize, Option<String>)> = statuses
            .into_iter()
            .map(|s| (s.url, s.track_count, s.error))
            .collect();
        let manifest_ids: std::collections::HashSet<String> = if self.is_headless_speaker {
            std::collections::HashSet::new()
        } else {
            merged
                .audio_urls
                .keys()
                .chain(merged.audio_source_ids.keys())
                .cloned()
                .collect()
        };
        if has_content {
            *self.last_uncensor_manifest_fail.lock() = None;
        } else {
            *self.last_uncensor_manifest_fail.lock() =
                Some((urls.clone(), std::time::Instant::now()));
        }
        let merged_arc = has_content.then(|| Arc::new(merged));
        *self.uncensor_manifest.write() = merged_arc.clone();
        *self.loaded_uncensor_manifest_urls.write() = urls;
        {
            let mut st = self.state.write();
            st.uncensor_manifest_count = total;
            st.uncensor_manifest_albums_count = albums_count;
            st.uncensor_manifest_lyrics_count = lyrics_count;
            st.uncensor_manifest_ids = manifest_ids;
            st.uncensor_manifest_statuses = ui_statuses;
            if let Some(ref m) = merged_arc
                && st.settings.effective_provider_mode().uses_yandex()
            {
                for tid in m.audio_urls.keys().chain(m.audio_source_ids.keys()) {
                    st.unavailable_track_ids.remove(tid);
                }
                if let Some(ref mut cur) = st.current_track
                    && !cur.is_youtube()
                {
                    m.apply_track_override(cur);
                }
                for tr in &mut st.liked_tracks {
                    if !tr.is_youtube() {
                        m.apply_track_override(tr);
                    }
                }
                for tr in &mut st.queue {
                    if !tr.is_youtube() {
                        m.apply_track_override(tr);
                    }
                }
                for tr in &mut st.history_tracks {
                    if !tr.is_youtube() {
                        m.apply_track_override(tr);
                    }
                }
            }
        }
        self.emit(CoreNotification::LibraryUpdated);
        if notify_toast {
            let mut extras = Vec::new();
            if albums_count > 0 {
                extras.push(format!("{albums_count} альб."));
            }
            if lyrics_count > 0 {
                extras.push(format!("{lyrics_count} текст."));
            }
            let extra_suffix = if extras.is_empty() {
                String::new()
            } else {
                format!(" · {}", extras.join(" · "))
            };
            let msg = if err_count > 0 && ok_count == 0 {
                format!("Не удалось загрузить листы подмен ({err_count} с ошибкой)")
            } else if err_count > 0 {
                format!(
                    "Загружено {total} треков{extra_suffix} из {ok_count} листов (ошибок: {err_count})"
                )
            } else {
                format!("Загружено {total} уник. треков{extra_suffix} из {ok_count} листов")
            };
            self.emit(CoreNotification::Toast(msg));
        }
    }

    pub async fn test_dynamic_lights(&self) {
        let (rgb, wled_url, ha_url, ha_token, ha_entity) = {
            let st = self.state.read();
            let rgb = st
                .current_track
                .as_ref()
                .map(lights::extract_track_rgb)
                .unwrap_or([255, 204, 0]);
            let m = &st.settings.modules;
            (
                rgb,
                m.wled_url.clone(),
                m.ha_url.clone(),
                m.ha_token.clone(),
                m.ha_entity.clone(),
            )
        };
        match lights::push_dynamic_lights(&self.http, &wled_url, &ha_url, &ha_token, &ha_entity, rgb)
            .await
        {
            Ok(count) => {
                self.emit(CoreNotification::Toast(format!(
                    "Подсветка обновлена (#{:02X}{:02X}{:02X}, устройств: {count})",
                    rgb[0], rgb[1], rgb[2]
                )));
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!("Ошибка подсветки: {e}")));
            }
        }
    }

    pub(crate) fn trigger_dynamic_lights_for_track(&self, track: &Track) {
        let (enabled, wled_url, ha_url, ha_token, ha_entity) = {
            let st = self.state.read();
            let m = &st.settings.modules;
            (
                m.dynamic_lights,
                m.wled_url.clone(),
                m.ha_url.clone(),
                m.ha_token.clone(),
                m.ha_entity.clone(),
            )
        };
        if !enabled {
            return;
        }
        let has_wled = !wled_url.trim().is_empty();
        let has_ha = !ha_url.trim().is_empty()
            && !ha_token.trim().is_empty()
            && !ha_entity.trim().is_empty();
        if !has_wled && !has_ha {
            return;
        }
        let rgb = lights::extract_track_rgb(track);
        let http = self.http.clone();
        self.rt_handle.spawn(async move {
            let _ =
                lights::push_dynamic_lights(&http, &wled_url, &ha_url, &ha_token, &ha_entity, rgb)
                    .await;
        });
    }

    pub(crate) fn build_jam_sync_msg(&self) -> JamWireMessage {
        let position_secs = self.live_position_secs();
        let st = self.state.read();
        JamWireMessage::SyncState {
            track: st.current_track.clone(),
            position_secs,
            is_playing: st.is_playing,
            queue: st.queue.clone(),
            queue_index: st.queue_index,
            sent_at_ms: chrono::Utc::now().timestamp_millis(),
        }
    }

    /// Starts the default global free Hybrid room, returning `NOCT-XXXX-XXXX` on success.
    pub fn start_jam_host(self: &Arc<Self>) -> Option<String> {
        let settings_to_save = {
            let mut st = self.state.write();
            if !st.settings.modules.jam_enabled {
                st.settings.modules.jam_enabled = true;
                Some(st.settings.clone())
            } else {
                None
            }
        };
        if let Some(settings) = settings_to_save {
            self.save_settings_async_if_persistent(settings);
        }
        let initial = self.build_jam_sync_msg();
        match self
            .jam
            .start_hybrid_host(&self.rt_handle, initial, self.jam_event_tx.clone())
        {
            Ok(snap) => {
                let code = snap.room_code.clone();
                self.state.write().jam = snap.clone();
                self.emit(CoreNotification::JamUpdated(snap));
                Some(code)
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!(
                    "Не удалось создать Jam-комнату: {e}"
                )));
                None
            }
        }
    }

    /// Starts a local-network Jam host on the configured `jam_port`.
    pub fn start_jam_lan_host(self: &Arc<Self>) {
        let (port, settings_to_save) = {
            let mut st = self.state.write();
            let settings_to_save = if !st.settings.modules.jam_enabled {
                st.settings.modules.jam_enabled = true;
                Some(st.settings.clone())
            } else {
                None
            };
            (st.settings.modules.jam_port, settings_to_save)
        };
        if let Some(settings) = settings_to_save {
            self.save_settings_async_if_persistent(settings);
        }
        let initial = self.build_jam_sync_msg();
        match self
            .jam
            .start_host(&self.rt_handle, port, initial, self.jam_event_tx.clone())
        {
            Ok(snap) => {
                self.state.write().jam = snap.clone();
                self.emit(CoreNotification::JamUpdated(snap.clone()));
                self.emit(CoreNotification::Toast(format!(
                    "Локальный Jam запущен: {}",
                    snap.room_url
                )));
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!(
                    "Не удалось запустить локальный Jam: {e}"
                )));
            }
        }
    }

    pub fn join_jam_room(self: &Arc<Self>, url_or_code: String) {
        let trimmed = url_or_code.trim().to_string();
        if trimmed.is_empty() {
            self.emit(CoreNotification::Toast(
                "Введи код комнаты (NOCT-XXXX-XXXX) или адрес локальной комнаты".into(),
            ));
            return;
        }
        let settings_to_save = {
            let mut st = self.state.write();
            st.settings.modules.jam_enabled = true;
            st.settings.modules.jam_last_url = trimmed.clone();
            st.settings.clone()
        };
        self.save_settings_async_if_persistent(settings_to_save);
        self.jam
            .join_guest(&self.rt_handle, trimmed, self.jam_event_tx.clone());
        let snap = self.jam.snapshot();
        self.state.write().jam = snap.clone();
        self.emit(CoreNotification::JamUpdated(snap));
    }

    pub fn stop_jam(&self) {
        self.jam.stop();
        let snap = self.jam.snapshot();
        self.state.write().jam = snap.clone();
        self.emit(CoreNotification::JamUpdated(snap));
    }

    pub fn jam_guest_add_track(&self, track: Track) {
        self.jam.send_guest_add_track(track);
    }

    pub(crate) fn broadcast_jam_state_if_host(&self) {
        if self.jam.snapshot().role == JamRole::Host {
            *self.jam_last_heartbeat_at.write() = Some(std::time::Instant::now());
            self.jam.broadcast_host_state(self.build_jam_sync_msg());
        }
    }

    pub(crate) async fn handle_jam_event(self: &Arc<Self>, ev: jam::JamIncomingEvent) {
        match ev {
            jam::JamIncomingEvent::SnapshotChanged(snap) => {
                let peer_joined_host = {
                    let mut st = self.state.write();
                    let prev_peers = st.jam.peer_count;
                    st.jam = snap.clone();
                    snap.role == JamRole::Host && snap.peer_count > prev_peers
                };
                self.emit(CoreNotification::JamUpdated(snap));
                if peer_joined_host {
                    self.broadcast_jam_state_if_host();
                }
            }
            jam::JamIncomingEvent::GuestAddedTrack(track) => {
                let title = track.display_title();
                let is_next = {
                    let mut st = self.state.write();
                    st.push_queue_track(track);
                    st.queue_revision = st.queue_revision.wrapping_add(1);
                    st.queue.len() == st.queue_index + 2
                };
                if is_next {
                    self.clear_preload_sync();
                    self.maybe_preload_next().await;
                }
                self.emit(CoreNotification::Toast(format!(
                    "Jam: гость добавил «{title}»"
                )));
                self.broadcast_jam_state_if_host();
            }
            jam::JamIncomingEvent::StateSynced {
                track,
                position_secs,
                is_playing,
                queue,
                queue_index,
                received_at,
            } => {
                let position_secs = if position_secs.is_finite() {
                    position_secs.max(0.0)
                } else {
                    0.0
                };
                let is_remote = self.playback_target().is_remote();
                let queue_age = if is_playing {
                    received_at.elapsed().as_secs_f64()
                } else {
                    0.0
                };
                let target_pos = position_secs + queue_age;
                let (cur_track_id, cur_playing) = {
                    let st = self.state.read();
                    (
                        st.current_track.as_ref().map(|t| t.id.clone()),
                        st.is_playing,
                    )
                };
                let target_track_id = track.as_ref().map(|t| t.id.clone());

                if target_track_id != cur_track_id {
                    if let Some(t) = track {
                        let (new_queue, new_idx) = if !queue.is_empty() {
                            let clamped = queue_index.min(queue.len() - 1);
                            if queue[clamped].id == t.id {
                                (queue, clamped)
                            } else if let Some(found) = queue.iter().position(|q| q.id == t.id) {
                                (queue, found)
                            } else {
                                (vec![t], 0)
                            }
                        } else {
                            (vec![t], 0)
                        };
                        if is_remote {
                            let ctx = self.active_playback_context.read().clone();
                            self.send_remote_play_track_list(
                                &new_queue,
                                new_idx,
                                false,
                                false,
                                false,
                                ctx,
                            );
                            if target_pos > 0.0 {
                                let clamped_ms =
                                    (target_pos.min((i64::MAX / 1000) as f64) * 1000.0).round()
                                        as u64;
                                self.send_remote_cmd(RemotePlaybackCmd::Seek {
                                    position_ms: clamped_ms,
                                });
                            }
                            if !is_playing {
                                self.send_remote_cmd(RemotePlaybackCmd::Pause);
                            }
                            return;
                        }
                        *self.rotor.write() = None;
                        {
                            let mut st = self.state.write();
                            st.wave_active = false;
                            st.wave_generative_active = false;
                            st.set_queue_with_fresh_ids(new_queue);
                            st.queue_index = new_idx;
                            st.queue_revision = st.queue_revision.wrapping_add(1);
                        }
                        self.play_current_index_at(is_playing, target_pos).await;
                        // Compensate for guest track download / decoder startup time so both
                        // listeners land on the exact same beat without an intro lag!
                        if is_playing {
                            let total_elapsed = received_at.elapsed().as_secs_f64();
                            if (total_elapsed - queue_age) >= 0.25 {
                                self.seek_secs_internal(position_secs + total_elapsed).await;
                            }
                        }
                    } else if is_remote {
                        self.send_remote_cmd(RemotePlaybackCmd::Stop);
                    } else {
                        self.stop();
                    }
                } else if is_remote {
                    if is_playing && !cur_playing {
                        self.send_remote_cmd(RemotePlaybackCmd::Play);
                    } else if !is_playing && cur_playing {
                        self.send_remote_cmd(RemotePlaybackCmd::Pause);
                    }
                    let expected_pos = if is_playing {
                        position_secs + received_at.elapsed().as_secs_f64()
                    } else {
                        position_secs
                    };
                    let cur_pos = self.live_position_secs();
                    let threshold = if is_playing { 0.55 } else { 0.20 };
                    if expected_pos.is_finite() && (cur_pos - expected_pos).abs() >= threshold {
                        let clamped_ms =
                            (expected_pos.clamp(0.0, (i64::MAX / 1000) as f64) * 1000.0).round()
                                as u64;
                        self.send_remote_cmd(RemotePlaybackCmd::Seek {
                            position_ms: clamped_ms,
                        });
                    }
                } else {
                    let mut next_changed = false;
                    if !queue.is_empty() {
                        let clamped_idx = queue_index.min(queue.len() - 1);
                        let mut st = self.state.write();
                        let old_next_id = st
                            .queue
                            .get(st.queue_index + 1)
                            .map(|t| t.id.clone());
                        let new_next_id = queue.get(clamped_idx + 1).map(|t| t.id.clone());
                        let queue_changed = st.queue_index != clamped_idx
                            || st.queue.len() != queue.len()
                            || st
                                .queue
                                .iter()
                                .zip(queue.iter())
                                .any(|(a, b)| a.id != b.id);
                        if queue_changed {
                            st.set_queue_with_fresh_ids(queue);
                            st.queue_index = clamped_idx;
                            st.queue_revision = st.queue_revision.wrapping_add(1);
                            next_changed = old_next_id != new_next_id;
                        }
                    }
                    if next_changed {
                        self.maybe_preload_next().await;
                    }
                    if is_playing && !cur_playing {
                        self.play_internal();
                    } else if !is_playing && cur_playing {
                        self.pause_internal();
                    }
                    let load_busy = self
                        .loading_inflight
                        .load(std::sync::atomic::Ordering::Acquire)
                        > 0;
                    if !load_busy {
                        let expected_pos = if is_playing {
                            position_secs + received_at.elapsed().as_secs_f64()
                        } else {
                            position_secs
                        };
                        let cur_pos = self.live_position_secs();
                        let threshold = if is_playing { 0.55 } else { 0.20 };
                        if (cur_pos - expected_pos).abs() >= threshold {
                            self.seek_secs_internal(expected_pos).await;
                        }
                    }
                }
            }
            jam::JamIncomingEvent::Error(msg) => {
                self.emit(CoreNotification::Toast(format!("Jam: {msg}")));
            }
        }
    }

    pub async fn combine_playlists(
        self: &Arc<Self>,
        owner_a: u64,
        kind_a: u64,
        owner_b: u64,
        kind_b: u64,
        mode: CombineMode,
        save_title: Option<String>,
    ) {
        let cli_opt = self.client();
        if (owner_a != 0 || owner_b != 0) && cli_opt.is_none() {
            self.emit(CoreNotification::Toast("Сначала войди в аккаунт".into()));
            return;
        }

        let load_playlist = |owner: u64, kind: u64| {
            let cli_c = cli_opt.clone();
            async move {
                if owner == 0 {
                    return self
                        .resolve_yt_or_hybrid_playlist_with_client(self.yt.client(), kind)
                        .await
                        .map_err(|e| anyhow::anyhow!(e));
                }
                let Some(cli) = cli_c else {
                    anyhow::bail!("Сначала войди в аккаунт");
                };
                cli.get_playlist(owner, kind).await
            }
        };

        let (res_a, res_b) = tokio::join!(
            load_playlist(owner_a, kind_a),
            load_playlist(owner_b, kind_b),
        );
        let pl_a = match res_a {
            Ok(p) => p,
            Err(e) => {
                self.emit(CoreNotification::Toast(format!(
                    "Не удалось загрузить плейлист A: {e}"
                )));
                return;
            }
        };
        let pl_b = match res_b {
            Ok(p) => p,
            Err(e) => {
                self.emit(CoreNotification::Toast(format!(
                    "Не удалось загрузить плейлист B: {e}"
                )));
                return;
            }
        };

        let tracks_a: Vec<Track> = pl_a.tracks.into_iter().filter_map(|i| i.track).collect();
        let tracks_b: Vec<Track> = pl_b.tracks.into_iter().filter_map(|i| i.track).collect();
        let combined = compute_combined_tracks(tracks_a, tracks_b, mode);

        if combined.is_empty() {
            self.emit(CoreNotification::Toast(
                "Результат объединения плейлистов пуст".into(),
            ));
            return;
        }

        let count = combined.len();
        let save_clean = save_title
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());

        if let Some(clean) = save_clean {
            let needs_hybrid = combined.iter().any(Track::is_youtube)
                || owner_a == 0
                || owner_b == 0
                || cli_opt.is_none();
            if needs_hybrid {
                let id = format!("hybrid:{}", Uuid::new_v4().simple());
                let kind = noctune_cache::fnv1a_64_nonzero(&id);
                let cover_url = combined.first().and_then(|t| t.cover_url(300));
                let rec = noctune_cache::HybridPlaylistRecord {
                    id,
                    kind,
                    title: clean.clone(),
                    description: Some("Объединённый гибридный плейлист".to_string()),
                    cover_url,
                    source_yt_playlist_id: None,
                    tracks: combined,
                    updated_at: Utc::now().timestamp(),
                };
                match self.cache.save_hybrid_playlist(&rec) {
                    Ok(saved) => {
                        let pl = saved.to_playlist();
                        self.upsert_hybrid_playlist_in_state(&pl);
                        self.mark_sync_dirty();
                        self.sync_mobile_browse_tree();
                        self.emit(CoreNotification::PlaylistLoaded(pl));
                        self.emit(CoreNotification::LibraryUpdated);
                        self.emit(CoreNotification::Toast(format!(
                            "Гибридный плейлист «{clean}» сохранён ({count} треков)"
                        )));
                    }
                    Err(e) => {
                        self.emit(CoreNotification::Toast(format!(
                            "Не удалось сохранить гибридный плейлист: {e}"
                        )));
                    }
                }
                return;
            }

            let Some(cli) = cli_opt else {
                self.emit(CoreNotification::Toast("Сначала войди в аккаунт".into()));
                return;
            };
            match cli.create_playlist(&clean, "private").await {
                Ok(mut pl) => {
                    let mut inserted = 0usize;
                    let mut batch_failed = false;
                    for chunk in combined.chunks(50) {
                        let refs: Vec<(&str, Option<&str>)> = chunk
                            .iter()
                            .map(|t| (t.id.as_str(), t.album_id()))
                            .collect();
                        match cli
                            .playlist_add_tracks_batch(pl.kind, pl.revision, &refs, inserted)
                            .await
                        {
                            Ok(updated) => {
                                pl = updated;
                                inserted += chunk.len();
                            }
                            Err(e) => {
                                batch_failed = true;
                                self.emit(CoreNotification::Toast(format!(
                                    "Сохранено {inserted} треков, затем ошибка: {e}"
                                )));
                                break;
                            }
                        }
                    }
                    self.sync_library().await;
                    self.emit(CoreNotification::PlaylistLoaded(pl));
                    if !batch_failed {
                        self.emit(CoreNotification::Toast(format!(
                            "Плейлист «{clean}» сохранён ({inserted} треков)"
                        )));
                    }
                    return;
                }
                Err(e) => {
                    self.emit(CoreNotification::Toast(format!(
                        "Не удалось создать плейлист: {e}"
                    )));
                    return;
                }
            }
        }

        self.play_queue(combined, 0, false).await;
        self.emit(CoreNotification::Toast(format!(
            "Запущено объединённых треков: {count}"
        )));
    }

    pub fn export_backup_to_downloads(&self) -> Result<PathBuf> {
        let (mut settings, track_tags, track_ratings) = {
            let st = self.state.read();
            (
                st.settings.clone(),
                st.track_tags.clone(),
                st.track_ratings.clone(),
            )
        };
        // Never write secrets or session credentials in plaintext to a portable Downloads backup.
        settings.modules.ha_token.clear();
        settings.yt_music.cookie_header.clear();
        settings.yt_music.oauth_token.clear();
        settings.yt_music.account_name.clear();
        settings.yt_music.account_handle.clear();
        settings.yt_music.account_avatar_url.clear();
        settings.yt_music.account_is_premium = false;
        let backup = NoctuneBackup {
            version: 1,
            exported_at: Utc::now().timestamp(),
            settings,
            track_tags,
            track_ratings,
        };
        let dir = dirs::download_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(noctune_cache::data_dir);
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("Failed to create backup directory {}", dir.display()))?;
        let filename = format!(
            "noctune-backup-{}.json",
            Local::now().format("%Y%m%d-%H%M%S")
        );
        let path = dir.join(filename);
        let json = serde_json::to_string_pretty(&backup)?;
        std::fs::write(&path, json)
            .with_context(|| format!("Failed to write backup file {}", path.display()))?;
        self.emit(CoreNotification::Toast(format!(
            "Бэкап сохранён: {}",
            path.display()
        )));
        Ok(path)
    }

    pub fn import_backup_from_path(self: &Arc<Self>, path: PathBuf) -> Result<()> {
        let prev_mode = self.provider_mode();
        let raw = std::fs::read_to_string(&path)
            .with_context(|| format!("Failed to read backup file {}", path.display()))?;
        let mut backup: NoctuneBackup =
            serde_json::from_str(&raw).context("Invalid Noctune backup JSON")?;

        let vol = if cfg!(any(target_os = "android", target_os = "ios")) {
            backup.settings.mobile_audio_profile = backup.settings.mobile_audio_profile.max(1);
            1.0
        } else {
            backup.settings.volume.clamp(0.0, 1.0)
        };
        backup.settings.volume = vol;

        // Preserve active secrets and session credentials when restoring a redacted backup.
        {
            let st = self.state.read();
            let cur = &st.settings;
            let backup_yt_redacted = backup.settings.yt_music.cookie_header.is_empty()
                && backup.settings.yt_music.oauth_token.is_empty();
            if backup.settings.modules.ha_token.is_empty() && !cur.modules.ha_token.is_empty() {
                backup.settings.modules.ha_token = cur.modules.ha_token.clone();
            }
            if backup.settings.yt_music.cookie_header.is_empty()
                && !cur.yt_music.cookie_header.is_empty()
            {
                backup.settings.yt_music.cookie_header = cur.yt_music.cookie_header.clone();
            }
            if backup.settings.yt_music.oauth_token.is_empty()
                && !cur.yt_music.oauth_token.is_empty()
            {
                backup.settings.yt_music.oauth_token = cur.yt_music.oauth_token.clone();
            }
            if backup.settings.yt_music.account_name.is_empty()
                && !cur.yt_music.account_name.is_empty()
            {
                backup.settings.yt_music.account_name = cur.yt_music.account_name.clone();
            }
            if backup.settings.yt_music.account_handle.is_empty()
                && !cur.yt_music.account_handle.is_empty()
            {
                backup.settings.yt_music.account_handle = cur.yt_music.account_handle.clone();
            }
            if backup.settings.yt_music.account_avatar_url.is_empty()
                && !cur.yt_music.account_avatar_url.is_empty()
            {
                backup.settings.yt_music.account_avatar_url =
                    cur.yt_music.account_avatar_url.clone();
            }
            if backup_yt_redacted {
                backup.settings.yt_music.account_is_premium = cur.yt_music.account_is_premium;
            }
        }

        self.cache
            .import_tags_and_ratings(&backup.track_tags, &backup.track_ratings)?;
        backup.settings.save()?;

        let tagify_enabled = backup.settings.modules.tagify;
        let prefer_original = backup.settings.modules.prefer_original_tracks;
        let (reloaded_tags, reloaded_ratings) = if tagify_enabled {
            (self.cache.load_all_tags(), self.cache.load_all_ratings())
        } else {
            (HashMap::new(), HashMap::new())
        };

        let dj_style = DjTransitionStyle::from_str_id(&backup.settings.dj_style);
        let dj_set_mode = DjSetMode::from_str_id(&backup.settings.dj_set_mode);
        let dj_transition_secs = backup.settings.dj_transition_secs.clamp(4.0, 16.0);
        let dj_cfg = DjConfig {
            enabled: backup.settings.dj_enabled,
            style: dj_style,
            set_mode: dj_set_mode,
            transition_secs: dj_transition_secs,
            beatmatch: backup.settings.dj_beatmatch,
        };

        let muted = backup.settings.muted;
        let eq = backup.settings.eq.clone();
        let norm = backup.settings.normalization;
        let crossfade = backup.settings.crossfade_secs.clamp(0.0, 10.0);
        let discord_enabled = backup.settings.discord_rpc_enabled;
        let macos_widget = backup.settings.macos_menubar_widget;

        let uncensor_changed = {
            let mut st = self.state.write();
            let prev_uncensor = st.settings.modules.prefer_original_tracks;
            let prev_urls = st.settings.modules.effective_uncensor_manifest_urls();
            let prev_overrides = st.settings.modules.uncensor_track_overrides.clone();
            st.volume = vol;
            st.muted = muted;
            st.shuffle = backup.settings.shuffle;
            st.smart_shuffle = backup.settings.smart_shuffle;
            st.repeat = backup.settings.repeat;
            st.dj_enabled = backup.settings.dj_enabled;
            st.dj_style = dj_style;
            st.dj_set_mode = dj_set_mode;
            st.dj_transition_secs = dj_transition_secs;
            st.dj_beatmatch = backup.settings.dj_beatmatch;
            st.wave_incognito = backup.settings.wave_incognito;
            st.wave_ai_reduced = backup.settings.wave_ai_reduced;
            if tagify_enabled {
                st.track_tags = reloaded_tags;
                st.track_ratings = reloaded_ratings;
            } else {
                st.track_tags.clear();
                st.track_tags.shrink_to_fit();
                st.track_ratings.clear();
                st.track_ratings.shrink_to_fit();
            }
            st.settings = backup.settings;
            let new_urls = st.settings.modules.effective_uncensor_manifest_urls();
            prev_uncensor != prefer_original
                || prev_urls != new_urls
                || prev_overrides != st.settings.modules.uncensor_track_overrides
        };

        let had_inherited = self.inherited_uncensor_policy.read().is_some();
        if uncensor_changed || had_inherited {
            self.sync_local_uncensor_change_to_connect();
        }
        if !self.effective_uncensor_enabled() {
            self.uncensor_manifest_gen
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            {
                let mut c = self.uncensor_cache.write();
                c.clear();
                c.shrink_to_fit();
            }
            *self.uncensor_manifest.write() = None;
            self.loaded_uncensor_manifest_urls.write().clear();
            {
                let mut st = self.state.write();
                clear_uncensor_ui_state(&mut st);
                let has_manual = st.current_track.as_ref().is_some_and(|cur| {
                    st.settings.modules.local_audio_overrides.contains_key(&cur.id)
                        || st
                            .settings
                            .modules
                            .uncensor_track_overrides
                            .get(&cur.id)
                            .is_some_and(|rep| rep != &cur.id)
                });
                if !has_manual {
                    st.current_track_uncensor_badge = None;
                }
            }
        } else if prefer_original || uncensor_changed {
            {
                let mut c = self.uncensor_cache.write();
                c.clear();
                c.shrink_to_fit();
            }
            let me = Arc::clone(self);
            self.rt_handle.spawn(async move {
                me.reload_uncensor_manifests(false).await;
            });
        }

        self.audio.send(AudioCommand::SetVolume(vol));
        self.audio.send(AudioCommand::SetMuted(muted));
        self.audio.send(AudioCommand::SetEq(eq));
        self.audio.send(AudioCommand::SetNormalization(norm));
        self.audio.send(AudioCommand::SetCrossfadeSecs(crossfade));
        self.audio.send(AudioCommand::SetDjConfig(dj_cfg));
        self.os_media.set_menubar_widget_enabled(macos_widget);
        self.discord.set_enabled(discord_enabled);
        self.clear_preload_sync();
        self.sync_audio_spectrum_needed();
        self.sync_yt_service_from_settings();

        let new_mode = self.provider_mode();
        if new_mode != prev_mode {
            let mode_gen = self
                .provider_mode_gen
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
                + 1;
            *self.yt_wave_state.write() = crate::YtWaveSessionState::default();
            self.yt_search_continuations.write().clear();
            self.filter_state_for_provider_mode(new_mode);
            let me = Arc::clone(self);
            self.rt_handle.spawn(async move {
                me.set_provider_mode_transition(prev_mode, new_mode, mode_gen)
                    .await;
            });
        }

        self.sync_mobile_browse_tree();
        self.emit(CoreNotification::LibraryUpdated);
        self.emit(CoreNotification::Toast(
            "Бэкап Noctune успешно восстановлен".into(),
        ));
        Ok(())
    }
}

pub(crate) fn compute_combined_tracks(
    tracks_a: Vec<Track>,
    tracks_b: Vec<Track>,
    mode: CombineMode,
) -> Vec<Track> {
    match mode {
        CombineMode::Union => {
            let mut seen = HashSet::new();
            let mut out = Vec::with_capacity(tracks_a.len() + tracks_b.len());
            for tr in tracks_a.into_iter().chain(tracks_b) {
                if !tr.id.is_empty() && seen.insert(tr.id.clone()) {
                    out.push(tr);
                }
            }
            out
        }
        CombineMode::Intersect => {
            let b_ids: HashSet<String> = tracks_b.into_iter().map(|t| t.id).collect();
            let mut seen = HashSet::new();
            let mut out = Vec::new();
            for tr in tracks_a {
                if !tr.id.is_empty() && b_ids.contains(&tr.id) && seen.insert(tr.id.clone()) {
                    out.push(tr);
                }
            }
            out
        }
        CombineMode::Difference => {
            let b_ids: HashSet<String> = tracks_b.into_iter().map(|t| t.id).collect();
            let mut seen = HashSet::new();
            let mut out = Vec::new();
            for tr in tracks_a {
                if !tr.id.is_empty() && !b_ids.contains(&tr.id) && seen.insert(tr.id.clone()) {
                    out.push(tr);
                }
            }
            out
        }
    }
}

#[derive(Default)]
struct ArtistLookup {
    id: Option<String>,
    portrait: Option<String>,
    track_cover: Option<String>,
}

fn build_holiday_tree_candidates(
    events: &[noctune_cache::PlayEventRecord],
    liked_artists: &[noctune_api::Artist],
    liked_tracks: &[Track],
    history_tracks: &[Track],
    queue: &[Track],
    limit: usize,
) -> (Vec<crate::HolidayTreeArtist>, Vec<bool>) {
    if limit == 0 {
        return (Vec::new(), Vec::new());
    }
    let mut meta: HashMap<String, ArtistLookup> = HashMap::new();
    for artist in liked_artists {
        let key = artist.name.trim().to_lowercase();
        if key.is_empty() {
            continue;
        }
        let entry = meta.entry(key).or_default();
        if entry.id.is_none() && !artist.id.is_empty() {
            entry.id = Some(artist.id.clone());
        }
        if entry.portrait.is_none() {
            entry.portrait = artist.cover_url(200);
        }
    }
    for track in liked_tracks
        .iter()
        .chain(history_tracks.iter())
        .chain(queue.iter())
    {
        let fallback_cover = track.cover_url(200);
        for artist in &track.artists {
            let key = artist.name.trim().to_lowercase();
            if key.is_empty() {
                continue;
            }
            let entry = meta.entry(key).or_default();
            if entry.id.is_none() && !artist.id.is_empty() {
                entry.id = Some(artist.id.clone());
            }
            if entry.portrait.is_none() {
                entry.portrait = artist.cover_url(200);
            }
            if entry.track_cover.is_none() {
                entry.track_cover = fallback_cover.clone();
            }
        }
    }

    let mut out = Vec::with_capacity(limit);
    let mut needs_portrait = Vec::with_capacity(limit);
    let mut seen: HashSet<String> = HashSet::new();

    let push_candidate = |name: String,
                          plays: u32,
                          from_history: bool,
                          out: &mut Vec<crate::HolidayTreeArtist>,
                          needs_portrait: &mut Vec<bool>,
                          seen: &mut HashSet<String>| {
        let trimmed = name.trim();
        let key = trimmed.to_lowercase();
        if key.is_empty() || !seen.insert(key.clone()) {
            return;
        }
        let lookup = meta.get(&key);
        let artist_id = lookup.and_then(|l| l.id.clone()).unwrap_or_default();
        let portrait = lookup.and_then(|l| l.portrait.clone());
        let has_portrait = portrait.is_some();
        let cover_url = portrait.or_else(|| lookup.and_then(|l| l.track_cover.clone()));
        out.push(crate::HolidayTreeArtist {
            artist_id,
            name: trimmed.to_string(),
            cover_url,
            plays,
            from_history,
        });
        needs_portrait.push(!has_portrait);
    };

    // 1. Primary source: actual listening history (most played artists).
    let report = stats::build_stats_report(events);
    for stat in report.top_artists {
        if out.len() >= limit {
            break;
        }
        push_candidate(
            stat.artist,
            stat.plays,
            true,
            &mut out,
            &mut needs_portrait,
            &mut seen,
        );
    }

    // 2. Fallback: top artists by count of liked tracks (great for fresh installs).
    if out.len() < limit {
        let mut liked_counts: HashMap<String, (String, u32)> = HashMap::new();
        for track in liked_tracks {
            for artist in &track.artists {
                let trimmed = artist.name.trim();
                let key = trimmed.to_lowercase();
                if key.is_empty() || seen.contains(&key) {
                    continue;
                }
                let entry = liked_counts
                    .entry(key)
                    .or_insert_with(|| (trimmed.to_string(), 0));
                entry.1 += 1;
            }
        }
        let mut ranked: Vec<(String, u32)> = liked_counts.into_values().collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        for (name, count) in ranked {
            if out.len() >= limit {
                break;
            }
            push_candidate(
                name,
                count,
                false,
                &mut out,
                &mut needs_portrait,
                &mut seen,
            );
        }
    }

    // 3. Final fallback: liked artists directly.
    if out.len() < limit {
        for artist in liked_artists {
            if out.len() >= limit {
                break;
            }
            push_candidate(
                artist.name.clone(),
                0,
                false,
                &mut out,
                &mut needs_portrait,
                &mut seen,
            );
        }
    }

    (out, needs_portrait)
}

#[cfg(test)]
mod tests {
    use super::*;
    use noctune_api::Artist;

    fn make_track(id: &str, artist: &str) -> Track {
        Track {
            id: id.to_string(),
            title: format!("Track {id}"),
            artists: vec![Artist {
                id: format!("a-{artist}"),
                name: artist.to_string(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn combine_tracks_union_intersect_difference_dedupes_preserving_order() {
        let a = vec![
            make_track("1", "A"),
            make_track("2", "B"),
            make_track("2", "B"),
            make_track("3", "C"),
        ];
        let b = vec![
            make_track("2", "B"),
            make_track("4", "D"),
            make_track("3", "C"),
        ];

        let union_ids: Vec<String> = compute_combined_tracks(a.clone(), b.clone(), CombineMode::Union)
            .into_iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(union_ids, vec!["1", "2", "3", "4"]);

        let inter_ids: Vec<String> =
            compute_combined_tracks(a.clone(), b.clone(), CombineMode::Intersect)
                .into_iter()
                .map(|t| t.id)
                .collect();
        assert_eq!(inter_ids, vec!["2", "3"]);

        let diff_ids: Vec<String> = compute_combined_tracks(a, b, CombineMode::Difference)
            .into_iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(diff_ids, vec!["1"]);
    }

    #[test]
    fn trashbin_blocking_respects_toggle_track_ids_and_unicode_artist_case() {
        let mut st = PlayerUiState::default();
        st.settings.modules.trashbin = true;
        st.settings.modules.blocked_tracks = vec!["99".to_string()];
        st.settings.modules.blocked_artists = vec!["Кино".to_string(), "Spam Band".to_string()];

        assert!(PlayerCore::is_track_blocked_in_state(&st, &make_track("99", "Anyone")));
        assert!(PlayerCore::is_track_blocked_in_state(&st, &make_track("1", "кино")));
        assert!(PlayerCore::is_track_blocked_in_state(&st, &make_track("2", "SPAM BAND")));
        assert!(!PlayerCore::is_track_blocked_in_state(&st, &make_track("3", "M83")));

        st.settings.modules.trashbin = false;
        assert!(!PlayerCore::is_track_blocked_in_state(&st, &make_track("99", "Кино")));
    }

    #[test]
    fn holiday_tree_candidates_prioritize_history_and_fill_from_likes() {
        let events = vec![
            noctune_cache::PlayEventRecord {
                track_id: "1".into(),
                title: "A".into(),
                artist: "ЛСП".into(),
                duration_secs: 180.0,
                played_secs: 170.0,
                skipped: false,
                bpm: None,
                played_at: 100,
            },
            noctune_cache::PlayEventRecord {
                track_id: "2".into(),
                title: "B".into(),
                artist: "ЛСП, BOOKER".into(),
                duration_secs: 180.0,
                played_secs: 170.0,
                skipped: false,
                bpm: None,
                played_at: 200,
            },
        ];
        let liked_artists = vec![Artist {
            id: "777".into(),
            name: "ЛСП".into(),
            og_image: Some("avatars.yandex.net/get-music-content/1/lsp/%%".into()),
            ..Default::default()
        }];
        let liked_tracks = vec![
            make_track("10", "Wisp"),
            make_track("11", "Wisp"),
            make_track("12", "BOOKER"),
        ];

        let (items, needs_portrait) =
            build_holiday_tree_candidates(&events, &liked_artists, &liked_tracks, &[], &[], 4);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].name, "ЛСП");
        assert_eq!(items[0].artist_id, "777");
        assert_eq!(items[0].plays, 2);
        assert!(items[0].from_history);
        assert!(items[0].cover_url.as_deref().is_some_and(|u| u.contains("/200x200")));
        assert!(!needs_portrait[0]);

        assert_eq!(items[1].name, "BOOKER");
        assert_eq!(items[1].artist_id, "a-BOOKER");
        assert!(items[1].from_history);
        assert!(needs_portrait[1]);

        assert_eq!(items[2].name, "Wisp");
        assert_eq!(items[2].plays, 2);
        assert!(!items[2].from_history);
    }

    #[test]
    fn clear_uncensor_ui_state_releases_manifest_ids_and_statuses_memory() {
        let mut st = PlayerUiState {
            uncensor_manifest_count: 3300,
            ..Default::default()
        };
        for i in 0..500 {
            st.uncensor_manifest_ids.insert(format!("track-{i}"));
        }
        st.uncensor_manifest_statuses
            .push(("https://example.com/list_v2.json".into(), 3300, None));

        clear_uncensor_ui_state(&mut st);

        assert_eq!(st.uncensor_manifest_count, 0);
        assert!(st.uncensor_manifest_ids.is_empty());
        assert_eq!(st.uncensor_manifest_ids.capacity(), 0);
        assert!(st.uncensor_manifest_statuses.is_empty());
        assert_eq!(st.uncensor_manifest_statuses.capacity(), 0);
    }

    #[tokio::test]
    async fn uncensor_core_lifecycle_manifest_memory_release_and_local_override_resolution() {
        let (_guard, root) = crate::test_core_lock().await;
        let tmp = root.join(format!("unc-core-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();

        let (core, mut rx) = PlayerCore::start(Some("noctune_unc_test"), false)
            .await
            .unwrap();

        // 1. Write a real local v1 manifest JSON and verify loading + RAM cleanup on disable
        let manifest_path = tmp.join("test_manifest.json");
        std::fs::write(
            &manifest_path,
            r#"{"tracks":{"100":"https://example.invalid/100.mp3","200":"https://example.invalid/200.flac"}}"#,
        )
        .unwrap();
        {
            let mut st = core.state.write();
            st.settings.modules.prefer_original_tracks = true;
            st.settings.modules.uncensor_manifest_urls =
                vec![manifest_path.display().to_string()];
        }
        core.reload_uncensor_manifests(false).await;
        assert_eq!(core.state.read().uncensor_manifest_count, 2);
        assert!(core.state.read().uncensor_manifest_ids.contains("100"));
        assert!(core.uncensor_manifest.read().is_some());

        // Populate uncensor_cache & auto badge, then disable module -> badge + RAM caches must clear
        core.uncensor_cache.write().insert("100".into(), None);
        {
            let mut st = core.state.write();
            st.current_track = Some(make_track("100", "Artist"));
            st.current_track_uncensor_badge = Some("UNCENSOR".into());
        }
        assert_eq!(core.uncensor_cache_len(), 1);
        let gen_before = core
            .uncensor_manifest_gen
            .load(std::sync::atomic::Ordering::Acquire);
        core.set_uncensor_enabled(false);
        assert!(
            core.uncensor_manifest_gen
                .load(std::sync::atomic::Ordering::Acquire)
                > gen_before
        );
        assert_eq!(core.uncensor_cache_len(), 0);
        assert!(core.uncensor_manifest.read().is_none());
        {
            let st = core.state.read();
            assert!(!st.settings.modules.prefer_original_tracks);
            assert_eq!(st.uncensor_manifest_count, 0);
            assert!(st.uncensor_manifest_ids.is_empty());
            assert!(st.uncensor_manifest_statuses.is_empty());
            assert_eq!(st.current_track_uncensor_badge, None);
        }

        // Manual override badge must survive disabling prefer_original_tracks via mutate_modules
        {
            let mut st = core.state.write();
            st.settings.modules.prefer_original_tracks = true;
            st.settings
                .modules
                .uncensor_track_overrides
                .insert("100".into(), "101".into());
            st.current_track = Some(make_track("100", "Artist"));
            st.current_track_uncensor_badge = Some("EXPLICIT".into());
        }
        core.mutate_modules(|m| m.prefer_original_tracks = false);
        assert_eq!(
            core.state.read().current_track_uncensor_badge.as_deref(),
            Some("EXPLICIT")
        );
        core.clear_all_uncensor_overrides();

        // Manifest URL add/remove/clear mark sync dirty, clear preload, and emit LibraryUpdated
        let manifest_path2 = tmp.join("test_manifest_2.json");
        std::fs::write(
            &manifest_path2,
            r#"{"tracks":{"200":"https://example.invalid/200.flac"}}"#,
        )
        .unwrap();
        while rx.try_recv().is_ok() {}
        core.sync_dirty
            .store(false, std::sync::atomic::Ordering::Release);
        *core.preloaded_track_id.write() = Some("pre-1".into());
        core.add_uncensor_manifest_url(manifest_path.display().to_string());
        assert!(core.is_sync_dirty());
        assert!(core.preloaded_track_id.read().is_none());
        assert!(matches!(rx.try_recv(), Ok(CoreNotification::LibraryUpdated)));

        core.add_uncensor_manifest_url(manifest_path2.display().to_string());
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        core.sync_dirty
            .store(false, std::sync::atomic::Ordering::Release);
        *core.preloaded_track_id.write() = Some("pre-2".into());
        core.remove_uncensor_manifest_url(&manifest_path.display().to_string());
        assert!(core.is_sync_dirty());
        assert!(core.preloaded_track_id.read().is_none());

        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        core.sync_dirty
            .store(false, std::sync::atomic::Ordering::Release);
        core.clear_all_uncensor_manifests();
        assert!(core.is_sync_dirty());

        // 2. Local override pointing to a directory must NOT resolve as LOCAL
        let track = make_track("300", "The Weeknd");
        core.set_local_audio_override("300".into(), tmp.display().to_string());
        let dir_res = core.resolve_track_request(&track, false).await;
        assert!(dir_res.is_err(), "directory path must not resolve as local audio file");

        // 3. Local override using percent-encoded file:// URI must resolve as LOCAL
        let audio_file = tmp.join("Starboy Explicit.flac");
        std::fs::write(&audio_file, b"fLaC").unwrap();
        let file_uri = format!(
            "file://{}",
            audio_file.display().to_string().replace(' ', "%20")
        );
        core.set_local_audio_override("300".into(), file_uri);
        let (req, badge, unc_badge) = core.resolve_track_request(&track, false).await.unwrap();
        assert_eq!(badge, "LOCAL");
        assert_eq!(unc_badge.as_deref(), Some("LOCAL"));
        match req.media {
            noctune_audio::TrackMediaInput::LocalFile { path, codec_hint } => {
                assert_eq!(path, audio_file);
                assert_eq!(codec_hint.as_deref(), Some("flac"));
            }
            other => panic!("expected LocalFile media, got {other:?}"),
        }

        // 4. Manual catalog override -> revert with pin_original=true when auto-uncensor is ON
        core.mutate_modules(|m| m.prefer_original_tracks = true);
        core.set_uncensor_track_override("300".into(), "301".into(), Some("[E] Starboy".into()));
        assert!(!core.state.read().settings.modules.local_audio_overrides.contains_key("300"));
        assert_eq!(
            core.state.read().settings.modules.uncensor_track_overrides.get("300").map(String::as_str),
            Some("301")
        );
        core.revert_track_uncensor("300", true);
        assert_eq!(
            core.state.read().settings.modules.uncensor_track_overrides.get("300").map(String::as_str),
            Some("300")
        );
        // Second revert unpins back to auto-uncensor
        core.revert_track_uncensor("300", false);
        assert!(!core.state.read().settings.modules.uncensor_track_overrides.contains_key("300"));

        // 5. clear_all_uncensor_overrides wipes both local & catalog maps and cache
        core.set_local_audio_override("400".into(), audio_file.display().to_string());
        core.set_uncensor_track_override("401".into(), "402".into(), None);
        core.uncensor_cache.write().insert("400".into(), None);
        core.clear_all_uncensor_overrides();
        assert_eq!(core.state.read().settings.modules.manual_uncensor_override_count(), 0);
        assert_eq!(core.uncensor_cache_len(), 0);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn import_backup_respects_lazy_tagify_uncensor_cleanup_and_spectrum() {
        let (_guard, root) = crate::test_core_lock().await;
        let tmp = root.join(format!("backup-import-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();

        let (core, _rx) = PlayerCore::start(Some("noctune_backup_test"), false)
            .await
            .unwrap();

        // Populate uncensor + visualizer state first
        {
            let mut st = core.state.write();
            st.settings.modules.visualizer = true;
            st.settings.modules.prefer_original_tracks = true;
            st.uncensor_manifest_count = 5;
            st.uncensor_manifest_ids.insert("t1".into());
            st.current_track = Some(make_track("t1", "Artist"));
            st.current_track_uncensor_badge = Some("UNCENSOR".into());
        }
        core.uncensor_cache.write().insert("t1".into(), None);
        core.sync_audio_spectrum_needed();
        let gen_before = core
            .uncensor_manifest_gen
            .load(std::sync::atomic::Ordering::Acquire);

        // Import a backup with tagify=false, visualizer=false, holiday_lights=false, prefer_original_tracks=false
        let mut settings = noctune_cache::AppSettings::default();
        settings.modules.tagify = false;
        settings.modules.visualizer = false;
        settings.modules.prefer_original_tracks = false;
        settings.holiday_lights = false;
        let mut tags = HashMap::new();
        tags.insert("t1".into(), vec!["rock".into()]);
        let mut ratings = HashMap::new();
        ratings.insert("t1".into(), 5u8);
        let backup = NoctuneBackup {
            version: 1,
            exported_at: 1_700_000_000,
            settings,
            track_tags: tags,
            track_ratings: ratings,
        };
        let backup_path = tmp.join("backup.json");
        std::fs::write(&backup_path, serde_json::to_string(&backup).unwrap()).unwrap();

        core.import_backup_from_path(backup_path).unwrap();

        assert!(
            core.uncensor_manifest_gen
                .load(std::sync::atomic::Ordering::Acquire)
                > gen_before
        );
        assert_eq!(core.uncensor_cache_len(), 0);
        assert!(core.uncensor_manifest.read().is_none());
        assert!(!core.audio.is_spectrum_enabled());
        {
            let st = core.state.read();
            assert!(st.track_tags.is_empty(), "lazy tagify must keep UI tags empty when off");
            assert!(st.track_ratings.is_empty(), "lazy tagify must keep UI ratings empty when off");
            assert_eq!(st.uncensor_manifest_count, 0);
            assert!(st.uncensor_manifest_ids.is_empty());
            assert_eq!(st.current_track_uncensor_badge, None);
        }
        // SQLite still persists imported tags/ratings for when user enables tagify later
        assert_eq!(core.cache.load_all_ratings().get("t1"), Some(&5));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn tagify_and_trashbin_support_youtube_track_ids_cleanly() {
        let (_guard, root) = crate::test_core_lock().await;
        let iso = root.join(format!("mod-yt-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&iso).unwrap();

        let (core, _rx) = PlayerCore::start_with_options(crate::PlayerCoreOptions {
            bus_suffix: Some("noctune_mod_yt_test".into()),
            enable_tray: false,
            headless_audio: true,
            isolated_dir: Some(iso.clone()),
            ..Default::default()
        })
        .await
        .unwrap();

        core.mutate_modules(|m| {
            m.tagify = true;
            m.trashbin = true;
        });

        let yt_id = "yt:dQw4w9WgXcQ";
        core.add_track_tag(yt_id, "retro");
        core.set_track_rating(yt_id, 5);
        {
            let st = core.state.read();
            assert_eq!(st.track_tags.get(yt_id), Some(&vec!["retro".to_string()]));
            assert_eq!(st.track_ratings.get(yt_id), Some(&5));
        }

        let yt_tr = make_track(yt_id, "Rick Astley");
        assert!(!PlayerCore::is_track_blocked_in_state(&core.state.read(), &yt_tr));
        core.block_track(yt_id.to_string(), Some("Rick Astley — Never Gonna Give You Up".into()));
        assert!(PlayerCore::is_track_blocked_in_state(&core.state.read(), &yt_tr));

        let combined = compute_combined_tracks(
            vec![make_track("101", "YM"), yt_tr.clone()],
            vec![yt_tr.clone(), make_track("yt:abc", "YT2")],
            CombineMode::Union,
        );
        assert_eq!(combined.len(), 3);

        let _ = std::fs::remove_dir_all(&iso);
    }

    #[tokio::test]
    async fn export_backup_to_downloads_redacts_youtube_cookies_and_oauth_secrets() {
        let (_guard, root) = crate::test_core_lock().await;
        let iso = root.join(format!("backup-redact-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&iso).unwrap();

        let (core, _rx) = PlayerCore::start_with_options(crate::PlayerCoreOptions {
            bus_suffix: Some("noctune_backup_redact_test".into()),
            enable_tray: false,
            headless_audio: true,
            isolated_dir: Some(iso.clone()),
            ..Default::default()
        })
        .await
        .unwrap();

        {
            let mut st = core.state.write();
            st.settings.modules.ha_token = "secret_ha_tok".into();
            st.settings.yt_music.cookie_header = "SAPISID=supersecret; SID=abc".into();
            st.settings.yt_music.oauth_token = "ya29.secret_oauth".into();
            st.settings.yt_music.account_name = "Alice Secret".into();
            st.settings.yt_music.account_handle = "@alicesecret".into();
            st.settings.yt_music.account_avatar_url = "https://example.com/av.jpg".into();
            st.settings.yt_music.account_is_premium = true;
        }

        let exported_path = core.export_backup_to_downloads().unwrap();
        let raw = std::fs::read_to_string(&exported_path).unwrap();
        let _ = std::fs::remove_file(&exported_path);

        assert!(!raw.contains("supersecret"), "backup must not leak YT cookie_header");
        assert!(!raw.contains("ya29.secret_oauth"), "backup must not leak YT oauth_token");
        assert!(!raw.contains("Alice Secret"), "backup must not leak YT account_name");
        assert!(!raw.contains("@alicesecret"), "backup must not leak YT account_handle");
        assert!(!raw.contains("secret_ha_tok"), "backup must not leak HA token");

        let parsed: NoctuneBackup = serde_json::from_str(&raw).unwrap();
        assert!(parsed.settings.yt_music.cookie_header.is_empty());
        assert!(parsed.settings.yt_music.oauth_token.is_empty());
        assert!(parsed.settings.yt_music.account_name.is_empty());
        assert!(parsed.settings.yt_music.account_handle.is_empty());
        assert!(parsed.settings.yt_music.account_avatar_url.is_empty());
        assert!(!parsed.settings.yt_music.account_is_premium);

        let _ = std::fs::remove_dir_all(&iso);
    }

    #[tokio::test]
    async fn apply_inherited_uncensor_policy_cools_down_after_timeout() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        // Accept connection and hang forever without sending HTTP response bytes.
        let _hang_server = tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((stream, _)) = listener.accept().await {
                held.push(stream);
            }
        });

        let iso = std::env::temp_dir().join(format!(
            "noctune-uncensor-timeout-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&iso).unwrap();
        let (core, _rx) = crate::PlayerCore::start_with_options(crate::PlayerCoreOptions {
            headless_audio: true,
            isolated_dir: Some(iso.clone()),
            uncensor_mode: crate::UncensorInheritanceMode::Inherit,
            ..Default::default()
        })
        .await
        .unwrap();

        let policy = noctune_connect_proto::ConnectUncensorPolicy {
            enabled: true,
            manifest_urls: vec![format!("http://{addr}/list_v2.json")],
            track_overrides: std::collections::BTreeMap::new(),
        };

        // First call hits 1500ms timeout and MUST populate `last_uncensor_manifest_fail`.
        let t1 = std::time::Instant::now();
        let _ = core
            .apply_inherited_uncensor_policy(policy.clone(), true)
            .await;
        let first_elapsed = t1.elapsed();
        assert!(
            first_elapsed >= std::time::Duration::from_millis(1200),
            "first call should wait for timeout, took {first_elapsed:?}"
        );

        // Second call MUST hit the 30s cooldown and return in <20ms!
        let t2 = std::time::Instant::now();
        let _ = core.apply_inherited_uncensor_policy(policy, true).await;
        let second_elapsed = t2.elapsed();
        assert!(
            second_elapsed < std::time::Duration::from_millis(20),
            "second call must hit 30s cooldown, took {second_elapsed:?}"
        );

        core.shutdown_gracefully().await;
        let _ = std::fs::remove_dir_all(&iso);
    }
}
