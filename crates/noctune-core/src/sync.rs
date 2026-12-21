//! Zero-cost multi-device cloud synchronization for Noctune listening stats, tags, ratings,
//! Wave presets, library folders, and preferences.
//!
//! Supports two backends behind one unified append-only / lossless merge engine:
//! 1. **WebDAV** (Yandex.Disk preset `https://webdav.yandex.ru` + Nextcloud / OwnCloud / custom)
//! 2. **Nostr NIP-78 (`kind = 30078`)** with end-to-end ChaCha20-Poly1305 encryption & BIP-340
//!    Schnorr signatures across public Nostr relays.

use crate::jam::crypto::NostrEvent;
use crate::{CoreNotification, PlayerCore};
use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD as BASE64, URL_SAFE_NO_PAD as BASE64_URL};
use chacha20poly1305::aead::{Aead, KeyInit, OsRng, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use chrono::{Datelike, TimeZone, Utc};
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use futures_util::{SinkExt, StreamExt};
use k256::elliptic_curve::rand_core::RngCore;
use k256::schnorr::{Signature, SigningKey, VerifyingKey};
use reqwest::{Client, Method, StatusCode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;
use noctune_cache::{
    AppSettings, CloudSyncBackend, CloudSyncConfig, HybridPlaylistRecord, LibraryFolder,
    PlayEventRecord, TrackBookmark, WavePreset,
};

const SYNC_SCHEMA_VERSION: u32 = 1;
const NOSTR_SYNC_KIND: u16 = 30078;
const NOSTR_SYNC_KEY_PREFIX: &str = "NSYNC1-";
const DEFAULT_SYNC_RELAYS: &[&str] = &[
    "wss://relay.primal.net",
    "wss://nos.lol",
    "wss://nostr.mom",
    "wss://relay.snort.social",
    "wss://nostr.bitcoiner.social",
    "wss://offchain.pub",
];
const PROFILE_SLOT: &str = "noctune:profile";
const PROFILE_FILENAME: &str = "profile.json.gz";
const STATS_SLOT_PREFIX: &str = "noctune:stats:";
const STATS_FILE_PREFIX: &str = "stats-";
const STATS_FILE_SUFFIX: &str = ".json.gz";
const MAX_DECOMPRESSED_BYTES: u64 = 16 * 1024 * 1024;
const MAX_NOSTR_CONTENT_BYTES: usize = 58 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CloudSyncStatus {
    pub backend: CloudSyncBackend,
    pub configured: bool,
    pub auto_sync: bool,
    pub syncing: bool,
    pub last_sync_ts: Option<i64>,
    pub last_summary: String,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncOutcome {
    pub events_added_local: usize,
    pub months_uploaded: usize,
    pub total_events: usize,
    pub profile_merged: bool,
    pub profile_uploaded: bool,
}

impl SyncOutcome {
    pub fn summary_ru(&self) -> String {
        let mut parts = Vec::new();
        if self.events_added_local > 0 {
            parts.push(format!("↓ +{} прослуш.", self.events_added_local));
        }
        if self.months_uploaded > 0 {
            parts.push(format!("↑ {} мес.", self.months_uploaded));
        }
        if self.profile_merged {
            parts.push("профиль обновлён".to_string());
        } else if self.profile_uploaded {
            parts.push("профиль сохранён".to_string());
        }
        if parts.is_empty() {
            parts.push("всё актуально".to_string());
        }
        format!("{} • всего {} треков", parts.join(", "), self.total_events)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StatsMonthChunk {
    version: u32,
    month: String,
    events: Vec<PlayEventRecord>,
}

/// Cross-device synced profile: preferences + union-merged personal collections.
/// Strictly excludes machine-local hardware/paths (`local_audio_overrides`, `wled_url`,
/// `ha_url`, `ha_token`, `ha_entity`) and all auth/sync credentials.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct SyncedProfile {
    version: u32,
    updated_at: i64,
    theme_accent: String,
    theme_bg: String,
    layout_mode: noctune_cache::LayoutMode,
    desktop_glass_material: noctune_cache::GlassMaterialMode,
    quality: noctune_api::AudioQuality,
    normalization: bool,
    crossfade_secs: f32,
    eq: noctune_audio::EqSettings,
    holiday_lights: bool,
    holiday_cat_repairs: bool,
    holiday_cat_coat: noctune_cache::settings::CatCoat,
    holiday_tree: bool,
    snow_effect: bool,
    wave_ai_reduced: bool,
    wave_incognito: bool,
    wave_allow_explicit: bool,
    wave_child_safe: bool,
    wave_mood_level: u8,
    wave_energy_level: u8,
    pinned_items: Vec<String>,
    custom_names: HashMap<String, String>,
    folders: Vec<LibraryFolder>,
    wave_presets: Vec<WavePreset>,
    track_tags: HashMap<String, Vec<String>>,
    track_ratings: HashMap<String, u8>,
    bookmarks: Vec<TrackBookmark>,
    blocked_tracks: Vec<String>,
    blocked_artists: Vec<String>,
    prefer_original_tracks: bool,
    uncensor_manifest_urls: Vec<String>,
    yt_enabled: bool,
    yt_auto_fallback: bool,
    yt_auto_uncensor: bool,
    yt_unified_search: bool,
    yt_super_wave_percent: u8,
    yt_use_lan_gateway: bool,
    hybrid_playlists: Vec<HybridPlaylistRecord>,
}

impl Default for SyncedProfile {
    fn default() -> Self {
        let s = AppSettings::default();
        Self {
            version: SYNC_SCHEMA_VERSION,
            updated_at: 0,
            theme_accent: s.theme_accent,
            theme_bg: s.theme_bg,
            layout_mode: s.layout_mode,
            desktop_glass_material: s.desktop_glass_material,
            quality: s.quality,
            normalization: s.normalization,
            crossfade_secs: s.crossfade_secs,
            eq: s.eq,
            holiday_lights: s.holiday_lights,
            holiday_cat_repairs: s.holiday_cat_repairs,
            holiday_cat_coat: s.holiday_cat_coat,
            holiday_tree: s.holiday_tree,
            snow_effect: s.snow_effect,
            wave_ai_reduced: s.wave_ai_reduced,
            wave_incognito: s.wave_incognito,
            wave_allow_explicit: s.wave_allow_explicit,
            wave_child_safe: s.wave_child_safe,
            wave_mood_level: s.wave_mood_level,
            wave_energy_level: s.wave_energy_level,
            pinned_items: Vec::new(),
            custom_names: HashMap::new(),
            folders: Vec::new(),
            wave_presets: Vec::new(),
            track_tags: HashMap::new(),
            track_ratings: HashMap::new(),
            bookmarks: Vec::new(),
            blocked_tracks: Vec::new(),
            blocked_artists: Vec::new(),
            prefer_original_tracks: false,
            uncensor_manifest_urls: Vec::new(),
            yt_enabled: s.yt_music.enabled,
            yt_auto_fallback: s.yt_music.auto_fallback,
            yt_auto_uncensor: s.yt_music.auto_uncensor,
            yt_unified_search: s.yt_music.unified_search,
            yt_super_wave_percent: s.yt_music.super_wave_yt_percent,
            yt_use_lan_gateway: s.yt_music.use_lan_gateway,
            hybrid_playlists: Vec::new(),
        }
    }
}

impl SyncedProfile {
    fn from_local(
        s: &AppSettings,
        tags: HashMap<String, Vec<String>>,
        ratings: HashMap<String, u8>,
        mut hybrid_playlists: Vec<HybridPlaylistRecord>,
        updated_at: i64,
    ) -> Self {
        hybrid_playlists.sort_by(|a, b| a.id.cmp(&b.id));
        Self {
            version: SYNC_SCHEMA_VERSION,
            updated_at,
            theme_accent: s.theme_accent.clone(),
            theme_bg: s.theme_bg.clone(),
            layout_mode: s.layout_mode,
            desktop_glass_material: s.desktop_glass_material,
            quality: s.quality,
            normalization: s.normalization,
            crossfade_secs: s.crossfade_secs,
            eq: s.eq.clone(),
            holiday_lights: s.holiday_lights,
            holiday_cat_repairs: s.holiday_cat_repairs,
            holiday_cat_coat: s.holiday_cat_coat,
            holiday_tree: s.holiday_tree,
            snow_effect: s.snow_effect,
            wave_ai_reduced: s.wave_ai_reduced,
            wave_incognito: s.wave_incognito,
            wave_allow_explicit: s.wave_allow_explicit,
            wave_child_safe: s.wave_child_safe,
            wave_mood_level: s.wave_mood_level,
            wave_energy_level: s.wave_energy_level,
            pinned_items: s.pinned_items.clone(),
            custom_names: s.custom_names.clone(),
            folders: s.folders.clone(),
            wave_presets: s.wave_presets.clone(),
            track_tags: tags,
            track_ratings: ratings,
            bookmarks: s.modules.bookmarks.clone(),
            blocked_tracks: s.modules.blocked_tracks.clone(),
            blocked_artists: s.modules.blocked_artists.clone(),
            prefer_original_tracks: s.modules.prefer_original_tracks,
            uncensor_manifest_urls: s.modules.uncensor_manifest_urls.clone(),
            yt_enabled: s.yt_music.enabled,
            yt_auto_fallback: s.yt_music.auto_fallback,
            yt_auto_uncensor: s.yt_music.auto_uncensor,
            yt_unified_search: s.yt_music.unified_search,
            yt_super_wave_percent: s.yt_music.super_wave_yt_percent,
            yt_use_lan_gateway: s.yt_music.use_lan_gateway,
            hybrid_playlists,
        }
    }

    /// Merge remote profile into local profile.
    /// Collections use lossless set/ID union; scalar preferences adopt remote when `remote.updated_at > local.updated_at`.
    /// Returns `(merged, local_changed, remote_needs_push)`.
    #[cfg(test)]
    fn merge_with(local: &Self, remote: &Self) -> (Self, bool, bool) {
        Self::merge_for_platform(local, remote, false)
    }

    /// Platform-aware profile merge.
    /// On mobile, `quality` and `normalization` are strictly device-local:
    /// mobile neither adopts desktop's cloud values nor overwrites them in the cloud.
    #[cfg(test)]
    fn merge_for_platform(local: &Self, remote: &Self, is_mobile: bool) -> (Self, bool, bool) {
        Self::merge_for_policy(local, remote, is_mobile, is_mobile)
    }

    fn merge_for_policy(
        local: &Self,
        remote: &Self,
        is_mobile: bool,
        preserve_local_quality: bool,
    ) -> (Self, bool, bool) {
        let local_owned;
        let effective_local = if is_mobile || preserve_local_quality {
            let mut copy = local.clone();
            copy.quality = remote.quality;
            if is_mobile {
                copy.normalization = remote.normalization;
            }
            local_owned = copy;
            &local_owned
        } else {
            local
        };
        let adopt_remote_scalars = remote.updated_at > effective_local.updated_at;
        let mut merged = if adopt_remote_scalars {
            remote.clone()
        } else {
            effective_local.clone()
        };
        merged.version = SYNC_SCHEMA_VERSION;
        merged.updated_at = effective_local.updated_at.max(remote.updated_at);

        // Union pinned items (preserving order)
        merged.pinned_items = merge_string_vec(&effective_local.pinned_items, &remote.pinned_items);
        // Merge custom names (newer wins on conflict, preserve disjoint entries)
        merged.custom_names = if adopt_remote_scalars {
            let mut m = effective_local.custom_names.clone();
            m.extend(remote.custom_names.clone());
            m
        } else {
            let mut m = remote.custom_names.clone();
            m.extend(effective_local.custom_names.clone());
            m
        };
        // Union folders by id (and union their item lists)
        merged.folders = merge_folders(&effective_local.folders, &remote.folders);
        // Union wave presets by id
        merged.wave_presets = merge_wave_presets(&effective_local.wave_presets, &remote.wave_presets);
        // Union tags per track (sorted & deduped)
        merged.track_tags = merge_tags(&effective_local.track_tags, &remote.track_tags);
        // Merge ratings (preserve both devices' ratings; newer wins on same track_id)
        merged.track_ratings = if adopt_remote_scalars {
            let mut r = effective_local.track_ratings.clone();
            r.extend(remote.track_ratings.clone());
            r
        } else {
            let mut r = remote.track_ratings.clone();
            r.extend(effective_local.track_ratings.clone());
            r
        };
        // Union bookmarks by id
        merged.bookmarks = merge_bookmarks(&effective_local.bookmarks, &remote.bookmarks);
        // Union trashbin lists & uncensor lists
        merged.blocked_tracks = merge_string_vec(&effective_local.blocked_tracks, &remote.blocked_tracks);
        merged.blocked_artists = merge_string_vec(&effective_local.blocked_artists, &remote.blocked_artists);
        merged.uncensor_manifest_urls =
            merge_string_vec(&effective_local.uncensor_manifest_urls, &remote.uncensor_manifest_urls);
        // LWW/union merge hybrid playlists by id + updated_at
        merged.hybrid_playlists =
            merge_hybrid_playlists(&effective_local.hybrid_playlists, &remote.hybrid_playlists);

        let local_changed = !profiles_content_eq(effective_local, &merged);
        let remote_needs_push = !profiles_content_eq(remote, &merged);
        (merged, local_changed, remote_needs_push)
    }

    #[cfg(test)]
    fn apply_to_settings_for_platform(&self, s: &mut AppSettings, is_mobile: bool) {
        self.apply_to_settings_with_policy(s, is_mobile, is_mobile);
    }

    fn apply_to_settings_with_policy(
        &self,
        s: &mut AppSettings,
        is_mobile: bool,
        preserve_local_quality: bool,
    ) {
        s.theme_accent = self.theme_accent.clone();
        s.theme_bg = self.theme_bg.clone();
        if !is_mobile {
            s.layout_mode = self.layout_mode;
            s.desktop_glass_material = self.desktop_glass_material;
        } else if self.layout_mode != noctune_cache::LayoutMode::LiquidGlass {
            s.layout_mode = self.layout_mode;
        }
        // Audio quality & loudness normalization are device-local on mobile (and quality is
        // device-local when locked via `PlayerCoreOptions::locked_quality`) so desktop's
        // FLAC / -14 LUFS defaults never overwrite local device policy via Cloud Sync.
        if !is_mobile && !preserve_local_quality {
            s.quality = self.quality;
        }
        if !is_mobile {
            s.normalization = self.normalization;
        }
        s.crossfade_secs = self.crossfade_secs;
        s.eq = self.eq.clone();
        s.holiday_lights = self.holiday_lights;
        s.holiday_cat_repairs = self.holiday_cat_repairs;
        s.holiday_cat_coat = self.holiday_cat_coat;
        s.holiday_tree = self.holiday_tree;
        s.snow_effect = self.snow_effect;
        s.wave_ai_reduced = self.wave_ai_reduced;
        s.wave_incognito = self.wave_incognito;
        s.wave_allow_explicit = self.wave_allow_explicit;
        s.wave_child_safe = self.wave_child_safe;
        s.wave_mood_level = self.wave_mood_level;
        s.wave_energy_level = self.wave_energy_level;
        s.pinned_items = self.pinned_items.clone();
        s.custom_names = self.custom_names.clone();
        s.folders = self.folders.clone();
        s.wave_presets = self.wave_presets.clone();
        s.modules.bookmarks = self.bookmarks.clone();
        s.modules.blocked_tracks = self.blocked_tracks.clone();
        s.modules.blocked_artists = self.blocked_artists.clone();
        s.modules.prefer_original_tracks = self.prefer_original_tracks;
        s.modules.uncensor_manifest_urls = self.uncensor_manifest_urls.clone();
        // Sync non-local YouTube Music preferences; keep `proxy_url`,
        // `lan_gateway_host_enabled`, `lan_gateway_port`, `yt_dlp_fallback`,
        // `cookie_header`, and `oauth_token` strictly device-local.
        s.yt_music.enabled = self.yt_enabled;
        s.yt_music.auto_fallback = self.yt_auto_fallback;
        s.yt_music.auto_uncensor = self.yt_auto_uncensor;
        s.yt_music.unified_search = self.yt_unified_search;
        s.yt_music.super_wave_yt_percent = self.yt_super_wave_percent.min(100);
        s.yt_music.use_lan_gateway = self.yt_use_lan_gateway;
    }
}

fn profiles_content_eq(a: &SyncedProfile, b: &SyncedProfile) -> bool {
    let norm = |p: &SyncedProfile| -> String {
        let mut c = p.clone();
        c.updated_at = 0;
        c.hybrid_playlists.sort_by(|x, y| x.id.cmp(&y.id));
        serde_json::to_string(&c).unwrap_or_default()
    };
    norm(a) == norm(b)
}

fn merge_hybrid_playlists(
    primary: &[HybridPlaylistRecord],
    secondary: &[HybridPlaylistRecord],
) -> Vec<HybridPlaylistRecord> {
    let mut by_id: HashMap<String, HybridPlaylistRecord> = HashMap::new();
    for rec in primary.iter().chain(secondary.iter()) {
        if rec.id.trim().is_empty() {
            continue;
        }
        by_id
            .entry(rec.id.clone())
            .and_modify(|cur| {
                if rec.updated_at > cur.updated_at {
                    *cur = rec.clone();
                } else if rec.updated_at == cur.updated_at && rec.tracks.len() > cur.tracks.len() {
                    let mut seen: HashSet<String> =
                        cur.tracks.iter().map(|t| t.id.clone()).collect();
                    for t in &rec.tracks {
                        if seen.insert(t.id.clone()) {
                            cur.tracks.push(t.clone());
                        }
                    }
                }
            })
            .or_insert_with(|| rec.clone());
    }
    let mut out: Vec<HybridPlaylistRecord> = by_id.into_values().collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

fn merge_string_vec(primary: &[String], secondary: &[String]) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for item in primary.iter().chain(secondary.iter()) {
        let trimmed = item.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
            out.push(trimmed.to_string());
        }
    }
    out
}

fn merge_folders(primary: &[LibraryFolder], secondary: &[LibraryFolder]) -> Vec<LibraryFolder> {
    let mut out: Vec<LibraryFolder> = primary.to_vec();
    for f in secondary {
        if let Some(existing) = out.iter_mut().find(|e| e.id == f.id) {
            existing.items = merge_string_vec(&existing.items, &f.items);
        } else {
            out.push(f.clone());
        }
    }
    out
}

fn merge_wave_presets(primary: &[WavePreset], secondary: &[WavePreset]) -> Vec<WavePreset> {
    let mut out: Vec<WavePreset> = primary.to_vec();
    for p in secondary {
        let exists = out
            .iter()
            .any(|e| e.id == p.id || (e.seeds == p.seeds && e.name.eq_ignore_ascii_case(&p.name)));
        if !exists {
            out.push(p.clone());
        }
    }
    out
}

fn merge_tags(
    a: &HashMap<String, Vec<String>>,
    b: &HashMap<String, Vec<String>>,
) -> HashMap<String, Vec<String>> {
    let mut out = a.clone();
    for (tid, list) in b {
        let entry = out.entry(tid.clone()).or_default();
        for tag in list {
            let trimmed = tag.trim();
            if !trimmed.is_empty() && !entry.iter().any(|t| t == trimmed) {
                entry.push(trimmed.to_string());
            }
        }
        entry.sort();
    }
    out
}

fn merge_bookmarks(primary: &[TrackBookmark], secondary: &[TrackBookmark]) -> Vec<TrackBookmark> {
    let mut out: Vec<TrackBookmark> = primary.to_vec();
    for bm in secondary {
        if !out.iter().any(|e| e.id == bm.id) {
            out.push(bm.clone());
        }
    }
    out
}

/// Convert Unix timestamp (seconds) into UTC month bucket key `"YYYY-MM"`.
pub fn month_key_for_ts(ts: i64) -> String {
    let dt = Utc
        .timestamp_opt(ts, 0)
        .single()
        .unwrap_or_else(Utc::now);
    format!("{:04}-{:02}", dt.year(), dt.month())
}

fn is_valid_month_key(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() == 7
        && bytes[4] == b'-'
        && bytes[0..4].iter().all(u8::is_ascii_digit)
        && bytes[5..7].iter().all(u8::is_ascii_digit)
}

fn group_events_by_month(events: &[PlayEventRecord]) -> BTreeMap<String, Vec<PlayEventRecord>> {
    let mut map: BTreeMap<String, Vec<PlayEventRecord>> = BTreeMap::new();
    for ev in events {
        if ev.track_id.trim().is_empty() || ev.played_at <= 0 {
            continue;
        }
        map.entry(month_key_for_ts(ev.played_at))
            .or_default()
            .push(ev.clone());
    }
    map
}

/// Pure CRDT set-union merge for a monthly play-events chunk keyed by `(track_id, played_at)`.
/// Returns `(merged_sorted, added_to_local, remote_needs_upload)`.
fn merge_event_lists(
    local: &[PlayEventRecord],
    remote: &[PlayEventRecord],
) -> (Vec<PlayEventRecord>, usize, bool) {
    let mut merged: HashMap<(String, i64), PlayEventRecord> = HashMap::new();
    let mut local_keys: HashSet<(String, i64)> = HashSet::new();
    let mut remote_keys: HashSet<(String, i64)> = HashSet::new();

    for ev in local {
        if ev.track_id.trim().is_empty() || ev.played_at <= 0 {
            continue;
        }
        let key = (ev.track_id.clone(), ev.played_at);
        local_keys.insert(key.clone());
        merged.entry(key).or_insert_with(|| ev.clone());
    }

    let mut added_to_local = 0usize;
    for ev in remote {
        if ev.track_id.trim().is_empty() || ev.played_at <= 0 {
            continue;
        }
        let key = (ev.track_id.clone(), ev.played_at);
        remote_keys.insert(key.clone());
        if !local_keys.contains(&key) {
            added_to_local += 1;
        }
        merged
            .entry(key)
            .and_modify(|cur| {
                if cur.bpm.is_none() && ev.bpm.is_some() {
                    cur.bpm = ev.bpm;
                }
                if ev.played_secs > cur.played_secs {
                    cur.played_secs = ev.played_secs;
                }
            })
            .or_insert_with(|| ev.clone());
    }

    let remote_needs_upload = local_keys.iter().any(|k| !remote_keys.contains(k));
    let mut list: Vec<PlayEventRecord> = merged.into_values().collect();
    list.sort_by(|a, b| a.played_at.cmp(&b.played_at).then_with(|| a.track_id.cmp(&b.track_id)));
    (list, added_to_local, remote_needs_upload)
}

fn gzip_encode_json<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    let json = serde_json::to_vec(value)?;
    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
    enc.write_all(&json)?;
    Ok(enc.finish()?)
}

fn gzip_decode_json<T: for<'de> Deserialize<'de>>(bytes: &[u8]) -> Result<T> {
    let dec = GzDecoder::new(bytes);
    let mut limited = dec.take(MAX_DECOMPRESSED_BYTES + 1);
    let mut raw = Vec::new();
    limited.read_to_end(&mut raw)?;
    if raw.len() as u64 > MAX_DECOMPRESSED_BYTES {
        bail!("Слишком большой файл синхронизации (> 16 МБ)");
    }
    Ok(serde_json::from_slice(&raw)?)
}

// ─────────────────────────── WebDAV Transport ───────────────────────────

fn normalize_webdav_base(raw_url: &str, remote_dir: &str) -> Result<(String, Vec<String>)> {
    let trimmed = raw_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        bail!("Укажи адрес WebDAV-сервера");
    }
    let base = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    let dir_segments: Vec<String> = remote_dir
        .split('/')
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "." && *s != "..")
        .map(ToString::to_string)
        .collect();
    let dir_segments = if dir_segments.is_empty() {
        vec!["NoctuneSync".to_string()]
    } else {
        dir_segments
    };
    Ok((base, dir_segments))
}

