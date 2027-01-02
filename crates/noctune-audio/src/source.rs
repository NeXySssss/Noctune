use anyhow::{Context, Result};
use parking_lot::{Condvar, Mutex};
use reqwest::Client;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::{Duration, Instant};
use symphonia::core::io::MediaSource;
use noctune_api::{decode_hex_key, decrypt_encraw_in_place};

const CHUNK_SIZE: u64 = 128 * 1024; // 128 KiB HTTP Range chunks (exact multiple of 16 for AES-CTR!)
/// YouTube `adPlaybackContext.pyv = true` URLs serve HTTP 206 immediately at `t = 0` (bypassing
/// the ~2.5s pre-roll ad HTTP 403 gate on non-Premium accounts), capped at exactly 1.00 MiB
/// (`Chunks 0..=7`, ~65s of 128 kbps AAC). Chunks at or past this byte offset seamlessly switch
/// to the primary `pyv = false` URL (`0..EOF`).
const YT_PYV_HEAD_LIMIT_BYTES: u64 = 1024 * 1024;
const YT_DUAL_URL_403_WINDOW: Duration = Duration::from_secs(9);
const MAX_CACHED_CHUNKS: usize = if cfg!(feature = "lite") {
    8
} else if cfg!(any(target_os = "android", target_os = "ios")) {
    16
} else {
    24
}; // 1.0 MiB lite speaker / 2.0 MiB mobile / 3.0 MiB desktop max RAM per active stream
const READAHEAD_CHUNKS: u64 = if cfg!(feature = "lite") {
    4
} else if cfg!(any(target_os = "android", target_os = "ios")) {
    10
} else {
    14
}; // ~512 KiB lite / ~1.25 MiB mobile / ~1.75 MiB desktop prefetched ahead

const BW_STALE_WINDOW_SECS: u64 = 300;
static NET_EPOCH: OnceLock<Instant> = OnceLock::new();
static STREAM_BW_BPS: AtomicU64 = AtomicU64::new(0);
static LAST_BW_SAMPLE_SECS: AtomicU64 = AtomicU64::new(0);
static LAST_NET_ISSUE_SECS: AtomicU64 = AtomicU64::new(0);

#[inline]
fn net_now_secs() -> u64 {
    NET_EPOCH
        .get_or_init(Instant::now)
        .elapsed()
        .as_secs()
        .saturating_add(1)
}

/// Record a completed HTTP download sample for zero-alloc EWMA bandwidth estimation.
pub fn record_network_sample(bytes: usize, elapsed: Duration) {
    if bytes < 16_384 || elapsed < Duration::from_millis(2) {
        return;
    }
    let instant_bps = (bytes as f64 / elapsed.as_secs_f64()).round() as u64;
    if instant_bps == 0 {
        return;
    }
    let prev = STREAM_BW_BPS.load(Ordering::Relaxed);
    let next = if prev == 0 {
        instant_bps
    } else {
        ((prev as f64 * 0.7) + (instant_bps as f64 * 0.3)).round() as u64
    };
    STREAM_BW_BPS.store(next.max(1), Ordering::Release);
    LAST_BW_SAMPLE_SECS.store(net_now_secs(), Ordering::Release);
}

/// Record a transient network stall/error so adaptive quality can temporarily step down.
pub fn record_network_issue() {
    LAST_NET_ISSUE_SECS.store(net_now_secs(), Ordering::Release);
}

/// Current EWMA download bandwidth estimate in bytes/sec, if sampled recently.
pub fn estimated_bandwidth_bps() -> Option<u64> {
    let bps = STREAM_BW_BPS.load(Ordering::Acquire);
    let ts = LAST_BW_SAMPLE_SECS.load(Ordering::Acquire);
    if bps == 0 || ts == 0 {
        return None;
    }
    if net_now_secs().saturating_sub(ts) > BW_STALE_WINDOW_SECS {
        return None;
    }
    Some(bps)
}

/// True if a transient network error or stall occurred within `window_secs`.
pub fn had_recent_network_issue(window_secs: u64) -> bool {
    let ts = LAST_NET_ISSUE_SECS.load(Ordering::Acquire);
    if ts == 0 {
        return false;
    }
    net_now_secs().saturating_sub(ts) <= window_secs
}

#[cfg(test)]
pub fn reset_network_health_for_tests() {
    STREAM_BW_BPS.store(0, Ordering::Release);
    LAST_BW_SAMPLE_SECS.store(0, Ordering::Release);
    LAST_NET_ISSUE_SECS.store(0, Ordering::Release);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("HTTP {status}")]
pub struct HttpFatalStatusError {
    pub status: u16,
}

impl HttpFatalStatusError {
    #[inline]
    pub fn is_expired_url(self) -> bool {
        matches!(self.status, 403 | 410)
    }
}

/// Extract an HTTP fatal status code (`401`/`403`/`404`/`410`/`451`) from an `anyhow::Error` chain.
pub fn extract_http_fatal_status(err: &anyhow::Error) -> Option<u16> {
    for cause in err.chain() {
        if let Some(http_err) = cause.downcast_ref::<HttpFatalStatusError>() {
            return Some(http_err.status);
        }
        if let Some(io_err) = cause.downcast_ref::<io::Error>()
            && let Some(inner) = io_err.get_ref()
            && let Some(http_err) = inner.downcast_ref::<HttpFatalStatusError>()
        {
            return Some(http_err.status);
        }
    }
    let msg = format!("{err:#}");
    for code in [403u16, 410, 401, 404, 451] {
        let needle = format!("HTTP {code}");
        if msg.contains(&needle) {
            return Some(code);
        }
    }
    None
}

/// Normalize a YouTube-only proxy URL (`socks5://` is automatically upgraded to `socks5h://`
/// so DNS resolution stays remote; bare `host:port` / `user:pass@host:port` defaults to `socks5h://`).
pub fn normalize_yt_proxy_url(raw: &str) -> Result<Option<String>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed
        .bytes()
        .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
    {
        anyhow::bail!("YouTube proxy URL must not contain whitespace or control characters");
    }

    let candidate = if let Some(idx) = trimmed.find("://") {
        let scheme = &trimmed[..idx];
        let rest = &trimmed[idx + 3..];
        if scheme.eq_ignore_ascii_case("socks5") || scheme.eq_ignore_ascii_case("socks5h") {
            format!("socks5h://{rest}")
        } else if scheme.eq_ignore_ascii_case("http") {
            format!("http://{rest}")
        } else if scheme.eq_ignore_ascii_case("https") {
            format!("https://{rest}")
        } else {
            anyhow::bail!("Unsupported YouTube proxy scheme: {scheme}");
        }
    } else {
        format!("socks5h://{trimmed}")
    };

    let parsed = reqwest::Url::parse(&candidate)
        .with_context(|| format!("Invalid YouTube proxy URL: {candidate}"))?;

    let Some(host) = parsed.host_str() else {
        anyhow::bail!("YouTube proxy URL is missing a host");
    };
    if host.is_empty() {
        anyhow::bail!("YouTube proxy URL has empty host");
    }
    if parsed.scheme() == "socks5h" && parsed.port().is_none() {
        anyhow::bail!("SOCKS5 proxy URL must specify a port");
    }
    if parsed.port_or_known_default().is_none() {
        anyhow::bail!("YouTube proxy URL must specify a port");
    }

    Ok(Some(parsed.to_string().trim_end_matches('/').to_string()))
}

static YT_STREAM_HTTP_CLIENTS: LazyLock<Mutex<HashMap<Option<String>, Client>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn yt_http_client(proxy_url: Option<&str>) -> Result<Client> {
    let normalized = match proxy_url {
        Some(raw) => normalize_yt_proxy_url(raw)?,
        None => None,
    };
    {
        let guard = YT_STREAM_HTTP_CLIENTS.lock();
        if let Some(client) = guard.get(&normalized) {
            return Ok(client.clone());
        }
    }

    let max_idle = if cfg!(feature = "lite") { 2 } else { 6 };
    let idle_timeout = if cfg!(feature = "lite") {
        Duration::from_secs(15)
    } else {
        Duration::from_secs(45)
    };
    noctune_api::init_tls_crypto_provider();
    let mut builder = Client::builder()
        .connect_timeout(Duration::from_secs(12))
        .read_timeout(Duration::from_secs(20))
        .tcp_keepalive(Duration::from_secs(20))
        .pool_max_idle_per_host(max_idle)
        .pool_idle_timeout(idle_timeout);
    if let Some(ref proxy_str) = normalized {
        let proxy = reqwest::Proxy::all(proxy_str)
            .with_context(|| format!("Invalid YouTube proxy URL: {proxy_str}"))?;
        builder = builder.proxy(proxy);
    } else {
        builder = builder.no_proxy();
    }
    let client = builder
        .build()
        .context("Failed to build YouTube streaming HTTP client")?;

    let mut guard = YT_STREAM_HTTP_CLIENTS.lock();
    if guard.len() >= 16 && !guard.contains_key(&normalized) {
        guard.clear();
    }
    let entry = guard.entry(normalized).or_insert(client);
    Ok(entry.clone())
}

/// Shared single-worker HTTP runtime + connection pool for Yandex Music streaming tracks.
/// Avoids `reqwest::blocking`'s default 16+ hidden `tokio-rt-worker` threads and stays 100% direct.
static STREAM_HTTP: LazyLock<(tokio::runtime::Runtime, Client)> = LazyLock::new(|| {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .max_blocking_threads(1)
        .thread_name("noctune-audio-http")
        .enable_all()
        .build()
        .expect("failed to build noctune-audio HTTP runtime");
    let max_idle = if cfg!(feature = "lite") { 2 } else { 6 };
    let idle_timeout = if cfg!(feature = "lite") {
        Duration::from_secs(15)
    } else {
        Duration::from_secs(45)
    };
    noctune_api::init_tls_crypto_provider();
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(12))
        .read_timeout(Duration::from_secs(15))
        .tcp_keepalive(Duration::from_secs(20))
        .pool_max_idle_per_host(max_idle)
        .pool_idle_timeout(idle_timeout)
        .user_agent("YandexMusicDesktop/5.128.0")
        .build()
        .expect("failed to build shared streaming HTTP client");
    (rt, client)
});

