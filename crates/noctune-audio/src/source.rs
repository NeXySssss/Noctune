use anyhow::{Context, Result};
use parking_lot::{Condvar, Mutex};
use reqwest::Client;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use symphonia::core::io::MediaSource;
use noctune_api::{decode_hex_key, decrypt_encraw_in_place};

const CHUNK_SIZE: u64 = 256 * 1024; // 256 KiB HTTP Range chunks (exact multiple of 16 for AES-CTR!)
const MAX_CACHED_CHUNKS: usize = 6; // <= 1.5 MiB max RAM per active stream
const READAHEAD_CHUNKS: u64 = 2; // Keep 512 KiB prefetched ahead of decoder!

/// Shared single-worker HTTP runtime + connection pool for all streaming tracks.
/// Avoids `reqwest::blocking`'s default 16+ hidden `tokio-rt-worker` threads.
static STREAM_HTTP: LazyLock<(tokio::runtime::Runtime, Client)> = LazyLock::new(|| {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .max_blocking_threads(1)
        .thread_name("noctune-audio-http")
        .enable_all()
        .build()
        .expect("failed to build noctune-audio HTTP runtime");
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .pool_max_idle_per_host(4)
        .pool_idle_timeout(Duration::from_secs(60))
        .user_agent("YandexMusicDesktop/5.128.0")
        .build()
        .expect("failed to build shared streaming HTTP client");
    (rt, client)
});

fn run_http<T: Send + 'static>(
    fut: impl std::future::Future<Output = Result<T>> + Send + 'static,
) -> Result<T> {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    STREAM_HTTP.0.spawn(async move {
        let _ = tx.send(fut.await);
    });
    rx.recv().context("noctune-audio HTTP worker channel closed")?
}

fn http_get_range_bytes(url: &str, range: &str) -> Result<(Vec<u8>, Option<u64>)> {
    let url = url.to_string();
    let range = range.to_string();
    run_http(async move {
        let resp = STREAM_HTTP
            .1
            .get(&url)
            .header("Range", range)
            .send()
            .await
            .context("HTTP Range request failed")?;
        let status = resp.status();
        if !status.is_success() && status.as_u16() != 206 {
            anyhow::bail!("HTTP {}", status);
        }
        let total = parse_content_range_total(resp.headers()).or_else(|| resp.content_length());
        let data = resp.bytes().await?.to_vec();
        Ok((data, total))
    })
}

fn http_get_bytes(url: &str) -> Result<Vec<u8>> {
    let url = url.to_string();
    run_http(async move {
        let resp = STREAM_HTTP
            .1
            .get(&url)
            .send()
            .await?
            .error_for_status()?;
        Ok(resp.bytes().await?.to_vec())
    })
}

