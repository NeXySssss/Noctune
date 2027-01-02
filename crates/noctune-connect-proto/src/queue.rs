use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};

use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use serde::{Deserialize, Serialize};

use crate::{CHUNK_DATA_MAX, MAX_DECOMPRESSED_BYTES, ProtoError, Result, serde_util};

pub const BULK_ASSEMBLER_MAX_INFLIGHT: usize = 16;
pub const BULK_ASSEMBLER_TTL_MS: i64 = 30_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RepeatModeWire {
    #[default]
    None,
    Playlist,
    Track,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct WaveFiltersSnapshot {
    pub incognito: bool,
    pub ai_reduced: bool,
    pub allow_explicit: bool,
    pub child_safe: bool,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "context_kind", rename_all = "snake_case")]
pub enum PlaybackContext {
    #[default]
    None,
    MyWave {
        wave_session_id: Option<String>,
        seeds: Vec<String>,
        mood_level: u8,
        energy_level: u8,
        filters: WaveFiltersSnapshot,
    },
    Playlist {
        owner_uid: u64,
        kind: u64,
        title: String,
    },
    Album {
        album_id: String,
        title: String,
    },
    Artist {
        artist_id: String,
        title: String,
    },
    Liked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueItemRef {
    pub queue_item_id: u64,
    pub track_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct QueueManifest {
    pub queue_rev: u64,
    pub items: Vec<QueueItemRef>,
    pub active_item_id: Option<u64>,
    pub shuffle_order: Option<Vec<u64>>,
    pub repeat: RepeatModeWire,
    pub context: PlaybackContext,
    pub ai_injected_ids: Vec<String>,
}

impl QueueManifest {
    /// Apply a `QueueDelta` strictly addressing `queue_item_id`.
    /// Rejects if `self.queue_rev != delta.base_rev` so the caller can request a full `QueueManifest`.
    pub fn apply_delta(&mut self, delta: &QueueDelta) -> Result<()> {
        if self.queue_rev != delta.base_rev {
            return Err(ProtoError::QueueRevisionMismatch {
                expected: self.queue_rev,
                actual: delta.base_rev,
            });
        }
        if delta.new_rev <= self.queue_rev {
            return Err(ProtoError::Validation(format!(
                "delta new_rev {} must exceed base_rev {}",
                delta.new_rev, self.queue_rev
            )));
        }

        match &delta.op {
            QueueDeltaOp::InsertAfter {
                after_item_id,
                items,
            } => {
                let insert_pos = match after_item_id {
                    None => 0,
                    Some(id) => {
                        let idx = self
                            .items
                            .iter()
                            .position(|item| item.queue_item_id == *id)
                            .ok_or_else(|| {
                                ProtoError::Validation(format!(
                                    "InsertAfter target queue_item_id {id} not found"
                                ))
                            })?;
                        idx + 1
                    }
                };
                self.items.splice(insert_pos..insert_pos, items.iter().cloned());
                if let Some(order) = &mut self.shuffle_order {
                    let mut existing: HashSet<u64> = order.iter().copied().collect();
                    for item in items {
                        if existing.insert(item.queue_item_id) {
                            order.push(item.queue_item_id);
                        }
                    }
                }
            }
            QueueDeltaOp::Remove { item_ids } => {
                let remove_set: HashSet<u64> = item_ids.iter().copied().collect();
                self.items
                    .retain(|item| !remove_set.contains(&item.queue_item_id));
                if let Some(order) = &mut self.shuffle_order {
                    order.retain(|id| !remove_set.contains(id));
                }
            }
            QueueDeltaOp::MoveAfter {
                item_id,
                after_item_id,
            } => {
                if Some(*item_id) != *after_item_id {
                    let from_idx = self
                        .items
                        .iter()
                        .position(|item| item.queue_item_id == *item_id)
                        .ok_or_else(|| {
                            ProtoError::Validation(format!(
                                "MoveAfter item_id {item_id} not found"
                            ))
                        })?;
                    let target_idx = match after_item_id {
                        None => None,
                        Some(target_id) => {
                            let idx = self
                                .items
                                .iter()
                                .position(|item| item.queue_item_id == *target_id)
                                .ok_or_else(|| {
                                    ProtoError::Validation(format!(
                                        "MoveAfter after_item_id {target_id} not found"
                                    ))
                                })?;
                            Some(idx)
                        }
                    };
                    let moved = self.items.remove(from_idx);
                    let to_idx = match target_idx {
                        None => 0,
                        Some(idx) if from_idx < idx => idx,
                        Some(idx) => idx + 1,
                    };
                    self.items.insert(to_idx, moved);
                }
            }
            QueueDeltaOp::SetActive { .. } => {}
            QueueDeltaOp::SetShuffleOrder { shuffle_order } => {
                self.shuffle_order = shuffle_order.clone();
            }
            QueueDeltaOp::SetRepeat { repeat } => {
                self.repeat = *repeat;
            }
        }

        self.active_item_id = match &delta.op {
            QueueDeltaOp::SetActive { active_item_id } => *active_item_id,
            _ => delta.active_item_id,
        };
        self.queue_rev = delta.new_rev;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct CompactArtistMeta {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct CompactAlbumMeta {
    pub id: String,
    pub title: String,
    pub cover_uri: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct CompactR128 {
    pub i: f32,
    pub tp: f32,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(tag = "source", rename_all = "snake_case")]
pub enum TrackSourceWire {
    #[default]
    Yandex,
    YouTube {
        #[serde(default)]
        video_id: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackOriginWire {
    #[default]
    YmFlac,
    Yt,
    YtFallback,
    YtUncut,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct CompactTrackMeta {
    pub id: String,
    pub title: String,
    pub version: Option<String>,
    pub artists: Vec<CompactArtistMeta>,
    pub albums: Vec<CompactAlbumMeta>,
    pub duration_ms: u64,
    pub cover_uri: Option<String>,
    pub explicit: bool,
    pub available: bool,
    pub r128: Option<CompactR128>,
    pub canonical_track_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<TrackSourceWire>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yt_video_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playback_origin: Option<PlaybackOriginWire>,
}

impl CompactTrackMeta {
    /// Resolve the effective track source from explicit `source`, `yt_video_id`,
    /// or `yt:<video_id>` track ID prefixes while remaining backward-compatible
    /// with legacy Yandex-only payloads.
    pub fn effective_source(&self) -> TrackSourceWire {
        if let Some(source) = &self.source {
            match source {
                TrackSourceWire::YouTube { video_id } if video_id.trim().is_empty() => {}
                TrackSourceWire::YouTube { video_id } => {
                    return TrackSourceWire::YouTube {
                        video_id: video_id.trim().to_string(),
                    };
                }
                TrackSourceWire::Yandex => return TrackSourceWire::Yandex,
            }
        }
        if let Some(vid) = self
            .yt_video_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return TrackSourceWire::YouTube {
                video_id: vid.to_string(),
            };
        }
        if let Some(vid) = self
            .id
            .strip_prefix("yt:")
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return TrackSourceWire::YouTube {
                video_id: vid.to_string(),
            };
        }
        if let Some(vid) = self
            .canonical_track_id
            .strip_prefix("yt:")
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return TrackSourceWire::YouTube {
                video_id: vid.to_string(),
            };
        }
        TrackSourceWire::Yandex
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueueWindowTrack {
    pub queue_item_id: u64,
    pub track: CompactTrackMeta,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct QueueWindow {
    pub queue_rev: u64,
    pub center_item_id: Option<u64>,
    pub tracks: Vec<QueueWindowTrack>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueDelta {
    pub base_rev: u64,
    pub new_rev: u64,
    pub active_item_id: Option<u64>,
    pub op: QueueDeltaOp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum QueueDeltaOp {
    InsertAfter {
        after_item_id: Option<u64>,
        items: Vec<QueueItemRef>,
    },
    Remove {
        item_ids: Vec<u64>,
    },
    MoveAfter {
        item_id: u64,
        after_item_id: Option<u64>,
    },
    SetActive {
        active_item_id: Option<u64>,
    },
    SetShuffleOrder {
        shuffle_order: Option<Vec<u64>>,
    },
    SetRepeat {
        repeat: RepeatModeWire,
    },
}

/// Deflate-compress a `QueueManifest` before E2E encryption.
pub fn encode_manifest_compressed(manifest: &QueueManifest) -> Result<Vec<u8>> {
    let json = serde_json::to_vec(manifest)?;
    if json.len() > MAX_DECOMPRESSED_BYTES {
        return Err(ProtoError::PayloadTooLarge {
            actual: json.len(),
            max: MAX_DECOMPRESSED_BYTES,
        });
    }
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(&json)
        .map_err(|e| ProtoError::Compression(e.to_string()))?;
    encoder
        .finish()
        .map_err(|e| ProtoError::Compression(e.to_string()))
}

/// Deflate-decompress a `QueueManifest` with a strict `MAX_DECOMPRESSED_BYTES` (4 MiB) zip-bomb cap.
pub fn decode_manifest_compressed(compressed: &[u8]) -> Result<QueueManifest> {
    let decoder = DeflateDecoder::new(compressed);
    let mut limited = decoder.take((MAX_DECOMPRESSED_BYTES + 1) as u64);
    let mut out = Vec::new();
    limited
        .read_to_end(&mut out)
        .map_err(|e| ProtoError::Compression(e.to_string()))?;
    if out.len() > MAX_DECOMPRESSED_BYTES {
        return Err(ProtoError::PayloadTooLarge {
            actual: out.len(),
            max: MAX_DECOMPRESSED_BYTES,
        });
    }
    Ok(serde_json::from_slice(&out)?)
}

/// Chunk of a large E2E payload (e.g., compressed `QueueManifest` exceeding 40 KiB).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkChunk {
    pub transfer_id: u64,
    pub rev: u64,
    pub idx: u16,
    pub total: u16,
    #[serde(with = "serde_util::b64_vec")]
    pub data: Vec<u8>,
}

/// Split `payload` into `BulkChunk` pieces of at most `CHUNK_DATA_MAX` (32 KiB) bytes.
pub fn split_into_bulk_chunks(transfer_id: u64, rev: u64, payload: &[u8]) -> Result<Vec<BulkChunk>> {
    if payload.is_empty() {
        return Ok(vec![BulkChunk {
            transfer_id,
            rev,
            idx: 0,
            total: 1,
            data: Vec::new(),
        }]);
    }
    if payload.len() > MAX_DECOMPRESSED_BYTES {
        return Err(ProtoError::PayloadTooLarge {
            actual: payload.len(),
            max: MAX_DECOMPRESSED_BYTES,
        });
    }
    let total_chunks = payload.len().div_ceil(CHUNK_DATA_MAX);
    if total_chunks > u16::MAX as usize {
        return Err(ProtoError::PayloadTooLarge {
            actual: payload.len(),
            max: CHUNK_DATA_MAX * (u16::MAX as usize),
        });
    }
    let total = total_chunks as u16;
    let chunks = payload
        .chunks(CHUNK_DATA_MAX)
        .enumerate()
        .map(|(i, slice)| BulkChunk {
            transfer_id,
            rev,
            idx: i as u16,
            total,
            data: slice.to_vec(),
        })
        .collect();
    Ok(chunks)
}

#[derive(Debug)]
struct InflightTransfer {
    rev: u64,
    total: u16,
    parts: Vec<Option<Vec<u8>>>,
    received: usize,
    total_bytes: usize,
    updated_at_ms: i64,
}

/// Bounded assembler for `BulkChunk` transfers with per-transfer size limits and TTL eviction.
#[derive(Debug)]
pub struct BulkAssembler {
    inflight: HashMap<u64, InflightTransfer>,
    max_inflight: usize,
    ttl_ms: i64,
}

impl Default for BulkAssembler {
    fn default() -> Self {
        Self::new()
    }
}

impl BulkAssembler {
    pub fn new() -> Self {
        Self {
            inflight: HashMap::new(),
            max_inflight: BULK_ASSEMBLER_MAX_INFLIGHT,
            ttl_ms: BULK_ASSEMBLER_TTL_MS,
        }
    }

    pub fn with_limits(max_inflight: usize, ttl_ms: i64) -> Self {
        Self {
            inflight: HashMap::new(),
            max_inflight: max_inflight.max(1),
            ttl_ms: ttl_ms.max(1),
        }
    }

    pub fn prune_expired(&mut self, now_ms: i64) {
        self.inflight
            .retain(|_, entry| now_ms.saturating_sub(entry.updated_at_ms) < self.ttl_ms);
    }

    pub fn push(&mut self, chunk: BulkChunk, now_ms: i64) -> Result<Option<(u64, Vec<u8>)>> {
        self.prune_expired(now_ms);
        let max_chunks = MAX_DECOMPRESSED_BYTES.div_ceil(CHUNK_DATA_MAX);
        if chunk.total == 0 || chunk.idx >= chunk.total || (chunk.total as usize) > max_chunks {
            return Err(ProtoError::Validation(
                "invalid BulkChunk index or total".to_string(),
            ));
        }
        if chunk.total > 1 && chunk.data.is_empty() {
            return Err(ProtoError::Validation(
                "empty BulkChunk data not allowed for multi-chunk transfer".to_string(),
            ));
        }
        if chunk.data.len() > CHUNK_DATA_MAX {
            return Err(ProtoError::PayloadTooLarge {
                actual: chunk.data.len(),
                max: CHUNK_DATA_MAX,
            });
        }

        if !self.inflight.contains_key(&chunk.transfer_id)
            && self.inflight.len() >= self.max_inflight
            && let Some(oldest_id) = self
                .inflight
                .iter()
                .min_by_key(|(_, v)| v.updated_at_ms)
                .map(|(k, _)| *k)
        {
            self.inflight.remove(&oldest_id);
        }

        let transfer_id = chunk.transfer_id;
        let entry = self
            .inflight
            .entry(transfer_id)
            .or_insert_with(|| InflightTransfer {
                rev: chunk.rev,
                total: chunk.total,
                parts: vec![None; chunk.total as usize],
                received: 0,
                total_bytes: 0,
                updated_at_ms: now_ms,
            });

        if entry.total != chunk.total || entry.rev != chunk.rev {
            self.inflight.remove(&transfer_id);
            return Err(ProtoError::Validation(
                "BulkChunk header mismatch for active transfer_id".to_string(),
            ));
        }

        let idx = chunk.idx as usize;
        if entry.parts[idx].is_none() {
            let new_total = entry.total_bytes.saturating_add(chunk.data.len());
            if new_total > MAX_DECOMPRESSED_BYTES {
                self.inflight.remove(&transfer_id);
                return Err(ProtoError::PayloadTooLarge {
                    actual: new_total,
                    max: MAX_DECOMPRESSED_BYTES,
                });
            }
            entry.total_bytes = new_total;
            entry.parts[idx] = Some(chunk.data);
            entry.received += 1;
        }
        entry.updated_at_ms = now_ms;

        if entry.received < entry.total as usize {
            return Ok(None);
        }

        let completed = match self.inflight.remove(&transfer_id) {
            Some(c) => c,
            None => return Ok(None),
        };
        let mut combined = Vec::with_capacity(completed.total_bytes);
        for part in completed.parts.into_iter().flatten() {
            combined.extend_from_slice(&part);
        }
        Ok(Some((completed.rev, combined)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BULK_COMPRESS_THRESHOLD_BYTES;

    #[test]
    fn manifest_2000_tracks_compresses_and_chunks_roundtrip() {
        let items: Vec<QueueItemRef> = (1..=2000u64)
            .map(|id| QueueItemRef {
                queue_item_id: id,
                track_id: format!("track_{}", 10_000_000 + id),
            })
            .collect();

        let manifest = QueueManifest {
            queue_rev: 42,
            items,
            active_item_id: Some(500),
            shuffle_order: Some((1..=2000u64).rev().collect()),
            repeat: RepeatModeWire::Playlist,
            context: PlaybackContext::MyWave {
                wave_session_id: Some("sess-xyz".to_string()),
                seeds: vec!["user:onyourwave".to_string()],
                mood_level: 3,
                energy_level: 4,
                filters: WaveFiltersSnapshot {
                    incognito: false,
                    ai_reduced: false,
                    allow_explicit: true,
                    child_safe: false,
                    title: "Моя волна".to_string(),
                },
            },
            ai_injected_ids: vec!["10000005".to_string()],
        };

        let compressed = encode_manifest_compressed(&manifest).unwrap();
        // Also test BulkChunk splitting on an oversized payload (>40 KiB)
        let synthetic_big = if compressed.len() > BULK_COMPRESS_THRESHOLD_BYTES {
            compressed.clone()
        } else {
            // Confirm roundtrip of compressed first, then verify chunking with 96 KiB buffer
            let decoded = decode_manifest_compressed(&compressed).unwrap();
            assert_eq!(decoded, manifest);
            vec![0xABu8; 96 * 1024]
        };

        let chunks = split_into_bulk_chunks(7, 42, &synthetic_big).unwrap();
        assert!(chunks.len() >= 2);
        let mut assembler = BulkAssembler::new();
        let mut out = None;
        for (i, ch) in chunks.into_iter().rev().enumerate() {
            out = assembler.push(ch, 1000 + i as i64).unwrap();
        }
        let (rev, reassembled) = out.unwrap();
        assert_eq!(rev, 42);
        assert_eq!(reassembled, synthetic_big);
    }

    #[test]
    fn delta_operations_preserve_duplicate_track_ids_by_queue_item_id() {
        let mut manifest = QueueManifest {
            queue_rev: 1,
            items: vec![
                QueueItemRef {
                    queue_item_id: 101,
                    track_id: "dup_track".to_string(),
                },
                QueueItemRef {
                    queue_item_id: 102,
                    track_id: "other_track".to_string(),
                },
                QueueItemRef {
                    queue_item_id: 103,
                    track_id: "dup_track".to_string(),
                },
            ],
            active_item_id: Some(101),
            ..Default::default()
        };

        manifest
            .apply_delta(&QueueDelta {
                base_rev: 1,
                new_rev: 2,
                active_item_id: Some(101),
                op: QueueDeltaOp::MoveAfter {
                    item_id: 103,
                    after_item_id: Some(101),
                },
            })
            .unwrap();
        assert_eq!(
            manifest
                .items
                .iter()
                .map(|x| x.queue_item_id)
                .collect::<Vec<_>>(),
            vec![101, 103, 102]
        );

        manifest
            .apply_delta(&QueueDelta {
                base_rev: 2,
                new_rev: 3,
                active_item_id: Some(103),
                op: QueueDeltaOp::Remove {
                    item_ids: vec![101],
                },
            })
            .unwrap();
        assert_eq!(
            manifest
                .items
                .iter()
                .map(|x| x.queue_item_id)
                .collect::<Vec<_>>(),
            vec![103, 102]
        );

        // Revision mismatch rejected
        let err = manifest
            .apply_delta(&QueueDelta {
                base_rev: 2,
                new_rev: 4,
                active_item_id: Some(103),
                op: QueueDeltaOp::SetRepeat {
                    repeat: RepeatModeWire::Track,
                },
            })
            .unwrap_err();
        assert!(matches!(err, ProtoError::QueueRevisionMismatch { .. }));
    }

    #[test]
    fn zip_bomb_is_rejected_without_oom() {
        // Compress 5 MiB of zeroes -> small deflate stream, must fail MAX_DECOMPRESSED_BYTES (4 MiB)
        let big = vec![0u8; MAX_DECOMPRESSED_BYTES + 1024 * 1024];
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::best());
        enc.write_all(&big).unwrap();
        let compressed = enc.finish().unwrap();

        let err = decode_manifest_compressed(&compressed).unwrap_err();
        assert!(matches!(err, ProtoError::PayloadTooLarge { .. }));
    }

    #[test]
    fn move_after_missing_target_does_not_delete_item() {
        let mut manifest = QueueManifest {
            queue_rev: 1,
            items: vec![
                QueueItemRef {
                    queue_item_id: 1,
                    track_id: "a".to_string(),
                },
                QueueItemRef {
                    queue_item_id: 2,
                    track_id: "b".to_string(),
                },
                QueueItemRef {
                    queue_item_id: 3,
                    track_id: "c".to_string(),
                },
            ],
            active_item_id: Some(1),
            shuffle_order: Some(vec![1, 2]),
            ..Default::default()
        };

        let err = manifest.apply_delta(&QueueDelta {
            base_rev: 1,
            new_rev: 2,
            active_item_id: Some(1),
            op: QueueDeltaOp::MoveAfter {
                item_id: 1,
                after_item_id: Some(999),
            },
        });
        assert!(err.is_err());
        assert_eq!(manifest.queue_rev, 1);
        assert_eq!(
            manifest.items.iter().map(|i| i.queue_item_id).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );

        manifest
            .apply_delta(&QueueDelta {
                base_rev: 1,
                new_rev: 2,
                active_item_id: Some(1),
                op: QueueDeltaOp::MoveAfter {
                    item_id: 1,
                    after_item_id: Some(2),
                },
            })
            .unwrap();
        assert_eq!(
            manifest.items.iter().map(|i| i.queue_item_id).collect::<Vec<_>>(),
            vec![2, 1, 3]
        );

        manifest
            .apply_delta(&QueueDelta {
                base_rev: 2,
                new_rev: 3,
                active_item_id: Some(1),
                op: QueueDeltaOp::InsertAfter {
                    after_item_id: Some(3),
                    items: vec![
                        QueueItemRef {
                            queue_item_id: 3,
                            track_id: "c".to_string(),
                        },
                        QueueItemRef {
                            queue_item_id: 4,
                            track_id: "d".to_string(),
                        },
                        QueueItemRef {
                            queue_item_id: 4,
                            track_id: "d".to_string(),
                        },
                    ],
                },
            })
            .unwrap();
        assert_eq!(manifest.shuffle_order, Some(vec![1, 2, 3, 4]));
    }

    #[test]
    fn bulk_assembler_caps_total_chunks_and_rejects_empty_multichunk() {
        let mut assembler = BulkAssembler::new();
        let max_chunks = MAX_DECOMPRESSED_BYTES.div_ceil(CHUNK_DATA_MAX) as u16;
        assert!(
            assembler
                .push(
                    BulkChunk {
                        transfer_id: 1,
                        rev: 1,
                        idx: 0,
                        total: u16::MAX,
                        data: vec![1],
                    },
                    1000,
                )
                .is_err()
        );
        assert!(
            assembler
                .push(
                    BulkChunk {
                        transfer_id: 2,
                        rev: 1,
                        idx: 0,
                        total: max_chunks + 1,
                        data: vec![1],
                    },
                    1000,
                )
                .is_err()
        );
        assert!(
            assembler
                .push(
                    BulkChunk {
                        transfer_id: 3,
                        rev: 1,
                        idx: 0,
                        total: 2,
                        data: Vec::new(),
                    },
                    1000,
                )
                .is_err()
        );
        assert!(
            assembler
                .push(
                    BulkChunk {
                        transfer_id: 4,
                        rev: 1,
                        idx: 0,
                        total: 1,
                        data: Vec::new(),
                    },
                    1000,
                )
                .unwrap()
                .is_some()
        );
    }
}