fn encode_path_segment(seg: &str) -> String {
    let mut out = String::with_capacity(seg.len());
    for b in seg.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn parse_webdav_propfind_filenames(xml: &str) -> Vec<String> {
    let lower = xml.to_ascii_lowercase();
    let mut names = Vec::new();
    let mut pos = 0usize;
    while let Some(rel_open) = lower[pos..].find('<') {
        let open = pos + rel_open;
        let Some(rel_gt) = lower[open..].find('>') else {
            break;
        };
        let gt = open + rel_gt;
        let tag_inner = lower[open + 1..gt].trim();
        let is_href_open = !tag_inner.starts_with('/')
            && !tag_inner.ends_with('/')
            && (tag_inner == "href"
                || tag_inner.ends_with(":href")
                || tag_inner.starts_with("href ")
                || tag_inner.contains(":href "));
        if is_href_open {
            let content_start = gt + 1;
            if let Some(rel_close) = lower[content_start..].find("</") {
                let raw_href = xml[content_start..content_start + rel_close].trim();
                let cleaned = raw_href.trim_end_matches('/');
                if let Some(last) = cleaned.rsplit('/').next()
                    && !last.is_empty()
                    && !names.iter().any(|n| n == last)
                {
                    names.push(last.to_string());
                }
                pos = content_start + rel_close;
                continue;
            }
        }
        pos = gt + 1;
    }
    names
}

struct WebDavClient {
    http: Client,
    base_url: String,
    dir_segments: Vec<String>,
    username: String,
    password: String,
}

impl WebDavClient {
    fn from_config(cfg: &CloudSyncConfig) -> Result<Self> {
        let (base_url, dir_segments) =
            normalize_webdav_base(&cfg.webdav_url, &cfg.webdav_remote_dir)?;
        let username = cfg.webdav_username.trim().to_string();
        if username.is_empty() || cfg.webdav_password.is_empty() {
            bail!("Укажи логин и пароль приложения");
        }
        let http = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .user_agent(format!("Noctune/{}", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self {
            http,
            base_url,
            dir_segments,
            username,
            password: cfg.webdav_password.clone(),
        })
    }

    fn dir_url(&self) -> String {
        let mut url = self.base_url.clone();
        for seg in &self.dir_segments {
            url.push('/');
            url.push_str(&encode_path_segment(seg));
        }
        url
    }

    fn file_url(&self, filename: &str) -> String {
        format!("{}/{}", self.dir_url(), encode_path_segment(filename))
    }

    fn auth_error_hint(&self, status: StatusCode) -> anyhow::Error {
        if status == StatusCode::PAYMENT_REQUIRED {
            if self.base_url.to_ascii_lowercase().contains("yandex") {
                anyhow!(
                    "Яндекс.Диск закрыл WebDAV для бесплатного тарифа (нужен Яндекс 360). Переключись на режим «По ключу» или используй Koofr / Nextcloud"
                )
            } else {
                anyhow!("Облачный сервер требует платный тариф")
            }
        } else if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            if self.base_url.to_ascii_lowercase().contains("yandex") {
                anyhow!(
                    "Яндекс.Диск отклонил вход. Нужен отдельный «Пароль приложения → Файлы» из id.yandex.ru, а не обычный пароль"
                )
            } else {
                anyhow!("Сервер отклонил вход — проверь логин и пароль")
            }
        } else {
            anyhow!("Сервер вернул ошибку ({status})")
        }
    }

    async fn ensure_dir(&self) -> Result<()> {
        let mkcol = Method::from_bytes(b"MKCOL")?;
        let mut cur = self.base_url.clone();
        for seg in &self.dir_segments {
            cur.push('/');
            cur.push_str(&encode_path_segment(seg));
            let resp = self
                .http
                .request(mkcol.clone(), &cur)
                .basic_auth(&self.username, Some(&self.password))
                .send()
                .await
                .context("Не удалось подключиться к WebDAV-серверу")?;
            let st = resp.status();
            if st == StatusCode::CREATED
                || st == StatusCode::OK
                || st == StatusCode::NO_CONTENT
                || st == StatusCode::METHOD_NOT_ALLOWED
                || st == StatusCode::MOVED_PERMANENTLY
            {
                continue;
            }
            if st == StatusCode::UNAUTHORIZED
                || st == StatusCode::FORBIDDEN
                || st == StatusCode::PAYMENT_REQUIRED
            {
                return Err(self.auth_error_hint(st));
            }
            // Some WebDAV servers return 409/400 on existing collections; verify via PROPFIND below
        }
        Ok(())
    }

    async fn list_files(&self) -> Result<Vec<String>> {
        let propfind = Method::from_bytes(b"PROPFIND")?;
        let url = format!("{}/", self.dir_url());
        let body = r#"<?xml version="1.0" encoding="utf-8"?><d:propfind xmlns:d="DAV:"><d:prop><d:resourcetype/></d:prop></d:propfind>"#;
        let resp = self
            .http
            .request(propfind, &url)
            .basic_auth(&self.username, Some(&self.password))
            .header("Depth", "1")
            .header("Content-Type", "application/xml; charset=utf-8")
            .body(body)
            .send()
            .await
            .context("Ошибка запроса списка файлов WebDAV")?;
        let st = resp.status();
        if st == StatusCode::UNAUTHORIZED || st == StatusCode::FORBIDDEN {
            return Err(self.auth_error_hint(st));
        }
        if !st.is_success() && st.as_u16() != 207 {
            return Err(self.auth_error_hint(st));
        }
        let xml = resp.text().await.unwrap_or_default();
        Ok(parse_webdav_propfind_filenames(&xml))
    }

    async fn get_bytes(&self, filename: &str) -> Result<Option<Vec<u8>>> {
        let resp = self
            .http
            .get(self.file_url(filename))
            .basic_auth(&self.username, Some(&self.password))
            .send()
            .await
            .with_context(|| format!("Не удалось скачать {filename} с WebDAV"))?;
        let st = resp.status();
        if st == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !st.is_success() {
            return Err(self.auth_error_hint(st));
        }
        Ok(Some(resp.bytes().await?.to_vec()))
    }

    async fn put_bytes(&self, filename: &str, data: Vec<u8>) -> Result<()> {
        let resp = self
            .http
            .put(self.file_url(filename))
            .basic_auth(&self.username, Some(&self.password))
            .header("Content-Type", "application/gzip")
            .body(data)
            .send()
            .await
            .with_context(|| format!("Не удалось загрузить {filename} на WebDAV"))?;
        let st = resp.status();
        if !st.is_success() {
            return Err(self.auth_error_hint(st));
        }
        Ok(())
    }

    async fn test_connection(&self) -> Result<String> {
        self.ensure_dir().await?;
        let files = self.list_files().await?;
        let month_count = files
            .iter()
            .filter(|f| f.starts_with(STATS_FILE_PREFIX) && f.ends_with(STATS_FILE_SUFFIX))
            .count();
        Ok(format!(
            "Подключение работает ({}) • в облаке {} мес. истории",
            self.dir_segments.join("/"),
            month_count
        ))
    }
}

// ─────────────────────────── Nostr NIP-78 E2EE Transport ───────────────────────────

/// Generates a fresh 256-bit Sync Key formatted as `NSYNC1-<base64url>`.
pub fn generate_nostr_sync_key() -> String {
    let mut secret = [0u8; 32];
    OsRng.fill_bytes(&mut secret);
    format!("{NOSTR_SYNC_KEY_PREFIX}{}", BASE64_URL.encode(secret))
}

struct SyncCrypto {
    aead_key: [u8; 32],
    signing_key: SigningKey,
    pubkey_hex: String,
}

impl SyncCrypto {
    fn from_sync_key(raw_key: &str) -> Result<Self> {
        let trimmed = raw_key.trim();
        if trimmed.is_empty() {
            bail!("Укажи или создай ключ синхронизации");
        }
        let secret_bytes = if let Some(b64) = trimmed.strip_prefix(NOSTR_SYNC_KEY_PREFIX) {
            let decoded = BASE64_URL
                .decode(b64.trim())
                .context("Неверный формат ключа синхронизации")?;
            if decoded.len() < 16 {
                bail!("Ключ синхронизации слишком короткий");
            }
            decoded
        } else if trimmed.len() >= 12 {
            // Also accept custom user passphrase (>= 12 chars)
            trimmed.as_bytes().to_vec()
        } else {
            bail!("Ключ должен быть не короче 12 символов");
        };

        let mut sk_hasher = Sha256::new();
        sk_hasher.update(b"noctune-sync-nostr-sk-v1:");
        sk_hasher.update(&secret_bytes);
        let sk_digest = sk_hasher.finalize();
        let signing_key = SigningKey::from_bytes(&sk_digest)
            .map_err(|_| anyhow!("Не удалось обработать ключ синхронизации"))?;
        let pubkey_hex = hex::encode(signing_key.verifying_key().to_bytes());

        let mut aead_hasher = Sha256::new();
        aead_hasher.update(b"noctune-sync-aead-v1:");
        aead_hasher.update(&secret_bytes);
        let aead_digest = aead_hasher.finalize();
        let mut aead_key = [0u8; 32];
        aead_key.copy_from_slice(&aead_digest);

        Ok(Self {
            aead_key,
            signing_key,
            pubkey_hex,
        })
    }

    fn seal_slot(&self, d_tag: &str, plaintext: &[u8]) -> Result<NostrEvent> {
        let mut nonce_bytes = [0u8; 12];
        OsRng.fill_bytes(&mut nonce_bytes);
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&self.aead_key));
        let ciphertext = cipher
            .encrypt(
                Nonce::from_slice(&nonce_bytes),
                Payload {
                    msg: plaintext,
                    aad: d_tag.as_bytes(),
                },
            )
            .map_err(|_| anyhow!("Ошибка шифрования данных"))?;

        let mut blob = Vec::with_capacity(12 + ciphertext.len());
        blob.extend_from_slice(&nonce_bytes);
        blob.extend_from_slice(&ciphertext);
        let content = BASE64.encode(&blob);
        if content.len() > MAX_NOSTR_CONTENT_BYTES {
            bail!(
                "История за месяц слишком большая для режима «По ключу» ({} КБ) — для такого объёма используй WebDAV",
                content.len() / 1024
            );
        }

        let created_at = Utc::now().timestamp();
        let tags = vec![vec!["d".to_string(), d_tag.to_string()]];
        let id_bytes = compute_event_id(&self.pubkey_hex, created_at, NOSTR_SYNC_KIND, &tags, &content)?;
        let id = hex::encode(id_bytes);

        let mut aux_rand = [0u8; 32];
        OsRng.fill_bytes(&mut aux_rand);
        let sig = self
            .signing_key
            .sign_prehash_with_aux_rand(&id_bytes, &aux_rand)
            .map_err(|_| anyhow!("Ошибка подписи данных"))?;

        Ok(NostrEvent {
            id,
            pubkey: self.pubkey_hex.clone(),
            created_at,
            kind: NOSTR_SYNC_KIND,
            tags,
            content,
            sig: hex::encode(sig.to_bytes()),
        })
    }

    fn open_slot(&self, ev: &NostrEvent) -> Option<(String, Vec<u8>)> {
        if ev.kind != NOSTR_SYNC_KIND || ev.pubkey != self.pubkey_hex {
            return None;
        }
        let d_tag = ev
            .tags
            .iter()
            .find(|t| t.len() >= 2 && t[0] == "d")
            .map(|t| t[1].clone())?;

        let id_bytes = compute_event_id(&ev.pubkey, ev.created_at, ev.kind, &ev.tags, &ev.content).ok()?;
        if hex::encode(id_bytes) != ev.id {
            return None;
        }
        let pk_bytes = hex::decode(&ev.pubkey).ok()?;
        let sig_bytes = hex::decode(&ev.sig).ok()?;
        let vk = VerifyingKey::from_bytes(&pk_bytes).ok()?;
        let sig = Signature::try_from(sig_bytes.as_slice()).ok()?;
        vk.verify_raw(&id_bytes, &sig).ok()?;

        let blob = BASE64.decode(&ev.content).ok()?;
        if blob.len() < 12 + 16 {
            return None;
        }
        let (nonce_bytes, ciphertext) = blob.split_at(12);
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&self.aead_key));
        let plaintext = cipher
            .decrypt(
                Nonce::from_slice(nonce_bytes),
                Payload {
                    msg: ciphertext,
                    aad: d_tag.as_bytes(),
                },
            )
            .ok()?;
        Some((d_tag, plaintext))
    }
}