/// Cooperative cancellation token for opening network media streams so rapid user track
/// switches abort an in-flight initial Range open / YT 403 warmup within ~25 ms instead of
/// wedging the audio decoder thread for several seconds.
#[derive(Clone, Debug)]
pub struct OpenCancelToken {
    latest_gen: Arc<AtomicU64>,
    expected_gen: u64,
}

impl OpenCancelToken {
    pub fn new(latest_gen: Arc<AtomicU64>, expected_gen: u64) -> Self {
        Self {
            latest_gen,
            expected_gen,
        }
    }

    #[inline]
    pub fn is_cancelled(&self) -> bool {
        self.latest_gen.load(Ordering::Acquire) != self.expected_gen
    }
}

enum ChunkFetchError {
    FatalStatus(u16),
    RangeNotSatisfiable(Option<u64>),
    Transient(String),
    Cancelled,
}

#[inline]
fn is_fatal_status(code: u16) -> bool {
    matches!(code, 401 | 403 | 404 | 410 | 451)
}

fn sleep_until_or_cancel(total_ms: u64, cancel: Option<&OpenCancelToken>) -> bool {
    let mut rem = total_ms;
    while rem > 0 {
        if cancel.is_some_and(OpenCancelToken::is_cancelled) {
            return true;
        }
        let step = rem.min(25);
        std::thread::sleep(Duration::from_millis(step));
        rem -= step;
    }
    cancel.is_some_and(OpenCancelToken::is_cancelled)
}

fn is_open_cancelled_err(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        cause
            .downcast_ref::<io::Error>()
            .is_some_and(|e| e.kind() == io::ErrorKind::Interrupted)
    })
}

fn run_http_cancellable<T: Send + 'static>(
    fut: impl std::future::Future<Output = Result<T>> + Send + 'static,
    cancel: Option<&OpenCancelToken>,
) -> Result<T> {
    if cancel.is_some_and(OpenCancelToken::is_cancelled) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Stream open cancelled by newer track switch",
        )
        .into());
    }
    let cancel_async = cancel.cloned();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    STREAM_HTTP.0.spawn(async move {
        let res = if let Some(tok) = cancel_async {
            let cancel_fut = async move {
                loop {
                    if tok.is_cancelled() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
            };
            tokio::select! {
                r = fut => r,
                () = cancel_fut => Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Stream open cancelled by newer track switch",
                ).into()),
            }
        } else {
            fut.await
        };
        let _ = tx.send(res);
    });
    rx.recv().context("noctune-audio HTTP worker channel closed")?
}

fn http_get_range_bytes(
    client: &Client,
    url: &str,
    range: &str,
    headers: &[(String, String)],
    known_total_len: Option<u64>,
) -> std::result::Result<(Vec<u8>, Option<u64>, bool), ChunkFetchError> {
    http_get_range_bytes_cancellable(client, url, range, headers, known_total_len, None)
}

fn http_get_range_bytes_cancellable(
    client: &Client,
    url: &str,
    range: &str,
    headers: &[(String, String)],
    known_total_len: Option<u64>,
    cancel: Option<&OpenCancelToken>,
) -> std::result::Result<(Vec<u8>, Option<u64>, bool), ChunkFetchError> {
    if cancel.is_some_and(OpenCancelToken::is_cancelled) {
        return Err(ChunkFetchError::Cancelled);
    }
    let client = client.clone();
    let url = url.to_string();
    let range = range.to_string();
    let headers = headers.to_vec();
    let cancel_async = cancel.cloned();
    let started = Instant::now();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    STREAM_HTTP.0.spawn(async move {
        let fetch_fut = async {
            let mut req = client.get(&url).header("Range", range);
            for (name, value) in &headers {
                if !name.eq_ignore_ascii_case("range") && !name.eq_ignore_ascii_case("host") {
                    req = req.header(name.as_str(), value.as_str());
                }
            }
            let resp = req
                .send()
                .await
                .map_err(|e| ChunkFetchError::Transient(format!("HTTP Range request failed: {e}")))?;
            let status = resp.status();
            let code = status.as_u16();
            if code == 416 {
                return Err(ChunkFetchError::RangeNotSatisfiable(
                    parse_content_range_total(resp.headers()),
                ));
            }
            if !status.is_success() && code != 206 {
                return Err(if is_fatal_status(code) {
                    ChunkFetchError::FatalStatus(code)
                } else {
                    ChunkFetchError::Transient(format!("HTTP {status}"))
                });
            }
            let is_partial = code == 206;
            let total = if is_partial {
                parse_content_range_total(resp.headers()).or(known_total_len)
            } else {
                parse_content_range_total(resp.headers())
                    .or_else(|| resp.content_length())
                    .or(known_total_len)
            };
            let data = resp
                .bytes()
                .await
                .map_err(|e| ChunkFetchError::Transient(format!("HTTP Range body read failed: {e}")))?
                .to_vec();
            Ok((data, total, is_partial))
        };
        let res = if let Some(tok) = cancel_async {
            let cancel_fut = async move {
                loop {
                    if tok.is_cancelled() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
            };
            tokio::select! {
                r = fetch_fut => r,
                () = cancel_fut => Err(ChunkFetchError::Cancelled),
            }
        } else {
            fetch_fut.await
        };
        let _ = tx.send(res);
    });
    let res = rx
        .recv()
        .map_err(|_| ChunkFetchError::Transient("noctune-audio HTTP worker channel closed".into()))?;
    match &res {
        Ok((data, _, _)) => record_network_sample(data.len(), started.elapsed()),
        Err(ChunkFetchError::Transient(_)) => record_network_issue(),
        Err(
            ChunkFetchError::FatalStatus(_)
            | ChunkFetchError::Cancelled
            | ChunkFetchError::RangeNotSatisfiable(_),
        ) => {}
    }
    res
}

fn http_get_bytes_cancellable(url: &str, cancel: Option<&OpenCancelToken>) -> Result<Vec<u8>> {
    let url = url.to_string();
    run_http_cancellable(
        async move {
            let resp = STREAM_HTTP.1.get(&url).send().await?;
            let status = resp.status();
            if !status.is_success() {
                let code = status.as_u16();
                if is_fatal_status(code) {
                    return Err(anyhow::Error::new(HttpFatalStatusError { status: code }));
                }
                return Err(anyhow::anyhow!("HTTP {status}"));
            }
            Ok(resp.bytes().await?.to_vec())
        },
        cancel,
    )
}

fn http_get_text_cancellable(url: &str, cancel: Option<&OpenCancelToken>) -> Result<String> {
    let url = url.to_string();
    run_http_cancellable(
        async move {
            let resp = STREAM_HTTP.1.get(&url).send().await?;
            let status = resp.status();
            if !status.is_success() {
                let code = status.as_u16();
                if is_fatal_status(code) {
                    return Err(anyhow::Error::new(HttpFatalStatusError { status: code }));
                }
                return Err(anyhow::anyhow!("HTTP {status}"));
            }
            Ok(resp.text().await?)
        },
        cancel,
    )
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
    /// YouTube Music stream URL with optional instant-start head URL (`0..1 MiB`), isolated proxy,
    /// custom headers, and content length.
    YtStreamUrl {
        url: String,
        #[serde(default)]
        head_url: Option<String>,
        codec_hint: Option<String>,
        proxy_url: Option<String>,
        headers: Vec<(String, String)>,
        content_length: Option<u64>,
    },
}

fn extension_from_url(url: &str) -> Option<&'static str> {
    let clean = url.split(['?', '#']).next().unwrap_or(url);
    if let Some(ext) = clean.rsplit('.').next() {
        match ext.to_ascii_lowercase().as_str() {
            "flac" => return Some("flac"),
            "mp3" => return Some("mp3"),
            "m4a" | "mp4" => return Some("m4a"),
            "aac" => return Some("aac"),
            "webm" | "weba" => return Some("webm"),
            "mka" => return Some("mka"),
            "ogg" | "opus" => return Some("ogg"),
            "wav" => return Some("wav"),
            _ => {}
        }
    }
    let lower = url.to_ascii_lowercase();
    if lower.contains("mime=audio%2fwebm") || lower.contains("mime=audio/webm") {
        Some("webm")
    } else if lower.contains("mime=audio%2fmp4") || lower.contains("mime=audio/mp4") {
        Some("m4a")
    } else if lower.contains("mime=audio%2fogg") || lower.contains("mime=audio/ogg") {
        Some("ogg")
    } else {
        None
    }
}

impl TrackMediaInput {
    pub fn codec_hint(&self) -> Option<&str> {
        match self {
            Self::LocalFile { codec_hint, .. }
            | Self::EncrawUrl { codec_hint, .. }
            | Self::HlsStream { codec_hint, .. }
            | Self::YtStreamUrl { codec_hint, .. } => codec_hint.as_deref(),
        }
    }

