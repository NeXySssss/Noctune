//! Bounded rolling disk cache for streamed tracks (`<cache_dir>/stream_cache/`).
//!
//! Stores decrypted audio files completed via 128 KiB HTTP Range chunks so driving
//! through flaky cellular coverage or tunnels keeps playing seamlessly with instant seek.

use anyhow::{Context, Result};
use futures_util::StreamExt;
use noctune_api::{decode_hex_key, decrypt_encraw_in_place, AudioQuality};
use reqwest::Client;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use uuid::Uuid;

pub const STREAM_CACHE_MAX_BYTES: u64 = if cfg!(any(target_os = "android", target_os = "ios")) {
    150 * 1024 * 1024
} else {
    300 * 1024 * 1024
};
const MAX_STREAM_DOWNLOAD_BYTES: u64 = if cfg!(any(target_os = "android", target_os = "ios")) {
    150 * 1024 * 1024
} else {
    256 * 1024 * 1024
};
const MAX_SANITIZED_ID_LEN: usize = 120;
const MAX_CACHED_ROUTED_CLIENTS: usize = 16;
const PREFETCH_CHUNK_SIZE: u64 = 128 * 1024;
const STALE_PART_MAX_AGE: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CachedStreamEntry {
    pub path: PathBuf,
    pub tier: AudioQuality,
    pub codec: String,
    pub size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r128_lufs: Option<f32>,
}

pub struct StreamCache {
    dir: PathBuf,
    max_bytes: u64,
    routed_clients: parking_lot::Mutex<HashMap<Option<String>, Client>>,
    inflight: parking_lot::Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

struct InflightSlotGuard<'a> {
    map: &'a parking_lot::Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    key: String,
    _lock: tokio::sync::OwnedMutexGuard<()>,
}

impl Drop for InflightSlotGuard<'_> {
    fn drop(&mut self) {
        let mut map = self.map.lock();
        if let Some(entry) = map.get(&self.key)
            && Arc::strong_count(entry) == 2
        {
            map.remove(&self.key);
        }
    }
}

struct PartFileGuard {
    path: PathBuf,
    armed: bool,
}

impl PartFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for PartFileGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

fn sanitize_id(track_id: &str) -> String {
    let mut out = String::with_capacity(track_id.len().min(MAX_SANITIZED_ID_LEN));
    for c in track_id.chars() {
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
            out.push(c);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        return "unknown".to_string();
    }
    if out.len() <= MAX_SANITIZED_ID_LEN {
        return out;
    }
    let digest = hex::encode(Sha256::digest(track_id.as_bytes()));
    // `out` contains only ASCII bytes, so slicing at 80 is always on a UTF-8 char boundary.
    format!("{}_{}", &out[..80], &digest[..32])
}

fn tier_tag(tier: AudioQuality) -> &'static str {
    match tier {
        AudioQuality::Lossless => "lossless",
        AudioQuality::High => "high",
        AudioQuality::Standard => "standard",
    }
}

#[cfg(test)]
fn parse_tier_tag(tag: &str) -> Option<AudioQuality> {
    match tag {
        "lossless" => Some(AudioQuality::Lossless),
        "high" => Some(AudioQuality::High),
        "standard" => Some(AudioQuality::Standard),
        _ => None,
    }
}

fn tier_candidates_at_least(requested: AudioQuality) -> &'static [AudioQuality] {
    match requested {
        AudioQuality::Lossless => &[AudioQuality::Lossless],
        AudioQuality::High => &[AudioQuality::High, AudioQuality::Lossless],
        AudioQuality::Standard => &[
            AudioQuality::Standard,
            AudioQuality::High,
            AudioQuality::Lossless,
        ],
    }
}

fn normalize_ext(codec_hint: &str) -> &'static str {
    let lower = codec_hint.trim().to_ascii_lowercase();
    if lower.contains("flac") {
        "flac"
    } else if lower.contains("mp4") || lower.contains("m4a") {
        "m4a"
    } else if lower.contains("aac") {
        "aac"
    } else if lower.contains("webm") || lower.contains("weba") {
        "webm"
    } else if lower.contains("mka") {
        "mka"
    } else if lower.contains("ogg") || lower.contains("opus") {
        "ogg"
    } else {
        "mp3"
    }
}

/// Canonical disk-cache key for YouTube streams (including Fallback / Uncut),
/// ensuring YT audio is NEVER stored under a Yandex track ID.
pub fn yt_stream_cache_key(video_id: &str) -> String {
    let clean = video_id
        .trim()
        .strip_prefix(noctune_api::YT_ID_PREFIX)
        .unwrap_or(video_id.trim())
        .trim();
    format!("{}{clean}", noctune_api::YT_ID_PREFIX)
}