fn compute_event_id(
    pubkey: &str,
    created_at: i64,
    kind: u16,
    tags: &[Vec<String>],
    content: &str,
) -> Result<[u8; 32]> {
    let preimage = serde_json::to_string(&(0u8, pubkey, created_at, kind, tags, content))?;
    let digest = Sha256::digest(preimage.as_bytes());
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    Ok(out)
}

fn active_nostr_relays(cfg: &CloudSyncConfig) -> Vec<String> {
    if !cfg.nostr_relays.is_empty() {
        cfg.nostr_relays
            .iter()
            .map(|r| r.trim().to_string())
            .filter(|r| r.starts_with("wss://") || r.starts_with("ws://"))
            .collect()
    } else {
        DEFAULT_SYNC_RELAYS.iter().map(|s| (*s).to_string()).collect()
    }
}

async fn nostr_fetch_from_relay(
    relay_url: String,
    pubkey: String,
) -> Result<Vec<NostrEvent>> {
    let (mut ws, _) = tokio::time::timeout(
        Duration::from_secs(6),
        tokio_tungstenite::connect_async(&relay_url),
    )
    .await
    .context("Сервер не отвечает")?
    .context("Ошибка подключения к серверу")?;

    let sub_id = format!("nsync_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let req = serde_json::json!([
        "REQ",
        sub_id,
        {
            "authors": [pubkey],
            "kinds": [NOSTR_SYNC_KIND],
            "limit": 128
        }
    ]);
    ws.send(Message::Text(req.to_string().into())).await?;

    let mut events = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
    while tokio::time::Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let Ok(Some(msg)) = tokio::time::timeout(remaining, ws.next()).await else {
            break;
        };
        let Ok(Message::Text(txt)) = msg else {
            continue;
        };
        let Ok(arr) = serde_json::from_str::<Vec<serde_json::Value>>(&txt) else {
            continue;
        };
        match arr.first().and_then(|v| v.as_str()) {
            Some("EVENT") => {
                if let Some(ev_val) = arr.get(2)
                    && let Ok(ev) = serde_json::from_value::<NostrEvent>(ev_val.clone())
                {
                    events.push(ev);
                }
            }
            Some("EOSE") => break,
            _ => {}
        }
    }
    let close = serde_json::json!(["CLOSE", sub_id]);
    let _ = ws.send(Message::Text(close.to_string().into())).await;
    let _ = ws.close(None).await;
    Ok(events)
}