    pub fn is_network(&self) -> bool {
        !matches!(self, Self::LocalFile { .. })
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
            (
                Self::YtStreamUrl {
                    url: ua,
                    proxy_url: pa,
                    headers: ha,
                    ..
                },
                Self::YtStreamUrl {
                    url: ub,
                    proxy_url: pb,
                    headers: hb,
                    ..
                },
            ) => {
                let norm_a = pa.as_deref().and_then(|s| normalize_yt_proxy_url(s).ok().flatten());
                let norm_b = pb.as_deref().and_then(|s| normalize_yt_proxy_url(s).ok().flatten());
                ua == ub && norm_a == norm_b && ha == hb
            }
            _ => false,
        }
    }

    pub fn extension_hint(&self) -> Option<&str> {
        let hint = self.codec_hint().unwrap_or("").to_lowercase();
        if hint.contains("webm") || hint.contains("weba") {
            Some("webm")
        } else if hint.contains("mka") {
            Some("mka")
        } else if hint.contains("mp4") || hint.contains("m4a") {
            Some("m4a")
        } else if hint.contains("flac") {
            Some("flac")
        } else if hint.contains("aac") {
            Some("aac")
        } else if hint.contains("mp3") {
            Some("mp3")
        } else if hint.contains("ogg") || hint.contains("opus") {
            Some("ogg")
        } else if hint.contains("wav") {
            Some("wav")
        } else if matches!(self, Self::HlsStream { .. }) {
            Some("mp3")
        } else if let Self::LocalFile { path, .. } = self {
            path.extension().and_then(|s| s.to_str())
        } else if let Self::EncrawUrl { url, .. } | Self::YtStreamUrl { url, .. } = self {
            extension_from_url(url)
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
    client: Client,
    url: String,
    /// Optional instant-start YouTube `pyv=true` URL valid strictly below `YT_PYV_HEAD_LIMIT_BYTES`.
    head_url: Option<String>,
    opened_at: Instant,
    key: Option<[u8; 16]>,
    headers: Vec<(String, String)>,
    total_len: AtomicU64,
    length_known: AtomicBool,
    /// Populated when the server ignored `Range` and returned a complete HTTP `200 OK` body.
    /// Avoids chunk-cache eviction and prevents bogus Range / AES-CTR offset requests.
    full_body: Option<Vec<u8>>,
    cache: Mutex<ChunkCache>,
    cv: Condvar,
    prefetch_cv: Condvar,
    prefetch_mu: Mutex<()>,
    current_chunk: AtomicU64,
    closed: AtomicBool,
    stalled: Option<Arc<AtomicBool>>,
}

struct StallGuard<'a>(&'a Option<Arc<AtomicBool>>);

impl<'a> StallGuard<'a> {
    fn enter(flag: &'a Option<Arc<AtomicBool>>) -> Self {
        if let Some(f) = flag {
            f.store(true, Ordering::Release);
        }
        Self(flag)
    }
}

impl Drop for StallGuard<'_> {
    fn drop(&mut self) {
        if let Some(f) = self.0 {
            f.store(false, Ordering::Release);
        }
    }
}

impl SharedStream {
    #[inline]
    fn known_total_len(&self) -> Option<u64> {
        self.length_known
            .load(Ordering::Acquire)
            .then(|| self.total_len.load(Ordering::Acquire))
    }

    #[inline]
    fn is_eof_known(&self, pos: u64) -> bool {
        self.length_known.load(Ordering::Acquire) && pos >= self.total_len.load(Ordering::Acquire)
    }

    #[inline]
    fn is_chunk_past_eof(&self, chunk_idx: u64) -> bool {
        if !self.length_known.load(Ordering::Acquire) {
            return false;
        }
        let total = self.total_len.load(Ordering::Acquire);
        let total_chunks = total.div_ceil(CHUNK_SIZE).max(1);
        chunk_idx >= total_chunks
    }

    #[inline]
    fn record_eof(&self, eof_pos: u64) {
        self.total_len.store(eof_pos, Ordering::Release);
        self.length_known.store(true, Ordering::Release);
    }

    fn note_total_or_chunk_end(
        &self,
        start: u64,
        chunk_len: u64,
        reported_total: Option<u64>,
        is_partial: bool,
    ) {
        if let Some(t) = reported_total {
            self.total_len.fetch_max(t, Ordering::Release);
            self.length_known.store(true, Ordering::Release);
        } else if !self.length_known.load(Ordering::Acquire) {
            let chunk_end = start.saturating_add(chunk_len);
            if chunk_len < CHUNK_SIZE || !is_partial {
                self.record_eof(chunk_end);
            } else {
                self.total_len.fetch_max(chunk_end, Ordering::Release);
            }
        }
    }

    /// Sleep for `dur` while waking up immediately if `self.closed` turns true.
    /// Returns `true` if cancelled via `closed`.
    fn sleep_cancellable(&self, dur: Duration) -> bool {
        let mut g = self.prefetch_mu.lock();
        if self.closed.load(Ordering::Acquire) {
            return true;
        }
        self.prefetch_cv.wait_for(&mut g, dur);
        self.closed.load(Ordering::Acquire)
    }

    fn finalize_chunk(
        &self,
        chunk_idx: u64,
        start: u64,
        mut data: Vec<u8>,
        reported_total: Option<u64>,
        is_partial: bool,
    ) -> io::Result<Vec<u8>> {
        if !is_partial {
            if chunk_idx > 0 {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "Server returned HTTP 200 OK instead of 206 Partial Content for Range request",
                ));
            }
            if data.len() as u64 > CHUNK_SIZE {
                data.truncate(CHUNK_SIZE as usize);
            }
        }
        self.note_total_or_chunk_end(start, data.len() as u64, reported_total, is_partial);
        if !data.is_empty()
            && let Some(ref k) = self.key
        {
            decrypt_encraw_in_place(k, start, &mut data);
        }
        Ok(data)
    }

    fn download_chunk_raw(&self, chunk_idx: u64, urgent: bool) -> io::Result<Vec<u8>> {
        let start = chunk_idx.saturating_mul(CHUNK_SIZE);
        let known_total = self.known_total_len();
        if let Some(total) = known_total
            && start >= total
        {
            return Ok(Vec::new());
        }
        let end = match known_total {
            Some(total) => start
                .saturating_add(CHUNK_SIZE - 1)
                .min(total.saturating_sub(1)),
            None => start.saturating_add(CHUNK_SIZE - 1),
        };
        let range = format!("bytes={start}-{end}");

        // Fast path for Chunks 0..=7 (< 1 MiB): use the instant-start `head_url` (`pyv=true`) first,
        // seamlessly falling back to the primary `url` (`pyv=false`) if `head_url` fails.
        if end < YT_PYV_HEAD_LIMIT_BYTES
            && let Some(ref hurl) = self.head_url
        {
            if self.closed.load(Ordering::Acquire) {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Stream closed",
                ));
            }
            match http_get_range_bytes(&self.client, hurl, &range, &self.headers, known_total) {
                Ok((data, reported_total, is_partial)) => {
                    return self.finalize_chunk(
                        chunk_idx,
                        start,
                        data,
                        reported_total,
                        is_partial,
                    );
                }
                Err(ChunkFetchError::RangeNotSatisfiable(_)) => {
                    tracing::debug!(
                        chunk_idx,
                        "YT head_url chunk returned HTTP 416, falling back to primary url"
                    );
                }
                Err(ChunkFetchError::Cancelled) => {
                    return Err(io::Error::new(
                        io::ErrorKind::Interrupted,
                        "Stream open cancelled",
                    ));
                }
                Err(ChunkFetchError::FatalStatus(code)) => {
                    tracing::debug!(
                        chunk_idx,
                        code,
                        "YT head_url chunk returned HTTP {code}, falling back to primary url"
                    );
                }
                Err(ChunkFetchError::Transient(msg)) => {
                    tracing::debug!(
                        chunk_idx,
                        "YT head_url chunk transient error ({msg}), falling back to primary url"
                    );
                }
            }
        }

        const URGENT_BACKOFF_MS: [u64; 7] = [250, 500, 1000, 1500, 2000, 3000, 4000];
        const BG_BACKOFF_MS: [u64; 2] = [300, 900];
        const YT_DUAL_403_WARMUP_MS: [u64; 10] = [250, 350, 450, 550, 650, 750, 850, 950, 1000, 1000];
        let backoffs: &[u64] = if urgent {
            &URGENT_BACKOFF_MS
        } else {
            &BG_BACKOFF_MS
        };
        let mut transient_idx = 0usize;
        let mut dual_403_idx = 0usize;
        loop {
            if self.closed.load(Ordering::Acquire) {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Stream closed",
                ));
            }
            match http_get_range_bytes(
                &self.client,
                &self.url,
                &range,
                &self.headers,
                self.known_total_len(),
            ) {
                Ok((data, reported_total, is_partial)) => {
                    return self.finalize_chunk(
                        chunk_idx,
                        start,
                        data,
                        reported_total,
                        is_partial,
                    );
                }
                Err(ChunkFetchError::RangeNotSatisfiable(total_opt)) => {
                    if let Some(t) = total_opt {
                        self.record_eof(t);
                    } else if !self.length_known.load(Ordering::Acquire) {
                        self.record_eof(start);
                    }
                    return Ok(Vec::new());
                }
                Err(ChunkFetchError::FatalStatus(403))
                    if self.head_url.is_some()
                        && self.opened_at.elapsed() < YT_DUAL_URL_403_WINDOW
                        && dual_403_idx < YT_DUAL_403_WARMUP_MS.len() =>
                {
                    let ms = YT_DUAL_403_WARMUP_MS[dual_403_idx];
                    dual_403_idx += 1;
                    tracing::debug!(
                        chunk_idx,
                        attempt = dual_403_idx,
                        delay_ms = ms,
                        "YT dual-URL primary chunk HTTP 403 warmup retry"
                    );
                    if self.sleep_cancellable(Duration::from_millis(ms)) {
                        return Err(io::Error::new(
                            io::ErrorKind::Interrupted,
                            "Stream closed",
                        ));
                    }
                }
                Err(ChunkFetchError::FatalStatus(code)) => {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        HttpFatalStatusError { status: code },
                    ));
                }
                Err(ChunkFetchError::Cancelled) => {
                    return Err(io::Error::new(
                        io::ErrorKind::Interrupted,
                        "Stream open cancelled",
                    ));
                }
                Err(ChunkFetchError::Transient(msg)) => {
                    if transient_idx < backoffs.len() {
                        let ms = backoffs[transient_idx];
                        transient_idx += 1;
                        if self.sleep_cancellable(Duration::from_millis(ms)) {
                            return Err(io::Error::new(
                                io::ErrorKind::Interrupted,
                                "Stream closed",
                            ));
                        }
                    } else {
                        return Err(io::Error::other(msg));
                    }
                }
            }
        }
    }

    /// Ensure `chunk_idx` is cached. If the background prefetcher is already downloading it,
    /// wait cleanly on the condvar instead of issuing a duplicate HTTP request.
    fn ensure_chunk(&self, chunk_idx: u64) -> io::Result<()> {
        if self.full_body.is_some() || self.is_chunk_past_eof(chunk_idx) {
            return Ok(());
        }
        let _stall_guard;
        let need_fetch = {
            let mut guard = self.cache.lock();
            if guard.get(chunk_idx).is_some() {
                return Ok(());
            }
            _stall_guard = StallGuard::enter(&self.stalled);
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
                    tracing::debug!("Prefetch chunk {chunk_idx} failed ({err_msg}), retrying inline");
                    guard.inflight.insert(chunk_idx);
                    break true;
                }
            }
        };

        if need_fetch {
            let res = self.download_chunk_raw(chunk_idx, true);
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
                if shared.is_chunk_past_eof(idx) {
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
            let res = shared.download_chunk_raw(idx, false);
            let failed = res.is_err();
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
            drop(guard);
            shared.cv.notify_all();
            if failed {
                shared.sleep_cancellable(Duration::from_millis(1000));
            }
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

/// Seekable streaming HTTP Range media source with optional AES-128-CTR (`encraw`) decryption,
/// custom headers, isolated YouTube proxy support, bounded chunk LRU cache, and background readahead.
pub struct StreamingHttpSource {
    shared: Arc<SharedStream>,
    pos: u64,
}

/// Backward-compatible alias for `StreamingHttpSource`.
pub type StreamingEncrawSource = StreamingHttpSource;

impl Drop for StreamingHttpSource {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::Release);
        let _g = self.shared.prefetch_mu.lock();
        self.shared.prefetch_cv.notify_all();
    }
}