fn http_get_text(url: &str) -> Result<String> {
    let url = url.to_string();
    run_http(async move {
        let resp = STREAM_HTTP
            .1
            .get(&url)
            .send()
            .await?
            .error_for_status()?;
        Ok(resp.text().await?)
    })
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum TrackMediaInput {
    LocalFile {
        path: PathBuf,
        codec_hint: Option<String>,
    },
    EncrawUrl {
        url: String,
        key_hex: Option<String>,
        codec_hint: Option<String>,
    },
    /// Endless HLS MPEG-TS audio stream (Yandex Generative Neuromusic `.m3u8`).
    HlsStream {
        master_url: String,
        codec_hint: Option<String>,
    },
}

impl TrackMediaInput {
    pub fn codec_hint(&self) -> Option<&str> {
        match self {
            Self::LocalFile { codec_hint, .. }
            | Self::EncrawUrl { codec_hint, .. }
            | Self::HlsStream { codec_hint, .. } => codec_hint.as_deref(),
        }
    }

    pub fn same_source(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::LocalFile { path: a, .. }, Self::LocalFile { path: b, .. }) => a == b,
            (
                Self::EncrawUrl {
                    url: ua,
                    key_hex: ka,
                    ..
                },
                Self::EncrawUrl {
                    url: ub,
                    key_hex: kb,
                    ..
                },
            ) => ua == ub && ka == kb,
            (Self::HlsStream { master_url: a, .. }, Self::HlsStream { master_url: b, .. }) => {
                a == b
            }
            _ => false,
        }
    }

    pub fn extension_hint(&self) -> Option<&str> {
        let hint = self.codec_hint().unwrap_or("").to_lowercase();
        if hint.contains("mp4") || hint.contains("m4a") {
            Some("m4a")
        } else if hint.contains("flac") {
            Some("flac")
        } else if hint.contains("aac") {
            Some("aac")
        } else if hint.contains("mp3") {
            Some("mp3")
        } else if hint.contains("ogg") || hint.contains("opus") {
            Some("ogg")
        } else if matches!(self, Self::HlsStream { .. }) {
            Some("mp3")
        } else if let Self::LocalFile { path, .. } = self {
            path.extension().and_then(|s| s.to_str())
        } else if let Self::EncrawUrl { url, .. } = self {
            let clean = url.split(['?', '#']).next().unwrap_or(url);
            let ext = clean.rsplit('.').next()?;
            match ext.to_ascii_lowercase().as_str() {
                "flac" => Some("flac"),
                "mp3" => Some("mp3"),
                "m4a" | "mp4" => Some("m4a"),
                "aac" => Some("aac"),
                "ogg" | "opus" => Some("ogg"),
                "wav" => Some("wav"),
                _ => None,
            }
        } else {
            None
        }
    }
}

struct ChunkCache {
    map: HashMap<u64, Vec<u8>>,
    order: VecDeque<u64>,
    inflight: HashSet<u64>,
    errors: HashMap<u64, String>,
}

impl ChunkCache {
    fn new() -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
            inflight: HashSet::new(),
            errors: HashMap::new(),
        }
    }

    fn get(&self, idx: u64) -> Option<&[u8]> {
        self.map.get(&idx).map(|v| v.as_slice())
    }

    fn insert(&mut self, idx: u64, data: Vec<u8>, protect_from: u64) {
        self.errors.remove(&idx);
        if self.map.contains_key(&idx) {
            return;
        }
        while self.order.len() >= MAX_CACHED_CHUNKS {
            // Prefer evicting chunks strictly behind the current playback position first
            if let Some(pos) = self
                .order
                .iter()
                .position(|&c| c < protect_from && c != 0)
                && let Some(old) = self.order.remove(pos) {
                    self.map.remove(&old);
                    continue;
                }
            if let Some(old) = self.order.pop_front() {
                self.map.remove(&old);
            } else {
                break;
            }
        }
        self.order.push_back(idx);
        self.map.insert(idx, data);
    }
}

struct SharedStream {
    url: String,
    key: Option<[u8; 16]>,
    total_len: u64,
    total_chunks: u64,
    cache: Mutex<ChunkCache>,
    cv: Condvar,
    prefetch_cv: Condvar,
    prefetch_mu: Mutex<()>,
    current_chunk: AtomicU64,
    closed: AtomicBool,
}

