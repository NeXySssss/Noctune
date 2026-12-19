use crate::{CoreNotification, PlayerCore, RotorState};
use chrono::Utc;
use std::sync::Arc;
use noctune_api::{
    Artist, RotorFeedbackEvent, RotorFeedbackPayload, RotorPriorSession, RotorSequenceItem,
    RotorSessionNewOptions, RotorSessionResponse, Track,
};
use noctune_audio::{AudioCommand, PlayTrackRequest, TrackDjAnalysis, TrackMediaInput};
use noctune_cache::WavePreset;

/// Maps a 4×4 Mood (`1..=4`, sad→fun) × Energy (`1..=4`, calm→active) XY cell to:
/// 1. Yandex `POST /rotor/station/{id}/settings2` `moodEnergy` enum (`"active" | "fun" | "calm" | "sad" | "all"`).
/// 2. Live `POST /rotor/session/new` `settingMoodEnergy:*` seeds (0, 1, or 2 seeds — Yandex accepts
///    corner pairs like `settingMoodEnergy:active` + `settingMoodEnergy:fun` -> `"Бодрое · Весёлое"`).
pub fn mood_energy_grid_to_seeds(mood: u8, energy: u8) -> (&'static str, Vec<&'static str>) {
    let m = mood.clamp(1, 4);
    let e = energy.clamp(1, 4);
    let mut seeds = Vec::with_capacity(2);
    match e {
        4 => seeds.push("settingMoodEnergy:active"),
        1 => seeds.push("settingMoodEnergy:calm"),
        _ => {}
    }
    match m {
        4 => seeds.push("settingMoodEnergy:fun"),
        1 => seeds.push("settingMoodEnergy:sad"),
        _ => {}
    }
    let primary = match (e, m) {
        (4, _) => "active",
        (1, _) => "calm",
        (_, 4) => "fun",
        (_, 1) => "sad",
        _ => "all",
    };
    (primary, seeds)
}

/// Maps a Yandex `settings2.moodEnergy` value back to a representative cell on the 4×4 XY pad.
pub fn mood_energy_to_grid(mood_energy: &str) -> (u8, u8) {
    match mood_energy {
        "active" => (3, 4),
        "fun" => (4, 3),
        "calm" => (2, 1),
        "sad" => (1, 2),
        _ => (2, 2),
    }
}

/// Human-readable Russian summary of the selected 4×4 Mood × Energy XY cell.
pub fn mood_energy_label(mood: u8, energy: u8) -> &'static str {
    match (mood.clamp(1, 4), energy.clamp(1, 4)) {
        (4, 4) => "Бодрое · Весёлое",
        (1, 4) => "Бодрое · Грустное",
        (_, 4) => "Бодрое",
        (4, 1) => "Спокойное · Весёлое",
        (1, 1) => "Спокойное · Грустное",
        (_, 1) => "Спокойное",
        (4, _) => "Весёлое",
        (1, _) => "Грустное",
        _ => "Баланс · Любое",
    }
}

impl PlayerCore {
    fn build_wave_options(
        &self,
        seeds: Vec<String>,
        track_to_start_from: Option<String>,
        queue: Vec<String>,
        sessions: Vec<RotorPriorSession>,
        incognito_override: Option<bool>,
        ai_reduced_override: Option<bool>,
    ) -> RotorSessionNewOptions {
        let st = self.state.read();
        RotorSessionNewOptions {
            seeds,
            incognito: incognito_override.unwrap_or(st.settings.wave_incognito),
            allow_explicit: st.settings.wave_allow_explicit,
            child: st.settings.wave_child_safe,
            ai_content_reduced: ai_reduced_override.unwrap_or(st.settings.wave_ai_reduced),
            track_to_start_from,
            queue,
            sessions,
        }
    }

    /// Ingest Yandex's server-computed `trackParameters` (`bpm`, `energy`, `hue`, `mixFade`)
    /// into state & pre-seed AI DJ cue points so Wave tracks mix with zero guesswork.
    fn ingest_rotor_track_params(&self, sequence: &[RotorSequenceItem]) {
        let mut st = self.state.write();
        let params_cap = if cfg!(any(target_os = "android", target_os = "ios")) { 64 } else { 256 };
        if st.wave_track_params.len() > params_cap {
            st.wave_track_params.clear();
        }
        for item in sequence {
            let Some(ref params) = item.track_parameters else {
                continue;
            };
            st.wave_track_params
                .insert(item.track.id.clone(), params.clone());

            // Seed AI DJ analysis with Yandex's official BPM / energy / mixFade windows
            // if local stratum-dsp hasn't analyzed this track yet.
            if !st.dj_analyses.contains_key(&item.track.id) {
                let dur = item.track.duration_secs();
                if let Some(bpm) = params.bpm.filter(|&b| (55.0..=210.0).contains(&b)) {
                    let (intro_cue, drop_cue, outro_cue) = if let Some(ref mf) = params.mix_fade {
                        let in_s = mf.in_start.clamp(0.0, (dur * 0.4).max(0.0));
                        let in_e = mf.in_stop.clamp(in_s, (dur * 0.45).max(in_s));
                        let out_s = if mf.out_start > 15.0 && mf.out_start < dur {
                            mf.out_start
                        } else {
                            (dur - 12.0).max(0.0)
                        };
                        (in_s, in_e, out_s)
                    } else {
                        (0.0, 0.0, (dur - 10.0).max(0.0))
                    };
                    let mid = (dur * 0.48)
                        .clamp(42.0, 72.0)
                        .min((dur - 12.0).max(16.0));
                    crate::dj::insert_dj_analysis_bounded(
                        &mut st,
                        item.track.id.clone(),
                        TrackDjAnalysis {
                            bpm,
                            camelot: String::new(),
                            key_name: String::new(),
                            intro_cue_secs: intro_cue,
                            drop_cue_secs: drop_cue,
                            mid_exit_secs: mid,
                            outro_cue_secs: outro_cue,
                            beat_offset_secs: intro_cue % (60.0 / bpm as f64),
                            energy: params.energy.unwrap_or(0.6).clamp(0.05, 1.0),
                        },
                    );
                }
            }
        }
    }

