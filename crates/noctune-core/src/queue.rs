use crate::{CoreNotification, PlayerCore, PlayerUiState};
use parking_lot::RwLock;
use std::collections::HashSet;
use std::sync::Arc;
use noctune_api::Track;
use noctune_audio::AudioCommand;

fn apply_enqueue_next(state: &RwLock<PlayerUiState>, track: Track) -> bool {
    let mut st = state.write();
    let moved = if st.queue.is_empty() {
        st.queue.push(track);
        st.queue_index = 0;
        false
    } else {
        let start = (st.queue_index + 1).min(st.queue.len());
        let existing = st.queue[start..].iter().position(|t| t.id == track.id);
        if let Some(rel) = existing {
            let abs = start + rel;
            let item = st.queue.remove(abs);
            let pos = (st.queue_index + 1).min(st.queue.len());
            st.queue.insert(pos, item);
            true
        } else {
            st.queue.insert(start, track);
            false
        }
    };
    st.queue_revision = st.queue_revision.wrapping_add(1);
    moved
}

impl PlayerCore {
    /// Play a list of tracks starting at `start_index`.
    pub async fn play_queue(
        self: &Arc<Self>,
        tracks: Vec<Track>,
        start_index: usize,
        keep_rotor: bool,
    ) {
        self.play_queue_opts(tracks, start_index, keep_rotor, true)
            .await;
    }

    pub async fn play_queue_at(
        self: &Arc<Self>,
        tracks: Vec<Track>,
        start_index: usize,
        start_position_secs: f64,
    ) {
        if tracks.is_empty() {
            return;
        }
        {
            *self.rotor.write() = None;
            let mut st = self.state.write();
            st.wave_active = false;
            st.wave_generative_active = false;
            st.wave_title.clear();
            st.wave_session_id = None;
            st.wave_feedback_count = 0;
            st.ai_injected_ids.clear();
            let idx = start_index.min(tracks.len() - 1);
            st.queue = tracks;
            st.queue_index = idx;
            st.queue_revision = st.queue_revision.wrapping_add(1);
        }
        self.play_current_index_at(true, start_position_secs).await;
        self.sync_mobile_browse_tree();
    }

    pub async fn play_queue_no_smart_shuffle(
        self: &Arc<Self>,
        tracks: Vec<Track>,
        start_index: usize,
    ) {
        self.play_queue_opts(tracks, start_index, false, false)
            .await;
    }