impl SharedStream {
    fn download_chunk_raw(&self, chunk_idx: u64) -> io::Result<Vec<u8>> {
        let start = chunk_idx * CHUNK_SIZE;
        if start >= self.total_len {
            return Ok(Vec::new());
        }
        let end = (start + CHUNK_SIZE - 1).min(self.total_len.saturating_sub(1));
        let mut last_err = None;
        for attempt in 0..3 {
            if self.closed.load(Ordering::Acquire) {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Stream closed",
                ));
            }
            match http_get_range_bytes(&self.url, &format!("bytes={start}-{end}")) {
                Ok((mut data, _)) => {
                    if let Some(ref k) = self.key {
                        decrypt_encraw_in_place(k, start, &mut data);
                    }
                    return Ok(data);
                }
                Err(e) => last_err = Some(io::Error::other(e.to_string())),
            }
            if attempt < 2 && !self.closed.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(80 * (attempt as u64 + 1)));
            }
        }
        Err(last_err.unwrap_or_else(|| io::Error::other("Chunk download failed")))
    }

    /// Ensure `chunk_idx` is cached. If the background prefetcher is already downloading it,
    /// wait cleanly on the condvar instead of issuing a duplicate HTTP request.
    fn ensure_chunk(&self, chunk_idx: u64) -> io::Result<()> {
        if chunk_idx >= self.total_chunks {
            return Ok(());
        }
        let need_fetch = {
            let mut guard = self.cache.lock();
            loop {
                if guard.get(chunk_idx).is_some() {
                    return Ok(());
                }
                if !guard.inflight.contains(&chunk_idx) {
                    guard.inflight.insert(chunk_idx);
                    break true;
                }
                self.cv.wait(&mut guard);
                if guard.get(chunk_idx).is_some() {
                    return Ok(());
                }
                if let Some(err_msg) = guard.errors.remove(&chunk_idx) {
                    // Prefetcher hit a transient error — retry directly once
                    tracing::debug!("Prefetch chunk {chunk_idx} failed ({err_msg}), retrying inline");
                    guard.inflight.insert(chunk_idx);
                    break true;
                }
            }
        };

        if need_fetch {
            let res = self.download_chunk_raw(chunk_idx);
            let mut guard = self.cache.lock();
            guard.inflight.remove(&chunk_idx);
            match res {
                Ok(data) => {
                    let cur = self.current_chunk.load(Ordering::Relaxed);
                    guard.insert(chunk_idx, data, cur);
                    self.cv.notify_all();
                }
                Err(e) => {
                    self.cv.notify_all();
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    fn wake_prefetcher(&self, cur_chunk: u64) {
        self.current_chunk.store(cur_chunk, Ordering::Release);
        let _g = self.prefetch_mu.lock();
        self.prefetch_cv.notify_one();
    }
}

fn prefetcher_loop(shared: Arc<SharedStream>) {
    while !shared.closed.load(Ordering::Acquire) {
        let cur = shared.current_chunk.load(Ordering::Acquire);
        let mut next_to_fetch = None;
        {
            let mut guard = shared.cache.lock();
            for offset in 1..=READAHEAD_CHUNKS {
                let idx = cur + offset;
                if idx >= shared.total_chunks {
                    break;
                }
                if guard.get(idx).is_none() && !guard.inflight.contains(&idx) {
                    guard.inflight.insert(idx);
                    next_to_fetch = Some(idx);
                    break;
                }
            }
        }

        if let Some(idx) = next_to_fetch {
            let res = shared.download_chunk_raw(idx);
            let mut guard = shared.cache.lock();
            guard.inflight.remove(&idx);
            match res {
                Ok(data) => {
                    let cur_now = shared.current_chunk.load(Ordering::Relaxed);
                    guard.insert(idx, data, cur_now);
                }
                Err(e) => {
                    guard.errors.insert(idx, e.to_string());
                }
            }
            shared.cv.notify_all();
        } else {
            let mut g = shared.prefetch_mu.lock();
            if shared.closed.load(Ordering::Acquire) {
                break;
            }
            shared
                .prefetch_cv
                .wait_for(&mut g, Duration::from_millis(250));
        }
    }
}

/// Seekable streaming HTTP Range + AES-128-CTR (`encraw`) media source with bounded 5 MiB chunk LRU
/// cache and dedicated background readahead thread so the audio decoder never stalls on network I/O.
pub struct StreamingEncrawSource {
    shared: Arc<SharedStream>,
    pos: u64,
}

impl Drop for StreamingEncrawSource {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::Release);
        let _g = self.shared.prefetch_mu.lock();
        self.shared.prefetch_cv.notify_all();
    }
}

impl StreamingEncrawSource {
    pub fn open(url: String, key_hex: Option<String>) -> Result<Self> {
        let key = match key_hex {
            Some(ref h) if !h.trim().is_empty() => Some(decode_hex_key(h)?),
            _ => None,
        };

        // Fetch first chunk (0..CHUNK_SIZE-1) to get exact Content-Range total size AND prime header!
        let end = CHUNK_SIZE - 1;
        let (mut first_chunk, reported_total) =
            http_get_range_bytes(&url, &format!("bytes=0-{end}"))
                .context("HTTP Range initial request failed")?;
        let full_response_returned = reported_total.is_none()
            || reported_total == Some(first_chunk.len() as u64);
        let total_len = if let Some(t) = reported_total {
            t.max(first_chunk.len() as u64)
        } else {
            first_chunk.len() as u64
        };
        let total_chunks = total_len.div_ceil(CHUNK_SIZE).max(1);

        if let Some(ref k) = key {
            decrypt_encraw_in_place(k, 0, &mut first_chunk);
        }

        let mut cache = ChunkCache::new();
        if full_response_returned && first_chunk.len() as u64 > CHUNK_SIZE {
            // Server ignored `Range` and returned the whole audio file in a single 200 OK body:
            // slice it directly into CHUNK_SIZE cache entries so Read never re-fetches chunk 1!
            for (idx, piece) in first_chunk.chunks(CHUNK_SIZE as usize).enumerate() {
                cache.insert(idx as u64, piece.to_vec(), 0);
            }
        } else {
            cache.insert(0, first_chunk, 0);
        }

        let shared = Arc::new(SharedStream {
            url,
            key,
            total_len,
            total_chunks,
            cache: Mutex::new(cache),
            cv: Condvar::new(),
            prefetch_cv: Condvar::new(),
            prefetch_mu: Mutex::new(()),
            current_chunk: AtomicU64::new(0),
            closed: AtomicBool::new(false),
        });

        let bg = shared.clone();
        let _ = std::thread::Builder::new()
            .name("noctune-readahead".into())
            .spawn(move || prefetcher_loop(bg));

        Ok(Self { shared, pos: 0 })
    }
}

fn parse_content_range_total(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    let val = headers.get("content-range")?.to_str().ok()?;
    let total_str = val.rsplit('/').next()?;
    total_str.trim().parse::<u64>().ok()
}

impl Read for StreamingEncrawSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.shared.total_len || buf.is_empty() {
            return Ok(0);
        }
        let chunk_idx = self.pos / CHUNK_SIZE;
        let offset_in_chunk = (self.pos % CHUNK_SIZE) as usize;
        self.shared.wake_prefetcher(chunk_idx);
        self.shared.ensure_chunk(chunk_idx)?;

        let guard = self.shared.cache.lock();
        let Some(chunk) = guard.get(chunk_idx) else {
            return Ok(0);
        };
        if offset_in_chunk >= chunk.len() {
            return Ok(0);
        }
        let avail = chunk.len() - offset_in_chunk;
        let to_copy = avail.min(buf.len());
        buf[..to_copy].copy_from_slice(&chunk[offset_in_chunk..offset_in_chunk + to_copy]);
        self.pos += to_copy as u64;
        Ok(to_copy)
    }
}

