use crate::{CoreNotification, PlayerCore};
use std::sync::Arc;
use noctune_api::Track;
use noctune_audio::AudioCommand;
use noctune_cache::RepeatMode;
#[cfg(any(target_os = "android", target_os = "ios"))]
use noctune_os_media::{mobile_bridge, MobileCommand, MobileMediaItem, MobilePlaybackSnapshot};
use noctune_os_media::{
    mobile_bridge as la_bridge, DiscordPresence, LiveActivitySnapshot, MediaEvent,
    MediaStateSnapshot, PlaybackStatus,
};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LiveActivitySyncState {
    snap: LiveActivitySnapshot,
    pushed_at: Instant,
}

pub(crate) fn truncate_utf8_chars(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_owned();
    }
    if max_chars <= 1 {
        return trimmed.chars().take(max_chars).collect();
    }
    let mut out: String = trimmed.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

pub(crate) fn active_lyric_pair(
    lyrics: &noctune_api::TrackLyrics,
    effective_pos_secs: f64,
) -> (String, String) {
    if !lyrics.synced || lyrics.lines.is_empty() {
        return (String::new(), String::new());
    }
    let pos = if effective_pos_secs.is_finite() {
        effective_pos_secs.max(0.0)
    } else {
        0.0
    };
    let mut active_idx: Option<usize> = None;
    for (i, line) in lyrics.lines.iter().enumerate() {
        if line.time_secs <= pos + 0.08 {
            active_idx = Some(i);
        } else {
            break;
        }
    }
    let Some(idx) = active_idx else {
        let upcoming = lyrics
            .lines
            .iter()
            .map(|l| l.text.trim())
            .find(|t| !t.is_empty())
            .unwrap_or("");
        return (String::new(), upcoming.to_owned());
    };
    let cur = lyrics
        .lines
        .get(idx)
        .map(|l| l.text.trim())
        .unwrap_or("")
        .to_owned();
    let next = lyrics
        .lines
        .iter()
        .skip(idx + 1)
        .map(|l| l.text.trim())
        .find(|t| !t.is_empty())
        .unwrap_or("")
        .to_owned();
    (cur, next)
}

pub(crate) fn build_live_activity_mode_tag(
    dj_mixing: bool,
    dj_enabled: bool,
    jam: &crate::jam::JamSnapshot,
    wave_active: bool,
) -> String {
    if dj_mixing {
        return "DJ · MIX".into();
    }
    if jam.role != crate::jam::JamRole::Off {
        if jam.peer_count > 0 {
            return format!("JAM · {}", jam.peer_count);
        }
        return "JAM".into();
    }
    if dj_enabled {
        return "DJ".into();
    }
    if wave_active {
        return "ВОЛНА".into();
    }
    String::new()
}