async fn nostr_publish_to_relay(relay_url: String, events: Vec<NostrEvent>) -> Result<usize> {
    if events.is_empty() {
        return Ok(0);
    }
    let (mut ws, _) = tokio::time::timeout(
        Duration::from_secs(6),
        tokio_tungstenite::connect_async(&relay_url),
    )
    .await
    .context("Сервер не отвечает")?
    .context("Ошибка подключения к серверу")?;

    let mut expected_ids: HashSet<String> = HashSet::new();
    for ev in &events {
        expected_ids.insert(ev.id.clone());
        let payload = serde_json::json!(["EVENT", ev]);
        ws.send(Message::Text(payload.to_string().into())).await?;
    }

    let mut accepted = 0usize;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
    while !expected_ids.is_empty() && tokio::time::Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let Ok(Some(msg)) = tokio::time::timeout(remaining, ws.next()).await else {
            break;
        };
        let Ok(Message::Text(txt)) = msg else {
            continue;
        };
        let Ok(arr) = serde_json::from_str::<Vec<serde_json::Value>>(&txt) else {
            continue;
        };
        if arr.first().and_then(|v| v.as_str()) == Some("OK")
            && let Some(id) = arr.get(1).and_then(|v| v.as_str())
            && expected_ids.remove(id)
            && arr.get(2).and_then(|v| v.as_bool()).unwrap_or(false)
        {
            accepted += 1;
        }
    }
    let _ = ws.close(None).await;
    Ok(accepted)
}

