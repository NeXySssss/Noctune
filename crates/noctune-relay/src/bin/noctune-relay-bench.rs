use std::collections::HashMap;
use std::env;
use std::fs;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use futures_util::{SinkExt, StreamExt};
use noctune_connect_proto::{
    ClockState, DeviceCapabilities, DeviceCert, DeviceIdentity, DeviceKind, E2eEnvelope,
    E2ePayload, GroupKey, PlaybackClock, PlaybackContext, PubKey32, QueueItemRef, QueueManifest,
    RemotePlaybackCmd, RepeatModeWire, RoomId, RoomIdentity, WireMessage,
    encode_manifest_compressed,
};
use noctune_relay::config::{RelayConfig, RelayMode};
use noctune_relay::{RelayHandle, spawn_relay};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::process::{Child, Command};
use tokio::sync::{Mutex, Semaphore, watch};
use tokio::time::{interval, sleep};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;

const DEFAULT_CONNECTIONS: usize = 1024;
const DEFAULT_ROOMS: usize = 256;
const DEFAULT_DURATION_SECS: u64 = 15;
const HANDSHAKE_CONCURRENCY: usize = 64;
const PROC_SAMPLE_INTERVAL_MS: u64 = 250;
const SERVER_LINK_MBPS: f64 = 200.0;
const SAFE_UTILIZATION_RATIO: f64 = 0.80;
const PENDING_PING_TTL: Duration = Duration::from_secs(30);
const PENDING_PING_MAX_ENTRIES: usize = 64;
const HEALTHZ_PROBE_TIMEOUT: Duration = Duration::from_secs(1);
const WS_CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone)]
struct BenchArgs {
    connections: usize,
    rooms: usize,
    duration_secs: u64,
    target: Option<String>,
    spawn_relay_bin: Option<PathBuf>,
    relay_pid: Option<u32>,
}

impl Default for BenchArgs {
    fn default() -> Self {
        Self {
            connections: DEFAULT_CONNECTIONS,
            rooms: DEFAULT_ROOMS,
            duration_secs: DEFAULT_DURATION_SECS,
            target: None,
            spawn_relay_bin: None,
            relay_pid: None,
        }
    }
}

fn parse_args() -> Result<Option<BenchArgs>> {
    let mut cfg = BenchArgs::default();
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_usage();
                return Ok(None);
            }
            "--connections" => {
                let val = args
                    .next()
                    .context("missing value for --connections")?;
                cfg.connections = val
                    .parse::<usize>()
                    .with_context(|| format!("invalid --connections value: {val}"))?;
            }
            "--rooms" => {
                let val = args.next().context("missing value for --rooms")?;
                cfg.rooms = val
                    .parse::<usize>()
                    .with_context(|| format!("invalid --rooms value: {val}"))?;
            }
            "--duration-secs" => {
                let val = args
                    .next()
                    .context("missing value for --duration-secs")?;
                cfg.duration_secs = val
                    .parse::<u64>()
                    .with_context(|| format!("invalid --duration-secs value: {val}"))?;
            }
            "--target" | "--target-url" => {
                let val = args.next().context("missing value for --target")?;
                cfg.target = Some(val);
            }
            "--spawn-relay" => {
                let val = args
                    .next()
                    .context("missing path for --spawn-relay")?;
                cfg.spawn_relay_bin = Some(PathBuf::from(val));
            }
            "--relay-pid" => {
                let val = args
                    .next()
                    .context("missing PID for --relay-pid")?;
                cfg.relay_pid = Some(
                    val.parse::<u32>()
                        .with_context(|| format!("invalid --relay-pid value: {val}"))?,
                );
            }
            other => {
                bail!("unknown argument: {other} (use --help for usage)");
            }
        }
    }

    if cfg.connections == 0 {
        bail!("--connections must be >= 1");
    }
    if cfg.rooms == 0 {
        bail!("--rooms must be >= 1");
    }
    if cfg.duration_secs == 0 {
        bail!("--duration-secs must be >= 1");
    }

    Ok(Some(cfg))
}

fn print_usage() {
    println!(
        "noctune-relay-bench — Noctune Connect v2 relay load & headroom benchmark\n\
         \n\
         USAGE:\n\
           noctune-relay-bench [OPTIONS]\n\
         \n\
         OPTIONS:\n\
           --connections <N>      Virtual authenticated WS devices (default: {DEFAULT_CONNECTIONS})\n\
           --rooms <R>            Virtual Connect rooms (default: {DEFAULT_ROOMS})\n\
           --duration-secs <S>    Steady-state measurement window in seconds (default: {DEFAULT_DURATION_SECS})\n\
           --target <URL>         Target ws://, wss://, http://, or https:// relay URL\n\
           --spawn-relay <PATH>   Path to noctune-relay binary to spawn on an ephemeral port\n\
           --relay-pid <PID>      PID of external noctune-relay process for /proc RSS/CPU sampling\n\
           -h, --help             Print this help message"
    );
}

#[derive(Debug, Clone)]
struct TargetEndpoints {
    ws_url: String,
    healthz_tcp_addr: Option<String>,
    healthz_host_header: Option<String>,
    healthz_path: String,
}

fn normalize_target_url(raw: &str) -> Result<TargetEndpoints> {
    let trimmed = raw.trim().trim_end_matches('/');
    let (ws_scheme, is_tls, rest) = if let Some(s) = trimmed.strip_prefix("ws://") {
        ("ws", false, s)
    } else if let Some(s) = trimmed.strip_prefix("wss://") {
        ("wss", true, s)
    } else if let Some(s) = trimmed.strip_prefix("http://") {
        ("ws", false, s)
    } else if let Some(s) = trimmed.strip_prefix("https://") {
        ("wss", true, s)
    } else {
        bail!("--target must start with ws://, wss://, http://, or https://");
    };

    let (authority, path_part) = match rest.split_once('/') {
        Some((auth, path_tail)) => (auth, format!("/{path_tail}")),
        None => (rest, String::new()),
    };
    if authority.is_empty() {
        bail!("invalid --target URL (missing host): {raw}");
    }

    let base_path = path_part
        .trim_end_matches("/v1/ws")
        .trim_end_matches("/healthz")
        .trim_end_matches('/');
    let ws_url = format!("{ws_scheme}://{authority}{base_path}/v1/ws");
    let healthz_path = format!("{base_path}/healthz");

    let healthz_tcp_addr = if !is_tls {
        let has_port = (authority.contains(':') && !authority.starts_with('['))
            || (authority.starts_with('[') && authority.contains("]:"));
        let addr = if has_port {
            authority.to_string()
        } else {
            format!("{authority}:80")
        };
        Some(addr)
    } else {
        None
    };

    Ok(TargetEndpoints {
        ws_url,
        healthz_tcp_addr,
        healthz_host_header: Some(authority.to_string()),
        healthz_path,
    })
}

struct SpawnedRelayGuard {
    child: Option<Child>,
    config_path: Option<PathBuf>,
    in_process: Option<RelayHandle>,
    pid: Option<u32>,
    mode_label: String,
}

impl SpawnedRelayGuard {
    async fn shutdown(mut self) {
        if let Some(mut child) = self.child.take() {
            // Best-effort process cleanup on benchmark teardown.
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
        if let Some(handle) = self.in_process.take() {
            handle.shutdown().await;
        }
        if let Some(path) = self.config_path.take() {
            // Best-effort removal of temporary benchmark config file.
            let _ = fs::remove_file(path);
        }
    }
}

impl Drop for SpawnedRelayGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            // Ensure child relay does not outlive bench on early error exit.
            let _ = child.start_kill();
        }
        if let Some(path) = self.config_path.take() {
            let _ = fs::remove_file(path);
        }
    }
}

