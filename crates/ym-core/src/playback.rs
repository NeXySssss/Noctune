use crate::{CoreNotification, PlayerCore};
use anyhow::Result;
use std::sync::Arc;
use uuid::Uuid;
use ym_api::Track;
use ym_audio::{
    AudioCommand, PlayTrackRequest,
    TrackMediaInput,
};
use ym_cache::RepeatMode;

impl PlayerCore {
    pub(super) async fn resolve_track_request(&self, track: &Track, start_playing: bool) -> Result<(PlayTrackRequest, String)> {
        let cached_dj = self.state.read().dj_analyses.get(&track.id).cloned();
        // 1. Offline local file takes priority — zero network, instant play!
        if let Some(off) = self.cache.get_offline_track(&track.id) {
            let badge = format!("OFFLINE {}", off.codec.to_uppercase());
            return Ok((
                PlayTrackRequest {
                    track_id: track.id.clone(),
                    media: TrackMediaInput::LocalFile {
                        path: off.file_path,
                        codec_hint: Some(off.codec),
                    },
                    duration_ms: track.duration_ms,
                    r128_lufs: track.r128.as_ref().map(|r| r.i),
                    r128_peak: track.r128.as_ref().map(|r| r.tp),
                    start_playing,
                    start_position_secs: 0.0,
                    dj_analysis: cached_dj,
                },
                badge,
            ));
        }

        let cli = self
            .client()
            .ok_or_else(|| anyhow::anyhow!("Не авторизован"))?;
        let quality = self.state.read().settings.quality;
        let info = cli.get_file_info(&track.id, quality).await?;
        let url = info
            .best_url()
            .ok_or_else(|| anyhow::anyhow!("Пустой URL аудиопотока"))?
            .to_string();
        let badge = info.badge();
        let key_hex = if info.transport == "encraw" {
            info.key.clone()
        } else {
            None
        };
        Ok((
            PlayTrackRequest {
                track_id: track.id.clone(),
                media: TrackMediaInput::EncrawUrl {
                    url,
                    key_hex,
                    codec_hint: Some(info.codec.clone()),
                },
                duration_ms: track.duration_ms,
                r128_lufs: track.r128.as_ref().map(|r| r.i),
                r128_peak: track.r128.as_ref().map(|r| r.tp),
                start_playing,
                start_position_secs: 0.0,
                dj_analysis: cached_dj,
            },
            badge,
        ))
    }


    pub(super) async fn play_current_index(self: &Arc<Self>, start_playing: bool) {
        let my_gen = self
            .play_generation
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1;
        let (target_idx, track) = {
            let st = self.state.read();
            (st.queue_index, st.queue.get(st.queue_index).cloned())
        };
        let Some(track) = track else { return };

        // Mark an async track load in-flight so tick()'s safety-net NEVER rewinds queue_index
        // back to the previous track while resolve_track_request() is awaiting network!
        struct LoadGuard(Arc<std::sync::atomic::AtomicUsize>);
        impl Drop for LoadGuard {
            fn drop(&mut self) {
                self.0.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
            }
        }
        self.loading_inflight
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        let _load_guard = LoadGuard(self.loading_inflight.clone());

        // Scrobble previous track if any
        self.report_previous_play(false).await;
        if self.play_generation.load(std::sync::atomic::Ordering::Acquire) != my_gen {
            return;
        }

        *self.play_session_id.write() = Uuid::new_v4().to_string();
        self.clear_preload_sync();

        {
            let mut st = self.state.write();
            st.queue_index = target_idx.min(st.queue.len().saturating_sub(1));
            st.current_track = Some(track.clone());
            st.is_buffering = true;
            st.position_secs = 0.0;
            st.duration_secs = track.duration_secs();
            st.last_error = None;
            st.current_cover_path = track
                .cover_url(600)
                .and_then(|u| self.cover_map.read().get(&u).cloned());
        }

        // Cache cover in background (for GUI + local file:// MPRIS artUrl)
        if let Some(cover_url) = track.cover_url(600) {
            self.request_cover(cover_url);
        }

        // Record local history
        let _ = self.cache.record_history(&track);
        self.state.write().history_tracks = self.cache.load_history(100);

        match self.resolve_track_request(&track, start_playing).await {
            Ok((req, badge)) => {
                // Drop stale async load if the user already skipped to another track!
                if self.play_generation.load(std::sync::atomic::Ordering::Acquire) != my_gen {
                    return;
                }
                {
                    let mut st = self.state.write();
                    st.queue_index = target_idx.min(st.queue.len().saturating_sub(1));
                    st.current_track = Some(track.clone());
                    st.quality_badge = badge;
                    st.dj_neural_status.clear();
                }
                *self.active_track_req.write() = Some(req.clone());
                *self.next_track_req.write() = None;
                *self.neural_ready_pair.write() = None;
                *self.neural_inflight.write() = None;
                self.spawn_dj_analyze(&req);
                self.audio.send(AudioCommand::LoadTrack(req));
                self.save_session_now();
                self.send_rotor_feedback("trackStarted", &track.id, None);
                self.push_mpris_now().await;
                self.maybe_refill_rotor().await;
                self.maybe_preload_next().await;
            }
            Err(e) => {
                if self.play_generation.load(std::sync::atomic::Ordering::Acquire) != my_gen {
                    return;
                }
                let msg = format!("Не удалось загрузить «{}»: {e}", track.title);
                tracing::error!("{msg}");
                {
                    let mut st = self.state.write();
                    st.is_buffering = false;
                    st.is_playing = false;
                    st.last_error = Some(msg.clone());
                }
                self.emit(CoreNotification::Toast(msg));
            }
        }
    }

