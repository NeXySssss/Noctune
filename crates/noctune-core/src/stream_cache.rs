//! Bounded rolling disk cache for streamed tracks (`<cache_dir>/stream_cache/`).
//!
//! Stores decrypted audio files completed via 128 KiB HTTP Range chunks so driving
//! through flaky cellular coverage or tunnels keeps playing seamlessly with instant seek.

use anyhow::{Context, Result};
use noctune_api::{decode_hex_key, decrypt_encraw_in_place, AudioQuality};
use reqwest::Client;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use uuid::Uuid;

pub const STREAM_CACHE_MAX_BYTES: u64 = if cfg!(any(target_os = "android", target_os = "ios")) {
    150 * 1024 * 1024
} else {
    300 * 1024 * 1024
};
const PREFETCH_CHUNK_SIZE: u64 = 128 * 1024;
const STALE_PART_MAX_AGE: Duration = Duration::from_secs(600);

#[derive(Debug, Clone)]
pub struct CachedStreamEntry {
    pub path: PathBuf,
    pub tier: AudioQuality,
    pub codec: String,
    pub size_bytes: u64,
}

pub struct StreamCache {
    dir: PathBuf,
    max_bytes: u64,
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
    let mut out = String::with_capacity(track_id.len());
    for c in track_id.chars() {
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
            out.push(c);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        "unknown".to_string()
    } else {
        out
    }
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
    } else if lower.contains("ogg") || lower.contains("opus") {
        "ogg"
    } else {
        "mp3"
    }
}

fn parse_content_range_total(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    let val = headers.get("content-range")?.to_str().ok()?;
    let total_str = val.rsplit('/').next()?;
    total_str.trim().parse::<u64>().ok()
}

fn is_fatal_status(code: u16) -> bool {
    matches!(code, 401 | 403 | 404 | 410 | 451)
}