fn find_sibling_relay_binary() -> Option<PathBuf> {
    let exe = env::current_exe().ok()?;
    let dir = exe.parent()?;
    let candidate = dir.join("noctune-relay");
    if candidate.is_file() {
        Some(candidate)
    } else {
        None
    }
}

fn parse_listen_addr_from_log_line(line: &str) -> Option<SocketAddr> {
    if !line.contains("noctune-relay listening") {
        return None;
    }
    let after = line.split("listen=").nth(1)?;
    let token = after
        .split(|c: char| c.is_whitespace() || c == '\x1b')
        .next()?;
    let cleaned = token.trim_matches(|c: char| {
        !c.is_ascii_alphanumeric() && c != '.' && c != ':' && c != '[' && c != ']'
    });
    cleaned.parse::<SocketAddr>().ok()
}

async fn read_bound_addr_from_stdout(child: &mut Child, timeout: Duration) -> Result<SocketAddr> {
    let stdout = child
        .stdout
        .take()
        .context("spawned relay stdout pipe missing")?;
    let mut lines = BufReader::new(stdout).lines();
    let deadline = Instant::now() + timeout;

    loop {
        if let Some(status) = child
            .try_wait()
            .context("failed to poll spawned relay status")?
        {
            bail!("spawned relay exited with status {status} before reporting listen address");
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            bail!("timed out waiting for spawned relay to report bound listen address");
        }
        match tokio::time::timeout(remaining, lines.next_line()).await {
            Ok(Ok(Some(line))) => {
                if let Some(addr) = parse_listen_addr_from_log_line(&line) {
                    // Drain remaining stdout so the child never blocks on a full pipe.
                    tokio::spawn(async move {
                        while let Ok(Some(_)) = lines.next_line().await {}
                    });
                    return Ok(addr);
                }
            }
            Ok(Ok(None)) => {
                let status = child
                    .try_wait()
                    .context("failed to poll spawned relay status after stdout EOF")?;
                bail!(
                    "spawned relay closed stdout before reporting listen address (status: {status:?})"
                );
            }
            Ok(Err(err)) => {
                return Err(err).context("failed reading spawned relay stdout");
            }
            Err(_) => {
                bail!("timed out waiting for spawned relay to report bound listen address");
            }
        }
    }
}

fn build_bench_relay_config(listen_addr: &str, connections: usize, rooms: usize) -> RelayConfig {
    let devices_per_room = connections.div_ceil(rooms).max(16);
    RelayConfig {
        mode: RelayMode::Private,
        listen_addr: listen_addr.to_string(),
        public_url: format!("ws://{listen_addr}/v1/ws"),
        relay_epoch: 1,
        relay_signing_key_hex: None,
        max_conns_per_ip: connections.saturating_add(256).max(4096),
        max_total_conns: connections.saturating_add(512).max(4096),
        max_devices_per_room: devices_per_room,
        max_rooms: rooms.saturating_add(256).max(2048),
        global_bulk_mem_bytes: 134_217_728,
        room_bulk_mem_bytes: 262_144,
        handshake_burst: u32::try_from(connections.saturating_add(256).max(4096)).unwrap_or(u32::MAX),
        handshake_refill_per_sec: 4096.0,
        resolve_burst: u32::try_from(connections.saturating_add(256).max(4096)).unwrap_or(u32::MAX),
        resolve_refill_per_sec: 4096.0,
        ..RelayConfig::default()
    }
}

async fn wait_for_healthz(
    tcp_addr: &str,
    host_header: &str,
    path: &str,
    timeout: Duration,
    mut child: Option<&mut Child>,
) -> Result<()> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(proc_child) = child.as_deref_mut()
            && let Some(status) = proc_child
                .try_wait()
                .context("failed to poll spawned relay child status")?
        {
            bail!(
                "spawned relay exited prematurely with status {status} before /healthz was ready"
            );
        }
        if let Ok(Ok(mut stream)) =
            tokio::time::timeout(HEALTHZ_PROBE_TIMEOUT, TcpStream::connect(tcp_addr)).await
        {
            let req = format!(
                "GET {path} HTTP/1.1\r\nHost: {host_header}\r\nConnection: close\r\n\r\n"
            );
            if matches!(
                tokio::time::timeout(HEALTHZ_PROBE_TIMEOUT, stream.write_all(req.as_bytes())).await,
                Ok(Ok(()))
            ) {
                let mut buf = [0_u8; 512];
                if let Ok(Ok(n)) =
                    tokio::time::timeout(HEALTHZ_PROBE_TIMEOUT, stream.read(&mut buf)).await
                    && let Some(head_bytes) = buf.get(..n)
                    && !head_bytes.is_empty()
                {
                    let head = String::from_utf8_lossy(head_bytes);
                    if head.starts_with("HTTP/1.1 200") || head.starts_with("HTTP/1.0 200") {
                        return Ok(());
                    }
                }
            }
        }
        if Instant::now() >= deadline {
            bail!("timed out waiting for relay /healthz at http://{tcp_addr}{path}");
        }
        sleep(Duration::from_millis(50)).await;
    }
}

async fn prepare_target(args: &BenchArgs) -> Result<(TargetEndpoints, SpawnedRelayGuard)> {
    if let Some(raw_target) = &args.target {
        let endpoints = normalize_target_url(raw_target)?;
        if let (Some(addr), Some(host)) = (
            endpoints.healthz_tcp_addr.as_deref(),
            endpoints.healthz_host_header.as_deref(),
        ) {
            wait_for_healthz(
                addr,
                host,
                &endpoints.healthz_path,
                Duration::from_secs(10),
                None,
            )
            .await?;
        }
        let guard = SpawnedRelayGuard {
            child: None,
            config_path: None,
            in_process: None,
            pid: args.relay_pid,
            mode_label: match args.relay_pid {
                Some(pid) => format!("external target ({}) [PID {pid}]", endpoints.ws_url),
                None => format!("external target ({}) [no --relay-pid]", endpoints.ws_url),
            },
        };
        return Ok((endpoints, guard));
    }

    let binary_path = match &args.spawn_relay_bin {
        Some(path) => Some(path.clone()),
        None => find_sibling_relay_binary(),
    };

    if let Some(bin) = binary_path {
        let cfg = build_bench_relay_config("127.0.0.1:0", args.connections, args.rooms);
        let toml_text = toml::to_string_pretty(&cfg)
            .context("failed to serialize temporary bench RelayConfig to TOML")?;
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let config_path = env::temp_dir().join(format!(
            "noctune-relay-bench-{}-{nonce}.toml",
            std::process::id(),
        ));
        fs::write(&config_path, toml_text)
            .with_context(|| format!("failed to write temp config {}", config_path.display()))?;

        let child = Command::new(&bin)
            .arg("--config")
            .arg(&config_path)
            .env("RUST_LOG", "info,noctune_relay=info")
            .env("NO_COLOR", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("failed to spawn relay binary {}", bin.display()))?;
        let pid = child.id();

        let mut guard = SpawnedRelayGuard {
            child: Some(child),
            config_path: Some(config_path),
            in_process: None,
            pid,
            mode_label: format!(
                "spawned child process ({}) [PID {}]",
                bin.display(),
                pid.map_or_else(|| "unknown".to_string(), |p| p.to_string())
            ),
        };

        let addr = match guard.child.as_mut() {
            Some(proc_child) => {
                match read_bound_addr_from_stdout(proc_child, Duration::from_secs(10)).await {
                    Ok(addr) => addr,
                    Err(err) => {
                        guard.shutdown().await;
                        return Err(err);
                    }
                }
            }
            None => {
                guard.shutdown().await;
                bail!("spawned relay child handle missing");
            }
        };
        let addr_str = addr.to_string();

        if let Err(err) = wait_for_healthz(
            &addr_str,
            &addr_str,
            "/healthz",
            Duration::from_secs(10),
            guard.child.as_mut(),
        )
        .await
        {
            guard.shutdown().await;
            return Err(err);
        }

        let endpoints = TargetEndpoints {
            ws_url: format!("ws://{addr_str}/v1/ws"),
            healthz_tcp_addr: Some(addr_str.clone()),
            healthz_host_header: Some(addr_str),
            healthz_path: "/healthz".to_string(),
        };
        return Ok((endpoints, guard));
    }

    // Fallback when standalone binary is not present next to bench executable
    let cfg = build_bench_relay_config("127.0.0.1:0", args.connections, args.rooms);
    let handle = spawn_relay(cfg)
        .await
        .context("failed to start in-process fallback noctune-relay")?;
    let ws_url = handle.ws_url().to_string();
    let addr_str = handle.addr().to_string();
    let self_pid = std::process::id();
    let endpoints = TargetEndpoints {
        ws_url,
        healthz_tcp_addr: Some(addr_str.clone()),
        healthz_host_header: Some(addr_str),
        healthz_path: "/healthz".to_string(),
    };
    let guard = SpawnedRelayGuard {
        child: None,
        config_path: None,
        in_process: Some(handle),
        pid: Some(self_pid),
        mode_label: format!("in-process RelayHandle [PID {self_pid}, includes bench load]"),
    };
    Ok((endpoints, guard))
}