fn build_routed_cache_client(proxy_url: Option<&str>) -> Result<Client> {
    let mut builder = Client::builder()
        .connect_timeout(Duration::from_secs(12))
        .read_timeout(Duration::from_secs(20))
        .tcp_keepalive(Duration::from_secs(20))
        .pool_max_idle_per_host(4);
    if let Some(raw) = proxy_url.map(str::trim).filter(|s| !s.is_empty()) {
        let normalized = noctune_ytmusic::normalize_yt_proxy_url(raw)
            .map_err(|e| anyhow::anyhow!("invalid YT cache proxy URL: {e}"))?;
        let proxy = reqwest::Proxy::all(&normalized)
            .with_context(|| format!("invalid reqwest proxy URL: {normalized}"))?;
        builder = builder.proxy(proxy);
    } else {
        builder = builder.no_proxy();
    }
    builder
        .build()
        .context("failed to build routed stream cache HTTP client")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ContentRange {
    start: Option<u64>,
    total: Option<u64>,
}

fn parse_content_range(headers: &reqwest::header::HeaderMap) -> Option<ContentRange> {
    let val = headers.get("content-range")?.to_str().ok()?.trim();
    let prefix = val.get(..6)?;
    if !prefix.eq_ignore_ascii_case("bytes ") {
        return None;
    }
    let rest = val.get(6..)?.trim();
    let (range_part, total_part) = rest.split_once('/')?;
    let total = total_part.trim().parse::<u64>().ok();
    let range_trimmed = range_part.trim();
    let start = if range_trimmed == "*" {
        None
    } else {
        let (s, _) = range_trimmed.split_once('-')?;
        Some(s.trim().parse::<u64>().ok()?)
    };
    Some(ContentRange { start, total })
}

fn parse_content_range_total(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    parse_content_range(headers)?.total
}

fn is_fatal_status(code: u16) -> bool {
    matches!(code, 401 | 403 | 404 | 410 | 451)
}

fn touch_mtime(path: &Path) {
    if let Ok(file) = std::fs::OpenOptions::new().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

fn lufs_sidecar_path_in(dir: &Path, track_id: &str, tier: AudioQuality) -> PathBuf {
    dir.join(format!("{}__{}.lufs", sanitize_id(track_id), tier_tag(tier)))
}

fn read_entry_r128_lufs_in(dir: &Path, track_id: &str, tier: AudioQuality) -> Option<f32> {
    let raw = std::fs::read_to_string(lufs_sidecar_path_in(dir, track_id, tier)).ok()?;
    raw.trim().parse::<f32>().ok().filter(|v| v.is_finite())
}

fn find_tier_file_in(dir: &Path, track_id: &str, tier: AudioQuality) -> Option<CachedStreamEntry> {
    let prefix = format!("{}__{}.", sanitize_id(track_id), tier_tag(tier));
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.ends_with(".part") || name.ends_with(".lufs") || !name.starts_with(&prefix) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() || meta.len() == 0 {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("mp3")
            .to_ascii_lowercase();
        touch_mtime(&path);
        return Some(CachedStreamEntry {
            path,
            tier,
            codec: ext,
            size_bytes: meta.len(),
            r128_lufs: read_entry_r128_lufs_in(dir, track_id, tier),
        });
    }
    None
}

fn get_exact_in(dir: &Path, track_id: &str, requested: AudioQuality) -> Option<CachedStreamEntry> {
    for &tier in tier_candidates_at_least(requested) {
        if let Some(entry) = find_tier_file_in(dir, track_id, tier) {
            return Some(entry);
        }
    }
    None
}

fn enforce_budget_in(
    dir: &Path,
    max_bytes: u64,
    protected_track_id: Option<&str>,
    protected_path: Option<&Path>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let protected_prefix = protected_track_id.map(|id| format!("{}__", sanitize_id(id)));
    let mut files: Vec<(SystemTime, PathBuf, u64, bool)> = Vec::new();
    let mut total = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        if matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("part" | "lufs")
        ) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let is_protected = protected_path == Some(path.as_path())
            || protected_prefix
                .as_deref()
                .is_some_and(|p| name.starts_with(p));
        let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let len = meta.len();
        total = total.saturating_add(len);
        files.push((mtime, path, len, is_protected));
    }
    if total <= max_bytes {
        return;
    }
    files.sort_by_key(|(mtime, _, _, _)| *mtime);
    for (_, path, len, is_protected) in files {
        if total <= max_bytes {
            break;
        }
        if is_protected {
            continue;
        }
        if std::fs::remove_file(&path).is_ok() {
            let _ = std::fs::remove_file(path.with_extension("lufs"));
            total = total.saturating_sub(len);
        }
    }
}

fn rename_part_to_final(part_path: &Path, final_path: &Path) -> Result<(u64, bool)> {
    #[cfg(windows)]
    let max_attempts: u64 = 5;
    #[cfg(not(windows))]
    let max_attempts: u64 = 1;

    let mut last_err = None;
    for attempt in 0..max_attempts {
        match std::fs::rename(part_path, final_path) {
            Ok(()) => {
                let len = std::fs::metadata(final_path).map(|m| m.len()).unwrap_or(0);
                return Ok((len, true));
            }
            Err(e) => {
                last_err = Some(e);
                if attempt + 1 < max_attempts {
                    std::thread::sleep(Duration::from_millis(20 * (attempt + 1)));
                }
            }
        }
    }
    if let Ok(meta) = std::fs::metadata(final_path)
        && meta.is_file()
        && meta.len() > 0
    {
        return Ok((meta.len(), false));
    }
    let err = last_err
        .map(anyhow::Error::from)
        .unwrap_or_else(|| anyhow::anyhow!("unknown rename failure"));
    Err(err.context(format!(
        "failed to commit cache file {}",
        final_path.display()
    )))
}

enum StreamReadError {
    Cancelled,
    TooLarge,
    Io(anyhow::Error),
}