pub(crate) fn should_push_live_activity(
    prev: Option<&LiveActivitySyncState>,
    next: &LiveActivitySnapshot,
    now: Instant,
) -> bool {
    let Some(prev) = prev else {
        return true;
    };
    let p = &prev.snap;
    if p.active != next.active
        || p.track_id != next.track_id
        || p.title != next.title
        || p.artist != next.artist
        || p.next_track != next.next_track
        || p.is_playing != next.is_playing
        || p.is_liked != next.is_liked
        || p.lyric_current != next.lyric_current
        || p.lyric_next != next.lyric_next
        || p.quality_badge != next.quality_badge
        || p.mode_tag != next.mode_tag
        || p.bpm != next.bpm
        || p.accent_hex != next.accent_hex
        || p.secondary_hex != next.secondary_hex
        || p.cover_path != next.cover_path
        || (p.duration_secs - next.duration_secs).abs() > 0.5
        || (p.playback_speed - next.playback_speed).abs() > 0.01
    {
        return true;
    }
    if next.is_playing {
        let rate = next.playback_speed.clamp(0.25, 4.0);
        let expected = p.elapsed_secs + prev.pushed_at.elapsed().as_secs_f64() * rate;
        let _ = now;
        (next.elapsed_secs - expected).abs() > 1.5
    } else {
        (next.elapsed_secs - p.elapsed_secs).abs() > 0.5
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MprisFingerprint {
    status_code: u8,
    track_id: String,
    speed_bits: u32,
    volume_bits: u32,
    shuffle: bool,
    repeat: RepeatMode,
    is_liked: bool,
    is_disliked: bool,
    can_next: bool,
    can_prev: bool,
    dj_active: bool,
    wave_active: bool,
    cover_path: Option<std::path::PathBuf>,
    position_bucket: i64,
    discord_flags: u8,
}

impl PlayerCore {
    pub(super) async fn handle_media_event(self: &Arc<Self>, ev: MediaEvent) {
        match ev {
            MediaEvent::Play => self.play(),
            MediaEvent::Pause => self.pause(),
            MediaEvent::PlayPause => self.toggle_play_pause(),
            MediaEvent::Stop => self.stop(),
            MediaEvent::Next => self.next_track().await,
            MediaEvent::Previous => self.prev_track().await,
            MediaEvent::SeekOffsetUs(off) => {
                let cur = self.state.read().position_secs;
                self.seek_secs(cur + off as f64 / 1_000_000.0).await;
            }
            MediaEvent::SetPositionUs(pos) => {
                self.seek_secs(pos as f64 / 1_000_000.0).await;
            }
            MediaEvent::SetVolume(v) => self.set_volume(v as f32),
            MediaEvent::SetShuffle(s) => self.set_shuffle(s),
            MediaEvent::SetRepeat(r) => self.set_repeat(r),
            MediaEvent::Raise => self.emit(CoreNotification::RaiseWindow),
            MediaEvent::ToggleWindow => self.emit(CoreNotification::ToggleWindow),
            MediaEvent::ToggleLike => {
                let cur = self.state.read().current_track.clone();
                if let Some(t) = cur {
                    self.toggle_like_track(t).await;
                }
            }
            MediaEvent::Quit => self.emit(CoreNotification::QuitApp),
        }
        self.push_mpris_now().await;
    }

    pub(super) async fn tick(self: &Arc<Self>, sync_mpris: bool) -> bool {
        let snap = self.audio.snapshot();
        let gapless_next = self.audio.take_gapless_switch();
        let gapless_switched = gapless_next.is_some();

        let prev_fin = *self.last_finished_counter.read();
        let finished_now = snap.finished_counter != prev_fin;
        if finished_now {
            *self.last_finished_counter.write() = snap.finished_counter;
        }

        let load_busy = self.loading_inflight.load(std::sync::atomic::Ordering::Acquire) > 0;
        let (needs_write, transition_sync, ab_enabled, ab_a, ab_b, sleep_mod_on, sleep_end, user_vol) = {
            let st = self.state.read();
            let snap_matches_current = snap.track_id.as_deref().is_some_and(|sid| {
                st.current_track.as_ref().is_some_and(|t| t.id == sid)
            });
            let pos_changed = snap_matches_current
                && !load_busy
                && (st.position_secs - snap.position_secs).abs() > 1e-6;
            let speed_changed = snap.track_id.is_some()
                && ((st.playback_speed - snap.speed).abs() > 1e-5
                    || (st.pitch_semitones - snap.pitch_semitones).abs() > 1e-5);
            let dur_changed = snap_matches_current
                && snap.duration_secs > 0.0
                && !load_busy
                && (st.duration_secs - snap.duration_secs).abs() > 1e-6;
            let playing_changed = (snap_matches_current
                && !load_busy
                && !snap.is_buffering
                && st.is_playing != snap.is_playing)
                || (!load_busy
                    && !snap.is_buffering
                    && snap.track_id.is_none()
                    && snap.last_error.is_some()
                    && st.is_playing);
            let discord_changed = snap.is_playing && snap.track_id != st.discord_played_track;
            let new_buffering = snap.is_buffering || (load_busy && st.is_playing);
            let buffering_changed = st.is_buffering != new_buffering;
            let dj_changed = st.dj_mixing != snap.dj_mixing
                || (st.dj_mix_progress - snap.dj_mix_progress).abs() > 1e-5
                || st.dj_active_fx != snap.dj_active_fx;
            let dj_next_changed = if snap.dj_mixing {
                let target_id = snap.dj_next_track_id.as_deref();
                match (&st.dj_next_track, target_id) {
                    (Some(cur_b), Some(tid)) => cur_b.id != tid,
                    (None, _) => true,
                    _ => false,
                }
            } else {
                st.dj_next_track.is_some()
            };
            let err_changed = snap
                .last_error
                .as_ref()
                .is_some_and(|e| st.last_error.as_ref() != Some(e));
            let badge_changed = !load_busy
                && st
                    .current_track
                    .as_ref()
                    .map(|t| t.id.as_str())
                    .zip(snap.stream_quality.as_ref())
                    .is_some_and(|(cur_id, sq)| {
                        snap.track_id.as_deref() == Some(cur_id)
                            && enrich_quality_badge(&st.quality_badge, sq)
                                .is_some_and(|enriched| enriched != st.quality_badge)
                    });
            let any_write = pos_changed
                || speed_changed
                || dur_changed
                || playing_changed
                || discord_changed
                || buffering_changed
                || dj_changed
                || dj_next_changed
                || err_changed
                || badge_changed;
            let transition = playing_changed
                || buffering_changed
                || err_changed
                || badge_changed
                || finished_now
                || gapless_switched;
            (
                any_write,
                transition,
                st.settings.modules.ab_loop,
                st.ab_loop_a,
                st.ab_loop_b,
                st.settings.modules.sleep_timer,
                st.sleep_timer_end_ts,
                st.volume,
            )
        };

        if needs_write {
            let mut st = self.state.write();
            let snap_matches_current = snap.track_id.as_deref().is_some_and(|sid| {
                st.current_track.as_ref().is_some_and(|t| t.id == sid)
            });
            if snap_matches_current && !load_busy {
                st.position_secs = snap.position_secs;
            }
            if snap.track_id.is_some() {
                st.playback_speed = snap.speed;
                st.pitch_semitones = snap.pitch_semitones;
            }
            if snap_matches_current && snap.duration_secs > 0.0 && !load_busy {
                st.duration_secs = snap.duration_secs;
            }
            if snap_matches_current && !load_busy && !snap.is_buffering {
                st.is_playing = snap.is_playing;
            } else if !load_busy
                && !snap.is_buffering
                && snap.track_id.is_none()
                && snap.last_error.is_some()
            {
                st.is_playing = false;
            }
            if snap.is_playing && snap.track_id != st.discord_played_track {
                st.discord_played_track.clone_from(&snap.track_id);
            }
            st.is_buffering = snap.is_buffering || (load_busy && st.is_playing);
            st.dj_mixing = snap.dj_mixing;
            st.dj_mix_progress = snap.dj_mix_progress;
            if st.dj_active_fx != snap.dj_active_fx {
                st.dj_active_fx = snap.dj_active_fx.clone();
            }
            if snap.dj_mixing {
                let target_id = snap.dj_next_track_id.as_deref();
                let need_update = match (&st.dj_next_track, target_id) {
                    (Some(cur_b), Some(tid)) => cur_b.id != tid,
                    (None, _) => true,
                    _ => false,
                };
                if need_update {
                    let meta_opt = self.preloaded_track_meta.read().clone();
                    let found = if let Some(tid) = target_id {
                        meta_opt
                            .filter(|m| m.id == tid)
                            .or_else(|| st.queue.iter().find(|t| t.id == tid).cloned())
                    } else {
                        None
                    }
                    .or_else(|| st.queue.get(st.queue_index + 1).cloned());
                    st.dj_next_track = found;
                }
            } else if st.dj_next_track.is_some() {
                st.dj_next_track = None;
            }
            if let Some(err) = snap.last_error.clone() {
                st.last_error = Some(err);
            }
            if !load_busy
                && let (Some(cur_id), Some(sq)) = (
                    st.current_track.as_ref().map(|t| t.id.as_str()),
                    snap.stream_quality.as_ref(),
                )
                    && snap.track_id.as_deref() == Some(cur_id)
                        && let Some(enriched) = enrich_quality_badge(&st.quality_badge, sq)
                            && enriched != st.quality_badge {
                                st.quality_badge = enriched;
                            }
        }

        // A–B Loop check (module-gated, lightweight seek + 300ms debounce, no disk flush)
        if gapless_next.is_none()
            && !finished_now
            && ab_enabled
            && let (Some(a), Some(b)) = (ab_a, ab_b)
            && snap.is_playing
            && snap.position_secs >= b
            && b > a + 0.3
        {
            let now_ms = chrono::Utc::now().timestamp_millis().max(0) as u64;
            let prev_ms = self
                .ab_loop_last_seek_ms
                .load(std::sync::atomic::Ordering::Acquire);
            if now_ms.saturating_sub(prev_ms) >= 300 {
                self.ab_loop_last_seek_ms
                    .store(now_ms, std::sync::atomic::Ordering::Release);
                self.audio.send(AudioCommand::SeekSecs(a));
                self.state.write().position_secs = a;
                self.os_media.emit_seeked((a * 1_000_000.0) as i64).await;
            }
        }

        // Sleep Timer countdown + smooth 10-second fade-out
        if sleep_mod_on && let Some(end_ts) = sleep_end {
            let now_ms = chrono::Utc::now().timestamp_millis();
            let remaining_secs = (end_ts * 1000 - now_ms) as f64 / 1000.0;
            if remaining_secs <= 0.0 {
                let restore_vol = self
                    .sleep_fade_orig_vol
                    .write()
                    .take()
                    .unwrap_or(user_vol);
                self.state.write().sleep_timer_end_ts = None;
                self.pause();
                tokio::time::sleep(std::time::Duration::from_millis(40)).await;
                self.audio.send(AudioCommand::SetVolume(restore_vol));
                self.emit(CoreNotification::Toast(
                    "Таймер сна: воспроизведение остановлено".into(),
                ));
            } else if remaining_secs <= 10.0 {
                let base_vol = {
                    let mut orig = self.sleep_fade_orig_vol.write();
                    match *orig {
                        Some(v) if (user_vol - v).abs() > 0.02 => {
                            *orig = Some(user_vol);
                            user_vol
                        }
                        Some(v) => v,
                        None => {
                            *orig = Some(user_vol);
                            user_vol
                        }
                    }
                };
                let factor = (remaining_secs / 10.0).clamp(0.0, 1.0) as f32;
                self.audio
                    .send(AudioCommand::SetVolume((base_vol * factor).clamp(0.0, 1.0)));
            }
        }

        if let Some(next_id) = gapless_next {
            // Audio engine already switched seamlessly to the preloaded next track!
            self.play_generation
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            self.report_previous_play(true).await;

            let sleep_after = {
                let mut st = self.state.write();
                let v = st.settings.modules.sleep_timer && st.sleep_after_current;
                if st.sleep_after_current {
                    st.sleep_after_current = false;
                }
                v
            };

            let preloaded_fallback = self.preloaded_track_meta.read().clone();
            let switched_track = {
                let mut st = self.state.write();
                let expected_idx = if st.repeat == RepeatMode::Track {
                    st.queue_index
                } else if st.queue_index + 1 < st.queue.len() {
                    st.queue_index + 1
                } else {
                    0
                };
                // Find the EXACT track that the audio engine switched to — prefer expected_idx,
                // then search FORWARD from queue_index + 1 so duplicate IDs earlier in the queue
                // never rewind playback into a loop!
                let resolved: Option<(Option<usize>, Track)> = if let Some(tr) =
                    st.queue.get(expected_idx).filter(|t| t.id == next_id).cloned()
                {
                    Some((Some(expected_idx), tr))
                } else if let Some(rel) = st
                    .queue
                    .get(st.queue_index + 1..)
                    .and_then(|tail| tail.iter().position(|t| t.id == next_id))
                {
                    let found_idx = st.queue_index + 1 + rel;
                    Some((Some(found_idx), st.queue[found_idx].clone()))
                } else if let Some(found_idx) = st.queue.iter().position(|t| t.id == next_id) {
                    Some((Some(found_idx), st.queue[found_idx].clone()))
                } else if let Some(meta) = preloaded_fallback.filter(|m| m.id == next_id) {
                    Some((None, meta))
                } else {
                    st.queue.get(expected_idx).cloned().map(|tr| (Some(expected_idx), tr))
                };

                if let Some((idx_opt, tr)) = resolved {
                    if let Some(new_idx) = idx_opt {
                        st.queue_index = new_idx;
                    }
                    st.current_track = Some(tr.clone());
                    st.current_cover_path = tr
                        .cover_url(300)
                        .and_then(|u| self.cover_map.read().get(&u).cloned());
                    st.duration_secs = tr.duration_secs();
                    st.position_secs = if sleep_after { 0.0 } else { snap.position_secs };
                    st.dj_next_track = None;
                    st.ab_loop_a = None;
                    st.ab_loop_b = None;
                    if let Some((bid, mut badge, uncensor_badge)) =
                        self.preloaded_track_badges.read().clone()
                    {
                        if bid == tr.id {
                            if let Some(ref sq) = snap.stream_quality
                                && snap.track_id.as_deref() == Some(tr.id.as_str())
                                && let Some(enriched) = enrich_quality_badge(&badge, sq)
                            {
                                badge = enriched;
                            }
                            st.quality_badge = badge;
                            st.current_track_uncensor_badge = uncensor_badge;
                        } else {
                            st.current_track_uncensor_badge = None;
                        }
                    } else {
                        st.current_track_uncensor_badge = None;
                    }
                    Some(tr)
                } else {
                    None
                }
            };
            self.current_track_gen
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            if let Some(tr) = switched_track {
                if let Some(u) = tr.cover_url(300) {
                    self.request_cover(u);
                }
                if !sleep_after {
                    let _ = self.cache.record_history(&tr);
                    self.state.write().history_tracks = self.cache.load_history(100);
                    self.sync_mobile_browse_tree();
                    self.send_rotor_feedback("trackStarted", &tr.id, None);
                    self.trigger_dynamic_lights_for_track(&tr);
                }
                self.broadcast_jam_state_if_host();
            }
            let promoted = self.next_track_req.write().take();
            if promoted.as_ref().map(|r| r.track_id.as_str()) == Some(next_id.as_str()) {
                *self.active_track_req.write() = promoted;
            }
            self.kill_neural_worker();
            *self.preloaded_track_id.write() = None;
            *self.preloaded_track_meta.write() = None;
            self.state.write().dj_neural_status.clear();
            if sleep_after {
                self.pause();
                self.audio.send(AudioCommand::SeekSecs(0.0));
                self.clear_preload_sync();
                self.save_session_now();
                self.emit(CoreNotification::Toast(
                    "Таймер сна: пауза после трека".into(),
                ));
                self.push_mpris_now().await;
                return true;
            }
            self.save_session_now();
            *self.mid_track_recovery.write() = (None, 0);
            self.maybe_refill_rotor_bg();
            self.maybe_preload_next().await;
            self.spawn_lookahead_prefetch(false);
            self.push_mpris_now().await;
        } else if finished_now && !load_busy {
            // Track finished without gapless preload — recover same track on transient mid-track error
            // before ever skipping ahead to the next track!
            if snap.last_finished_was_error {
                let (cur_id, pos, dur) = {
                    let st = self.state.read();
                    (
                        st.current_track.as_ref().map(|t| t.id.clone()),
                        st.position_secs,
                        st.duration_secs,
                    )
                };
                if let Some(tid) = cur_id
                    && (dur <= 0.0 || pos < (dur - 4.0).max(1.0))
                {
                    let attempt_opt = {
                        let mut rec = self.mid_track_recovery.write();
                        if rec.0.as_deref() == Some(tid.as_str()) {
                            if rec.1 < 2 {
                                rec.1 += 1;
                                Some(rec.1)
                            } else {
                                None
                            }
                        } else {
                            *rec = (Some(tid.clone()), 1);
                            Some(1)
                        }
                    };
                    if let Some(attempt) = attempt_opt {
                        noctune_audio::record_network_issue();
                        crate::diagnostics::record_diag_event(
                            "mid_track_recover",
                            format!("id={tid} pos={pos:.2} attempt={attempt}"),
                        );
                        if attempt == 1 {
                            self.emit(CoreNotification::Toast(
                                "Связь прервалась — переподключаю трек…".into(),
                            ));
                        }
                        self.play_current_index_at(true, pos).await;
                        return true;
                    }
                }
                let cur_gen = self
                    .current_track_gen
                    .load(std::sync::atomic::Ordering::Acquire);
                self.last_reported_track_gen
                    .store(cur_gen, std::sync::atomic::Ordering::Release);
            } else {
                *self.mid_track_recovery.write() = (None, 0);
                self.report_previous_play(true).await;
            }
            let sleep_after = {
                let mut st = self.state.write();
                let v = st.settings.modules.sleep_timer && st.sleep_after_current;
                if st.sleep_after_current {
                    st.sleep_after_current = false;
                }
                v
            };
            if sleep_after {
                self.pause();
                self.emit(CoreNotification::Toast(
                    "Таймер сна: пауза после трека".into(),
                ));
                self.push_mpris_now().await;
                return false;
            }
            let repeat = self.state.read().repeat;
            if repeat == RepeatMode::Track {
                self.play_current_index(true).await;
                self.sync_mobile_browse_tree();
            } else {
                self.next_track().await;
            }
        } else {
            // Safety-net sync: ONLY heal divergence when NO track load is in flight and AudioEngine
            // has settled (prevents rewinding queue_index back to the old track while Next is loading!).
            let cur_matches_active = self
                .active_track_req
                .read()
                .as_ref()
                .zip(snap.track_id.as_ref())
                .map(|(req, playing)| req.track_id == *playing)
                .unwrap_or(true);
            if !load_busy && !snap.is_buffering && cur_matches_active
                && let Some(ref playing_id) = snap.track_id {
                    let diverged = self
                        .state
                        .read()
                        .current_track
                        .as_ref()
                        .map(|t| t.id.as_str() != playing_id.as_str())
                        .unwrap_or(false);
                    if diverged && !snap.dj_mixing {
                        let meta_fb = self.preloaded_track_meta.read().clone();
                        let mut st = self.state.write();
                        if let Some(rel) = st
                            .queue
                            .get(st.queue_index + 1..)
                            .and_then(|tail| tail.iter().position(|t| t.id == *playing_id))
                        {
                            let idx = st.queue_index + 1 + rel;
                            let tr = st.queue[idx].clone();
                            st.queue_index = idx;
                            st.current_cover_path = tr
                                .cover_url(300)
                                .and_then(|u| self.cover_map.read().get(&u).cloned());
                            st.duration_secs = tr.duration_secs();
                            st.current_track = Some(tr);
                        } else if let Some(idx) = st.queue.iter().position(|t| t.id == *playing_id) {
                            let tr = st.queue[idx].clone();
                            st.queue_index = idx;
                            st.current_cover_path = tr
                                .cover_url(300)
                                .and_then(|u| self.cover_map.read().get(&u).cloned());
                            st.duration_secs = tr.duration_secs();
                            st.current_track = Some(tr);
                        } else if let Some(tr) = meta_fb.filter(|m| m.id == *playing_id) {
                            st.current_cover_path = tr
                                .cover_url(300)
                                .and_then(|u| self.cover_map.read().get(&u).cloned());
                            st.duration_secs = tr.duration_secs();
                            st.current_track = Some(tr);
                        }
                    }
                }
            // Periodically checkpoint playback timestamp every ~30 seconds while playing
            if snap.is_playing && snap.track_id.is_some() {
                let should_save = {
                    let (ref prev_id, prev_pos) = *self.last_saved_session_pos.read();
                    prev_id != &snap.track_id || (snap.position_secs - prev_pos).abs() >= if cfg!(any(target_os = "android", target_os = "ios")) { 8.0 } else { 30.0 }
                };
                if should_save {
                    self.save_session_now();
                }
            }
            // Jam host timecode lock: broadcast immediately when buffering finishes and send
            // lightweight 4s heartbeats while playing with connected peers so guests never drift.
            let jam_snap = self.jam.snapshot();
            if jam_snap.role == crate::jam::JamRole::Host && jam_snap.peer_count > 0 {
                let now_buffering = snap.is_buffering || load_busy;
                let was_buffering = self
                    .jam_host_was_buffering
                    .swap(now_buffering, std::sync::atomic::Ordering::AcqRel);
                let finished_buffering = was_buffering && !now_buffering && snap.is_playing;
                let heartbeat_due = snap.is_playing
                    && !now_buffering
                    && self
                        .jam_last_heartbeat_at
                        .read()
                        .is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(4));
                if finished_buffering || heartbeat_due {
                    self.broadcast_jam_state_if_host();
                }
            }
            if sync_mpris || transition_sync {
                self.push_mpris_now().await;
            }
        }
        self.sync_live_activity();
        snap.is_playing
            || snap.is_buffering
            || load_busy
            || snap.dj_mixing
            || gapless_switched
            || finished_now
            || (sleep_mod_on && sleep_end.is_some())
    }

    pub async fn push_mpris_now(&self) {
        let (mpris, discord_presence, _mob_snap) = {
            let st = self.state.read();
            let status = if st.current_track.is_none() {
                PlaybackStatus::Stopped
            } else if st.is_playing {
                PlaybackStatus::Playing
            } else {
                PlaybackStatus::Paused
            };
            let status_code = mobile_status_code(
                st.current_track.is_some(),
                st.is_playing,
                st.is_buffering,
            );
            let cur_track_id = st
                .current_track
                .as_ref()
                .map(|t| t.id.as_str())
                .unwrap_or("");
            let is_liked = st
                .current_track
                .as_ref()
                .is_some_and(|t| st.liked_ids.contains(&t.id));
            let is_disliked = st
                .current_track
                .as_ref()
                .is_some_and(|t| st.disliked_ids.contains(&t.id));
            let playing = status == PlaybackStatus::Playing;
            let show_paused = st.settings.discord_show_paused
                && st.discord_played_track.as_deref() == Some(cur_track_id);
            let discord_flags = (st.settings.discord_rpc_enabled as u8)
                | ((st.settings.discord_show_paused as u8) << 1)
                | ((st.settings.discord_show_cover as u8) << 2)
                | ((st.settings.discord_show_time as u8) << 3)
                | ((show_paused as u8) << 4);
            let position_bucket = if playing {
                st.position_secs.max(0.0) as i64
            } else {
                (st.position_secs.max(0.0) * 100.0) as i64
            };
            let fp = MprisFingerprint {
                status_code,
                track_id: cur_track_id.to_string(),
                speed_bits: st.playback_speed.to_bits(),
                volume_bits: (if st.muted { 0.0 } else { st.volume }).to_bits(),
                shuffle: st.shuffle,
                repeat: st.repeat,
                is_liked,
                is_disliked,
                can_next: !st.queue.is_empty(),
                can_prev: !st.queue.is_empty(),
                dj_active: st.dj_enabled,
                wave_active: st.wave_active,
                cover_path: st.current_cover_path.clone(),
                position_bucket,
                discord_flags,
            };
            {
                let mut prev = self.last_mpris_fp.lock();
                if prev.as_ref() == Some(&fp) {
                    return;
                }
                *prev = Some(fp);
            }

            let (track_id, title, artists, album, track_url, art_url, http_cover) =
                match &st.current_track {
                    Some(t) => {
                        let http_cov = t.cover_url(300).unwrap_or_default();
                        let art = st
                            .current_cover_path
                            .as_ref()
                            .map(|p| format!("file://{}", p.display()))
                            .or_else(|| t.cover_url(300))
                            .unwrap_or_default();
                        (
                            t.id.clone(),
                            t.display_title(),
                            t.artists.iter().map(|a| a.name.clone()).collect::<Vec<_>>(),
                            t.album_title(),
                            if t.id.starts_with("generative:") {
                                String::new()
                            } else {
                                t.track_url()
                            },
                            art,
                            http_cov,
                        )
                    }
                    None => (
                        String::new(),
                        String::new(),
                        Vec::new(),
                        String::new(),
                        String::new(),
                        String::new(),
                        String::new(),
                    ),
                };
            let dp = if st.settings.discord_rpc_enabled && (playing || show_paused) {
                DiscordPresence {
                    track_id: track_id.clone(),
                    title: title.clone(),
                    artist: artists.join(", "),
                    album: album.clone(),
                    cover_url: if st.settings.discord_show_cover { http_cover } else { String::new() },
                    track_url: track_url.clone(),
                    position_secs: st.position_secs,
                    duration_secs: st.duration_secs,
                    is_playing: playing,
                    show_time: st.settings.discord_show_time,
                }
            } else {
                DiscordPresence::default()
            };
            #[cfg(any(target_os = "android", target_os = "ios"))]
            let mob_snap = {
                let state_str = match status_code {
                    0 => "stopped",
                    3 => "buffering",
                    1 => "playing",
                    _ => "paused",
                };
                MobilePlaybackSnapshot {
                    state: state_str.into(),
                    track_id: track_id.clone(),
                    title: title.clone(),
                    artist: artists.join(", "),
                    album: album.clone(),
                    art_url: art_url.clone(),
                    position_ms: (st.position_secs * 1000.0) as i64,
                    duration_ms: (st.duration_secs * 1000.0) as i64,
                    speed: st.playback_speed,
                    is_liked,
                    is_disliked,
                    can_next: !st.queue.is_empty(),
                    can_prev: !st.queue.is_empty(),
                    dj_active: st.dj_enabled,
                    wave_active: st.wave_active,
                }
            };
            let snap = MediaStateSnapshot {
                status,
                track_id,
                title,
                artists,
                album,
                track_url,
                art_url,
                duration_us: (st.duration_secs * 1_000_000.0) as i64,
                position_us: (st.position_secs * 1_000_000.0) as i64,
                volume: if st.muted { 0.0 } else { st.volume as f64 },
                playback_speed: st.playback_speed as f64,
                shuffle: st.shuffle,
                repeat: st.repeat,
                can_go_next: !st.queue.is_empty(),
                can_go_previous: !st.queue.is_empty(),
                is_liked,
            };
            #[cfg(any(target_os = "android", target_os = "ios"))]
            let result = (snap, dp, mob_snap);
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            let result = (snap, dp, ());
            result
        };
        self.discord.update(discord_presence);
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            mobile_bridge::update_playback(_mob_snap);
            mobile_bridge::notify_playback_service_if_alive();
        }
        self.os_media.update(mpris).await;
        self.sync_live_activity();
    }

    pub fn cache_live_lyrics(&self, lyr: noctune_api::TrackLyrics) {
        let matches = self
            .state
            .read()
            .current_track
            .as_ref()
            .is_some_and(|t| t.id == lyr.track_id);
        if matches {
            let tid = lyr.track_id.clone();
            *self.live_lyrics.write() = Some(lyr);
            *self.live_lyrics_requested.write() = Some(tid);
            self.tick_wake.notify_one();
        }
    }

    pub(crate) fn sync_live_activity(&self) {
        if !la_bridge::has_live_activity_hooks() {
            return;
        }
        let (enabled, track_info, next_track, is_playing, is_liked, elapsed_raw, duration_raw, speed_raw, lyrics_offset_ms, quality_badge, mode_tag, bpm, cover_path) = {
            let st = self.state.read();
            let enabled = st.settings.ios_live_activity;
            let track_info = st.current_track.as_ref().map(|t| {
                (t.id.clone(), t.display_title(), t.artist_names())
            });
            let next_track = st
                .queue
                .get(st.queue_index + 1)
                .map(|t| format!("{} — {}", t.display_title(), t.artist_names()))
                .unwrap_or_default();
            let is_liked = st
                .current_track
                .as_ref()
                .is_some_and(|t| st.liked_ids.contains(&t.id));
            let mode_tag = build_live_activity_mode_tag(
                st.dj_mixing,
                st.dj_enabled,
                &st.jam,
                st.wave_active,
            );
            let bpm = st
                .current_track
                .as_ref()
                .and_then(|t| {
                    st.dj_analyses
                        .get(&t.id)
                        .map(|a| a.bpm)
                        .or_else(|| st.wave_track_params.get(&t.id).and_then(|p| p.bpm))
                })
                .filter(|b| b.is_finite() && *b > 0.0 && *b < 400.0)
                .map(|b| b.round() as u16)
                .unwrap_or(0);
            let cover_path = st
                .current_cover_path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            (
                enabled,
                track_info,
                next_track,
                st.is_playing,
                is_liked,
                st.position_secs,
                st.duration_secs,
                st.playback_speed as f64,
                st.settings.mobile_lyrics_offset_ms,
                st.quality_badge.clone(),
                mode_tag,
                bpm,
                cover_path,
            )
        };

        let Some((track_id, title, artist)) = track_info.filter(|_| enabled) else {
            let was_active = {
                let mut prev = self.last_live_activity.lock();
                let active = prev.as_ref().is_some_and(|s| s.snap.active);
                *prev = None;
                active
            };
            if was_active {
                la_bridge::end_live_activity(true);
            }
            return;
        };

        if !track_id.is_empty() && !track_id.starts_with("generative:") {
            let needs_fetch = self.live_lyrics_requested.read().as_deref() != Some(track_id.as_str());
            if needs_fetch {
                {
                    let mut cur = self.live_lyrics.write();
                    if cur.as_ref().is_some_and(|l| l.track_id != track_id) {
                        *cur = None;
                    }
                }
                if let Some(cli) = self.client() {
                    let mut req = self.live_lyrics_requested.write();
                    if req.as_deref() != Some(track_id.as_str()) {
                        *req = Some(track_id.clone());
                        drop(req);
                        let tid = track_id.clone();
                        let lyrics_slot = Arc::clone(&self.live_lyrics);
                        let state_slot = Arc::clone(&self.state);
                        let wake = Arc::clone(&self.tick_wake);
                        self.rt_handle.spawn(async move {
                            if let Ok(lyr) = cli.get_lyrics(&tid).await {
                                let still_cur = state_slot
                                    .read()
                                    .current_track
                                    .as_ref()
                                    .is_some_and(|t| t.id == tid);
                                if still_cur {
                                    *lyrics_slot.write() = Some(lyr);
                                    wake.notify_one();
                                }
                            }
                        });
                    }
                }
            }
        }

        let safe_duration = if duration_raw.is_finite() && duration_raw > 0.0 {
            duration_raw
        } else {
            0.0
        };
        let safe_elapsed = if elapsed_raw.is_finite() && elapsed_raw > 0.0 {
            if safe_duration > 0.0 {
                elapsed_raw.min(safe_duration)
            } else {
                elapsed_raw
            }
        } else {
            0.0
        };
        let safe_speed = if speed_raw.is_finite() {
            speed_raw.clamp(0.25, 4.0)
        } else {
            1.0
        };
        let now_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        let anchor_epoch_secs = if is_playing && safe_duration > 0.0 {
            now_unix - (safe_elapsed / safe_speed)
        } else {
            0.0
        };
        let effective_pos = (safe_elapsed - (lyrics_offset_ms as f64 / 1000.0)).max(0.0);
        let (lyric_current, lyric_next) = self
            .live_lyrics
            .read()
            .as_ref()
            .filter(|l| l.track_id == track_id)
            .map(|l| active_lyric_pair(l, effective_pos))
            .unwrap_or_default();
        let (accent_hex, secondary_hex) = *self.live_activity_accent.read();

        let snap = LiveActivitySnapshot {
            active: true,
            track_id,
            title: truncate_utf8_chars(&title, 96),
            artist: truncate_utf8_chars(&artist, 96),
            next_track: truncate_utf8_chars(&next_track, 72),
            is_playing,
            is_liked,
            duration_secs: safe_duration,
            elapsed_secs: safe_elapsed,
            anchor_epoch_secs,
            playback_speed: safe_speed,
            lyric_current: truncate_utf8_chars(&lyric_current, 120),
            lyric_next: truncate_utf8_chars(&lyric_next, 100),
            quality_badge: truncate_utf8_chars(&quality_badge, 24),
            mode_tag: truncate_utf8_chars(&mode_tag, 24),
            bpm,
            accent_hex,
            secondary_hex,
            cover_path,
        };

        let now = Instant::now();
        let should_push = {
            let mut prev = self.last_live_activity.lock();
            if should_push_live_activity(prev.as_ref(), &snap, now) {
                *prev = Some(LiveActivitySyncState {
                    snap: snap.clone(),
                    pushed_at: now,
                });
                true
            } else {
                false
            }
        };
        if should_push {
            la_bridge::update_live_activity(&snap);
        }
    }

    /// Refresh the Android Auto / CarPlay browse tree from the current in-memory library & queue.
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    pub fn sync_mobile_browse_tree(&self) {}

    /// Refresh the Android Auto / CarPlay browse tree from the current in-memory library & queue.
    #[cfg(any(target_os = "android", target_os = "ios"))]
    pub fn sync_mobile_browse_tree(&self) {
        let st = self.state.read();

        let mut wave_items = vec![MobileMediaItem {
            id: "play:wave:default".into(),
            title: "Моя волна".into(),
            subtitle: "Запустить бесконечный поток".into(),
            art_url: String::new(),
            browsable: false,
            playable: true,
        }];
        for (i, p) in st.settings.wave_presets.iter().enumerate() {
            wave_items.push(MobileMediaItem {
                id: format!("play:wave:preset:{i}"),
                title: p.name.clone(),
                subtitle: if p.subtitle.is_empty() {
                    "Сохранённый пресет волны".into()
                } else {
                    p.subtitle.clone()
                },
                art_url: p.cover_url.clone().unwrap_or_default(),
                browsable: false,
                playable: true,
            });
        }
        for (i, p) in st.settings.recent_waves.iter().take(6).enumerate() {
            wave_items.push(MobileMediaItem {
                id: format!("play:wave:recent:{i}"),
                title: p.name.clone(),
                subtitle: "Недавняя волна".into(),
                art_url: p.cover_url.clone().unwrap_or_default(),
                browsable: false,
                playable: true,
            });
        }
        mobile_bridge::set_browse_children("wave", wave_items);

        let mut like_items = Vec::new();
        if !st.liked_tracks.is_empty() {
            like_items.push(MobileMediaItem {
                id: "play:likes:dj".into(),
                title: "Мне нравится — AI DJ Mix".into(),
                subtitle: format!("{} треков с бесшовным сведением", st.liked_tracks.len()),
                art_url: String::new(),
                browsable: false,
                playable: true,
            });
            like_items.push(MobileMediaItem {
                id: "play:likes:smart".into(),
                title: "Мне нравится — Smart Shuffle ✦".into(),
                subtitle: "Любимые + AI-подборки".into(),
                art_url: String::new(),
                browsable: false,
                playable: true,
            });
            for (i, t) in st.liked_tracks.iter().take(60).enumerate() {
                like_items.push(MobileMediaItem {
                    id: format!("play:like:{i}"),
                    title: t.display_title(),
                    subtitle: t.artist_names(),
                    art_url: t.cover_url(200).unwrap_or_default(),
                    browsable: false,
                    playable: true,
                });
            }
        }
        mobile_bridge::set_browse_children("likes", like_items);

        let pl_items: Vec<MobileMediaItem> = st
            .playlists
            .iter()
            .map(|p| MobileMediaItem {
                id: format!("play:pl:{}:{}", p.owner_uid(), p.kind),
                title: p.title.clone(),
                subtitle: format!("{} треков", p.track_count),
                art_url: p.cover_url(200).unwrap_or_default(),
                browsable: false,
                playable: true,
            })
            .collect();
        mobile_bridge::set_browse_children("playlists", pl_items);

        let queue_items: Vec<MobileMediaItem> = st
            .queue
            .iter()
            .enumerate()
            .skip(st.queue_index.saturating_sub(2))
            .take(50)
            .map(|(idx, t)| MobileMediaItem {
                id: format!("play:queue:{idx}"),
                title: t.display_title(),
                subtitle: t.artist_names(),
                art_url: t.cover_url(200).unwrap_or_default(),
                browsable: false,
                playable: true,
            })
            .collect();
        mobile_bridge::set_browse_children("queue", queue_items);

        let offline_items: Vec<MobileMediaItem> = st
            .offline_tracks
            .iter()
            .enumerate()
            .take(60)
            .map(|(idx, (t, _))| MobileMediaItem {
                id: format!("play:offline:{idx}"),
                title: t.display_title(),
                subtitle: t.artist_names(),
                art_url: t.cover_url(200).unwrap_or_default(),
                browsable: false,
                playable: true,
            })
            .collect();
        mobile_bridge::set_browse_children("offline", offline_items);
    }

    #[cfg(any(target_os = "android", target_os = "ios"))]
    pub(super) async fn handle_mobile_command(self: &Arc<Self>, cmd: MobileCommand) {
        match cmd {
            MobileCommand::Play => self.play(),
            MobileCommand::Pause => self.pause(),
            MobileCommand::PlayPause => self.toggle_play_pause(),
            MobileCommand::Stop => self.stop(),
            MobileCommand::Next => self.mobile_skip(true, true).await,
            MobileCommand::Previous => self.mobile_skip(false, true).await,
            MobileCommand::SeekMs(ms) => self.seek_secs(ms.max(0) as f64 / 1000.0).await,
            MobileCommand::ToggleLike => {
                let cur = self.state.read().current_track.clone();
                if let Some(t) = cur {
                    self.toggle_like_track(t).await;
                }
            }
            MobileCommand::ToggleDislike => {
                let cur = self.state.read().current_track.clone();
                if let Some(t) = cur {
                    self.dislike_track(t).await;
                }
            }
            MobileCommand::PlayMediaId(id) => {
                if id == "play:wave:default" {
                    #[cfg(any(target_os = "android", target_os = "ios"))]
                    self.resume_mobile_wave().await;
                    #[cfg(not(any(target_os = "android", target_os = "ios")))]
                    self.start_wave(vec!["user:onyourwave".into()], "Моя волна".into()).await;
                } else if let Some(rest) = id.strip_prefix("play:wave:preset:") {
                    if let Ok(idx) = rest.parse::<usize>() {
                        let preset = self.state.read().settings.wave_presets.get(idx).cloned();
                        if let Some(p) = preset {
                            self.start_wave(p.seeds, p.name).await;
                        }
                    }
                } else if let Some(rest) = id.strip_prefix("play:wave:recent:") {
                    if let Ok(idx) = rest.parse::<usize>() {
                        let preset = self.state.read().settings.recent_waves.get(idx).cloned();
                        if let Some(p) = preset {
                            self.start_wave(p.seeds, p.name).await;
                        }
                    }
                } else if id == "play:likes:dj" {
                    let tracks = self.state.read().liked_tracks.clone();
                    if !tracks.is_empty() {
                        self.play_queue_dj_mix(tracks, 0).await;
                    }
                } else if id == "play:likes:smart" {
                    let tracks = self.state.read().liked_tracks.clone();
                    if !tracks.is_empty() {
                        self.play_queue_smart_shuffle(tracks, Some("Мне нравится".into()))
                            .await;
                    }
                } else if let Some(rest) = id.strip_prefix("play:like:") {
                    if let Ok(idx) = rest.parse::<usize>() {
                        let tracks = self.state.read().liked_tracks.clone();
                        if idx < tracks.len() {
                            self.play_queue(tracks, idx, false).await;
                        }
                    }
                } else if let Some(rest) = id.strip_prefix("play:pl:") {
                    let mut parts = rest.split(':');
                    if let (Some(owner_s), Some(kind_s)) = (parts.next(), parts.next())
                        && let (Ok(owner), Ok(kind)) = (owner_s.parse::<u64>(), kind_s.parse::<u64>())
                            && let Some(client) = self.client()
                                && let Ok(pl) = client.get_playlist(owner, kind).await {
                                    let tracks: Vec<Track> = pl
                                        .tracks
                                        .into_iter()
                                        .filter_map(|item| item.track)
                                        .collect();
                                    if !tracks.is_empty() {
                                        self.play_queue(tracks, 0, false).await;
                                    }
                                }
                } else if let Some(rest) = id.strip_prefix("play:queue:") {
                    if let Ok(idx) = rest.parse::<usize>() {
                        self.jump_to_queue_index(idx).await;
                    }
                } else if let Some(rest) = id.strip_prefix("play:offline:")
                    && let Ok(idx) = rest.parse::<usize>() {
                        let tracks: Vec<Track> = self
                            .state
                            .read()
                            .offline_tracks
                            .iter()
                            .map(|(t, _)| t.clone())
                            .collect();
                        if idx < tracks.len() {
                            self.play_queue(tracks, idx, false).await;
                        }
                    }
            }
            MobileCommand::SearchAndPlay(query) => {
                let q = query.trim().to_string();
                if q.is_empty() {
                    #[cfg(any(target_os = "android", target_os = "ios"))]
                    self.resume_mobile_wave().await;
                    #[cfg(not(any(target_os = "android", target_os = "ios")))]
                    self.start_wave(vec!["user:onyourwave".into()], "Моя волна".into()).await;
                } else if let Some(client) = self.client()
                    && let Ok(res) = client.search(&q, "track", 0).await
                        && let Some(tr_res) = res.tracks
                            && !tr_res.results.is_empty() {
                                self.play_queue(tr_res.results, 0, false).await;
                            }
            }
        }
        self.sync_mobile_browse_tree();
        self.push_mpris_now().await;
        self.tick_wake.notify_one();
    }
}

