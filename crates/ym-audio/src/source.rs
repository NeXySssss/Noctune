use anyhow::{Context, Result};
use parking_lot::Mutex;
use reqwest::blocking::Client;
use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use symphonia::core::io::MediaSource;
use ym_api::{decode_hex_key, decrypt_encraw_in_place};

const CHUNK_SIZE: u64 = 256 * 1024; // 256 KiB HTTP Range chunks (exact multiple of 16 for AES-CTR!)
const MAX_CACHED_CHUNKS: usize = 12; // <= 3 MiB max RAM per active stream!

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

/// Seekable streaming HTTP Range + AES-128-CTR (`encraw`) media source with bounded 5 MiB chunk LRU cache.
pub struct StreamingEncrawSource {
    http: Client,
    url: String,
    key: Option<[u8; 16]>,
    total_len: u64,
    pos: u64,
    cache: Arc<Mutex<ChunkCache>>,
}

struct ChunkCache {
    map: HashMap<u64, Vec<u8>>,
    order: VecDeque<u64>,
}

impl ChunkCache {
    fn new() -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    fn get(&self, idx: u64) -> Option<&[u8]> {
        self.map.get(&idx).map(|v| v.as_slice())
    }

    fn insert(&mut self, idx: u64, data: Vec<u8>) {
        if self.map.contains_key(&idx) {
            return;
        }
        while self.order.len() >= MAX_CACHED_CHUNKS {
            if let Some(old) = self.order.pop_front() {
                self.map.remove(&old);
            }
        }
        self.order.push_back(idx);
        self.map.insert(idx, data);
    }
}

impl StreamingEncrawSource {
    pub fn open(url: String, key_hex: Option<String>) -> Result<Self> {
        let key = match key_hex {
            Some(ref h) if !h.trim().is_empty() => Some(decode_hex_key(h)?),
            _ => None,
        };
        let http = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(20))
            .user_agent("YandexMusicDesktop/5.128.0")
            .build()?;

        // Fetch first chunk (0..CHUNK_SIZE-1) to get exact Content-Range total size AND prime header!
        let end = CHUNK_SIZE - 1;
        let resp = http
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

        if let Some(ref k) = key {
            decrypt_encraw_in_place(k, 0, &mut first_chunk);
        }

        let mut cache = ChunkCache::new();
        cache.insert(0, first_chunk);

        Ok(Self {
            http,
            url,
            key,
            total_len,
            pos: 0,
            cache: Arc::new(Mutex::new(cache)),
        })
    }

    fn fetch_chunk(&self, chunk_idx: u64) -> io::Result<()> {
        {
            let guard = self.cache.lock();
            if guard.get(chunk_idx).is_some() {
                return Ok(());
            }
        }
        let start = chunk_idx * CHUNK_SIZE;
        if start >= self.total_len {
            return Ok(());
        }
        let end = (start + CHUNK_SIZE - 1).min(self.total_len.saturating_sub(1));
        let mut last_err = None;
        for _ in 0..3 {
            match self
                .http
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
                            self.cache.lock().insert(chunk_idx, data);
                            return Ok(());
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
        }
        Err(last_err.unwrap_or_else(|| io::Error::other("Chunk download failed")))
    }
}

fn parse_content_range_total(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    let val = headers.get("content-range")?.to_str().ok()?;
    let total_str = val.rsplit('/').next()?;
    total_str.trim().parse::<u64>().ok()
}

impl Read for StreamingEncrawSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.total_len || buf.is_empty() {
            return Ok(0);
        }
        let chunk_idx = self.pos / CHUNK_SIZE;
        let offset_in_chunk = (self.pos % CHUNK_SIZE) as usize;
        self.fetch_chunk(chunk_idx)?;

        let guard = self.cache.lock();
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
            SeekFrom::End(n) => self.total_len as i64 + n,
            SeekFrom::Current(n) => self.pos as i64 + n,
        };
        if new_pos < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Negative seek position",
            ));
        }
        self.pos = (new_pos as u64).min(self.total_len);
        Ok(self.pos)
    }
}

impl MediaSource for StreamingEncrawSource {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        Some(self.total_len)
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