async fn stream_response_to_file(
    resp: reqwest::Response,
    file: &mut tokio::fs::File,
    key: Option<&[u8; 16]>,
    start_offset: u64,
    cancel: &(dyn Fn() -> bool + Sync),
) -> std::result::Result<u64, StreamReadError> {
    let mut stream = resp.bytes_stream();
    let mut written = 0u64;
    while let Some(chunk_res) = stream.next().await {
        if cancel() {
            return Err(StreamReadError::Cancelled);
        }
        let chunk = chunk_res.map_err(|e| StreamReadError::Io(anyhow::anyhow!("body failed: {e}")))?;
        let next_pos = start_offset
            .saturating_add(written)
            .saturating_add(chunk.len() as u64);
        if next_pos > MAX_STREAM_DOWNLOAD_BYTES {
            return Err(StreamReadError::TooLarge);
        }
        if let Some(k) = key {
            let mut buf = chunk.to_vec();
            decrypt_encraw_in_place(k, start_offset.saturating_add(written), &mut buf);
            file.write_all(&buf)
                .await
                .map_err(|e| StreamReadError::Io(e.into()))?;
        } else {
            file.write_all(&chunk)
                .await
                .map_err(|e| StreamReadError::Io(e.into()))?;
        }
        written = written.saturating_add(chunk.len() as u64);
    }
    Ok(written)
}

impl StreamCache {
    pub fn open_default() -> Self {
        let dir = noctune_cache::cache_dir().join("stream_cache");
        Self::new(dir, STREAM_CACHE_MAX_BYTES)
    }

    pub fn new(dir: PathBuf, max_bytes: u64) -> Self {
        let _ = std::fs::create_dir_all(&dir);
        let cache = Self {
            dir,
            max_bytes,
            routed_clients: parking_lot::Mutex::new(HashMap::new()),
            inflight: parking_lot::Mutex::new(HashMap::new()),
        };
        cache.sweep_stale_parts();
        cache
    }

    fn get_or_build_routed_client(&self, proxy_url: Option<&str>) -> Result<Client> {
        let key = proxy_url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if let Some(existing) = self.routed_clients.lock().get(&key).cloned() {
            return Ok(existing);
        }
        let client = build_routed_cache_client(key.as_deref())?;
        let mut cache = self.routed_clients.lock();
        if cache.len() >= MAX_CACHED_ROUTED_CLIENTS {
            cache.clear();
        }
        cache.insert(key, client.clone());
        Ok(client)
    }