impl Seek for StreamingEncrawSource {
    fn seek(&mut self, style: SeekFrom) -> io::Result<u64> {
        let new_pos: i64 = match style {
            SeekFrom::Start(n) => n as i64,
            SeekFrom::End(n) => self.shared.total_len as i64 + n,
            SeekFrom::Current(n) => self.pos as i64 + n,
        };
        if new_pos < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Negative seek position",
            ));
        }
        self.pos = (new_pos as u64).min(self.shared.total_len);
        self.shared.wake_prefetcher(self.pos / CHUNK_SIZE);
        Ok(self.pos)
    }
}

impl MediaSource for StreamingEncrawSource {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        Some(self.shared.total_len)
    }
}

/// Extract raw elementary audio frames (MP3 / ADTS AAC) from 188-byte MPEG-TS packets.
fn demux_mpegts_audio(ts_data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(ts_data.len());
    let mut i = 0usize;
    while i + 188 <= ts_data.len() {
        if ts_data[i] != 0x47 {
            // Resync to next 0x47 sync byte
            i += 1;
            continue;
        }
        let pusi = (ts_data[i + 1] & 0x40) != 0;
        let pid = (((ts_data[i + 1] & 0x1F) as u16) << 8) | (ts_data[i + 2] as u16);
        let afc = (ts_data[i + 3] & 0x30) >> 4;
        let mut pos = i + 4;
        if afc == 2 || afc == 3 {
            if pos >= i + 188 {
                i += 188;
                continue;
            }
            let adapt_len = ts_data[pos] as usize;
            pos = pos.saturating_add(1 + adapt_len);
        }
        // Skip PAT (0x0000), CAT (0x0001), PMT (typically 0x1000), NULL (0x1FFF)
        if (afc == 1 || afc == 3) && pos < i + 188 && pid >= 0x0020 && pid != 0x1000 && pid != 0x1FFF {
            let mut payload = &ts_data[pos..i + 188];
            if pusi && payload.len() >= 9 && payload[0] == 0x00 && payload[1] == 0x00 && payload[2] == 0x01 {
                let hdr_len = 9 + (payload[8] as usize);
                if hdr_len <= payload.len() {
                    payload = &payload[hdr_len..];
                } else {
                    payload = &[];
                }
            }
            out.extend_from_slice(payload);
        }
        i += 188;
    }
    out
}

