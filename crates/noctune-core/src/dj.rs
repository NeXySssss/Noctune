use crate::{CoreNotification, PlayerCore};
use std::sync::Arc;
use noctune_api::Track;
use noctune_audio::{
    analyze_track_media, is_neural_dj_allowed_on_host, is_neural_model_ready, plan_dj_mix_order,
    r128_gain, system_memory_mib, trim_process_heap, AudioCommand, DjConfig,
    DjSetMode, DjTransitionStyle, NeuralWorkerJob, PlayTrackRequest, TrackDjAnalysis,
};
use noctune_cache::RepeatMode;
use noctune_connect_proto::RemotePlaybackCmd;

pub(crate) fn compute_dj_norm_gain(
    norm_enabled: bool,
    r128_lufs: Option<f32>,
    r128_peak: Option<f32>,
) -> f32 {
    if !norm_enabled {
        return 1.0;
    }
    match r128_lufs {
        Some(i) => r128_gain(i, r128_peak.unwrap_or(f32::NAN)),
        None => 1.0,
    }
}

pub(super) fn insert_dj_analysis_bounded(
    st: &mut crate::PlayerUiState,
    track_id: String,
    analysis: TrackDjAnalysis,
) {
    let cap = if cfg!(any(target_os = "android", target_os = "ios")) { 32 } else { 64 };
    if st.dj_analyses.len() >= cap && !st.dj_analyses.contains_key(&track_id) {
        let cur_id = st.current_track.as_ref().map(|c| c.id.clone());
        let keep_ids: std::collections::HashSet<String> = st
            .queue
            .iter()
            .skip(st.queue_index)
            .take(16)
            .map(|q| q.id.clone())
            .collect();
        st.dj_analyses.retain(|id, _| {
            cur_id.as_deref() == Some(id.as_str()) || keep_ids.contains(id)
        });
        while st.dj_analyses.len() >= cap {
            let drop_key = st
                .dj_analyses
                .keys()
                .find(|id| cur_id.as_deref() != Some(id.as_str()))
                .cloned();
            if let Some(k) = drop_key {
                st.dj_analyses.remove(&k);
            } else {
                break;
            }
        }
    }
    st.dj_analyses.insert(track_id, analysis);
}

impl PlayerCore {
    /// Invalidate the current request synchronously. Its task kills and reaps
    /// the child before a replacement may start, without blocking the UI.
    pub fn kill_neural_worker(&self) {
        self.neural_worker.cancel();
    }

    pub(super) fn spawn_dj_analyze(self: &Arc<Self>, req: &PlayTrackRequest) {
        if self.is_headless_speaker || cfg!(feature = "lite") {
            return;
        }
        if !self.state.read().dj_enabled {
            return;
        }
        if req.dj_analysis.is_some()
            || self.state.read().dj_analyses.contains_key(&req.track_id)
        {
            return;
        }
        {
            let mut inf = self.dj_inflight.write();
            if !inf.insert(req.track_id.clone()) {
                return;
            }
        }
        let me = self.clone();
        let tid = req.track_id.clone();
        let media = req.media.clone();
        let dur_ms = req.duration_ms;
        self.rt_handle.spawn(async move {
            let tid_inner = tid.clone();
            let res = tokio::task::spawn_blocking(move || {
                let r = analyze_track_media(&media, dur_ms);
                trim_process_heap();
                r
            })
            .await;
            me.dj_inflight.write().remove(&tid_inner);
            if let Ok(Ok(analysis)) = res {
                {
                    let mut st = me.state.write();
                    insert_dj_analysis_bounded(&mut st, tid_inner.clone(), analysis.clone());
                }
                me.audio.send(AudioCommand::UpdateTrackDjAnalysis {
                    track_id: tid_inner,
                    analysis,
                });
                // Once BPM/beat-grid is ready, immediately pre-render the Neural 4-Stem transition!
                me.maybe_spawn_neural_dj_render(None);
            }
        });
    }