async fn nostr_fetch_all_slots(
    relays: &[String],
    crypto: &SyncCrypto,
) -> Result<(HashMap<String, Vec<u8>>, usize)> {
    let mut handles = Vec::with_capacity(relays.len());
    for relay in relays {
        let r = relay.clone();
        let pk = crypto.pubkey_hex.clone();
        handles.push(tokio::spawn(async move { nostr_fetch_from_relay(r, pk).await }));
    }

    let mut relays_ok = 0usize;
    let mut best_by_slot: HashMap<String, (i64, Vec<u8>)> = HashMap::new();
    for h in handles {
        if let Ok(Ok(events)) = h.await {
            relays_ok += 1;
            for ev in events {
                if let Some((d_tag, plaintext)) = crypto.open_slot(&ev) {
                    best_by_slot
                        .entry(d_tag)
                        .and_modify(|(ts, bytes)| {
                            if ev.created_at > *ts {
                                *ts = ev.created_at;
                                *bytes = plaintext.clone();
                            }
                        })
                        .or_insert((ev.created_at, plaintext));
                }
            }
        }
    }

    if relays_ok == 0 {
        bail!("Не удалось подключиться к серверам синхронизации (проверь интернет или VPN)");
    }
    let slots = best_by_slot
        .into_iter()
        .map(|(k, (_, v))| (k, v))
        .collect();
    Ok((slots, relays_ok))
}

async fn nostr_publish_slots(
    relays: &[String],
    crypto: &SyncCrypto,
    slots: Vec<(String, Vec<u8>)>,
) -> Result<usize> {
    if slots.is_empty() {
        return Ok(relays.len());
    }
    let mut signed = Vec::with_capacity(slots.len());
    for (d_tag, plaintext) in slots {
        signed.push(crypto.seal_slot(&d_tag, &plaintext)?);
    }
    let mut handles = Vec::with_capacity(relays.len());
    for relay in relays {
        let r = relay.clone();
        let evs = signed.clone();
        handles.push(tokio::spawn(async move { nostr_publish_to_relay(r, evs).await }));
    }
    let mut relays_confirmed = 0usize;
    for h in handles {
        if let Ok(Ok(acc)) = h.await
            && acc > 0
        {
            relays_confirmed += 1;
        }
    }
    if relays_confirmed == 0 {
        bail!("Не удалось сохранить данные в облако — попробуй ещё раз");
    }
    Ok(relays_confirmed)
}

// ─────────────────────────── PlayerCore Integration ───────────────────────────

impl PlayerCore {
    pub fn cloud_sync_config(&self) -> CloudSyncConfig {
        self.sync_config.read().clone()
    }

    pub fn mark_sync_dirty(&self) {
        self.sync_dirty.store(true, Ordering::Release);
    }

    pub fn is_sync_dirty(&self) -> bool {
        self.sync_dirty.load(Ordering::Acquire)
    }

    pub fn save_cloud_sync_config(&self, cfg: CloudSyncConfig) -> Result<()> {
        cfg.save()?;
        let status = CloudSyncStatus {
            backend: cfg.backend,
            configured: cfg.is_configured(),
            auto_sync: cfg.auto_sync,
            syncing: self.sync_inflight.load(Ordering::Acquire),
            last_sync_ts: cfg.last_sync_ts,
            last_summary: cfg.last_sync_summary.clone(),
            last_error: None,
        };
        *self.sync_config.write() = cfg;
        self.state.write().cloud_sync = status.clone();
        self.emit(CoreNotification::CloudSyncUpdated(status));
        Ok(())
    }

    pub async fn test_cloud_sync(self: &Arc<Self>, cfg: CloudSyncConfig) {
        let res: Result<String> = match cfg.backend {
            CloudSyncBackend::Disabled => Ok("Синхронизация выключена".into()),
            CloudSyncBackend::WebDav => match WebDavClient::from_config(&cfg) {
                Ok(client) => client.test_connection().await,
                Err(e) => Err(e),
            },
            CloudSyncBackend::Nostr => match SyncCrypto::from_sync_key(&cfg.nostr_sync_key) {
                Ok(crypto) => {
                    let relays = active_nostr_relays(&cfg);
                    nostr_fetch_all_slots(&relays, &crypto)
                        .await
                        .map(|(slots, _ok)| {
                            let months = slots
                                .keys()
                                .filter(|k| k.starts_with(STATS_SLOT_PREFIX))
                                .count();
                            format!("Подключение работает • в облаке {months} мес. истории")
                        })
                }
                Err(e) => Err(e),
            },
        };

        match res {
            Ok(msg) => self.emit(CoreNotification::Toast(msg)),
            Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка проверки синка: {e:#}"))),
        }
    }

    /// Execute a full lossless bidirectional sync (stats month chunks + optional profile).
    /// Safe to call concurrently: overlapping calls are deduplicated via `sync_inflight`.
    pub async fn run_cloud_sync(self: &Arc<Self>, silent: bool) {
        let cfg = self.sync_config.read().clone();
        if !cfg.is_configured() {
            if !silent {
                self.emit(CoreNotification::Toast(
                    "Сначала настрой синхронизацию в параметрах".into(),
                ));
            }
            return;
        }
        if self
            .sync_inflight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }

        {
            let mut st = self.state.write();
            st.cloud_sync.syncing = true;
            st.cloud_sync.last_error = None;
            let snap = st.cloud_sync.clone();
            drop(st);
            self.emit(CoreNotification::CloudSyncUpdated(snap));
        }

        let res = match cfg.backend {
            CloudSyncBackend::Disabled => Ok(SyncOutcome {
                events_added_local: 0,
                months_uploaded: 0,
                total_events: 0,
                profile_merged: false,
                profile_uploaded: false,
            }),
            CloudSyncBackend::WebDav => self.sync_via_webdav(&cfg).await,
            CloudSyncBackend::Nostr => self.sync_via_nostr(&cfg).await,
        };

        self.sync_inflight.store(false, Ordering::Release);

        match res {
            Ok(outcome) => {
                self.sync_dirty.store(false, Ordering::Release);
                let now = Utc::now().timestamp();
                let summary = outcome.summary_ru();
                {
                    let mut c = self.sync_config.write();
                    c.last_sync_ts = Some(now);
                    c.last_sync_summary = summary.clone();
                    let _ = c.save();
                }
                let snap = {
                    let mut st = self.state.write();
                    st.cloud_sync.syncing = false;
                    st.cloud_sync.last_sync_ts = Some(now);
                    st.cloud_sync.last_summary = summary.clone();
                    st.cloud_sync.last_error = None;
                    st.cloud_sync.clone()
                };
                self.emit(CoreNotification::CloudSyncUpdated(snap));
                if outcome.events_added_local > 0 || outcome.profile_merged {
                    self.emit(CoreNotification::LibraryUpdated);
                }
                if !silent {
                    self.emit(CoreNotification::Toast(format!("Синхронизация: {summary}")));
                }
            }
            Err(e) => {
                let err_msg = format!("{e:#}");
                let snap = {
                    let mut st = self.state.write();
                    st.cloud_sync.syncing = false;
                    st.cloud_sync.last_error = Some(err_msg.clone());
                    st.cloud_sync.clone()
                };
                self.emit(CoreNotification::CloudSyncUpdated(snap));
                if !silent {
                    self.emit(CoreNotification::Toast(format!(
                        "Сбой синхронизации: {err_msg}"
                    )));
                } else {
                    tracing::warn!("Background cloud sync failed: {err_msg}");
                }
            }
        }
    }

    async fn sync_via_webdav(&self, cfg: &CloudSyncConfig) -> Result<SyncOutcome> {
        let client = WebDavClient::from_config(cfg)?;
        client.ensure_dir().await?;
        let remote_files = client.list_files().await?;

        let local_events = self.cache.load_all_play_events();
        let local_by_month = group_events_by_month(&local_events);

        let mut all_months: HashSet<String> = local_by_month.keys().cloned().collect();
        let mut remote_month_set: HashSet<String> = HashSet::new();
        for f in &remote_files {
            if let Some(stem) = f
                .strip_prefix(STATS_FILE_PREFIX)
                .and_then(|s| s.strip_suffix(STATS_FILE_SUFFIX))
                && is_valid_month_key(stem)
            {
                all_months.insert(stem.to_string());
                remote_month_set.insert(stem.to_string());
            }
        }

        let mut months_sorted: Vec<String> = all_months.into_iter().collect();
        months_sorted.sort();

        let mut total_added_local = 0usize;
        let mut months_uploaded = 0usize;
        let mut total_merged_events = 0usize;

        for month in months_sorted {
            let filename = format!("{STATS_FILE_PREFIX}{month}{STATS_FILE_SUFFIX}");
            let local_list = local_by_month.get(&month).map_or(&[][..], Vec::as_slice);
            let remote_list = if remote_month_set.contains(&month) {
                match client.get_bytes(&filename).await? {
                    Some(bytes) => gzip_decode_json::<StatsMonthChunk>(&bytes)
                        .map(|c| c.events)
                        .unwrap_or_default(),
                    None => Vec::new(),
                }
            } else {
                Vec::new()
            };

            let (merged, added_local, remote_needs_upload) =
                merge_event_lists(local_list, &remote_list);
            total_merged_events += merged.len();

            if added_local > 0 {
                let inserted = self.cache.merge_play_events(&merged)?;
                total_added_local += inserted;
            }
            if remote_needs_upload && !merged.is_empty() {
                let chunk = StatsMonthChunk {
                    version: SYNC_SCHEMA_VERSION,
                    month: month.clone(),
                    events: merged,
                };
                let gz = gzip_encode_json(&chunk)?;
                client.put_bytes(&filename, gz).await?;
                months_uploaded += 1;
            }
        }

        let mut profile_merged = false;
        let mut profile_uploaded = false;
        if cfg.sync_profile {
            let remote_profile = if remote_files.iter().any(|f| f == PROFILE_FILENAME) {
                client
                    .get_bytes(PROFILE_FILENAME)
                    .await?
                    .and_then(|b| gzip_decode_json::<SyncedProfile>(&b).ok())
            } else {
                None
            };
            let (merged_profile, changed_local, needs_push) = self
                .reconcile_profile(remote_profile, cfg.last_sync_ts.unwrap_or(0))
                .await?;
            profile_merged = changed_local;
            if needs_push {
                let gz = gzip_encode_json(&merged_profile)?;
                client.put_bytes(PROFILE_FILENAME, gz).await?;
                profile_uploaded = true;
            }
        }

        Ok(SyncOutcome {
            events_added_local: total_added_local,
            months_uploaded,
            total_events: total_merged_events,
            profile_merged,
            profile_uploaded,
        })
    }