impl StreamingHttpSource {
    pub fn open(url: String, key_hex: Option<String>) -> Result<Self> {
        Self::open_with_stall(url, key_hex, None)
    }

    pub fn open_with_stall(
        url: String,
        key_hex: Option<String>,
        stalled: Option<Arc<AtomicBool>>,
    ) -> Result<Self> {
        Self::open_with_client(
            STREAM_HTTP.1.clone(),
            url,
            None,
            key_hex,
            Vec::new(),
            None,
            stalled,
            false,
            None,
        )
    }

    pub fn open_with_stall_and_cancel(
        url: String,
        key_hex: Option<String>,
        stalled: Option<Arc<AtomicBool>>,
        cancel: Option<&OpenCancelToken>,
    ) -> Result<Self> {
        Self::open_with_client(
            STREAM_HTTP.1.clone(),
            url,
            None,
            key_hex,
            Vec::new(),
            None,
            stalled,
            false,
            cancel,
        )
    }

    pub fn open_http(
        url: String,
        key_hex: Option<String>,
        headers: Vec<(String, String)>,
        known_total_len: Option<u64>,
        proxy_url: Option<String>,
        stalled: Option<Arc<AtomicBool>>,
    ) -> Result<Self> {
        Self::open_http_dual_with_cancel(
            url,
            None,
            key_hex,
            headers,
            known_total_len,
            proxy_url,
            stalled,
            None,
        )
    }