    /// Background pre-renderer for the REAL HTDemucs 4-Stem + Signalsmith Stretch AI DJ engine!
    /// Separates the transition windows of Deck A and Deck B into 4 stems (`vocals`, `drums`, `bass`, `other`),
    /// locks beat grids, prevents vocal clash, and arms the pre-rendered PCM inside `AudioEngine`.
    /// Returns `true` when a render task was actually scheduled.
    pub(super) fn maybe_spawn_neural_dj_render(
        self: &Arc<Self>,
        forced_trigger_secs: Option<f64>,
    ) -> bool {
        let mut st = self.state.write();
        if forced_trigger_secs.is_none() && (!st.dj_enabled || !st.is_playing) {
            return false;
        }

        if !is_neural_dj_allowed_on_host() {
            if let Some(mib) = system_memory_mib() {
                let gb = (mib as f64 / 1024.0).round() as u64;
                st.dj_neural_status = format!("✓ DSP-режим ({gb} ГБ ОЗУ — экономия памяти)");
            } else {
                st.dj_neural_status = "✓ DSP-режим".into();
            }
            return false;
        }

        // Hold the deck snapshot through reservation so a preload reset cannot
        // race between reading the pair and registering a new child.
        let active = self.active_track_req.read();
        let next = self.next_track_req.read();
        let (Some(req_a), Some(req_b)) = (active.as_ref(), next.as_ref()) else {
            return false;
        };
        if req_a.track_id == req_b.track_id {
            return false;
        }
        if forced_trigger_secs.is_none() {
            let inf = self.dj_inflight.read();
            if inf.contains(&req_a.track_id) || inf.contains(&req_b.track_id) {
                return false;
            }
        }

        let pair = (req_a.track_id.clone(), req_b.track_id.clone());
        let Some((id, cancel)) = self
            .neural_worker
            .reserve(pair.clone(), forced_trigger_secs.is_some())
        else {
            return false;
        };
        st.dj_neural_status.clear();
        let norm_enabled = st.settings.normalization;
        let analysis_a = st.dj_analyses.get(&req_a.track_id).cloned();
        let analysis_b = st.dj_analyses.get(&req_b.track_id).cloned();
        let gain_a = compute_dj_norm_gain(norm_enabled, req_a.r128_lufs, req_a.r128_peak);
        let gain_b = compute_dj_norm_gain(norm_enabled, req_b.r128_lufs, req_b.r128_peak);

        let job = NeuralWorkerJob {
            from_track_id: req_a.track_id.clone(),
            media_a: req_a.media.clone(),
            dur_a_ms: req_a.duration_ms,
            gain_a,
            analysis_a,
            to_track_id: req_b.track_id.clone(),
            media_b: req_b.media.clone(),
            dur_b_ms: req_b.duration_ms,
            gain_b,
            analysis_b,
            set_mode: st.dj_set_mode,
            style: st.dj_style,
            transition_secs: st.dj_transition_secs,
            beatmatch: st.dj_beatmatch,
            forced_trigger_secs,
        };

        let is_forced = forced_trigger_secs.is_some();
        let me = self.clone();
        self.rt_handle.spawn(async move {
            let result = me
                .neural_worker
                .render(id, job, cancel, |msg| {
                    let mut st = me.state.write();
                    if me.neural_worker.is_current(id) {
                        st.dj_neural_status = msg.to_owned();
                    }
                })
                .await;

            let mut should_fallback_mix_now = false;
            {
                let mut st = me.state.write();
                let active = me.active_track_req.read();
                let next = me.next_track_req.read();
                me.neural_worker.finish(id, || {
                    if active.as_ref().is_none_or(|r| r.track_id != pair.0)
                        || next.as_ref().is_none_or(|r| r.track_id != pair.1)
                    {
                        return false;
                    }
                    match result {
                        Ok(transition) => {
                            me.audio
                                .send(AudioCommand::SetPreRenderedTransition(transition));
                            true
                        }
                        Err(e) => {
                            tracing::warn!("Neural DJ render failed, using DSP: {e:#}");
                            st.dj_neural_status = format!("DSP-резерв ({e})");
                            if is_forced {
                                should_fallback_mix_now = true;
                            }
                            false
                        }
                    }
                });
            }
            if should_fallback_mix_now {
                me.audio.send(AudioCommand::TriggerDjMixNow);
            }
        });
        true
    }

    /// Configure the real-time stratum-dsp Club AI DJ automix engine.
    pub async fn set_dj_config(
        self: &Arc<Self>,
        enabled: bool,
        style: DjTransitionStyle,
        set_mode: DjSetMode,
        transition_secs: f32,
        beatmatch: bool,
    ) {
        self.record_user_action();
        if self.playback_target().is_remote() {
            self.send_remote_cmd(RemotePlaybackCmd::SetDj {
                enabled,
                style: style.as_str_id().to_string(),
                set_mode: set_mode.as_str_id().to_string(),
                transition_secs: if transition_secs.is_finite() {
                    transition_secs.clamp(4.0, 16.0)
                } else {
                    8.0
                },
                beatmatch,
            });
            return;
        }
        self.set_dj_config_local(enabled, style, set_mode, transition_secs, beatmatch)
            .await;
    }