    async fn sync_via_nostr(&self, cfg: &CloudSyncConfig) -> Result<SyncOutcome> {
        let crypto = SyncCrypto::from_sync_key(&cfg.nostr_sync_key)?;
        let relays = active_nostr_relays(cfg);
        let (remote_slots, _relays_ok) = nostr_fetch_all_slots(&relays, &crypto).await?;

        let local_events = self.cache.load_all_play_events();
        let local_by_month = group_events_by_month(&local_events);

        let mut all_months: HashSet<String> = local_by_month.keys().cloned().collect();
        for key in remote_slots.keys() {
            if let Some(m) = key.strip_prefix(STATS_SLOT_PREFIX)
                && is_valid_month_key(m)
            {
                all_months.insert(m.to_string());
            }
        }
        let mut months_sorted: Vec<String> = all_months.into_iter().collect();
        months_sorted.sort();

        let mut total_added_local = 0usize;
        let mut total_merged_events = 0usize;
        let mut to_publish: Vec<(String, Vec<u8>)> = Vec::new();
        let mut months_uploaded = 0usize;

        for month in months_sorted {
            let slot_key = format!("{STATS_SLOT_PREFIX}{month}");
            let local_list = local_by_month.get(&month).map_or(&[][..], Vec::as_slice);
            let remote_list = remote_slots
                .get(&slot_key)
                .and_then(|gz| gzip_decode_json::<StatsMonthChunk>(gz).ok())
                .map(|c| c.events)
                .unwrap_or_default();

            let (merged, added_local, remote_needs_upload) =
                merge_event_lists(local_list, &remote_list);
            total_merged_events += merged.len();

            if added_local > 0 {
                let inserted = self.cache.merge_play_events(&merged)?;
                total_added_local += inserted;
            }
            if remote_needs_upload && !merged.is_empty() {
                let chunk = StatsMonthChunk {
                    version: SYNC_SCHEMA_VERSION,
                    month: month.clone(),
                    events: merged,
                };
                to_publish.push((slot_key, gzip_encode_json(&chunk)?));
                months_uploaded += 1;
            }
        }

        let mut profile_merged = false;
        let mut profile_uploaded = false;
        if cfg.sync_profile {
            let remote_profile = remote_slots
                .get(PROFILE_SLOT)
                .and_then(|gz| gzip_decode_json::<SyncedProfile>(gz).ok());
            let (merged_profile, changed_local, needs_push) = self
                .reconcile_profile(remote_profile, cfg.last_sync_ts.unwrap_or(0))
                .await?;
            profile_merged = changed_local;
            if needs_push {
                to_publish.push((PROFILE_SLOT.to_string(), gzip_encode_json(&merged_profile)?));
                profile_uploaded = true;
            }
        }

        if !to_publish.is_empty() {
            nostr_publish_slots(&relays, &crypto, to_publish).await?;
        }

        Ok(SyncOutcome {
            events_added_local: total_added_local,
            months_uploaded,
            total_events: total_merged_events,
            profile_merged,
            profile_uploaded,
        })
    }

