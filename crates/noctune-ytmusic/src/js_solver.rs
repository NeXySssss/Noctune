use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, oneshot};
use url::Url;

use crate::error::{Result, YtMusicError};

const YT_SOLVER_LIB_JS: &str = include_str!("../assets/yt.solver.lib.min.js");
const YT_SOLVER_CORE_JS: &str = include_str!("../assets/yt.solver.core.min.js");

const SOLVER_BOOTSTRAP_JS: &str = r#"
function require(name) {
  const result = (lib && lib.lib ? lib.lib : lib)[name];
  if (!result) {
    throw new Error("Missing library: " + name);
  }
  return result;
}
if (typeof structuredClone !== "function") {
  globalThis.structuredClone = function(x) {
    return JSON.parse(JSON.stringify(x));
  };
}
"#;

const SOLVER_HELPERS_JS: &str = r#"
globalThis.__noctune_solvers = null;

globalThis.__noctune_preprocess = function(playerJs) {
  const res = jsc.default({
    type: "player",
    player: playerJs,
    requests: [],
    output_preprocessed: true,
  });
  if (!res || res.type !== "result" || !res.preprocessed_player) {
    throw new Error((res && res.error) ? String(res.error) : "preprocessPlayer failed");
  }
  const prepared = String(res.preprocessed_player);
  const solvers = { n: null, sig: null };
  Function("_result", prepared)(solvers);
  if (!solvers.sig && !solvers.n) {
    throw new Error("preprocessed player produced neither sig nor n solver");
  }
  globalThis.__noctune_solvers = solvers;
  return prepared;
};

globalThis.__noctune_load_prepared = function(preparedCode) {
  const solvers = { n: null, sig: null };
  Function("_result", String(preparedCode))(solvers);
  if (!solvers.sig && !solvers.n) {
    throw new Error("cached prepared player produced neither sig nor n solver");
  }
  globalThis.__noctune_solvers = solvers;
  return true;
};

globalThis.__noctune_solve = function(reqJson) {
  const s = globalThis.__noctune_solvers;
  if (!s) {
    throw new Error("YT JS solver not initialized");
  }
  const req = JSON.parse(reqJson);
  const sigOut = {};
  if (Array.isArray(req.sig) && req.sig.length > 0) {
    if (typeof s.sig !== "function") {
      throw new Error("missing sig solver function");
    }
    for (const c of req.sig) {
      const out = s.sig(c);
      if (typeof out !== "string" || out.length === 0) {
        throw new Error("sig solver returned invalid output");
      }
      sigOut[c] = out;
    }
  }
  const nOut = {};
  if (Array.isArray(req.n) && req.n.length > 0) {
    if (typeof s.n !== "function") {
      throw new Error("missing n solver function");
    }
    for (const c of req.n) {
      const out = s.n(c);
      if (typeof out !== "string" || out.length === 0) {
        throw new Error("n solver returned invalid output");
      }
      nOut[c] = out;
    }
  }
  return JSON.stringify({ sig: sigOut, n: nOut });
};
"#;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SolvedChallenges {
    pub sig: HashMap<String, String>,
    pub n: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskCachedTvPlayer {
    pub player_url: String,
    pub sts: u32,
    pub preprocessed_player: String,
    pub saved_at_unix: i64,
}

enum SolverCmd {
    Preprocess {
        player_js: String,
        reply: oneshot::Sender<Result<String>>,
    },
    LoadPrepared {
        prepared_js: String,
        reply: oneshot::Sender<Result<()>>,
    },
    Solve {
        sig: Vec<String>,
        n: Vec<String>,
        reply: oneshot::Sender<Result<SolvedChallenges>>,
    },
}

struct QueuedCmd {
    cmd: SolverCmd,
    deadline: Instant,
    cancel: Arc<AtomicBool>,
}

impl SolverCmd {
    fn is_reply_closed(&self) -> bool {
        match self {
            Self::Preprocess { reply, .. } => reply.is_closed(),
            Self::LoadPrepared { reply, .. } => reply.is_closed(),
            Self::Solve { reply, .. } => reply.is_closed(),
        }
    }