    pub(crate) async fn set_dj_config_local(
        self: &Arc<Self>,
        enabled: bool,
        style: DjTransitionStyle,
        set_mode: DjSetMode,
        transition_secs: f32,
        beatmatch: bool,
    ) {
        let secs = if transition_secs.is_finite() {
            transition_secs.clamp(4.0, 16.0)
        } else {
            8.0
        };
        let cfg = DjConfig {
            enabled,
            style,
            set_mode,
            transition_secs: secs,
            beatmatch,
        };
        {
            let mut st = self.state.write();
            self.kill_neural_worker();
            st.dj_enabled = enabled;
            st.dj_style = style;
            st.dj_set_mode = set_mode;
            st.dj_transition_secs = secs;
            st.dj_beatmatch = beatmatch;
            st.settings.dj_enabled = enabled;
            st.settings.dj_style = style.as_str_id().to_string();
            st.settings.dj_set_mode = set_mode.as_str_id().to_string();
            st.settings.dj_transition_secs = secs;
            st.settings.dj_beatmatch = beatmatch;
            self.save_settings_if_persistent(&st.settings);
        }
        self.audio.send(AudioCommand::SetDjConfig(cfg));
        self.publish_connect_state();

        if enabled {
            // Immediately ensure active & next tracks are resolved, analyzed, and neural-rendered!
            let cur_track = self.state.read().current_track.clone();
            if let Some(tr) = cur_track {
                let need_active = self
                    .active_track_req
                    .read()
                    .as_ref()
                    .map(|r| r.track_id != tr.id)
                    .unwrap_or(true);
                if (need_active || !self.state.read().dj_analyses.contains_key(&tr.id))
                    && let Ok((req, _, _)) = self.resolve_track_request(&tr, true).await
                {
                    let still_current = self
                        .state
                        .read()
                        .current_track
                        .as_ref()
                        .is_some_and(|c| c.id == tr.id);
                    if still_current {
                        *self.active_track_req.write() = Some(req.clone());
                        self.spawn_dj_analyze(&req);
                    }
                }
            }
            self.clear_preload_sync();
            self.maybe_preload_next().await;
            self.maybe_spawn_neural_dj_render(None);
        } else {
            self.state.write().dj_neural_status.clear();
        }
    }

    /// Fire a Club DJ transition IMMEDIATELY into the next track (Pioneer CDJ "Drop Now" button!).
    pub async fn trigger_dj_mix_now(self: &Arc<Self>) {
        self.record_user_action();
        if self.playback_target().is_remote() {
            self.send_remote_cmd(RemotePlaybackCmd::TriggerDjMix);
            return;
        }
        self.trigger_dj_mix_now_local().await;
    }