    pub(super) async fn maybe_preload_next(self: &Arc<Self>) {
        let next_track = {
            let st = self.state.read();
            let cur_id = st.current_track.as_ref().map(|t| t.id.as_str());
            if st.repeat == RepeatMode::Track {
                st.queue.get(st.queue_index).cloned()
            } else if st.queue_index + 1 < st.queue.len() {
                st.queue
                    .get(st.queue_index + 1)
                    .filter(|t| cur_id != Some(t.id.as_str()))
                    .cloned()
            } else if st.repeat == RepeatMode::Playlist && !st.queue.is_empty() {
                st.queue
                    .first()
                    .filter(|t| st.queue.len() == 1 || cur_id != Some(t.id.as_str()))
                    .cloned()
            } else {
                None
            }
        };
        let Some(next) = next_track else {
            self.clear_preload_sync();
            return;
        };
        if next.id.starts_with("generative:") {
            self.clear_preload_sync();
            return;
        }
        if self.preloaded_track_id.read().as_deref() == Some(next.id.as_str()) {
            return;
        }
        *self.preloaded_track_id.write() = Some(next.id.clone());
        *self.preloaded_track_meta.write() = Some(next.clone());
        if let Some(u) = next.cover_url(200) {
            self.request_cover(u);
        }

        let expected_id = next.id.clone();
        let me = self.clone();
        self.rt_handle.spawn(async move {
            if let Ok((req, _)) = me.resolve_track_request(&next, true).await {
                // Drop stale async preload if repeat mode or queue changed while resolving!
                if me.preloaded_track_id.read().as_deref() != Some(expected_id.as_str()) {
                    return;
                }
                *me.next_track_req.write() = Some(req.clone());
                *me.neural_ready_pair.write() = None;
                me.spawn_dj_analyze(&req);
                me.audio.send(AudioCommand::PreloadNext(req));
                me.maybe_spawn_neural_dj_render(None);
            }
        });
    }


    pub(super) async fn report_previous_play(&self, finished: bool) {
        let Some(cli) = self.client() else { return };
        let (track, pos, wave) = {
            let st = self.state.read();
            (st.current_track.clone(), st.position_secs, st.wave_active)
        };
        let Some(track) = track else { return };
        if track.id.starts_with("generative:") {
            return;
        }
        let pid = self.play_session_id.read().clone();
        let from = if wave { "desktop_win-radio" } else { "desktop_win-own_playlists" };
        if wave && (finished || pos >= 0.4) {
            self.send_rotor_feedback(
                if finished { "trackFinished" } else { "skip" },
                &track.id,
                Some(pos),
            );
        }
        if pos < 3.0 {
            return;
        }
        self.rt_handle.spawn(async move {
            let _ = cli.send_play_audio(&track, &pid, from, pos, pos).await;
        });
    }