    fn send_err(self, msg: String) {
        let err = YtMusicError::StreamExtractionFailed(msg);
        match self {
            Self::Preprocess { reply, .. } => {
                let _ = reply.send(Err(err));
            }
            Self::LoadPrepared { reply, .. } => {
                let _ = reply.send(Err(err));
            }
            Self::Solve { reply, .. } => {
                let _ = reply.send(Err(err));
            }
        }
    }
}

#[derive(Clone)]
struct SolverWorker {
    tx: std::sync::mpsc::Sender<QueuedCmd>,
    dead: Arc<AtomicBool>,
}

/// Embedded in-process QuickJS-NG solver for YouTube's `signatureCipher` (`sig`) and
/// `n`-parameter challenges. Runs on a single lazily-started dedicated thread with an
/// 8 MiB+ stack so AST preprocessing never overflows or blocks Tokio workers, and solves
/// per-track challenges in ~1-2 ms with zero Python, `yt-dlp`, or `deno` dependencies.
#[derive(Clone)]
pub struct YtJsSolver {
    worker: Arc<Mutex<Option<SolverWorker>>>,
}

impl std::fmt::Debug for YtJsSolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let started = match self.worker.try_lock() {
            Ok(g) => g.as_ref().is_some_and(|w| !w.dead.load(Ordering::Acquire)),
            Err(_) => true,
        };
        f.debug_struct("YtJsSolver")
            .field("started", &started)
            .finish()
    }
}

impl Default for YtJsSolver {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn trim_process_heap() {
    unsafe extern "C" {
        fn malloc_trim(pad: usize) -> std::ffi::c_int;
    }
    // SAFETY: `malloc_trim(0)` is thread-safe in glibc and releases free top-of-heap
    // arenas back to the kernel without touching live allocations.
    unsafe {
        let _ = malloc_trim(0);
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn trim_process_heap() {}

/// Detect low-memory embedded devices (e.g. 32-bit ARM speakers with <= 512 MiB RAM)
/// so the QuickJS worker uses conservative stack and heap ceilings instead of desktop 192 MiB.
fn is_constrained_ram_device() -> bool {
    #[cfg(target_os = "linux")]
    let linux_low_ram = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|meminfo| {
            meminfo.lines().find_map(|line| {
                let rest = line.strip_prefix("MemTotal:")?;
                let kb = rest.split_whitespace().next()?.parse::<u64>().ok()?;
                Some(kb > 0 && kb <= 512 * 1024)
            })
        })
        .unwrap_or(false);
    #[cfg(not(target_os = "linux"))]
    let linux_low_ram = false;
    cfg!(target_pointer_width = "32") || linux_low_ram
}

const CONSTRAINED_THREAD_STACK_BYTES: usize = 4 * 1024 * 1024;
const CONSTRAINED_HEAP_LIMIT_BYTES: usize = 32 * 1024 * 1024;
// `meriyah` AST preprocessing of ~2 MiB `tv-player-ias.js` transiently peaks above
// 32 MiB; temporarily lift the ceiling during `Preprocess` only, then restore
// `CONSTRAINED_HEAP_LIMIT_BYTES` after `rt.run_gc()` + `malloc_trim(0)`.
const CONSTRAINED_PREPROCESS_HEAP_LIMIT_BYTES: usize = 64 * 1024 * 1024;
const CONSTRAINED_JS_STACK_LIMIT_BYTES: usize = 2 * 1024 * 1024;

const DESKTOP_THREAD_STACK_BYTES: usize = 16 * 1024 * 1024;
const DESKTOP_HEAP_LIMIT_BYTES: usize = 192 * 1024 * 1024;
const DESKTOP_JS_STACK_LIMIT_BYTES: usize = 12 * 1024 * 1024;

const WORKER_BOOT_TIMEOUT: Duration = Duration::from_secs(10);
const PREPROCESS_TIMEOUT: Duration = Duration::from_secs(20);
const LOAD_PREPARED_TIMEOUT: Duration = Duration::from_secs(10);
const SOLVE_TIMEOUT: Duration = Duration::from_secs(10);

fn quickjs_memory_limits() -> (usize, usize, usize, usize) {
    if cfg!(feature = "lite") || is_constrained_ram_device() {
        // (worker_thread_stack, steady_js_heap_limit, preprocess_js_heap_limit, js_stack_limit)
        (
            CONSTRAINED_THREAD_STACK_BYTES,
            CONSTRAINED_HEAP_LIMIT_BYTES,
            CONSTRAINED_PREPROCESS_HEAP_LIMIT_BYTES,
            CONSTRAINED_JS_STACK_LIMIT_BYTES,
        )
    } else {
        (
            DESKTOP_THREAD_STACK_BYTES,
            DESKTOP_HEAP_LIMIT_BYTES,
            DESKTOP_HEAP_LIMIT_BYTES,
            DESKTOP_JS_STACK_LIMIT_BYTES,
        )
    }
}

struct CancelOnDrop {
    cancel: Arc<AtomicBool>,
    completed: bool,
}

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        if !self.completed {
            self.cancel.store(true, Ordering::Release);
        }
    }
}