    pub(crate) async fn trigger_dj_mix_now_local(self: &Arc<Self>) {
        let was_repeat_track = {
            let mut st = self.state.write();
            if st.repeat == RepeatMode::Track {
                st.repeat = RepeatMode::None;
                st.settings.repeat = RepeatMode::None;
                self.save_settings_if_persistent(&st.settings);
                true
            } else {
                false
            }
        };
        if was_repeat_track {
            self.clear_preload_sync();
        }
        let (cur_track, next_track) = {
            let st = self.state.read();
            let cur = st.current_track.clone();
            let next = if st.queue_index + 1 < st.queue.len() {
                st.queue.get(st.queue_index + 1).cloned()
            } else if !st.queue.is_empty() && st.repeat == RepeatMode::Playlist {
                st.queue.first().cloned()
            } else {
                None
            };
            (cur, next)
        };
        let Some(next) = next_track else {
            self.emit(CoreNotification::Toast("Нет следующего трека для сведения".into()));
            return;
        };

        // Ensure Deck A request is known
        if let Some(ref cur) = cur_track {
            let need_a = self
                .active_track_req
                .read()
                .as_ref()
                .map(|r| r.track_id != cur.id)
                .unwrap_or(true);
            if need_a
                && let Ok((req, _, _)) = self.resolve_track_request(cur, true).await
            {
                let still_current = self
                    .state
                    .read()
                    .current_track
                    .as_ref()
                    .is_some_and(|c| c.id == cur.id);
                if still_current {
                    *self.active_track_req.write() = Some(req.clone());
                    self.spawn_dj_analyze(&req);
                }
            }
        }

        // Ensure Deck B is loaded before firing!
        if self.preloaded_track_id.read().as_deref() != Some(next.id.as_str()) {
            self.clear_preload_sync();
            if let Some(u) = next.cover_url(200) {
                self.request_cover(u);
            }
            if let Ok((req, _, _)) = self.resolve_track_request(&next, true).await {
                let still_next = {
                    let st = self.state.read();
                    let next_id = if st.queue_index + 1 < st.queue.len() {
                        st.queue.get(st.queue_index + 1).map(|t| t.id.as_str())
                    } else if !st.queue.is_empty() && st.repeat == RepeatMode::Playlist {
                        st.queue.first().map(|t| t.id.as_str())
                    } else {
                        None
                    };
                    next_id == Some(next.id.as_str())
                };
                if !still_next {
                    return;
                }
                {
                    let mut pre_id = self.preloaded_track_id.write();
                    if pre_id.is_some() && pre_id.as_deref() != Some(next.id.as_str()) {
                        return;
                    }
                    *pre_id = Some(next.id.clone());
                    *self.preloaded_track_meta.write() = Some(next.clone());
                    *self.next_track_req.write() = Some(req.clone());
                }
                self.spawn_dj_analyze(&req);
                self.audio.send(AudioCommand::PreloadNext(req));
                tokio::time::sleep(std::time::Duration::from_millis(120)).await;
            }
        }

        // If HTDemucs neural model is already loaded, the host has enough RAM, and there's >13s left
        // in Track A, pre-render a fast 1-chunk (~4.5s compute) 4-stem beatmatched transition!
        let snap = self.audio.snapshot();
        if is_neural_dj_allowed_on_host()
            && is_neural_model_ready()
            && snap.duration_secs.is_finite()
            && snap.position_secs.is_finite()
            && snap.duration_secs > 15.0
            && (snap.duration_secs - snap.position_secs) > 13.0
            && self.maybe_spawn_neural_dj_render(Some(snap.position_secs + 5.5))
        {
            self.emit(CoreNotification::Toast(
                "⚡ AI DJ: разделяю 4 стема, сведу через ~5 сек...".into(),
            ));
            return;
        }

        self.audio.send(AudioCommand::TriggerDjMixNow);
    }