fn resolve_hls_url(base: &str, entry: &str) -> String {
    if entry.starts_with("http://") || entry.starts_with("https://") {
        entry.to_string()
    } else if entry.starts_with('/') {
        if let Some(scheme_end) = base.find("://") {
            let after_scheme = &base[scheme_end + 3..];
            let host_end = after_scheme.find('/').unwrap_or(after_scheme.len());
            let origin = &base[..scheme_end + 3 + host_end];
            format!("{origin}{entry}")
        } else {
            entry.to_string()
        }
    } else if let Some((prefix, _)) = base.rsplit_once('/') {
        format!("{prefix}/{entry}")
    } else {
        entry.to_string()
    }
}

/// Infinite streaming MediaSource for Yandex Generative Neuromusic HLS (`.m3u8` -> `.ts` -> MP3).
pub struct HlsAudioSource {
    media_playlist_url: String,
    seen_segments: VecDeque<String>,
    pending_urls: VecDeque<String>,
    buf: Vec<u8>,
    buf_pos: usize,
}

impl HlsAudioSource {
    pub fn open(master_url: String) -> Result<Self> {
        let master_txt =
            http_get_text(&master_url).context("Failed to fetch HLS master playlist")?;
        let mut media_url = master_url.clone();
        for line in master_txt.lines() {
            let l = line.trim();
            if !l.is_empty() && !l.starts_with('#') {
                media_url = resolve_hls_url(&master_url, l);
                break;
            }
        }
        let mut src = Self {
            media_playlist_url: media_url,
            seen_segments: VecDeque::new(),
            pending_urls: VecDeque::new(),
            buf: Vec::new(),
            buf_pos: 0,
        };
        src.refresh_playlist()
            .context("Failed to fetch initial HLS media playlist")?;
        src.fetch_next_segment()
            .context("Failed to fetch initial HLS audio segment")?;
        Ok(src)
    }

    fn refresh_playlist(&mut self) -> Result<()> {
        let txt = http_get_text(&self.media_playlist_url)?;
        for line in txt.lines() {
            let l = line.trim();
            if l.is_empty() || l.starts_with('#') {
                continue;
            }
            let seg_url = resolve_hls_url(&self.media_playlist_url, l);
            // Strip query string for dedup key if needed, or compare full URL
            if !self.seen_segments.iter().any(|s| s == &seg_url) {
                self.seen_segments.push_back(seg_url.clone());
                if self.seen_segments.len() > 256 {
                    self.seen_segments.pop_front();
                }
                self.pending_urls.push_back(seg_url);
            }
        }
        Ok(())
    }