impl YtJsSolver {
    pub fn new() -> Self {
        Self {
            worker: Arc::new(Mutex::new(None)),
        }
    }

    async fn get_worker(&self) -> Result<SolverWorker> {
        let mut guard = self.worker.lock().await;
        if let Some(existing) = guard.as_ref() {
            if !existing.dead.load(Ordering::Acquire) {
                return Ok(existing.clone());
            }
            *guard = None;
        }

        let (thread_stack, heap_limit, preprocess_heap_limit, js_stack_limit) =
            tokio::task::spawn_blocking(quickjs_memory_limits)
                .await
                .unwrap_or((
                    CONSTRAINED_THREAD_STACK_BYTES,
                    CONSTRAINED_HEAP_LIMIT_BYTES,
                    CONSTRAINED_PREPROCESS_HEAP_LIMIT_BYTES,
                    CONSTRAINED_JS_STACK_LIMIT_BYTES,
                ));

        let (tx, rx) = std::sync::mpsc::channel::<QueuedCmd>();
        let (boot_tx, boot_rx) = oneshot::channel::<std::result::Result<(), String>>();
        let dead = Arc::new(AtomicBool::new(false));
        let abort_boot = Arc::new(AtomicBool::new(false));
        let dead_worker = Arc::clone(&dead);
        let abort_boot_worker = Arc::clone(&abort_boot);

        let spawn_res = std::thread::Builder::new()
            .name("noctune-yt-qjs".into())
            .stack_size(thread_stack)
            .spawn(move || {
                run_quickjs_worker(
                    rx,
                    boot_tx,
                    abort_boot_worker,
                    dead_worker,
                    heap_limit,
                    preprocess_heap_limit,
                    js_stack_limit,
                )
            });
        if let Err(e) = spawn_res {
            return Err(YtMusicError::StreamExtractionFailed(format!(
                "failed to spawn QuickJS worker thread: {e}"
            )));
        }

        match tokio::time::timeout(WORKER_BOOT_TIMEOUT, boot_rx).await {
            Ok(Ok(Ok(()))) => {
                let worker = SolverWorker { tx, dead };
                *guard = Some(worker.clone());
                Ok(worker)
            }
            Ok(Ok(Err(e))) => Err(YtMusicError::StreamExtractionFailed(e)),
            Ok(Err(_)) => Err(YtMusicError::StreamExtractionFailed(
                "QuickJS worker exited during boot".to_string(),
            )),
            Err(_) => {
                // Signal the slow/stuck boot eval to interrupt and exit; do not cache failure.
                abort_boot.store(true, Ordering::Release);
                dead.store(true, Ordering::Release);
                drop(tx);
                Err(YtMusicError::StreamExtractionFailed(
                    "QuickJS worker boot timed out".to_string(),
                ))
            }
        }
    }