#[derive(Debug, Clone, Default)]
struct ProcReport {
    pid: Option<u32>,
    baseline_rss_mib: Option<f64>,
    steady_rss_mib: Option<f64>,
    peak_rss_mib: Option<f64>,
    avg_single_core_cpu_pct: Option<f64>,
    peak_single_core_cpu_pct: Option<f64>,
    avg_host_cpu_pct: Option<f64>,
    peak_host_cpu_pct: Option<f64>,
    logical_cores: usize,
    sample_count: usize,
}

fn detect_clk_tck() -> f64 {
    if let Ok(bytes) = fs::read("/proc/self/auxv") {
        let word_size = std::mem::size_of::<usize>();
        let entry_size = word_size * 2;
        if entry_size > 0 {
            for chunk in bytes.chunks_exact(entry_size) {
                if let (Some(k_bytes), Some(v_bytes)) =
                    (chunk.get(..word_size), chunk.get(word_size..entry_size))
                {
                    let key = usize_from_ne_bytes(k_bytes);
                    let val = usize_from_ne_bytes(v_bytes);
                    // AT_CLKTCK == 17 on Linux
                    if key == 17 && val > 0 {
                        return val as f64;
                    }
                    if key == 0 {
                        break;
                    }
                }
            }
        }
    }
    100.0
}

fn usize_from_ne_bytes(slice: &[u8]) -> usize {
    let mut acc = 0_usize;
    if cfg!(target_endian = "little") {
        for (idx, b) in slice.iter().enumerate() {
            acc |= (*b as usize) << (idx * 8);
        }
    } else {
        for b in slice {
            acc = (acc << 8) | (*b as usize);
        }
    }
    acc
}

fn read_proc_rss_mib(pid: u32) -> Option<f64> {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kb_str = rest.split_whitespace().next()?;
            let kb = kb_str.parse::<f64>().ok()?;
            return Some(kb / 1024.0);
        }
    }
    None
}

fn read_proc_cpu_ticks(pid: u32) -> Option<u64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rparen = stat.rfind(')')?;
    let after = stat.get(rparen + 1..)?;
    let fields: Vec<&str> = after.split_whitespace().collect();
    // After ')': index 0 is state (field 3), so utime (field 14) is index 11 and stime (field 15) is index 12.
    let utime = fields.get(11)?.parse::<u64>().ok()?;
    let stime = fields.get(12)?.parse::<u64>().ok()?;
    Some(utime.saturating_add(stime))
}

struct ProcSample {
    rss_mib: f64,
    cpu_pct: Option<f64>,
}

struct ProcSampler {
    pid: Option<u32>,
    baseline_rss_mib: Option<f64>,
    start_ticks: Option<u64>,
    start_time: Instant,
    stop: Arc<AtomicBool>,
    task: Option<tokio::task::JoinHandle<Vec<ProcSample>>>,
}

impl ProcSampler {
    fn start(pid: Option<u32>) -> Self {
        let baseline_rss_mib = pid.and_then(read_proc_rss_mib);
        Self {
            pid,
            baseline_rss_mib,
            start_ticks: None,
            start_time: Instant::now(),
            stop: Arc::new(AtomicBool::new(false)),
            task: None,
        }
    }

    fn begin_steady_window(&mut self) {
        self.start_time = Instant::now();
        self.start_ticks = self.pid.and_then(read_proc_cpu_ticks);
        if let Some(pid) = self.pid {
            let stop = Arc::clone(&self.stop);
            let clk_tck = detect_clk_tck();
            let handle = tokio::spawn(async move {
                let mut samples = Vec::new();
                let mut prev_ticks = read_proc_cpu_ticks(pid);
                let mut prev_at = Instant::now();
                let mut ticker = interval(Duration::from_millis(PROC_SAMPLE_INTERVAL_MS));
                ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                ticker.tick().await;
                while !stop.load(Ordering::Relaxed) {
                    ticker.tick().await;
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let now = Instant::now();
                    let rss = read_proc_rss_mib(pid);
                    let cur_ticks = read_proc_cpu_ticks(pid);
                    let interval_cpu_pct = match (prev_ticks, cur_ticks) {
                        (Some(pt), Some(ct)) => {
                            let elapsed = now.duration_since(prev_at).as_secs_f64();
                            if elapsed > 0.01 {
                                let delta_secs = ct.saturating_sub(pt) as f64 / clk_tck;
                                Some((delta_secs / elapsed) * 100.0)
                            } else {
                                None
                            }
                        }
                        _ => None,
                    };
                    prev_ticks = cur_ticks;
                    prev_at = now;
                    if let Some(rss_mib) = rss {
                        samples.push(ProcSample {
                            rss_mib,
                            cpu_pct: interval_cpu_pct,
                        });
                    }
                }
                samples
            });
            self.task = Some(handle);
        }
    }

    async fn finish(mut self) -> ProcReport {
        self.stop.store(true, Ordering::Relaxed);
        let samples = match self.task.take() {
            Some(handle) => handle.await.unwrap_or_default(),
            None => Vec::new(),
        };
        let end_ticks = self.pid.and_then(read_proc_cpu_ticks);
        let elapsed_secs = self.start_time.elapsed().as_secs_f64();
        let clk_tck = detect_clk_tck();
        let logical_cores = std::thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .unwrap_or(1);

        let avg_single_core_cpu_pct = match (self.start_ticks, end_ticks) {
            (Some(s), Some(e)) if elapsed_secs > 0.05 => {
                let cpu_secs = e.saturating_sub(s) as f64 / clk_tck;
                Some((cpu_secs / elapsed_secs) * 100.0)
            }
            _ => None,
        };

        let mut rss_sum = 0.0_f64;
        let mut peak_rss_mib: Option<f64> = None;
        let mut peak_single_core_cpu_pct: Option<f64> = None;
        for sample in &samples {
            rss_sum += sample.rss_mib;
            peak_rss_mib = Some(peak_rss_mib.map_or(sample.rss_mib, |cur| cur.max(sample.rss_mib)));
            if let Some(cpu) = sample.cpu_pct {
                peak_single_core_cpu_pct =
                    Some(peak_single_core_cpu_pct.map_or(cpu, |cur| cur.max(cpu)));
            }
        }
        let steady_rss_mib = if samples.is_empty() {
            self.pid.and_then(read_proc_rss_mib)
        } else {
            Some(rss_sum / samples.len() as f64)
        };
        let peak_rss_mib = peak_rss_mib.or(steady_rss_mib);
        let avg_host_cpu_pct = avg_single_core_cpu_pct.map(|v| v / logical_cores as f64);
        let peak_host_cpu_pct = peak_single_core_cpu_pct.map(|v| v / logical_cores as f64);

        ProcReport {
            pid: self.pid,
            baseline_rss_mib: self.baseline_rss_mib,
            steady_rss_mib,
            peak_rss_mib,
            avg_single_core_cpu_pct,
            peak_single_core_cpu_pct,
            avg_host_cpu_pct,
            peak_host_cpu_pct,
            logical_cores,
            sample_count: samples.len(),
        }
    }
}