    /// Analyze upcoming tracks with `stratum-dsp` (BPM + Camelot key) and reorder the queue into
    /// a harmonically smooth DJ set!
    pub async fn sort_queue_for_dj_mix(self: &Arc<Self>) {
        struct DjSortingGuard<'a>(&'a PlayerCore);
        impl Drop for DjSortingGuard<'_> {
            fn drop(&mut self) {
                self.0.state.write().dj_sorting = false;
            }
        }

        let (cur_track, upcoming, initial_queue_revision, initial_queue_index) = {
            let mut st = self.state.write();
            if st.dj_sorting {
                return;
            }
            let start = st.queue_index.saturating_add(1);
            if start.saturating_add(1) >= st.queue.len() {
                self.emit(CoreNotification::Toast(
                    "В очереди мало треков для DJ-сортировки".into(),
                ));
                return;
            }
            st.dj_sorting = true;
            let cur = st.current_track.clone();
            let batch: Vec<Track> = st.queue[start..].iter().take(12).cloned().collect();
            (cur, batch, st.queue_revision, st.queue_index)
        };
        let sorting_guard = DjSortingGuard(self);

        self.emit(CoreNotification::Toast(format!(
            "AI DJ: анализирую BPM и тональность {} треков...",
            upcoming.len()
        )));

        // Analyze current + up to 12 upcoming tracks (cached tracks skip instantly!)
        let mut to_analyze = Vec::new();
        if let Some(ref c) = cur_track {
            to_analyze.push(c.clone());
        }
        to_analyze.extend(upcoming.iter().cloned());

        for tr in to_analyze {
            if self.state.read().dj_analyses.contains_key(&tr.id) {
                continue;
            }
            if let Ok((req, _, _)) = self.resolve_track_request(&tr, false).await {
                let media = req.media;
                let dur_ms = req.duration_ms;
                if let Ok(Ok(analysis)) =
                    tokio::task::spawn_blocking(move || analyze_track_media(&media, dur_ms)).await
                {
                    {
                        let mut st = self.state.write();
                        insert_dj_analysis_bounded(&mut st, tr.id.clone(), analysis.clone());
                    }
                    self.audio.send(AudioCommand::UpdateTrackDjAnalysis {
                        track_id: tr.id,
                        analysis,
                    });
                }
            }
        }

        let (ordered_count, stale_queue) = {
            let mut st = self.state.write();
            if st.queue_revision != initial_queue_revision || st.queue_index != initial_queue_index
            {
                (0, true)
            } else {
                st.ensure_queue_item_ids_sync();
                let start = st.queue_index.saturating_add(1);
                let batch_len = st.queue.len().saturating_sub(start).min(12);
                if batch_len >= 2 {
                    let anchor = st
                        .current_track
                        .as_ref()
                        .and_then(|c| st.dj_analyses.get(&c.id))
                        .cloned();
                    let slice_analyses: Vec<Option<TrackDjAnalysis>> = st.queue
                        [start..start + batch_len]
                        .iter()
                        .map(|t| st.dj_analyses.get(&t.id).cloned())
                        .collect();
                    let order = plan_dj_mix_order(&slice_analyses, anchor.as_ref());
                    let old_slice: Vec<Track> = st.queue[start..start + batch_len].to_vec();
                    let old_ids: Vec<u64> = st.queue_item_ids[start..start + batch_len].to_vec();
                    for (dst, src_idx) in order.into_iter().enumerate() {
                        if let (Some(tr), Some(&qid)) =
                            (old_slice.get(src_idx), old_ids.get(src_idx))
                        {
                            st.queue[start + dst] = tr.clone();
                            st.queue_item_ids[start + dst] = qid;
                        }
                    }
                    st.queue_revision = st.queue_revision.wrapping_add(1);
                    (batch_len, false)
                } else {
                    (0, false)
                }
            }
        };
        drop(sorting_guard);

        if stale_queue {
            return;
        }

        self.publish_connect_queue_manifest();
        self.clear_preload_sync();
        self.broadcast_jam_state_if_host();
        self.maybe_preload_next().await;

        if ordered_count >= 2 {
            self.emit(CoreNotification::Toast(format!(
                "AI DJ: {ordered_count} треков выстроены по темпу и гармонии"
            )));
        }
    }

    /// Turn on AI DJ mode, launch a playlist, and automatically order the mix harmonically!
    pub async fn play_queue_dj_mix(self: &Arc<Self>, tracks: Vec<Track>, start_index: usize) {
        if tracks.is_empty() {
            return;
        }
        self.record_user_action();
        if self.playback_target().is_remote() {
            let ctx = self.active_playback_context.read().clone();
            self.send_remote_play_track_list(&tracks, start_index, false, false, true, ctx);
            return;
        }
        self.play_queue_dj_mix_local(tracks, start_index).await;
    }

    pub(crate) async fn play_queue_dj_mix_local(
        self: &Arc<Self>,
        tracks: Vec<Track>,
        start_index: usize,
    ) {
        if tracks.is_empty() {
            return;
        }
        let (style, set_mode, secs, beatmatch) = {
            let st = self.state.read();
            (st.dj_style, st.dj_set_mode, st.dj_transition_secs, st.dj_beatmatch)
        };
        // Preserve the user's saved DJ set_mode, style, duration, and beatmatch settings!
        self.set_dj_config_local(true, style, set_mode, secs, beatmatch)
            .await;
        self.play_queue_opts_local(tracks, start_index, false, false)
            .await;
        let me = self.clone();
        self.rt_handle.spawn(async move {
            me.sort_queue_for_dj_mix().await;
        });
    }

}

#[cfg(test)]
mod tests {
    use super::compute_dj_norm_gain;

    #[test]
    fn dj_norm_gain_normalizes_youtube_tracks_without_true_peak() {
        assert!((compute_dj_norm_gain(false, Some(-18.0), None) - 1.0).abs() < 1e-6);
        assert!((compute_dj_norm_gain(true, None, None) - 1.0).abs() < 1e-6);
        // -20 LUFS with None peak should boost towards -14 LUFS (+6 dB -> ~1.995x)
        let boost = compute_dj_norm_gain(true, Some(-20.0), None);
        assert!(boost > 1.9 && boost < 2.1, "expected ~2.0x boost, got {boost}");
        // -8 LUFS with Some(0.0) peak attenuates towards -14 LUFS (-6 dB -> ~0.501x)
        let cut = compute_dj_norm_gain(true, Some(-8.0), Some(0.0));
        assert!(cut > 0.45 && cut < 0.55, "expected ~0.5x cut, got {cut}");
    }
}