    async fn run_cmd<T>(
        &self,
        timeout: Duration,
        timeout_label: &str,
        make_cmd: impl FnOnce(oneshot::Sender<Result<T>>) -> SolverCmd,
    ) -> Result<T> {
        let worker = self.get_worker().await?;
        let (reply_tx, reply_rx) = oneshot::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut cancel_guard = CancelOnDrop {
            cancel: Arc::clone(&cancel),
            completed: false,
        };
        let deadline = Instant::now().checked_add(timeout).unwrap_or_else(Instant::now);

        if worker
            .tx
            .send(QueuedCmd {
                cmd: make_cmd(reply_tx),
                deadline,
                cancel,
            })
            .is_err()
        {
            cancel_guard.completed = true;
            worker.dead.store(true, Ordering::Release);
            return Err(YtMusicError::StreamExtractionFailed(
                "QuickJS worker channel closed".into(),
            ));
        }

        match tokio::time::timeout(timeout, reply_rx).await {
            Ok(Ok(res)) => {
                cancel_guard.completed = true;
                res
            }
            Ok(Err(_)) => {
                cancel_guard.completed = true;
                worker.dead.store(true, Ordering::Release);
                Err(YtMusicError::StreamExtractionFailed(
                    "QuickJS worker dropped reply".into(),
                ))
            }
            Err(_) => {
                // `cancel_guard` signals the interrupt handler on drop; marking `dead`
                // ensures a fresh worker is spawned next even if native code ignores interrupts.
                worker.dead.store(true, Ordering::Release);
                Err(YtMusicError::StreamExtractionFailed(
                    timeout_label.to_string(),
                ))
            }
        }
    }

    pub async fn preprocess(&self, player_js: String) -> Result<String> {
        self.run_cmd(
            PREPROCESS_TIMEOUT,
            "QuickJS preprocess timed out",
            |reply| SolverCmd::Preprocess { player_js, reply },
        )
        .await
    }

    pub async fn load_prepared(&self, prepared_js: String) -> Result<()> {
        self.run_cmd(
            LOAD_PREPARED_TIMEOUT,
            "QuickJS load_prepared timed out",
            |reply| SolverCmd::LoadPrepared { prepared_js, reply },
        )
        .await
    }

    pub async fn solve(&self, sig: Vec<String>, n: Vec<String>) -> Result<SolvedChallenges> {
        if sig.is_empty() && n.is_empty() {
            return Ok(SolvedChallenges::default());
        }
        self.run_cmd(SOLVE_TIMEOUT, "QuickJS solve timed out", |reply| {
            SolverCmd::Solve { sig, n, reply }
        })
        .await
    }
}

fn format_qjs_error(ctx: &rquickjs::Ctx<'_>, err: rquickjs::Error) -> String {
    if matches!(err, rquickjs::Error::Exception) {
        let exc = ctx.catch();
        if let Some(obj) = exc.as_object() {
            let msg: String = obj.get("message").unwrap_or_default();
            let stack: String = obj.get("stack").unwrap_or_default();
            if !msg.is_empty() {
                let tail: String = stack.chars().take(240).collect();
                return if tail.is_empty() {
                    msg
                } else {
                    format!("{msg} ({tail})")
                };
            }
        }
        if let Ok(s) = exc.get::<String>() {
            return s;
        }
    }
    err.to_string()
}

struct WorkerExitGuard {
    dead: Arc<AtomicBool>,
}

impl Drop for WorkerExitGuard {
    fn drop(&mut self) {
        self.dead.store(true, Ordering::Release);
    }
}

struct InterruptGuard<'a> {
    rt: &'a rquickjs::Runtime,
}

impl Drop for InterruptGuard<'_> {
    fn drop(&mut self) {
        self.rt.set_interrupt_handler(None);
    }
}

struct MemoryLimitGuard<'a> {
    rt: &'a rquickjs::Runtime,
    restore_limit: usize,
}

impl Drop for MemoryLimitGuard<'_> {
    fn drop(&mut self) {
        self.rt.set_memory_limit(self.restore_limit);
    }
}