fn touch_mtime(path: &Path) {
    if let Ok(file) = std::fs::OpenOptions::new().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

impl StreamCache {
    pub fn open_default() -> Self {
        let dir = noctune_cache::cache_dir().join("stream_cache");
        Self::new(dir, STREAM_CACHE_MAX_BYTES)
    }

    pub fn new(dir: PathBuf, max_bytes: u64) -> Self {
        let _ = std::fs::create_dir_all(&dir);
        let cache = Self { dir, max_bytes };
        cache.sweep_stale_parts();
        cache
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

    fn find_tier_file(&self, track_id: &str, tier: AudioQuality) -> Option<CachedStreamEntry> {
        let prefix = format!("{}__{}.", sanitize_id(track_id), tier_tag(tier));
        let entries = std::fs::read_dir(&self.dir).ok()?;
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.ends_with(".part") || !name.starts_with(&prefix) {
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
            });
        }
        None
    }

    /// Return a cached file whose quality is at least `requested` (reading local disk costs 0 network).
    pub fn get_exact(&self, track_id: &str, requested: AudioQuality) -> Option<CachedStreamEntry> {
        for &tier in tier_candidates_at_least(requested) {
            if let Some(entry) = self.find_tier_file(track_id, tier) {
                return Some(entry);
            }
        }
        None
    }

    /// Emergency offline/error fallback returning the highest-quality cached copy of any tier.
    pub fn get_any_fallback(&self, track_id: &str) -> Option<CachedStreamEntry> {
        for tier in [
            AudioQuality::Lossless,
            AudioQuality::High,
            AudioQuality::Standard,
        ] {
            if let Some(entry) = self.find_tier_file(track_id, tier) {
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
        if let Some(existing) = self.get_exact(track_id, tier) {
            return Ok(existing);
        }
        std::fs::create_dir_all(&self.dir).context("failed to create stream_cache dir")?;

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
        let mut file = std::fs::File::create(&part_path)
            .with_context(|| format!("failed to create temp cache file {}", part_path.display()))?;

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
            let range = format!("bytes={offset}-{end}");
            let mut chunk_ok = None;
            let mut last_err = None;

            for delay_ms in BACKOFF_MS.iter().copied().map(Some).chain([None]) {
                if cancel() {
                    anyhow::bail!("prefetch cancelled");
                }
                let started = std::time::Instant::now();
                let resp = match http.get(url).header("Range", &range).send().await {
                    Ok(r) => r,
                    Err(e) => {
                        noctune_audio::source::record_network_issue();
                        last_err = Some(format!("request failed: {e}"));
                        if let Some(ms) = delay_ms {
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
                if !status.is_success() && code != 206 {
                    if is_fatal_status(code) {
                        anyhow::bail!("prefetch fatal HTTP {code}");
                    }
                    noctune_audio::source::record_network_issue();
                    last_err = Some(format!("HTTP {status}"));
                    if let Some(ms) = delay_ms {
                        if sleep_cancel_aware(ms, cancel).await {
                            anyhow::bail!("prefetch cancelled");
                        }
                        continue;
                    }
                    break;
                }
                let reported_total = parse_content_range_total(resp.headers());
                let full_200 = code == 200;
                let data = match resp.bytes().await {
                    Ok(b) => b.to_vec(),
                    Err(e) => {
                        noctune_audio::source::record_network_issue();
                        last_err = Some(format!("body failed: {e}"));
                        if let Some(ms) = delay_ms {
                            if sleep_cancel_aware(ms, cancel).await {
                                anyhow::bail!("prefetch cancelled");
                            }
                            continue;
                        }
                        break;
                    }
                };
                noctune_audio::source::record_network_sample(data.len(), started.elapsed());
                chunk_ok = Some((data, reported_total, full_200));
                break;
            }

            let Some((mut data, reported_total, full_200)) = chunk_ok else {
                anyhow::bail!(
                    "prefetch chunk failed at {offset}: {}",
                    last_err.unwrap_or_else(|| "unknown error".into())
                );
            };
            if let Some(t) = reported_total {
                total_len = Some(t);
            }
            if data.is_empty() {
                break;
            }
            if full_200 && offset == 0 {
                // Server ignored Range and sent the whole body in one 200 OK response.
                if let Some(ref k) = key {
                    decrypt_encraw_in_place(k, 0, &mut data);
                }
                file.write_all(&data)?;
                offset = data.len() as u64;
                total_len = Some(offset);
                break;
            }
            if let Some(ref k) = key {
                decrypt_encraw_in_place(k, offset, &mut data);
            }
            file.write_all(&data)?;
            offset = offset.saturating_add(data.len() as u64);
            if total_len.is_none() && (data.len() as u64) < PREFETCH_CHUNK_SIZE {
                break;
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
        file.flush()?;
        drop(file);

        std::fs::rename(&part_path, &final_path)
            .with_context(|| format!("failed to commit cache file {}", final_path.display()))?;
        guard.disarm();
        touch_mtime(&final_path);

        self.enforce_budget(protected_track_id, Some(&final_path));

        Ok(CachedStreamEntry {
            path: final_path,
            tier,
            codec: ext,
            size_bytes: offset,
        })
    }

    pub fn enforce_budget(&self, protected_track_id: Option<&str>, protected_path: Option<&Path>) {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return;
        };
        let protected_prefix = protected_track_id.map(|id| format!("{}__", sanitize_id(id)));
        let mut files: Vec<(SystemTime, PathBuf, u64, bool)> = Vec::new();
        let mut total = 0u64;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("part") {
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
        if total <= self.max_bytes {
            return;
        }
        files.sort_by_key(|(mtime, _, _, _)| *mtime);
        for (_, path, len, is_protected) in files {
            if total <= self.max_bytes {
                break;
            }
            if is_protected {
                continue;
            }
            if std::fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(len);
            }
        }
    }

    pub fn total_bytes(&self) -> u64 {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return 0;
        };
        let mut sum = 0u64;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("part") {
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
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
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
}