    async fn acquire_inflight(
        &self,
        track_id: &str,
        tier: AudioQuality,
        cancel: &(dyn Fn() -> bool + Sync),
    ) -> Result<InflightSlotGuard<'_>> {
        let key = format!("{}__{}", sanitize_id(track_id), tier_tag(tier));
        let slot = {
            let mut map = self.inflight.lock();
            if let Some(existing) = map.get(&key) {
                Arc::clone(existing)
            } else {
                let m = Arc::new(tokio::sync::Mutex::new(()));
                map.insert(key.clone(), Arc::clone(&m));
                m
            }
        };
        loop {
            if let Ok(lock) = Arc::clone(&slot).try_lock_owned() {
                return Ok(InflightSlotGuard {
                    map: &self.inflight,
                    key,
                    _lock: lock,
                });
            }
            if cancel() {
                let mut map = self.inflight.lock();
                if let Some(entry) = map.get(&key)
                    && Arc::strong_count(entry) == 2
                {
                    map.remove(&key);
                }
                anyhow::bail!("prefetch cancelled");
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    fn sweep_stale_parts(&self) {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return;
        };
        let now = SystemTime::now();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("part") {
                continue;
            }
            let stale = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| now.duration_since(t).ok())
                .is_some_and(|age| age > STALE_PART_MAX_AGE);
            if stale {
                let _ = std::fs::remove_file(&path);
            }
        }
    }

    fn lufs_sidecar_path(&self, track_id: &str, tier: AudioQuality) -> PathBuf {
        lufs_sidecar_path_in(&self.dir, track_id, tier)
    }

    pub fn set_entry_r128_lufs(&self, track_id: &str, tier: AudioQuality, r128_lufs: Option<f32>) {
        let path = self.lufs_sidecar_path(track_id, tier);
        match r128_lufs.filter(|v| v.is_finite()) {
            Some(lufs) => {
                let _ = std::fs::create_dir_all(&self.dir);
                let _ = std::fs::write(&path, format!("{lufs:.4}"));
            }
            None => {
                let _ = std::fs::remove_file(&path);
            }
        }
    }

    /// Return a cached file whose quality is at least `requested` (reading local disk costs 0 network).
    pub fn get_exact(&self, track_id: &str, requested: AudioQuality) -> Option<CachedStreamEntry> {
        get_exact_in(&self.dir, track_id, requested)
    }

    /// Emergency offline/error fallback returning the highest-quality cached copy of any tier.
    pub fn get_any_fallback(&self, track_id: &str) -> Option<CachedStreamEntry> {
        for tier in [
            AudioQuality::Lossless,
            AudioQuality::High,
            AudioQuality::Standard,
        ] {
            if let Some(entry) = find_tier_file_in(&self.dir, track_id, tier) {
                return Some(entry);
            }
        }
        None
    }

    fn final_path(&self, track_id: &str, tier: AudioQuality, codec_hint: &str) -> PathBuf {
        let ext = normalize_ext(codec_hint);
        self.dir
            .join(format!("{}__{}.{}", sanitize_id(track_id), tier_tag(tier), ext))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn download_to_cache(
        &self,
        http: &Client,
        track_id: &str,
        tier: AudioQuality,
        url: &str,
        key_hex: Option<&str>,
        codec_hint: &str,
        cancel: &(dyn Fn() -> bool + Sync),
        protected_track_id: Option<&str>,
    ) -> Result<CachedStreamEntry> {
        self.download_to_cache_routed(
            Some(http),
            None,
            &[],
            track_id,
            tier,
            url,
            key_hex,
            codec_hint,
            cancel,
            protected_track_id,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn download_to_cache_routed(
        &self,
        http: Option<&Client>,
        proxy_url: Option<&str>,
        headers: &[(String, String)],
        track_id: &str,
        tier: AudioQuality,
        url: &str,
        key_hex: Option<&str>,
        codec_hint: &str,
        cancel: &(dyn Fn() -> bool + Sync),
        protected_track_id: Option<&str>,
    ) -> Result<CachedStreamEntry> {
        let dir_check = self.dir.clone();
        let tid_check = track_id.to_string();
        if let Some(existing) =
            tokio::task::spawn_blocking(move || get_exact_in(&dir_check, &tid_check, tier))
                .await
                .context("stream cache lookup task failed")?
        {
            return Ok(existing);
        }

        let _inflight_guard = self.acquire_inflight(track_id, tier, cancel).await?;

        // Re-check after acquiring the per-(track_id, tier) lock so coalesced waiters reuse the file.
        let dir_recheck = self.dir.clone();
        let tid_recheck = track_id.to_string();
        if let Some(existing) =
            tokio::task::spawn_blocking(move || get_exact_in(&dir_recheck, &tid_recheck, tier))
                .await
                .context("stream cache lookup task failed")?
        {
            return Ok(existing);
        }

        tokio::fs::create_dir_all(&self.dir)
            .await
            .context("failed to create stream_cache dir")?;

        let owned_client;
        let active_http: &Client = match (proxy_url.map(str::trim).filter(|s| !s.is_empty()), http) {
            (Some(proxy), _) => {
                owned_client = self.get_or_build_routed_client(Some(proxy))?;
                &owned_client
            }
            (None, Some(c)) => c,
            (None, None) => {
                owned_client = self.get_or_build_routed_client(None)?;
                &owned_client
            }
        };

        let key = match key_hex {
            Some(h) if !h.trim().is_empty() => Some(decode_hex_key(h)?),
            _ => None,
        };
        let final_path = self.final_path(track_id, tier, codec_hint);
        let ext = normalize_ext(codec_hint).to_string();
        let part_path = self.dir.join(format!(
            "{}__{}.{}.{}.part",
            sanitize_id(track_id),
            tier_tag(tier),
            ext,
            Uuid::new_v4().simple()
        ));
        let mut guard = PartFileGuard::new(part_path.clone());
        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&part_path)
            .await
            .with_context(|| format!("failed to create temp cache file {}", part_path.display()))?;

        enum ChunkResult {
            Full200Done { written: u64 },
            Range206Done { bytes_written: u64, reported_total: Option<u64> },
            Eof416 { reported_total: Option<u64> },
        }

        const BACKOFF_MS: [u64; 3] = [300, 800, 1500];
        let mut offset: u64 = 0;
        let mut total_len: Option<u64> = None;

        loop {
            if cancel() {
                anyhow::bail!("prefetch cancelled");
            }
            if let Some(total) = total_len
                && offset >= total
            {
                break;
            }
            let end = match total_len {
                Some(total) => (offset + PREFETCH_CHUNK_SIZE - 1).min(total.saturating_sub(1)),
                None => offset + PREFETCH_CHUNK_SIZE - 1,
            };
            let mut range = format!("bytes={offset}-{end}");
            let mut chunk_ok: Option<ChunkResult> = None;
            let mut last_err = None;
            let allow_yt_403_warmup = offset == 0 && noctune_cache::is_youtube_media_host(url);
            const YT_403_WARMUP_MS: [u64; 5] = [250, 350, 450, 600, 800];
            let mut transient_idx = 0usize;
            let mut yt_403_idx = 0usize;

            loop {
                if cancel() {
                    anyhow::bail!("prefetch cancelled");
                }
                let started = std::time::Instant::now();
                let mut req = active_http.get(url).header("Range", &range);
                for (name, value) in headers {
                    if !name.eq_ignore_ascii_case("range") && !name.eq_ignore_ascii_case("host") {
                        req = req.header(name.as_str(), value.as_str());
                    }
                }
                let resp = match req.send().await {
                    Ok(r) => r,
                    Err(e) => {
                        noctune_audio::source::record_network_issue();
                        last_err = Some(format!("request failed: {e}"));
                        if transient_idx < BACKOFF_MS.len() {
                            let ms = BACKOFF_MS[transient_idx];
                            transient_idx += 1;
                            if sleep_cancel_aware(ms, cancel).await {
                                anyhow::bail!("prefetch cancelled");
                            }
                            continue;
                        }
                        break;
                    }
                };
                let status = resp.status();
                let code = status.as_u16();
                if code == 416 {
                    let reported_total = parse_content_range_total(resp.headers());
                    if offset > 0
                        && (reported_total == Some(offset)
                            || (reported_total.is_none() && total_len.is_none()))
                    {
                        chunk_ok = Some(ChunkResult::Eof416 { reported_total });
                        break;
                    }
                    anyhow::bail!(
                        "prefetch HTTP 416 at offset {offset} (reported={reported_total:?}, expected={total_len:?})"
                    );
                }
                if code != 200 && code != 206 {
                    if code == 403 && allow_yt_403_warmup && yt_403_idx < YT_403_WARMUP_MS.len() {
                        let ms = YT_403_WARMUP_MS[yt_403_idx];
                        yt_403_idx += 1;
                        if sleep_cancel_aware(ms, cancel).await {
                            anyhow::bail!("prefetch cancelled");
                        }
                        continue;
                    }
                    if is_fatal_status(code) {
                        anyhow::bail!("prefetch fatal HTTP {code}");
                    }
                    noctune_audio::source::record_network_issue();
                    last_err = Some(format!("HTTP {status}"));
                    if transient_idx < BACKOFF_MS.len() {
                        let ms = BACKOFF_MS[transient_idx];
                        transient_idx += 1;
                        if sleep_cancel_aware(ms, cancel).await {
                            anyhow::bail!("prefetch cancelled");
                        }
                        continue;
                    }
                    break;
                }

                if code == 200 {
                    let expected_len = resp.content_length();
                    if let Some(cl) = expected_len
                        && cl > MAX_STREAM_DOWNLOAD_BYTES
                    {
                        anyhow::bail!("prefetch exceeds maximum allowed file size");
                    }
                    // Server returned full body from byte 0 (even if offset > 0): rewind and restart cleanly.
                    file.set_len(0).await?;
                    file.seek(SeekFrom::Start(0)).await?;
                    offset = 0;
                    total_len = None;
                    range = format!("bytes=0-{}", PREFETCH_CHUNK_SIZE - 1);

                    let stream_res =
                        stream_response_to_file(resp, &mut file, key.as_ref(), 0, cancel).await;
                    match stream_res {
                        Ok(written) => {
                            if let Some(cl) = expected_len
                                && written != cl
                            {
                                noctune_audio::source::record_network_issue();
                                last_err = Some(format!("incomplete 200 body: {written}/{cl}"));
                                file.set_len(0).await?;
                                file.seek(SeekFrom::Start(0)).await?;
                                if transient_idx < BACKOFF_MS.len() {
                                    let ms = BACKOFF_MS[transient_idx];
                                    transient_idx += 1;
                                    if sleep_cancel_aware(ms, cancel).await {
                                        anyhow::bail!("prefetch cancelled");
                                    }
                                    continue;
                                }
                                break;
                            }
                            noctune_audio::source::record_network_sample(
                                written.min(usize::MAX as u64) as usize,
                                started.elapsed(),
                            );
                            chunk_ok = Some(ChunkResult::Full200Done { written });
                            break;
                        }
                        Err(StreamReadError::Cancelled) => {
                            anyhow::bail!("prefetch cancelled");
                        }
                        Err(StreamReadError::TooLarge) => {
                            anyhow::bail!("prefetch exceeds maximum allowed file size");
                        }
                        Err(StreamReadError::Io(e)) => {
                            if cancel() {
                                anyhow::bail!("prefetch cancelled");
                            }
                            noctune_audio::source::record_network_issue();
                            last_err = Some(e.to_string());
                            file.set_len(0).await?;
                            file.seek(SeekFrom::Start(0)).await?;
                            if transient_idx < BACKOFF_MS.len() {
                                let ms = BACKOFF_MS[transient_idx];
                                transient_idx += 1;
                                if sleep_cancel_aware(ms, cancel).await {
                                    anyhow::bail!("prefetch cancelled");
                                }
                                continue;
                            }
                            break;
                        }
                    }
                }

                // 206 Partial Content
                let parsed_range = parse_content_range(resp.headers());
                if let Some(start) = parsed_range.and_then(|r| r.start)
                    && start != offset
                {
                    anyhow::bail!(
                        "unexpected Content-Range start {start} (expected {offset})"
                    );
                }
                let reported_total = parsed_range.and_then(|r| r.total);
                let expected_chunk_len = resp.content_length();
                let chunk_start = offset;
                let stream_res =
                    stream_response_to_file(resp, &mut file, key.as_ref(), chunk_start, cancel)
                        .await;
                match stream_res {
                    Ok(bytes_written) => {
                        if let Some(cl) = expected_chunk_len
                            && bytes_written != cl
                        {
                            noctune_audio::source::record_network_issue();
                            last_err = Some(format!("incomplete 206 chunk: {bytes_written}/{cl}"));
                            file.set_len(chunk_start).await?;
                            file.seek(SeekFrom::Start(chunk_start)).await?;
                            if transient_idx < BACKOFF_MS.len() {
                                let ms = BACKOFF_MS[transient_idx];
                                transient_idx += 1;
                                if sleep_cancel_aware(ms, cancel).await {
                                    anyhow::bail!("prefetch cancelled");
                                }
                                continue;
                            }
                            break;
                        }
                        noctune_audio::source::record_network_sample(
                            bytes_written.min(usize::MAX as u64) as usize,
                            started.elapsed(),
                        );
                        chunk_ok = Some(ChunkResult::Range206Done {
                            bytes_written,
                            reported_total,
                        });
                        break;
                    }
                    Err(StreamReadError::Cancelled) => {
                        anyhow::bail!("prefetch cancelled");
                    }
                    Err(StreamReadError::TooLarge) => {
                        anyhow::bail!("prefetch exceeds maximum allowed file size");
                    }
                    Err(StreamReadError::Io(e)) => {
                        if cancel() {
                            anyhow::bail!("prefetch cancelled");
                        }
                        noctune_audio::source::record_network_issue();
                        last_err = Some(e.to_string());
                        file.set_len(chunk_start).await?;
                        file.seek(SeekFrom::Start(chunk_start)).await?;
                        if transient_idx < BACKOFF_MS.len() {
                            let ms = BACKOFF_MS[transient_idx];
                            transient_idx += 1;
                            if sleep_cancel_aware(ms, cancel).await {
                                anyhow::bail!("prefetch cancelled");
                            }
                            continue;
                        }
                        break;
                    }
                }
            }

            let Some(result) = chunk_ok else {
                anyhow::bail!(
                    "prefetch chunk failed at {offset}: {}",
                    last_err.unwrap_or_else(|| "unknown error".into())
                );
            };
            match result {
                ChunkResult::Full200Done { written } => {
                    offset = written;
                    total_len = Some(written);
                    break;
                }
                ChunkResult::Eof416 { reported_total } => {
                    if let Some(t) = reported_total {
                        total_len = Some(t);
                    }
                    break;
                }
                ChunkResult::Range206Done {
                    bytes_written,
                    reported_total,
                } => {
                    if let Some(t) = reported_total {
                        total_len = Some(t);
                    }
                    if bytes_written == 0 {
                        break;
                    }
                    offset = offset.saturating_add(bytes_written);
                    // When `total_len` is unknown, do not assume a short 206 means EOF;
                    // continue until empty body or 416 confirms EOF.
                }
            }
        }

        if let Some(expected) = total_len
            && offset != expected
        {
            anyhow::bail!("incomplete prefetch: got {offset} of {expected} bytes");
        }
        if offset == 0 {
            anyhow::bail!("empty prefetch response");
        }
        file.flush().await?;
        drop(file);

        let dir_commit = self.dir.clone();
        let max_bytes = self.max_bytes;
        let part_commit = part_path.clone();
        let final_commit = final_path.clone();
        let tid_commit = track_id.to_string();
        let protected_commit = protected_track_id.map(str::to_string);
        let (final_size, renamed, r128_lufs) = tokio::task::spawn_blocking(move || {
            let (sz, did_rename) = rename_part_to_final(&part_commit, &final_commit)?;
            touch_mtime(&final_commit);
            enforce_budget_in(
                &dir_commit,
                max_bytes,
                protected_commit.as_deref(),
                Some(&final_commit),
            );
            let lufs = read_entry_r128_lufs_in(&dir_commit, &tid_commit, tier);
            Ok::<_, anyhow::Error>((sz, did_rename, lufs))
        })
        .await
        .context("stream cache commit task failed")??;
        if renamed {
            guard.disarm();
        }

        Ok(CachedStreamEntry {
            path: final_path,
            tier,
            codec: ext,
            size_bytes: if final_size > 0 { final_size } else { offset },
            r128_lufs,
        })
    }

    pub fn enforce_budget(&self, protected_track_id: Option<&str>, protected_path: Option<&Path>) {
        enforce_budget_in(&self.dir, self.max_bytes, protected_track_id, protected_path);
    }

    pub fn total_bytes(&self) -> u64 {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return 0;
        };
        let mut sum = 0u64;
        for entry in entries.flatten() {
            let path = entry.path();
            if matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("part" | "lufs")
            ) {
                continue;
            }
            if let Ok(meta) = entry.metadata()
                && meta.is_file()
            {
                sum = sum.saturating_add(meta.len());
            }
        }
        sum
    }

    pub fn clear(&self) -> Result<()> {
        if let Ok(entries) = std::fs::read_dir(&self.dir) {
            for entry in entries.flatten() {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        Ok(())
    }

    /// Helper for inspecting parsed tier from a cache filename (used in tests/diagnostics).
    #[cfg(test)]
    pub fn parsed_tier_of(path: &Path) -> Option<AudioQuality> {
        let stem = path.file_stem()?.to_str()?;
        let (_, tag) = stem.rsplit_once("__")?;
        parse_tier_tag(tag)
    }
}

async fn sleep_cancel_aware(total_ms: u64, cancel: &(dyn Fn() -> bool + Sync)) -> bool {
    let mut waited = 0u64;
    while waited < total_ms {
        if cancel() {
            return true;
        }
        let step = (total_ms - waited).min(100);
        tokio::time::sleep(Duration::from_millis(step)).await;
        waited += step;
    }
    cancel()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "noctune_stream_cache_{name}_{}",
            Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn stream_cache_put_lookup_fallback_and_lru_eviction() {
        let dir = temp_dir("lru");
        let cache = StreamCache::new(dir.clone(), 200);

        let write_entry = |id: &str, tier: AudioQuality, ext: &str, size: usize| {
            let p = dir.join(format!("{}__{}.{}", sanitize_id(id), tier_tag(tier), ext));
            std::fs::write(&p, vec![b'A'; size]).unwrap();
            p
        };

        let p1 = write_entry("t1", AudioQuality::Lossless, "flac", 100);
        std::thread::sleep(Duration::from_millis(15));
        let _p2 = write_entry("t2", AudioQuality::Standard, "aac", 100);
        std::thread::sleep(Duration::from_millis(15));

        // Exact lookup + upgrade-free hit (Lossless satisfies Standard request)
        assert_eq!(
            cache.get_exact("t1", AudioQuality::Standard).unwrap().tier,
            AudioQuality::Lossless
        );
        // Emergency fallback returns Standard when Lossless is requested but absent
        assert!(cache.get_exact("t2", AudioQuality::Lossless).is_none());
        assert_eq!(
            cache.get_any_fallback("t2").unwrap().tier,
            AudioQuality::Standard
        );
        assert_eq!(StreamCache::parsed_tier_of(&p1), Some(AudioQuality::Lossless));

        // Make t1 strictly oldest, then protect it while adding t3 -> t2 must be evicted instead of t1!
        std::fs::OpenOptions::new()
            .write(true)
            .open(&p1)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(60))
            .unwrap();
        let p3 = write_entry("t3", AudioQuality::High, "m4a", 100);
        cache.enforce_budget(Some("t1"), Some(&p3));
        assert!(cache.get_any_fallback("t1").is_some());
        assert!(cache.get_any_fallback("t2").is_none());
        assert!(cache.get_any_fallback("t3").is_some());
        assert_eq!(cache.total_bytes(), 200);

        // Partial files are ignored
        std::fs::write(dir.join("t9__standard.mp3.abc.part"), b"partial").unwrap();
        assert!(cache.get_any_fallback("t9").is_none());
        assert_eq!(cache.total_bytes(), 200);

        cache.clear().unwrap();
        assert_eq!(cache.total_bytes(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn stream_cache_ignores_partial_files_and_atomic_download_decrypts_encraw() {
        use tokio::io::AsyncReadExt;
        use tokio::net::TcpListener;

        let dir = temp_dir("encraw");
        let cache = StreamCache::new(dir.clone(), 10 * 1024 * 1024);

        let plaintext: Vec<u8> = (0..(PREFETCH_CHUNK_SIZE as usize + 12345))
            .map(|i| (i % 251) as u8)
            .collect();
        let key_bytes: [u8; 16] = [0x11; 16];
        let key_hex = hex::encode(key_bytes);
        let mut encrypted = plaintext.clone();
        // AES-128-CTR is symmetric (XOR keystream), so decrypt == encrypt.
        decrypt_encraw_in_place(&key_bytes, 0, &mut encrypted);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let enc_srv = encrypted.clone();
        let server = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    continue;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                let mut start = 0usize;
                let mut end = enc_srv.len().saturating_sub(1);
                for line in req.lines() {
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("range: bytes=")
                        && let Some((s, e)) = v.trim().split_once('-')
                    {
                        start = s.parse().unwrap_or(0);
                        end = e
                            .parse::<usize>()
                            .unwrap_or(enc_srv.len() - 1)
                            .min(enc_srv.len() - 1);
                    }
                }
                let slice = &enc_srv[start..=end];
                let hdr = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    enc_srv.len(),
                    slice.len()
                );
                let _ = sock.write_all(hdr.as_bytes()).await;
                let _ = sock.write_all(slice).await;
            }
        });

        let http = Client::builder().build().unwrap();
        let url = format!("http://{addr}/track.flac");
        let entry = cache
            .download_to_cache(
                &http,
                "track-enc-1",
                AudioQuality::Lossless,
                &url,
                Some(&key_hex),
                "flac-mp4",
                &|| false,
                Some("track-enc-1"),
            )
            .await
            .unwrap();

        let disk_bytes = std::fs::read(&entry.path).unwrap();
        assert_eq!(disk_bytes, plaintext);
        assert_eq!(entry.codec, "flac");
        assert_eq!(entry.size_bytes, plaintext.len() as u64);

        server.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn stream_cache_routed_supports_webm_mka_custom_headers_and_yt_keys() {
        use tokio::io::AsyncReadExt;
        use tokio::net::TcpListener;

        assert_eq!(normalize_ext("webm"), "webm");
        assert_eq!(normalize_ext("weba"), "webm");
        assert_eq!(normalize_ext("mka"), "mka");
        assert_eq!(yt_stream_cache_key("abc123"), "yt:abc123");
        assert_eq!(yt_stream_cache_key("yt:abc123"), "yt:abc123");

        let dir = temp_dir("yt_routed");
        let cache = StreamCache::new(dir.clone(), 10 * 1024 * 1024);
        let payload = b"WEBM_OPUS_BYTES_1234567890".to_vec();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv_payload = payload.clone();
        let server = tokio::spawn(async move {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            let mut buf = [0u8; 2048];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
            assert!(req.contains("authorization: bearer gw_tok"));
            assert!(req.contains("x-noctune-yt-headers:"));
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                srv_payload.len()
            );
            let _ = sock.write_all(hdr.as_bytes()).await;
            let _ = sock.write_all(&srv_payload).await;
        });

        let yt_key = yt_stream_cache_key("dQw4w9WgXcQ");
        let entry = cache
            .download_to_cache_routed(
                None,
                None,
                &[
                    ("Authorization".to_string(), "Bearer gw_tok".to_string()),
                    (
                        "X-Noctune-Yt-Headers".to_string(),
                        r#"[["User-Agent","TestUA"]]"#.to_string(),
                    ),
                ],
                &yt_key,
                AudioQuality::High,
                &format!("http://{addr}/yt/proxy?url=test"),
                None,
                "webm",
                &|| false,
                Some(&yt_key),
            )
            .await
            .unwrap();

        assert_eq!(entry.codec, "webm");
        assert!(entry.path.to_string_lossy().contains("yt_dQw4w9WgXcQ__high.webm"));
        assert_eq!(std::fs::read(&entry.path).unwrap(), payload);
        assert_eq!(entry.r128_lufs, None);

        cache.set_entry_r128_lufs(&yt_key, AudioQuality::High, Some(-17.5));
        let hit = cache.get_exact(&yt_key, AudioQuality::High).unwrap();
        assert_eq!(hit.r128_lufs, Some(-17.5));

        // Must NOT be stored under any numeric YM track ID
        assert!(cache.get_any_fallback("123456").is_none());

        server.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitize_id_bounds_length_and_avoids_collisions() {
        let long_a = format!("{}alpha", "x".repeat(300));
        let long_b = format!("{}beta", "x".repeat(300));
        let sa = sanitize_id(&long_a);
        let sb = sanitize_id(&long_b);
        assert!(sa.len() <= MAX_SANITIZED_ID_LEN);
        assert!(sb.len() <= MAX_SANITIZED_ID_LEN);
        assert_ne!(sa, sb);
        assert_eq!(sanitize_id(""), "unknown");
    }

    #[test]
    fn parse_content_range_handles_partial_unknown_and_416() {
        let mut h = reqwest::header::HeaderMap::new();
        h.insert("content-range", "bytes 0-127/256".parse().unwrap());
        assert_eq!(
            parse_content_range(&h),
            Some(ContentRange {
                start: Some(0),
                total: Some(256)
            })
        );
        h.insert("content-range", "bytes 128-255/*".parse().unwrap());
        assert_eq!(
            parse_content_range(&h),
            Some(ContentRange {
                start: Some(128),
                total: None
            })
        );
        h.insert("content-range", "bytes */256".parse().unwrap());
        assert_eq!(
            parse_content_range(&h),
            Some(ContentRange {
                start: None,
                total: Some(256)
            })
        );
    }

    #[tokio::test]
    async fn stream_cache_handles_midstream_200_416_eof_and_short_206() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::AsyncReadExt;
        use tokio::net::TcpListener;

        let dir = temp_dir("range_edges");
        let cache = StreamCache::new(dir.clone(), 10 * 1024 * 1024);

        // Exact multiple of PREFETCH_CHUNK_SIZE (128 KiB) to test 416 EOF without Content-Range total.
        let plaintext: Vec<u8> = (0..(PREFETCH_CHUNK_SIZE as usize * 2))
            .map(|i| (i % 253) as u8)
            .collect();
        let key_bytes: [u8; 16] = [0x42; 16];
        let key_hex = hex::encode(key_bytes);
        let mut encrypted = plaintext.clone();
        decrypt_encraw_in_place(&key_bytes, 0, &mut encrypted);

        // Server 1: first request returns short 206 without total; second returns mid-stream 200 OK full body.
        let listener1 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr1 = listener1.local_addr().unwrap();
        let enc1 = encrypted.clone();
        let req_count1 = Arc::new(AtomicUsize::new(0));
        let rc1 = Arc::clone(&req_count1);
        let srv1 = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener1.accept().await else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                let idx = rc1.fetch_add(1, Ordering::SeqCst);
                if idx == 0 {
                    let slice = &enc1[0..4096];
                    let hdr = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-4095/*\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        slice.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(slice).await;
                } else {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        enc1.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(&enc1).await;
                }
            }
        });

        let entry1 = cache
            .download_to_cache_routed(
                None,
                None,
                &[],
                "mid200",
                AudioQuality::High,
                &format!("http://{addr1}/a.mp3"),
                Some(&key_hex),
                "mp3",
                &|| false,
                None,
            )
            .await
            .unwrap();
        assert_eq!(std::fs::read(&entry1.path).unwrap(), plaintext);
        srv1.abort();

        // Server 2: 206 chunks without total, capped at 128 KiB boundary, then 416 on next range.
        let listener2 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr2 = listener2.local_addr().unwrap();
        let enc2 = encrypted.clone();
        let srv2 = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener2.accept().await else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let mut start = 0usize;
                let mut end = enc2.len().saturating_sub(1);
                for line in req.lines() {
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("range: bytes=")
                        && let Some((s, e)) = v.trim().split_once('-')
                    {
                        start = s.parse().unwrap_or(0);
                        end = e.parse().unwrap_or(enc2.len() - 1);
                    }
                }
                if start >= enc2.len() {
                    let hdr = format!(
                        "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        enc2.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    continue;
                }
                // Cap first chunk below 128 KiB to verify short 206 does not truncate!
                let capped_end = if start == 0 {
                    start + 65535
                } else {
                    end.min(enc2.len() - 1)
                };
                let slice = &enc2[start..=capped_end];
                let hdr = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{capped_end}/*\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    slice.len()
                );
                let _ = sock.write_all(hdr.as_bytes()).await;
                let _ = sock.write_all(slice).await;
            }
        });

        let entry2 = cache
            .download_to_cache_routed(
                None,
                None,
                &[],
                "eof416",
                AudioQuality::High,
                &format!("http://{addr2}/b.mp3"),
                Some(&key_hex),
                "mp3",
                &|| false,
                None,
            )
            .await
            .unwrap();
        assert_eq!(std::fs::read(&entry2.path).unwrap(), plaintext);
        srv2.abort();

        let _ = std::fs::remove_dir_all(&dir);
    }
}