fn run_quickjs_worker(
    rx: std::sync::mpsc::Receiver<QueuedCmd>,
    boot_tx: oneshot::Sender<std::result::Result<(), String>>,
    abort_boot: Arc<AtomicBool>,
    dead: Arc<AtomicBool>,
    heap_limit: usize,
    preprocess_heap_limit: usize,
    js_stack_limit: usize,
) {
    use rquickjs::{Context, Function, Runtime};

    let _exit_guard = WorkerExitGuard { dead };

    let rt = match Runtime::new() {
        Ok(r) => r,
        Err(e) => {
            let _ = boot_tx.send(Err(format!("QuickJS Runtime::new failed: {e}")));
            return;
        }
    };
    rt.set_memory_limit(heap_limit);
    rt.set_max_stack_size(js_stack_limit);

    let ctx = match Context::full(&rt) {
        Ok(c) => c,
        Err(e) => {
            let _ = boot_tx.send(Err(format!("QuickJS Context::full failed: {e}")));
            return;
        }
    };

    let boot_res: std::result::Result<(), String> = {
        let abort_boot_irq = Arc::clone(&abort_boot);
        rt.set_interrupt_handler(Some(Box::new(move || {
            abort_boot_irq.load(Ordering::Relaxed)
        })));
        let _boot_irq = InterruptGuard { rt: &rt };
        ctx.with(|ctx| {
            ctx.eval::<(), _>(YT_SOLVER_LIB_JS)
                .map_err(|e| format!("lib.min.js eval failed: {}", format_qjs_error(&ctx, e)))?;
            ctx.eval::<(), _>(SOLVER_BOOTSTRAP_JS)
                .map_err(|e| format!("bootstrap eval failed: {}", format_qjs_error(&ctx, e)))?;
            ctx.eval::<(), _>(YT_SOLVER_CORE_JS)
                .map_err(|e| format!("core.min.js eval failed: {}", format_qjs_error(&ctx, e)))?;
            ctx.eval::<(), _>(SOLVER_HELPERS_JS)
                .map_err(|e| format!("helpers eval failed: {}", format_qjs_error(&ctx, e)))?;
            Ok(())
        })
    };

    if abort_boot.load(Ordering::Acquire) {
        let _ = boot_tx.send(Err("QuickJS worker boot aborted".to_string()));
        return;
    }

    match boot_res {
        Ok(()) => {
            if boot_tx.send(Ok(())).is_err() {
                return;
            }
        }
        Err(e) => {
            let _ = boot_tx.send(Err(e));
            return;
        }
    }

    while let Ok(queued) = rx.recv() {
        let QueuedCmd {
            cmd,
            deadline,
            cancel,
        } = queued;

        if cancel.load(Ordering::Acquire) || cmd.is_reply_closed() {
            cmd.send_err("QuickJS command cancelled".into());
            continue;
        }
        if Instant::now() >= deadline {
            cmd.send_err("QuickJS command timed out before execution".into());
            continue;
        }

        let cancel_irq = Arc::clone(&cancel);
        rt.set_interrupt_handler(Some(Box::new(move || {
            cancel_irq.load(Ordering::Relaxed) || Instant::now() >= deadline
        })));
        let irq_guard = InterruptGuard { rt: &rt };

        match cmd {
            SolverCmd::Preprocess { player_js, reply } => {
                let effective_limit = preprocess_heap_limit.max(heap_limit);
                let mem_guard = (effective_limit > heap_limit).then(|| {
                    rt.set_memory_limit(effective_limit);
                    MemoryLimitGuard {
                        rt: &rt,
                        restore_limit: heap_limit,
                    }
                });
                let res: Result<String> = ctx.with(|ctx| {
                    let func: Function<'_> = ctx
                        .globals()
                        .get("__noctune_preprocess")
                        .map_err(|e| YtMusicError::StreamExtractionFailed(format_qjs_error(&ctx, e)))?;
                    func.call::<_, String>((player_js,)).map_err(|e| {
                        let msg = format_qjs_error(&ctx, e);
                        if msg.to_ascii_lowercase().contains("out of memory") {
                            YtMusicError::StreamExtractionFailed(format!(
                                "{msg} (heap limit {} MiB; try cached prepared player)",
                                effective_limit / (1024 * 1024)
                            ))
                        } else {
                            YtMusicError::StreamExtractionFailed(msg)
                        }
                    })
                });
                rt.run_gc();
                drop(mem_guard);
                trim_process_heap();
                let _ = reply.send(res);
            }
            SolverCmd::LoadPrepared { prepared_js, reply } => {
                let res: Result<()> = ctx.with(|ctx| {
                    let func: Function<'_> = ctx
                        .globals()
                        .get("__noctune_load_prepared")
                        .map_err(|e| YtMusicError::StreamExtractionFailed(format_qjs_error(&ctx, e)))?;
                    let _: bool = func
                        .call((prepared_js,))
                        .map_err(|e| YtMusicError::StreamExtractionFailed(format_qjs_error(&ctx, e)))?;
                    Ok(())
                });
                rt.run_gc();
                trim_process_heap();
                let _ = reply.send(res);
            }
            SolverCmd::Solve { sig, n, reply } => {
                let req_json = match serde_json::to_string(&serde_json::json!({
                    "sig": sig,
                    "n": n,
                })) {
                    Ok(j) => j,
                    Err(e) => {
                        let _ = reply.send(Err(YtMusicError::StreamExtractionFailed(e.to_string())));
                        continue;
                    }
                };
                let res: Result<SolvedChallenges> = ctx.with(|ctx| {
                    let func: Function<'_> = ctx
                        .globals()
                        .get("__noctune_solve")
                        .map_err(|e| YtMusicError::StreamExtractionFailed(format_qjs_error(&ctx, e)))?;
                    let out_json: String = func
                        .call((req_json,))
                        .map_err(|e| YtMusicError::StreamExtractionFailed(format_qjs_error(&ctx, e)))?;
                    serde_json::from_str::<SolvedChallenges>(&out_json)
                        .map_err(|e| YtMusicError::StreamExtractionFailed(format!("invalid solver JSON: {e}")))
                });
                if res.is_err() {
                    rt.run_gc();
                    trim_process_heap();
                }
                let _ = reply.send(res);
            }
        }

        drop(irq_guard);
    }
}

