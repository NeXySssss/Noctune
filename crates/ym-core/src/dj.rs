use crate::{ActiveNeuralWorker, CoreNotification, PlayerCore};
use anyhow::Result;
use parking_lot::Mutex;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use uuid::Uuid;
use ym_api::Track;
use ym_audio::{
    analyze_track_media, is_neural_dj_allowed_on_host, is_neural_model_ready, plan_dj_mix_order,
    r128_gain, read_transition_file, system_memory_mib, trim_process_heap, AudioCommand, DjConfig,
    DjSetMode, DjTransitionStyle, NeuralWorkerJob, PlayTrackRequest, TrackDjAnalysis,
};
use ym_cache::RepeatMode;

impl PlayerCore {
    /// Immediately terminate any running `--neural-dj-worker` subprocess and invalidate its
    /// generation token so at most ONE worker can ever exist and zero orphan processes survive
    /// track skips, queue edits, DJ toggles, or app exit.
    pub fn kill_neural_worker(&self) {
        let active = {
            let mut guard = self.neural_worker.lock();
            self.neural_worker_gen.fetch_add(1, Ordering::AcqRel);
            guard.take()
        };
        *self.neural_inflight.write() = None;
        if let Some(mut active) = active {
            // Closing stdin triggers the worker's parent-death watchdog immediately.
            drop(active.stdin.take());
            let mut child_guard = active.child.lock();
            if let Some(child) = child_guard.as_mut() {
                let _ = child.kill();
                let _ = child.try_wait();
            }
        }
    }

