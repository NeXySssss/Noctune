use crate::{
    ConnectConfig, ConnectEngine, ConnectEngineEvent, ConnectLocalState, ConnectUiSnapshot,
    CoreNotification, PlaybackOrigin, PlaybackTarget, PlayerCore, PreparedTransfer,
    RemoteStateView, TrackPlaceholderExt, TrackSource,
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use noctune_api::{Album, Artist, R128Info, Track};
use noctune_audio::{AudioCommand, DjSetMode, DjTransitionStyle};
use noctune_cache::{CloudSyncConfig, RepeatMode};
use noctune_connect_proto::{
    ClockState, ClockSyncAction, CompactAlbumMeta, CompactArtistMeta, CompactR128,
    CompactTrackMeta, DeviceKind, PlaybackClock, PlaybackContext, PlaybackOriginWire, QueueDelta,
    QueueDeltaOp, QueueItemRef, QueueManifest, QueueWindow, QueueWindowTrack, RemotePlaybackCmd,
    RepeatModeWire, TrackSourceWire, WaveFiltersSnapshot,
};
#[cfg(any(target_os = "android", target_os = "ios"))]
use noctune_os_media::{mobile_bridge, MobileCommand, MobileMediaItem, MobilePlaybackSnapshot};
use noctune_os_media::{
    mobile_bridge as la_bridge, DiscordPresence, LiveActivitySnapshot, MediaEvent,
    MediaStateSnapshot, PlaybackStatus,
};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

fn mpris_push_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

type BgHydrationEntry = (std::sync::Weak<parking_lot::RwLock<crate::PlayerUiState>>, u64);

fn bg_hydration_gens() -> &'static parking_lot::Mutex<HashMap<usize, BgHydrationEntry>> {
    static MAP: std::sync::OnceLock<parking_lot::Mutex<HashMap<usize, BgHydrationEntry>>> =
        std::sync::OnceLock::new();
    MAP.get_or_init(|| parking_lot::Mutex::new(HashMap::new()))
}

struct PendingUncensorRollback {
    state_weak: std::sync::Weak<parking_lot::RwLock<crate::PlayerUiState>>,
    transfer_id: u64,
    prev_policy: Option<noctune_connect_proto::ConnectUncensorPolicy>,
    prev_manifest: Option<Arc<crate::uncensor::ReplacementManifest>>,
    prev_manifest_urls: Vec<String>,
}