struct BenchMetrics {
    measuring: AtomicBool,
    auth_ok: AtomicU64,
    auth_fail: AtomicU64,
    // Client->relay bytes = relay ingress; relay->client bytes = relay egress.
    relay_ingress_bytes: AtomicU64,
    relay_egress_bytes: AtomicU64,
    state_realtime_sent: AtomicU64,
    state_realtime_recv: AtomicU64,
    command_critical_sent: AtomicU64,
    command_critical_recv: AtomicU64,
    bulk_sent: AtomicU64,
    bulk_recv: AtomicU64,
    pings_sent: AtomicU64,
    pongs_recv: AtomicU64,
    transfers_begun: AtomicU64,
    transfers_committed: AtomicU64,
    transfers_aborted: AtomicU64,
    ws_errors: AtomicU64,
    auth_latencies_us: Mutex<Vec<u64>>,
    ping_rtts_us: Mutex<Vec<u64>>,
}

impl BenchMetrics {
    fn new() -> Self {
        Self {
            measuring: AtomicBool::new(false),
            auth_ok: AtomicU64::new(0),
            auth_fail: AtomicU64::new(0),
            relay_ingress_bytes: AtomicU64::new(0),
            relay_egress_bytes: AtomicU64::new(0),
            state_realtime_sent: AtomicU64::new(0),
            state_realtime_recv: AtomicU64::new(0),
            command_critical_sent: AtomicU64::new(0),
            command_critical_recv: AtomicU64::new(0),
            bulk_sent: AtomicU64::new(0),
            bulk_recv: AtomicU64::new(0),
            pings_sent: AtomicU64::new(0),
            pongs_recv: AtomicU64::new(0),
            transfers_begun: AtomicU64::new(0),
            transfers_committed: AtomicU64::new(0),
            transfers_aborted: AtomicU64::new(0),
            ws_errors: AtomicU64::new(0),
            auth_latencies_us: Mutex::new(Vec::new()),
            ping_rtts_us: Mutex::new(Vec::new()),
        }
    }

    fn is_measuring(&self) -> bool {
        self.measuring.load(Ordering::Relaxed)
    }

    fn start_measuring(&self) {
        self.relay_ingress_bytes.store(0, Ordering::Relaxed);
        self.relay_egress_bytes.store(0, Ordering::Relaxed);
        self.state_realtime_sent.store(0, Ordering::Relaxed);
        self.state_realtime_recv.store(0, Ordering::Relaxed);
        self.command_critical_sent.store(0, Ordering::Relaxed);
        self.command_critical_recv.store(0, Ordering::Relaxed);
        self.bulk_sent.store(0, Ordering::Relaxed);
        self.bulk_recv.store(0, Ordering::Relaxed);
        self.pings_sent.store(0, Ordering::Relaxed);
        self.pongs_recv.store(0, Ordering::Relaxed);
        self.transfers_begun.store(0, Ordering::Relaxed);
        self.transfers_committed.store(0, Ordering::Relaxed);
        self.transfers_aborted.store(0, Ordering::Relaxed);
        self.measuring.store(true, Ordering::Release);
    }

    fn stop_measuring(&self) {
        self.measuring.store(false, Ordering::Release);
    }
}

struct RoomShared {
    room_id: RoomId,
    group_key: GroupKey,
    devices: Vec<PubKey32>,
    active_index: AtomicU64,
    playback_epoch: AtomicU64,
}

#[derive(Clone)]
struct VirtualDevice {
    index: usize,
    room_idx: usize,
    slot_in_room: usize,
    identity: DeviceIdentity,
    cert: DeviceCert,
    room: Arc<RoomShared>,
}

fn build_sample_manifest_bytes(rev: u64) -> Result<Vec<u8>> {
    let mut items = Vec::with_capacity(200);
    for i in 0_u64..200_u64 {
        items.push(QueueItemRef {
            queue_item_id: rev.saturating_mul(1000).saturating_add(i + 1),
            track_id: format!("{}", 10_000_000 + i),
        });
    }
    let manifest = QueueManifest {
        queue_rev: rev,
        items,
        active_item_id: Some(rev.saturating_mul(1000).saturating_add(1)),
        shuffle_order: None,
        repeat: RepeatModeWire::None,
        context: PlaybackContext::Liked,
        ai_injected_ids: Vec::new(),
    };
    let compressed = encode_manifest_compressed(&manifest)
        .context("failed to compress benchmark QueueManifest")?;
    Ok(compressed)
}

fn make_cmd_id(dev_idx: usize, seq: u64) -> [u8; 16] {
    let mut out = [0_u8; 16];
    let left = (dev_idx as u64).to_be_bytes();
    let right = seq.to_be_bytes();
    out[..8].copy_from_slice(&left);
    out[8..].copy_from_slice(&right);
    out
}

async fn send_wire_msg<S>(
    sink: &mut S,
    msg: &WireMessage,
    metrics: &BenchMetrics,
) -> Result<()>
where
    S: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let text = serde_json::to_string(msg).context("failed to serialize WireMessage")?;
    let wire_len = text.len() as u64;
    sink.send(Message::Text(text.into()))
        .await
        .context("websocket send failed")?;
    if metrics.is_measuring() {
        metrics
            .relay_ingress_bytes
            .fetch_add(wire_len, Ordering::Relaxed);
    }
    Ok(())
}

struct BenchContext {
    ws_url: String,
    handshake_sem: Arc<Semaphore>,
    start_tx: Arc<watch::Sender<bool>>,
    start_rx: watch::Receiver<bool>,
    ready_counter: Arc<AtomicU64>,
    total_devices: usize,
    stop_rx: watch::Receiver<bool>,
    metrics: Arc<BenchMetrics>,
    sample_manifest: Vec<u8>,
}