    fn begin_neural_worker(&self, pair: (String, String)) -> u64 {
        let prev = {
            let mut guard = self.neural_worker.lock();
            let next_gen = self.neural_worker_gen.fetch_add(1, Ordering::AcqRel) + 1;
            *self.neural_inflight.write() = Some(pair);
            (next_gen, guard.take())
        };
        if let Some(mut active) = prev.1 {
            drop(active.stdin.take());
            let mut child_guard = active.child.lock();
            if let Some(child) = child_guard.as_mut() {
                let _ = child.kill();
                let _ = child.try_wait();
            }
        }
        prev.0
    }
    pub(super) fn spawn_dj_analyze(self: &Arc<Self>, req: &PlayTrackRequest) {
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
                    // Keep DJ analysis cache bounded so RAM stays lean
                    if st.dj_analyses.len() >= 64 {
                        st.dj_analyses.clear();
                    }
                    st.dj_analyses.insert(tid_inner.clone(), analysis.clone());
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
    pub(super) fn maybe_spawn_neural_dj_render(self: &Arc<Self>, forced_trigger_secs: Option<f64>) {
        let (enabled, is_playing, style, set_mode, transition_secs, beatmatch, norm_enabled) = {
            let st = self.state.read();
            (
                st.dj_enabled,
                st.is_playing,
                st.dj_style,
                st.dj_set_mode,
                st.dj_transition_secs,
                st.dj_beatmatch,
                st.settings.normalization,
            )
        };
        if !enabled && forced_trigger_secs.is_none() {
            return;
        }
        // Do not spin up background AI rendering while paused/idle (e.g. restored session on launch).
        if !is_playing && forced_trigger_secs.is_none() {
            return;
        }

        if !is_neural_dj_allowed_on_host() {
            if let Some(mib) = system_memory_mib() {
                let gb = (mib as f64 / 1024.0).round() as u64;
                self.state.write().dj_neural_status =
                    format!("✓ DSP-режим ({gb} ГБ ОЗУ — экономия памяти)");
            } else {
                self.state.write().dj_neural_status = "✓ DSP-режим".into();
            }
            return;
        }

        let Some(req_a) = self.active_track_req.read().clone() else {
            return;
        };
        let Some(req_b) = self.next_track_req.read().clone() else {
            return;
        };
        if req_a.track_id == req_b.track_id {
            return;
        }

        let pair = (req_a.track_id.clone(), req_b.track_id.clone());

        if forced_trigger_secs.is_none() {
            // Wait if BPM analysis for A or B is currently running (it will re-trigger us in ~120ms!)
            {
                let inf = self.dj_inflight.read();
                if inf.contains(&req_a.track_id) || inf.contains(&req_b.track_id) {
                    return;
                }
            }
            if self.neural_ready_pair.read().as_ref() == Some(&pair) {
                return;
            }
            if self.neural_inflight.read().as_ref() == Some(&pair) {
                return;
            }
        }

        // Kill any previous worker atomically before starting the single new worker!
        let my_gen = self.begin_neural_worker(pair.clone());
        if forced_trigger_secs.is_some() {
            *self.neural_ready_pair.write() = None;
        }

        let analysis_a = self.state.read().dj_analyses.get(&req_a.track_id).cloned();
        let analysis_b = self.state.read().dj_analyses.get(&req_b.track_id).cloned();
        let gain_a = if norm_enabled {
            match (req_a.r128_lufs, req_a.r128_peak) {
                (Some(i), Some(tp)) => r128_gain(i, tp),
                _ => 1.0,
            }
        } else {
            1.0
        };
        let gain_b = if norm_enabled {
            match (req_b.r128_lufs, req_b.r128_peak) {
                (Some(i), Some(tp)) => r128_gain(i, tp),
                _ => 1.0,
            }
        } else {
            1.0
        };

        let me = self.clone();
        self.rt_handle.spawn(async move {
            let pair_for_task = pair.clone();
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
                set_mode,
                style,
                transition_secs,
                beatmatch,
                forced_trigger_secs,
            };

            let me_worker = me.clone();
            let res = tokio::task::spawn_blocking(move || -> anyhow::Result<Option<ym_audio::PreRenderedTransition>> {
                use std::io::BufRead;
                struct TempFileGuard(std::path::PathBuf);
                impl Drop for TempFileGuard {
                    fn drop(&mut self) {
                        let _ = std::fs::remove_file(&self.0);
                    }
                }
                if me_worker.neural_worker_gen.load(Ordering::Acquire) != my_gen {
                    return Ok(None);
                }

                let exe = std::env::current_exe()?;
                let uid = Uuid::new_v4();
                let tmp = std::env::temp_dir();
                let job_path = tmp.join(format!("ym-dj-job-{uid}.json"));
                let out_path = tmp.join(format!("ym-dj-out-{uid}.bin"));
                let _job_guard = TempFileGuard(job_path.clone());
                let _out_guard = TempFileGuard(out_path.clone());
                std::fs::write(&job_path, serde_json::to_vec(&job)?)?;

                let mut cmd = std::process::Command::new(&exe);
                cmd.arg("--neural-dj-worker")
                    .arg(&job_path)
                    .arg(&out_path)
                    .env("NOCTUNE_WATCH_PARENT_STDIN", "1")
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::piped());
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
                }

                let mut child = cmd.spawn()?;
                let stdin = child.stdin.take();
                let stderr = child.stderr.take();
                let child_slot = Arc::new(Mutex::new(Some(child)));

                // Register worker under lock while verifying generation (zero TOCTOU race!)
                let superseded = {
                    let mut guard = me_worker.neural_worker.lock();
                    if me_worker.neural_worker_gen.load(Ordering::Acquire) != my_gen {
                        true
                    } else {
                        *guard = Some(ActiveNeuralWorker {
                            generation: my_gen,
                            stdin,
                            child: Arc::clone(&child_slot),
                        });
                        false
                    }
                };
                if superseded {
                    if let Some(mut c) = child_slot.lock().take() {
                        let _ = c.kill();
                        let _ = c.wait();
                    }
                    return Ok(None);
                }

                if let Some(stderr) = stderr {
                    let reader = std::io::BufReader::new(stderr);
                    for line in reader.lines().map_while(Result::ok) {
                        if me_worker.neural_worker_gen.load(Ordering::Acquire) != my_gen {
                            break;
                        }
                        if let Some(msg) = line.strip_prefix("STATUS:") {
                            me_worker.state.write().dj_neural_status = msg.to_string();
                        }
                    }
                }

                // Clear active registration if still ours (closes stdin pipe cleanly).
                {
                    let mut guard = me_worker.neural_worker.lock();
                    if guard.as_ref().is_some_and(|w| w.generation == my_gen) {
                        guard.take();
                    }
                }

                // Always reap the subprocess so zero POSIX zombies can accumulate.
                let status = if let Some(mut c) = child_slot.lock().take() {
                    c.wait()?
                } else {
                    return Ok(None);
                };

                if me_worker.neural_worker_gen.load(Ordering::Acquire) != my_gen {
                    return Ok(None);
                }
                if !status.success() {
                    anyhow::bail!("AI worker exited with {status}");
                }
                let tr = read_transition_file(&out_path)?;
                Ok(Some(tr))
            })
            .await;

            // Clear inflight marker if it's still ours
            {
                let mut inf = me.neural_inflight.write();
                if inf.as_ref() == Some(&pair_for_task)
                    && me.neural_worker_gen.load(Ordering::Acquire) == my_gen
                {
                    *inf = None;
                }
            }

            match res {
                Ok(Ok(Some(transition))) => {
                    // Verify active + next haven't changed while HTDemucs was rendering!
                    let still_current = me.neural_worker_gen.load(Ordering::Acquire) == my_gen
                        && me
                            .active_track_req
                            .read()
                            .as_ref()
                            .map(|r| r.track_id == pair_for_task.0)
                            .unwrap_or(false)
                        && me
                            .next_track_req
                            .read()
                            .as_ref()
                            .map(|r| r.track_id == pair_for_task.1)
                            .unwrap_or(false);
                    if still_current {
                        *me.neural_ready_pair.write() = Some(pair_for_task);
                        me.audio
                            .send(AudioCommand::SetPreRenderedTransition(transition));
                    }
                }
                Ok(Ok(None)) => {
                    // Cleanly cancelled/superseded by a track switch, queue change, or DJ disable.
                }
                Ok(Err(e)) => {
                    if me.neural_worker_gen.load(Ordering::Acquire) == my_gen {
                        tracing::warn!(
                            "Neural 4-stem DJ render skipped (using clean DSP fallback): {e:#}"
                        );
                        me.state.write().dj_neural_status = format!("DSP-резерв ({e})");
                    }
                }
                Err(e) => {
                    tracing::warn!("Neural DJ task join error: {e}");
                }
            }
        });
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
        let secs = transition_secs.clamp(4.0, 16.0);
        let cfg = DjConfig {
            enabled,
            style,
            set_mode,
            transition_secs: secs,
            beatmatch,
        };
        {
            let mut st = self.state.write();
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
            let _ = st.settings.save();
        }
        self.audio.send(AudioCommand::SetDjConfig(cfg));
        *self.neural_ready_pair.write() = None;
        self.kill_neural_worker();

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
                    && let Ok((req, _, _)) = self.resolve_track_request(&tr, true).await {
                        *self.active_track_req.write() = Some(req.clone());
                        self.spawn_dj_analyze(&req);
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
                && let Ok((req, _, _)) = self.resolve_track_request(cur, true).await {
                    *self.active_track_req.write() = Some(req.clone());
                    self.spawn_dj_analyze(&req);
                }
        }

        // Ensure Deck B is loaded before firing!
        if self.preloaded_track_id.read().as_deref() != Some(next.id.as_str()) {
            *self.preloaded_track_id.write() = Some(next.id.clone());
            *self.preloaded_track_meta.write() = Some(next.clone());
            if let Some(u) = next.cover_url(200) {
                self.request_cover(u);
            }
            if let Ok((req, _, _)) = self.resolve_track_request(&next, true).await {
                *self.next_track_req.write() = Some(req.clone());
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
            && snap.duration_secs > 15.0
            && (snap.duration_secs - snap.position_secs) > 13.0
        {
            self.emit(CoreNotification::Toast(
                "⚡ AI DJ: разделяю 4 стема, сведу через ~5 сек...".into(),
            ));
            self.maybe_spawn_neural_dj_render(Some(snap.position_secs + 5.5));
            return;
        }

        self.audio.send(AudioCommand::TriggerDjMixNow);
    }

    /// Analyze upcoming tracks with `stratum-dsp` (BPM + Camelot key) and reorder the queue into
    /// a harmonically smooth DJ set!
    pub async fn sort_queue_for_dj_mix(self: &Arc<Self>) {
        let (cur_track, upcoming) = {
            let mut st = self.state.write();
            if st.dj_sorting {
                return;
            }
            let start = st.queue_index + 1;
            if start + 1 >= st.queue.len() {
                self.emit(CoreNotification::Toast(
                    "В очереди мало треков для DJ-сортировки".into(),
                ));
                return;
            }
            st.dj_sorting = true;
            let cur = st.current_track.clone();
            let batch: Vec<Track> = st.queue[start..].iter().take(12).cloned().collect();
            (cur, batch)
        };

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
                        if st.dj_analyses.len() >= 96 {
                            let cur_id = st.current_track.as_ref().map(|c| c.id.clone());
                            let keep_ids: std::collections::HashSet<String> = st
                                .queue
                                .iter()
                                .skip(st.queue_index)
                                .take(24)
                                .map(|q| q.id.clone())
                                .collect();
                            st.dj_analyses.retain(|id, _| {
                                cur_id.as_deref() == Some(id.as_str()) || keep_ids.contains(id)
                            });
                            if st.dj_analyses.len() >= 96 {
                                st.dj_analyses.clear();
                            }
                        }
                        st.dj_analyses.insert(tr.id.clone(), analysis.clone());
                    }
                    self.audio.send(AudioCommand::UpdateTrackDjAnalysis {
                        track_id: tr.id,
                        analysis,
                    });
                }
            }
        }

        let ordered_count = {
            let mut st = self.state.write();
            st.dj_sorting = false;
            let start = st.queue_index + 1;
            let batch_len = st.queue.len().saturating_sub(start).min(12);
            if batch_len >= 2 {
                let anchor = st
                    .current_track
                    .as_ref()
                    .and_then(|c| st.dj_analyses.get(&c.id))
                    .cloned();
                let slice_analyses: Vec<Option<TrackDjAnalysis>> = st.queue[start..start + batch_len]
                    .iter()
                    .map(|t| st.dj_analyses.get(&t.id).cloned())
                    .collect();
                let order = plan_dj_mix_order(&slice_analyses, anchor.as_ref());
                let old_slice: Vec<Track> = st.queue[start..start + batch_len].to_vec();
                for (dst, src_idx) in order.into_iter().enumerate() {
                    st.queue[start + dst] = old_slice[src_idx].clone();
                }
                st.queue_revision = st.queue_revision.wrapping_add(1);
                batch_len
            } else {
                0
            }
        };

        self.clear_preload_sync();
        self.broadcast_jam_state_if_host();
        self.maybe_preload_next().await;

        if ordered_count >= 2 {
            self.emit(CoreNotification::Toast(format!(
                "AI DJ: {ordered_count} треков выстроены по BPM и Camelot-тональности"
            )));
        }
    }

    /// Turn on AI DJ mode, launch a playlist, and automatically order the mix harmonically!
    pub async fn play_queue_dj_mix(self: &Arc<Self>, tracks: Vec<Track>, start_index: usize) {
        if tracks.is_empty() {
            return;
        }
        let (style, set_mode, secs, beatmatch) = {
            let st = self.state.read();
            (st.dj_style, st.dj_set_mode, st.dj_transition_secs, st.dj_beatmatch)
        };
        // Preserve the user's saved DJ set_mode, style, duration, and beatmatch settings!
        self.set_dj_config(true, style, set_mode, secs, beatmatch)
            .await;
        self.play_queue(tracks, start_index, false).await;
        let me = self.clone();
        self.rt_handle.spawn(async move {
            me.sort_queue_for_dj_mix().await;
        });
    }

}