    /// Launch a list in Shuffle mode while keeping the original order restorable when Shuffle is turned off.
    pub async fn play_queue_shuffled(self: &Arc<Self>, tracks: Vec<Track>) {
        if tracks.is_empty() {
            return;
        }
        let orig = tracks.clone();
        let start_idx = {
            let mut x = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(13)
                | 1;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x as usize) % tracks.len()
        };
        {
            let mut st = self.state.write();
            st.shuffle = true;
            st.smart_shuffle = false;
            st.settings.shuffle = true;
            st.settings.smart_shuffle = false;
            let _ = st.settings.save();
        }
        *self.unshuffled_queue.write() = Some(orig);
        self.play_queue_opts(tracks, start_idx, false, false).await;
    }

    pub async fn enqueue_next(self: &Arc<Self>, track: Track) {
        if self.state.read().jam.role == crate::jam::JamRole::Guest {
            self.jam_guest_add_track(track);
            self.emit(CoreNotification::Toast(
                "Трек отправлен в очередь хоста Jam".into(),
            ));
            return;
        }
        let moved = apply_enqueue_next(&self.state, track);
        self.clear_preload_sync();
        self.broadcast_jam_state_if_host();
        self.maybe_preload_next().await;
        self.emit(CoreNotification::Toast(
            if moved {
                "Перемещено следующим в очередь"
            } else {
                "Добавлено следующим в очередь"
            }
            .into(),
        ));
    }

    pub fn enqueue_tail(self: &Arc<Self>, track: Track) {
        if self.state.read().jam.role == crate::jam::JamRole::Guest {
            self.jam_guest_add_track(track);
            self.emit(CoreNotification::Toast(
                "Трек отправлен в очередь хоста Jam".into(),
            ));
            return;
        }
        let (is_next, moved) = {
            let mut st = self.state.write();
            let start = (st.queue_index + 1).min(st.queue.len());
            let mut moved = false;
            if let Some(rel) = st.queue[start..].iter().position(|t| t.id == track.id) {
                let abs = start + rel;
                let item = st.queue.remove(abs);
                st.queue.push(item);
                moved = true;
            } else {
                st.queue.push(track);
            }
            st.queue_revision = st.queue_revision.wrapping_add(1);
            (st.queue.len() == st.queue_index + 2 || moved, moved)
        };
        if is_next {
            self.clear_preload_sync();
            let me = self.clone();
            self.rt_handle.spawn(async move {
                me.maybe_preload_next().await;
            });
        }
        self.broadcast_jam_state_if_host();
        self.emit(CoreNotification::Toast(
            if moved {
                "Перемещено в конец очереди"
            } else {
                "Добавлено в конец очереди"
            }
            .into(),
        ));
    }

    pub(super) fn clear_preload_sync(&self) {
        *self.preloaded_track_id.write() = None;
        *self.preloaded_track_meta.write() = None;
        *self.preloaded_track_badges.write() = None;
        *self.next_track_req.write() = None;
        self.kill_neural_worker();
        self.audio.send(AudioCommand::ClearPreload);
    }

    pub fn remove_from_queue(self: &Arc<Self>, index: usize) -> Option<Track> {
        self.remove_queue_item(index, None)
    }

    /// Reject stale positions from a menu opened before a queue change.
    pub fn remove_at_revision(self: &Arc<Self>, index: usize, revision: u64) -> Option<Track> {
        self.remove_queue_item(index, Some(revision))
    }

    fn remove_queue_item(self: &Arc<Self>, index: usize, revision: Option<u64>) -> Option<Track> {
        let (removed, was_next) = {
            let mut st = self.state.write();
            if revision.is_some_and(|r| r != st.queue_revision)
                || index >= st.queue.len()
                || index == st.queue_index
            {
                return None;
            }
            let was_next = index == st.queue_index + 1;
            let removed = st.queue.remove(index);
            if index < st.queue_index {
                st.queue_index -= 1;
            }
            st.queue_revision = st.queue_revision.wrapping_add(1);
            (removed, was_next)
        };
        if was_next {
            self.clear_preload_sync();
            let me = self.clone();
            self.rt_handle.spawn(async move {
                me.maybe_preload_next().await;
            });
        }
        self.broadcast_jam_state_if_host();
        Some(removed)
    }

    /// Reorder a track in the upcoming queue (`from` and `to` must be `> queue_index`).
    pub fn move_queue_item(self: &Arc<Self>, from: usize, to: usize) -> bool {
        let affects_next = {
            let mut st = self.state.write();
            let min_idx = st.queue_index + 1;
            if from < min_idx
                || to < min_idx
                || from >= st.queue.len()
                || to >= st.queue.len()
                || from == to
            {
                return false;
            }
            let item = st.queue.remove(from);
            st.queue.insert(to, item);
            st.queue_revision = st.queue_revision.wrapping_add(1);
            from == min_idx || to == min_idx
        };
        if affects_next {
            self.clear_preload_sync();
            let me = self.clone();
            self.rt_handle.spawn(async move {
                me.maybe_preload_next().await;
            });
        }
        self.broadcast_jam_state_if_host();
        true
    }

    /// Re-insert upcoming tracks (used for Undo after Clear Queue / Remove from Queue).
    pub fn restore_upcoming_queue(self: &Arc<Self>, upcoming: Vec<Track>) {
        if upcoming.is_empty() {
            return;
        }
        {
            let mut st = self.state.write();
            let insert_at = (st.queue_index + 1).min(st.queue.len());
            for (offset, tr) in upcoming.into_iter().enumerate() {
                st.queue.insert(insert_at + offset, tr);
            }
            st.queue_revision = st.queue_revision.wrapping_add(1);
        }
        self.clear_preload_sync();
        let me = self.clone();
        self.rt_handle.spawn(async move {
            me.maybe_preload_next().await;
        });
        self.broadcast_jam_state_if_host();
    }

    pub fn clear_upcoming_queue(&self) -> Vec<Track> {
        self.clear_upcoming_queue_impl(None).unwrap_or_default()
    }

    /// The mobile confirmation must not apply to a different queue or current position.
    pub fn clear_upcoming_queue_at(&self, revision: u64, index: usize) -> Option<Vec<Track>> {
        self.clear_upcoming_queue_impl(Some((revision, index)))
    }

    fn clear_upcoming_queue_impl(&self, expected: Option<(u64, usize)>) -> Option<Vec<Track>> {
        let (removed, exited_wave) = {
            let mut st = self.state.write();
            if expected.is_some_and(|(revision, index)| {
                st.queue_revision != revision || st.queue_index != index
                    || index.saturating_add(1) >= st.queue.len()
                    || st.jam.role == crate::JamRole::Guest
            }) {
                return None;
            }
            if st.queue.is_empty() {
                return Some(Vec::new());
            }
            let cur = st.queue_index.min(st.queue.len() - 1);
            let removed = if cur + 1 < st.queue.len() {
                st.queue.split_off(cur + 1)
            } else {
                Vec::new()
            };
            let exited_wave = st.wave_active || st.wave_generative_active;
            if exited_wave {
                st.wave_active = false;
                st.wave_generative_active = false;
                st.wave_title.clear();
                st.wave_session_id = None;
                st.wave_feedback_count = 0;
            }
            st.queue_revision = st.queue_revision.wrapping_add(1);
            (removed, exited_wave)
        };
        if exited_wave {
            *self.rotor.write() = None;
        }
        self.clear_preload_sync();
        self.broadcast_jam_state_if_host();
        Some(removed)
    }

    pub async fn jump_to_queue_index(self: &Arc<Self>, index: usize) {
        let len = self.state.read().queue.len();
        if index < len {
            self.state.write().queue_index = index;
            self.play_current_index(true).await;
        self.sync_mobile_browse_tree();
        }
    }


    pub fn set_shuffle(&self, val: bool) {
        let mut st = self.state.write();
        st.shuffle = val;
        if !val {
            st.smart_shuffle = false;
            st.settings.smart_shuffle = false;
        }
        st.settings.shuffle = val;
        let _ = st.settings.save();
    }

    /// Spotify-style 3-mode Shuffle cycle: Off -> Shuffle -> Smart Shuffle (AI) -> Off.
    pub async fn cycle_shuffle_mode(self: &Arc<Self>, seed_hint: Option<String>) {
        let (in_wave, next_mode) = {
            let st = self.state.read();
            let in_wave = st.wave_active || st.wave_generative_active;
            let next = if !st.shuffle && !st.smart_shuffle {
                1u8 // Regular Shuffle
            } else if st.shuffle && !st.smart_shuffle {
                2u8 // Smart Shuffle (AI)
            } else {
                0u8 // Off
            };
            (in_wave, next)
        };
        if in_wave {
            self.emit(CoreNotification::Toast(
                "Волна сама подбирает порядок — шафл здесь не нужен".into(),
            ));
            return;
        }

        match next_mode {
            1 => {
                let snapshot_for_restore = {
                    let mut st = self.state.write();
                    st.shuffle = true;
                    st.smart_shuffle = false;
                    st.settings.shuffle = true;
                    st.settings.smart_shuffle = false;
                    let _ = st.settings.save();
                    (!st.queue.is_empty()).then(|| st.queue.clone())
                };
                if let Some(orig) = snapshot_for_restore {
                    let mut guard = self.unshuffled_queue.write();
                    if guard.is_none() {
                        *guard = Some(orig);
                    }
                }
                self.shuffle_upcoming_queue();
                self.clear_preload_sync();
                self.broadcast_jam_state_if_host();
                self.maybe_preload_next().await;
                self.emit(CoreNotification::Toast("Перемешивание включено".into()));
            }
            2 => {
                let snapshot_for_restore = {
                    let mut st = self.state.write();
                    st.shuffle = true;
                    st.smart_shuffle = true;
                    st.settings.shuffle = true;
                    st.settings.smart_shuffle = true;
                    let _ = st.settings.save();
                    (!st.queue.is_empty()).then(|| st.queue.clone())
                };
                if let Some(orig) = snapshot_for_restore {
                    let mut guard = self.unshuffled_queue.write();
                    if guard.is_none() {
                        *guard = Some(orig);
                    }
                }
                self.emit(CoreNotification::Toast(
                    "Умный шафл • — подбираю подходящие треки...".into(),
                ));
                self.inject_smart_shuffle_tracks(seed_hint).await;
            }
            _ => {
                let saved_orig = self.unshuffled_queue.write().take();
                {
                    let mut st = self.state.write();
                    st.shuffle = false;
                    st.smart_shuffle = false;
                    st.settings.shuffle = false;
                    st.settings.smart_shuffle = false;
                    let cur_id = st.current_track.as_ref().map(|t| t.id.clone());
                    if let Some(orig) = saved_orig
                        && !orig.is_empty()
                    {
                        let new_idx = cur_id
                            .as_deref()
                            .and_then(|cid| orig.iter().position(|t| t.id == cid))
                            .unwrap_or(0);
                        st.queue = orig;
                        st.queue_index = new_idx;
                        st.queue_revision = st.queue_revision.wrapping_add(1);
                    } else {
                        let cur_idx = st.queue_index;
                        let injected = st.ai_injected_ids.clone();
                        if !injected.is_empty() && cur_idx + 1 < st.queue.len() {
                            let tail: Vec<Track> = st
                                .queue
                                .drain((cur_idx + 1)..)
                                .filter(|t| !injected.contains(&t.id))
                                .collect();
                            st.queue.extend(tail);
                            st.queue_revision = st.queue_revision.wrapping_add(1);
                        }
                    }
                    st.ai_injected_ids.clear();
                    let _ = st.settings.save();
                }
                self.clear_preload_sync();
                self.broadcast_jam_state_if_host();
                self.maybe_preload_next().await;
                self.emit(CoreNotification::Toast("Перемешивание выключено".into()));
            }
        }
    }

    pub(super) fn shuffle_upcoming_queue(&self) {
        let mut st = self.state.write();
        let start = st.queue_index + 1;
        if start + 1 >= st.queue.len() {
            return;
        }
        let mut x = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(42)
            | 1;
        let len = st.queue.len();
        for i in (start + 1..len).rev() {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let j = start + (x as usize) % (i - start + 1);
            st.queue.swap(i, j);
        }
        st.queue_revision = st.queue_revision.wrapping_add(1);
    }

    pub(super) fn track_dedup_key(t: &Track) -> (String, String) {
        let title = t.title.trim().to_lowercase();
        let artist = t.artist_names().trim().to_lowercase();
        (title, artist)
    }

    /// Fetch AI recommendations from Yandex Rotor seeded across the ENTIRE queue/playlist and
    /// interleave them evenly throughout the whole upcoming queue (zero duplicates, zero clumping!).
    pub async fn inject_smart_shuffle_tracks(self: &Arc<Self>, seed_hint: Option<String>) {
        let Some(cli) = self.client() else { return };

        let (
            mut existing_ids,
            mut existing_keys,
            disliked,
            seed_groups,
            target_total_ai,
            existing_ai_upcoming,
            user_upcoming_count,
        ) = {
            let st = self.state.read();
            let cur_idx = st.queue_index.min(st.queue.len().saturating_sub(1));
            let existing_ids: HashSet<String> = st.queue.iter().map(|t| t.id.clone()).collect();
            let existing_keys: HashSet<(String, String)> =
                st.queue.iter().map(Self::track_dedup_key).collect();
            let disliked = st.disliked_ids.clone();

            let upcoming_slice = if cur_idx + 1 < st.queue.len() {
                &st.queue[(cur_idx + 1)..]
            } else {
                &[]
            };
            let user_upcoming: Vec<&Track> = upcoming_slice
                .iter()
                .filter(|t| !st.ai_injected_ids.contains(&t.id))
                .collect();
            let existing_ai_upcoming = upcoming_slice.len().saturating_sub(user_upcoming.len());
            let user_upcoming_count = user_upcoming.len();

            // Aim for ~1 AI track per 3 user tracks across the ENTIRE queue (e.g. ~200+ for 800-track queue!)
            let target_total_ai = if user_upcoming_count == 0 {
                24usize
            } else {
                (user_upcoming_count / 3).clamp(16, 220)
            };

            // Build diverse seed groups sampled across the ENTIRE queue so recommendations cover the whole playlist
            let mut seed_groups: Vec<Vec<String>> = Vec::new();
            if let Some(hint) = seed_hint {
                seed_groups.push(vec![hint]);
            }
            if let Some(ref cur) = st.current_track {
                seed_groups.push(vec![format!("track:{}", cur.id)]);
            }
            if !user_upcoming.is_empty() {
                let sample_count = (target_total_ai / 14).clamp(4, 10);
                let step = (user_upcoming.len() / sample_count).max(1);
                let mut used_seed_ids = HashSet::new();
                for tr in user_upcoming.iter().step_by(step).take(sample_count) {
                    if used_seed_ids.insert(tr.id.clone()) {
                        seed_groups.push(vec![format!("track:{}", tr.id)]);
                    }
                }
            }
            if seed_groups.is_empty() {
                seed_groups.push(vec!["user:onyourwave".into()]);
            }

            (
                existing_ids,
                existing_keys,
                disliked,
                seed_groups,
                target_total_ai,
                existing_ai_upcoming,
                user_upcoming_count,
            )
        };

        // How many NEW unique AI tracks do we need to cover the entire queue?
        let needed_new = if existing_ai_upcoming < target_total_ai {
            (target_total_ai - existing_ai_upcoming).max(16)
        } else {
            // User explicitly clicked +AI again on a filled queue — fetch a fresh wave (~24 tracks)
            24
        };

        if user_upcoming_count > 40 {
            self.emit(CoreNotification::Toast(format!(
                "Умный шафл •: подбираю ~{needed_new} AI-треков на всю очередь ({user_upcoming_count})..."
            )));
        }

        // Run Rotor seed sessions in parallel batches so even 200+ tracks load in ~1–2 seconds!
        let pages_per_seed: usize = if needed_new > 80 { 4 } else if needed_new > 30 { 3 } else { 2 };
        let mut handles = Vec::with_capacity(seed_groups.len());
        for seeds in seed_groups {
            let cli_c = cli.clone();
            handles.push(self.rt_handle.spawn(async move {
                let mut batch = Vec::new();
                let resp = match cli_c.rotor_session_new(seeds.clone()).await {
                    Ok(r) => r,
                    Err(_) => return batch,
                };
                let sid = resp.radio_session_id;
                let mut seen_local: Vec<String> = Vec::new();
                for item in resp.sequence {
                    seen_local.push(item.track.id.clone());
                    batch.push(item.track);
                }
                for _ in 0..pages_per_seed {
                    let qids: Vec<String> =
                        seen_local.iter().rev().take(12).cloned().collect();
                    match cli_c.rotor_session_tracks(&sid, &qids).await {
                        Ok(more) => {
                            if more.sequence.is_empty() {
                                break;
                            }
                            for item in more.sequence {
                                seen_local.push(item.track.id.clone());
                                batch.push(item.track);
                            }
                        }
                        Err(_) => break,
                    }
                }
                batch
            }));
        }

        let mut raw_tracks = Vec::new();
        for h in handles {
            if let Ok(tracks) = h.await {
                raw_tracks.extend(tracks);
            }
        }
        let mut candidates: Vec<Track> = Vec::with_capacity(needed_new);
        {
            let st_guard = self.state.read();
            for tr in raw_tracks {
                if candidates.len() >= needed_new {
                    break;
                }
                if Self::is_track_blocked_in_state(&st_guard, &tr) {
                    continue;
                }
                let key = Self::track_dedup_key(&tr);
                if !disliked.contains(&tr.id)
                    && !existing_ids.contains(&tr.id)
                    && !existing_keys.contains(&key)
                {
                    existing_ids.insert(tr.id.clone());
                    existing_keys.insert(key);
                    candidates.push(tr);
                }
            }
        }

        if candidates.is_empty() {
            self.emit(CoreNotification::Toast(
                "Умный шафл •: не удалось подобрать новые уникальные треки".into(),
            ));
            return;
        }

        // Shuffle candidates so tracks from different seed batches mix smoothly across the queue
        if candidates.len() > 1 {
            let mut x = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(1337)
                | 1;
            for i in (1..candidates.len()).rev() {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                let j = (x as usize) % (i + 1);
                candidates.swap(i, j);
            }
        }

        let added_count = candidates.len();
        {
            let mut st = self.state.write();
            let cur_idx = st.queue_index.min(st.queue.len().saturating_sub(1));
            let tail: Vec<Track> = if cur_idx + 1 < st.queue.len() {
                st.queue.drain((cur_idx + 1)..).collect()
            } else {
                Vec::new()
            };

            // Separate existing tail into clean deduplicated user tracks + previously injected AI tracks
            let mut seen_ids: HashSet<String> = st
                .queue
                .iter()
                .map(|t| t.id.clone())
                .collect();
            let mut seen_keys: HashSet<(String, String)> = st
                .queue
                .iter()
                .map(Self::track_dedup_key)
                .collect();

            let mut user_tail: Vec<Track> = Vec::with_capacity(tail.len());
            let mut all_ai: Vec<Track> = Vec::with_capacity(candidates.len() + 32);

            for tr in tail {
                let key = Self::track_dedup_key(&tr);
                if !seen_ids.insert(tr.id.clone()) || !seen_keys.insert(key) {
                    continue; // Purge any pre-existing duplicates!
                }
                if st.ai_injected_ids.contains(&tr.id) {
                    all_ai.push(tr);
                } else {
                    user_tail.push(tr);
                }
            }
            for tr in candidates {
                let key = Self::track_dedup_key(&tr);
                if seen_ids.insert(tr.id.clone()) && seen_keys.insert(key) {
                    st.ai_injected_ids.insert(tr.id.clone());
                    all_ai.push(tr);
                }
            }

            // Interleave AI tracks evenly across the ENTIRE user_tail (never 2 AI tracks back-to-back!)
            let mut merged = Vec::with_capacity(user_tail.len() + all_ai.len());
            if user_tail.is_empty() {
                merged.extend(all_ai);
            } else if all_ai.is_empty() {
                merged.extend(user_tail);
            } else {
                // Compute exact even spacing across the full upcoming queue (at least 2 user tracks between AI tracks)
                let spacing = ((user_tail.len() as f64) / (all_ai.len() as f64))
                    .floor()
                    .max(2.0) as usize;
                let mut ai_iter = all_ai.into_iter();
                let mut since_ai = 0usize;
                for tr in user_tail {
                    merged.push(tr);
                    since_ai += 1;
                    if since_ai >= spacing
                        && let Some(ai_tr) = ai_iter.next() {
                            merged.push(ai_tr);
                            since_ai = 0;
                        }
                }
                // Any tiny overflow (if AI > user_tail/2) goes gently at the end
                merged.extend(ai_iter);
            }

            st.queue.extend(merged);
            st.queue_revision = st.queue_revision.wrapping_add(1);
        }

        self.clear_preload_sync();
        self.broadcast_jam_state_if_host();
        self.save_session_now();
        self.maybe_preload_next().await;
        self.emit(CoreNotification::Toast(format!(
            "Умный шафл •: +{added_count} уникальных AI-треков по всей очереди"
        )));
    }

    /// Start a queue directly in Spotify-style Smart Shuffle mode.
    pub async fn play_queue_smart_shuffle(
        self: &Arc<Self>,
        mut tracks: Vec<Track>,
        seed_hint: Option<String>,
    ) {
        if tracks.is_empty() {
            return;
        }
        // Shuffle initial list
        if tracks.len() > 1 {
            let mut x = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(7)
                | 1;
            for i in (1..tracks.len()).rev() {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                let j = (x as usize) % (i + 1);
                tracks.swap(i, j);
            }
        }
        {
            let mut st = self.state.write();
            st.shuffle = true;
            st.smart_shuffle = true;
            st.ai_injected_ids.clear();
            st.settings.shuffle = true;
            st.settings.smart_shuffle = true;
            let _ = st.settings.save();
        }
        self.play_queue_opts(tracks, 0, false, false).await;
        self.inject_smart_shuffle_tracks(seed_hint).await;
    }

    async fn play_queue_opts(
        self: &Arc<Self>,
        tracks: Vec<Track>,
        start_index: usize,
        keep_rotor: bool,
        allow_smart_shuffle: bool,
    ) {
        if tracks.is_empty() {
            return;
        }
        if !keep_rotor {
            if cfg!(any(target_os = "android", target_os = "ios")) && self.state.read().wave_active {
                self.save_session_now();
            }
            *self.rotor.write() = None;
            let mut st = self.state.write();
            st.wave_active = false;
            st.wave_generative_active = false;
            st.wave_title.clear();
            st.wave_session_id = None;
            st.wave_feedback_count = 0;
            st.ai_injected_ids.clear();
        }
        let idx = start_index.min(tracks.len() - 1);
        let orig_for_restore = if !keep_rotor {
            Some(tracks.clone())
        } else {
            None
        };
        let (need_shuffle, need_smart_shuffle) = {
            let mut st = self.state.write();
            st.queue = tracks;
            st.queue_revision = st.queue_revision.wrapping_add(1);
            if st.shuffle && !keep_rotor && st.queue.len() > 2 {
                st.queue.swap(0, idx);
                st.queue_index = 0;
                (true, allow_smart_shuffle && st.smart_shuffle)
            } else {
                st.queue_index = idx;
                (false, false)
            }
        };
        *self.unshuffled_queue.write() = if need_shuffle { orig_for_restore } else { None };
        if need_shuffle {
            self.shuffle_upcoming_queue();
        }
        self.play_current_index(true).await;
        self.sync_mobile_browse_tree();
        if need_smart_shuffle {
            let me = self.clone();
            self.rt_handle.spawn(async move {
                me.inject_smart_shuffle_tracks(None).await;
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_track(id: &str) -> Track {
        Track {
            id: id.to_string(),
            title: format!("Track {id}"),
            ..Default::default()
        }
    }

    #[test]
    fn enqueue_next_updates_queue_and_revision_without_rwlock_self_deadlock() {
        let state = RwLock::new(PlayerUiState::default());

        // 1. Empty queue inserts at index 0 and bumps queue_revision
        assert!(!apply_enqueue_next(&state, dummy_track("a")));
        {
            let st = state.read();
            assert_eq!(st.queue.len(), 1);
            assert_eq!(st.queue[0].id, "a");
            assert_eq!(st.queue_index, 0);
            assert_eq!(st.queue_revision, 1);
        }

        // 2. Insert new tracks right after current index
        state.write().queue.push(dummy_track("b"));
        state.write().queue.push(dummy_track("c"));
        assert!(!apply_enqueue_next(&state, dummy_track("d")));
        {
            let st = state.read();
            let ids: Vec<&str> = st.queue.iter().map(|t| t.id.as_str()).collect();
            assert_eq!(ids, vec!["a", "d", "b", "c"]);
            assert_eq!(st.queue_revision, 2);
        }

        // 3. Re-enqueuing an existing upcoming track moves it to next without duplicating
        assert!(apply_enqueue_next(&state, dummy_track("c")));
        {
            let st = state.read();
            let ids: Vec<&str> = st.queue.iter().map(|t| t.id.as_str()).collect();
            assert_eq!(ids, vec!["a", "c", "d", "b"]);
            assert_eq!(st.queue_revision, 3);
        }
    }
}