    pub fn open_http_with_cancel(
        url: String,
        key_hex: Option<String>,
        headers: Vec<(String, String)>,
        known_total_len: Option<u64>,
        proxy_url: Option<String>,
        stalled: Option<Arc<AtomicBool>>,
        cancel: Option<&OpenCancelToken>,
    ) -> Result<Self> {
        Self::open_http_dual_with_cancel(
            url,
            None,
            key_hex,
            headers,
            known_total_len,
            proxy_url,
            stalled,
            cancel,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn open_http_dual_with_cancel(
        url: String,
        head_url: Option<String>,
        key_hex: Option<String>,
        headers: Vec<(String, String)>,
        known_total_len: Option<u64>,
        proxy_url: Option<String>,
        stalled: Option<Arc<AtomicBool>>,
        cancel: Option<&OpenCancelToken>,
    ) -> Result<Self> {
        let client = yt_http_client(proxy_url.as_deref())?;
        // YouTube `googlevideo.com` URLs from authenticated `TVHTML5` sessions frequently return
        // transient HTTP 403 responses in the first ~2.0-2.5s during GVS session warmup before
        // serving HTTP 206 cleanly for the entire track. When `head_url` (`pyv=true`) is present,
        // Chunk 0..7 open instantaneously with zero 403s while `url` (`pyv=false`) warms up for
        // `1 MiB..EOF`.
        Self::open_with_client(
            client,
            url,
            head_url,
            key_hex,
            headers,
            known_total_len,
            stalled,
            true,
            cancel,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn open_with_client(
        client: Client,
        url: String,
        mut head_url: Option<String>,
        key_hex: Option<String>,
        headers: Vec<(String, String)>,
        known_total_len: Option<u64>,
        stalled: Option<Arc<AtomicBool>>,
        retry_initial_403: bool,
        cancel: Option<&OpenCancelToken>,
    ) -> Result<Self> {
        let key = match key_hex {
            Some(ref h) if !h.trim().is_empty() => Some(decode_hex_key(h)?),
            _ => None,
        };

        // Fetch first chunk (0..CHUNK_SIZE-1):
        // 1) If Dual-URL `head_url` (`pyv=true`) is present, try it first for instant HTTP 206
        //    at `t = 0` with zero ad-gate 403 warmup delay.
        // 2) Otherwise (or if `head_url` fails), fetch from `url` with transient & 403 warmup retry.
        let end = CHUNK_SIZE - 1;
        let range = format!("bytes=0-{end}");
        let mut initial = None;
        if let Some(ref hurl) = head_url {
            match http_get_range_bytes_cancellable(
                &client,
                hurl,
                &range,
                &headers,
                known_total_len,
                cancel,
            ) {
                Ok(triple) => {
                    initial = Some(triple);
                }
                Err(ChunkFetchError::Cancelled) => {
                    anyhow::bail!("Stream open cancelled by newer track switch");
                }
                Err(ChunkFetchError::RangeNotSatisfiable(_)) => {
                    tracing::debug!(
                        "YT head_url initial chunk returned HTTP 416, falling back to primary url"
                    );
                    head_url = None;
                }
                Err(ChunkFetchError::FatalStatus(code)) => {
                    tracing::debug!(
                        code,
                        "YT head_url initial chunk returned HTTP {code}, falling back to primary url"
                    );
                    head_url = None;
                }
                Err(ChunkFetchError::Transient(msg)) => {
                    tracing::debug!(
                        "YT head_url initial chunk transient error ({msg}), falling back to primary url"
                    );
                    head_url = None;
                }
            }
        }

        const OPEN_BACKOFF_MS: [u64; 3] = [300, 800, 1500];
        const YT_403_WARMUP_MS: [u64; 6] = [250, 350, 450, 550, 650, 800];
        let mut last_err = None;
        let mut transient_idx = 0usize;
        let mut yt_403_idx = 0usize;
        if initial.is_none() {
            loop {
                match http_get_range_bytes_cancellable(
                    &client,
                    &url,
                    &range,
                    &headers,
                    known_total_len,
                    cancel,
                ) {
                    Ok(triple) => {
                        initial = Some(triple);
                        break;
                    }
                    Err(ChunkFetchError::Cancelled) => {
                        anyhow::bail!("Stream open cancelled by newer track switch");
                    }
                    Err(ChunkFetchError::FatalStatus(403))
                        if retry_initial_403 && yt_403_idx < YT_403_WARMUP_MS.len() =>
                    {
                        let ms = YT_403_WARMUP_MS[yt_403_idx];
                        yt_403_idx += 1;
                        tracing::debug!(
                            "YT initial chunk HTTP 403 warmup retry {yt_403_idx}/{} in {ms}ms",
                            YT_403_WARMUP_MS.len()
                        );
                        if sleep_until_or_cancel(ms, cancel) {
                            anyhow::bail!("Stream open cancelled during YT 403 warmup");
                        }
                    }
                    Err(ChunkFetchError::FatalStatus(code)) => {
                        return Err(anyhow::Error::new(HttpFatalStatusError { status: code })
                            .context(format!("HTTP Range initial request failed: HTTP {code}")));
                    }
                    Err(ChunkFetchError::RangeNotSatisfiable(_)) => {
                        initial = Some((Vec::new(), Some(0), true));
                        break;
                    }
                    Err(ChunkFetchError::Transient(msg)) => {
                        last_err = Some(msg);
                        if transient_idx < OPEN_BACKOFF_MS.len() {
                            let ms = OPEN_BACKOFF_MS[transient_idx];
                            transient_idx += 1;
                            if sleep_until_or_cancel(ms, cancel) {
                                anyhow::bail!("Stream open cancelled during retry backoff");
                            }
                        } else {
                            break;
                        }
                    }
                }
            }
        }
        let (mut first_chunk, reported_total, is_partial) = match initial {
            Some(triple) => triple,
            None => anyhow::bail!(
                "HTTP Range initial request failed: {}",
                last_err.unwrap_or_else(|| "unknown error".into())
            ),
        };
        let full_response_returned = !is_partial
            && (reported_total.is_none() || reported_total == Some(first_chunk.len() as u64));
        if !is_partial && !full_response_returned && first_chunk.len() as u64 > CHUNK_SIZE {
            first_chunk.truncate(CHUNK_SIZE as usize);
        }
        let (total_len, length_known) = if full_response_returned {
            (first_chunk.len() as u64, true)
        } else if let Some(t) = reported_total {
            (t.max(first_chunk.len() as u64), true)
        } else {
            let len = first_chunk.len() as u64;
            (len, !is_partial || len < CHUNK_SIZE)
        };

        if let Some(ref k) = key {
            decrypt_encraw_in_place(k, 0, &mut first_chunk);
        }

        let mut cache = ChunkCache::new();
        let full_body = if full_response_returned {
            // Server ignored `Range` and returned the whole audio body in a single `200 OK`:
            // serve directly from `full_body` without chunk-cache eviction or Range re-fetches.
            Some(first_chunk)
        } else {
            cache.insert(0, first_chunk, 0);
            None
        };
        let spawn_readahead = full_body.is_none();

        let shared = Arc::new(SharedStream {
            client,
            url,
            head_url,
            opened_at: Instant::now(),
            key,
            headers,
            total_len: AtomicU64::new(total_len),
            length_known: AtomicBool::new(length_known),
            full_body,
            cache: Mutex::new(cache),
            cv: Condvar::new(),
            prefetch_cv: Condvar::new(),
            prefetch_mu: Mutex::new(()),
            current_chunk: AtomicU64::new(0),
            closed: AtomicBool::new(false),
            stalled,
        });

        if spawn_readahead {
            let bg = shared.clone();
            let _ = std::thread::Builder::new()
                .name("noctune-readahead".into())
                .spawn(move || prefetcher_loop(bg));
        }

        Ok(Self { shared, pos: 0 })
    }
}

fn parse_content_range_total(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    let val = headers.get("content-range")?.to_str().ok()?;
    let total_str = val.rsplit('/').next()?;
    total_str.trim().parse::<u64>().ok()
}

impl Read for StreamingHttpSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if let Some(ref body) = self.shared.full_body {
            let Ok(start) = usize::try_from(self.pos) else {
                return Ok(0);
            };
            if start >= body.len() {
                return Ok(0);
            }
            let avail = body.len() - start;
            let to_copy = avail.min(buf.len());
            buf[..to_copy].copy_from_slice(&body[start..start + to_copy]);
            self.pos += to_copy as u64;
            return Ok(to_copy);
        }
        if self.shared.is_eof_known(self.pos) {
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

impl Seek for StreamingHttpSource {
    fn seek(&mut self, style: SeekFrom) -> io::Result<u64> {
        let known_total = self.shared.known_total_len();
        let new_pos: i128 = match style {
            SeekFrom::Start(n) => i128::from(n),
            SeekFrom::End(n) => {
                let Some(total) = known_total else {
                    return Err(io::Error::new(
                        io::ErrorKind::Unsupported,
                        "Cannot seek from end on stream with unknown length",
                    ));
                };
                i128::from(total) + i128::from(n)
            }
            SeekFrom::Current(n) => i128::from(self.pos) + i128::from(n),
        };
        if new_pos < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Negative seek position",
            ));
        }
        let clamped = u64::try_from(new_pos).unwrap_or(u64::MAX);
        self.pos = match known_total {
            Some(total) => clamped.min(total),
            None => clamped,
        };
        if self.shared.full_body.is_none() {
            self.shared.wake_prefetcher(self.pos / CHUNK_SIZE);
        }
        Ok(self.pos)
    }
}

impl MediaSource for StreamingHttpSource {
    fn is_seekable(&self) -> bool {
        self.shared.length_known.load(Ordering::Acquire)
    }

    fn byte_len(&self) -> Option<u64> {
        self.shared.known_total_len()
    }
}

fn parse_ts_packet_header(pkt: &[u8]) -> Option<(bool, u16, u8, usize)> {
    if pkt.len() < 188 || pkt[0] != 0x47 {
        return None;
    }
    let pusi = (pkt[1] & 0x40) != 0;
    let pid = (u16::from(pkt[1] & 0x1F) << 8) | u16::from(pkt[2]);
    let afc = (pkt[3] & 0x30) >> 4;
    let mut pos = 4usize;
    if afc == 2 || afc == 3 {
        if pos >= 188 {
            return None;
        }
        let adapt_len = usize::from(pkt[pos]);
        pos = pos.saturating_add(1 + adapt_len);
    }
    Some((pusi, pid, afc, pos))
}

fn parse_pat_section(payload: &[u8], pmt_pids: &mut Vec<u16>, skip_pids: &mut Vec<u16>) {
    let Some(&ptr_field) = payload.first() else {
        return;
    };
    let Some(sec_start) = 1usize.checked_add(usize::from(ptr_field)) else {
        return;
    };
    if sec_start >= payload.len() {
        return;
    }
    let sec = &payload[sec_start..];
    if sec.len() < 12 || sec[0] != 0x00 || (sec[1] & 0x80) == 0 {
        return;
    }
    let section_length = (usize::from(sec[1] & 0x0F) << 8) | usize::from(sec[2]);
    let Some(end) = 3usize.checked_add(section_length) else {
        return;
    };
    if end > sec.len() || end < 12 {
        return;
    }
    let section_end = end - 4;
    let mut p = 8usize;
    while p.checked_add(4).is_some_and(|e| e <= section_end) {
        let program_number = (u16::from(sec[p]) << 8) | u16::from(sec[p + 1]);
        let table_pid = (u16::from(sec[p + 2] & 0x1F) << 8) | u16::from(sec[p + 3]);
        if !skip_pids.contains(&table_pid) {
            skip_pids.push(table_pid);
        }
        if program_number != 0 && !pmt_pids.contains(&table_pid) {
            pmt_pids.push(table_pid);
        }
        p += 4;
    }
}

fn parse_pmt_section(payload: &[u8], audio_pids: &mut Vec<u16>) {
    let Some(&ptr_field) = payload.first() else {
        return;
    };
    let Some(sec_start) = 1usize.checked_add(usize::from(ptr_field)) else {
        return;
    };
    if sec_start >= payload.len() {
        return;
    }
    let sec = &payload[sec_start..];
    if sec.len() < 16 || sec[0] != 0x02 || (sec[1] & 0x80) == 0 {
        return;
    }
    let section_length = (usize::from(sec[1] & 0x0F) << 8) | usize::from(sec[2]);
    let Some(end) = 3usize.checked_add(section_length) else {
        return;
    };
    if end > sec.len() || end < 16 {
        return;
    }
    let section_end = end - 4;
    let program_info_length = (usize::from(sec[10] & 0x0F) << 8) | usize::from(sec[11]);
    let Some(mut p) = 12usize.checked_add(program_info_length) else {
        return;
    };
    while p.checked_add(5).is_some_and(|e| e <= section_end) {
        let stream_type = sec[p];
        let elem_pid = (u16::from(sec[p + 1] & 0x1F) << 8) | u16::from(sec[p + 2]);
        let es_info_length = (usize::from(sec[p + 3] & 0x0F) << 8) | usize::from(sec[p + 4]);
        // MPEG-1/2 Audio (0x03/0x04), ADTS AAC (0x0F), LATM AAC (0x11), AC-3 (0x81), E-AC-3 (0x87)
        if matches!(stream_type, 0x03 | 0x04 | 0x0F | 0x11 | 0x81 | 0x87)
            && !audio_pids.contains(&elem_pid)
        {
            audio_pids.push(elem_pid);
        }
        let Some(next_p) = p.checked_add(5).and_then(|v| v.checked_add(es_info_length)) else {
            break;
        };
        if next_p > section_end {
            break;
        }
        p = next_p;
    }
}

/// Extract raw elementary audio frames (MP3 / ADTS AAC) from 188-byte MPEG-TS packets.
fn demux_mpegts_audio(ts_data: &[u8]) -> Vec<u8> {
    let mut pmt_pids = Vec::new();
    let mut skip_pids = Vec::new();
    let mut audio_pids = Vec::new();

    // Pass 1: discover PMT (and NIT) PIDs from PAT (PID 0x0000).
    let mut i = 0usize;
    while i + 188 <= ts_data.len() {
        let pkt = &ts_data[i..i + 188];
        if pkt[0] != 0x47 {
            i += 1;
            continue;
        }
        if let Some((pusi, pid, afc, pos)) = parse_ts_packet_header(pkt)
            && pusi
            && (afc == 1 || afc == 3)
            && pos < 188
            && pid == 0x0000
        {
            parse_pat_section(&pkt[pos..188], &mut pmt_pids, &mut skip_pids);
        }
        i += 188;
    }

    // Pass 2: discover audio elementary PIDs from discovered PMT(s).
    if !pmt_pids.is_empty() {
        i = 0;
        while i + 188 <= ts_data.len() {
            let pkt = &ts_data[i..i + 188];
            if pkt[0] != 0x47 {
                i += 1;
                continue;
            }
            if let Some((pusi, pid, afc, pos)) = parse_ts_packet_header(pkt)
                && pusi
                && (afc == 1 || afc == 3)
                && pos < 188
                && pmt_pids.contains(&pid)
            {
                parse_pmt_section(&pkt[pos..188], &mut audio_pids);
            }
            i += 188;
        }
    }

    // Pass 3: extract elementary audio payload bytes.
    let mut out = Vec::with_capacity(ts_data.len());
    i = 0;
    while i + 188 <= ts_data.len() {
        let pkt = &ts_data[i..i + 188];
        if pkt[0] != 0x47 {
            // Resync to next 0x47 sync byte
            i += 1;
            continue;
        }
        if let Some((pusi, pid, afc, pos)) = parse_ts_packet_header(pkt)
            && (afc == 1 || afc == 3)
            && pos < 188
        {
            let keep = if !audio_pids.is_empty() {
                audio_pids.contains(&pid)
            } else {
                // Fallback when segment lacks a parseable PAT/PMT: skip PSI (< 0x0020),
                // PAT-reported PMT/NIT PIDs, NULL (0x1FFF), and default PMT (0x1000) only if no
                // PAT was parsed.
                pid >= 0x0020
                    && pid != 0x1FFF
                    && !skip_pids.contains(&pid)
                    && (!pmt_pids.is_empty() || pid != 0x1000)
            };
            if keep {
                let mut payload = &pkt[pos..188];
                if pusi
                    && payload.len() >= 9
                    && payload[0] == 0x00
                    && payload[1] == 0x00
                    && payload[2] == 0x01
                {
                    let hdr_len = 9 + usize::from(payload[8]);
                    if hdr_len <= payload.len() {
                        payload = &payload[hdr_len..];
                    } else {
                        payload = &[];
                    }
                }
                out.extend_from_slice(payload);
            }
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
        Self::open_with_cancel(master_url, None)
    }

    pub fn open_with_cancel(
        master_url: String,
        cancel: Option<&OpenCancelToken>,
    ) -> Result<Self> {
        let mut master_txt = None;
        let mut last_err = None;
        for attempt in 0..3 {
            if cancel.is_some_and(OpenCancelToken::is_cancelled) {
                anyhow::bail!("Stream open cancelled by newer track switch");
            }
            match http_get_text_cancellable(&master_url, cancel) {
                Ok(t) => {
                    master_txt = Some(t);
                    break;
                }
                Err(e) => {
                    if is_open_cancelled_err(&e)
                        || cancel.is_some_and(OpenCancelToken::is_cancelled)
                    {
                        anyhow::bail!("Stream open cancelled by newer track switch");
                    }
                    record_network_issue();
                    last_err = Some(e);
                    if attempt < 2
                        && sleep_until_or_cancel(400 * (attempt as u64 + 1), cancel)
                    {
                        anyhow::bail!("Stream open cancelled by newer track switch");
                    }
                }
            }
        }
        let master_txt = master_txt
            .ok_or_else(|| last_err.unwrap_or_else(|| anyhow::anyhow!("empty HLS master error")))
            .context("Failed to fetch HLS master playlist")?;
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
        let mut last_pl_err = None;
        let mut refreshed = false;
        for attempt in 0..3 {
            if cancel.is_some_and(OpenCancelToken::is_cancelled) {
                anyhow::bail!("Stream open cancelled by newer track switch");
            }
            match src.refresh_playlist_cancellable(cancel) {
                Ok(()) => {
                    refreshed = true;
                    break;
                }
                Err(e) => {
                    if is_open_cancelled_err(&e)
                        || cancel.is_some_and(OpenCancelToken::is_cancelled)
                    {
                        anyhow::bail!("Stream open cancelled by newer track switch");
                    }
                    record_network_issue();
                    last_pl_err = Some(e);
                    if attempt < 2
                        && sleep_until_or_cancel(400 * (attempt as u64 + 1), cancel)
                    {
                        anyhow::bail!("Stream open cancelled by newer track switch");
                    }
                }
            }
        }
        if !refreshed {
            return Err(
                last_pl_err.unwrap_or_else(|| anyhow::anyhow!("HLS media playlist failed"))
            )
            .context("Failed to fetch initial HLS media playlist");
        }
        let fetched = src
            .fetch_next_segment_cancellable(cancel)
            .context("Failed to fetch initial HLS audio segment")?;
        if !fetched {
            if cancel.is_some_and(OpenCancelToken::is_cancelled) {
                anyhow::bail!("Stream open cancelled by newer track switch");
            }
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "No HLS audio segments could be fetched",
            ))
            .context("Failed to fetch initial HLS audio segment");
        }
        Ok(src)
    }

    fn refresh_playlist_cancellable(&mut self, cancel: Option<&OpenCancelToken>) -> Result<()> {
        let txt = http_get_text_cancellable(&self.media_playlist_url, cancel)?;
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
        self.fetch_next_segment_cancellable(None)
    }

    fn fetch_next_segment_cancellable(
        &mut self,
        cancel: Option<&OpenCancelToken>,
    ) -> io::Result<bool> {
        const BACKOFF_MS: [u64; 5] = [500, 1000, 1500, 2000, 2500];
        for (attempt, delay_ms) in BACKOFF_MS.iter().copied().map(Some).chain([None]).enumerate() {
            if cancel.is_some_and(OpenCancelToken::is_cancelled) {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Stream open cancelled by newer track switch",
                ));
            }
            if self.pending_urls.is_empty() {
                if let Err(e) = self.refresh_playlist_cancellable(cancel) {
                    if is_open_cancelled_err(&e)
                        || cancel.is_some_and(OpenCancelToken::is_cancelled)
                    {
                        return Err(io::Error::new(
                            io::ErrorKind::Interrupted,
                            "Stream open cancelled by newer track switch",
                        ));
                    }
                    record_network_issue();
                    tracing::warn!("HLS playlist refresh error: {e:#}");
                }
                if self.pending_urls.is_empty() {
                    if let Some(ms) = delay_ms {
                        if sleep_until_or_cancel(ms, cancel) {
                            return Err(io::Error::new(
                                io::ErrorKind::Interrupted,
                                "Stream open cancelled by newer track switch",
                            ));
                        }
                        continue;
                    }
                    return Ok(false);
                }
            }
            if let Some(url) = self.pending_urls.front().cloned() {
                let started = Instant::now();
                match http_get_bytes_cancellable(&url, cancel) {
                    Ok(b) => {
                        self.pending_urls.pop_front();
                        record_network_sample(b.len(), started.elapsed());
                        let audio = demux_mpegts_audio(&b);
                        if !audio.is_empty() {
                            self.buf = audio;
                            self.buf_pos = 0;
                            return Ok(true);
                        }
                    }
                    Err(e) => {
                        if is_open_cancelled_err(&e)
                            || cancel.is_some_and(OpenCancelToken::is_cancelled)
                        {
                            return Err(io::Error::new(
                                io::ErrorKind::Interrupted,
                                "Stream open cancelled by newer track switch",
                            ));
                        }
                        record_network_issue();
                        // Drop expired segments (404/410) so we advance instead of stalling;
                        // keep transient failures at front so the next attempt retries them.
                        if matches!(extract_http_fatal_status(&e), Some(404 | 410)) {
                            self.pending_urls.pop_front();
                        }
                        tracing::warn!("HLS segment HTTP error (attempt {}): {e}", attempt + 1);
                        if let Some(ms) = delay_ms
                            && sleep_until_or_cancel(ms, cancel)
                        {
                            return Err(io::Error::new(
                                io::ErrorKind::Interrupted,
                                "Stream open cancelled by newer track switch",
                            ));
                        }
                    }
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
    open_media_source_with_stall(input, None)
}

pub fn open_media_source_with_stall(
    input: &TrackMediaInput,
    stalled: Option<Arc<AtomicBool>>,
) -> Result<Box<dyn MediaSource>> {
    open_media_source_with_cancel(input, stalled, None)
}

pub fn open_media_source_with_cancel(
    input: &TrackMediaInput,
    stalled: Option<Arc<AtomicBool>>,
    cancel: Option<&OpenCancelToken>,
) -> Result<Box<dyn MediaSource>> {
    if cancel.is_some_and(OpenCancelToken::is_cancelled) {
        anyhow::bail!("Stream open cancelled by newer track switch");
    }
    match input {
        TrackMediaInput::LocalFile { path, .. } => {
            let f = File::open(path)
                .with_context(|| format!("Failed to open local audio file {}", path.display()))?;
            Ok(Box::new(f))
        }
        TrackMediaInput::EncrawUrl { url, key_hex, .. } => {
            let src = StreamingHttpSource::open_with_stall_and_cancel(
                url.clone(),
                key_hex.clone(),
                stalled,
                cancel,
            )?;
            Ok(Box::new(src))
        }
        TrackMediaInput::HlsStream { master_url, .. } => {
            let src = HlsAudioSource::open_with_cancel(master_url.clone(), cancel)?;
            Ok(Box::new(src))
        }
        TrackMediaInput::YtStreamUrl {
            url,
            head_url,
            proxy_url,
            headers,
            content_length,
            ..
        } => {
            let src = StreamingHttpSource::open_http_dual_with_cancel(
                url.clone(),
                head_url.clone(),
                None,
                headers.clone(),
                *content_length,
                proxy_url.clone(),
                stalled,
                cancel,
            )?;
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
        let res = rt.block_on(async { run_http_cancellable(async { Ok(42usize) }, None) });
        assert_eq!(res.unwrap(), 42);
    }

    #[test]
    fn network_health_tracks_ewma_bandwidth_and_recent_issues() {
        reset_network_health_for_tests();
        assert_eq!(estimated_bandwidth_bps(), None);
        assert!(!had_recent_network_issue(60));

        // Too-small sample is ignored.
        record_network_sample(1024, Duration::from_millis(10));
        assert_eq!(estimated_bandwidth_bps(), None);

        // First real sample: 200_000 bytes in 1.0s => 200_000 B/s
        record_network_sample(200_000, Duration::from_secs(1));
        assert_eq!(estimated_bandwidth_bps(), Some(200_000));

        // Second sample: 100_000 bytes in 1.0s => 0.7*200k + 0.3*100k = 170_000 B/s
        record_network_sample(100_000, Duration::from_secs(1));
        assert_eq!(estimated_bandwidth_bps(), Some(170_000));

        record_network_issue();
        assert!(had_recent_network_issue(60));
    }

    #[test]
    fn streaming_source_recovers_after_transient_503_and_fails_fast_on_403() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;
        use std::sync::atomic::AtomicUsize;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let payload = b"hello-resilient-stream-payload-1234567890".to_vec();
        let payload_srv = payload.clone();
        let hits_ok = Arc::new(AtomicUsize::new(0));
        let hits_ok_srv = hits_ok.clone();
        let hits_403 = Arc::new(AtomicUsize::new(0));
        let hits_403_srv = hits_403.clone();

        let stop = Arc::new(AtomicBool::new(false));
        let stop_srv = stop.clone();
        listener.set_nonblocking(true).unwrap();

        let server = std::thread::spawn(move || {
            while !stop_srv.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut req_buf = [0u8; 1024];
                        let n = stream.read(&mut req_buf).unwrap_or(0);
                        let req = String::from_utf8_lossy(&req_buf[..n]);
                        if req.contains("GET /forbidden") {
                            hits_403_srv.fetch_add(1, Ordering::AcqRel);
                            let _ = stream.write_all(
                                b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            );
                        } else if req.contains("GET /flaky") {
                            let c = hits_ok_srv.fetch_add(1, Ordering::AcqRel);
                            if c < 2 {
                                let _ = stream.write_all(
                                    b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                                );
                            } else {
                                let total = payload_srv.len();
                                let hdr = format!(
                                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    total - 1,
                                    total,
                                    total
                                );
                                let _ = stream.write_all(hdr.as_bytes());
                                let _ = stream.write_all(&payload_srv);
                            }
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        // 1) Transient 503 x2 recovers seamlessly
        let mut src = StreamingEncrawSource::open(format!("http://{addr}/flaky"), None).unwrap();
        let mut out = Vec::new();
        src.read_to_end(&mut out).unwrap();
        assert_eq!(out, payload);
        assert_eq!(hits_ok.load(Ordering::Acquire), 3);
        drop(src);

        // 2) Fatal 403 fails fast on first attempt (no retry storm)
        let started = Instant::now();
        let err = StreamingEncrawSource::open(format!("http://{addr}/forbidden"), None)
            .err()
            .expect("403 must fail");
        assert!(err.to_string().contains("403"));
        assert_eq!(hits_403.load(Ordering::Acquire), 1);
        assert!(started.elapsed() < Duration::from_secs(2));

        stop.store(true, Ordering::Release);
        let _ = server.join();
    }

    #[test]
    fn extension_hint_handles_youtube_containers_and_urls() {
        let mk = |url: &str, codec_hint: Option<&str>| TrackMediaInput::YtStreamUrl {
            url: url.to_string(),
            head_url: None,
            codec_hint: codec_hint.map(str::to_string),
            proxy_url: None,
            headers: Vec::new(),
            content_length: None,
        };
        assert_eq!(mk("https://x", Some("webm")).extension_hint(), Some("webm"));
        assert_eq!(mk("https://x", Some("weba")).extension_hint(), Some("webm"));
        assert_eq!(
            mk("https://x", Some("audio/webm; codecs=\"opus\"")).extension_hint(),
            Some("webm")
        );
        assert_eq!(mk("https://x", Some("mka")).extension_hint(), Some("mka"));
        assert_eq!(mk("https://x", Some("m4a")).extension_hint(), Some("m4a"));
        assert_eq!(mk("https://x", Some("mp4")).extension_hint(), Some("m4a"));
        assert_eq!(
            mk("https://x", Some("audio/mp4; codecs=\"mp4a.40.2\"")).extension_hint(),
            Some("m4a")
        );
        assert_eq!(mk("https://x", Some("ogg")).extension_hint(), Some("ogg"));
        assert_eq!(mk("https://x", Some("opus")).extension_hint(), Some("ogg"));
        assert_eq!(
            mk("https://rr1.googlevideo.com/videoplayback?mime=audio%2Fwebm", None)
                .extension_hint(),
            Some("webm")
        );
        assert_eq!(
            mk("https://rr1.googlevideo.com/videoplayback?mime=audio%2Fmp4", None)
                .extension_hint(),
            Some("m4a")
        );
        assert_eq!(
            mk("https://example.com/audio.mka?token=1", None).extension_hint(),
            Some("mka")
        );
        assert!(mk("https://x", None).is_network());
    }

    #[test]
    fn normalize_yt_proxy_url_upgrades_socks5_and_isolates_client_cache() {
        assert_eq!(normalize_yt_proxy_url("").unwrap(), None);
        assert_eq!(normalize_yt_proxy_url("   ").unwrap(), None);
        assert_eq!(
            normalize_yt_proxy_url("socks5://127.0.0.1:1080").unwrap(),
            Some("socks5h://127.0.0.1:1080".to_string())
        );
        assert_eq!(
            normalize_yt_proxy_url("SOCKS5://user:pass@127.0.0.1:1080").unwrap(),
            Some("socks5h://user:pass@127.0.0.1:1080".to_string())
        );
        assert_eq!(
            normalize_yt_proxy_url("127.0.0.1:1080").unwrap(),
            Some("socks5h://127.0.0.1:1080".to_string())
        );
        assert_eq!(
            normalize_yt_proxy_url("user:pass@proxy.local:1080").unwrap(),
            Some("socks5h://user:pass@proxy.local:1080".to_string())
        );
        assert_eq!(
            normalize_yt_proxy_url("http://user:pass@127.0.0.1:8080").unwrap(),
            Some("http://user:pass@127.0.0.1:8080".to_string())
        );
        assert_eq!(
            normalize_yt_proxy_url("https://proxy.example:8443").unwrap(),
            Some("https://proxy.example:8443".to_string())
        );
        assert_eq!(
            normalize_yt_proxy_url("socks5://[::1]:1080").unwrap(),
            Some("socks5h://[::1]:1080".to_string())
        );
        assert!(normalize_yt_proxy_url("ftp://127.0.0.1:21").is_err());
        assert!(normalize_yt_proxy_url("socks5://").is_err());
        assert!(normalize_yt_proxy_url("socks5://bad host:1080").is_err());
        assert!(normalize_yt_proxy_url("socks5://no-port").is_err());
        assert!(normalize_yt_proxy_url("no-port").is_err());
        assert!(normalize_yt_proxy_url("socks5://[::1").is_err());

        // YT client cache accepts normalized proxy and never mutates YM STREAM_HTTP
        assert!(yt_http_client(None).is_ok());
        assert!(yt_http_client(Some("socks5://127.0.0.1:1080")).is_ok());
        assert!(yt_http_client(Some("socks5h://127.0.0.1:1080")).is_ok());
    }

    #[test]
    fn streaming_http_source_headers_multichunk_seek_and_410_fail_fast() {
        use std::io::{Read as _, Seek as _, Write as _};
        use std::net::TcpListener;
        use std::sync::atomic::AtomicUsize;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        // 300 KiB deterministic payload (> 2 chunks of 128 KiB)
        let total_size = 300 * 1024usize;
        let payload: Vec<u8> = (0..total_size).map(|i| ((i * 31 + 7) & 0xFF) as u8).collect();
        let payload_srv = payload.clone();
        let hits_410 = Arc::new(AtomicUsize::new(0));
        let hits_410_srv = hits_410.clone();
        let mid_403_served = Arc::new(AtomicBool::new(false));
        let mid_403_srv = mid_403_served.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_srv = stop.clone();
        listener.set_nonblocking(true).unwrap();

        let server = std::thread::spawn(move || {
            while !stop_srv.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut req_buf = [0u8; 4096];
                        let n = stream.read(&mut req_buf).unwrap_or(0);
                        let req = String::from_utf8_lossy(&req_buf[..n]);
                        let req_lower = req.to_ascii_lowercase();
                        if req.contains("GET /gone") {
                            hits_410_srv.fetch_add(1, Ordering::AcqRel);
                            let _ = stream.write_all(
                                b"HTTP/1.1 410 Gone\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            );
                        } else if req.contains("GET /mid403") {
                            if !mid_403_srv.swap(true, Ordering::AcqRel) {
                                let chunk = &payload_srv[..CHUNK_SIZE as usize];
                                let hdr = format!(
                                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    CHUNK_SIZE - 1,
                                    payload_srv.len(),
                                    chunk.len()
                                );
                                let _ = stream.write_all(hdr.as_bytes());
                                let _ = stream.write_all(chunk);
                            } else {
                                let _ = stream.write_all(
                                    b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                                );
                            }
                        } else if req.contains("GET /ytstream") {
                            if !req_lower.contains("x-test-auth: bearer-yt")
                                || !req_lower.contains("user-agent: customyt/1.0")
                            {
                                let _ = stream.write_all(
                                    b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                                );
                                continue;
                            }
                            let (start, end) = req
                                .lines()
                                .find_map(|line| {
                                    let l = line.trim();
                                    if l.to_ascii_lowercase().starts_with("range: bytes=") {
                                        let spec = l.split('=').nth(1)?;
                                        let (s, e) = spec.split_once('-')?;
                                        let s_num = s.trim().parse::<usize>().ok()?;
                                        let e_num = e
                                            .trim()
                                            .parse::<usize>()
                                            .ok()
                                            .unwrap_or(payload_srv.len() - 1)
                                            .min(payload_srv.len() - 1);
                                        Some((s_num, e_num))
                                    } else {
                                        None
                                    }
                                })
                                .unwrap_or((0, payload_srv.len() - 1));
                            let slice = &payload_srv[start..=end];
                            // Intentionally return wildcard total `/*` to verify `known_total_len` fallback
                            let hdr = format!(
                                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/*\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                slice.len()
                            );
                            let _ = stream.write_all(hdr.as_bytes());
                            let _ = stream.write_all(slice);
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        let headers = vec![
            ("X-Test-Auth".to_string(), "bearer-yt".to_string()),
            ("User-Agent".to_string(), "CustomYT/1.0".to_string()),
        ];
        let input = TrackMediaInput::YtStreamUrl {
            url: format!("http://{addr}/ytstream"),
            head_url: None,
            codec_hint: Some("m4a".into()),
            proxy_url: None,
            headers: headers.clone(),
            content_length: Some(total_size as u64),
        };
        let mut src = open_media_source(&input).unwrap();
        assert_eq!(src.byte_len(), Some(total_size as u64));
        assert!(src.is_seekable());

        // Instant seek near the end, then seek back to middle, then read to end
        let tail_pos = total_size as u64 - 512;
        assert_eq!(src.seek(SeekFrom::Start(tail_pos)).unwrap(), tail_pos);
        let mut tail = vec![0u8; 512];
        src.read_exact(&mut tail).unwrap();
        assert_eq!(tail.as_slice(), &payload[tail_pos as usize..]);

        let mid_pos = CHUNK_SIZE + 777;
        assert_eq!(src.seek(SeekFrom::Start(mid_pos)).unwrap(), mid_pos);
        let mut mid = vec![0u8; 4096];
        src.read_exact(&mut mid).unwrap();
        assert_eq!(mid.as_slice(), &payload[mid_pos as usize..mid_pos as usize + 4096]);
        drop(src);

        // 410 Gone fails fast on first attempt and surfaces HTTP 410 status
        let err = StreamingHttpSource::open_http(
            format!("http://{addr}/gone"),
            None,
            Vec::new(),
            None,
            None,
            None,
        )
        .err()
        .expect("410 must fail");
        assert_eq!(hits_410.load(Ordering::Acquire), 1);
        assert_eq!(extract_http_fatal_status(&err), Some(410));

        // Mid-stream 403 on chunk 1 surfaces HttpFatalStatusError in io::Error
        let mut mid_src = StreamingHttpSource::open_http(
            format!("http://{addr}/mid403"),
            None,
            Vec::new(),
            Some(total_size as u64),
            None,
            None,
        )
        .unwrap();
        mid_src.seek(SeekFrom::Start(CHUNK_SIZE)).unwrap();
        let mut buf = [0u8; 64];
        let io_err = mid_src.read(&mut buf).unwrap_err();
        assert_eq!(io_err.kind(), io::ErrorKind::PermissionDenied);
        let anyhow_wrapped = anyhow::Error::new(io_err);
        assert_eq!(extract_http_fatal_status(&anyhow_wrapped), Some(403));

        stop.store(true, Ordering::Release);
        let _ = server.join();
    }

    #[test]
    fn yt_stream_url_retries_transient_initial_403_warmup() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;
        use std::sync::atomic::AtomicUsize;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let payload = b"yt-m4a-warmup-payload-0123456789abcdef".to_vec();
        let payload_srv = payload.clone();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = hits.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_srv = stop.clone();
        listener.set_nonblocking(true).unwrap();

        let server = std::thread::spawn(move || {
            while !stop_srv.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut req_buf = [0u8; 1024];
                        let _ = stream.read(&mut req_buf);
                        let attempt = hits_srv.fetch_add(1, Ordering::AcqRel);
                        if attempt < 3 {
                            let _ = stream.write_all(
                                b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            );
                        } else {
                            let total = payload_srv.len();
                            let hdr = format!(
                                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-{}/{total}\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n",
                                total - 1
                            );
                            let _ = stream.write_all(hdr.as_bytes());
                            let _ = stream.write_all(&payload_srv);
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        let input = TrackMediaInput::YtStreamUrl {
            url: format!("http://{addr}/videoplayback"),
            head_url: None,
            codec_hint: Some("m4a".into()),
            proxy_url: None,
            headers: Vec::new(),
            content_length: Some(payload.len() as u64),
        };
        let mut src = open_media_source(&input).unwrap();
        let mut out = Vec::new();
        src.read_to_end(&mut out).unwrap();
        assert_eq!(out, payload);
        assert_eq!(hits.load(Ordering::Acquire), 4);
        drop(src);

        stop.store(true, Ordering::Release);
        let _ = server.join();
    }

    #[test]
    fn open_cancel_token_aborts_yt_403_warmup_promptly() {
        use std::io::Write;
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_srv = stop.clone();
        listener.set_nonblocking(true).unwrap();

        let server = std::thread::spawn(move || {
            while !stop_srv.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut req_buf = [0u8; 512];
                        let _ = stream.read(&mut req_buf);
                        let _ = stream.write_all(
                            b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        let latest_gen = Arc::new(AtomicU64::new(7));
        let cancel = OpenCancelToken::new(latest_gen.clone(), 7);
        let gen_bump = latest_gen.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(120));
            gen_bump.store(8, Ordering::Release);
        });

        let input = TrackMediaInput::YtStreamUrl {
            url: format!("http://{addr}/videoplayback"),
            head_url: None,
            codec_hint: Some("m4a".into()),
            proxy_url: None,
            headers: Vec::new(),
            content_length: None,
        };
        let t0 = Instant::now();
        let res = open_media_source_with_cancel(&input, None, Some(&cancel));
        let elapsed = t0.elapsed();
        assert!(res.is_err(), "cancelled open must fail cleanly");
        assert!(
            elapsed < Duration::from_millis(700),
            "cancelled 403 warmup must abort promptly, took {elapsed:?}"
        );

        stop.store(true, Ordering::Release);
        let _ = server.join();
    }

    #[test]
    fn yt_dual_url_serves_head_instantly_and_hands_off_past_1mib() {
        use std::io::{Read as _, Seek as _, Write as _};
        use std::net::TcpListener;
        use std::sync::atomic::AtomicUsize;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        // 1280 KiB (10 chunks: Chunks 0..=7 served by head_url < 1 MiB, Chunks 8..=9 by primary url)
        let total_size = 10 * CHUNK_SIZE as usize;
        let payload: Vec<u8> = (0..total_size)
            .map(|i| ((i.wrapping_mul(17) ^ (i >> 8) ^ 0x5A) & 0xFF) as u8)
            .collect();
        let payload_srv = payload.clone();
        let head_hits = Arc::new(AtomicUsize::new(0));
        let head_hits_srv = head_hits.clone();
        let full_hits = Arc::new(AtomicUsize::new(0));
        let full_hits_srv = full_hits.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_srv = stop.clone();
        listener.set_nonblocking(true).unwrap();

        let server = std::thread::spawn(move || {
            while !stop_srv.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut req_buf = [0u8; 4096];
                        let n = stream.read(&mut req_buf).unwrap_or(0);
                        let req = String::from_utf8_lossy(&req_buf[..n]);
                        let (start, end) = req
                            .lines()
                            .find_map(|line| {
                                let l = line.trim();
                                if l.to_ascii_lowercase().starts_with("range: bytes=") {
                                    let spec = l.split('=').nth(1)?;
                                    let (s, e) = spec.split_once('-')?;
                                    let s_num = s.trim().parse::<usize>().ok()?;
                                    let e_num = e
                                        .trim()
                                        .parse::<usize>()
                                        .ok()
                                        .unwrap_or(payload_srv.len() - 1)
                                        .min(payload_srv.len() - 1);
                                    Some((s_num, e_num))
                                } else {
                                    None
                                }
                            })
                            .unwrap_or((0, payload_srv.len() - 1));

                        if req.contains("GET /pyv_head") {
                            head_hits_srv.fetch_add(1, Ordering::AcqRel);
                            // Simulate YouTube pyv=true 1 MiB cap
                            if end >= YT_PYV_HEAD_LIMIT_BYTES as usize {
                                let _ = stream.write_all(
                                    b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                                );
                            } else {
                                let slice = &payload_srv[start..=end];
                                let hdr = format!(
                                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    payload_srv.len(),
                                    slice.len()
                                );
                                let _ = stream.write_all(hdr.as_bytes());
                                let _ = stream.write_all(slice);
                            }
                        } else if req.contains("GET /full_track") {
                            let attempt = full_hits_srv.fetch_add(1, Ordering::AcqRel);
                            // Simulate GVS pre-roll ad 403 on first 2 requests to primary URL
                            if attempt < 2 {
                                let _ = stream.write_all(
                                    b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                                );
                            } else {
                                let slice = &payload_srv[start..=end];
                                let hdr = format!(
                                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    payload_srv.len(),
                                    slice.len()
                                );
                                let _ = stream.write_all(hdr.as_bytes());
                                let _ = stream.write_all(slice);
                            }
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        let input = TrackMediaInput::YtStreamUrl {
            url: format!("http://{addr}/full_track"),
            head_url: Some(format!("http://{addr}/pyv_head")),
            codec_hint: Some("m4a".into()),
            proxy_url: None,
            headers: Vec::new(),
            content_length: Some(total_size as u64),
        };

        let t0 = Instant::now();
        let mut src = open_media_source(&input).unwrap();
        assert!(
            t0.elapsed() < Duration::from_millis(250),
            "Dual-URL Chunk 0 open must return instantaneously via head_url"
        );
        assert!(head_hits.load(Ordering::Acquire) >= 1);

        // Read the entire 1280 KiB file seamlessly across the 1 MiB handoff boundary
        let mut out = Vec::with_capacity(total_size);
        src.read_to_end(&mut out).unwrap();
        assert_eq!(out, payload);

        // Seek back below 1 MiB and forward past 1 MiB
        let tail_offset = 9 * CHUNK_SIZE + 1234;
        assert_eq!(src.seek(SeekFrom::Start(tail_offset)).unwrap(), tail_offset);
        let mut tail_buf = vec![0u8; 2048];
        src.read_exact(&mut tail_buf).unwrap();
        assert_eq!(
            tail_buf.as_slice(),
            &payload[tail_offset as usize..tail_offset as usize + 2048]
        );
        assert!(full_hits.load(Ordering::Acquire) >= 3);

        drop(src);
        stop.store(true, Ordering::Release);
        let _ = server.join();
    }
}