pub fn tv_player_cache_path() -> PathBuf {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        if let Some(dir) = dirs::cache_dir() {
            return dir.join("noctune").join("yt_tv_player_cache.json");
        }
    }
    std::env::temp_dir().join("noctune_yt_tv_player_cache.json")
}

pub fn load_disk_cached_tv_player(max_age_secs: i64) -> Option<DiskCachedTvPlayer> {
    let path = tv_player_cache_path();
    let raw = std::fs::read_to_string(path).ok()?;
    let parsed: DiskCachedTvPlayer = serde_json::from_str(&raw).ok()?;
    let now = chrono::Utc::now().timestamp();
    if parsed.sts == 0
        || parsed.player_url.trim().is_empty()
        || parsed.preprocessed_player.trim().is_empty()
        || now.saturating_sub(parsed.saved_at_unix) > max_age_secs
    {
        return None;
    }
    Some(parsed)
}

pub fn save_disk_cached_tv_player(entry: &DiskCachedTvPlayer) {
    let path = tv_player_cache_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_vec(entry) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, &json).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

/// Extract `jsUrl` from `https://www.youtube.com/tv` HTML (e.g. `/s/player/e03ac44d/tv-player-ias.vflset/tv-player-ias.js`).
pub fn extract_tv_js_url(html: &str) -> Option<String> {
    let needle = "\"jsUrl\":\"";
    let start = html.find(needle)? + needle.len();
    let rest = &html[start..];
    let end = rest.find('"')?;
    let raw = &rest[..end];
    let unescaped = raw.replace("\\/", "/");
    if unescaped.starts_with("http://") || unescaped.starts_with("https://") {
        Some(unescaped)
    } else if unescaped.starts_with('/') {
        Some(format!("https://www.youtube.com{unescaped}"))
    } else {
        None
    }
}

fn is_js_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

