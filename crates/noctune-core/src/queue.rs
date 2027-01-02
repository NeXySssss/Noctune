use crate::media_sync::track_to_compact;
use crate::{CoreNotification, PlayerCore, PlayerUiState};
use parking_lot::RwLock;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use noctune_api::Track;
use noctune_audio::AudioCommand;
use noctune_connect_proto::{
    ConnectUncensorPolicy, PlaybackContext, QueueDelta, QueueDeltaOp, QueueItemRef,
    RemotePlaybackCmd,
};

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_remote_play_track_list(
    tracks: &[Track],
    start_index: usize,
    shuffle: bool,
    smart_shuffle: bool,
    dj_mix: bool,
    context: PlaybackContext,
    manifest_rev: u64,
    uncensor: Option<ConnectUncensorPolicy>,
) -> (
    RemotePlaybackCmd,
    Option<(noctune_connect_proto::QueueManifest, noctune_connect_proto::QueueWindow)>,
) {
    build_remote_play_track_list_with_repeat(
        tracks,
        start_index,
        shuffle,
        smart_shuffle,
        dj_mix,
        context,
        manifest_rev,
        uncensor,
        noctune_connect_proto::RepeatModeWire::None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_remote_play_track_list_with_repeat(
    tracks: &[Track],
    start_index: usize,
    shuffle: bool,
    smart_shuffle: bool,
    dj_mix: bool,
    context: PlaybackContext,
    manifest_rev: u64,
    uncensor: Option<ConnectUncensorPolicy>,
    repeat: noctune_connect_proto::RepeatModeWire,
) -> (
    RemotePlaybackCmd,
    Option<(noctune_connect_proto::QueueManifest, noctune_connect_proto::QueueWindow)>,
) {
    const MAX_PLAY_TRACK_LIST_BYTES: usize = 44 * 1024;
    const MAX_INLINE_TRACK_IDS: usize = 1000;
    let len = tracks.len();
    let clamped_start = start_index.min(len.saturating_sub(1));
    let full_window_cap =
        noctune_connect_proto::QUEUE_WINDOW_BEFORE + noctune_connect_proto::QUEUE_WINDOW_AFTER + 1;

    if len <= full_window_cap {
        let cmd = RemotePlaybackCmd::PlayTrackList {
            tracks: tracks.iter().map(track_to_compact).collect(),
            track_ids: Vec::new(),
            manifest_pending: false,
            start_index: clamped_start,
            shuffle,
            smart_shuffle,
            dj_mix,
            context: context.clone(),
            uncensor: uncensor.clone(),
        };
        if serde_json::to_vec(&cmd).is_ok_and(|b| b.len() <= MAX_PLAY_TRACK_LIST_BYTES) {
            return (cmd, None);
        }
    }

    let win_start = clamped_start.saturating_sub(noctune_connect_proto::QUEUE_WINDOW_BEFORE);
    let win_end = (clamped_start + noctune_connect_proto::QUEUE_WINDOW_AFTER + 1).min(len);
    let window_compact: Vec<noctune_connect_proto::CompactTrackMeta> =
        tracks[win_start..win_end].iter().map(track_to_compact).collect();

    if len <= MAX_INLINE_TRACK_IDS {
        let track_ids: Vec<String> = tracks.iter().map(|t| t.id.clone()).collect();
        let cmd = RemotePlaybackCmd::PlayTrackList {
            tracks: window_compact.clone(),
            track_ids,
            manifest_pending: false,
            start_index: clamped_start,
            shuffle,
            smart_shuffle,
            dj_mix,
            context: context.clone(),
            uncensor: uncensor.clone(),
        };
        if serde_json::to_vec(&cmd).is_ok_and(|b| b.len() <= MAX_PLAY_TRACK_LIST_BYTES) {
            return (cmd, None);
        }
    }

    let adj_start = clamped_start.saturating_sub(win_start);
    let mut cmd = RemotePlaybackCmd::PlayTrackList {
        tracks: window_compact.clone(),
        track_ids: Vec::new(),
        manifest_pending: true,
        start_index: adj_start,
        shuffle,
        smart_shuffle,
        dj_mix,
        context: context.clone(),
        uncensor: uncensor.clone(),
    };
    if !serde_json::to_vec(&cmd).is_ok_and(|b| b.len() <= MAX_PLAY_TRACK_LIST_BYTES)
        && let Some(cur) = tracks.get(clamped_start)
    {
        cmd = RemotePlaybackCmd::PlayTrackList {
            tracks: vec![track_to_compact(cur)],
            track_ids: Vec::new(),
            manifest_pending: true,
            start_index: 0,
            shuffle,
            smart_shuffle,
            dj_mix,
            context: context.clone(),
            uncensor,
        };
    }

    let rev = manifest_rev.max(1);
    let active_item_id = (!tracks.is_empty()).then_some((clamped_start + 1) as u64);
    let items: Vec<QueueItemRef> = tracks
        .iter()
        .enumerate()
        .map(|(i, tr)| QueueItemRef {
            queue_item_id: (i + 1) as u64,
            track_id: tr.id.clone(),
        })
        .collect();
    let manifest = noctune_connect_proto::QueueManifest {
        queue_rev: rev,
        items,
        active_item_id,
        shuffle_order: None,
        repeat,
        context,
        ai_injected_ids: Vec::new(),
    };
    let win_tracks = window_compact
        .into_iter()
        .enumerate()
        .map(|(off, tr)| noctune_connect_proto::QueueWindowTrack {
            queue_item_id: (win_start + off + 1) as u64,
            track: tr,
        })
        .collect();
    let mut window = noctune_connect_proto::QueueWindow {
        queue_rev: rev,
        center_item_id: active_item_id,
        tracks: win_tracks,
    };
    let mut center_pos = adj_start.min(window.tracks.len().saturating_sub(1));
    while window.tracks.len() > 1
        && !serde_json::to_vec(&window).is_ok_and(|b| b.len() <= MAX_PLAY_TRACK_LIST_BYTES)
    {
        let dist_left = center_pos;
        let dist_right = window
            .tracks
            .len()
            .saturating_sub(1)
            .saturating_sub(center_pos);
        if dist_right >= dist_left && dist_right > 0 {
            window.tracks.pop();
        } else if center_pos > 0 {
            window.tracks.remove(0);
            center_pos -= 1;
        } else {
            break;
        }
    }
    (cmd, Some((manifest, window)))
}

fn set_initial_current_track_if_empty(st: &mut PlayerUiState, track: &Track) {
    if st.current_track.is_none() {
        st.current_track = Some(track.clone());
        st.duration_secs = track.duration_secs();
        st.position_secs = 0.0;
        st.is_playing = false;
        st.is_buffering = false;
    }
}

fn restore_unshuffled_queue(
    current_queue: &[Track],
    current_index: usize,
    orig: Vec<Track>,
    current_track: Option<&Track>,
    ai_injected_ids: &HashSet<String>,
) -> (Vec<Track>, usize) {
    let mut live_counts: HashMap<&str, usize> = HashMap::new();
    for tr in current_queue {
        *live_counts.entry(tr.id.as_str()).or_insert(0) += 1;
    }

    let mut restored = Vec::with_capacity(orig.len().max(current_queue.len()));
    let mut orig_kept_counts: HashMap<String, usize> = HashMap::new();
    for tr in orig {
        if current_queue.is_empty() {
            restored.push(tr);
        } else if let Some(cnt) = live_counts.get_mut(tr.id.as_str())
            && *cnt > 0
        {
            *cnt -= 1;
            *orig_kept_counts.entry(tr.id.clone()).or_insert(0) += 1;
            restored.push(tr);
        }
    }

    let mut added_before = Vec::new();
    let mut added_after = Vec::new();
    let mut matched_left = orig_kept_counts;
    for (i, tr) in current_queue.iter().enumerate() {
        if let Some(cnt) = matched_left.get_mut(&tr.id)
            && *cnt > 0
        {
            *cnt -= 1;
            continue;
        }
        if ai_injected_ids.contains(&tr.id) {
            continue;
        }
        if current_track.is_some_and(|c| c.id == tr.id) {
            continue;
        }
        if i > current_index {
            added_after.push(tr.clone());
        } else {
            added_before.push(tr.clone());
        }
    }

    let mut cur_pos = if let Some(cur) = current_track {
        if let Some(pos) = restored.iter().position(|t| t.id == cur.id) {
            pos
        } else {
            restored.insert(0, cur.clone());
            0
        }
    } else {
        0
    };

    if !added_after.is_empty() {
        let insert_at = (cur_pos + 1).min(restored.len());
        restored.splice(insert_at..insert_at, added_after);
    }
    if !added_before.is_empty() {
        let shift = added_before.len();
        restored.splice(0..0, added_before);
        cur_pos = cur_pos.saturating_add(shift);
    }

    (restored, cur_pos)
}

fn apply_enqueue_next(state: &RwLock<PlayerUiState>, track: Track) -> (bool, Option<QueueDelta>) {
    let mut st = state.write();
    st.ensure_queue_item_ids_sync();
    let base_rev = st.queue_revision;
    let active_item_id = st.active_queue_item_id();
    let (moved, op) = if st.queue.is_empty() {
        let qid = st.push_queue_track(track.clone());
        st.queue_index = 0;
        set_initial_current_track_if_empty(&mut st, &track);
        (
            false,
            QueueDeltaOp::InsertAfter {
                after_item_id: None,
                items: vec![QueueItemRef {
                    queue_item_id: qid,
                    track_id: track.id,
                }],
            },
        )
    } else {
        let start = (st.queue_index + 1).min(st.queue.len());
        let existing = st.queue[start..].iter().position(|t| t.id == track.id);
        if let Some(rel) = existing {
            let abs = start + rel;
            let pos = (st.queue_index + 1).min(st.queue.len().saturating_sub(1));
            let moved_qid = st.queue_item_ids[abs];
            st.move_queue_track(abs, pos);
            (
                true,
                QueueDeltaOp::MoveAfter {
                    item_id: moved_qid,
                    after_item_id: active_item_id,
                },
            )
        } else {
            let qid = st.insert_queue_track(start, track.clone());
            (
                false,
                QueueDeltaOp::InsertAfter {
                    after_item_id: active_item_id,
                    items: vec![QueueItemRef {
                        queue_item_id: qid,
                        track_id: track.id,
                    }],
                },
            )
        }
    };
    st.queue_revision = st.queue_revision.wrapping_add(1);
    let new_rev = st.queue_revision;
    let delta = (new_rev > base_rev).then_some(QueueDelta {
        base_rev,
        new_rev,
        active_item_id: st.active_queue_item_id(),
        op,
    });
    (moved, delta)
}

pub(crate) fn resolve_remote_play_context(
    keep_rotor: bool,
    current_context: &PlaybackContext,
    st: &crate::PlayerUiState,
) -> PlaybackContext {
    if keep_rotor {
        PlaybackContext::MyWave {
            wave_session_id: st.wave_session_id.clone(),
            seeds: st.wave_seeds.clone(),
            mood_level: st.wave_mood_level,
            energy_level: st.wave_energy_level,
            filters: noctune_connect_proto::WaveFiltersSnapshot {
                incognito: st.wave_incognito,
                ai_reduced: st.wave_ai_reduced,
                allow_explicit: st.wave_allow_explicit,
                child_safe: st.wave_child_safe,
                title: st.wave_title.clone(),
            },
        }
    } else if matches!(current_context, PlaybackContext::MyWave { .. }) {
        PlaybackContext::None
    } else {
        current_context.clone()
    }
}

impl PlayerCore {
    pub(crate) fn send_remote_play_track_list(
        &self,
        tracks: &[Track],
        start_index: usize,
        shuffle: bool,
        smart_shuffle: bool,
        dj_mix: bool,
        context: PlaybackContext,
    ) {
        let (next_rev, repeat) = {
            let st = self.state.read();
            (
                st.queue_revision.saturating_add(1).max(1),
                crate::media_sync::repeat_to_wire(st.repeat),
            )
        };
        let uncensor = Some(self.build_connect_uncensor_policy());
        let (cmd, bulk_opt) = build_remote_play_track_list_with_repeat(
            tracks,
            start_index,
            shuffle,
            smart_shuffle,
            dj_mix,
            context,
            next_rev,
            uncensor,
            repeat,
        );
        self.send_remote_cmd(cmd);
        if let Some((manifest, window)) = bulk_opt {
            self.connect.publish_queue_manifest(manifest, Some(window));
        }
        if !shuffle
            && !smart_shuffle
            && let Some(target) = tracks.get(start_index.min(tracks.len().saturating_sub(1)))
        {
            {
                let mut st = self.state.write();
                st.current_track = Some(target.clone());
                st.duration_secs = target.duration_secs();
                st.position_secs = 0.0;
                st.is_playing = true;
                st.is_buffering = true;
                st.current_cover_path = target
                    .cover_url(300)
                    .and_then(|u| self.cover_map.read().get(&u).cloned());
            }
            self.connect.optimistically_update_remote_clock(|_, now| {
                noctune_connect_proto::PlaybackClock::new(
                    0,
                    now,
                    0.0,
                    noctune_connect_proto::ClockState::Buffering,
                )
            });
            self.tick_wake.notify_one();
        }
    }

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
        self.record_user_action();
        if self.playback_target().is_remote() {
            let ctx = self.active_playback_context.read().clone();
            self.send_remote_play_track_list(&tracks, start_index, false, false, false, ctx);
            if start_position_secs > 0.0 {
                self.send_remote_cmd(RemotePlaybackCmd::Seek {
                    position_ms: (start_position_secs * 1000.0).round() as u64,
                });
            }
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
            st.set_queue_with_fresh_ids(tracks);
            st.queue_index = idx;
            st.queue_revision = st.queue_revision.wrapping_add(1);
        }
        self.publish_connect_queue_manifest();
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
        self.record_user_action();
        if self.playback_target().is_remote() {
            let ctx = self.active_playback_context.read().clone();
            self.send_remote_play_track_list(&tracks, 0, true, false, false, ctx);
            return;
        }
        self.play_queue_shuffled_local(tracks).await;
    }

    pub(crate) async fn play_queue_shuffled_local(self: &Arc<Self>, tracks: Vec<Track>) {
        if tracks.is_empty() {
            return;
        }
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
            self.save_settings_if_persistent(&st.settings);
        }
        self.play_queue_opts_local(tracks, start_idx, false, false)
            .await;
    }

    pub async fn enqueue_next(self: &Arc<Self>, track: Track) {
        self.record_user_action();
        if self.playback_target().is_remote() {
            self.send_remote_cmd(RemotePlaybackCmd::AddToQueue {
                track: track_to_compact(&track),
                next: true,
            });
            self.emit(CoreNotification::Toast("Отправлено в очередь (следующим)".into()));
            return;
        }
        self.enqueue_next_local(track).await;
    }

    pub(crate) async fn enqueue_next_local(self: &Arc<Self>, track: Track) {
        if self.state.read().jam.role == crate::jam::JamRole::Guest {
            self.jam_guest_add_track(track);
            self.emit(CoreNotification::Toast(
                "Трек отправлен в очередь хоста Jam".into(),
            ));
            return;
        }
        let (moved, delta_opt) = apply_enqueue_next(&self.state, track);
        if let Some(delta) = delta_opt {
            self.publish_connect_queue_delta(delta);
            self.publish_connect_queue_window();
        }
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
        self.record_user_action();
        if self.playback_target().is_remote() {
            self.send_remote_cmd(RemotePlaybackCmd::AddToQueue {
                track: track_to_compact(&track),
                next: false,
            });
            self.emit(CoreNotification::Toast("Отправлено в конец очереди".into()));
            return;
        }
        self.enqueue_tail_local(track);
    }

    pub(crate) fn enqueue_tail_local(self: &Arc<Self>, track: Track) {
        if self.state.read().jam.role == crate::jam::JamRole::Guest {
            self.jam_guest_add_track(track);
            self.emit(CoreNotification::Toast(
                "Трек отправлен в очередь хоста Jam".into(),
            ));
            return;
        }
        let (is_next, moved, already_at_tail, in_window, delta_opt) = {
            let mut st = self.state.write();
            st.ensure_queue_item_ids_sync();
            let base_rev = st.queue_revision;
            let was_empty = st.queue.is_empty();
            let start = (st.queue_index + 1).min(st.queue.len());
            let mut moved = false;
            let mut moved_from = None;
            let (target_idx, op) =
                if let Some(rel) = st.queue[start..].iter().position(|t| t.id == track.id) {
                    let abs = start + rel;
                    let target_pos = st.queue.len().saturating_sub(1);
                    if abs == target_pos {
                        (target_pos, None)
                    } else {
                        let moved_qid = st.queue_item_ids[abs];
                        let prev_tail_qid = st.queue_item_ids.get(target_pos).copied();
                        st.move_queue_track(abs, target_pos);
                        moved = true;
                        moved_from = Some(abs);
                        (
                            target_pos,
                            Some(QueueDeltaOp::MoveAfter {
                                item_id: moved_qid,
                                after_item_id: prev_tail_qid,
                            }),
                        )
                    }
                } else {
                    let prev_tail_qid = st.queue_item_ids.last().copied();
                    let qid = st.push_queue_track(track.clone());
                    if was_empty {
                        st.queue_index = 0;
                        set_initial_current_track_if_empty(&mut st, &track);
                    }
                    (
                        st.queue.len().saturating_sub(1),
                        Some(QueueDeltaOp::InsertAfter {
                            after_item_id: prev_tail_qid,
                            items: vec![QueueItemRef {
                                queue_item_id: qid,
                                track_id: track.id,
                            }],
                        }),
                    )
                };
            if let Some(op) = op {
                st.queue_revision = st.queue_revision.wrapping_add(1);
                let new_rev = st.queue_revision;
                let delta = (new_rev > base_rev).then_some(QueueDelta {
                    base_rev,
                    new_rev,
                    active_item_id: st.active_queue_item_id(),
                    op,
                });
                let in_window = !moved
                    && target_idx
                        <= st.queue_index.saturating_add(noctune_connect_proto::QUEUE_WINDOW_AFTER);
                let is_next = (st.queue.len() == st.queue_index + 2)
                    || (moved && moved_from == Some(st.queue_index + 1));
                (is_next, moved, false, in_window, delta)
            } else {
                (false, false, true, false, None)
            }
        };
        if already_at_tail {
            self.emit(CoreNotification::Toast("Уже в конце очереди".into()));
            return;
        }
        if let Some(delta) = delta_opt {
            self.publish_connect_queue_delta(delta);
            if in_window {
                self.publish_connect_queue_window();
            }
        }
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
        if self.guard_jam_guest_transport() {
            return None;
        }
        self.record_user_action();
        if self.playback_target().is_remote() {
            let (removed, qid_opt) = {
                let mut st = self.state.write();
                st.ensure_queue_item_ids_sync();
                if revision.is_some_and(|r| r != st.queue_revision)
                    || index >= st.queue.len()
                    || index == st.queue_index
                {
                    return None;
                }
                let (removed, qid) = st.remove_queue_track(index);
                if index < st.queue_index {
                    st.queue_index -= 1;
                }
                st.queue_revision = st.queue_revision.wrapping_add(1);
                (removed, qid)
            };
            if let Some(queue_item_id) = qid_opt {
                self.send_remote_cmd(RemotePlaybackCmd::RemoveFromQueue { queue_item_id });
            }
            return Some(removed);
        }
        self.remove_queue_item_local(index, revision)
    }

    pub(crate) fn remove_queue_item_local(
        self: &Arc<Self>,
        index: usize,
        revision: Option<u64>,
    ) -> Option<Track> {
        if self.guard_jam_guest_transport() {
            return None;
        }
        let (removed, was_next, delta_opt) = {
            let mut st = self.state.write();
            st.ensure_queue_item_ids_sync();
            if revision.is_some_and(|r| r != st.queue_revision)
                || index >= st.queue.len()
                || index == st.queue_index
            {
                return None;
            }
            let base_rev = st.queue_revision;
            let was_next = index == st.queue_index + 1;
            let (removed, qid_opt) = st.remove_queue_track(index);
            if index < st.queue_index {
                st.queue_index -= 1;
            }
            st.queue_revision = st.queue_revision.wrapping_add(1);
            let new_rev = st.queue_revision;
            let active_item_id = st.active_queue_item_id();
            let delta = qid_opt.filter(|_| new_rev > base_rev).map(|qid| QueueDelta {
                base_rev,
                new_rev,
                active_item_id,
                op: QueueDeltaOp::Remove {
                    item_ids: vec![qid],
                },
            });
            (removed, was_next, delta)
        };
        if let Some(delta) = delta_opt {
            self.publish_connect_queue_delta(delta);
        }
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
        if self.guard_jam_guest_transport() {
            return false;
        }
        self.record_user_action();
        if self.playback_target().is_remote() {
            let cmd_opt = {
                let mut st = self.state.write();
                st.ensure_queue_item_ids_sync();
                let min_idx = st.queue_index + 1;
                if from < min_idx
                    || to < min_idx
                    || from >= st.queue.len()
                    || to >= st.queue.len()
                    || from == to
                {
                    return false;
                }
                let item_id = st.queue_item_ids[from];
                let after_item_id = if to == 0 {
                    None
                } else if to > from {
                    st.queue_item_ids.get(to).copied()
                } else {
                    st.queue_item_ids.get(to - 1).copied()
                };
                st.move_queue_track(from, to);
                st.queue_revision = st.queue_revision.wrapping_add(1);
                Some((item_id, after_item_id))
            };
            if let Some((item_id, after_item_id)) = cmd_opt {
                self.send_remote_cmd(RemotePlaybackCmd::MoveQueueItem {
                    item_id,
                    after_item_id,
                });
                return true;
            }
            return false;
        }
        self.move_queue_item_local(from, to)
    }

    pub(crate) fn move_queue_item_local(self: &Arc<Self>, from: usize, to: usize) -> bool {
        if self.guard_jam_guest_transport() {
            return false;
        }
        let (affects_next, delta_opt) = {
            let mut st = self.state.write();
            st.ensure_queue_item_ids_sync();
            let min_idx = st.queue_index + 1;
            if from < min_idx
                || to < min_idx
                || from >= st.queue.len()
                || to >= st.queue.len()
                || from == to
            {
                return false;
            }
            let base_rev = st.queue_revision;
            let item_id = st.queue_item_ids[from];
            let after_item_id = if to == 0 {
                None
            } else if to > from {
                st.queue_item_ids.get(to).copied()
            } else {
                st.queue_item_ids.get(to - 1).copied()
            };
            st.move_queue_track(from, to);
            st.queue_revision = st.queue_revision.wrapping_add(1);
            let new_rev = st.queue_revision;
            let delta = (new_rev > base_rev).then_some(QueueDelta {
                base_rev,
                new_rev,
                active_item_id: st.active_queue_item_id(),
                op: QueueDeltaOp::MoveAfter {
                    item_id,
                    after_item_id,
                },
            });
            (from == min_idx || to == min_idx, delta)
        };
        if let Some(delta) = delta_opt {
            self.publish_connect_queue_delta(delta);
        }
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
        if self.guard_jam_guest_transport() {
            return;
        }
        self.record_user_action();
        if self.playback_target().is_remote() {
            self.send_remote_cmd(RemotePlaybackCmd::RestoreUpcoming);
            return;
        }
        self.restore_upcoming_queue_local(upcoming);
    }

    pub(crate) fn restore_upcoming_queue_local(self: &Arc<Self>, upcoming: Vec<Track>) {
        if upcoming.is_empty() {
            return;
        }
        if self.guard_jam_guest_transport() {
            return;
        }
        {
            let mut st = self.state.write();
            st.ensure_queue_item_ids_sync();
            let insert_at = (st.queue_index + 1).min(st.queue.len());
            for (offset, tr) in upcoming.into_iter().enumerate() {
                st.insert_queue_track(insert_at + offset, tr);
            }
            st.queue_revision = st.queue_revision.wrapping_add(1);
        }
        self.publish_connect_queue_manifest();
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
        if self.guard_jam_guest_transport() {
            return None;
        }
        self.record_user_action();
        if self.playback_target().is_remote() {
            let removed = {
                let mut st = self.state.write();
                st.ensure_queue_item_ids_sync();
                if expected.is_some_and(|(revision, index)| {
                    st.queue_revision != revision
                        || st.queue_index != index
                        || index.saturating_add(1) >= st.queue.len()
                }) {
                    return None;
                }
                if st.queue.is_empty() {
                    Vec::new()
                } else {
                    let cur = st.queue_index.min(st.queue.len() - 1);
                    let removed = if cur + 1 < st.queue.len() {
                        st.split_off_queue(cur + 1)
                    } else {
                        Vec::new()
                    };
                    st.queue_revision = st.queue_revision.wrapping_add(1);
                    removed
                }
            };
            self.send_remote_cmd(RemotePlaybackCmd::ClearUpcoming);
            return Some(removed);
        }
        self.clear_upcoming_queue_impl_local(expected)
    }

    pub(crate) fn clear_upcoming_queue_impl_local(
        &self,
        expected: Option<(u64, usize)>,
    ) -> Option<Vec<Track>> {
        if self.guard_jam_guest_transport() {
            return None;
        }
        let (removed, exited_wave) = {
            let mut st = self.state.write();
            st.ensure_queue_item_ids_sync();
            if expected.is_some_and(|(revision, index)| {
                st.queue_revision != revision
                    || st.queue_index != index
                    || index.saturating_add(1) >= st.queue.len()
            }) {
                return None;
            }
            if st.queue.is_empty() {
                return Some(Vec::new());
            }
            let cur = st.queue_index.min(st.queue.len() - 1);
            let removed = if cur + 1 < st.queue.len() {
                st.split_off_queue(cur + 1)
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
        if !removed.is_empty() {
            *self.last_cleared_upcoming.write() = Some(removed.clone());
        }
        if exited_wave {
            *self.rotor.write() = None;
        }
        self.publish_connect_queue_manifest();
        self.publish_connect_state();
        self.clear_preload_sync();
        self.broadcast_jam_state_if_host();
        Some(removed)
    }

    pub async fn jump_to_queue_index(self: &Arc<Self>, index: usize) {
        if self.guard_jam_guest_transport() {
            return;
        }
        self.record_user_action();
        if self.playback_target().is_remote() {
            let qid_opt = {
                let mut st = self.state.write();
                st.ensure_queue_item_ids_sync();
                st.queue_item_ids.get(index).copied()
            };
            if let Some(queue_item_id) = qid_opt {
                self.send_remote_cmd(RemotePlaybackCmd::JumpToQueueItem { queue_item_id });
            }
            return;
        }
        self.jump_to_queue_index_local(index).await;
    }

    pub(crate) async fn jump_to_queue_index_local(self: &Arc<Self>, index: usize) {
        if self.guard_jam_guest_transport() {
            return;
        }
        let len = self.state.read().queue.len();
        if index < len {
            let delta_opt = {
                let mut st = self.state.write();
                st.ensure_queue_item_ids_sync();
                let base_rev = st.queue_revision;
                st.queue_index = index;
                st.queue_revision = st.queue_revision.wrapping_add(1);
                let new_rev = st.queue_revision;
                let active_id = st.active_queue_item_id();
                (new_rev > base_rev).then_some(QueueDelta {
                    base_rev,
                    new_rev,
                    active_item_id: active_id,
                    op: QueueDeltaOp::SetActive {
                        active_item_id: active_id,
                    },
                })
            };
            if let Some(delta) = delta_opt {
                self.publish_connect_queue_delta(delta);
            }
            self.play_current_index(true).await;
            self.sync_mobile_browse_tree();
        }
    }


    pub fn set_shuffle(&self, val: bool) {
        if self.guard_jam_guest_transport() {
            return;
        }
        self.record_user_action();
        if self.playback_target().is_remote() {
            self.send_remote_cmd(RemotePlaybackCmd::SetShuffle { shuffle: val });
            return;
        }
        self.set_shuffle_local(val);
    }

    pub(crate) fn set_shuffle_local(&self, val: bool) {
        if self.guard_jam_guest_transport() {
            return;
        }
        {
            let mut st = self.state.write();
            st.shuffle = val;
            if !val {
                st.smart_shuffle = false;
                st.settings.smart_shuffle = false;
            }
            st.settings.shuffle = val;
            self.save_settings_if_persistent(&st.settings);
        }
        self.publish_connect_state();
    }

    /// Spotify-style 3-mode Shuffle cycle: Off -> Shuffle -> Smart Shuffle (AI) -> Off.
    pub async fn cycle_shuffle_mode(self: &Arc<Self>, seed_hint: Option<String>) {
        if self.guard_jam_guest_transport() {
            return;
        }
        self.record_user_action();
        if self.playback_target().is_remote() {
            let hint_num = seed_hint
                .as_deref()
                .and_then(|s| s.parse::<u64>().ok());
            self.send_remote_cmd(RemotePlaybackCmd::CycleShuffle {
                seed_hint: hint_num,
            });
            return;
        }
        self.cycle_shuffle_mode_local(seed_hint).await;
    }

    pub(crate) async fn cycle_shuffle_mode_local(self: &Arc<Self>, seed_hint: Option<String>) {
        if self.guard_jam_guest_transport() {
            return;
        }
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
                    self.save_settings_if_persistent(&st.settings);
                    (!st.queue.is_empty()).then(|| st.queue.clone())
                };
                if let Some(orig) = snapshot_for_restore {
                    let mut guard = self.unshuffled_queue.write();
                    if guard.is_none() {
                        *guard = Some(orig);
                    }
                }
                self.shuffle_upcoming_queue();
                self.publish_connect_queue_manifest();
                self.publish_connect_state();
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
                    self.save_settings_if_persistent(&st.settings);
                    (!st.queue.is_empty()).then(|| st.queue.clone())
                };
                if let Some(orig) = snapshot_for_restore {
                    let mut guard = self.unshuffled_queue.write();
                    if guard.is_none() {
                        *guard = Some(orig);
                    }
                }
                self.publish_connect_state();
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
                    if let Some(orig) = saved_orig
                        && !orig.is_empty()
                    {
                        let (restored, new_idx) = restore_unshuffled_queue(
                            &st.queue,
                            st.queue_index,
                            orig,
                            st.current_track.as_ref(),
                            &st.ai_injected_ids,
                        );
                        st.set_queue_with_fresh_ids(restored);
                        st.queue_index = new_idx;
                        st.queue_revision = st.queue_revision.wrapping_add(1);
                    } else {
                        let cur_idx = st.queue_index;
                        let injected = st.ai_injected_ids.clone();
                        if !injected.is_empty() && cur_idx + 1 < st.queue.len() {
                            st.drain_filter_queue_tail(cur_idx + 1, |t| !injected.contains(&t.id));
                            st.queue_revision = st.queue_revision.wrapping_add(1);
                        }
                    }
                    st.ai_injected_ids.clear();
                    self.save_settings_if_persistent(&st.settings);
                }
                self.publish_connect_queue_manifest();
                self.publish_connect_state();
                self.clear_preload_sync();
                self.broadcast_jam_state_if_host();
                self.maybe_preload_next().await;
                self.emit(CoreNotification::Toast("Перемешивание выключено".into()));
            }
        }
    }

    pub(super) fn shuffle_upcoming_queue(&self) {
        let mut st = self.state.write();
        st.ensure_queue_item_ids_sync();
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
            st.swap_queue_tracks(i, j);
        }
        st.queue_revision = st.queue_revision.wrapping_add(1);
    }

    pub(super) fn track_dedup_key(t: &Track) -> (String, String) {
        let title = t.title.trim().to_lowercase();
        let artist = t.artist_names().trim().to_lowercase();
        (title, artist)
    }

    /// Fetch AI recommendations from Yandex Rotor (or YouTube Music Radio in YT-only mode)
    /// seeded across the ENTIRE queue/playlist and interleave them evenly throughout the
    /// upcoming queue (zero duplicates, zero clumping!).
    pub async fn inject_smart_shuffle_tracks(self: &Arc<Self>, seed_hint: Option<String>) {
        let cli_opt = self.client();
        if cli_opt.is_none() && !self.is_youtube_enabled() {
            return;
        }

        let (
            base_rev,
            started_with_smart_shuffle,
            mut existing_ids,
            mut existing_keys,
            disliked,
            seed_groups,
            yt_seed_tracks,
            target_total_ai,
            existing_ai_upcoming,
            user_upcoming_count,
        ) = {
            let st = self.state.read();
            let base_rev = st.queue_revision;
            let started_with_smart_shuffle = st.smart_shuffle;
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
            let mut yt_seed_tracks: Vec<Track> = Vec::new();
            if let Some(hint) = seed_hint.filter(|h| !h.starts_with("track:yt:")) {
                seed_groups.push(vec![hint]);
            }
            if let Some(ref cur) = st.current_track {
                if !cur.id.starts_with("generative:") {
                    yt_seed_tracks.push(cur.clone());
                }
                if !cur.is_youtube() && !cur.id.starts_with("generative:") {
                    seed_groups.push(vec![format!("track:{}", cur.id)]);
                }
            }
            if !user_upcoming.is_empty() {
                let sample_count = (target_total_ai / 14).clamp(4, 10);
                let step = (user_upcoming.len() / sample_count).max(1);
                let mut used_seed_ids = HashSet::new();
                for tr in user_upcoming.iter().step_by(step).take(sample_count) {
                    if !tr.id.starts_with("generative:") && yt_seed_tracks.len() < 4 {
                        yt_seed_tracks.push((*tr).clone());
                    }
                    if !tr.is_youtube()
                        && !tr.id.starts_with("generative:")
                        && used_seed_ids.insert(tr.id.clone())
                    {
                        seed_groups.push(vec![format!("track:{}", tr.id)]);
                    }
                }
            }
            if seed_groups.is_empty() {
                seed_groups.push(vec!["user:onyourwave".into()]);
            }

            (
                base_rev,
                started_with_smart_shuffle,
                existing_ids,
                existing_keys,
                disliked,
                seed_groups,
                yt_seed_tracks,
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

        let mut raw_tracks = Vec::new();
        if let Some(cli) = cli_opt {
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

            for h in handles {
                if let Ok(tracks) = h.await {
                    raw_tracks.extend(tracks);
                }
            }
        } else {
            // YouTube Music-only Smart Shuffle: pull radio batches from sampled queue tracks in parallel.
            let mut handles = Vec::new();
            if yt_seed_tracks.is_empty() {
                let me = self.clone();
                handles.push(self.rt_handle.spawn(async move {
                    me.fetch_yt_wave_tracks(None, &["user:onyourwave".into()])
                        .await
                }));
            } else {
                for seed_tr in yt_seed_tracks {
                    let me = self.clone();
                    handles.push(self.rt_handle.spawn(async move {
                        me.fetch_yt_wave_tracks(Some(&seed_tr), &[]).await
                    }));
                }
            }
            for h in handles {
                if let Ok(tracks) = h.await {
                    raw_tracks.extend(tracks);
                }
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

        let added_count = {
            let mut st = self.state.write();
            if st.wave_active
                || st.wave_generative_active
                || st.queue_revision != base_rev
                || (started_with_smart_shuffle && !st.smart_shuffle)
                || st.jam.role == crate::jam::JamRole::Guest
            {
                tracing::debug!(
                    base_rev,
                    current_rev = st.queue_revision,
                    started_with_smart_shuffle,
                    smart_shuffle = st.smart_shuffle,
                    wave_active = st.wave_active,
                    wave_generative_active = st.wave_generative_active,
                    "Discarding stale Smart Shuffle injection results"
                );
                return;
            }
            st.ensure_queue_item_ids_sync();
            let cur_idx = st.queue_index.min(st.queue.len().saturating_sub(1));
            let tail: Vec<Track> = if cur_idx + 1 < st.queue.len() {
                st.split_off_queue(cur_idx + 1)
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
            let mut newly_added = 0usize;
            for tr in candidates {
                let key = Self::track_dedup_key(&tr);
                if seen_ids.insert(tr.id.clone()) && seen_keys.insert(key) {
                    st.ai_injected_ids.insert(tr.id.clone());
                    all_ai.push(tr);
                    newly_added += 1;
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

            for tr in merged {
                st.push_queue_track(tr);
            }
            st.queue_revision = st.queue_revision.wrapping_add(1);
            newly_added
        };

        if added_count == 0 {
            return;
        }

        self.publish_connect_queue_manifest();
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
        tracks: Vec<Track>,
        seed_hint: Option<String>,
    ) {
        if tracks.is_empty() {
            return;
        }
        self.record_user_action();
        if self.playback_target().is_remote() {
            let ctx = self.active_playback_context.read().clone();
            self.send_remote_play_track_list(&tracks, 0, true, true, false, ctx);
            return;
        }
        self.play_queue_smart_shuffle_local(tracks, seed_hint).await;
    }

    pub(crate) async fn play_queue_smart_shuffle_local(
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
            self.save_settings_if_persistent(&st.settings);
        }
        self.play_queue_opts_local(tracks, 0, false, false).await;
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
        self.record_user_action();
        if self.playback_target().is_remote() {
            let ctx = {
                let st = self.state.read();
                let cur = self.active_playback_context.read();
                resolve_remote_play_context(keep_rotor, &cur, &st)
            };
            self.send_remote_play_track_list(&tracks, start_index, false, false, false, ctx);
            return;
        }
        self.play_queue_opts_local(tracks, start_index, keep_rotor, allow_smart_shuffle)
            .await;
    }

    pub(crate) async fn play_queue_opts_local(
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
            st.set_queue_with_fresh_ids(tracks);
            st.queue_revision = st.queue_revision.wrapping_add(1);
            let need_smart_shuffle = allow_smart_shuffle && !keep_rotor && st.smart_shuffle;
            if st.shuffle && !keep_rotor && st.queue.len() >= 2 {
                st.swap_queue_tracks(0, idx);
                st.queue_index = 0;
                (true, need_smart_shuffle)
            } else {
                st.queue_index = idx;
                (false, need_smart_shuffle)
            }
        };
        *self.unshuffled_queue.write() = if need_shuffle { orig_for_restore } else { None };
        if need_shuffle {
            self.shuffle_upcoming_queue();
        }
        self.publish_connect_queue_manifest();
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

        // 1. Empty queue inserts at index 0, sets current_track (paused at 0s), and bumps queue_revision
        assert!(!apply_enqueue_next(&state, dummy_track("a")).0);
        {
            let st = state.read();
            assert_eq!(st.queue.len(), 1);
            assert_eq!(st.queue_item_ids.len(), 1);
            assert_eq!(st.queue[0].id, "a");
            assert_eq!(st.current_track.as_ref().map(|t| t.id.as_str()), Some("a"));
            assert!(!st.is_playing);
            assert_eq!(st.position_secs, 0.0);
            assert_eq!(st.queue_index, 0);
            assert_eq!(st.queue_revision, 1);
        }

        // 2. Insert new tracks right after current index
        state.write().push_queue_track(dummy_track("b"));
        state.write().push_queue_track(dummy_track("c"));
        assert!(!apply_enqueue_next(&state, dummy_track("d")).0);
        {
            let st = state.read();
            let ids: Vec<&str> = st.queue.iter().map(|t| t.id.as_str()).collect();
            assert_eq!(ids, vec!["a", "d", "b", "c"]);
            assert_eq!(st.queue_item_ids.len(), 4);
            assert_eq!(st.queue_revision, 2);
        }

        // 3. Re-enqueuing an existing upcoming track moves it to next without duplicating
        assert!(apply_enqueue_next(&state, dummy_track("c")).0);
        {
            let st = state.read();
            let ids: Vec<&str> = st.queue.iter().map(|t| t.id.as_str()).collect();
            assert_eq!(ids, vec!["a", "c", "d", "b"]);
            assert_eq!(st.queue_item_ids.len(), 4);
            assert_eq!(st.queue_revision, 3);
        }
    }

    #[test]
    fn remote_play_context_does_not_leak_my_wave_when_not_keep_rotor() {
        let st = PlayerUiState {
            wave_seeds: vec!["genre:rock".into()],
            wave_title: "Рок".into(),
            ..Default::default()
        };

        let stale_wave = PlaybackContext::MyWave {
            wave_session_id: Some("sid-1".into()),
            seeds: vec!["genre:rock".into()],
            mood_level: 1,
            energy_level: 3,
            filters: noctune_connect_proto::WaveFiltersSnapshot::default(),
        };
        assert_eq!(
            resolve_remote_play_context(false, &stale_wave, &st),
            PlaybackContext::None
        );

        let album_ctx = PlaybackContext::Album {
            album_id: "42".into(),
            title: "Test Album".into(),
        };
        assert_eq!(
            resolve_remote_play_context(false, &album_ctx, &st),
            album_ctx
        );

        assert!(matches!(
            resolve_remote_play_context(true, &album_ctx, &st),
            PlaybackContext::MyWave { .. }
        ));
    }

    #[test]
    fn restore_unshuffled_queue_preserves_ai_current_track_and_user_edits() {
        let orig = vec![dummy_track("a"), dummy_track("b"), dummy_track("c")];

        // 1. AI-injected current_track absent from `orig` stays at queue_index 0 ahead of `orig`
        let ai_cur = dummy_track("ai1");
        let cur_queue = vec![
            dummy_track("b"),
            ai_cur.clone(),
            dummy_track("a"),
            dummy_track("c"),
        ];
        let mut ai_ids = HashSet::new();
        ai_ids.insert("ai1".into());
        let (restored, idx) =
            restore_unshuffled_queue(&cur_queue, 1, orig.clone(), Some(&ai_cur), &ai_ids);
        let ids: Vec<&str> = restored.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["ai1", "a", "b", "c"]);
        assert_eq!(idx, 0);

        // 2. User removal of "b" and addition of "x" after current track are both preserved
        let cur_a = dummy_track("a");
        let edited_queue = vec![
            dummy_track("a"),
            dummy_track("x"),
            dummy_track("ai1"),
            dummy_track("c"),
        ];
        let (restored2, idx2) =
            restore_unshuffled_queue(&edited_queue, 0, orig, Some(&cur_a), &ai_ids);
        let ids2: Vec<&str> = restored2.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids2, vec!["a", "x", "c"]);
        assert_eq!(idx2, 0);
    }

    #[test]
    fn build_remote_play_track_list_with_repeat_propagates_repeat_and_bounds_window() {
        let tracks: Vec<Track> = (0..1200)
            .map(|i| Track {
                id: format!("t{i}"),
                title: format!("{} {i}", "Long".repeat(600)),
                duration_ms: 180_000,
                available: true,
                ..Default::default()
            })
            .collect();
        let (cmd, bulk) = build_remote_play_track_list_with_repeat(
            &tracks,
            600,
            false,
            false,
            false,
            PlaybackContext::None,
            5,
            None,
            noctune_connect_proto::RepeatModeWire::Playlist,
        );
        assert!(serde_json::to_vec(&cmd).unwrap().len() <= 44 * 1024);
        let (manifest, window) = bulk.expect("must emit bulk manifest and window");
        assert_eq!(manifest.repeat, noctune_connect_proto::RepeatModeWire::Playlist);
        assert!(serde_json::to_vec(&window).unwrap().len() <= 44 * 1024 || window.tracks.len() == 1);
        assert!(window.tracks.iter().any(|t| t.queue_item_id == 601));
    }
}