fn pending_uncensor_rollbacks(
) -> &'static parking_lot::Mutex<HashMap<usize, PendingUncensorRollback>> {
    static MAP: std::sync::OnceLock<parking_lot::Mutex<HashMap<usize, PendingUncensorRollback>>> =
        std::sync::OnceLock::new();
    MAP.get_or_init(|| parking_lot::Mutex::new(HashMap::new()))
}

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
        || p.origin != next.origin
        || (p.duration_secs - next.duration_secs).abs() > 0.5
        || (p.playback_speed - next.playback_speed).abs() > 0.01
    {
        return true;
    }
    if next.is_playing {
        let rate = if next.playback_speed.is_finite() {
            next.playback_speed.clamp(0.25, 4.0)
        } else {
            1.0
        };
        let expected =
            p.elapsed_secs + now.saturating_duration_since(prev.pushed_at).as_secs_f64() * rate;
        (next.elapsed_secs - expected).abs() > 1.5
    } else {
        (next.elapsed_secs - p.elapsed_secs).abs() > 0.5
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MprisFingerprint {
    status_code: u8,
    track_id: String,
    title: String,
    artists: Vec<String>,
    album: String,
    duration_bits: u64,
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
    origin: PlaybackOrigin,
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
        self.sync_local_yt_gateway_presence();
        if self.playback_target().is_remote() {
            let remote_clock = self.connect.remote_clock();
            let remote_pos_ms = self.connect.project_remote_pos_ms();
            let (changed, active) = {
                let mut st = self.state.write();
                let mut any_changed = false;
                if let Some(ms) = remote_pos_ms {
                    let mut pos = ms as f64 / 1000.0;
                    if st.duration_secs.is_finite() && st.duration_secs > 0.0 {
                        pos = pos.clamp(0.0, st.duration_secs);
                    }
                    if (st.position_secs - pos).abs() > 1e-3 {
                        st.position_secs = pos;
                        any_changed = true;
                    }
                }
                if let Some(ref clock) = remote_clock {
                    let playing = matches!(
                        clock.state,
                        ClockState::Playing | ClockState::DjTransition { .. }
                    );
                    let buffering = matches!(clock.state, ClockState::Buffering);
                    if st.is_playing != playing {
                        st.is_playing = playing;
                        any_changed = true;
                    }
                    if st.is_buffering != buffering {
                        st.is_buffering = buffering;
                        any_changed = true;
                    }
                    if clock.rate.is_finite() && clock.rate > 0.0 {
                        let clamped_rate = clock.rate.clamp(0.5, 2.0);
                        if (st.playback_speed - clamped_rate).abs() > 1e-3 {
                            st.playback_speed = clamped_rate;
                            any_changed = true;
                        }
                    }
                }
                (any_changed, st.is_playing || st.is_buffering)
            };
            let synced_live_activity = if sync_mpris || changed {
                self.push_mpris_now_inner().await
            } else {
                false
            };
            let manifest_pending = self.retry_remote_manifest_if_needed();
            if !synced_live_activity {
                self.sync_live_activity();
            }
            return active || manifest_pending;
        }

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
            let slew_active = self
                .clock_sync_slew_active
                .load(std::sync::atomic::Ordering::Acquire);
            let speed_changed = snap.track_id.is_some()
                && ((!slew_active && (st.playback_speed - snap.speed).abs() > 1e-5)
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
                if !self
                    .clock_sync_slew_active
                    .load(std::sync::atomic::Ordering::Acquire)
                {
                    st.playback_speed = snap.speed;
                }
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

        let pending_clock = self.clock_sync_target.read().clone();
        if !load_busy
            && !snap.is_buffering
            && snap.is_playing
            && snap
                .track_id
                .as_deref()
                .is_some_and(|sid| self.state.read().current_track.as_ref().is_some_and(|t| t.id == sid))
            && let Some(target_clock) = pending_clock
        {
            let action = self.apply_clock_sync_action(&target_clock).await;
            if matches!(action, ClockSyncAction::Noop | ClockSyncAction::Snap { .. }) {
                let mut slot = self.clock_sync_target.write();
                if slot.as_ref() == Some(&target_clock) {
                    *slot = None;
                }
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
            let remaining_secs = end_ts.saturating_mul(1000).saturating_sub(now_ms) as f64 / 1000.0;
            if remaining_secs <= 0.0 {
                let restore_vol = self
                    .sleep_fade_orig_vol
                    .write()
                    .take()
                    .unwrap_or(user_vol);
                self.state.write().sleep_timer_end_ts = None;
                self.pause();
                tokio::time::sleep(std::time::Duration::from_millis(40)).await;
                let is_muted = self.state.read().muted;
                let target_vol = if is_muted {
                    0.0
                } else if restore_vol.is_finite() {
                    restore_vol.clamp(0.0, 1.0)
                } else if user_vol.is_finite() {
                    user_vol.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                self.audio.send(AudioCommand::SetVolume(target_vol));
                self.emit(CoreNotification::Toast(
                    "Таймер сна: воспроизведение остановлено".into(),
                ));
                let synced_la = self.push_mpris_now_inner().await;
                if !synced_la {
                    self.sync_live_activity();
                }
                return false;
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
                if !self.state.read().muted && base_vol.is_finite() {
                    let factor = (remaining_secs / 10.0).clamp(0.0, 1.0) as f32;
                    self.audio
                        .send(AudioCommand::SetVolume((base_vol * factor).clamp(0.0, 1.0)));
                }
            }
        }

        if let Some(next_id) = gapless_next {
            // Audio engine already switched seamlessly to the preloaded next track!
            self.play_generation
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            self.report_previous_play(true).await;

            let sleep_after = self.state.write().finish_sleep_track();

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
                    if let Some((bid, mut badge, uncensor_badge, origin)) =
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
                            st.current_playback_origin = origin;
                        } else {
                            st.quality_badge.clear();
                            st.current_track_uncensor_badge = None;
                            st.current_playback_origin = if tr.is_youtube() {
                                PlaybackOrigin::Yt
                            } else {
                                PlaybackOrigin::YmFlac
                            };
                        }
                    } else {
                        st.quality_badge.clear();
                        st.current_track_uncensor_badge = None;
                        st.current_playback_origin = if tr.is_youtube() {
                            PlaybackOrigin::Yt
                        } else {
                            PlaybackOrigin::YmFlac
                        };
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
                    if !self.is_headless_speaker {
                        let _ = self.cache.record_history(&tr);
                        self.state.write().history_tracks = self.cache.load_history(100);
                    }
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
            // (including YouTube 403/410 stream URL expiry) before ever skipping ahead to the next track!
            if snap.last_finished_was_error {
                let (cur_id, origin, pos, dur) = {
                    let st = self.state.read();
                    (
                        st.current_track.as_ref().map(|t| t.id.clone()),
                        st.current_playback_origin,
                        st.position_secs,
                        st.duration_secs,
                    )
                };
                let is_yt_http_expired = matches!(snap.last_error_http_status, Some(403 | 410))
                    && (origin.is_youtube()
                        || cur_id
                            .as_deref()
                            .is_some_and(|id| id.starts_with(noctune_api::YT_ID_PREFIX)));
                let can_recover_pos = if is_yt_http_expired {
                    dur <= 0.0 || pos < (dur - 0.5).max(0.5)
                } else {
                    dur <= 0.0 || pos < (dur - 4.0).max(1.0)
                };
                if let Some(tid) = cur_id
                    && can_recover_pos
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
                        if is_yt_http_expired {
                            self.invalidate_yt_stream_for_track(Some(&tid), origin);
                            crate::diagnostics::record_diag_event(
                                "yt_url_expired_recover",
                                format!(
                                    "id={tid} status={:?} pos={pos:.2} attempt={attempt}",
                                    snap.last_error_http_status
                                ),
                            );
                        } else {
                            noctune_audio::record_network_issue();
                            crate::diagnostics::record_diag_event(
                                "mid_track_recover",
                                format!("id={tid} pos={pos:.2} attempt={attempt}"),
                            );
                        }
                        if attempt == 1 {
                            self.emit(CoreNotification::Toast(if is_yt_http_expired {
                                "Ссылка YouTube истекла — обновляю поток…".into()
                            } else {
                                "Связь прервалась — переподключаю трек…".into()
                            }));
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
            let sleep_after = !snap.last_finished_was_error && self.state.write().finish_sleep_track();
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
                if snap.last_finished_was_error {
                    let has_next = {
                        let st = self.state.read();
                        st.queue_index + 1 < st.queue.len()
                    };
                    if has_next {
                        self.emit(CoreNotification::Toast(
                            "Не удалось восстановить трек — перехожу к следующему".into(),
                        ));
                        self.next_track().await;
                    } else {
                        self.pause();
                        self.emit(CoreNotification::Toast(
                            "Не удалось восстановить трек — воспроизведение остановлено".into(),
                        ));
                        let synced_la = self.push_mpris_now_inner().await;
                        if !synced_la {
                            self.sync_live_activity();
                        }
                        return false;
                    }
                } else {
                    self.play_current_index(true).await;
                    self.sync_mobile_browse_tree();
                }
            } else {
                self.next_track().await;
            }
        } else {
            if !load_busy
                && !snap.is_buffering
                && snap.track_id.is_none()
                && snap.expired_yt_open.is_some()
                && let Some(failed_id) = self.audio.take_expired_yt_open()
            {
                let (cur_id, origin, pos) = {
                    let st = self.state.read();
                    (
                        st.current_track.as_ref().map(|t| t.id.clone()),
                        st.current_playback_origin,
                        st.position_secs,
                    )
                };
                if let Some(tid) = cur_id
                    && tid == failed_id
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
                        self.invalidate_yt_stream_for_track(Some(&tid), origin);
                        crate::diagnostics::record_diag_event(
                            "yt_url_expired_open_recover",
                            format!(
                                "id={tid} status={:?} pos={pos:.2} attempt={attempt}",
                                snap.last_error_http_status
                            ),
                        );
                        if attempt == 1 {
                            self.emit(CoreNotification::Toast(
                                "Ссылка YouTube истекла — обновляю поток…".into(),
                            ));
                        }
                        self.play_current_index_at(true, pos).await;
                        return true;
                    }
                    self.emit(CoreNotification::Toast(
                        "Не удалось обновить ссылку YouTube. Перехожу к следующему треку".into(),
                    ));
                    self.next_track().await;
                    return true;
                }
            }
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
        if transition_sync || gapless_switched || finished_now {
            self.publish_connect_state();
            if gapless_switched {
                self.publish_connect_queue_window();
            }
        } else {
            if self
                .connect_window_dirty
                .load(std::sync::atomic::Ordering::Acquire)
            {
                let due = self
                    .last_connect_window_pub
                    .lock()
                    .is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(400));
                if due {
                    self.publish_connect_queue_window();
                }
            }
            if snap.is_playing {
                let clock_due = self
                    .last_connect_clock_pub
                    .lock()
                    .is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(2));
                if clock_due {
                    self.publish_connect_clock();
                }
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
            || self
                .connect_window_dirty
                .load(std::sync::atomic::Ordering::Acquire)
    }

    pub async fn push_mpris_now(&self) {
        let _ = self.push_mpris_now_inner().await;
    }

    async fn push_mpris_now_inner(&self) -> bool {
        let _serial = mpris_push_lock().lock().await;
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
            let safe_pos = if st.position_secs.is_finite() {
                st.position_secs.max(0.0)
            } else {
                0.0
            };
            let safe_dur = if st.duration_secs.is_finite() {
                st.duration_secs.max(0.0)
            } else {
                0.0
            };
            let position_bucket = if playing {
                safe_pos as i64
            } else {
                (safe_pos * 100.0) as i64
            };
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
            let media_origin = st.current_playback_origin.to_media_origin();
            let fp = MprisFingerprint {
                status_code,
                track_id: cur_track_id.to_string(),
                title: title.clone(),
                artists: artists.clone(),
                album: album.clone(),
                duration_bits: safe_dur.to_bits(),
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
                origin: st.current_playback_origin,
            };
            {
                let mut prev = self.last_mpris_fp.lock();
                if prev.as_ref() == Some(&fp) {
                    return false;
                }
                *prev = Some(fp);
            }

            let dp = if st.settings.discord_rpc_enabled && (playing || show_paused) {
                DiscordPresence {
                    track_id: track_id.clone(),
                    title: title.clone(),
                    artist: artists.join(", "),
                    album: album.clone(),
                    cover_url: if st.settings.discord_show_cover { http_cover } else { String::new() },
                    track_url: track_url.clone(),
                    position_secs: safe_pos,
                    duration_secs: safe_dur,
                    is_playing: playing,
                    show_time: st.settings.discord_show_time,
                    origin: media_origin,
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
                    position_ms: (safe_pos * 1000.0) as i64,
                    duration_ms: (safe_dur * 1000.0) as i64,
                    speed: st.playback_speed,
                    is_liked,
                    is_disliked,
                    can_next: !st.queue.is_empty(),
                    can_prev: !st.queue.is_empty(),
                    dj_active: st.dj_enabled,
                    wave_active: st.wave_active,
                    origin: media_origin,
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
                duration_us: (safe_dur * 1_000_000.0) as i64,
                position_us: (safe_pos * 1_000_000.0) as i64,
                volume: if st.muted { 0.0 } else { st.volume as f64 },
                playback_speed: st.playback_speed as f64,
                shuffle: st.shuffle,
                repeat: st.repeat,
                can_go_next: !st.queue.is_empty(),
                can_go_previous: !st.queue.is_empty(),
                is_liked,
                origin: media_origin,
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
        drop(_serial);
        self.sync_live_activity();
        true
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
        let (
            enabled,
            track_info,
            next_track,
            is_playing,
            is_liked,
            elapsed_raw,
            duration_raw,
            speed_raw,
            lyrics_offset_ms,
            quality_badge,
            mode_tag,
            bpm,
            cover_path,
            track_duration_ms,
            playback_origin,
        ) = {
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
            let track_duration_ms = st.current_track.as_ref().map(|t| t.duration_ms).unwrap_or(0);
            let playback_origin = st.current_playback_origin.to_media_origin();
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
                track_duration_ms,
                playback_origin,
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
                let cli_opt = self.client();
                let yt_enabled = self.is_youtube_enabled();
                if cli_opt.is_some() || yt_enabled {
                    let mut req = self.live_lyrics_requested.write();
                    if req.as_deref() != Some(track_id.as_str()) {
                        *req = Some(track_id.clone());
                        drop(req);
                        let tid = track_id.clone();
                        let meta_title = title.clone();
                        let meta_artist = artist.clone();
                        let cache = Arc::clone(&self.cache);
                        let lyrics_slot = Arc::clone(&self.live_lyrics);
                        let state_slot = Arc::clone(&self.state);
                        let wake = Arc::clone(&self.tick_wake);
                        let yt_client = self.yt.client_arc().clone();
                        let http = self.http.clone();
                        self.rt_handle.spawn(async move {
                            let yt_vid = tid
                                .strip_prefix(noctune_api::YT_ID_PREFIX)
                                .map(str::to_string);
                            let mut lyr_opt = if let Some(ref cli) = cli_opt {
                                if let Some(ref vid) = yt_vid {
                                    let linked =
                                        if let Some(link) = cache.get_canonical_link_for_yt(vid) {
                                            cli.get_lyrics(&link.ym_track_id)
                                                .await
                                                .ok()
                                                .filter(|l| !l.lines.is_empty())
                                        } else {
                                            None
                                        };
                                    if linked.is_some() {
                                        linked
                                    } else if !meta_title.is_empty() {
                                        let query = if meta_artist.is_empty() {
                                            meta_title.clone()
                                        } else {
                                            format!("{meta_artist} {meta_title}")
                                        };
                                        let mut found_lyr = None;
                                        if let Ok(sr) = cli.search(&query, "track", 0).await
                                            && let Some(tracks) = sr.tracks
                                            && let Some(cand) =
                                                tracks.results.into_iter().find(|cand| {
                                                    noctune_cache::is_canonical_track_match(
                                                        &cand.artist_names(),
                                                        &cand.display_title(),
                                                        cand.duration_ms,
                                                        None,
                                                        &meta_artist,
                                                        &meta_title,
                                                        track_duration_ms,
                                                        None,
                                                    )
                                                })
                                        {
                                            found_lyr = cli
                                                .get_lyrics(&cand.id)
                                                .await
                                                .ok()
                                                .filter(|l| !l.lines.is_empty());
                                        }
                                        found_lyr
                                    } else {
                                        None
                                    }
                                } else {
                                    cli.get_lyrics(&tid)
                                        .await
                                        .ok()
                                        .filter(|l| !l.lines.is_empty())
                                }
                            } else {
                                None
                            };

                            if lyr_opt.is_none() {
                                let yt_model = if yt_enabled
                                    && let Some(ref vid) = yt_vid
                                {
                                    yt_client
                                        .get_lyrics(vid)
                                        .await
                                        .ok()
                                        .flatten()
                                        .map(|yl| crate::ytmusic::yt_lyrics_to_model(&tid, yl))
                                        .filter(|l| !l.lines.is_empty())
                                } else {
                                    None
                                };
                                if yt_model.as_ref().is_some_and(|l| l.synced) {
                                    lyr_opt = yt_model;
                                } else {
                                    let dur_secs =
                                        (track_duration_ms > 0).then_some(track_duration_ms / 1000);
                                    let lrclib = crate::library::fetch_lrclib_lyrics(
                                        &http,
                                        &tid,
                                        &meta_title,
                                        &meta_artist,
                                        dur_secs,
                                    )
                                    .await;
                                    if lrclib.as_ref().is_some_and(|l| l.synced && !l.lines.is_empty()) {
                                        lyr_opt = lrclib;
                                    } else {
                                        lyr_opt = yt_model.or(lrclib);
                                    }
                                }
                            }

                            if let Some(mut lyr) = lyr_opt {
                                lyr.track_id = tid.clone();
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
            origin: playback_origin,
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
                    self.resume_mobile_wave().await;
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
                    {
                        self.play_playlist_by_id(owner, kind).await;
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
                    self.resume_mobile_wave().await;
                } else if let Some(client) = self.client() {
                    if let Ok(res) = client.search(&q, "track", 0).await
                        && let Some(tr_res) = res.tracks
                        && !tr_res.results.is_empty()
                    {
                        self.play_queue(tr_res.results, 0, false).await;
                    }
                } else if self.is_youtube_enabled()
                    && let Ok(res) = self
                        .yt
                        .client()
                        .search(&q, noctune_ytmusic::YtSearchFilter::Songs)
                        .await
                {
                    let tracks: Vec<Track> = res
                        .tracks
                        .iter()
                        .map(crate::ytmusic::yt_track_to_model)
                        .collect();
                    if !tracks.is_empty() {
                        let _ = self.cache.upsert_tracks(&tracks);
                        self.play_queue(tracks, 0, false).await;
                    }
                }
            }
        }
        self.sync_mobile_browse_tree();
        self.push_mpris_now().await;
        self.tick_wake.notify_one();
    }

    // ─────────────────────────── Noctune Connect v2 Facade & Bridge ───────────────────────────

    pub fn connect_engine(&self) -> &ConnectEngine {
        &self.connect
    }

    pub fn playback_target(&self) -> PlaybackTarget {
        self.connect.playback_target()
    }

    pub fn connect_snapshot(&self) -> ConnectUiSnapshot {
        self.connect.snapshot()
    }

    pub fn connect_config(&self) -> ConnectConfig {
        self.connect.config()
    }

    pub fn connect_set_config(&self, config: ConnectConfig) {
        {
            let mut st = self.state.write();
            st.connect.enabled = config.enabled;
            st.connect.relay_mode = config.relay_mode;
            st.connect.coordinator_url = config.effective_coordinator_url();
            st.connect.private_relay_url = config.private_relay_url.clone();
            if !config.device_name.trim().is_empty() {
                st.connect.self_device_name = config.device_name.clone();
            }
        }
        self.connect.update_config(config);
    }

    pub fn connect_derive_from_sync(&self) {
        let sync = {
            let cfg = self.sync_config.read().clone();
            if cfg.is_configured() {
                cfg
            } else {
                CloudSyncConfig::load()
            }
        };
        self.connect.derive_room_from_cloud_sync(sync);
    }

    pub fn connect_create_spake2_code(&self) {
        self.connect.create_spake2_code();
    }

    pub fn connect_cancel_spake2_code(&self) {
        self.connect.cancel_spake2_code();
    }

    pub fn connect_join_spake2_code(&self, code: String) {
        self.connect.join_spake2_code(code);
    }

    pub fn connect_pair_qr_uri(&self, uri: String) {
        self.connect.pair_with_uri(uri);
    }

    pub fn connect_refresh_qr(&self) {
        self.connect.refresh_pairing_qr();
    }

    pub fn connect_transfer_to(&self, target_device_id: String) {
        self.record_user_action();
        if self.playback_target().is_local() {
            let local_state = self.build_connect_local_state();
            self.connect.update_local_state(local_state);
        }
        self.connect.transfer_playback(target_device_id);
    }

    pub fn connect_listen_here(&self) {
        self.record_user_action();
        self.connect.listen_here();
    }

    pub fn connect_revoke_device(&self, target_device_id: String) {
        self.connect.revoke_device(target_device_id);
    }

    pub fn connect_set_active_volume(&self, volume: f32) {
        let v = volume.clamp(0.0, 1.0);
        if self.playback_target().is_remote() {
            {
                let mut st = self.state.write();
                st.connect.active_device_volume = v;
                if v > 0.0 {
                    st.connect.active_device_muted = false;
                }
            }
            const REMOTE_VOL_MIN_INTERVAL: std::time::Duration =
                std::time::Duration::from_millis(40);
            let now = std::time::Instant::now();
            // Single mutex guards check + queue + schedule so a flush task can never
            // emit a stale volume after a newer drag value.
            let (send_now, wait_dur) = {
                let mut g = self.remote_vol_coalesce.lock();
                let elapsed_ok = g
                    .last_sent_at
                    .is_none_or(|t| now.saturating_duration_since(t) >= REMOTE_VOL_MIN_INTERVAL);
                if elapsed_ok && g.pending.is_none() {
                    g.last_sent_at = Some(now);
                    (true, None)
                } else {
                    g.pending = Some(v);
                    if !g.flush_scheduled {
                        g.flush_scheduled = true;
                        let rem = g
                            .last_sent_at
                            .map(|t| {
                                REMOTE_VOL_MIN_INTERVAL
                                    .saturating_sub(now.saturating_duration_since(t))
                            })
                            .unwrap_or(REMOTE_VOL_MIN_INTERVAL);
                        (false, Some(rem))
                    } else {
                        (false, None)
                    }
                }
            };
            if send_now {
                self.send_remote_cmd(RemotePlaybackCmd::SetVolume { volume: v });
            } else {
                self.last_remote_vol_cmd_ms.store(
                    self.connect.now_server_ms(),
                    std::sync::atomic::Ordering::Release,
                );
                if let Some(delay) = wait_dur {
                    let connect = self.connect.clone();
                    let coalesce = self.remote_vol_coalesce.clone();
                    let last_vol_ms = self.last_remote_vol_cmd_ms.clone();
                    self.rt_handle.spawn(async move {
                        if !delay.is_zero() {
                            tokio::time::sleep(delay).await;
                        }
                        let to_send = {
                            let mut g = coalesce.lock();
                            g.flush_scheduled = false;
                            let val = g.pending.take();
                            if val.is_some() {
                                g.last_sent_at = Some(std::time::Instant::now());
                            }
                            val
                        };
                        if let Some(vol) = to_send {
                            last_vol_ms.store(
                                connect.now_server_ms(),
                                std::sync::atomic::Ordering::Release,
                            );
                            connect.send_remote_command(RemotePlaybackCmd::SetVolume {
                                volume: vol,
                            });
                        }
                    });
                }
            }
        } else {
            self.set_volume_local(v);
        }
    }

    pub fn connect_set_active_muted(&self, muted: bool) {
        if self.playback_target().is_remote() {
            self.state.write().connect.active_device_muted = muted;
            self.send_remote_cmd(RemotePlaybackCmd::SetMuted { muted });
        } else {
            self.set_muted_local(muted);
        }
    }

    fn is_local_playback_active(&self) -> bool {
        let st = self.state.read();
        self.playback_target().is_local()
            && (st.is_playing
                || st.is_buffering
                || self.loading_inflight.load(std::sync::atomic::Ordering::Acquire) > 0)
    }

    pub fn on_mobile_background(&self) {
        self.app_in_background
            .store(true, std::sync::atomic::Ordering::Release);
        let is_local_active = self.is_local_playback_active();
        self.connect.set_backgrounded(true, is_local_active);
    }

    pub fn on_mobile_foreground(&self) {
        self.app_in_background
            .store(false, std::sync::atomic::Ordering::Release);
        let is_local_active = self.is_local_playback_active();
        self.connect.set_backgrounded(false, is_local_active);
        self.tick_wake.notify_one();
    }

    pub(crate) fn notify_connect_background_pause_check(&self) {
        if self
            .app_in_background
            .load(std::sync::atomic::Ordering::Acquire)
        {
            let is_local_active = self.is_local_playback_active();
            self.connect.set_backgrounded(true, is_local_active);
        }
    }

    pub(crate) fn send_remote_cmd(&self, cmd: RemotePlaybackCmd) {
        self.record_user_action();
        let now_srv = self.connect.now_server_ms();
        match &cmd {
            RemotePlaybackCmd::Play
            | RemotePlaybackCmd::Pause
            | RemotePlaybackCmd::TogglePause
            | RemotePlaybackCmd::Stop
            | RemotePlaybackCmd::Seek { .. }
            | RemotePlaybackCmd::NextTrack
            | RemotePlaybackCmd::PrevTrack => {
                self.last_remote_transport_cmd_ms
                    .store(now_srv, std::sync::atomic::Ordering::Release);
            }
            RemotePlaybackCmd::SetVolume { .. } | RemotePlaybackCmd::SetMuted { .. } => {
                self.last_remote_vol_cmd_ms
                    .store(now_srv, std::sync::atomic::Ordering::Release);
            }
            _ => {}
        }
        self.connect.send_remote_command(cmd);
    }

    fn is_stale_remote_transport_clock(&self, clock_updated_at_ms: i64, now_server_ms: i64) -> bool {
        is_stale_remote_update(
            self.last_remote_transport_cmd_ms
                .load(std::sync::atomic::Ordering::Acquire),
            clock_updated_at_ms,
            now_server_ms,
        )
    }

    fn is_stale_remote_vol_clock(&self, clock_updated_at_ms: i64, now_server_ms: i64) -> bool {
        is_stale_remote_update(
            self.last_remote_vol_cmd_ms
                .load(std::sync::atomic::Ordering::Acquire),
            clock_updated_at_ms,
            now_server_ms,
        )
    }

    pub(crate) fn build_connect_local_state(&self) -> ConnectLocalState {
        let snap = self.audio.snapshot();
        let pos_ms = (self.live_position_secs().max(0.0) * 1000.0).round() as u64;
        let last_user_action_ms = self
            .last_user_action_ms
            .load(std::sync::atomic::Ordering::Acquire);
        let mut st = self.state.write();
        st.ensure_queue_item_ids_sync();
        let active_item_id = st.active_queue_item_id();
        let dj_next_item_id = if snap.dj_mixing {
            snap.dj_next_track_id.as_deref().and_then(|nid| {
                st.queue
                    .iter()
                    .zip(st.queue_item_ids.iter())
                    .find(|(t, _)| t.id == nid)
                    .map(|(_, &qid)| qid)
            })
        } else {
            None
        };
        let context = build_playback_context(&st, &self.active_playback_context.read());
        let is_playing = st.is_playing;
        let is_buffering = st.is_buffering;
        let speed_pitch = if st.playback_speed.is_finite() && st.playback_speed > 0.0 {
            st.playback_speed
        } else {
            1.0
        };
        let dj_enabled = st.dj_enabled;
        let volume = st.volume;
        let muted = st.muted;
        let shuffle = st.shuffle;
        let smart_shuffle = st.smart_shuffle;
        let repeat = repeat_to_wire(st.repeat);
        let queue_rev = st.queue_revision;
        let cur_origin = st.current_playback_origin;
        let current_track = st.current_track.as_ref().map(|t| {
            let mut compact = track_to_compact(t);
            compact.playback_origin = Some(cur_origin.to_wire());
            compact
        });
        drop(st);
        let uncensor = Some(self.build_connect_uncensor_policy());
        ConnectLocalState {
            is_playing,
            is_buffering,
            position_ms: pos_ms,
            speed_pitch,
            dj_enabled,
            dj_mixing: snap.dj_mixing,
            dj_next_item_id,
            dj_mix_progress: snap.dj_mix_progress,
            volume,
            muted,
            shuffle,
            smart_shuffle,
            repeat,
            queue_rev,
            active_item_id,
            current_track,
            context,
            last_user_action_ms,
            uncensor,
        }
    }

    pub(crate) fn publish_connect_state(&self) {
        if self.playback_target().is_remote() {
            return;
        }
        let local_state = self.build_connect_local_state();
        *self.last_connect_state_pub.lock() = Some(Instant::now());
        *self.last_connect_clock_pub.lock() = Some(Instant::now());
        self.connect.update_local_state(local_state);
    }

    pub(crate) fn publish_connect_clock(&self) {
        if self.playback_target().is_remote() || !self.connect.is_connected() {
            return;
        }
        let local_state = self.build_connect_local_state();
        let clock = local_state.to_playback_clock(self.connect.now_server_ms());
        *self.last_connect_clock_pub.lock() = Some(Instant::now());
        self.connect.publish_clock_sync(clock);
    }

    pub(crate) fn build_connect_queue_manifest_and_window(
        &self,
    ) -> (QueueManifest, QueueWindow) {
        let mut st = self.state.write();
        st.ensure_queue_item_ids_sync();
        let items: Vec<QueueItemRef> = st
            .queue_item_ids
            .iter()
            .zip(st.queue.iter())
            .map(|(&qid, tr)| QueueItemRef {
                queue_item_id: qid,
                track_id: tr.id.clone(),
            })
            .collect();
        let active_item_id = st.active_queue_item_id();
        let shuffle_order = st.shuffle.then(|| st.queue_item_ids.clone());
        let context = build_playback_context(&st, &self.active_playback_context.read());
        let manifest = QueueManifest {
            queue_rev: st.queue_revision,
            items,
            active_item_id,
            shuffle_order,
            repeat: repeat_to_wire(st.repeat),
            context,
            ai_injected_ids: st.ai_injected_ids.iter().cloned().collect(),
        };

        let len = st.queue.len();
        let win_tracks = if len == 0 {
            Vec::new()
        } else {
            let idx = st.queue_index.min(len - 1);
            let start = idx.saturating_sub(noctune_connect_proto::QUEUE_WINDOW_BEFORE);
            let end = (idx + noctune_connect_proto::QUEUE_WINDOW_AFTER + 1).min(len);
            (start..end)
                .map(|i| QueueWindowTrack {
                    queue_item_id: st.queue_item_ids[i],
                    track: track_to_compact(&st.queue[i]),
                })
                .collect()
        };
        let window = QueueWindow {
            queue_rev: st.queue_revision,
            center_item_id: active_item_id,
            tracks: win_tracks,
        };
        (manifest, window)
    }

    pub(crate) fn publish_connect_queue_manifest(&self) {
        if self.playback_target().is_remote() || !self.connect.is_connected() {
            return;
        }
        let (manifest, window) = self.build_connect_queue_manifest_and_window();
        let now = Instant::now();
        *self.last_connect_manifest_pub.lock() = Some((manifest.queue_rev, now));
        *self.last_connect_window_pub.lock() = Some(now);
        self.connect_window_dirty
            .store(false, std::sync::atomic::Ordering::Release);
        self.connect.publish_queue_manifest(manifest, Some(window));
    }

    pub(crate) fn publish_connect_queue_window(&self) {
        if self.playback_target().is_remote() || !self.connect.is_connected() {
            return;
        }
        const WINDOW_COOLDOWN: std::time::Duration = std::time::Duration::from_millis(400);
        let now = Instant::now();
        {
            let mut last = self.last_connect_window_pub.lock();
            if last.is_some_and(|t| now.saturating_duration_since(t) < WINDOW_COOLDOWN) {
                self.connect_window_dirty
                    .store(true, std::sync::atomic::Ordering::Release);
                drop(last);
                self.tick_wake.notify_one();
                return;
            }
            *last = Some(now);
        }
        self.connect_window_dirty
            .store(false, std::sync::atomic::Ordering::Release);
        let (_, window) = self.build_connect_queue_manifest_and_window();
        self.connect.publish_queue_window(window);
    }

    pub(crate) fn reset_remote_manifest_sync(&self) {
        *self.remote_manifest_sync.lock() = crate::RemoteManifestSyncState::default();
    }

    pub(crate) fn maybe_request_remote_manifest(&self, target_rev: u64) {
        if !self.playback_target().is_remote() || target_rev == 0 {
            return;
        }
        let cur_rev = self
            .remote_manifest
            .read()
            .as_ref()
            .map(|m| m.queue_rev)
            .unwrap_or(0);
        if cur_rev >= target_rev {
            let mut sync = self.remote_manifest_sync.lock();
            if sync.expected_rev <= cur_rev {
                *sync = crate::RemoteManifestSyncState::default();
            }
            return;
        }
        const MANIFEST_NEW_REV_COOLDOWN: std::time::Duration =
            std::time::Duration::from_millis(120);
        const MANIFEST_RETRY_COOLDOWN: std::time::Duration =
            std::time::Duration::from_millis(600);
        let now = Instant::now();
        let req_rev = {
            let mut sync = self.remote_manifest_sync.lock();
            sync.expected_rev = sync.expected_rev.max(target_rev);
            let should_send = match sync.last_requested_at {
                None => true,
                Some(at) => {
                    let elapsed = now.saturating_duration_since(at);
                    (sync.expected_rev > sync.last_requested_rev
                        && elapsed >= MANIFEST_NEW_REV_COOLDOWN)
                        || elapsed >= MANIFEST_RETRY_COOLDOWN
                }
            };
            if !should_send {
                return;
            }
            sync.last_requested_rev = sync.expected_rev;
            sync.last_requested_at = Some(now);
            sync.expected_rev
        };
        self.connect.request_queue_manifest(req_rev);
        self.tick_wake.notify_one();
    }

    pub(crate) fn retry_remote_manifest_if_needed(&self) -> bool {
        if !self.playback_target().is_remote() {
            return false;
        }
        let expected_rev = self.remote_manifest_sync.lock().expected_rev;
        if expected_rev == 0 {
            return false;
        }
        let cur_rev = self
            .remote_manifest
            .read()
            .as_ref()
            .map(|m| m.queue_rev)
            .unwrap_or(0);
        if cur_rev >= expected_rev {
            let mut sync = self.remote_manifest_sync.lock();
            if sync.expected_rev <= cur_rev {
                *sync = crate::RemoteManifestSyncState::default();
            }
            return false;
        }
        self.maybe_request_remote_manifest(expected_rev);
        true
    }

    pub(crate) fn publish_connect_queue_delta(&self, delta: QueueDelta) {
        if self.playback_target().is_remote() || !self.connect.is_connected() {
            return;
        }
        self.connect.publish_queue_delta(delta);
    }

    /// Lazily hydrate out-of-window placeholder tracks in `st.queue[range]`
    /// via `NoctuneApiClient::get_tracks` (Yandex) and `CacheStore`/`YtMusicClient` (`yt:`).
    pub fn hydrate_queue_range(self: &Arc<Self>, range: std::ops::Range<usize>) {
        let cli_opt = self.client();
        let yt_enabled = self.is_youtube_enabled();
        let ids_to_fetch: Vec<String> = {
            let st = self.state.read();
            let len = st.queue.len();
            if len == 0 || range.start >= len {
                return;
            }
            let start = range.start;
            let end = range.end.min(len);
            let mut inf = self.hydrated_inflight.write();
            let mut unique = Vec::new();
            let mut seen = HashSet::new();
            for tr in &st.queue[start..end] {
                if tr.is_placeholder()
                    && !tr.id.is_empty()
                    && ((tr.id.starts_with(noctune_api::YT_ID_PREFIX) && yt_enabled)
                        || cli_opt.is_some())
                    && !inf.contains(&tr.id)
                    && seen.insert(tr.id.clone())
                {
                    inf.insert(tr.id.clone());
                    unique.push(tr.id.clone());
                }
            }
            unique
        };
        if ids_to_fetch.is_empty() {
            return;
        }
        let me = self.clone();
        self.rt_handle.spawn(async move {
            let (yt_ids, ym_ids): (Vec<String>, Vec<String>) = ids_to_fetch
                .into_iter()
                .partition(|id| id.starts_with(noctune_api::YT_ID_PREFIX));

            let mut resolved_all: Vec<Track> = Vec::new();

            if !yt_ids.is_empty() {
                let mut uncached_yt = Vec::new();
                for yt_id in yt_ids {
                    if let Some(cached) = me.cache.get_track(&yt_id)
                        && !cached.is_placeholder()
                    {
                        resolved_all.push(cached);
                        me.hydrated_inflight.write().remove(&yt_id);
                    } else if me.is_youtube_enabled() {
                        uncached_yt.push(yt_id);
                    } else {
                        me.hydrated_inflight.write().remove(&yt_id);
                    }
                }
                if !uncached_yt.is_empty() {
                    use futures_util::StreamExt;
                    let fetched: Vec<Track> = futures_util::stream::iter(uncached_yt)
                        .map(|yt_id| {
                            let me = me.clone();
                            async move {
                                let out = if me.is_youtube_enabled()
                                    && let Some(vid) = yt_id.strip_prefix(noctune_api::YT_ID_PREFIX)
                                    && let Ok(Some(meta)) =
                                        me.yt.client_arc().get_track_meta(vid).await
                                {
                                    Some(crate::ytmusic::yt_track_to_model(&meta))
                                } else {
                                    None
                                };
                                me.hydrated_inflight.write().remove(&yt_id);
                                out
                            }
                        })
                        .buffer_unordered(4)
                        .filter_map(|opt| async move { opt })
                        .collect()
                        .await;
                    if !fetched.is_empty() {
                        let _ = me.cache.upsert_tracks(&fetched);
                        resolved_all.extend(fetched);
                    }
                }
            }

            if !ym_ids.is_empty() {
                for chunk in ym_ids.chunks(100) {
                    let chunk_vec: Vec<String> = chunk.to_vec();
                    let res = if let Some(ref cli) = cli_opt {
                        cli.get_tracks(&chunk_vec).await
                    } else {
                        Ok(Vec::new())
                    };
                    {
                        let mut inf = me.hydrated_inflight.write();
                        for id in &chunk_vec {
                            inf.remove(id);
                        }
                    }
                    if let Ok(resolved) = res {
                        resolved_all.extend(resolved);
                    }
                }
            }

            if !resolved_all.is_empty() {
                let by_id: HashMap<String, Track> = resolved_all
                    .into_iter()
                    .map(|t| (t.id.clone(), t))
                    .collect();
                let mut changed = false;
                let mut cur_hydrated = false;
                let mut cur_cover_url: Option<String> = None;
                {
                    let mut st = me.state.write();
                    for qtr in &mut st.queue {
                        if qtr.is_placeholder()
                            && let Some(full) = by_id.get(&qtr.id)
                        {
                            *qtr = full.clone();
                            changed = true;
                        }
                    }
                    let hydrated_cur = if let Some(ref mut cur) = st.current_track
                        && cur.is_placeholder()
                        && let Some(full) = by_id.get(&cur.id)
                    {
                        *cur = full.clone();
                        Some((cur.duration_secs(), cur.cover_url(300)))
                    } else {
                        None
                    };
                    if let Some((dur, cov_url)) = hydrated_cur {
                        st.duration_secs = dur;
                        st.current_cover_path = cov_url
                            .as_ref()
                            .and_then(|u| me.cover_map.read().get(u).cloned());
                        cur_cover_url = cov_url;
                        changed = true;
                        cur_hydrated = true;
                    }
                }
                {
                    let mut unshuf = me.unshuffled_queue.write();
                    if let Some(ref mut list) = *unshuf {
                        for qtr in list.iter_mut() {
                            if qtr.is_placeholder()
                                && let Some(full) = by_id.get(&qtr.id)
                            {
                                *qtr = full.clone();
                            }
                        }
                    }
                }
                if let Some(url) = cur_cover_url {
                    me.request_cover(url);
                }
                if changed {
                    if cur_hydrated && me.playback_target().is_local() {
                        me.publish_connect_state();
                    }
                    me.tick_wake.notify_one();
                    me.emit(CoreNotification::LibraryUpdated);
                }
            }
        });
    }

    fn next_bg_hydration_gen(&self) -> u64 {
        static NEXT_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let next_gen = NEXT_GEN.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        let key = Arc::as_ptr(&self.state) as usize;
        let mut map = bg_hydration_gens().lock();
        map.retain(|_, (weak, _)| weak.strong_count() > 0);
        map.insert(key, (Arc::downgrade(&self.state), next_gen));
        next_gen
    }

    fn is_current_bg_hydration_gen(&self, expected_gen: u64) -> bool {
        let key = Arc::as_ptr(&self.state) as usize;
        let map = bg_hydration_gens().lock();
        map.get(&key).is_some_and(|(weak, cur_gen)| {
            *cur_gen == expected_gen
                && weak
                    .upgrade()
                    .is_some_and(|arc| Arc::ptr_eq(&arc, &self.state))
        })
    }

    pub(crate) fn spawn_background_offwindow_hydration(self: &Arc<Self>) {
        if !self.playback_target().is_remote() {
            return;
        }
        let my_gen = self.next_bg_hydration_gen();
        let expected_rev = self.remote_manifest.read().as_ref().map(|m| m.queue_rev);
        let me = self.clone();
        self.rt_handle.spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            let mut start = 0usize;
            loop {
                if !me.playback_target().is_remote()
                    || !me.is_current_bg_hydration_gen(my_gen)
                    || me.remote_manifest.read().as_ref().map(|m| m.queue_rev) != expected_rev
                {
                    return;
                }
                let len = me.state.read().queue.len();
                if start >= len {
                    return;
                }
                let end = (start + 100).min(len);
                me.hydrate_queue_range(start..end);
                start = end;
                tokio::time::sleep(std::time::Duration::from_millis(120)).await;
            }
        });
    }

    pub(crate) fn invalidate_yt_stream_for_track(&self, track_id: Option<&str>, origin: PlaybackOrigin) {
        let vid = track_id
            .and_then(|id| id.strip_prefix(noctune_api::YT_ID_PREFIX))
            .map(str::to_string)
            .or_else(|| {
                track_id
                    .and_then(|ym_id| self.cache.get_canonical_link_for_ym(ym_id, None))
                    .map(|link| link.yt_video_id)
            });
        if let Some(video_id) = vid {
            self.yt.invalidate_stream(&video_id);
        } else if origin.is_youtube() {
            self.yt.clear_stream_cache();
        }
    }

    pub(crate) fn sync_local_yt_gateway_presence(&self) {
        let desired = self.yt.gateway_info(self.connect.device_kind());
        self.connect.set_local_yt_gateway(desired);
    }

    pub(crate) fn build_yt_lan_peers_from_snapshot(
        snap: &ConnectUiSnapshot,
    ) -> Vec<noctune_ytmusic::YtLanPeer> {
        snap.devices
            .iter()
            .filter(|d| !d.is_self && d.online && !d.is_sleeping)
            .filter_map(|d| {
                let gw = d.yt_gateway.as_ref()?;
                if !gw.healthy || gw.lan_addrs.is_empty() {
                    return None;
                }
                let effective_kind = match gw.device_kind {
                    DeviceKind::Unknown => d.device_kind,
                    other => other,
                };
                let peer_kind = match effective_kind {
                    DeviceKind::Speaker => noctune_ytmusic::YtPeerKind::Speaker,
                    DeviceKind::Desktop => noctune_ytmusic::YtPeerKind::Desktop,
                    _ => return None,
                };
                Some(noctune_ytmusic::YtLanPeer {
                    device_id: d.device_id.clone(),
                    device_name: d.device_name.clone(),
                    device_kind: peer_kind,
                    lan_addrs: gw.lan_addrs.clone(),
                    egress: gw.egress.clone(),
                    healthy: gw.healthy,
                })
            })
            .collect()
    }

    pub(crate) fn refresh_yt_lan_peers_from_snapshot(&self, snap: &ConnectUiSnapshot) {
        let peers = Self::build_yt_lan_peers_from_snapshot(snap);
        self.yt.update_lan_peers(peers);
    }

    pub(crate) async fn handle_connect_event(self: &Arc<Self>, ev: ConnectEngineEvent) {
        match ev {
            ConnectEngineEvent::SnapshotChanged(snap) => {
                let (prev_active, prev_connect_snap) = {
                    let mut st = self.state.write();
                    let prev_active = st.connect.active_device_id.clone();
                    let prev_snap = std::mem::replace(&mut st.connect, snap.clone());
                    (prev_active, prev_snap)
                };
                if prev_active.is_some() && prev_active != snap.active_device_id {
                    *self.remote_manifest.write() = None;
                    *self.remote_manifest_sender.write() = None;
                    self.reset_remote_manifest_sync();
                }
                let current_gk = self.connect.current_group_key();
                if self.yt.group_key() != current_gk {
                    self.yt.set_group_key(current_gk);
                    if self.is_youtube_enabled() {
                        let me = self.clone();
                        self.rt_handle.spawn(async move {
                            if me.is_youtube_enabled() {
                                me.sync_yt_lan_gateway().await;
                                me.sync_local_yt_gateway_presence();
                            }
                        });
                    }
                }
                let prev_peers = Self::build_yt_lan_peers_from_snapshot(&prev_connect_snap);
                let new_peers = Self::build_yt_lan_peers_from_snapshot(&snap);
                let peers_changed = prev_peers != new_peers;
                self.yt.update_lan_peers(new_peers);
                if peers_changed && self.is_youtube_enabled() {
                    let me = self.clone();
                    self.rt_handle.spawn(async move {
                        if me.is_youtube_enabled() {
                            let _ = me.check_yt_connectivity().await;
                        }
                    });
                }
                self.emit(CoreNotification::ConnectUpdated(snap));
                self.tick_wake.notify_one();
            }
            ConnectEngineEvent::DevicePresenceUpdated {
                device_id: _,
                presence: _,
            } => {
                let current_gk = self.connect.current_group_key();
                if self.yt.group_key() != current_gk {
                    self.yt.set_group_key(current_gk);
                }
                let snap = self.connect.snapshot();
                self.refresh_yt_lan_peers_from_snapshot(&snap);
                if self.is_youtube_enabled() {
                    let me = self.clone();
                    self.rt_handle.spawn(async move {
                        if me.is_youtube_enabled() {
                            let _ = me.check_yt_connectivity().await;
                        }
                    });
                }
            }
            ConnectEngineEvent::GroupKeyChanged {
                key_epoch: _,
                group_key,
            } => {
                self.yt.set_group_key(Some(group_key));
                if self.is_youtube_enabled() {
                    let me = self.clone();
                    self.rt_handle.spawn(async move {
                        if me.is_youtube_enabled() {
                            me.sync_yt_lan_gateway().await;
                            me.sync_local_yt_gateway_presence();
                            let _ = me.check_yt_connectivity().await;
                        }
                    });
                }
            }
            ConnectEngineEvent::PrepareTransferPlayback {
                transfer_id,
                expected_playback_epoch,
                state,
            } => {
                tracing::debug!(
                    transfer_id,
                    expected_playback_epoch,
                    has_state = state.is_some(),
                    has_uncensor = state.as_ref().and_then(|s| s.uncensor.as_ref()).is_some(),
                    "Connect PrepareTransferPlayback"
                );
                let me = self.clone();
                self.rt_handle.spawn(async move {
                    me.prepare_transfer_playback(transfer_id, state).await;
                });
            }
            ConnectEngineEvent::FreezeAndYield {
                transfer_id,
                expected_playback_epoch: _,
                new_target_device_id: _,
                new_target_device_name: _,
            } => {
                let exact_pos_ms = (self.live_position_secs().max(0.0) * 1000.0).round() as u64;
                self.pause_for_handoff(Some(exact_pos_ms as f64 / 1000.0));
                self.connect.send_yield_ack(transfer_id, exact_pos_ms);
                self.tick_wake.notify_one();
            }
            ConnectEngineEvent::PauseAndYield { .. }
            | ConnectEngineEvent::SelfFencePause { .. } => {
                let pos_secs = self.live_position_secs().max(0.0);
                self.pause_for_handoff(Some(pos_secs));
                self.tick_wake.notify_one();
            }
            ConnectEngineEvent::TransferCommitted {
                transfer_id,
                new_playback_epoch: _,
                start_pos_ms,
                projected_pos_ms,
            } => {
                let me = self.clone();
                self.rt_handle.spawn(async move {
                    me.commit_transfer_start(transfer_id, start_pos_ms, projected_pos_ms)
                        .await;
                });
            }
            ConnectEngineEvent::TransferAborted {
                transfer_id,
                reason,
            } => {
                tracing::warn!(transfer_id, reason = %reason, "Connect 2PC transfer aborted");
                let mut prep = self.prepared_transfer.write();
                if prep.as_ref().is_some_and(|p| p.transfer_id == transfer_id) {
                    *prep = None;
                }
                drop(prep);
                self.rollback_transfer_uncensor(transfer_id);
            }
            ConnectEngineEvent::RemoteStateUpdated(view) => {
                self.apply_remote_state_view(&view);
            }
            ConnectEngineEvent::RemoteClockUpdated {
                clock,
                projected_pos_ms,
            } => {
                if self.playback_target().is_remote()
                    && !self.is_stale_remote_transport_clock(
                        clock.anchor_server_ms,
                        self.connect.now_server_ms(),
                    )
                {
                    let mut st = self.state.write();
                    let mut pos = projected_pos_ms as f64 / 1000.0;
                    if st.duration_secs.is_finite() && st.duration_secs > 0.0 {
                        pos = pos.clamp(0.0, st.duration_secs);
                    }
                    st.position_secs = pos;
                    st.is_playing = matches!(
                        clock.state,
                        ClockState::Playing | ClockState::DjTransition { .. }
                    );
                    st.is_buffering = matches!(clock.state, ClockState::Buffering);
                    if clock.rate.is_finite() && clock.rate > 0.0 {
                        st.playback_speed = clock.rate.clamp(0.5, 2.0);
                    }
                }
                self.tick_wake.notify_one();
            }
            ConnectEngineEvent::RemoteQueueManifestReceived(manifest) => {
                self.apply_remote_queue_manifest(manifest);
            }
            ConnectEngineEvent::RemoteQueueWindowReceived(window) => {
                self.apply_remote_queue_window(window);
            }
            ConnectEngineEvent::RemoteQueueDeltaReceived(delta) => {
                self.apply_remote_queue_delta(delta);
            }
            ConnectEngineEvent::RequestLocalQueueManifest { expected_rev: _ } => {
                if self.playback_target().is_local() {
                    const MANIFEST_REPLY_COOLDOWN: std::time::Duration =
                        std::time::Duration::from_millis(400);
                    let cur_rev = self.state.read().queue_revision;
                    let recently_sent = self.last_connect_manifest_pub.lock().is_some_and(
                        |(sent_rev, at)| {
                            sent_rev >= cur_rev && at.elapsed() < MANIFEST_REPLY_COOLDOWN
                        },
                    );
                    if !recently_sent {
                        self.publish_connect_state();
                        self.publish_connect_queue_manifest();
                    }
                }
            }
            ConnectEngineEvent::ExecuteRemoteCommand {
                sender_device_id: _,
                command,
            } => {
                let _ = self.connect_remote_cmd_tx.send(command);
            }
            ConnectEngineEvent::Toast(msg) | ConnectEngineEvent::Error(msg) => {
                self.emit(CoreNotification::Toast(msg));
            }
        }
    }

    pub(crate) fn clear_clock_sync_state_only(&self) {
        *self.clock_sync_target.write() = None;
        self.clock_sync_slew_active
            .store(false, std::sync::atomic::Ordering::Release);
        *self.clock_sync_base_speed.write() = None;
    }

    pub(crate) fn cancel_clock_sync(&self) {
        *self.clock_sync_target.write() = None;
        self.clock_sync_slew_active
            .store(false, std::sync::atomic::Ordering::Release);
        if let Some(base_speed) = self.clock_sync_base_speed.write().take() {
            let pitch = {
                let mut st = self.state.write();
                st.playback_speed = base_speed;
                st.pitch_semitones
            };
            self.audio.send(AudioCommand::SetSpeedPitch {
                speed: base_speed,
                pitch_semitones: pitch,
            });
        }
    }

    pub(crate) async fn apply_clock_sync_action(
        &self,
        target_clock: &PlaybackClock,
    ) -> ClockSyncAction {
        let local_pos_ms = (self.live_position_secs().max(0.0) * 1000.0).round() as u64;
        let now_server_ms = self.connect.now_server_ms();
        let action = target_clock.sync_action(local_pos_ms, now_server_ms);
        match action {
            ClockSyncAction::Noop => {
                self.clock_sync_slew_active
                    .store(false, std::sync::atomic::Ordering::Release);
                if let Some(base_speed) = self.clock_sync_base_speed.write().take() {
                    let pitch = {
                        let mut st = self.state.write();
                        st.playback_speed = base_speed;
                        st.pitch_semitones
                    };
                    self.audio.send(AudioCommand::SetSpeedPitch {
                        speed: base_speed,
                        pitch_semitones: pitch,
                    });
                }
            }
            ClockSyncAction::Slew { rate_factor } => {
                let (base_speed, pitch) = {
                    let st = self.state.read();
                    let mut slot = self.clock_sync_base_speed.write();
                    let base = *slot.get_or_insert_with(|| {
                        if st.playback_speed.is_finite() && st.playback_speed > 0.0 {
                            st.playback_speed.clamp(0.5, 2.0)
                        } else {
                            1.0
                        }
                    });
                    (base, st.pitch_semitones)
                };
                let slewed = (base_speed * rate_factor).clamp(0.5, 2.0);
                self.clock_sync_slew_active
                    .store(true, std::sync::atomic::Ordering::Release);
                self.audio.send(AudioCommand::SetSpeedPitch {
                    speed: slewed,
                    pitch_semitones: pitch,
                });
            }
            ClockSyncAction::Snap { target_pos_ms } => {
                self.clock_sync_slew_active
                    .store(false, std::sync::atomic::Ordering::Release);
                if let Some(base_speed) = self.clock_sync_base_speed.write().take() {
                    let pitch = {
                        let mut st = self.state.write();
                        st.playback_speed = base_speed;
                        st.pitch_semitones
                    };
                    self.audio.send(AudioCommand::SetSpeedPitch {
                        speed: base_speed,
                        pitch_semitones: pitch,
                    });
                }
                *self.clock_sync_target.write() = None;
                self.seek_secs_internal(target_pos_ms as f64 / 1000.0).await;
            }
        }
        action
    }

    fn pause_for_handoff(&self, exact_pos_secs: Option<f64>) {
        self.cancel_clock_sync();
        self.load_generation
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        self.play_generation
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        self.clear_preload_sync();
        self.audio.send(AudioCommand::SetPlaying(false));
        {
            let mut st = self.state.write();
            st.is_playing = false;
            st.is_buffering = false;
            if let Some(p) = exact_pos_secs {
                st.position_secs = p;
            }
        }
        noctune_os_media::mobile_bridge::notify_playback_service_if_alive();
        self.save_session_at(exact_pos_secs);
        self.notify_connect_background_pause_check();
    }

    fn record_pending_uncensor_rollback(&self, transfer_id: u64) {
        let key = Arc::as_ptr(&self.state) as usize;
        let mut map = pending_uncensor_rollbacks().lock();
        map.retain(|_, entry| entry.state_weak.strong_count() > 0);
        if let Some(existing) = map.get_mut(&key)
            && existing
                .state_weak
                .upgrade()
                .is_some_and(|arc| Arc::ptr_eq(&arc, &self.state))
        {
            existing.transfer_id = transfer_id;
            return;
        }
        let prev_policy = self.inherited_uncensor_policy.read().clone();
        let prev_manifest = self.uncensor_manifest.read().clone();
        let prev_manifest_urls = self.loaded_uncensor_manifest_urls.read().clone();
        map.insert(
            key,
            PendingUncensorRollback {
                state_weak: Arc::downgrade(&self.state),
                transfer_id,
                prev_policy,
                prev_manifest,
                prev_manifest_urls,
            },
        );
    }

    fn has_pending_uncensor_rollback(&self, transfer_id: u64) -> bool {
        let key = Arc::as_ptr(&self.state) as usize;
        let map = pending_uncensor_rollbacks().lock();
        map.get(&key).is_some_and(|entry| {
            entry.transfer_id == transfer_id
                && entry
                    .state_weak
                    .upgrade()
                    .is_some_and(|arc| Arc::ptr_eq(&arc, &self.state))
        })
    }

    fn discard_pending_uncensor_rollback(&self, transfer_id: u64) {
        let key = Arc::as_ptr(&self.state) as usize;
        let mut map = pending_uncensor_rollbacks().lock();
        let matches = map.get(&key).is_some_and(|entry| {
            entry.transfer_id == transfer_id
                && entry
                    .state_weak
                    .upgrade()
                    .is_some_and(|arc| Arc::ptr_eq(&arc, &self.state))
        });
        if matches {
            map.remove(&key);
        }
    }

    fn rollback_transfer_uncensor(&self, transfer_id: u64) {
        let entry = {
            let key = Arc::as_ptr(&self.state) as usize;
            let mut map = pending_uncensor_rollbacks().lock();
            let matches = map.get(&key).is_some_and(|e| {
                e.transfer_id == transfer_id
                    && e.state_weak
                        .upgrade()
                        .is_some_and(|arc| Arc::ptr_eq(&arc, &self.state))
            });
            if matches { map.remove(&key) } else { None }
        };
        let Some(snap) = entry else {
            return;
        };
        self.uncensor_manifest_gen
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        *self.inherited_uncensor_policy.write() = snap.prev_policy;
        *self.uncensor_manifest.write() = snap.prev_manifest;
        *self.loaded_uncensor_manifest_urls.write() = snap.prev_manifest_urls;
        {
            let mut c = self.uncensor_cache.write();
            c.clear();
            c.shrink_to_fit();
        }
        self.clear_preload_sync();
        if !self.effective_uncensor_enabled() || self.effective_uncensor_manifest_urls().is_empty()
        {
            let mut st = self.state.write();
            crate::modules::clear_uncensor_ui_state(&mut st);
        }
        self.emit(CoreNotification::LibraryUpdated);
    }

    pub(crate) async fn prepare_transfer_playback(
        self: &Arc<Self>,
        transfer_id: u64,
        state: Option<RemoteStateView>,
    ) {
        if let Err(err) = self.audio.ensure_output_open() {
            *self.prepared_transfer.write() = None;
            self.connect
                .abort_transfer_prepare(transfer_id, format!("audio_device_unavailable: {err}"));
            return;
        }

        let mut recorded_rollback = false;
        if let Some(policy) = state.as_ref().and_then(|s| s.uncensor.clone())
            && self.uncensor_mode == crate::UncensorInheritanceMode::Inherit
        {
            self.record_pending_uncensor_rollback(transfer_id);
            recorded_rollback = true;
            let _ = self.apply_inherited_uncensor_policy(policy, true).await;
            if !self.has_pending_uncensor_rollback(transfer_id) {
                return;
            }
        }

        let target_track = state
            .as_ref()
            .and_then(|s| s.current_track.as_ref())
            .map(compact_to_track)
            .or_else(|| self.state.read().current_track.clone());

        let Some(track) = target_track else {
            *self.prepared_transfer.write() = None;
            self.connect.confirm_transfer_ready(transfer_id);
            return;
        };

        match self.resolve_track_request(&track, false).await {
            Ok((req, badge, uncensor_badge)) => {
                if recorded_rollback && !self.has_pending_uncensor_rollback(transfer_id) {
                    return;
                }
                *self.prepared_transfer.write() = Some(PreparedTransfer {
                    transfer_id,
                    track,
                    req,
                    badge,
                    uncensor_badge,
                    state,
                });
                self.connect.confirm_transfer_ready(transfer_id);
            }
            Err(err) => {
                *self.prepared_transfer.write() = None;
                self.rollback_transfer_uncensor(transfer_id);
                self.connect
                    .abort_transfer_prepare(transfer_id, format!("track_resolve_failed: {err}"));
            }
        }
    }

    async fn commit_transfer_start(
        self: &Arc<Self>,
        transfer_id: u64,
        start_pos_ms: Option<u64>,
        projected_pos_ms: Option<u64>,
    ) {
        *self.remote_manifest.write() = None;
        *self.remote_manifest_sender.write() = None;
        self.reset_remote_manifest_sync();
        *self.pending_remote_play_manifest.write() = None;

        if transfer_id == 0 {
            let (cur_id, cur_playing, base_speed) = {
                let st = self.state.read();
                let spd = if st.playback_speed.is_finite() && st.playback_speed > 0.0 {
                    st.playback_speed.clamp(0.5, 2.0)
                } else {
                    1.0
                };
                (
                    st.current_track.as_ref().map(|t| t.id.clone()),
                    st.is_playing,
                    spd,
                )
            };
            let audio_snap = self.audio.snapshot();
            if cur_id
                .as_deref()
                .is_some_and(|cid| audio_snap.track_id.as_deref() == Some(cid))
            {
                if !cur_playing || !audio_snap.is_playing {
                    self.audio.send(AudioCommand::SetPlaying(true));
                    self.state.write().is_playing = true;
                }
                if let Some(target_ms) = start_pos_ms.or(projected_pos_ms) {
                    let target_clock = PlaybackClock::new(
                        target_ms,
                        self.connect.now_server_ms(),
                        base_speed,
                        ClockState::Playing,
                    );
                    let action = self.apply_clock_sync_action(&target_clock).await;
                    if matches!(action, ClockSyncAction::Slew { .. }) {
                        *self.clock_sync_target.write() = Some(target_clock);
                    }
                }
                self.publish_connect_state();
                self.publish_connect_queue_manifest();
                self.tick_wake.notify_one();
                return;
            }
        }

        let prep = {
            let mut slot = self.prepared_transfer.write();
            if slot.as_ref().is_some_and(|p| p.transfer_id == transfer_id) {
                slot.take()
            } else {
                None
            }
        };

        let target_pos_secs = start_pos_ms
            .or(projected_pos_ms)
            .map(|ms| ms as f64 / 1000.0);

        if let Some(prep) = prep {
            self.discard_pending_uncensor_rollback(transfer_id);
            let should_play = prep
                .state
                .as_ref()
                .map(|view| !matches!(view.clock.state, ClockState::Paused))
                .unwrap_or(true);
            let pos = target_pos_secs.unwrap_or_else(|| {
                prep.state
                    .as_ref()
                    .map(|v| {
                        v.clock.project_pos_ms(self.connect.now_server_ms()) as f64 / 1000.0
                    })
                    .unwrap_or(0.0)
            });

            let my_load_gen = self
                .load_generation
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
                + 1;
            self.play_generation
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);

            let mut req = prep.req;
            let raw_dur = prep.track.duration_secs();
            let dur = if raw_dur.is_finite() && raw_dur > 0.0 {
                raw_dur
            } else {
                0.0
            };
            let safe_pos = if pos.is_finite() { pos.max(0.0) } else { 0.0 };
            let clamped_pos = if dur > 1.0 {
                safe_pos.clamp(0.0, (dur - 0.5).max(0.0))
            } else {
                safe_pos
            };
            req.start_playing = should_play;
            req.start_position_secs = clamped_pos;

            let audio_load_gen = self.audio.prepare_track_switch();
            if self
                .load_generation
                .load(std::sync::atomic::Ordering::Acquire)
                != my_load_gen
            {
                return;
            }
            if let Some(ref view) = prep.state {
                self.apply_transfer_metadata_preserve_local_settings(view);
            }
            let (effective_speed, pitch_semitones, dj_cfg) = {
                let mut st = self.state.write();
                if self
                    .load_generation
                    .load(std::sync::atomic::Ordering::Acquire)
                    != my_load_gen
                {
                    return;
                }
                let matched_by_item = prep
                    .state
                    .as_ref()
                    .and_then(|s| s.active_item_id)
                    .and_then(|aid| st.queue_item_ids.iter().position(|&id| id == aid));
                if let Some(found_idx) = matched_by_item
                    .or_else(|| st.queue.iter().position(|t| t.id == prep.track.id))
                {
                    st.queue_index = found_idx;
                    if st.queue[found_idx].is_placeholder() {
                        st.queue[found_idx] = prep.track.clone();
                    }
                } else {
                    st.set_queue_with_fresh_ids(vec![prep.track.clone()]);
                    st.queue_index = 0;
                    st.queue_revision = st.queue_revision.wrapping_add(1);
                }
                let resolved_origin = crate::playback::infer_playback_origin(
                    &prep.track,
                    &prep.badge,
                    prep.uncensor_badge.as_deref(),
                );
                st.current_track = Some(prep.track.clone());
                st.current_playback_origin = resolved_origin;
                st.duration_secs = dur;
                st.position_secs = clamped_pos;
                st.is_playing = should_play;
                st.is_buffering = should_play;
                st.quality_badge = prep.badge;
                st.current_track_uncensor_badge = prep.uncensor_badge;
                st.ab_loop_a = None;
                st.ab_loop_b = None;
                st.last_error = None;
                st.current_cover_path = prep
                    .track
                    .cover_url(300)
                    .and_then(|u| self.cover_map.read().get(&u).cloned());
                let spd = if st.playback_speed.is_finite() && st.playback_speed > 0.0 {
                    st.playback_speed.clamp(0.5, 2.0)
                } else {
                    1.0
                };
                let dj_cfg = noctune_audio::DjConfig {
                    enabled: st.dj_enabled,
                    style: st.dj_style,
                    set_mode: st.dj_set_mode,
                    transition_secs: if st.dj_transition_secs.is_finite() {
                        st.dj_transition_secs.clamp(4.0, 16.0)
                    } else {
                        8.0
                    },
                    beatmatch: st.dj_beatmatch,
                };
                (spd, st.pitch_semitones, dj_cfg)
            };

            if let Some(cover_url) = prep.track.cover_url(300) {
                self.request_cover(cover_url);
            }
            let req_copy = req.clone();
            let is_network = req_copy.media.is_network();
            if !self.audio.load_track_for_switch(req, audio_load_gen) {
                return;
            }
            self.audio.send(AudioCommand::SetSpeedPitch {
                speed: effective_speed,
                pitch_semitones,
            });
            self.audio.send(AudioCommand::SetDjConfig(dj_cfg));
            self.current_track_gen
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            self.kill_neural_worker();
            self.spawn_dj_analyze(&req_copy);
            *self.active_track_req.write() = Some(req_copy);
            *self.next_track_req.write() = None;
            if should_play {
                let target_ms = (clamped_pos * 1000.0).round().max(0.0) as u64;
                *self.clock_sync_target.write() = Some(PlaybackClock::new(
                    target_ms,
                    self.connect.now_server_ms(),
                    effective_speed,
                    ClockState::Playing,
                ));
                noctune_os_media::mobile_bridge::request_playback_service_start();
            } else {
                self.cancel_clock_sync();
            }
            self.save_session_at(Some(clamped_pos));
            self.trigger_dynamic_lights_for_track(&prep.track);
            self.broadcast_jam_state_if_host();
            self.publish_connect_state();
            self.publish_connect_queue_manifest();
            self.push_mpris_now().await;
            self.maybe_refill_rotor_bg();
            self.maybe_preload_next().await;
            self.spawn_lookahead_prefetch(is_network);
            self.tick_wake.notify_one();
            return;
        }

        self.discard_pending_uncensor_rollback(transfer_id);
        let has_track = self.state.read().current_track.is_some();
        if has_track {
            let pos = target_pos_secs.unwrap_or_else(|| self.state.read().position_secs);
            self.play_current_index_at(true, pos).await;
            self.publish_connect_state();
            self.publish_connect_queue_manifest();
        } else {
            self.publish_connect_state();
        }
    }

    fn apply_transfer_metadata_preserve_local_settings(&self, view: &RemoteStateView) {
        // Strictly NEVER overwrite local settings.quality / adaptive_quality / normalization / volume / muted!
        *self.active_playback_context.write() = view.context.clone();
        self.apply_playback_context_to_state(&view.context);
        let mut st = self.state.write();
        st.shuffle = view.shuffle;
        st.smart_shuffle = view.smart_shuffle;
        st.repeat = wire_to_repeat(view.repeat);
        st.dj_enabled = view.dj_enabled;
        if view.speed_pitch.is_finite() && view.speed_pitch > 0.0 {
            st.playback_speed = view.speed_pitch.clamp(0.5, 2.0);
        }
    }

    fn apply_playback_context_to_state(&self, ctx: &PlaybackContext) {
        match ctx {
            PlaybackContext::MyWave {
                wave_session_id,
                seeds,
                mood_level,
                energy_level,
                filters,
            } => {
                if let Some(sid) = wave_session_id.as_ref().filter(|s| !s.trim().is_empty()) {
                    *self.rotor.write() = Some(crate::RotorState {
                        session_id: sid.clone(),
                        batch_id: None,
                        seeds: seeds.clone(),
                        pending_feedbacks: Vec::new(),
                        history_feedbacks: Vec::new(),
                    });
                } else {
                    *self.rotor.write() = None;
                }
                let mut st = self.state.write();
                st.wave_active = true;
                st.wave_generative_active = false;
                st.wave_title = filters.title.clone();
                st.wave_seeds = seeds.clone();
                st.wave_session_id = wave_session_id.clone();
                st.wave_incognito = filters.incognito;
                st.wave_ai_reduced = filters.ai_reduced;
                st.wave_allow_explicit = filters.allow_explicit;
                st.wave_child_safe = filters.child_safe;
                if *mood_level > 0 {
                    st.wave_mood_level = (*mood_level).clamp(1, 4);
                }
                if *energy_level > 0 {
                    st.wave_energy_level = (*energy_level).clamp(1, 4);
                }
            }
            _ => {
                *self.rotor.write() = None;
                let mut st = self.state.write();
                if st.wave_active {
                    st.wave_active = false;
                    st.wave_generative_active = false;
                    st.wave_title.clear();
                    st.wave_session_id = None;
                }
            }
        }
    }

    fn apply_remote_state_view(self: &Arc<Self>, view: &RemoteStateView) {
        if view.sender_device_id == self.connect.self_device_id()
            || self.playback_target().is_local()
        {
            return;
        }
        let sender_changed = self
            .remote_manifest_sender
            .read()
            .as_deref()
            .is_some_and(|prev| prev != view.sender_device_id.as_str());
        if sender_changed {
            *self.remote_manifest.write() = None;
            *self.remote_manifest_sender.write() = None;
            self.reset_remote_manifest_sync();
        }

        let cur_remote_rev = self
            .remote_manifest
            .read()
            .as_ref()
            .map(|m| m.queue_rev)
            .unwrap_or(0);
        let stale_rev = cur_remote_rev > 0 && view.queue_rev < cur_remote_rev;
        if !stale_rev {
            *self.active_playback_context.write() = view.context.clone();
            self.apply_playback_context_to_state(&view.context);
        }

        let now_server_ms = self.connect.now_server_ms();
        let projected_pos_ms = view.clock.project_pos_ms(now_server_ms);
        let new_track = view.current_track.as_ref().map(compact_to_track);
        let cover_to_fetch = new_track.as_ref().and_then(|t| t.cover_url(300));
        let mut need_manifest = false;
        let stale_vol = self.is_stale_remote_vol_clock(view.clock.anchor_server_ms, now_server_ms);

        {
            let mut st = self.state.write();
            st.ensure_queue_item_ids_sync();
            let track_changed = new_track.as_ref().map(|t| t.id.as_str())
                != st.current_track.as_ref().map(|t| t.id.as_str());
            let stale_transport = !track_changed
                && view.queue_rev <= cur_remote_rev
                && self.is_stale_remote_transport_clock(view.clock.anchor_server_ms, now_server_ms);
            if !stale_transport {
                st.is_playing = matches!(
                    view.clock.state,
                    ClockState::Playing | ClockState::DjTransition { .. }
                );
                st.is_buffering = matches!(view.clock.state, ClockState::Buffering);
            }
            if !stale_rev && !stale_transport {
                st.playback_speed = if view.speed_pitch.is_finite() && view.speed_pitch > 0.0 {
                    view.speed_pitch.clamp(0.5, 2.0)
                } else {
                    1.0
                };
                st.shuffle = view.shuffle;
                st.smart_shuffle = view.smart_shuffle;
                st.repeat = wire_to_repeat(view.repeat);
                st.dj_enabled = view.dj_enabled;
            }
            if !stale_vol {
                st.connect.active_device_volume = view.volume.clamp(0.0, 1.0);
                st.connect.active_device_muted = view.muted;
            }

            if !stale_rev {
                if let Some(tr) = new_track {
                    let resolved_origin = view
                        .current_track
                        .as_ref()
                        .and_then(|m| m.playback_origin.map(PlaybackOrigin::from_wire))
                        .unwrap_or_else(|| {
                            if tr.is_youtube() {
                                PlaybackOrigin::Yt
                            } else {
                                PlaybackOrigin::YmFlac
                            }
                        });
                    st.current_playback_origin = resolved_origin;
                    let dur = tr.duration_secs();
                    st.duration_secs = dur;
                    if !stale_transport {
                        let pos = projected_pos_ms as f64 / 1000.0;
                        st.position_secs = if dur > 0.0 { pos.clamp(0.0, dur) } else { pos };
                    }
                    st.current_cover_path = tr
                        .cover_url(300)
                        .and_then(|u| self.cover_map.read().get(&u).cloned());
                    if let Some(active_id) = view.active_item_id {
                        if let Some(idx) = st.queue_item_ids.iter().position(|&id| id == active_id)
                        {
                            st.queue_index = idx;
                            if st.queue[idx].is_placeholder() || st.queue[idx].id == tr.id {
                                st.queue[idx] = tr.clone();
                            }
                        }
                    } else if let Some(idx) = st.queue.iter().position(|q| q.id == tr.id) {
                        st.queue_index = idx;
                    }
                    st.current_track = Some(tr);
                } else {
                    st.current_playback_origin = PlaybackOrigin::default();
                    st.current_track = None;
                    st.duration_secs = 0.0;
                    st.position_secs = 0.0;
                }
            }

            if view.queue_rev > cur_remote_rev {
                need_manifest = true;
            }
        }

        if let Some(url) = cover_to_fetch {
            self.request_cover(url);
        }
        if need_manifest {
            self.maybe_request_remote_manifest(view.queue_rev);
        }
        self.tick_wake.notify_one();
    }

    async fn apply_pending_remote_play_manifest(
        self: &Arc<Self>,
        manifest: QueueManifest,
        pending: crate::PendingRemotePlayManifest,
        expected_load_gen: u64,
    ) {
        let len = manifest.items.len();
        if len == 0
            || !self.playback_target().is_local()
            || self
                .load_generation
                .load(std::sync::atomic::Ordering::Acquire)
                != expected_load_gen
        {
            return;
        }
        {
            let mut st = self.state.write();
            if !self.playback_target().is_local()
                || self
                    .load_generation
                    .load(std::sync::atomic::Ordering::Acquire)
                    != expected_load_gen
            {
                return;
            }
            let mut cached_by_id: HashMap<String, Track> = HashMap::new();
            for tr in &st.queue {
                if !tr.is_placeholder() {
                    cached_by_id.insert(tr.id.clone(), tr.clone());
                }
            }
            if let Some(ref cur) = st.current_track
                && !cur.is_placeholder()
            {
                cached_by_id.insert(cur.id.clone(), cur.clone());
            }

            let mut new_tracks = Vec::with_capacity(len);
            let mut new_ids = Vec::with_capacity(len);
            let mut max_id = st.next_queue_item_id;
            for item in &manifest.items {
                max_id = max_id.max(item.queue_item_id.saturating_add(1));
                new_ids.push(item.queue_item_id);
                let tr = cached_by_id
                    .get(&item.track_id)
                    .cloned()
                    .unwrap_or_else(|| Track::placeholder(&item.track_id));
                new_tracks.push(tr);
            }
            st.queue = new_tracks;
            st.queue_item_ids = new_ids;
            st.next_queue_item_id = max_id;
            st.queue_revision = st.queue_revision.max(manifest.queue_rev).max(1);
            if let Some(active_id) = manifest.active_item_id
                && let Some(idx) = st.queue_item_ids.iter().position(|&id| id == active_id)
            {
                st.queue_index = idx;
            } else if let Some(ref tid) = pending.active_track_id
                && let Some(idx) = st.queue.iter().position(|t| t.id == *tid)
            {
                st.queue_index = idx;
            } else if st.queue_index >= st.queue.len() {
                st.queue_index = 0;
            }
            if pending.shuffle && !pending.smart_shuffle {
                *self.unshuffled_queue.write() = Some(st.queue.clone());
                let cur_idx = st.queue_index.min(st.queue.len().saturating_sub(1));
                let tail_start = cur_idx + 1;
                if tail_start + 1 < st.queue.len() {
                    let mut x = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_nanos() as u64)
                        .unwrap_or(7)
                        | 1;
                    for i in (tail_start + 1..st.queue.len()).rev() {
                        x ^= x << 13;
                        x ^= x >> 7;
                        x ^= x << 17;
                        let span = i - tail_start + 1;
                        let j = tail_start + (x as usize) % span;
                        st.swap_queue_tracks(i, j);
                    }
                }
                st.shuffle = true;
            }
        }
        if pending.smart_shuffle {
            let hint = match &*self.active_playback_context.read() {
                PlaybackContext::Playlist { title, .. }
                | PlaybackContext::Album { title, .. }
                | PlaybackContext::Artist { title, .. } => Some(title.clone()),
                PlaybackContext::MyWave { filters, .. } if !filters.title.is_empty() => {
                    Some(filters.title.clone())
                }
                PlaybackContext::Liked => Some("Мне нравится".to_string()),
                _ => None,
            };
            self.inject_smart_shuffle_tracks(hint).await;
            if !self.playback_target().is_local()
                || self
                    .load_generation
                    .load(std::sync::atomic::Ordering::Acquire)
                    != expected_load_gen
            {
                return;
            }
        }
        if pending.dj_mix {
            self.sort_queue_for_dj_mix().await;
            if !self.playback_target().is_local()
                || self
                    .load_generation
                    .load(std::sync::atomic::Ordering::Acquire)
                    != expected_load_gen
            {
                return;
            }
        }
        self.publish_connect_queue_manifest();
        if self.is_headless_speaker || cfg!(feature = "lite") {
            let idx = self.state.read().queue_index;
            let start = idx.saturating_sub(2);
            let end = (idx + 5).min(len);
            if start < end {
                self.hydrate_queue_range(start..end);
            }
        } else {
            self.hydrate_queue_range(0..len);
        }
        self.maybe_preload_next().await;
        self.tick_wake.notify_one();
    }

    fn apply_remote_queue_manifest(self: &Arc<Self>, manifest: QueueManifest) {
        if self.playback_target().is_local() {
            if let Some(pending) = self.pending_remote_play_manifest.write().take() {
                let expected_load_gen = self
                    .load_generation
                    .load(std::sync::atomic::Ordering::Acquire);
                let me = self.clone();
                self.rt_handle.spawn(async move {
                    me.apply_pending_remote_play_manifest(manifest, pending, expected_load_gen)
                        .await;
                });
            }
            return;
        }
        {
            let guard = self.remote_manifest.read();
            if let Some(cur) = guard.as_ref()
                && cur.queue_rev > 0
                && manifest.queue_rev <= cur.queue_rev
            {
                return;
            }
        }

        *self.active_playback_context.write() = manifest.context.clone();
        self.apply_playback_context_to_state(&manifest.context);
        let rev = manifest.queue_rev;
        {
            let mut sync = self.remote_manifest_sync.lock();
            if rev >= sync.expected_rev {
                *sync = crate::RemoteManifestSyncState::default();
            } else {
                sync.last_requested_rev = sync.last_requested_rev.max(rev);
            }
        }
        *self.remote_manifest.write() = Some(manifest.clone());
        *self.remote_manifest_sender.write() = self.state.read().connect.active_device_id.clone();

        {
            let mut st = self.state.write();
            let mut cached_by_id: HashMap<String, Track> = HashMap::new();
            for tr in &st.queue {
                if !tr.is_placeholder() {
                    cached_by_id.insert(tr.id.clone(), tr.clone());
                }
            }
            if let Some(ref cur) = st.current_track
                && !cur.is_placeholder()
            {
                cached_by_id.insert(cur.id.clone(), cur.clone());
            }

            let mut new_tracks = Vec::with_capacity(manifest.items.len());
            let mut new_ids = Vec::with_capacity(manifest.items.len());
            let mut max_id = st.next_queue_item_id;
            for item in &manifest.items {
                max_id = max_id.max(item.queue_item_id.saturating_add(1));
                new_ids.push(item.queue_item_id);
                let tr = cached_by_id
                    .get(&item.track_id)
                    .cloned()
                    .unwrap_or_else(|| Track::placeholder(&item.track_id));
                new_tracks.push(tr);
            }
            st.queue = new_tracks;
            st.queue_item_ids = new_ids;
            st.next_queue_item_id = max_id;
            st.queue_revision = manifest.queue_rev;
            st.repeat = wire_to_repeat(manifest.repeat);
            st.shuffle = manifest.shuffle_order.is_some();
            st.ai_injected_ids = manifest.ai_injected_ids.into_iter().collect();

            if let Some(active_id) = manifest.active_item_id
                && let Some(idx) = st.queue_item_ids.iter().position(|&id| id == active_id)
            {
                st.queue_index = idx;
                if !st.queue[idx].is_placeholder() {
                    st.current_track = Some(st.queue[idx].clone());
                    st.duration_secs = st.queue[idx].duration_secs();
                }
            } else if st.queue_index >= st.queue.len() {
                st.queue_index = st.queue.len().saturating_sub(1);
            }
        }

        if !self.is_headless_speaker && !cfg!(feature = "lite") {
            self.spawn_background_offwindow_hydration();
        }
        self.tick_wake.notify_one();
    }

    fn apply_remote_queue_window(self: &Arc<Self>, window: QueueWindow) {
        if self.playback_target().is_local() {
            return;
        }
        let cur_remote_rev = self
            .remote_manifest
            .read()
            .as_ref()
            .map(|m| m.queue_rev)
            .unwrap_or(0);
        let stale_rev = cur_remote_rev > 0 && window.queue_rev < cur_remote_rev;
        let mut covers = Vec::new();
        {
            let mut st = self.state.write();
            st.ensure_queue_item_ids_sync();
            let pos_by_qid: HashMap<u64, usize> = st
                .queue_item_ids
                .iter()
                .enumerate()
                .map(|(i, &qid)| (qid, i))
                .collect();
            for wt in window.tracks {
                let tr = compact_to_track(&wt.track);
                if let Some(u) = tr.cover_url(200) {
                    covers.push(u);
                }
                if let Some(&idx) = pos_by_qid.get(&wt.queue_item_id)
                    && (!stale_rev || st.queue[idx].is_placeholder())
                {
                    st.queue[idx] = tr.clone();
                    if st.queue_index == idx {
                        st.current_track = Some(tr.clone());
                        st.duration_secs = tr.duration_secs();
                        st.current_cover_path = tr
                            .cover_url(300)
                            .and_then(|u| self.cover_map.read().get(&u).cloned());
                    }
                }
            }
            if !stale_rev
                && let Some(center_id) = window.center_item_id
                && let Some(&idx) = pos_by_qid.get(&center_id)
            {
                st.queue_index = idx;
            }
        }
        for url in covers {
            self.request_cover(url);
        }
        self.tick_wake.notify_one();
    }

    fn apply_remote_queue_delta(self: &Arc<Self>, delta: QueueDelta) {
        if self.playback_target().is_local() {
            return;
        }
        let apply_res = {
            let mut guard = self.remote_manifest.write();
            match guard.as_mut() {
                Some(manifest) => manifest.apply_delta(&delta).map(|()| manifest.clone()),
                None => Err(noctune_connect_proto::ProtoError::QueueRevisionMismatch {
                    expected: 0,
                    actual: delta.base_rev,
                }),
            }
        };
        let updated_manifest = match apply_res {
            Ok(m) => {
                let mut sync = self.remote_manifest_sync.lock();
                if m.queue_rev >= sync.expected_rev {
                    *sync = crate::RemoteManifestSyncState::default();
                }
                m
            }
            Err(_) => {
                self.maybe_request_remote_manifest(delta.new_rev);
                return;
            }
        };

        let mut hydrate_range_opt = None;
        {
            let mut st = self.state.write();
            st.ensure_queue_item_ids_sync();
            let mut existing_by_id: HashMap<String, Track> = HashMap::new();
            for tr in &st.queue {
                if !tr.is_placeholder() {
                    existing_by_id.insert(tr.id.clone(), tr.clone());
                }
            }
            match &delta.op {
                QueueDeltaOp::InsertAfter {
                    after_item_id,
                    items,
                } => {
                    let insert_pos = match after_item_id {
                        None => 0,
                        Some(aid) => st
                            .queue_item_ids
                            .iter()
                            .position(|&id| id == *aid)
                            .map(|i| i + 1)
                            .unwrap_or(st.queue.len()),
                    };
                    let mut inserted_placeholders = false;
                    for (offset, item) in items.iter().enumerate() {
                        st.next_queue_item_id =
                            st.next_queue_item_id.max(item.queue_item_id.saturating_add(1));
                        let tr = existing_by_id
                            .get(&item.track_id)
                            .cloned()
                            .unwrap_or_else(|| {
                                inserted_placeholders = true;
                                Track::placeholder(&item.track_id)
                            });
                        let at = (insert_pos + offset).min(st.queue.len());
                        st.queue.insert(at, tr);
                        st.queue_item_ids.insert(at, item.queue_item_id);
                    }
                    if inserted_placeholders {
                        hydrate_range_opt =
                            Some(insert_pos..(insert_pos + items.len()).min(st.queue.len()));
                    }
                }
                QueueDeltaOp::Remove { item_ids } => {
                    let rm: HashSet<u64> = item_ids.iter().copied().collect();
                    let old_q = std::mem::take(&mut st.queue);
                    let old_ids = std::mem::take(&mut st.queue_item_ids);
                    let mut new_q = Vec::with_capacity(old_q.len());
                    let mut new_ids = Vec::with_capacity(old_ids.len());
                    for (tr, qid) in old_q.into_iter().zip(old_ids) {
                        if !rm.contains(&qid) {
                            new_q.push(tr);
                            new_ids.push(qid);
                        }
                    }
                    st.queue = new_q;
                    st.queue_item_ids = new_ids;
                }
                QueueDeltaOp::MoveAfter {
                    item_id,
                    after_item_id,
                } => {
                    if let Some(from_idx) = st.queue_item_ids.iter().position(|&id| id == *item_id)
                    {
                        let (tr, qid) = st.remove_queue_track(from_idx);
                        let to_idx = match after_item_id {
                            None => 0,
                            Some(aid) => st
                                .queue_item_ids
                                .iter()
                                .position(|&id| id == *aid)
                                .map(|i| i + 1)
                                .unwrap_or(st.queue.len()),
                        };
                        let qid = qid.unwrap_or(*item_id);
                        let clamped = to_idx.min(st.queue.len());
                        st.queue.insert(clamped, tr);
                        st.queue_item_ids.insert(clamped, qid);
                    }
                }
                QueueDeltaOp::SetActive { .. } => {}
                QueueDeltaOp::SetShuffleOrder { shuffle_order } => {
                    st.shuffle = shuffle_order.is_some();
                }
                QueueDeltaOp::SetRepeat { repeat } => {
                    st.repeat = wire_to_repeat(*repeat);
                }
            }
            st.queue_revision = updated_manifest.queue_rev;
            if let Some(active_id) = updated_manifest.active_item_id
                && let Some(idx) = st.queue_item_ids.iter().position(|&id| id == active_id)
            {
                st.queue_index = idx;
                if !st.queue[idx].is_placeholder() {
                    st.current_track = Some(st.queue[idx].clone());
                    st.duration_secs = st.queue[idx].duration_secs();
                }
            } else if st.queue_index >= st.queue.len() {
                st.queue_index = st.queue.len().saturating_sub(1);
            }
        }
        if let Some(range) = hydrate_range_opt {
            self.hydrate_queue_range(range);
        }
        self.tick_wake.notify_one();
    }

    /// Non-blocking dispatcher for incoming Connect remote commands.
    ///
    /// Latency-critical synchronous commands (`Play`, `Pause`, `TogglePause`, `Stop`, `Seek`,
    /// `SetVolume`, `SetMuted`, `SetShuffle`, `SetRepeat`, `SetSpeedPitch`, queue edits) execute
    /// immediately on arrival so an in-flight network track load (`resolve_track_request`,
    /// `StartWave`, `SetUncensor`) can never head-of-line block transport buttons on slow devices.
    /// Async track-loading commands spawn onto the runtime and supersede older loads via
    /// `load_generation` / `play_generation`.
    pub(crate) fn dispatch_remote_command(self: &Arc<Self>, cmd: RemotePlaybackCmd) {
        if matches!(cmd, RemotePlaybackCmd::UpdateDevicePresence { .. }) {
            return;
        }
        match cmd {
            RemotePlaybackCmd::TogglePause
            | RemotePlaybackCmd::Play
            | RemotePlaybackCmd::Pause
            | RemotePlaybackCmd::Stop
            | RemotePlaybackCmd::SetVolume { .. }
            | RemotePlaybackCmd::SetMuted { .. }
            | RemotePlaybackCmd::SetShuffle { .. }
            | RemotePlaybackCmd::SetRepeat { .. }
            | RemotePlaybackCmd::SetSpeedPitch { .. }
            | RemotePlaybackCmd::RemoveFromQueue { .. }
            | RemotePlaybackCmd::ClearUpcoming
            | RemotePlaybackCmd::RestoreUpcoming
            | RemotePlaybackCmd::MoveQueueItem { .. }
            | RemotePlaybackCmd::AddToQueue { next: false, .. } => {
                self.execute_instant_remote_command(cmd);
            }
            RemotePlaybackCmd::Seek { position_ms } => {
                self.record_user_action();
                let dur = self.state.read().duration_secs;
                let secs = position_ms as f64 / 1000.0;
                let clamped = if dur > 0.0 {
                    secs.clamp(0.0, dur)
                } else {
                    secs.max(0.0)
                };
                self.cancel_clock_sync();
                self.audio.send(AudioCommand::SeekSecs(clamped));
                self.state.write().position_secs = clamped;
                self.tick_wake.notify_one();
                noctune_os_media::mobile_bridge::notify_playback_service_if_alive();
                self.broadcast_jam_state_if_host();
                self.publish_connect_state();
                let me = self.clone();
                self.rt_handle.spawn(async move {
                    me.save_session_at(Some(clamped));
                    me.os_media
                        .emit_seeked((clamped * 1_000_000.0) as i64)
                        .await;
                    me.push_mpris_now().await;
                });
            }
            async_cmd => {
                let me = self.clone();
                self.rt_handle.spawn(async move {
                    me.execute_remote_command(async_cmd).await;
                });
            }
        }
    }

    fn execute_instant_remote_command(self: &Arc<Self>, cmd: RemotePlaybackCmd) {
        self.record_user_action();
        match cmd {
            RemotePlaybackCmd::TogglePause => self.toggle_play_pause_local(),
            RemotePlaybackCmd::Play => self.play_internal(),
            RemotePlaybackCmd::Pause => self.pause_internal(),
            RemotePlaybackCmd::Stop => self.stop_local(),
            RemotePlaybackCmd::SetVolume { volume } => self.set_volume_local(volume),
            RemotePlaybackCmd::SetMuted { muted } => self.set_muted_local(muted),
            RemotePlaybackCmd::SetShuffle { shuffle } => self.set_shuffle_local(shuffle),
            RemotePlaybackCmd::SetRepeat { repeat } => {
                self.set_repeat_local(wire_to_repeat(repeat));
            }
            RemotePlaybackCmd::SetSpeedPitch { speed_pitch } => {
                let pitch = self.state.read().pitch_semitones;
                self.set_speed_pitch_local(speed_pitch, pitch);
            }
            RemotePlaybackCmd::AddToQueue { track, next: false } => {
                self.enqueue_tail_local(compact_to_track(&track));
            }
            RemotePlaybackCmd::RemoveFromQueue { queue_item_id } => {
                let idx_opt = {
                    let mut st = self.state.write();
                    st.ensure_queue_item_ids_sync();
                    st.queue_item_ids
                        .iter()
                        .position(|&id| id == queue_item_id)
                };
                if let Some(idx) = idx_opt {
                    let _ = self.remove_queue_item_local(idx, None);
                }
            }
            RemotePlaybackCmd::ClearUpcoming => {
                let _ = self.clear_upcoming_queue_impl_local(None);
            }
            RemotePlaybackCmd::RestoreUpcoming => {
                if let Some(upcoming) = self.last_cleared_upcoming.write().take() {
                    self.restore_upcoming_queue_local(upcoming);
                }
            }
            RemotePlaybackCmd::MoveQueueItem {
                item_id,
                after_item_id,
            } => {
                let indices = {
                    let mut st = self.state.write();
                    st.ensure_queue_item_ids_sync();
                    let min_idx = st.queue_index + 1;
                    let from_opt = st.queue_item_ids.iter().position(|&id| id == item_id);
                    let to_opt = match after_item_id {
                        None => Some(min_idx),
                        Some(aid) => st
                            .queue_item_ids
                            .iter()
                            .position(|&id| id == aid)
                            .map(|after_idx| {
                                if let Some(from) = from_opt
                                    && from < after_idx
                                {
                                    after_idx
                                } else {
                                    after_idx + 1
                                }
                            }),
                    };
                    from_opt.zip(to_opt)
                };
                if let Some((from, to)) = indices {
                    let _ = self.move_queue_item_local(from, to);
                }
            }
            _ => return,
        }
        self.tick_wake.notify_one();
        let me = self.clone();
        self.rt_handle.spawn(async move {
            me.push_mpris_now().await;
        });
    }

    pub(crate) async fn execute_remote_command(self: &Arc<Self>, cmd: RemotePlaybackCmd) {
        if matches!(cmd, RemotePlaybackCmd::UpdateDevicePresence { .. }) {
            // Presence announcements are passive room metadata; never record user action
            // or disturb AP Soft Lease / playback ownership.
            return;
        }
        self.record_user_action();
        match cmd {
            RemotePlaybackCmd::UpdateDevicePresence { .. } => return,
            RemotePlaybackCmd::TogglePause => self.toggle_play_pause_local(),
            RemotePlaybackCmd::Play => self.play_internal(),
            RemotePlaybackCmd::Pause => self.pause_internal(),
            RemotePlaybackCmd::Stop => self.stop_local(),
            RemotePlaybackCmd::Seek { position_ms } => {
                self.seek_secs_internal(position_ms as f64 / 1000.0).await;
            }
            RemotePlaybackCmd::NextTrack => {
                self.advance_track_local(true).await;
            }
            RemotePlaybackCmd::PrevTrack => {
                self.previous_track_local(true, true).await;
            }
            RemotePlaybackCmd::SetVolume { volume } => {
                self.set_volume_local(volume);
            }
            RemotePlaybackCmd::SetMuted { muted } => {
                self.set_muted_local(muted);
            }
            RemotePlaybackCmd::SetShuffle { shuffle } => {
                self.set_shuffle_local(shuffle);
            }
            RemotePlaybackCmd::CycleShuffle { seed_hint } => {
                self.cycle_shuffle_mode_local(seed_hint.map(|s| s.to_string()))
                    .await;
            }
            RemotePlaybackCmd::SetRepeat { repeat } => {
                self.set_repeat_local(wire_to_repeat(repeat));
            }
            RemotePlaybackCmd::PlayTrackList {
                tracks,
                track_ids,
                manifest_pending,
                start_index,
                shuffle,
                smart_shuffle,
                dj_mix,
                context,
                uncensor,
            } => {
                if let Some(policy) = uncensor {
                    let _ = self.apply_inherited_uncensor_policy(policy, true).await;
                }
                let keep_rotor = matches!(context, PlaybackContext::MyWave { .. });
                let (converted, eff_start) = if !track_ids.is_empty() {
                    let len = track_ids.len();
                    let clamped_start = start_index.min(len.saturating_sub(1));
                    let mut full: Vec<Track> =
                        track_ids.iter().map(|id| Track::placeholder(id)).collect();
                    let window_tracks: Vec<Track> =
                        tracks.iter().map(compact_to_track).collect();
                    let win_start =
                        clamped_start.saturating_sub(noctune_connect_proto::QUEUE_WINDOW_BEFORE);
                    let win_end =
                        (clamped_start + noctune_connect_proto::QUEUE_WINDOW_AFTER + 1).min(len);
                    let mut by_id: HashMap<String, Track> =
                        HashMap::with_capacity(window_tracks.len());
                    let mut win_cursor = win_start;
                    for wt in window_tracks {
                        by_id.insert(wt.id.clone(), wt.clone());
                        if let Some(pos) = (win_cursor..win_end).find(|&idx| full[idx].id == wt.id)
                        {
                            full[pos] = wt;
                            win_cursor = pos + 1;
                        }
                    }
                    for qtr in &mut full {
                        if qtr.is_placeholder()
                            && let Some(full_tr) = by_id.get(&qtr.id)
                        {
                            *qtr = full_tr.clone();
                        }
                    }
                    (full, clamped_start)
                } else {
                    let converted: Vec<Track> = tracks.iter().map(compact_to_track).collect();
                    let eff = start_index.min(converted.len().saturating_sub(1));
                    (converted, eff)
                };

                let total_len = converted.len();
                if manifest_pending {
                    let active_tid = converted.get(eff_start).map(|t| t.id.clone());
                    *self.pending_remote_play_manifest.write() =
                        Some(crate::PendingRemotePlayManifest {
                            active_track_id: active_tid,
                            shuffle,
                            smart_shuffle,
                            dj_mix,
                        });
                } else {
                    *self.pending_remote_play_manifest.write() = None;
                }
                *self.active_playback_context.write() = context.clone();
                self.apply_playback_context_to_state(&context);
                if dj_mix {
                    self.play_queue_dj_mix_local(converted, eff_start).await;
                } else if smart_shuffle {
                    if !converted.is_empty() {
                        {
                            let mut st = self.state.write();
                            st.shuffle = true;
                            st.smart_shuffle = true;
                            st.ai_injected_ids.clear();
                            st.settings.shuffle = true;
                            st.settings.smart_shuffle = true;
                            self.save_settings_if_persistent(&st.settings);
                        }
                        self.play_queue_opts_local(converted, eff_start, false, false)
                            .await;
                        self.inject_smart_shuffle_tracks(None).await;
                    }
                } else if shuffle {
                    if !converted.is_empty() {
                        {
                            let mut st = self.state.write();
                            st.shuffle = true;
                            st.smart_shuffle = false;
                            st.settings.shuffle = true;
                            st.settings.smart_shuffle = false;
                            self.save_settings_if_persistent(&st.settings);
                        }
                        self.play_queue_opts_local(converted, eff_start, false, false)
                            .await;
                    }
                } else {
                    self.play_queue_opts_local(converted, eff_start, keep_rotor, false)
                        .await;
                }
                if total_len > tracks.len() {
                    if self.is_headless_speaker || cfg!(feature = "lite") {
                        let start = eff_start.saturating_sub(2);
                        let end = (eff_start + 5).min(total_len);
                        if start < end {
                            self.hydrate_queue_range(start..end);
                        }
                    } else {
                        self.hydrate_queue_range(0..total_len);
                    }
                }
            }
            RemotePlaybackCmd::JumpToQueueItem { queue_item_id } => {
                let idx_opt = {
                    let mut st = self.state.write();
                    st.ensure_queue_item_ids_sync();
                    st.queue_item_ids
                        .iter()
                        .position(|&id| id == queue_item_id)
                };
                if let Some(idx) = idx_opt {
                    self.jump_to_queue_index_local(idx).await;
                }
            }
            RemotePlaybackCmd::AddToQueue { track, next } => {
                let tr = compact_to_track(&track);
                if next {
                    self.enqueue_next_local(tr).await;
                } else {
                    self.enqueue_tail_local(tr);
                }
            }
            RemotePlaybackCmd::RemoveFromQueue { queue_item_id } => {
                let idx_opt = {
                    let mut st = self.state.write();
                    st.ensure_queue_item_ids_sync();
                    st.queue_item_ids
                        .iter()
                        .position(|&id| id == queue_item_id)
                };
                if let Some(idx) = idx_opt {
                    let _ = self.remove_queue_item_local(idx, None);
                }
            }
            RemotePlaybackCmd::ClearUpcoming => {
                let _ = self.clear_upcoming_queue_impl_local(None);
            }
            RemotePlaybackCmd::RestoreUpcoming => {
                let saved = self.last_cleared_upcoming.write().take();
                if let Some(upcoming) = saved {
                    self.restore_upcoming_queue_local(upcoming);
                }
            }
            RemotePlaybackCmd::MoveQueueItem {
                item_id,
                after_item_id,
            } => {
                let indices = {
                    let mut st = self.state.write();
                    st.ensure_queue_item_ids_sync();
                    let min_idx = st.queue_index + 1;
                    let from_opt = st.queue_item_ids.iter().position(|&id| id == item_id);
                    let to_opt = match after_item_id {
                        None => Some(min_idx),
                        Some(aid) => st
                            .queue_item_ids
                            .iter()
                            .position(|&id| id == aid)
                            .map(|after_idx| {
                                if let Some(from) = from_opt
                                    && from < after_idx
                                {
                                    after_idx
                                } else {
                                    after_idx + 1
                                }
                            }),
                    };
                    from_opt.zip(to_opt)
                };
                if let Some((from, to)) = indices {
                    let _ = self.move_queue_item_local(from, to);
                }
            }
            RemotePlaybackCmd::SetDj {
                enabled,
                style,
                set_mode,
                transition_secs,
                beatmatch,
            } => {
                self.set_dj_config_local(
                    enabled,
                    DjTransitionStyle::from_str_id(&style),
                    DjSetMode::from_str_id(&set_mode),
                    transition_secs,
                    beatmatch,
                )
                .await;
            }
            RemotePlaybackCmd::SetSpeedPitch { speed_pitch } => {
                let pitch = self.state.read().pitch_semitones;
                self.set_speed_pitch_local(speed_pitch, pitch);
            }
            RemotePlaybackCmd::TriggerDjMix => {
                self.trigger_dj_mix_now_local().await;
            }
            RemotePlaybackCmd::StartWave {
                seeds,
                title,
                session_id,
                continue_from_current,
                uncensor,
            } => {
                if let Some(policy) = uncensor {
                    let _ = self.apply_inherited_uncensor_policy(policy, true).await;
                }
                if continue_from_current {
                    self.continue_wave_from_current_track_local().await;
                } else {
                    self.start_wave_with_session_local(seeds, title, session_id)
                        .await;
                }
            }
            RemotePlaybackCmd::LikeTrack { track, liked } => {
                let tr = compact_to_track(&track);
                let already = self.state.read().liked_ids.contains(&tr.id);
                if let Some(desired) = liked
                    && already == desired
                {
                    return;
                }
                self.toggle_like_track_local(tr).await;
            }
            RemotePlaybackCmd::SetUncensor { policy } => {
                let changed = self.apply_inherited_uncensor_policy(policy, true).await;
                if changed {
                    let cur_id = self.state.read().current_track.as_ref().map(|t| t.id.clone());
                    if let Some(tid) = cur_id {
                        self.reload_current_track_if_matching(&tid);
                    }
                    self.publish_connect_state();
                }
            }
        }
        self.push_mpris_now().await;
        self.tick_wake.notify_one();
    }
}

pub(crate) fn track_to_compact(t: &Track) -> CompactTrackMeta {
    let source = TrackSource::from_track(t);
    let playback_origin = source.is_youtube().then_some(PlaybackOriginWire::Yt);
    CompactTrackMeta {
        id: t.id.clone(),
        title: t.title.clone(),
        version: t.version.clone(),
        artists: t
            .artists
            .iter()
            .map(|a| CompactArtistMeta {
                id: a.id.clone(),
                name: a.name.clone(),
            })
            .collect(),
        albums: t
            .albums
            .iter()
            .map(|a| CompactAlbumMeta {
                id: a.id.clone(),
                title: a.title.clone(),
                cover_uri: a.cover_uri.clone(),
            })
            .collect(),
        duration_ms: t.duration_ms,
        cover_uri: t.cover_uri_raw().map(str::to_string),
        explicit: t.is_explicit(),
        available: !t.is_unavailable(),
        r128: t.r128.as_ref().map(|r| CompactR128 { i: r.i, tp: r.tp }),
        canonical_track_id: t.id.clone(),
        source: Some(source.to_wire()),
        yt_video_id: t.youtube_video_id().map(str::to_string),
        playback_origin,
    }
}

pub(crate) fn compact_to_track(m: &CompactTrackMeta) -> Track {
    let mut canonical_id = if m.canonical_track_id.trim().is_empty() {
        m.id.clone()
    } else {
        m.canonical_track_id.clone()
    };
    if let TrackSourceWire::YouTube { video_id } = m.effective_source()
        && !video_id.is_empty()
        && (canonical_id.trim().is_empty() || canonical_id == video_id)
    {
        canonical_id = format!("{}{}", noctune_api::YT_ID_PREFIX, video_id);
    }
    Track {
        id: canonical_id,
        title: m.title.clone(),
        version: m.version.clone(),
        duration_ms: m.duration_ms,
        available: m.available,
        artists: m
            .artists
            .iter()
            .map(|a| Artist {
                id: a.id.clone(),
                name: a.name.clone(),
                ..Default::default()
            })
            .collect(),
        albums: m
            .albums
            .iter()
            .map(|a| Album {
                id: a.id.clone(),
                title: a.title.clone(),
                cover_uri: a.cover_uri.clone(),
                ..Default::default()
            })
            .collect(),
        cover_uri: m.cover_uri.clone(),
        r128: m.r128.as_ref().map(|r| R128Info { i: r.i, tp: r.tp }),
        content_warning: m.explicit.then(|| "explicit".to_string()),
        ..Default::default()
    }
}

pub(crate) fn repeat_to_wire(r: RepeatMode) -> RepeatModeWire {
    match r {
        RepeatMode::None => RepeatModeWire::None,
        RepeatMode::Playlist => RepeatModeWire::Playlist,
        RepeatMode::Track => RepeatModeWire::Track,
    }
}

pub(crate) fn wire_to_repeat(r: RepeatModeWire) -> RepeatMode {
    match r {
        RepeatModeWire::None => RepeatMode::None,
        RepeatModeWire::Playlist => RepeatMode::Playlist,
        RepeatModeWire::Track => RepeatMode::Track,
    }
}

fn build_playback_context(
    st: &crate::PlayerUiState,
    explicit_ctx: &PlaybackContext,
) -> PlaybackContext {
    if st.wave_active && !st.wave_generative_active {
        return PlaybackContext::MyWave {
            wave_session_id: st.wave_session_id.clone(),
            seeds: st.wave_seeds.clone(),
            mood_level: if st.wave_mood_level > 0 {
                st.wave_mood_level
            } else {
                st.settings.wave_mood_level
            },
            energy_level: if st.wave_energy_level > 0 {
                st.wave_energy_level
            } else {
                st.settings.wave_energy_level
            },
            filters: WaveFiltersSnapshot {
                incognito: st.wave_incognito,
                ai_reduced: st.wave_ai_reduced,
                allow_explicit: st.wave_allow_explicit,
                child_safe: st.wave_child_safe,
                title: st.wave_title.clone(),
            },
        };
    }
    explicit_ctx.clone()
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

/// Returns `true` when an incoming remote clock/state snapshot was stamped *before* a local
/// optimistic remote command sent within the last 1.5 seconds, preventing in-flight stale
/// speaker heartbeats from visually snapping Pause/Seek/Volume buttons back.
fn is_stale_remote_update(cmd_sent_ms: i64, clock_updated_at_ms: i64, now_server_ms: i64) -> bool {
    const OPTIMISTIC_GUARD_MS: i64 = 1_500;
    cmd_sent_ms > 0
        && now_server_ms.saturating_sub(cmd_sent_ms) < OPTIMISTIC_GUARD_MS
        && clock_updated_at_ms < cmd_sent_ms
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

    #[tokio::test]
    async fn connect_facade_manifest_2000_tracks_placeholders_and_remote_clock_and_volume_isolation() {
        use super::*;
        use crate::connect::transport::{
            AuthOkPayload, BoxFuture, ConnectTransport, TransportConnectError,
            TransportConnectParams, TransportConnection, TransportSession,
        };
        use noctune_cache::{ConnectConfig, ConnectSecretsBlob};
        use noctune_connect_proto::{
            DeviceKind, PlaybackClock, PubKey32, QueueWindowTrack, RoomAssignment, RoomDeviceInfo,
            RoomIdentity, SessionVersion,
        };
        use std::sync::atomic::Ordering;

        struct MockTransport {
            room: RoomIdentity,
            active_pk: PubKey32,
            tx_to_client: Arc<parking_lot::Mutex<Option<tokio::sync::mpsc::Sender<crate::connect::TransportEvent>>>>,
        }

        impl ConnectTransport for MockTransport {
            fn kind(&self) -> &'static str {
                "mock"
            }

            fn resolve_assignment(
                &self,
                room_id: noctune_connect_proto::RoomId,
            ) -> BoxFuture<'_, std::result::Result<RoomAssignment, TransportConnectError>> {
                Box::pin(async move {
                    Ok(RoomAssignment {
                        room_id,
                        relay_url: "ws://127.0.0.1:0/v1/ws".to_string(),
                        relay_pk: PubKey32([2u8; 32]),
                        relay_epoch: 1,
                        lease_until_ms: chrono::Utc::now().timestamp_millis() + 60_000,
                        coordinator_sig: noctune_connect_proto::Sig64([0u8; 64]),
                    })
                })
            }

            fn connect(
                &self,
                _assignment: &RoomAssignment,
                _params: TransportConnectParams,
            ) -> BoxFuture<'_, std::result::Result<TransportConnection, TransportConnectError>> {
                let (session, in_tx, mut out_rx, _close_rx) = TransportSession::in_memory_pair(64);
                *self.tx_to_client.lock() = Some(in_tx);
                tokio::spawn(async move { while out_rx.recv().await.is_some() {} });
                let active_pk = self.active_pk;
                let room_id = self.room.room_id();
                let _ = room_id;
                Box::pin(async move {
                    Ok(TransportConnection {
                        auth_ok: AuthOkPayload {
                            server_generation: uuid::Uuid::new_v4(),
                            session_version: SessionVersion {
                                relay_epoch: 1,
                                playback_epoch: 3,
                                state_revision: 1,
                            },
                            active_device_pk: Some(active_pk),
                            devices: vec![RoomDeviceInfo {
                                device_pk: active_pk,
                                device_id: active_pk.to_hex(),
                                device_name: "Studio PC".to_string(),
                                device_kind: DeviceKind::Desktop,
                                capabilities: Default::default(),
                                is_sleeping: false,
                                volume: 0.72,
                                muted: false,
                                connected_at_ms: 1000,
                                yt_gateway: None,
                            }],
                            latest_state: None,
                            manifest_blob: None,
                            wrapped_key: None,
                            server_time_ms: chrono::Utc::now().timestamp_millis(),
                        },
                        relay_pk: PubKey32([2u8; 32]),
                        tofu_newly_pinned_pk: None,
                        session,
                    })
                })
            }
        }

        let (_guard, _root) = crate::test_core_lock().await;
        let room = RoomIdentity::generate().unwrap();
        let remote_dev = noctune_connect_proto::DeviceIdentity::generate().unwrap();
        let mut secrets = ConnectSecretsBlob::new_fresh().unwrap();
        secrets.set_room_secret(room.room_secret());
        let cfg = ConnectConfig {
            enabled: true,
            device_name: "Phone".to_string(),
            ..Default::default()
        };

        let transport_tx = Arc::new(parking_lot::Mutex::new(None));
        let transport = Arc::new(MockTransport {
            room: room.clone(),
            active_pk: remote_dev.device_pk,
            tx_to_client: transport_tx,
        });
        let (connect, connect_rx) =
            ConnectEngine::start_with_transport(cfg, secrets, transport, false);
        let (core, _notif_rx) = PlayerCore::start_with_connect_engine(
            Some("noctune_facade_test"),
            false,
            connect,
            connect_rx,
            None,
            true,
        )
        .await
        .unwrap();

        // Wait until MockTransport connects and switches PlaybackTarget::Remote
        let deadline = Instant::now() + std::time::Duration::from_secs(3);
        while Instant::now() < deadline {
            if core.playback_target().is_remote() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(15)).await;
        }
        assert!(core.playback_target().is_remote());

        // Set local volume/muted baseline and verify Remote volume/mute NEVER overwrites local settings!
        let orig_local_vol = core.state.read().volume;
        let orig_local_muted = core.state.read().muted;
        core.set_volume(0.33);
        core.set_muted(true);
        {
            let st = core.state.read();
            assert_eq!(st.volume, orig_local_vol);
            assert_eq!(st.settings.volume, orig_local_vol);
            assert_eq!(st.muted, orig_local_muted);
            assert_eq!(st.settings.muted, orig_local_muted);
            assert!((st.connect.active_device_volume - 0.33).abs() < 1e-5);
            assert!(st.connect.active_device_muted);
        }

        // Apply 2,000-track QueueManifest + QueueWindow and verify 1-to-1 lockstep + placeholders
        let items: Vec<QueueItemRef> = (1..=2000u64)
            .map(|id| QueueItemRef {
                queue_item_id: id,
                track_id: format!("tr_{id}"),
            })
            .collect();
        let manifest = QueueManifest {
            queue_rev: 10,
            items,
            active_item_id: Some(500),
            shuffle_order: None,
            repeat: RepeatModeWire::Playlist,
            context: PlaybackContext::None,
            ai_injected_ids: Vec::new(),
        };
        core.apply_remote_queue_manifest(manifest);
        {
            let st = core.state.read();
            assert_eq!(st.queue.len(), 2000);
            assert_eq!(st.queue_item_ids.len(), 2000);
            assert_eq!(st.queue_index, 499);
            assert!(st.queue[0].is_placeholder());
            assert!(st.queue[499].is_placeholder());
        }

        let window = QueueWindow {
            queue_rev: 10,
            center_item_id: Some(500),
            tracks: vec![QueueWindowTrack {
                queue_item_id: 500,
                track: CompactTrackMeta {
                    id: "tr_500".into(),
                    title: "Real Song 500".into(),
                    duration_ms: 180_000,
                    available: true,
                    canonical_track_id: "tr_500".into(),
                    ..Default::default()
                },
            }],
        };
        core.apply_remote_queue_window(window);
        {
            let st = core.state.read();
            assert!(!st.queue[499].is_placeholder());
            assert_eq!(st.queue[499].title, "Real Song 500");
            assert_eq!(st.current_track.as_ref().map(|t| t.title.as_str()), Some("Real Song 500"));
        }

        // Verify RemoteStateUpdated projects remote PlaybackClock in live_position_secs & playback_clock_snapshot
        let now_srv = core.connect.now_server_ms();
        core.apply_remote_state_view(&RemoteStateView {
            sender_device_id: remote_dev.device_pk.to_hex(),
            session_epoch: 3,
            clock: PlaybackClock::new(45_000, now_srv - 2_000, 1.0, ClockState::Playing),
            queue_rev: 10,
            active_item_id: Some(500),
            current_track: Some(CompactTrackMeta {
                id: "tr_500".into(),
                title: "Real Song 500".into(),
                duration_ms: 180_000,
                available: true,
                canonical_track_id: "tr_500".into(),
                ..Default::default()
            }),
            context: PlaybackContext::None,
            shuffle: false,
            smart_shuffle: false,
            repeat: RepeatModeWire::Playlist,
            dj_enabled: false,
            volume: 0.72,
            muted: false,
            speed_pitch: 1.0,
            uncensor: None,
        });
        let snap = core.playback_clock_snapshot();
        assert!(snap.is_playing);
        assert!(snap.position_secs >= 46.5 && snap.position_secs <= 50.0);
        assert!(core.live_position_secs() >= 46.5);

        // Apply delta (10 -> 11), then verify stale QueueManifest(rev=10) on Bulk lane NEVER downgrades rev=11!
        core.apply_remote_queue_delta(QueueDelta {
            base_rev: 10,
            new_rev: 11,
            active_item_id: Some(500),
            op: QueueDeltaOp::InsertAfter {
                after_item_id: Some(500),
                items: vec![QueueItemRef {
                    queue_item_id: 2001,
                    track_id: "tr_extra".to_string(),
                }],
            },
        });
        assert_eq!(core.state.read().queue.len(), 2001);
        assert_eq!(core.state.read().queue_revision, 11);

        let stale_manifest = QueueManifest {
            queue_rev: 10,
            items: (1..=2000u64)
                .map(|id| QueueItemRef {
                    queue_item_id: id,
                    track_id: format!("tr_{id}"),
                })
                .collect(),
            active_item_id: Some(500),
            shuffle_order: None,
            repeat: RepeatModeWire::Playlist,
            context: PlaybackContext::None,
            ai_injected_ids: Vec::new(),
        };
        core.apply_remote_queue_manifest(stale_manifest);
        assert_eq!(core.state.read().queue.len(), 2001);
        assert_eq!(core.state.read().queue_revision, 11);

        // Mobile background/foreground lifecycle flag
        assert!(!core.app_in_background.load(Ordering::Acquire));
        core.on_mobile_background();
        assert!(core.app_in_background.load(Ordering::Acquire));
        core.on_mobile_foreground();
        assert!(!core.app_in_background.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn clock_sync_action_executes_noop_slew_and_snap_without_mutating_user_speed() {
        use noctune_connect_proto::{ClockState, ClockSyncAction, PlaybackClock};
        use std::sync::atomic::Ordering;

        let (_guard, _root) = crate::test_core_lock().await;
        let (core, _rx) = crate::PlayerCore::start(Some("noctune_clock_sync_test"), false)
            .await
            .unwrap();
        {
            let mut st = core.state.write();
            st.current_track = Some(noctune_api::Track {
                id: "tr_clock".into(),
                title: "Clock Track".into(),
                duration_ms: 180_000,
                available: true,
                ..Default::default()
            });
            st.duration_secs = 180.0;
            st.position_secs = 20.0;
            st.playback_speed = 1.0;
            st.is_playing = false;
        }
        let now_srv = core.connect.now_server_ms();

        // 1. Drift < 40ms -> Noop
        let noop_clock = PlaybackClock::new(20_025, now_srv, 0.0, ClockState::Paused);
        let a1 = core.apply_clock_sync_action(&noop_clock).await;
        assert_eq!(a1, ClockSyncAction::Noop);
        assert!(!core.clock_sync_slew_active.load(Ordering::Acquire));
        assert_eq!(core.state.read().playback_speed, 1.0);

        // 2. Drift 120ms -> Slew (preserves user st.playback_speed == 1.0)
        let slew_clock = PlaybackClock::new(20_120, now_srv, 0.0, ClockState::Paused);
        let a2 = core.apply_clock_sync_action(&slew_clock).await;
        assert!(matches!(a2, ClockSyncAction::Slew { rate_factor } if rate_factor > 1.0));
        assert!(core.clock_sync_slew_active.load(Ordering::Acquire));
        assert_eq!(*core.clock_sync_base_speed.read(), Some(1.0));
        assert_eq!(core.state.read().playback_speed, 1.0);

        // 3. Convergence back < 40ms -> Noop clears slew and restores base speed
        let a3 = core.apply_clock_sync_action(&noop_clock).await;
        assert_eq!(a3, ClockSyncAction::Noop);
        assert!(!core.clock_sync_slew_active.load(Ordering::Acquire));
        assert_eq!(*core.clock_sync_base_speed.read(), None);
        assert_eq!(core.state.read().playback_speed, 1.0);

        // 4. Drift >= 250ms -> Snap seeks to target position cleanly
        let snap_clock = PlaybackClock::new(45_500, now_srv, 0.0, ClockState::Paused);
        let a4 = core.apply_clock_sync_action(&snap_clock).await;
        assert_eq!(a4, ClockSyncAction::Snap { target_pos_ms: 45_500 });
        assert!(!core.clock_sync_slew_active.load(Ordering::Acquire));
        assert!((core.state.read().position_secs - 45.5).abs() < 1e-3);
        assert_eq!(core.state.read().playback_speed, 1.0);
    }

    #[test]
    fn build_remote_play_track_list_bounds_window_and_frame_size_for_200_and_1500_tracks() {
        use crate::queue::build_remote_play_track_list;
        use noctune_api::Track;
        use noctune_connect_proto::{PlaybackContext, RemotePlaybackCmd};

        let make_tracks = |n: usize| -> Vec<Track> {
            (0..n)
                .map(|i| Track {
                    id: format!("1000{i}"),
                    title: format!("Track {i}"),
                    duration_ms: 180_000,
                    available: true,
                    ..Default::default()
                })
                .collect()
        };

        // 20 tracks: inline full metadata, zero track_ids needed
        let t20 = make_tracks(20);
        let (cmd20, bulk20) = build_remote_play_track_list(
            &t20,
            7,
            false,
            false,
            false,
            PlaybackContext::None,
            1,
            None,
        );
        assert!(bulk20.is_none());
        assert!(serde_json::to_vec(&cmd20).unwrap().len() <= 44 * 1024);
        match cmd20 {
            RemotePlaybackCmd::PlayTrackList {
                tracks,
                track_ids,
                manifest_pending,
                start_index,
                ..
            } => {
                assert_eq!(tracks.len(), 20);
                assert!(track_ids.is_empty());
                assert!(!manifest_pending);
                assert_eq!(start_index, 7);
            }
            other => panic!("unexpected cmd: {other:?}"),
        }

        // 200 tracks at index 120: windowed [-10..+30] (41 tracks) + 200 track_ids, <= 44 KiB
        let t200 = make_tracks(200);
        let (cmd200, bulk200) = build_remote_play_track_list(
            &t200,
            120,
            false,
            false,
            false,
            PlaybackContext::None,
            2,
            None,
        );
        assert!(bulk200.is_none());
        assert!(serde_json::to_vec(&cmd200).unwrap().len() <= 44 * 1024);
        match cmd200 {
            RemotePlaybackCmd::PlayTrackList {
                tracks,
                track_ids,
                manifest_pending,
                start_index,
                ..
            } => {
                assert_eq!(tracks.len(), 41);
                assert_eq!(track_ids.len(), 200);
                assert!(!manifest_pending);
                assert_eq!(start_index, 120);
                assert_eq!(tracks[10].id, "1000120");
            }
            other => panic!("unexpected cmd: {other:?}"),
        }

        // 1500 tracks at index 700: manifest_pending + BulkTransfer QueueManifest
        let t1500 = make_tracks(1500);
        let (cmd1500, bulk1500) = build_remote_play_track_list(
            &t1500,
            700,
            false,
            false,
            true,
            PlaybackContext::None,
            9,
            None,
        );
        assert!(serde_json::to_vec(&cmd1500).unwrap().len() <= 44 * 1024);
        match cmd1500 {
            RemotePlaybackCmd::PlayTrackList {
                tracks,
                track_ids,
                manifest_pending,
                start_index,
                dj_mix,
                ..
            } => {
                assert_eq!(tracks.len(), 41);
                assert!(track_ids.is_empty());
                assert!(manifest_pending);
                assert_eq!(start_index, 10);
                assert_eq!(tracks[start_index].id, "1000700");
                assert!(dj_mix);
            }
            other => panic!("unexpected cmd: {other:?}"),
        }
        let (manifest, window) = bulk1500.expect("1500-track list must attach bulk manifest");
        assert_eq!(manifest.items.len(), 1500);
        assert_eq!(manifest.active_item_id, Some(701));
        assert_eq!(window.tracks.len(), 41);
        assert_eq!(window.center_item_id, Some(701));
    }

    #[tokio::test]
    async fn mywave_context_preserves_mood_energy_and_filters_without_mutating_local_settings() {
        use noctune_connect_proto::{PlaybackContext, WaveFiltersSnapshot};

        let (_guard, _root) = crate::test_core_lock().await;
        let (core, _rx) = crate::PlayerCore::start(Some("noctune_wave_ctx_test"), false)
            .await
            .unwrap();
        {
            let mut st = core.state.write();
            st.settings.wave_mood_level = 1;
            st.settings.wave_energy_level = 1;
            st.settings.wave_allow_explicit = false;
            st.settings.wave_child_safe = true;
            st.settings.wave_incognito = false;
            st.settings.wave_ai_reduced = false;
        }
        core.apply_playback_context_to_state(&PlaybackContext::MyWave {
            wave_session_id: Some("rotor-sid-42".into()),
            seeds: vec!["user:onyourwave".into(), "moodEnergy:happy".into()],
            mood_level: 4,
            energy_level: 3,
            filters: WaveFiltersSnapshot {
                incognito: true,
                ai_reduced: true,
                allow_explicit: true,
                child_safe: false,
                title: "Вечерний вайб".into(),
            },
        });
        let st = core.state.read();
        assert_eq!(st.wave_mood_level, 4);
        assert_eq!(st.wave_energy_level, 3);
        assert!(st.wave_allow_explicit);
        assert!(!st.wave_child_safe);
        assert!(st.wave_incognito);
        assert!(st.wave_ai_reduced);
        // Local user settings must NOT be overwritten by transferred wave state
        assert_eq!(st.settings.wave_mood_level, 1);
        assert_eq!(st.settings.wave_energy_level, 1);
        assert!(!st.settings.wave_allow_explicit);
        assert!(st.settings.wave_child_safe);
    }

    #[tokio::test]
    async fn remote_optimistic_transport_and_instant_dispatch_never_snap_back() {
        use crate::connect::PlaybackTarget;
        use noctune_connect_proto::{ClockState, PlaybackClock, RemotePlaybackCmd};

        let (_guard, _root) = crate::test_core_lock().await;
        let (core, _rx) = crate::PlayerCore::start(Some("noctune_remote_opt_test"), false)
            .await
            .unwrap();
        let remote_target = PlaybackTarget::Remote {
            device_id: "speaker-1".into(),
            device_name: "Alisa Lite".into(),
        };
        core.connect.set_test_playback_target(remote_target.clone());
        {
            let mut st = core.state.write();
            st.duration_secs = 200.0;
            st.position_secs = 10.0;
            st.is_playing = false;
            st.connect.target = remote_target;
        }
        // Seed stale remote clock saying Paused at 10s
        core.connect.optimistically_update_remote_clock(|_, now| {
            PlaybackClock::new(10_000, now, 0.0, ClockState::Paused)
        });

        // Optimistic TogglePause & Seek must NOT be reverted by `tick()`!
        core.toggle_play_pause();
        assert!(core.state.read().is_playing);
        let clock = core.connect.remote_clock().unwrap();
        assert_eq!(clock.state, ClockState::Playing);

        core.seek_secs(75.0).await;
        let _ = core.tick(false).await;
        assert!(
            core.state.read().is_playing,
            "tick() must preserve optimistic remote Playing state"
        );
        assert!(
            (core.state.read().position_secs - 75.0).abs() < 1.5,
            "tick() must preserve optimistic remote seek position, got {}",
            core.state.read().position_secs
        );

        // Instant dispatch mutates local speaker state synchronously without awaiting network
        core.dispatch_remote_command(RemotePlaybackCmd::SetVolume { volume: 0.42 });
        assert!((core.state.read().volume - 0.42).abs() < 0.01);
        core.dispatch_remote_command(RemotePlaybackCmd::Pause);
        assert!(!core.state.read().is_playing);
    }

    #[test]
    fn stale_remote_update_rejects_pre_command_snapshots_and_expires_after_window() {
        use super::is_stale_remote_update;
        // Command sent at t=10_000, stale snapshot from t=9_850 arrives at t=10_120 -> stale!
        assert!(is_stale_remote_update(10_000, 9_850, 10_120));
        // Fresh response stamped at t=10_030 -> NOT stale!
        assert!(!is_stale_remote_update(10_000, 10_030, 10_120));
        // Guard expires after 1.5s even if clocks drifted -> NOT stale!
        assert!(!is_stale_remote_update(10_000, 9_850, 11_600));
        // No command sent yet -> NOT stale!
        assert!(!is_stale_remote_update(0, 9_850, 10_120));
    }
}