    async fn reconcile_profile(
        &self,
        remote: Option<SyncedProfile>,
        local_ts_hint: i64,
    ) -> Result<(SyncedProfile, bool, bool)> {
        let local_tags = self.cache.load_all_tags();
        let local_ratings = self.cache.load_all_ratings();
        let local_hybrids = self.cache.load_hybrid_playlists();
        let now = Utc::now().timestamp();
        let local_updated = if self.sync_dirty.load(Ordering::Acquire) || local_ts_hint == 0 {
            now
        } else {
            local_ts_hint
        };
        let local_profile = {
            let st = self.state.read();
            SyncedProfile::from_local(
                &st.settings,
                local_tags,
                local_ratings,
                local_hybrids,
                local_updated,
            )
        };

        let Some(remote_profile) = remote else {
            return Ok((local_profile, false, true));
        };

        let is_mobile = cfg!(any(target_os = "android", target_os = "ios"));
        let preserve_local_quality = is_mobile || self.locked_quality.is_some();
        let (merged, changed_local, remote_needs_push) = SyncedProfile::merge_for_policy(
            &local_profile,
            &remote_profile,
            is_mobile,
            preserve_local_quality,
        );

        if changed_local {
            self.cache
                .merge_tags_and_ratings(&merged.track_tags, &merged.track_ratings)?;
            for hp in &merged.hybrid_playlists {
                let _ = self.cache.save_hybrid_playlist(hp);
            }
            let refreshed_playlists = self.cache.load_playlists();
            let (eq, norm, crossfade, tagify_enabled, unc_disabled, unc_should_reload) = {
                let mut st = self.state.write();
                let before_unc = st.settings.modules.prefer_original_tracks;
                let before_urls = st.settings.modules.effective_uncensor_manifest_urls();
                merged.apply_to_settings_with_policy(
                    &mut st.settings,
                    is_mobile,
                    preserve_local_quality,
                );
                st.playlists = refreshed_playlists;
                if let Some(locked_q) = self.locked_quality {
                    st.settings.quality = locked_q;
                }
                let after_unc = st.settings.modules.prefer_original_tracks;
                let after_urls = st.settings.modules.effective_uncensor_manifest_urls();
                if !after_unc {
                    crate::modules::clear_uncensor_ui_state(&mut st);
                }
                let tagify = st.settings.modules.tagify;
                if !tagify {
                    st.track_tags.clear();
                    st.track_tags.shrink_to_fit();
                    st.track_ratings.clear();
                    st.track_ratings.shrink_to_fit();
                }
                self.save_settings_if_persistent(&st.settings);
                (
                    st.settings.eq.clone(),
                    st.settings.normalization,
                    st.settings.crossfade_secs.clamp(0.0, 10.0),
                    tagify,
                    !after_unc,
                    after_unc && !after_urls.is_empty() && (!before_unc || before_urls != after_urls),
                )
            };
            if tagify_enabled {
                let updated_tags = self.cache.load_all_tags();
                let updated_ratings = self.cache.load_all_ratings();
                let mut st = self.state.write();
                if st.settings.modules.tagify {
                    st.track_tags = updated_tags;
                    st.track_ratings = updated_ratings;
                }
            }
            if unc_disabled {
                self.uncensor_manifest_gen
                    .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                let mut c = self.uncensor_cache.write();
                c.clear();
                c.shrink_to_fit();
                *self.uncensor_manifest.write() = None;
            } else if unc_should_reload {
                self.reload_uncensor_manifests(false).await;
            }
            self.audio.send(noctune_audio::AudioCommand::SetEq(eq));
            self.audio
                .send(noctune_audio::AudioCommand::SetNormalization(norm));
            self.audio
                .send(noctune_audio::AudioCommand::SetCrossfadeSecs(crossfade));
            self.sync_audio_spectrum_needed();
            self.sync_yt_service_from_settings();
        }

        Ok((merged, changed_local, remote_needs_push))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_event(id: &str, ts: i64, secs: f64) -> PlayEventRecord {
        PlayEventRecord {
            track_id: id.into(),
            title: format!("Track {id}"),
            artist: "Artist".into(),
            duration_secs: 200.0,
            played_secs: secs,
            skipped: false,
            bpm: Some(128.0),
            played_at: ts,
        }
    }

    #[test]
    fn crdt_play_event_merge_combines_mac_and_linux_without_loss() {
        let mac = vec![
            mk_event("t1", 1_765_000_000, 190.0),
            mk_event("t2", 1_765_001_000, 150.0),
        ];
        let linux = vec![
            mk_event("t2", 1_765_001_000, 180.0), // duplicate with longer played_secs
            mk_event("t3", 1_765_002_000, 200.0),
        ];

        let (merged, added_local, needs_push) = merge_event_lists(&mac, &linux);
        assert_eq!(merged.len(), 3);
        assert_eq!(added_local, 1);
        assert!(needs_push, "linux was missing t1 so remote needs upload");
        assert_eq!(merged[0].track_id, "t1");
        assert_eq!(merged[1].track_id, "t2");
        assert!((merged[1].played_secs - 180.0).abs() < 1e-6);
        assert_eq!(merged[2].track_id, "t3");

        // Second sync against already-merged remote must be a total no-op!
        let (merged2, added2, push2) = merge_event_lists(&merged, &merged);
        assert_eq!(merged2.len(), 3);
        assert_eq!(added2, 0);
        assert!(!push2);
    }

    #[test]
    fn webdav_propfind_xml_parser_handles_yandex_and_nextcloud_formats() {
        let yandex_xml = r#"<?xml version="1.0" encoding="utf-8"?>
        <d:multistatus xmlns:d="DAV:">
          <d:response><d:href>/NoctuneSync/</d:href></d:response>
          <d:response><d:href>/NoctuneSync/profile.json.gz</d:href></d:response>
          <d:response><d:href>/NoctuneSync/stats-2026-11.json.gz</d:href></d:response>
          <d:response><d:href>/NoctuneSync/stats-2026-12.json.gz</d:href></d:response>
        </d:multistatus>"#;
        let files = parse_webdav_propfind_filenames(yandex_xml);
        assert!(files.contains(&"profile.json.gz".to_string()));
        assert!(files.contains(&"stats-2026-11.json.gz".to_string()));
        assert!(files.contains(&"stats-2026-12.json.gz".to_string()));

        let nextcloud_xml = r#"<D:multistatus xmlns:D="DAV:">
          <D:response><D:href>/remote.php/dav/files/alice/NoctuneSync/stats-2026-12.json.gz</D:href></D:response>
        </D:multistatus>"#;
        assert_eq!(
            parse_webdav_propfind_filenames(nextcloud_xml),
            vec!["stats-2026-12.json.gz"]
        );
    }

    #[test]
    fn nostr_sync_crypto_roundtrip_and_tamper_rejection() {
        let key = generate_nostr_sync_key();
        assert!(key.starts_with(NOSTR_SYNC_KEY_PREFIX));

        let crypto_mac = SyncCrypto::from_sync_key(&key).unwrap();
        let crypto_linux = SyncCrypto::from_sync_key(&key).unwrap();
        assert_eq!(crypto_mac.pubkey_hex, crypto_linux.pubkey_hex);

        let chunk = StatsMonthChunk {
            version: SYNC_SCHEMA_VERSION,
            month: "2026-12".into(),
            events: vec![mk_event("track_42", 1_766_000_000, 195.0)],
        };
        let gz = gzip_encode_json(&chunk).unwrap();
        let ev = crypto_mac.seal_slot("noctune:stats:2026-12", &gz).unwrap();
        assert_eq!(ev.kind, NOSTR_SYNC_KIND);

        let (slot, opened_gz) = crypto_linux.open_slot(&ev).unwrap();
        assert_eq!(slot, "noctune:stats:2026-12");
        let restored: StatsMonthChunk = gzip_decode_json(&opened_gz).unwrap();
        assert_eq!(restored.events.len(), 1);
        assert_eq!(restored.events[0].track_id, "track_42");

        // Wrong key must reject decryption
        let other_key = generate_nostr_sync_key();
        let other = SyncCrypto::from_sync_key(&other_key).unwrap();
        assert!(other.open_slot(&ev).is_none());

        // Tampered d-tag must fail signature & AAD verification
        let mut tampered = ev;
        tampered.tags = vec![vec!["d".into(), "noctune:stats:2025-01".into()]];
        assert!(crypto_linux.open_slot(&tampered).is_none());
    }

    #[test]
    fn synced_profile_merges_collections_losslessly_and_adopts_newer_scalars() {
        let mut a = SyncedProfile {
            updated_at: 100,
            theme_accent: "gold".into(),
            pinned_items: vec!["pl:1".into()],
            ..Default::default()
        };
        a.track_tags.insert("t1".into(), vec!["gym".into()]);
        a.track_ratings.insert("t1".into(), 5);

        let mut b = SyncedProfile {
            updated_at: 200,
            theme_accent: "crimson".into(),
            pinned_items: vec!["pl:2".into()],
            ..Default::default()
        };
        b.track_tags.insert("t1".into(), vec!["night".into()]);
        b.track_ratings.insert("t2".into(), 4);

        let (merged, changed_a, needs_push_b) = SyncedProfile::merge_with(&a, &b);
        assert!(changed_a);
        assert!(needs_push_b);
        assert_eq!(merged.theme_accent, "crimson");
        assert_eq!(merged.pinned_items, vec!["pl:1", "pl:2"]);
        assert_eq!(merged.track_tags["t1"], vec!["gym", "night"]);
        assert_eq!(merged.track_ratings["t1"], 5);
        assert_eq!(merged.track_ratings["t2"], 4);
    }

    #[tokio::test]
    #[ignore = "live network probe of public NIP-78 Nostr relays"]
    async fn live_nostr_nip78_relay_roundtrip_probe() {
        let key = generate_nostr_sync_key();
        let crypto = SyncCrypto::from_sync_key(&key).unwrap();
        let candidates = [
            "wss://relay.primal.net",
            "wss://nos.lol",
            "wss://nostr.mom",
            "wss://relay.damus.io",
            "wss://relay.snort.social",
            "wss://relay.nostr.band",
            "wss://nostr.bitcoiner.social",
            "wss://offchain.pub",
            "wss://relay.nos.social",
        ];
        let payload = gzip_encode_json(&StatsMonthChunk {
            version: SYNC_SCHEMA_VERSION,
            month: "2026-12".into(),
            events: vec![mk_event("probe_track", 1_766_000_123, 180.0)],
        })
        .unwrap();
        let ev = crypto.seal_slot("noctune:stats:2026-12", &payload).unwrap();

        let mut working = Vec::new();
        for url in candidates {
            let pub_res = nostr_publish_to_relay(url.to_string(), vec![ev.clone()]).await;
            let read_res = nostr_fetch_from_relay(url.to_string(), crypto.pubkey_hex.clone()).await;
            let got = read_res
                .as_ref()
                .ok()
                .and_then(|evs| evs.iter().find_map(|e| crypto.open_slot(e)))
                .is_some();
            println!("{url:<32} publish={pub_res:?}  readback_ok={got}");
            if matches!(pub_res, Ok(n) if n > 0) && got {
                working.push(url);
            }
        }
        println!("WORKING NIP-78 RELAYS ({}): {:?}", working.len(), working);
        assert!(!working.is_empty(), "expected at least one working NIP-78 relay");
    }

    #[test]
    fn cloud_sync_preserves_android_local_normalization_while_syncing_desktop() {
        let remote = SyncedProfile {
            normalization: true,
            crossfade_secs: 4.0,
            ..Default::default()
        };

        let mut android_settings = AppSettings {
            normalization: false,
            ..Default::default()
        };
        remote.apply_to_settings_for_platform(&mut android_settings, true);
        assert!(
            !android_settings.normalization,
            "Android must not adopt desktop -14 LUFS normalization via Cloud Sync"
        );
        assert_eq!(android_settings.crossfade_secs, 4.0);

        let mut desktop_settings = AppSettings {
            normalization: false,
            ..Default::default()
        };
        remote.apply_to_settings_for_platform(&mut desktop_settings, false);
        assert!(desktop_settings.normalization);
    }

    #[test]
    fn mobile_sync_does_not_overwrite_local_quality_from_desktop() {
        let mobile_local = SyncedProfile {
            updated_at: 100,
            quality: noctune_api::AudioQuality::Standard,
            ..Default::default()
        };
        let desktop_remote = SyncedProfile {
            updated_at: 200,
            quality: noctune_api::AudioQuality::Lossless,
            ..Default::default()
        };

        let (_merged, changed_local, remote_needs_push) =
            SyncedProfile::merge_for_platform(&mobile_local, &desktop_remote, true);
        assert!(!changed_local);
        assert!(!remote_needs_push);

        let mut mobile_settings = AppSettings {
            quality: noctune_api::AudioQuality::Standard,
            ..Default::default()
        };
        let mut desktop_with_folder = desktop_remote.clone();
        desktop_with_folder.folders.push(noctune_cache::LibraryFolder {
            id: "f1".into(),
            name: "Road".into(),
            items: vec![],
        });
        let (merged2, changed2, _) =
            SyncedProfile::merge_for_platform(&mobile_local, &desktop_with_folder, true);
        assert!(changed2);
        merged2.apply_to_settings_for_platform(&mut mobile_settings, true);
        assert_eq!(mobile_settings.quality, noctune_api::AudioQuality::Standard);
        assert_eq!(mobile_settings.folders.len(), 1);
    }

    #[test]
    fn mobile_sync_does_not_push_mobile_quality_to_desktop_cloud() {
        let mut mobile_local = SyncedProfile {
            updated_at: 500,
            quality: noctune_api::AudioQuality::Standard,
            normalization: false,
            ..Default::default()
        };
        mobile_local.folders.push(noctune_cache::LibraryFolder {
            id: "f_mob".into(),
            name: "Commute".into(),
            items: vec![],
        });
        let desktop_remote = SyncedProfile {
            updated_at: 100,
            quality: noctune_api::AudioQuality::Lossless,
            normalization: true,
            ..Default::default()
        };

        let (merged, _changed_local, remote_needs_push) =
            SyncedProfile::merge_for_platform(&mobile_local, &desktop_remote, true);
        assert!(remote_needs_push);
        assert_eq!(merged.quality, noctune_api::AudioQuality::Lossless);
        assert!(merged.normalization);
        assert_eq!(merged.folders.len(), 1);
    }

    #[test]
    fn desktop_sync_still_syncs_quality() {
        let desktop_local = SyncedProfile {
            updated_at: 100,
            quality: noctune_api::AudioQuality::Standard,
            ..Default::default()
        };
        let cloud_remote = SyncedProfile {
            updated_at: 200,
            quality: noctune_api::AudioQuality::Lossless,
            ..Default::default()
        };

        let (merged, changed_local, _) =
            SyncedProfile::merge_for_platform(&desktop_local, &cloud_remote, false);
        assert!(changed_local);
        assert_eq!(merged.quality, noctune_api::AudioQuality::Lossless);
        let mut s = AppSettings {
            quality: noctune_api::AudioQuality::Standard,
            ..Default::default()
        };
        merged.apply_to_settings_for_platform(&mut s, false);
        assert_eq!(s.quality, noctune_api::AudioQuality::Lossless);
    }

    #[tokio::test]
    async fn reconcile_profile_keeps_tagify_lazy_and_syncs_spectrum() {
        let (_guard, _root) = crate::test_core_lock().await;
        let (core, _rx) = PlayerCore::start(Some("noctune_sync_lazy_test"), false)
            .await
            .unwrap();

        // Start with tagify=false, visualizer=false, holiday_lights=true
        {
            let mut st = core.state.write();
            st.settings.modules.tagify = false;
            st.settings.modules.visualizer = false;
            st.settings.holiday_lights = true;
            st.track_tags.insert("stale".into(), vec!["x".into()]);
            st.track_ratings.insert("stale".into(), 3);
        }
        core.sync_audio_spectrum_needed();

        let mut remote = SyncedProfile {
            updated_at: Utc::now().timestamp() + 1000,
            holiday_lights: false,
            ..Default::default()
        };
        remote.track_tags.insert("t42".into(), vec!["chill".into()]);
        remote.track_ratings.insert("t42".into(), 5);

        let (_merged, changed_local, _) = core.reconcile_profile(Some(remote), 1).await.unwrap();
        assert!(changed_local);
        // tagify is off -> in-memory UI maps must stay empty & cleared, while SQLite has merged values
        {
            let st = core.state.read();
            assert!(st.track_tags.is_empty());
            assert!(st.track_ratings.is_empty());
            assert!(!st.settings.holiday_lights);
        }
        assert!(!core.audio.is_spectrum_enabled());
        assert_eq!(core.cache.load_all_ratings().get("t42"), Some(&5));

        // Now turn tagify ON and reconcile another remote tag -> in-memory UI maps load cleanly
        core.mutate_modules(|m| m.tagify = true);
        let mut remote2 = SyncedProfile {
            updated_at: Utc::now().timestamp() + 2000,
            holiday_lights: false,
            ..Default::default()
        };
        remote2.track_tags.insert("t43".into(), vec!["focus".into()]);
        remote2.track_ratings.insert("t43".into(), 4);
        let (_merged2, changed2, _) = core.reconcile_profile(Some(remote2), 1).await.unwrap();
        assert!(changed2);
        {
            let st = core.state.read();
            assert_eq!(st.track_ratings.get("t42"), Some(&5));
            assert_eq!(st.track_ratings.get("t43"), Some(&4));
            assert_eq!(st.track_tags.get("t43"), Some(&vec!["focus".to_string()]));
        }
    }

    #[tokio::test]
    async fn reconcile_profile_preserves_locked_quality() {
        let (_guard, root) = crate::test_core_lock().await;
        let iso = root.join(format!("sync-locked-q-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&iso).unwrap();

        let (core, _rx) = PlayerCore::start_with_options(crate::PlayerCoreOptions {
            bus_suffix: Some("noctune_sync_locked_q_test".into()),
            enable_tray: false,
            headless_audio: true,
            locked_quality: Some(noctune_api::AudioQuality::Standard),
            isolated_dir: Some(iso.clone()),
            ..Default::default()
        })
        .await
        .unwrap();

        assert_eq!(
            core.state.read().settings.quality,
            noctune_api::AudioQuality::Standard
        );

        let mut remote = SyncedProfile {
            updated_at: Utc::now().timestamp() + 1000,
            quality: noctune_api::AudioQuality::Lossless,
            holiday_lights: false,
            ..Default::default()
        };
        remote.track_ratings.insert("t99".into(), 5);

        let (merged, changed_local, _) = core.reconcile_profile(Some(remote), 1).await.unwrap();
        assert!(changed_local);
        assert_eq!(merged.quality, noctune_api::AudioQuality::Lossless);
        assert_eq!(
            core.state.read().settings.quality,
            noctune_api::AudioQuality::Standard
        );
        let _ = std::fs::remove_dir_all(&iso);
    }

    #[test]
    fn yt_sync_preserves_device_local_fields_while_syncing_non_local_and_hybrid_playlists() {
        let mut local_settings = AppSettings::default();
        local_settings.yt_music.proxy_url = "socks5h://127.0.0.1:1080".into();
        local_settings.yt_music.lan_gateway_host_enabled = true;
        local_settings.yt_music.lan_gateway_port = 47481;
        local_settings.yt_music.yt_dlp_fallback = true;
        local_settings.yt_music.enabled = false;
        local_settings.yt_music.super_wave_yt_percent = 10;

        let local_hp = HybridPlaylistRecord {
            id: "ytpl:PL_LOCAL".into(),
            kind: 1001,
            title: "Local Mix".into(),
            description: None,
            cover_url: None,
            source_yt_playlist_id: Some("PL_LOCAL".into()),
            tracks: vec![noctune_api::Track::from_youtube(
                "vid1",
                "Song 1".into(),
                vec![],
                None,
                180_000,
                None,
                false,
            )],
            updated_at: 100,
        };
        let mut local_tags = HashMap::new();
        local_tags.insert("yt:vid1".into(), vec!["night".into()]);
        let local_profile = SyncedProfile::from_local(
            &local_settings,
            local_tags,
            HashMap::new(),
            vec![local_hp],
            100,
        );

        let mut remote_profile = SyncedProfile {
            updated_at: 200,
            yt_enabled: true,
            yt_auto_fallback: false,
            yt_auto_uncensor: true,
            yt_unified_search: false,
            yt_super_wave_percent: 60,
            yt_use_lan_gateway: false,
            hybrid_playlists: vec![HybridPlaylistRecord {
                id: "ytpl:PL_REMOTE".into(),
                kind: 2002,
                title: "Remote Mix".into(),
                description: None,
                cover_url: None,
                source_yt_playlist_id: Some("PL_REMOTE".into()),
                tracks: vec![noctune_api::Track::from_youtube(
                    "vid2",
                    "Song 2".into(),
                    vec![],
                    None,
                    210_000,
                    None,
                    true,
                )],
                updated_at: 200,
            }],
            ..Default::default()
        };
        remote_profile
            .track_tags
            .insert("yt:vid2".into(), vec!["drive".into()]);
        remote_profile.track_ratings.insert("yt:vid2".into(), 5);

        let (merged, changed_local, remote_needs_push) =
            SyncedProfile::merge_for_policy(&local_profile, &remote_profile, false, false);
        assert!(changed_local);
        assert!(remote_needs_push);
        assert!(merged.yt_enabled);
        assert!(!merged.yt_auto_fallback);
        assert!(!merged.yt_unified_search);
        assert_eq!(merged.yt_super_wave_percent, 60);
        assert!(!merged.yt_use_lan_gateway);
        assert_eq!(merged.hybrid_playlists.len(), 2);
        assert_eq!(merged.track_tags["yt:vid1"], vec!["night"]);
        assert_eq!(merged.track_tags["yt:vid2"], vec!["drive"]);
        assert_eq!(merged.track_ratings["yt:vid2"], 5);

        merged.apply_to_settings_with_policy(&mut local_settings, false, false);
        // Synced fields adopted from remote:
        assert!(local_settings.yt_music.enabled);
        assert!(!local_settings.yt_music.auto_fallback);
        assert!(!local_settings.yt_music.unified_search);
        assert_eq!(local_settings.yt_music.super_wave_yt_percent, 60);
        assert!(!local_settings.yt_music.use_lan_gateway);
        // Strictly device-local fields MUST remain untouched:
        assert_eq!(local_settings.yt_music.proxy_url, "socks5h://127.0.0.1:1080");
        assert!(local_settings.yt_music.lan_gateway_host_enabled);
        assert_eq!(local_settings.yt_music.lan_gateway_port, 47481);
        assert!(local_settings.yt_music.yt_dlp_fallback);

        // Legacy profile JSON without YT fields still deserializes cleanly via #[serde(default)]
        let legacy_json = r#"{"version":1,"updated_at":1,"theme_accent":"gold"}"#;
        let legacy: SyncedProfile = serde_json::from_str(legacy_json).unwrap();
        assert!(legacy.yt_enabled);
        assert_eq!(legacy.yt_super_wave_percent, 25);
        assert!(legacy.hybrid_playlists.is_empty());
        assert_eq!(legacy.layout_mode, noctune_cache::LayoutMode::Classic);
        assert_eq!(
            legacy.desktop_glass_material,
            noctune_cache::GlassMaterialMode::Regular
        );
    }

    #[test]
    fn liquid_glass_layout_and_material_sync_roundtrip_and_preserve_mobile() {
        let mut desktop_settings = AppSettings {
            layout_mode: noctune_cache::LayoutMode::LiquidGlass,
            desktop_glass_material: noctune_cache::GlassMaterialMode::Solid,
            ..Default::default()
        };
        let local = SyncedProfile::from_local(
            &desktop_settings,
            HashMap::new(),
            HashMap::new(),
            Vec::new(),
            100,
        );
        let remote_json = serde_json::to_string(&local).unwrap();
        let parsed: SyncedProfile = serde_json::from_str(&remote_json).unwrap();
        assert_eq!(parsed.layout_mode, noctune_cache::LayoutMode::LiquidGlass);
        assert_eq!(
            parsed.desktop_glass_material,
            noctune_cache::GlassMaterialMode::Solid
        );

        let mut second_desktop = AppSettings::default();
        parsed.apply_to_settings_with_policy(&mut second_desktop, false, false);
        assert_eq!(
            second_desktop.layout_mode,
            noctune_cache::LayoutMode::LiquidGlass
        );
        assert_eq!(
            second_desktop.desktop_glass_material,
            noctune_cache::GlassMaterialMode::Solid
        );

        // Mobile retains its own Classic layout when desktop syncs LiquidGlass.
        let mut mobile_settings = AppSettings::default();
        parsed.apply_to_settings_with_policy(&mut mobile_settings, true, false);
        assert_eq!(mobile_settings.layout_mode, noctune_cache::LayoutMode::Classic);
        assert_eq!(
            mobile_settings.desktop_glass_material,
            noctune_cache::GlassMaterialMode::Regular
        );
        desktop_settings.layout_mode = noctune_cache::LayoutMode::Classic;
        assert_eq!(desktop_settings.layout_mode, noctune_cache::LayoutMode::Classic);
    }
}
