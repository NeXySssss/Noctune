use anyhow::{Context, Result};
use parking_lot::{Condvar, Mutex};
use reqwest::blocking::Client;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use symphonia::core::io::MediaSource;
use ym_api::{decode_hex_key, decrypt_encraw_in_place};

const CHUNK_SIZE: u64 = 256 * 1024; // 256 KiB HTTP Range chunks (exact multiple of 16 for AES-CTR!)
const MAX_CACHED_CHUNKS: usize = 20; // <= 5 MiB max RAM per active stream
const READAHEAD_CHUNKS: u64 = 3; // Keep 768 KiB (~4-6s of lossless FLAC) prefetched ahead of decoder!

/// Shared HTTP client with connection & TLS keep-alive pool across all streaming tracks.
static STREAM_HTTP: LazyLock<Client> = LazyLock::new(|| {
    Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .pool_max_idle_per_host(6)
        .pool_idle_timeout(Duration::from_secs(90))
        .user_agent("YandexMusicDesktop/5.128.0")
        .build()
        .expect("failed to build shared streaming HTTP client")
});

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
}

impl TrackMediaInput {
    pub fn codec_hint(&self) -> Option<&str> {
        match self {
            Self::LocalFile { codec_hint, .. } | Self::EncrawUrl { codec_hint, .. } => {
                codec_hint.as_deref()
            }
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
        } else if let Self::LocalFile { path, .. } = self {
            path.extension().and_then(|s| s.to_str())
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
            {
                if let Some(old) = self.order.remove(pos) {
                    self.map.remove(&old);
                    continue;
                }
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
            match STREAM_HTTP
                .get(&self.url)
                .header("Range", format!("bytes={start}-{end}"))
                .send()
            {
                Ok(resp) if resp.status().is_success() || resp.status().as_u16() == 206 => {
                    match resp.bytes() {
                        Ok(b) => {
                            let mut data = b.to_vec();
                            if let Some(ref k) = self.key {
                                decrypt_encraw_in_place(k, start, &mut data);
                            }
                            return Ok(data);
                        }
                        Err(e) => last_err = Some(io::Error::other(e.to_string())),
                    }
                }
                Ok(resp) => {
                    last_err = Some(io::Error::other(format!("HTTP {}", resp.status())));
                }
                Err(e) => {
                    last_err = Some(io::Error::other(e.to_string()));
                }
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
        let resp = STREAM_HTTP
            .get(&url)
            .header("Range", format!("bytes=0-{end}"))
            .send()
            .context("HTTP Range initial request failed")?;
        if !resp.status().is_success() && resp.status().as_u16() != 206 {
            anyhow::bail!("Audio CDN returned HTTP {}", resp.status());
        }
        let total_len = parse_content_range_total(resp.headers())
            .or_else(|| resp.content_length())
            .unwrap_or(0);
        let mut first_chunk = resp.bytes()?.to_vec();
        let total_len = total_len.max(first_chunk.len() as u64);
        let total_chunks = total_len.div_ceil(CHUNK_SIZE);

        if let Some(ref k) = key {
            decrypt_encraw_in_place(k, 0, &mut first_chunk);
        }

        let mut cache = ChunkCache::new();
        cache.insert(0, first_chunk, 0);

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
            .name("ym-readahead".into())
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
    }
}