    pub fn play(self: &Arc<Self>) {
        if self.audio.snapshot().track_id.is_none() && self.state.read().current_track.is_some() {
            // Restored session hasn't loaded into the audio engine yet — load & play from saved timestamp!
            let me = self.clone();
            self.rt_handle.spawn(async move {
                let (track, pos) = {
                    let st = me.state.read();
                    (st.current_track.clone(), st.position_secs)
                };
                if let Some(tr) = track {
                    if let Ok((mut req, badge)) = me.resolve_track_request(&tr, true).await {
                        req.start_position_secs = pos;
                        me.state.write().quality_badge = badge;
                        *me.active_track_req.write() = Some(req.clone());
                        me.spawn_dj_analyze(&req);
                        me.audio.send(AudioCommand::LoadTrack(req));
                        me.maybe_preload_next().await;
                    }
                }
            });
            return;
        }
        self.audio.send(AudioCommand::SetPlaying(true));
        self.state.write().is_playing = true;
    }

    pub fn pause(&self) {
        self.audio.send(AudioCommand::SetPlaying(false));
        self.state.write().is_playing = false;
        self.save_session_now();
    }

    pub fn toggle_play_pause(self: &Arc<Self>) {
        let playing = self.state.read().is_playing;
        if playing {
            self.pause();
        } else {
            self.play();
        }
    }

    pub fn stop(&self) {
        self.audio.send(AudioCommand::Stop);
        let mut st = self.state.write();
        st.is_playing = false;
        st.discord_played_track = None;
        st.position_secs = 0.0;
    }

    pub async fn seek_secs(&self, secs: f64) {
        let dur = self.state.read().duration_secs;
        let clamped = if dur > 0.0 {
            secs.clamp(0.0, dur)
        } else {
            secs.max(0.0)
        };
        self.audio.send(AudioCommand::SeekSecs(clamped));
        self.state.write().position_secs = clamped;
        self.save_session_now();
        self.os_media
            .emit_seeked((clamped * 1_000_000.0) as i64)
            .await;
    }

    pub async fn next_track(self: &Arc<Self>) {
        let next_idx = {
            let st = self.state.read();
            if st.queue.is_empty() {
                None
            } else if st.queue_index + 1 < st.queue.len() {
                Some(st.queue_index + 1)
            } else if st.repeat == RepeatMode::Playlist {
                Some(0)
            } else {
                None
            }
        };
        if let Some(idx) = next_idx {
            self.state.write().queue_index = idx;
            self.play_current_index(true).await;
        self.sync_mobile_browse_tree();
        } else {
            self.pause();
        }
    }

    pub async fn prev_track(self: &Arc<Self>) {
        let pos = self.state.read().position_secs;
        if pos > 4.0 {
            self.seek_secs(0.0).await;
            return;
        }
        let prev_idx = {
            let st = self.state.read();
            if st.queue.is_empty() {
                None
            } else if st.queue_index > 0 {
                Some(st.queue_index - 1)
            } else if st.repeat == RepeatMode::Playlist {
                Some(st.queue.len() - 1)
            } else {
                Some(0)
            }
        };
        if let Some(idx) = prev_idx {
            self.state.write().queue_index = idx;
            self.play_current_index(true).await;
        self.sync_mobile_browse_tree();
        }
    }

    pub fn set_volume(&self, v: f32) {
        let v = v.clamp(0.0, 1.0);
        self.audio.send(AudioCommand::SetVolume(v));
        let mut st = self.state.write();
        st.volume = v;
        if v > 0.0 && st.muted {
            st.muted = false;
            self.audio.send(AudioCommand::SetMuted(false));
        }
        st.settings.volume = v;
        st.settings.muted = st.muted;
        let _ = st.settings.save();
    }

    pub fn toggle_mute(&self) {
        let mut st = self.state.write();
        st.muted = !st.muted;
        self.audio.send(AudioCommand::SetMuted(st.muted));
        st.settings.muted = st.muted;
        let _ = st.settings.save();
    }

}