    async fn activate_rotor_response(
        self: &Arc<Self>,
        resp: RotorSessionResponse,
        seeds: Vec<String>,
        fallback_title: String,
        incognito: bool,
        ai_reduced: bool,
        prior_feedbacks: Vec<RotorFeedbackPayload>,
    ) {
        self.ingest_rotor_track_params(&resp.sequence);
        let tracks: Vec<Track> = resp.sequence.into_iter().map(|s| s.track).collect();
        if tracks.is_empty() {
            self.emit(CoreNotification::Toast("Волна не вернула треки".into()));
            return;
        }
        let wave_name = resp
            .wave
            .as_ref()
            .map(|w| w.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or(fallback_title);
        let sid = resp.radio_session_id.clone();
        let bid = resp.batch_id.clone();

        let started_event = RotorFeedbackPayload {
            event: RotorFeedbackEvent {
                event_type: "radioStarted".into(),
                timestamp: Utc::now().to_rfc3339(),
                track_id: None,
                total_played_seconds: None,
            },
            batch_id: bid.clone(),
        };
        let mut hist = prior_feedbacks;
        if hist.len() > 38 {
            let drain = hist.len() - 38;
            hist.drain(0..drain);
        }
        hist.push(started_event.clone());
        let hist_len = hist.len();

        *self.rotor.write() = Some(RotorState {
            session_id: sid.clone(),
            batch_id: bid.clone(),
            seeds: seeds.clone(),
            refilling: false,
            pending_feedbacks: Vec::new(),
            history_feedbacks: hist,
        });
        {
            let mut st = self.state.write();
            st.wave_active = true;
            st.wave_generative_active = false;
            st.wave_title = wave_name;
            st.wave_seeds = seeds;
            st.wave_session_id = Some(sid.clone());
            st.wave_feedback_count = hist_len;
            st.wave_incognito = incognito;
            st.wave_ai_reduced = ai_reduced;
            st.shuffle = false;
            st.smart_shuffle = false;
        }
        if let Some(cli) = self.client()
            && !incognito
        {
            self.rt_handle.spawn(async move {
                let _ = cli
                    .rotor_session_feedbacks_batch(&sid, std::slice::from_ref(&started_event))
                    .await;
            });
        }

        self.play_queue(tracks, 0, true).await;
        self.broadcast_jam_state_if_host();
    }

    /// Start Rotor v2 ("My Vibe" or Vibe by arbitrary multi-seed combinations).
    pub async fn start_wave(self: &Arc<Self>, seeds: Vec<String>, title: String) {
        let Some(cli) = self.client() else {
            self.emit(CoreNotification::Toast("Сначала войди в аккаунт".into()));
            return;
        };
        let opts = self.build_wave_options(seeds.clone(), None, Vec::new(), Vec::new(), None, None);
        let incog = opts.incognito;
        let ai_red = opts.ai_content_reduced;
        match cli.rotor_session_new_full(&opts).await {
            Ok(resp) => {
                self.activate_rotor_response(resp, seeds, title, incog, ai_red, Vec::new())
                    .await;
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!("Ошибка запуска Волны: {e}")));
            }
        }
    }

    /// Launch a saved WavePreset, cloning its warmed-up session or replaying its captured
    /// feedback history when available!
    pub async fn start_wave_preset(self: &Arc<Self>, preset: WavePreset) {
        let Some(cli) = self.client() else {
            self.emit(CoreNotification::Toast("Сначала войди в аккаунт".into()));
            return;
        };
        let allow_explicit = self.state.read().settings.wave_allow_explicit;
        // 1. Try cloning the warmed-up Rotor session directly if we captured one
        if let Some(ref saved_sid) = preset.session_id {
            match cli
                .rotor_session_clone(
                    saved_sid,
                    &[],
                    &preset.saved_feedbacks,
                    preset.incognito,
                    allow_explicit,
                    preset.ai_content_reduced,
                )
                .await
            {
                Ok(resp) if !resp.sequence.is_empty() => {
                    self.emit(CoreNotification::Toast(format!(
                        "Восстановлен разогретый вайб «{}»",
                        preset.name
                    )));
                    self.activate_rotor_response(
                        resp,
                        preset.seeds,
                        preset.name,
                        preset.incognito,
                        preset.ai_content_reduced,
                        preset.saved_feedbacks,
                    )
                    .await;
                    return;
                }
                Err(e) => {
                    tracing::debug!("Saved session clone expired, falling back to prior sessions: {e:#}");
                }
                _ => {}
            }
        }

        // 2. Fallback: start new session passing prior session + saved feedbacks so Rotor warms up fast
        let prior = preset.session_id.clone().map(|sid| RotorPriorSession {
            session_id: sid,
            seeds: preset.seeds.clone(),
            feedbacks: preset.saved_feedbacks.clone(),
        });
        let opts = self.build_wave_options(
            preset.seeds.clone(),
            None,
            Vec::new(),
            prior.into_iter().collect(),
            Some(preset.incognito),
            Some(preset.ai_content_reduced),
        );
        match cli.rotor_session_new_full(&opts).await {
            Ok(resp) => {
                self.activate_rotor_response(
                    resp,
                    preset.seeds,
                    preset.name,
                    opts.incognito,
                    opts.ai_content_reduced,
                    preset.saved_feedbacks,
                )
                .await;
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!("Ошибка запуска пресета: {e}")));
            }
        }
    }

    /// Seamlessly continue playback with a Wave anchored on the currently playing track
    /// (`trackToStartFrom`) WITHOUT interrupting the playing audio!
    pub async fn continue_wave_from_current_track(self: &Arc<Self>) {
        let Some(cli) = self.client() else {
            self.emit(CoreNotification::Toast("Сначала войди в аккаунт".into()));
            return;
        };
        let (cur_track, recent_ids) = {
            let st = self.state.read();
            let cur = st.current_track.clone();
            let ids: Vec<String> = st
                .queue
                .iter()
                .rev()
                .take(12)
                .filter(|t| !t.id.starts_with("generative:"))
                .map(|t| t.id.clone())
                .collect();
            (cur, ids)
        };
        let Some(cur) = cur_track else {
            self.emit(CoreNotification::Toast("Сначала включи трек".into()));
            return;
        };
        if cur.id.starts_with("generative:") {
            self.emit(CoreNotification::Toast("Для нейромузыки нельзя запустить волну по треку".into()));
            return;
        }
        let seeds = vec![format!("track:{}", cur.id)];
        let opts = self.build_wave_options(
            seeds.clone(),
            Some(cur.id.clone()),
            recent_ids,
            Vec::new(),
            None,
            None,
        );
        let incog = opts.incognito;
        let ai_red = opts.ai_content_reduced;
        match cli.rotor_session_new_full(&opts).await {
            Ok(resp) => {
                self.ingest_rotor_track_params(&resp.sequence);
                let mut next_tracks: Vec<Track> = resp
                    .sequence
                    .into_iter()
                    .map(|s| s.track)
                    .filter(|t| t.id != cur.id)
                    .collect();
                if next_tracks.is_empty() {
                    self.emit(CoreNotification::Toast("Волна не вернула продолжение".into()));
                    return;
                }
                let wave_name = resp
                    .wave
                    .as_ref()
                    .map(|w| w.name.clone())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| format!("Волна по «{}»", cur.title));
                let sid = resp.radio_session_id.clone();
                let bid = resp.batch_id.clone();
                let started_ev = RotorFeedbackPayload {
                    event: RotorFeedbackEvent {
                        event_type: "radioStarted".into(),
                        timestamp: Utc::now().to_rfc3339(),
                        track_id: Some(cur.id.clone()),
                        total_played_seconds: None,
                    },
                    batch_id: bid.clone(),
                };
                *self.rotor.write() = Some(RotorState {
                    session_id: sid.clone(),
                    batch_id: bid.clone(),
                    seeds: seeds.clone(),
                    refilling: false,
                    pending_feedbacks: Vec::new(),
                    history_feedbacks: vec![started_ev.clone()],
                });
                {
                    let mut st = self.state.write();
                    // Keep current track playing seamlessly; replace only upcoming queue after it!
                    let keep_len = (st.queue_index + 1).min(st.queue.len());
                    st.queue.truncate(keep_len);
                    st.queue.append(&mut next_tracks);
                    st.queue_revision = st.queue_revision.wrapping_add(1);
                    st.wave_active = true;
                    st.wave_generative_active = false;
                    st.wave_title = wave_name.clone();
                    st.wave_seeds = seeds;
                    st.wave_session_id = Some(sid.clone());
                    st.wave_feedback_count = 1;
                    st.wave_incognito = incog;
                    st.wave_ai_reduced = ai_red;
                }
                self.clear_preload_sync();
                self.broadcast_jam_state_if_host();
                self.maybe_preload_next().await;
                self.rt_handle.spawn(async move {
                    let _ = cli
                        .rotor_session_feedbacks_batch(&sid, std::slice::from_ref(&started_ev))
                        .await;
                });
                self.emit(CoreNotification::Toast(format!(
                    "Бесшовное продолжение: {wave_name}"
                )));
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!(
                    "Ошибка продолжения волной: {e}"
                )));
            }
        }
    }

    /// Fork / clone the currently active warmed-up Rotor session (`POST /rotor/session/{id}/clone`)
    /// preserving accumulated feedbacks while refreshing the upcoming track batch!
    pub async fn clone_current_wave(self: &Arc<Self>) {
        let Some(cli) = self.client() else { return };
        let snap = {
            let rg = self.rotor.read();
            rg.as_ref().map(|r| {
                (
                    r.session_id.clone(),
                    r.seeds.clone(),
                    r.history_feedbacks.clone(),
                )
            })
        };
        let Some((sid, seeds, hist)) = snap else {
            self.emit(CoreNotification::Toast("Сначала включи Волну".into()));
            return;
        };
        let (queue_ids, incog, allow_exp, ai_red, title) = {
            let st = self.state.read();
            let ids: Vec<String> = st.queue.iter().rev().take(15).map(|t| t.id.clone()).collect();
            (
                ids,
                st.settings.wave_incognito,
                st.settings.wave_allow_explicit,
                st.settings.wave_ai_reduced,
                st.wave_title.clone(),
            )
        };
        match cli
            .rotor_session_clone(&sid, &queue_ids, &hist, incog, allow_exp, ai_red)
            .await
        {
            Ok(resp) => {
                self.ingest_rotor_track_params(&resp.sequence);
                let mut fresh: Vec<Track> = resp.sequence.into_iter().map(|s| s.track).collect();
                if fresh.is_empty() {
                    self.emit(CoreNotification::Toast("Клон сессии не вернул треки".into()));
                    return;
                }
                let new_sid = resp.radio_session_id.clone();
                let new_bid = resp.batch_id.clone();
                let hist_len = hist.len();
                *self.rotor.write() = Some(RotorState {
                    session_id: new_sid.clone(),
                    batch_id: new_bid,
                    seeds: seeds.clone(),
                    refilling: false,
                    pending_feedbacks: Vec::new(),
                    history_feedbacks: hist,
                });
                {
                    let mut st = self.state.write();
                    let keep_len = (st.queue_index + 1).min(st.queue.len());
                    st.queue.truncate(keep_len);
                    st.queue.append(&mut fresh);
                    st.wave_session_id = Some(new_sid);
                    st.wave_feedback_count = hist_len;
                    st.wave_incognito = incog;
                    st.wave_ai_reduced = ai_red;
                }
                self.clear_preload_sync();
                self.broadcast_jam_state_if_host();
                self.maybe_preload_next().await;
                self.emit(CoreNotification::Toast(format!(
                    "Разогретая сессия «{title}» клонирована — очередь обновлена!"
                )));
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!("Ошибка клонирования: {e}")));
            }
        }
    }

    /// Snapshot live Rotor session ID + accumulated feedbacks so saving a preset remembers
    /// the exact warmed-up taste state.
    pub fn snapshot_active_wave_for_preset(
        &self,
    ) -> (Option<String>, Vec<RotorFeedbackPayload>, bool, bool) {
        let (incog, ai_red) = {
            let st = self.state.read();
            (st.settings.wave_incognito, st.settings.wave_ai_reduced)
        };
        if let Some(ref r) = *self.rotor.read() {
            (
                Some(r.session_id.clone()),
                r.history_feedbacks.clone(),
                incog,
                ai_red,
            )
        } else {
            (None, Vec::new(), incog, ai_red)
        }
    }

    pub(super) async fn maybe_refill_rotor(self: &Arc<Self>) {
        let should_refill = {
            let st = self.state.read();
            let remaining = st.queue.len().saturating_sub(st.queue_index + 1);
            st.wave_active && !st.wave_generative_active && remaining <= 2
        };
        if !should_refill {
            return;
        }
        let (sid, queue_ids, pending_fbs, ai_red) = {
            let mut rg = self.rotor.write();
            let Some(ref mut r) = *rg else { return };
            if r.refilling {
                return;
            }
            r.refilling = true;
            let st = self.state.read();
            let ids: Vec<String> = st
                .queue
                .iter()
                .rev()
                .take(12)
                .filter(|t| !t.id.starts_with("generative:"))
                .map(|t| t.id.clone())
                .collect();
            let pending = std::mem::take(&mut r.pending_feedbacks);
            (r.session_id.clone(), ids, pending, st.settings.wave_ai_reduced)
        };
        let Some(cli) = self.client() else { return };
        let me = self.clone();
        self.rt_handle.spawn(async move {
            match cli
                .rotor_session_tracks_full(&sid, &queue_ids, &pending_fbs, ai_red)
                .await
            {
                Ok(resp) => {
                    me.ingest_rotor_track_params(&resp.sequence);
                    {
                        let mut st = me.state.write();
                        for item in resp.sequence {
                            st.queue.push(item.track);
                        }
                        st.queue_revision = st.queue_revision.wrapping_add(1);
                    }
                    if let Some(ref mut r) = *me.rotor.write() {
                        if let Some(bid) = resp.batch_id {
                            r.batch_id = Some(bid);
                        }
                        r.refilling = false;
                    }
                    me.broadcast_jam_state_if_host();
                }
                Err(e) => {
                    tracing::warn!("Rotor refill error: {e:#}");
                    if let Some(ref mut r) = *me.rotor.write() {
                        // Put unsent feedbacks back so next refill retries them
                        if !pending_fbs.is_empty() {
                            let mut combined = pending_fbs;
                            combined.append(&mut r.pending_feedbacks);
                            r.pending_feedbacks = combined;
                        }
                        r.refilling = false;
                    }
                }
            }
        });
    }

    pub(super) fn send_rotor_feedback(
        &self,
        event_type: &str,
        track_id: &str,
        played_secs: Option<f64>,
    ) {
        if track_id.starts_with("generative:") {
            return;
        }
        {
            let st = self.state.read();
            if st.wave_incognito || st.settings.wave_incognito {
                return;
            }
        }
        let Some(cli) = self.client() else { return };
        let (sid, payload, hist_len) = {
            let mut rg = self.rotor.write();
            let Some(ref mut r) = *rg else { return };
            let payload = RotorFeedbackPayload {
                event: RotorFeedbackEvent {
                    event_type: event_type.to_string(),
                    timestamp: Utc::now().to_rfc3339(),
                    track_id: Some(track_id.to_string()),
                    total_played_seconds: played_secs,
                },
                batch_id: r.batch_id.clone(),
            };
            r.pending_feedbacks.push(payload.clone());
            if r.pending_feedbacks.len() > 25 {
                let drop_n = r.pending_feedbacks.len() - 25;
                r.pending_feedbacks.drain(0..drop_n);
            }
            r.history_feedbacks.push(payload.clone());
            if r.history_feedbacks.len() > 40 {
                let drop_n = r.history_feedbacks.len() - 40;
                r.history_feedbacks.drain(0..drop_n);
            }
            (r.session_id.clone(), payload, r.history_feedbacks.len())
        };
        self.state.write().wave_feedback_count = hist_len;
        self.rt_handle.spawn(async move {
            let _ = cli
                .rotor_session_feedbacks_batch(&sid, std::slice::from_ref(&payload))
                .await;
        });
    }

    /// Load all 700 official Rotor stations, personal dashboard, cross-device last wave,
    /// current 2D Mood/Energy (1..4) levels for `user:onyourwave`, and "My Wave for Two" rooms.
    pub async fn load_rotor_catalog(self: &Arc<Self>) {
        let Some(cli) = self.client() else { return };
        let (stations_res, dash_res, last_res, info_res, mv_res) = tokio::join!(
            cli.rotor_stations_list(),
            cli.rotor_stations_dashboard(),
            cli.rotor_wave_last(),
            cli.rotor_station_info("user:onyourwave"),
            cli.get_multivibe_rooms(),
        );
        let stations = stations_res.unwrap_or_default();
        let dashboard = dash_res.map(|d| d.stations).unwrap_or_default();
        let last_wave = last_res.ok().flatten();
        let mv_rooms = mv_res.ok();
        let (mood_lvl, energy_lvl) = {
            let mut st = self.state.write();
            if let Ok(Some(info)) = info_res
                && let Some(ref s2) = info.settings2
                && let Some(ref me) = s2.mood_energy
            {
                let (cur_primary, _) = mood_energy_grid_to_seeds(
                    st.settings.wave_mood_level,
                    st.settings.wave_energy_level,
                );
                if cur_primary != me.as_str() {
                    let (m, e) = mood_energy_to_grid(me);
                    st.settings.wave_mood_level = m;
                    st.settings.wave_energy_level = e;
                }
            }
            if let Some(ref rooms) = mv_rooms {
                st.multivibe_rooms = rooms.clone();
            }
            (st.settings.wave_mood_level, st.settings.wave_energy_level)
        };
        if let Some(rooms) = mv_rooms {
            self.emit(CoreNotification::MultivibeRoomsLoaded(rooms));
        }
        self.emit(CoreNotification::RotorCatalogLoaded {
            stations,
            dashboard,
            last_wave,
            mood_level: mood_lvl,
            energy_level: energy_lvl,
        });
    }

    /// Apply 2D Mood (1..4) × Energy (1..4) setting on `user:onyourwave` via `POST .../settings2`
    /// and seamlessly steer the active Rotor wave queue without interrupting the playing track.
    pub async fn set_wave_mood_energy_grid(self: &Arc<Self>, mood: u8, energy: u8) {
        let m = mood.clamp(1, 4);
        let e = energy.clamp(1, 4);
        let (primary, mood_seeds) = mood_energy_grid_to_seeds(m, e);
        let label = mood_energy_label(m, e);

        let (diversity, language, active_wave_ctx) = {
            let mut st = self.state.write();
            st.settings.wave_mood_level = m;
            st.settings.wave_energy_level = e;
            let _ = st.settings.save();
            let raw_div = st
                .wave_seeds
                .iter()
                .find_map(|s| {
                    s.strip_prefix("settingDiversity:")
                        .or_else(|| s.strip_prefix("diversity:"))
                })
                .unwrap_or("default");
            let div = if raw_div == "diverse" {
                "discover".to_string()
            } else {
                raw_div.to_string()
            };
            let lang = st
                .wave_seeds
                .iter()
                .find_map(|s| {
                    s.strip_prefix("settingLanguage:")
                        .or_else(|| s.strip_prefix("language:"))
                })
                .unwrap_or("any")
                .to_string();
            let is_multivibe = st.wave_seeds.iter().any(|s| s.starts_with("multivibe:"));
            let ctx = if st.wave_active && !st.wave_generative_active && !is_multivibe {
                let mut next_seeds: Vec<String> = st
                    .wave_seeds
                    .iter()
                    .filter(|s| {
                        !s.starts_with("settingMoodEnergy:") && !s.starts_with("moodEnergy:")
                    })
                    .cloned()
                    .collect();
                if next_seeds.is_empty() {
                    next_seeds.push("user:onyourwave".into());
                }
                for ms in &mood_seeds {
                    next_seeds.push((*ms).to_string());
                }
                let cur_id = st
                    .current_track
                    .as_ref()
                    .filter(|t| !t.id.starts_with("generative:"))
                    .map(|t| t.id.clone());
                let recent_ids: Vec<String> = st
                    .queue
                    .iter()
                    .take(st.queue_index + 1)
                    .rev()
                    .take(12)
                    .filter(|t| !t.id.starts_with("generative:"))
                    .map(|t| t.id.clone())
                    .collect();
                Some((next_seeds, cur_id, recent_ids))
            } else {
                None
            };
            (div, lang, ctx)
        };

        let Some(cli) = self.client() else { return };
        if let Err(err) = cli
            .rotor_station_settings2("user:onyourwave", primary, &diversity, &language)
            .await
        {
            tracing::warn!("set_wave_mood_energy_grid settings2 failed: {err:#}");
            self.emit(CoreNotification::Toast(format!(
                "Не удалось применить настройки волны: {err}"
            )));
            return;
        }

        // If a personal Rotor wave is already playing, seamlessly replace upcoming tracks
        // with the new mood/energy blend without cutting off the current song!
        if let Some((next_seeds, cur_id, recent_ids)) = active_wave_ctx {
            let opts = self.build_wave_options(
                next_seeds.clone(),
                cur_id.clone(),
                recent_ids,
                Vec::new(),
                None,
                None,
            );
            let incog = opts.incognito;
            let ai_red = opts.ai_content_reduced;
            if let Ok(resp) = cli.rotor_session_new_full(&opts).await {
                self.ingest_rotor_track_params(&resp.sequence);
                let mut next_tracks: Vec<Track> = resp
                    .sequence
                    .into_iter()
                    .map(|s| s.track)
                    .filter(|t| cur_id.as_deref() != Some(t.id.as_str()))
                    .collect();
                if !next_tracks.is_empty() {
                    let wave_name = resp
                        .wave
                        .as_ref()
                        .map(|w| w.name.clone())
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| format!("Моя волна · {label}"));
                    let sid = resp.radio_session_id.clone();
                    let bid = resp.batch_id.clone();
                    let started_ev = RotorFeedbackPayload {
                        event: RotorFeedbackEvent {
                            event_type: "radioStarted".into(),
                            timestamp: Utc::now().to_rfc3339(),
                            track_id: cur_id,
                            total_played_seconds: None,
                        },
                        batch_id: bid.clone(),
                    };
                    *self.rotor.write() = Some(RotorState {
                        session_id: sid.clone(),
                        batch_id: bid,
                        seeds: next_seeds.clone(),
                        refilling: false,
                        pending_feedbacks: Vec::new(),
                        history_feedbacks: vec![started_ev.clone()],
                    });
                    {
                        let mut st = self.state.write();
                        let keep_len = (st.queue_index + 1).min(st.queue.len());
                        st.queue.truncate(keep_len);
                        st.queue.append(&mut next_tracks);
                        st.queue_revision = st.queue_revision.wrapping_add(1);
                        st.wave_title = wave_name;
                        st.wave_seeds = next_seeds;
                        st.wave_session_id = Some(sid.clone());
                        st.wave_feedback_count = 1;
                        st.wave_incognito = incog;
                        st.wave_ai_reduced = ai_red;
                    }
                    self.clear_preload_sync();
                    self.broadcast_jam_state_if_host();
                    self.maybe_preload_next().await;
                    let cli_fb = cli.clone();
                    self.rt_handle.spawn(async move {
                        let _ = cli_fb
                            .rotor_session_feedbacks_batch(&sid, std::slice::from_ref(&started_ev))
                            .await;
                    });
                    self.emit(CoreNotification::Toast(format!(
                        "Волна обновлена: {label}"
                    )));
                    return;
                }
            }
        }

        self.emit(CoreNotification::Toast(format!(
            "Настроение и энергия: {label}"
        )));
    }

    /// Reset cross-device Last Wave on Yandex servers (`POST /rotor/wave/last/reset`).
    pub async fn reset_last_wave(self: &Arc<Self>) {
        let Some(cli) = self.client() else { return };
        match cli.rotor_wave_last_reset().await {
            Ok(()) => {
                self.emit(CoreNotification::LastWaveUpdated(None));
                self.emit(CoreNotification::Toast("Последняя волна сброшена".into()));
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!("Ошибка сброса: {e}")));
            }
        }
    }

    /// Start an infinite procedural Yandex Generative Neuromusic stream (`generative:focus`,
    /// `generative:relax`, `generative:energy`, `generative:lucky`).
    pub async fn start_generative_stream(self: &Arc<Self>, station_id: String) {
        let Some(cli) = self.client() else {
            self.emit(CoreNotification::Toast("Сначала войди в аккаунт".into()));
            return;
        };
        let resp = match cli.rotor_generative_stream(&station_id).await {
            Ok(r) => r,
            Err(e) => {
                self.emit(CoreNotification::Toast(format!(
                    "Ошибка запуска нейромузыки: {e}"
                )));
                return;
            }
        };
        if resp.stream.url.is_empty() {
            self.emit(CoreNotification::Toast("Пустой поток нейромузыки".into()));
            return;
        }
        let title = if resp.data.title.is_empty() {
            station_id.clone()
        } else {
            resp.data.title.clone()
        };
        let subtitle = if resp.data.subtitle.is_empty() {
            "Нейромузыка · бесконечный поток".to_string()
        } else {
            resp.data.subtitle.clone()
        };
        let synthetic = Track {
            id: station_id.clone(),
            title: title.clone(),
            artists: vec![Artist {
                id: String::new(),
                name: subtitle,
                ..Default::default()
            }],
            duration_ms: 0,
            cover_uri: resp.data.image_url.clone(),
            available: true,
            ..Default::default()
        };
        let req = PlayTrackRequest {
            track_id: station_id.clone(),
            media: TrackMediaInput::HlsStream {
                master_url: resp.stream.url.clone(),
                codec_hint: Some("mp3".into()),
            },
            duration_ms: 0,
            r128_lufs: None,
            r128_peak: None,
            start_playing: true,
            start_position_secs: 0.0,
            dj_analysis: None,
        };
        *self.rotor.write() = None;
        self.clear_preload_sync();
        {
            let mut st = self.state.write();
            st.queue = vec![synthetic.clone()];
            st.queue_index = 0;
            st.current_track = Some(synthetic.clone());
            st.is_buffering = true;
            st.is_playing = true;
            st.position_secs = 0.0;
            st.duration_secs = 0.0;
            st.quality_badge = "NEURO LIVE".into();
            st.wave_active = true;
            st.wave_generative_active = true;
            st.wave_title = format!("Нейромузыка: {title}");
            st.wave_seeds = vec![station_id.clone()];
            st.wave_session_id = None;
            st.wave_feedback_count = 0;
            st.last_error = None;
        }
        if let Some(u) = synthetic.cover_url(300) {
            self.request_cover(u);
        }
        *self.active_track_req.write() = Some(req.clone());
        *self.next_track_req.write() = None;
        self.audio.send(AudioCommand::LoadTrack(req));
        self.push_mpris_now().await;

        let stream_id = resp.stream.id.clone();
        let st_id = station_id.clone();
        self.rt_handle.spawn(async move {
            let _ = cli
                .rotor_generative_feedback(&st_id, &stream_id, "streamPlay")
                .await;
        });
        self.emit(CoreNotification::Toast(format!(
            "Нейромузыка «{title}» запущена"
        )));
    }

    /// Export all tracks in the current queue (including Wave tracks!) into a brand-new real
    /// Yandex Music playlist in 1 click.
    pub async fn save_queue_to_playlist(self: &Arc<Self>, title: String) {
        let Some(cli) = self.client() else {
            self.emit(CoreNotification::Toast("Сначала войди в аккаунт".into()));
            return;
        };
        let clean_title = title.trim().to_string();
        if clean_title.is_empty() {
            return;
        }
        let tracks: Vec<Track> = {
            let st = self.state.read();
            st.queue
                .iter()
                .filter(|t| !t.id.starts_with("generative:"))
                .cloned()
                .collect()
        };
        if tracks.is_empty() {
            self.emit(CoreNotification::Toast("В очереди нет треков для сохранения".into()));
            return;
        }
        match cli.create_playlist(&clean_title, "private").await {
            Ok(mut pl) => {
                let mut inserted = 0usize;
                for chunk in tracks.chunks(50) {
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
                            self.emit(CoreNotification::Toast(format!(
                                "Добавлено {inserted} треков, затем ошибка: {e}"
                            )));
                            break;
                        }
                    }
                }
                self.sync_library().await;
                self.emit(CoreNotification::Toast(format!(
                    "Плейлист «{clean_title}» создан ({inserted} треков)"
                )));
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!(
                    "Ошибка создания плейлиста: {e}"
                )));
            }
        }
    }

    // ─────────────────────────── Multivibe ("Моя волна на двоих") ───────────────────────────

    pub async fn refresh_multivibe_rooms(self: &Arc<Self>) {
        let Some(cli) = self.client() else { return };
        match cli.get_multivibe_rooms().await {
            Ok(rooms) => {
                self.state.write().multivibe_rooms = rooms.clone();
                self.emit(CoreNotification::MultivibeRoomsLoaded(rooms));
            }
            Err(e) => {
                tracing::warn!("refresh_multivibe_rooms failed: {e}");
                self.emit(CoreNotification::Toast(format!(
                    "Не удалось загрузить совместные волны: {e}"
                )));
            }
        }
    }

    pub async fn create_multivibe_room(self: &Arc<Self>) {
        let Some(cli) = self.client() else {
            self.emit(CoreNotification::Toast("Сначала войди в аккаунт".into()));
            return;
        };
        match cli.create_multivibe_room().await {
            Ok(room) => {
                let rooms = cli.get_multivibe_rooms().await.unwrap_or_else(|_| {
                    let mut list = self.state.read().multivibe_rooms.clone();
                    if !list.iter().any(|r| r.id == room.id) {
                        list.insert(0, room.clone());
                    }
                    list
                });
                self.state.write().multivibe_rooms = rooms.clone();
                self.emit(CoreNotification::MultivibeRoomsLoaded(rooms));
                self.emit(CoreNotification::MultivibeRoomCreated(room));
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!(
                    "Не удалось создать волну на двоих: {e}"
                )));
            }
        }
    }

    pub async fn enter_multivibe_room(self: &Arc<Self>, raw_input: String) {
        let Some(cli) = self.client() else {
            self.emit(CoreNotification::Toast("Сначала войди в аккаунт".into()));
            return;
        };
        let Some(room_id) = noctune_api::parse_multivibe_room_id(&raw_input) else {
            self.emit(CoreNotification::Toast(
                "Вставь ссылку вида https://music.yandex.ru/multivibe/... или UUID комнаты".into(),
            ));
            return;
        };
        match cli.enter_multivibe_room(&room_id).await {
            Ok(noctune_api::MultivibeEnterResult::Joined(room)) => {
                let room = *room;
                let name = room.display_name();
                let rooms = cli.get_multivibe_rooms().await.unwrap_or_else(|_| {
                    let mut list = self.state.read().multivibe_rooms.clone();
                    list.retain(|r| r.id != room.id);
                    list.insert(0, room.clone());
                    list
                });
                self.state.write().multivibe_rooms = rooms.clone();
                self.emit(CoreNotification::MultivibeRoomsLoaded(rooms));
                self.emit(CoreNotification::Toast(format!(
                    "Волны объединены: «{name}»!"
                )));
            }
            Ok(noctune_api::MultivibeEnterResult::Duplicate { existing_room_id }) => {
                let rooms = cli.get_multivibe_rooms().await.unwrap_or_default();
                let existing_name = rooms
                    .iter()
                    .find(|r| r.id == existing_room_id)
                    .map(|r| r.display_name());
                self.state.write().multivibe_rooms = rooms.clone();
                self.emit(CoreNotification::MultivibeRoomsLoaded(rooms));
                let msg = match existing_name {
                    Some(n) => format!("У тебя уже есть совместная волна «{n}»"),
                    None => "Ты уже объединил волны с этим другом".to_string(),
                };
                self.emit(CoreNotification::Toast(msg));
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!(
                    "Не удалось объединить волны: {e}"
                )));
            }
        }
    }

    pub async fn rename_multivibe_room(self: &Arc<Self>, room_id: String, new_name: String) {
        let Some(cli) = self.client() else { return };
        let clean = new_name.trim().to_string();
        if clean.is_empty() {
            return;
        }
        match cli.rename_multivibe_room(&room_id, &clean).await {
            Ok(updated) => {
                let rooms = {
                    let mut st = self.state.write();
                    if let Some(slot) = st.multivibe_rooms.iter_mut().find(|r| r.id == room_id) {
                        *slot = updated;
                    }
                    st.multivibe_rooms.clone()
                };
                self.emit(CoreNotification::MultivibeRoomsLoaded(rooms));
                self.emit(CoreNotification::Toast(format!(
                    "Совместная волна переименована в «{clean}»"
                )));
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!(
                    "Не удалось переименовать волну: {e}"
                )));
            }
        }
    }

    pub async fn exit_multivibe_room(self: &Arc<Self>, room_id: String) {
        let Some(cli) = self.client() else { return };
        match cli.exit_multivibe_room(&room_id).await {
            Ok(()) => {
                let rooms = {
                    let mut st = self.state.write();
                    st.multivibe_rooms.retain(|r| r.id != room_id);
                    st.multivibe_rooms.clone()
                };
                self.emit(CoreNotification::MultivibeRoomsLoaded(rooms));
                self.emit(CoreNotification::Toast("Ты вышел из совместной волны".into()));
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!(
                    "Не удалось выйти из комнаты: {e}"
                )));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{mood_energy_grid_to_seeds, mood_energy_label, mood_energy_to_grid};
    use noctune_api::{auto_discover_token, RotorSessionNewOptions, NoctuneApiClient};
    use noctune_audio::source::open_media_source;
    use noctune_audio::TrackMediaInput;

    #[test]
    fn mood_energy_grid_maps_corners_edges_and_center() {
        assert_eq!(
            mood_energy_grid_to_seeds(4, 4),
            ("active", vec!["settingMoodEnergy:active", "settingMoodEnergy:fun"])
        );
        assert_eq!(
            mood_energy_grid_to_seeds(1, 4),
            ("active", vec!["settingMoodEnergy:active", "settingMoodEnergy:sad"])
        );
        assert_eq!(
            mood_energy_grid_to_seeds(4, 1),
            ("calm", vec!["settingMoodEnergy:calm", "settingMoodEnergy:fun"])
        );
        assert_eq!(
            mood_energy_grid_to_seeds(1, 1),
            ("calm", vec!["settingMoodEnergy:calm", "settingMoodEnergy:sad"])
        );
        assert_eq!(mood_energy_grid_to_seeds(2, 2), ("all", vec![]));
        assert_eq!(mood_energy_grid_to_seeds(3, 3), ("all", vec![]));
        assert_eq!(mood_energy_grid_to_seeds(4, 3), ("fun", vec!["settingMoodEnergy:fun"]));
        assert_eq!(mood_energy_grid_to_seeds(1, 2), ("sad", vec!["settingMoodEnergy:sad"]));
        assert_eq!(mood_energy_label(4, 4), "Бодрое · Весёлое");
        assert_eq!(mood_energy_label(2, 2), "Баланс · Любое");

        for me in ["active", "fun", "calm", "sad", "all"] {
            let (m, e) = mood_energy_to_grid(me);
            assert_eq!(mood_energy_grid_to_seeds(m, e).0, me);
        }
    }

    #[tokio::test]
    #[ignore]
    async fn live_wave_999_api_and_hls_smoke_test() {
        let token = auto_discover_token().expect("OAuth token required");
        let cli = NoctuneApiClient::new(token, 0).expect("NoctuneApiClient::new");
        let neuro = cli
            .rotor_generative_stream("generative:focus")
            .await
            .expect("generative:focus");
        let stations = cli.rotor_stations_list().await.expect("stations/list");
        let dash = cli
            .rotor_stations_dashboard()
            .await
            .expect("stations/dashboard");
        let last = cli.rotor_wave_last().await.expect("wave/last");
        let info = cli
            .rotor_station_info("user:onyourwave")
            .await
            .expect("station/info");
        let sess = cli
            .rotor_session_new_full(&RotorSessionNewOptions {
                seeds: vec![
                    "micro-genre:shoegaze".into(),
                    "epoch:nineties".into(),
                    "settingDiversity:discover".into(),
                ],
                incognito: true,
                allow_explicit: true,
                ai_content_reduced: true,
                ..Default::default()
            })
            .await
            .expect("session/new");
        assert!(!sess.sequence.is_empty());
        let first_params = sess.sequence[0].track_parameters.clone();
        let cloned = cli
            .rotor_session_clone(&sess.radio_session_id, &[], &[], true, true, true)
            .await
            .expect("session/clone");
        assert!(!cloned.sequence.is_empty());
        assert!(stations.len() >= 600);
        eprintln!(
            "LIVE WAVE 999% OK: stations={}, dash={}, last={:?}, info_settings={:?}, first_params={:?}",
            stations.len(),
            dash.stations.len(),
            last.as_ref().map(|w| &w.name),
            info.as_ref().and_then(|i| i.settings.as_ref()),
            first_params,
        );

        let stream_url = neuro.stream.url.clone();
        let bytes_read = tokio::task::spawn_blocking(move || {
            let mut src = open_media_source(&TrackMediaInput::HlsStream {
                master_url: stream_url,
                codec_hint: Some("mp3".into()),
            })
            .expect("open HlsStream");
            let mut buf = vec![0u8; 32768];
            let n = src.read(&mut buf).expect("read demuxed mp3");
            assert!(n >= 4 && buf[0] == 0xFF && (buf[1] & 0xE0) == 0xE0);
            n
        })
        .await
        .unwrap();
        eprintln!("LIVE HLS NEUROMUSIC STREAM OK: demuxed {bytes_read} MP3 bytes cleanly!");
    }
}