async fn run_virtual_device(dev: VirtualDevice, ctx: Arc<BenchContext>) {
    let _permit = match ctx.handshake_sem.acquire().await {
        Ok(p) => p,
        Err(_) => {
            ctx.metrics.auth_fail.fetch_add(1, Ordering::Relaxed);
            return;
        }
    };

    let t_auth = Instant::now();
    let (ws_stream, _) = match connect_async(&ctx.ws_url).await {
        Ok(pair) => pair,
        Err(e) => {
            if ctx.metrics.auth_fail.fetch_add(1, Ordering::Relaxed) < 5 {
                eprintln!("[bench] dev {} connect_async failed: {e}", dev.index);
            }
            return;
        }
    };

    let (mut sink, mut stream) = ws_stream.split();

    let challenge = match stream.next().await {
        Some(Ok(Message::Text(txt))) => match serde_json::from_str::<WireMessage>(txt.as_str()) {
            Ok(WireMessage::AuthChallenge {
                nonce,
                server_generation,
                ..
            }) => (nonce, server_generation),
            Ok(other) => {
                if ctx.metrics.auth_fail.fetch_add(1, Ordering::Relaxed) < 5 {
                    eprintln!("[bench] dev {} expected AuthChallenge, got {other:?}", dev.index);
                }
                return;
            }
            Err(e) => {
                if ctx.metrics.auth_fail.fetch_add(1, Ordering::Relaxed) < 5 {
                    eprintln!("[bench] dev {} AuthChallenge JSON err: {e}", dev.index);
                }
                return;
            }
        },
        other => {
            if ctx.metrics.auth_fail.fetch_add(1, Ordering::Relaxed) < 5 {
                eprintln!("[bench] dev {} AuthChallenge stream err: {other:?}", dev.index);
            }
            return;
        }
    };

    let sig = match dev
        .identity
        .sign_auth_challenge(dev.room.room_id, &challenge.0, challenge.1)
    {
        Ok(s) => s,
        Err(e) => {
            if ctx.metrics.auth_fail.fetch_add(1, Ordering::Relaxed) < 5 {
                eprintln!("[bench] dev {} sign_auth_challenge err: {e}", dev.index);
            }
            return;
        }
    };

    let auth_resp = WireMessage::AuthResponse {
        room_id: dev.room.room_id,
        device_pk: dev.identity.device_pk,
        device_name: format!("bench-dev-{}", dev.index),
        device_kind: DeviceKind::Desktop,
        cert: dev.cert.clone(),
        capabilities: DeviceCapabilities::default(),
        last_playback_epoch: 0,
        sig,
    };

    if let Err(e) = send_wire_msg(&mut sink, &auth_resp, &ctx.metrics).await {
        if ctx.metrics.auth_fail.fetch_add(1, Ordering::Relaxed) < 5 {
            eprintln!("[bench] dev {} send AuthResponse err: {e}", dev.index);
        }
        return;
    }

    match stream.next().await {
        Some(Ok(Message::Text(txt))) => match serde_json::from_str::<WireMessage>(txt.as_str()) {
            Ok(WireMessage::AuthOk {
                session_version,
                active_device_pk,
                ..
            }) => {
                dev.room
                    .playback_epoch
                    .fetch_max(session_version.playback_epoch, Ordering::Relaxed);
                if let Some(active_pk) = active_device_pk
                    && let Some(idx) = dev.room.devices.iter().position(|pk| *pk == active_pk)
                {
                    dev.room.active_index.store(idx as u64, Ordering::Relaxed);
                }
            }
            Ok(other) => {
                if ctx.metrics.auth_fail.fetch_add(1, Ordering::Relaxed) < 5 {
                    eprintln!("[bench] dev {} expected AuthOk, got {other:?}", dev.index);
                }
                return;
            }
            Err(e) => {
                if ctx.metrics.auth_fail.fetch_add(1, Ordering::Relaxed) < 5 {
                    eprintln!("[bench] dev {} AuthOk JSON err: {e}", dev.index);
                }
                return;
            }
        },
        other => {
            if ctx.metrics.auth_fail.fetch_add(1, Ordering::Relaxed) < 5 {
                eprintln!("[bench] dev {} AuthOk stream err: {other:?}", dev.index);
            }
            return;
        }
    }

    drop(_permit);

    let auth_us = t_auth.elapsed().as_micros() as u64;
    {
        let mut guard = ctx.metrics.auth_latencies_us.lock().await;
        guard.push(auth_us);
    }
    ctx.metrics.auth_ok.fetch_add(1, Ordering::Relaxed);
    if ctx.ready_counter.fetch_add(1, Ordering::AcqRel) + 1 == ctx.total_devices as u64 {
        let _ = ctx.start_tx.send(true);
    }

    // Wait for all peers (or stop signal if aborted) before starting steady-state load
    let mut start_rx = ctx.start_rx.clone();
    let mut stop_rx = ctx.stop_rx.clone();
    tokio::select! {
        _ = async { let _ = start_rx.wait_for(|started| *started).await; } => {}
        _ = async { let _ = stop_rx.wait_for(|stopped| *stopped).await; } => {
            let _ = tokio::time::timeout(WS_CLOSE_TIMEOUT, sink.close()).await;
            return;
        }
    }

    // Stagger initial timers per device so 1,024 clients don't fire in lockstep
    let stagger_ms = (dev.index as u64 * 13) % 900;
    if stagger_ms > 0 {
        tokio::select! {
            _ = sleep(Duration::from_millis(stagger_ms)) => {}
            _ = async { let _ = stop_rx.wait_for(|stopped| *stopped).await; } => {
                let _ = tokio::time::timeout(WS_CLOSE_TIMEOUT, sink.close()).await;
                return;
            }
        }
    }

    let mut state_tick = interval(Duration::from_millis(1000));
    state_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut ping_tick = interval(Duration::from_millis(2000));
    ping_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut cmd_tick = interval(Duration::from_millis(4000));
    cmd_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut bulk_tick = interval(Duration::from_millis(8000));
    bulk_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut transfer_tick = interval(Duration::from_millis(5000));
    transfer_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    let mut seq_realtime: u64 = 1;
    let mut seq_critical: u64 = 1;
    let mut seq_bulk: u64 = 1;
    let mut transfer_round: usize = 0;
    let mut last_ping_ms: i64 = 0;
    let mut pending_pings: HashMap<i64, Instant> = HashMap::new();
    let mut local_rtts_us: Vec<u64> = Vec::with_capacity(32);

    while !*stop_rx.borrow() {
        tokio::select! {
            biased;
            _ = async { let _ = stop_rx.wait_for(|stopped| *stopped).await; } => {
                break;
            }
            incoming = stream.next() => {
                match incoming {
                    Some(Ok(Message::Text(txt))) => {
                        if ctx.metrics.is_measuring() {
                            ctx.metrics
                                .relay_egress_bytes
                                .fetch_add(txt.len() as u64, Ordering::Relaxed);
                        }
                        if let Ok(msg) = serde_json::from_str::<WireMessage>(txt.as_str()) {
                            match msg {
                                WireMessage::Pong { client_ms, .. } => {
                                    if ctx.metrics.is_measuring() {
                                        ctx.metrics.pongs_recv.fetch_add(1, Ordering::Relaxed);
                                    }
                                    if let Some(sent_at) = pending_pings.remove(&client_ms) {
                                        let rtt = sent_at.elapsed().as_micros() as u64;
                                        if ctx.metrics.is_measuring() {
                                            local_rtts_us.push(rtt);
                                        }
                                    }
                                }
                                WireMessage::StateRealtime(_) => {
                                    if ctx.metrics.is_measuring() {
                                        ctx.metrics.state_realtime_recv.fetch_add(1, Ordering::Relaxed);
                                    }
                                }
                                WireMessage::CommandCritical(_) => {
                                    if ctx.metrics.is_measuring() {
                                        ctx.metrics.command_critical_recv.fetch_add(1, Ordering::Relaxed);
                                    }
                                }
                                WireMessage::BulkTransfer(_) => {
                                    if ctx.metrics.is_measuring() {
                                        ctx.metrics.bulk_recv.fetch_add(1, Ordering::Relaxed);
                                    }
                                }
                                WireMessage::TransferPrepare { transfer_id, target_device_pk, .. } => {
                                    let ready = WireMessage::TransferReady {
                                        transfer_id,
                                        target_device_pk,
                                    };
                                    if send_wire_msg(&mut sink, &ready, &ctx.metrics).await.is_err() {
                                        ctx.metrics.ws_errors.fetch_add(1, Ordering::Relaxed);
                                        break;
                                    }
                                }
                                WireMessage::FreezeAndYield { transfer_id, .. } => {
                                    let ack = WireMessage::YieldAck {
                                        transfer_id,
                                        exact_pos_ms: 42_000,
                                    };
                                    if send_wire_msg(&mut sink, &ack, &ctx.metrics).await.is_err() {
                                        ctx.metrics.ws_errors.fetch_add(1, Ordering::Relaxed);
                                        break;
                                    }
                                }
                                WireMessage::TransferCommit {
                                    new_active_device_pk,
                                    new_playback_epoch,
                                    ..
                                } => {
                                    dev.room
                                        .playback_epoch
                                        .fetch_max(new_playback_epoch, Ordering::Relaxed);
                                    if let Some(idx) = dev
                                        .room
                                        .devices
                                        .iter()
                                        .position(|pk| *pk == new_active_device_pk)
                                    {
                                        dev.room.active_index.store(idx as u64, Ordering::Relaxed);
                                    }
                                    if dev.identity.device_pk == new_active_device_pk
                                        && ctx.metrics.is_measuring()
                                    {
                                        ctx.metrics
                                            .transfers_committed
                                            .fetch_add(1, Ordering::Relaxed);
                                    }
                                }
                                WireMessage::TransferAbort { .. } => {
                                    if ctx.metrics.is_measuring() {
                                        ctx.metrics.transfers_aborted.fetch_add(1, Ordering::Relaxed);
                                    }
                                }
                                WireMessage::RoomPresence {
                                    session_version,
                                    active_device_pk,
                                    ..
                                } => {
                                    dev.room
                                        .playback_epoch
                                        .fetch_max(session_version.playback_epoch, Ordering::Relaxed);
                                    if let Some(pk) = active_device_pk
                                        && let Some(idx) =
                                            dev.room.devices.iter().position(|d| *d == pk)
                                    {
                                        dev.room.active_index.store(idx as u64, Ordering::Relaxed);
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    Some(Ok(Message::Binary(bin))) => {
                        if ctx.metrics.is_measuring() {
                            ctx.metrics
                                .relay_egress_bytes
                                .fetch_add(bin.len() as u64, Ordering::Relaxed);
                        }
                    }
                    Some(Ok(Message::Ping(p))) => {
                        let _ = sink.send(Message::Pong(p)).await;
                    }
                    Some(Ok(Message::Close(_))) | None => {
                        break;
                    }
                    Some(Ok(_)) => {}
                    Some(Err(_)) => {
                        ctx.metrics.ws_errors.fetch_add(1, Ordering::Relaxed);
                        break;
                    }
                }
            }
            _ = state_tick.tick() => {
                let active_slot = dev.room.active_index.load(Ordering::Relaxed) as usize;
                if active_slot == dev.slot_in_room {
                    let epoch = dev.room.playback_epoch.load(Ordering::Relaxed);
                    let now_ms = chrono::Utc::now().timestamp_millis();
                    let cmd_id = make_cmd_id(dev.index, seq_realtime);
                    let payload = E2ePayload::StateSnapshot {
                        cmd_id,
                        clock: PlaybackClock {
                            anchor_pos_ms: seq_realtime.saturating_mul(1000),
                            anchor_server_ms: now_ms,
                            rate: 1.0,
                            state: ClockState::Playing,
                        },
                        queue_rev: 1,
                        active_item_id: Some(1),
                        current_track: None,
                        context: PlaybackContext::Liked,
                        shuffle: false,
                        smart_shuffle: false,
                        repeat: RepeatModeWire::None,
                        dj_enabled: false,
                        volume: 0.85,
                        muted: false,
                        speed_pitch: 1.0,
                        uncensor: None,
                    };
                    if let Ok(env) = E2eEnvelope::seal(
                        dev.room.room_id,
                        &dev.room.group_key,
                        dev.identity.device_pk,
                        epoch,
                        seq_realtime,
                        &payload,
                    ) {
                        seq_realtime = seq_realtime.saturating_add(1);
                        let msg = WireMessage::StateRealtime(env);
                        if send_wire_msg(&mut sink, &msg, &ctx.metrics).await.is_err() {
                            ctx.metrics.ws_errors.fetch_add(1, Ordering::Relaxed);
                            break;
                        }
                        if ctx.metrics.is_measuring() {
                            ctx.metrics.state_realtime_sent.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
            }
            _ = ping_tick.tick() => {
                let mut client_ms = chrono::Utc::now().timestamp_millis();
                if client_ms <= last_ping_ms {
                    client_ms = last_ping_ms.saturating_add(1);
                }
                last_ping_ms = client_ms;
                let now = Instant::now();
                pending_pings.retain(|_, sent_at| {
                    now.saturating_duration_since(*sent_at) < PENDING_PING_TTL
                });
                if pending_pings.len() >= PENDING_PING_MAX_ENTRIES
                    && let Some(oldest_key) = pending_pings.keys().min().copied()
                {
                    pending_pings.remove(&oldest_key);
                }
                pending_pings.insert(client_ms, now);
                let ping = WireMessage::Ping { client_ms };
                if send_wire_msg(&mut sink, &ping, &ctx.metrics).await.is_err() {
                    ctx.metrics.ws_errors.fetch_add(1, Ordering::Relaxed);
                    break;
                }
                if ctx.metrics.is_measuring() {
                    ctx.metrics.pings_sent.fetch_add(1, Ordering::Relaxed);
                }
            }
            _ = cmd_tick.tick() => {
                let active_slot = dev.room.active_index.load(Ordering::Relaxed) as usize;
                if active_slot != dev.slot_in_room && dev.slot_in_room == (active_slot + 1) % dev.room.devices.len() {
                    let epoch = dev.room.playback_epoch.load(Ordering::Relaxed);
                    let cmd_id = make_cmd_id(dev.index, seq_critical);
                    let payload = E2ePayload::RemoteCommand {
                        cmd_id,
                        command: RemotePlaybackCmd::SetVolume { volume: 0.75 },
                    };
                    if let Ok(env) = E2eEnvelope::seal(
                        dev.room.room_id,
                        &dev.room.group_key,
                        dev.identity.device_pk,
                        epoch,
                        seq_critical,
                        &payload,
                    ) {
                        seq_critical = seq_critical.saturating_add(1);
                        let msg = WireMessage::CommandCritical(env);
                        if send_wire_msg(&mut sink, &msg, &ctx.metrics).await.is_err() {
                            ctx.metrics.ws_errors.fetch_add(1, Ordering::Relaxed);
                            break;
                        }
                        if ctx.metrics.is_measuring() {
                            ctx.metrics.command_critical_sent.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
            }
            _ = bulk_tick.tick() => {
                let active_slot = dev.room.active_index.load(Ordering::Relaxed) as usize;
                if active_slot == dev.slot_in_room {
                    let epoch = dev.room.playback_epoch.load(Ordering::Relaxed);
                    let cmd_id = make_cmd_id(dev.index, seq_bulk);
                    let payload = E2ePayload::QueueManifestCompressed {
                        cmd_id,
                        queue_rev: seq_bulk,
                        compressed_manifest: ctx.sample_manifest.clone(),
                    };
                    if let Ok(env) = E2eEnvelope::seal(
                        dev.room.room_id,
                        &dev.room.group_key,
                        dev.identity.device_pk,
                        epoch,
                        seq_bulk,
                        &payload,
                    ) {
                        seq_bulk = seq_bulk.saturating_add(1);
                        let msg = WireMessage::BulkTransfer(env);
                        if send_wire_msg(&mut sink, &msg, &ctx.metrics).await.is_err() {
                            ctx.metrics.ws_errors.fetch_add(1, Ordering::Relaxed);
                            break;
                        }
                        if ctx.metrics.is_measuring() {
                            ctx.metrics.bulk_sent.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
            }
            _ = transfer_tick.tick() => {
                transfer_round = transfer_round.wrapping_add(1);
                // Drive 2PC transfers across ~1/4 of rooms per 5s interval to avoid flooding
                if dev.room.devices.len() > 1 && dev.room_idx % 4 == (transfer_round % 4) {
                    let active_slot = dev.room.active_index.load(Ordering::Relaxed) as usize;
                    let target_slot = (active_slot + 1) % dev.room.devices.len();
                    if dev.slot_in_room == target_slot {
                        let expected_epoch = dev
                            .room
                            .playback_epoch
                            .load(Ordering::Relaxed)
                            .saturating_add(1);
                        let cmd_id = make_cmd_id(dev.index, seq_critical.saturating_add(9000).saturating_add(transfer_round as u64));
                        if let Ok(proof) = dev.identity.sign_transfer_proof(
                            dev.room.room_id,
                            dev.cert.clone(),
                            dev.identity.device_pk,
                            cmd_id,
                            expected_epoch,
                            false,
                        ) {
                            let begin = WireMessage::TransferBegin {
                                target_device_pk: dev.identity.device_pk,
                                expected_playback_epoch: expected_epoch,
                                proof,
                            };
                            if send_wire_msg(&mut sink, &begin, &ctx.metrics).await.is_err() {
                                ctx.metrics.ws_errors.fetch_add(1, Ordering::Relaxed);
                                break;
                            }
                            if ctx.metrics.is_measuring() {
                                ctx.metrics.transfers_begun.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    }
                }
            }
        }
    }

    if !local_rtts_us.is_empty() {
        let mut guard = ctx.metrics.ping_rtts_us.lock().await;
        guard.extend_from_slice(&local_rtts_us);
    }
    let _ = tokio::time::timeout(WS_CLOSE_TIMEOUT, sink.close()).await;
}

fn percentile_ms(sorted_us: &[u64], pct: f64) -> f64 {
    if sorted_us.is_empty() {
        return 0.0;
    }
    let rank = ((pct / 100.0) * (sorted_us.len().saturating_sub(1) as f64)).round() as usize;
    let idx = rank.min(sorted_us.len().saturating_sub(1));
    sorted_us.get(idx).copied().unwrap_or(0) as f64 / 1000.0
}

fn format_opt_f64(val: Option<f64>, unit: &str) -> String {
    match val {
        Some(v) => format!("{v:.2} {unit}"),
        None => "N/A".to_string(),
    }
}

#[tokio::main(flavor = "multi_thread")]
async fn main() -> Result<()> {
    let Some(args) = parse_args()? else {
        return Ok(());
    };

    let (endpoints, relay_guard) = prepare_target(&args).await?;
    let mut proc_sampler = ProcSampler::start(relay_guard.pid);

    // Pre-build rooms and device identities before starting WS ramp-up
    let now_ms = chrono::Utc::now().timestamp_millis();
    let mut room_shared_list = Vec::with_capacity(args.rooms);
    let mut room_identities = Vec::with_capacity(args.rooms);
    for _ in 0..args.rooms {
        let room_id_obj = RoomIdentity::generate()
            .context("failed to generate benchmark RoomIdentity")?;
        let group_key = room_id_obj
            .initial_group_key()
            .context("failed to derive benchmark initial GroupKey")?;
        let room_shared = Arc::new(RoomShared {
            room_id: room_id_obj.room_id(),
            group_key,
            devices: Vec::new(),
            active_index: AtomicU64::new(0),
            playback_epoch: AtomicU64::new(0),
        });
        room_identities.push(room_id_obj);
        room_shared_list.push(room_shared);
    }

    let mut device_pks_by_room: Vec<Vec<PubKey32>> = vec![Vec::new(); args.rooms];
    let mut raw_devices = Vec::with_capacity(args.connections);
    for idx in 0..args.connections {
        let room_idx = idx % args.rooms;
        let identity = DeviceIdentity::generate()
            .context("failed to generate benchmark DeviceIdentity")?;
        let room_id_obj = room_identities
            .get(room_idx)
            .context("room index out of bounds")?;
        let cert = room_id_obj
            .sign_device_cert(identity.device_pk, now_ms)
            .context("failed to sign benchmark DeviceCert")?;
        let slot_in_room = device_pks_by_room
            .get(room_idx)
            .map(Vec::len)
            .unwrap_or(0);
        if let Some(vec) = device_pks_by_room.get_mut(room_idx) {
            vec.push(identity.device_pk);
        }
        raw_devices.push((idx, room_idx, slot_in_room, identity, cert));
    }

    let mut finalized_rooms = Vec::with_capacity(args.rooms);
    for (r_idx, shared) in room_shared_list.into_iter().enumerate() {
        let pks = device_pks_by_room
            .get(r_idx)
            .cloned()
            .unwrap_or_default();
        finalized_rooms.push(Arc::new(RoomShared {
            room_id: shared.room_id,
            group_key: shared.group_key.clone(),
            devices: pks,
            active_index: AtomicU64::new(0),
            playback_epoch: AtomicU64::new(0),
        }));
    }

    let sample_manifest = build_sample_manifest_bytes(1)?;
    let metrics = Arc::new(BenchMetrics::new());
    let handshake_sem = Arc::new(Semaphore::new(HANDSHAKE_CONCURRENCY));
    let (start_tx, start_rx) = watch::channel(false);
    let start_tx = Arc::new(start_tx);
    let ready_counter = Arc::new(AtomicU64::new(0));
    let (stop_tx, stop_rx) = watch::channel(false);

    let bench_ctx = Arc::new(BenchContext {
        ws_url: endpoints.ws_url.clone(),
        handshake_sem,
        start_tx: Arc::clone(&start_tx),
        start_rx,
        ready_counter,
        total_devices: args.connections,
        stop_rx,
        metrics: Arc::clone(&metrics),
        sample_manifest,
    });

    let ramp_start = Instant::now();
    let mut device_tasks = Vec::with_capacity(args.connections);
    for (idx, room_idx, slot_in_room, identity, cert) in raw_devices {
        let room = Arc::clone(
            finalized_rooms
                .get(room_idx)
                .context("finalized room index out of bounds")?,
        );
        let dev = VirtualDevice {
            index: idx,
            room_idx,
            slot_in_room,
            identity,
            cert,
            room,
        };
        let handle = tokio::spawn(run_virtual_device(dev, Arc::clone(&bench_ctx)));
        device_tasks.push(handle);
    }

    // Wait up to 30s for all devices to complete auth
    let auth_deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let ok = metrics.auth_ok.load(Ordering::Relaxed);
        let fail = metrics.auth_fail.load(Ordering::Relaxed);
        if ok.saturating_add(fail) >= args.connections as u64 {
            break;
        }
        if Instant::now() >= auth_deadline {
            break;
        }
        sleep(Duration::from_millis(50)).await;
    }
    // Always release ready tasks even if some connections failed auth.
    let _ = start_tx.send(true);
    let ramp_secs = ramp_start.elapsed().as_secs_f64();

    // Begin steady-state measurement window
    metrics.start_measuring();
    proc_sampler.begin_steady_window();
    let steady_start = Instant::now();
    sleep(Duration::from_secs(args.duration_secs)).await;
    let steady_secs = steady_start.elapsed().as_secs_f64();
    metrics.stop_measuring();

    let proc_report = proc_sampler.finish().await;
    let _ = stop_tx.send(true);

    for task in device_tasks {
        let _ = task.await;
    }

    let target_mode = relay_guard.mode_label.clone();
    relay_guard.shutdown().await;

    // Aggregate latency & throughput numbers
    let mut auth_latencies = metrics.auth_latencies_us.lock().await.clone();
    auth_latencies.sort_unstable();
    let mut rtts = metrics.ping_rtts_us.lock().await.clone();
    rtts.sort_unstable();

    let auth_ok = metrics.auth_ok.load(Ordering::Relaxed);
    let auth_fail = metrics.auth_fail.load(Ordering::Relaxed);
    let ingress_bytes = metrics.relay_ingress_bytes.load(Ordering::Relaxed);
    let egress_bytes = metrics.relay_egress_bytes.load(Ordering::Relaxed);
    let total_wire_bytes = ingress_bytes.saturating_add(egress_bytes);

    let ingress_mbps = (ingress_bytes as f64 * 8.0) / (steady_secs * 1_000_000.0);
    let egress_mbps = (egress_bytes as f64 * 8.0) / (steady_secs * 1_000_000.0);
    let total_wire_mbps = ingress_mbps + egress_mbps;

    let active_conns = auth_ok.max(1) as f64;
    let active_rooms = args.rooms.max(1) as f64;
    let egress_kbps_per_conn = (egress_mbps * 1000.0) / active_conns;
    let egress_kbps_per_room = (egress_mbps * 1000.0) / active_rooms;

    let peak_dir_mbps = ingress_mbps.max(egress_mbps);
    let duplex_headroom_x = if peak_dir_mbps > 0.0 {
        SERVER_LINK_MBPS / peak_dir_mbps
    } else {
        0.0
    };
    let aggregate_headroom_x = if total_wire_mbps > 0.0 {
        SERVER_LINK_MBPS / total_wire_mbps
    } else {
        0.0
    };

    let safe_bw_mbps = SERVER_LINK_MBPS * SAFE_UTILIZATION_RATIO;
    let est_max_conns_duplex_100 = (active_conns * duplex_headroom_x).floor() as u64;
    let est_max_conns_duplex_80 = (active_conns * (safe_bw_mbps / peak_dir_mbps.max(1e-9))).floor() as u64;
    let est_max_conns_agg_80 = (active_conns * (safe_bw_mbps / total_wire_mbps.max(1e-9))).floor() as u64;

    let rss_per_conn_kib = proc_report
        .steady_rss_mib
        .map(|mib| (mib * 1024.0) / active_conns);

    println!();
    println!("============================================================");
    println!("          NOCTUNE RELAY BENCHMARK REPORT (v2)");
    println!("============================================================");
    println!("Target:                 {target_mode}");
    println!("WebSocket URL:          {}", endpoints.ws_url);
    println!(
        "Topology:               {} connections across {} rooms ({:.1} devs/room)",
        args.connections,
        args.rooms,
        args.connections as f64 / active_rooms
    );
    println!("Steady-state duration:  {steady_secs:.2} s (ramp-up: {ramp_secs:.2} s)");
    println!("------------------------------------------------------------");
    println!("CONNECTIONS & AUTH");
    println!("  Authenticated OK:     {auth_ok} / {}", args.connections);
    println!("  Auth Failures:        {auth_fail}");
    println!("  WS Runtime Errors:    {}", metrics.ws_errors.load(Ordering::Relaxed));
    println!(
        "  Auth Latency:         p50={:.2} ms | p95={:.2} ms | p99={:.2} ms",
        percentile_ms(&auth_latencies, 50.0),
        percentile_ms(&auth_latencies, 95.0),
        percentile_ms(&auth_latencies, 99.0),
    );
    println!("------------------------------------------------------------");
    println!("PROCESS RESOURCES (/proc/{})", proc_report.pid.map_or_else(|| "N/A".to_string(), |p| p.to_string()));
    println!(
        "  RSS Baseline:         {}",
        format_opt_f64(proc_report.baseline_rss_mib, "MiB")
    );
    println!(
        "  RSS Steady Avg:       {} ({} samples)",
        format_opt_f64(proc_report.steady_rss_mib, "MiB"),
        proc_report.sample_count
    );
    println!(
        "  RSS Peak:             {}",
        format_opt_f64(proc_report.peak_rss_mib, "MiB")
    );
    println!(
        "  RSS per Connection:   {}",
        format_opt_f64(rss_per_conn_kib, "KiB/conn")
    );
    println!(
        "  CPU Avg (1-core / {}c): {} / {}",
        proc_report.logical_cores,
        format_opt_f64(proc_report.avg_single_core_cpu_pct, "%"),
        format_opt_f64(proc_report.avg_host_cpu_pct, "% host"),
    );
    println!(
        "  CPU Peak (1-core / {}c): {} / {}",
        proc_report.logical_cores,
        format_opt_f64(proc_report.peak_single_core_cpu_pct, "%"),
        format_opt_f64(proc_report.peak_host_cpu_pct, "% host"),
    );
    println!("------------------------------------------------------------");
    println!("WIRE THROUGHPUT & WORKLOAD");
    println!(
        "  Relay Ingress (in):   {ingress_mbps:.3} Mbps ({ingress_bytes} bytes)"
    );
    println!(
        "  Relay Egress (out):   {egress_mbps:.3} Mbps ({egress_bytes} bytes)"
    );
    println!(
        "  Aggregate Wire:       {total_wire_mbps:.3} Mbps ({total_wire_bytes} bytes)"
    );
    println!(
        "  Per-Conn / Per-Room:  {egress_kbps_per_conn:.2} Kbps/conn | {egress_kbps_per_room:.2} Kbps/room (egress)"
    );
    println!(
        "  StateRealtime:        tx={} | rx={}",
        metrics.state_realtime_sent.load(Ordering::Relaxed),
        metrics.state_realtime_recv.load(Ordering::Relaxed)
    );
    println!(
        "  CommandCritical:      tx={} | rx={}",
        metrics.command_critical_sent.load(Ordering::Relaxed),
        metrics.command_critical_recv.load(Ordering::Relaxed)
    );
    println!(
        "  BulkTransfer:         tx={} | rx={}",
        metrics.bulk_sent.load(Ordering::Relaxed),
        metrics.bulk_recv.load(Ordering::Relaxed)
    );
    println!(
        "  2PC Transfers:        begun={} | committed={} | aborted={}",
        metrics.transfers_begun.load(Ordering::Relaxed),
        metrics.transfers_committed.load(Ordering::Relaxed),
        metrics.transfers_aborted.load(Ordering::Relaxed)
    );
    println!(
        "  Ping / Pong:          tx={} | rx={}",
        metrics.pings_sent.load(Ordering::Relaxed),
        metrics.pongs_recv.load(Ordering::Relaxed)
    );
    println!("------------------------------------------------------------");
    println!("MESSAGE RTT (Ping -> Pong)");
    println!(
        "  RTT Samples:          {}",
        rtts.len()
    );
    println!(
        "  RTT p50 / p95 / p99:  {:.2} ms / {:.2} ms / {:.2} ms (max: {:.2} ms)",
        percentile_ms(&rtts, 50.0),
        percentile_ms(&rtts, 95.0),
        percentile_ms(&rtts, 99.0),
        percentile_ms(&rtts, 100.0),
    );
    println!("------------------------------------------------------------");
    println!("200 MBPS SERVER HEADROOM ANALYSIS");
    println!("  Server NIC Budget:    {SERVER_LINK_MBPS:.1} Mbps (80% safe target = {safe_bw_mbps:.1} Mbps)");
    println!("  Full-Duplex Headroom: {duplex_headroom_x:.2}x (peak dir {peak_dir_mbps:.3} / {SERVER_LINK_MBPS:.1} Mbps)");
    println!("  Shared-Agg Headroom:  {aggregate_headroom_x:.2}x (in+out {total_wire_mbps:.3} / {SERVER_LINK_MBPS:.1} Mbps)");
    println!(
        "  Est. Max Connections: ~{est_max_conns_duplex_80} conns @ 80% duplex (~{est_max_conns_duplex_100} @ 100% duplex, ~{est_max_conns_agg_80} @ 80% shared)"
    );
    if let Some(kib_per_conn) = rss_per_conn_kib {
        let est_rss_mib = (est_max_conns_duplex_80 as f64 * kib_per_conn) / 1024.0;
        println!(
            "  Projected RSS @ 80%:  ~{est_rss_mib:.1} MiB at {est_max_conns_duplex_80} connections"
        );
    }
    println!("============================================================");

    if auth_ok == 0 {
        bail!("benchmark failed: 0 connections authenticated");
    }
    Ok(())
}