fn mobile_status_code(has_track: bool, is_playing: bool, is_buffering: bool) -> u8 {
    if !has_track {
        0
    } else if is_playing && is_buffering {
        3
    } else if is_playing {
        1
    } else {
        2
    }
}

fn enrich_quality_badge(current: &str, stream_q: &str) -> Option<String> {
    if stream_q.is_empty() {
        return None;
    }
    if current == "MANIFEST" || current.starts_with("MANIFEST · ") {
        Some(format!("MANIFEST · {stream_q}"))
    } else if current == "LOCAL" || current.starts_with("LOCAL · ") {
        Some(format!("LOCAL · {stream_q}"))
    } else if (current == "FLAC" && stream_q.starts_with("FLAC ")) || current.is_empty() {
        Some(stream_q.to_string())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{enrich_quality_badge, mobile_status_code};

    #[test]
    fn paused_buffering_never_emits_state_buffering() {
        assert_eq!(mobile_status_code(false, false, false), 0); // stopped
        assert_eq!(mobile_status_code(false, false, true), 0); // stopped
        assert_eq!(mobile_status_code(true, false, true), 2); // paused even if buffering flag set
        assert_eq!(mobile_status_code(true, false, false), 2); // paused
        assert_eq!(mobile_status_code(true, true, true), 3); // buffering only when playing
        assert_eq!(mobile_status_code(true, true, false), 1); // playing
    }

    #[test]
    fn enrich_quality_badge_preserves_prefix_and_updates_detail() {
        assert_eq!(
            enrich_quality_badge("MANIFEST", "MP3 320").as_deref(),
            Some("MANIFEST · MP3 320")
        );
        assert_eq!(
            enrich_quality_badge("MANIFEST · MP3 192", "MP3 320").as_deref(),
            Some("MANIFEST · MP3 320")
        );
        assert_eq!(
            enrich_quality_badge("LOCAL", "FLAC 24/96k").as_deref(),
            Some("LOCAL · FLAC 24/96k")
        );
        assert_eq!(
            enrich_quality_badge("FLAC", "FLAC 16/44.1k").as_deref(),
            Some("FLAC 16/44.1k")
        );
        assert_eq!(enrich_quality_badge("AAC 256", "AAC 256"), None);
        assert_eq!(
            enrich_quality_badge("", "OPUS").as_deref(),
            Some("OPUS")
        );
    }

    #[test]
    fn live_activity_helpers_handle_utf8_lyrics_modes_and_throttling() {
        use super::{
            active_lyric_pair, build_live_activity_mode_tag, should_push_live_activity,
            truncate_utf8_chars, LiveActivitySyncState,
        };
        use crate::jam::{JamRole, JamSnapshot};
        use noctune_api::{LyricLine, TrackLyrics};
        use noctune_os_media::LiveActivitySnapshot;
        use std::time::{Duration, Instant};

        assert_eq!(truncate_utf8_chars("Привет, мир!", 7), "Привет…");
        assert_eq!(truncate_utf8_chars("Коротко", 10), "Коротко");

        let lyrics = TrackLyrics {
            track_id: "1".into(),
            synced: true,
            lines: vec![
                LyricLine { time_secs: 5.0, text: "Первая".into() },
                LyricLine { time_secs: 10.0, text: "   ".into() },
                LyricLine { time_secs: 12.0, text: "Вторая".into() },
                LyricLine { time_secs: 20.0, text: "Финал".into() },
            ],
            writers: vec![],
        };
        assert_eq!(active_lyric_pair(&lyrics, 1.0), ("".into(), "Первая".into()));
        assert_eq!(active_lyric_pair(&lyrics, 6.0), ("Первая".into(), "Вторая".into()));
        assert_eq!(active_lyric_pair(&lyrics, 21.0), ("Финал".into(), "".into()));
        let unsynced = TrackLyrics { synced: false, ..lyrics };
        assert_eq!(active_lyric_pair(&unsynced, 6.0), ("".into(), "".into()));

        let mut jam = JamSnapshot::default();
        assert_eq!(build_live_activity_mode_tag(true, true, &jam, true), "DJ · MIX");
        assert_eq!(build_live_activity_mode_tag(false, true, &jam, true), "DJ");
        assert_eq!(build_live_activity_mode_tag(false, false, &jam, true), "ВОЛНА");
        jam.role = JamRole::Host;
        jam.peer_count = 3;
        assert_eq!(build_live_activity_mode_tag(false, true, &jam, true), "JAM · 3");

        let base = LiveActivitySnapshot {
            active: true,
            track_id: "1".into(),
            is_playing: true,
            duration_secs: 180.0,
            elapsed_secs: 10.0,
            playback_speed: 1.0,
            ..Default::default()
        };
        let now = Instant::now();
        let prev = LiveActivitySyncState { snap: base.clone(), pushed_at: now - Duration::from_millis(500) };
        let small_tick = LiveActivitySnapshot { elapsed_secs: 10.5, ..base.clone() };
        assert!(!should_push_live_activity(Some(&prev), &small_tick, now));
        let big_seek = LiveActivitySnapshot { elapsed_secs: 25.0, ..base.clone() };
        assert!(should_push_live_activity(Some(&prev), &big_seek, now));
        let lyric_change = LiveActivitySnapshot { lyric_current: "Новая".into(), ..small_tick };
        assert!(should_push_live_activity(Some(&prev), &lyric_change, now));
    }
}