/// Extract numeric `signatureTimestamp` (STS) from `tv-player-ias.js` / `base.js`.
pub fn extract_sts_from_js(js: &str) -> Option<u32> {
    for needle in ["signatureTimestamp:", "\"signatureTimestamp\":", "STS:"] {
        let mut search = js;
        while let Some(pos) = search.find(needle) {
            if !needle.starts_with('"')
                && search.as_bytes()[..pos]
                    .last()
                    .copied()
                    .is_some_and(is_js_ident_char)
            {
                search = &search[pos + needle.len()..];
                continue;
            }
            let after = search[pos + needle.len()..].trim_start();
            let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
            if digits.len() >= 4
                && let Ok(val) = digits.parse::<u32>()
                && val > 0
            {
                return Some(val);
            }
            search = &search[pos + needle.len()..];
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCipher {
    pub url: String,
    pub sp: String,
    pub s: String,
}

/// Parse YouTube's form-encoded `signatureCipher` / `cipher` string (`url=...&sp=sig&s=...`).
pub fn parse_signature_cipher(raw: &str) -> Option<ParsedCipher> {
    let mut base_url = None;
    let mut sp = String::from("signature");
    let mut s = None;
    for (k, v) in url::form_urlencoded::parse(raw.as_bytes()) {
        match k.as_ref() {
            "url" => base_url = Some(v.into_owned()),
            "sp" => {
                if !v.is_empty() {
                    sp = v.into_owned();
                }
            }
            "s" => s = Some(v.into_owned()),
            _ => {}
        }
    }
    Some(ParsedCipher {
        url: base_url?,
        sp,
        s: s?,
    })
}

pub fn extract_n_param(url_str: &str) -> Option<String> {
    let parsed = Url::parse(url_str).ok()?;
    parsed
        .query_pairs()
        .find(|(k, _)| k == "n")
        .map(|(_, v)| v.into_owned())
        .filter(|v| !v.is_empty())
}

/// Apply deciphered `sig` (under query key `sp`) and/or deciphered `n` parameter to a googlevideo URL.
pub fn apply_deciphered_url(
    url_str: &str,
    sig_pair: Option<(&str, &str)>,
    new_n: Option<&str>,
) -> Option<String> {
    let mut parsed = Url::parse(url_str).ok()?;
    let orig_pairs: Vec<(String, String)> = parsed
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    {
        let mut qp = parsed.query_pairs_mut();
        qp.clear();
        let mut wrote_n = false;
        let mut wrote_sig = false;
        for (k, v) in orig_pairs {
            if k == "n"
                && let Some(dec_n) = new_n
            {
                qp.append_pair("n", dec_n);
                wrote_n = true;
                continue;
            }
            if let Some((sp, dec_sig)) = sig_pair
                && k == sp
            {
                qp.append_pair(sp, dec_sig);
                wrote_sig = true;
                continue;
            }
            qp.append_pair(&k, &v);
        }
        if !wrote_sig
            && let Some((sp, dec_sig)) = sig_pair
        {
            qp.append_pair(sp, dec_sig);
        }
        if !wrote_n
            && let Some(dec_n) = new_n
        {
            qp.append_pair("n", dec_n);
        }
    }
    Some(parsed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_tv_js_url_and_sts() {
        let html = r#"{"INNERTUBE_API_KEY":"abc","jsUrl":"\/s\/player\/e03ac44d\/tv-player-ias.vflset\/tv-player-ias.js"}"#;
        assert_eq!(
            extract_tv_js_url(html).as_deref(),
            Some("https://www.youtube.com/s/player/e03ac44d/tv-player-ias.vflset/tv-player-ias.js")
        );
        let js = "var x = {signatureTimestamp:20802, foo:1};";
        assert_eq!(extract_sts_from_js(js), Some(20802));
    }

    #[test]
    fn parses_cipher_and_applies_deciphered_sig_and_n() {
        let raw = "s=abc%2F123&sp=sig&url=https%3A%2F%2Frr1.googlevideo.com%2Fvideoplayback%3Fitag%3D140%26n%3DoldN";
        let c = parse_signature_cipher(raw).expect("cipher");
        assert_eq!(c.sp, "sig");
        assert_eq!(c.s, "abc/123");
        assert_eq!(extract_n_param(&c.url).as_deref(), Some("oldN"));
        let out = apply_deciphered_url(&c.url, Some((&c.sp, "decSig")), Some("newN")).expect("url");
        let parsed = Url::parse(&out).expect("valid url");
        let map: HashMap<String, String> = parsed
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        assert_eq!(map.get("itag").map(String::as_str), Some("140"));
        assert_eq!(map.get("sig").map(String::as_str), Some("decSig"));
        assert_eq!(map.get("n").map(String::as_str), Some("newN"));
    }

    #[tokio::test]
    async fn quickjs_solver_boots_and_runs_prepared_functions() {
        let solver = YtJsSolver::new();
        let fake_prepared = r#"
            _result.sig = function(s) { return s.split("").reverse().join(""); };
            _result.n = function(n) { return "solved_" + n; };
        "#;
        solver
            .load_prepared(fake_prepared.to_string())
            .await
            .expect("load prepared");
        let solved = solver
            .solve(vec!["hello".into()], vec!["n123".into()])
            .await
            .expect("solve");
        assert_eq!(solved.sig.get("hello").map(String::as_str), Some("olleh"));
        assert_eq!(solved.n.get("n123").map(String::as_str), Some("solved_n123"));
    }
}