    fn fetch_next_segment(&mut self) -> io::Result<bool> {
        for attempt in 0..4 {
            if self.pending_urls.is_empty() {
                if let Err(e) = self.refresh_playlist() {
                    tracing::warn!("HLS playlist refresh error: {e:#}");
                }
                if self.pending_urls.is_empty() {
                    if attempt < 3 {
                        std::thread::sleep(Duration::from_millis(1200));
                        continue;
                    }
                    return Ok(false);
                }
            }
            if let Some(url) = self.pending_urls.pop_front() {
                match http_get_bytes(&url) {
                    Ok(b) => {
                        let audio = demux_mpegts_audio(&b);
                        if !audio.is_empty() {
                            self.buf = audio;
                            self.buf_pos = 0;
                            return Ok(true);
                        }
                    }
                    Err(e) => tracing::warn!("HLS segment HTTP error: {e}"),
                }
            }
        }
        Ok(false)
    }
}

impl Read for HlsAudioSource {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        while self.buf_pos >= self.buf.len() {
            if !self.fetch_next_segment()? {
                return Ok(0);
            }
        }
        let avail = self.buf.len() - self.buf_pos;
        let n = avail.min(out.len());
        out[..n].copy_from_slice(&self.buf[self.buf_pos..self.buf_pos + n]);
        self.buf_pos += n;
        Ok(n)
    }
}

impl Seek for HlsAudioSource {
    fn seek(&mut self, _style: SeekFrom) -> io::Result<u64> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "HLS live stream is not seekable",
        ))
    }
}

impl MediaSource for HlsAudioSource {
    fn is_seekable(&self) -> bool {
        false
    }

    fn byte_len(&self) -> Option<u64> {
        None
    }
}

pub fn open_media_source(input: &TrackMediaInput) -> Result<Box<dyn MediaSource>> {
    match input {
        TrackMediaInput::LocalFile { path, .. } => {
            let f = File::open(path)
                .with_context(|| format!("Failed to open local audio file {}", path.display()))?;
            Ok(Box::new(f))
        }
        TrackMediaInput::EncrawUrl { url, key_hex, .. } => {
            let src = StreamingEncrawSource::open(url.clone(), key_hex.clone())?;
            Ok(Box::new(src))
        }
        TrackMediaInput::HlsStream { master_url, .. } => {
            let src = HlsAudioSource::open(master_url.clone())?;
            Ok(Box::new(src))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_demux_mpegts_audio_extracts_pes_payload_and_skips_pat_pmt() {
        let mut ts = Vec::new();
        // 1. PAT packet (PID 0x0000) — must be skipped
        let mut pat = [0u8; 188];
        pat[0] = 0x47;
        pat[1] = 0x40;
        pat[2] = 0x00;
        pat[3] = 0x10;
        pat[4..8].copy_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);
        ts.extend_from_slice(&pat);

        // 2. Audio PES packet (PID 0x0100, PUSI=1, PES header len = 9 + 5 = 14)
        let mut aud = [0u8; 188];
        aud[0] = 0x47;
        aud[1] = 0x41; // PUSI + PID high 0x01
        aud[2] = 0x00; // PID low 0x00 -> 0x0100
        aud[3] = 0x10; // payload only
        // PES start code + stream id 0xC0 + 5 optional bytes
        aud[4] = 0x00;
        aud[5] = 0x00;
        aud[6] = 0x01;
        aud[7] = 0xC0;
        aud[12] = 5; // PES header data length
        // MP3 sync word right after 9+5=14 PES header bytes (offset 4 + 14 = 18)
        aud[18] = 0xFF;
        aud[19] = 0xFB;
        aud[20] = 0xB2;
        aud[21] = 0x04;
        ts.extend_from_slice(&aud);

        let extracted = demux_mpegts_audio(&ts);
        assert_eq!(extracted.len(), 188 - 18);
        assert_eq!(&extracted[0..4], &[0xFF, 0xFB, 0xB2, 0x04]);
    }

    #[test]
    fn test_run_http_safe_inside_another_tokio_runtime() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let res = rt.block_on(async { run_http(async { Ok(42usize) }) });
        assert_eq!(res.unwrap(), 42);
    }
}
