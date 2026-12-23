use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;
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
      sigOut[c] = String(s.sig(c));
    }
  }
  const nOut = {};
  if (Array.isArray(req.n) && req.n.length > 0) {
    if (typeof s.n !== "function") {
      throw new Error("missing n solver function");
    }
    for (const c of req.n) {
      nOut[c] = String(s.n(c));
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

/// Embedded in-process QuickJS-NG solver for YouTube's `signatureCipher` (`sig`) and
/// `n`-parameter challenges. Runs on a single lazily-started dedicated thread with an
/// 8 MiB+ stack so AST preprocessing never overflows or blocks Tokio workers, and solves
/// per-track challenges in ~1-2 ms with zero Python, `yt-dlp`, or `deno` dependencies.
#[derive(Clone)]
pub struct YtJsSolver {
    tx: Arc<OnceLock<std::result::Result<std::sync::mpsc::Sender<SolverCmd>, String>>>,
}

impl std::fmt::Debug for YtJsSolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("YtJsSolver")
            .field("started", &self.tx.get().is_some())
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
    if cfg!(target_pointer_width = "32") {
        return true;
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(meminfo) = std::fs::read_to_string("/proc/meminfo") {
            for line in meminfo.lines() {
                if let Some(rest) = line.strip_prefix("MemTotal:") {
                    let kb = rest
                        .split_whitespace()
                        .next()
                        .and_then(|s| s.parse::<u64>().ok())
                        .unwrap_or(0);
                    if kb > 0 && kb <= 512 * 1024 {
                        return true;
                    }
                    break;
                }
            }
        }
    }
    false
}

fn quickjs_memory_limits() -> (usize, usize, usize) {
    if cfg!(feature = "lite") || is_constrained_ram_device() {
        // (worker_thread_stack, js_heap_limit, js_stack_limit)
        (4 * 1024 * 1024, 32 * 1024 * 1024, 2 * 1024 * 1024)
    } else {
        (16 * 1024 * 1024, 192 * 1024 * 1024, 12 * 1024 * 1024)
    }
}

impl YtJsSolver {
    pub fn new() -> Self {
        Self {
            tx: Arc::new(OnceLock::new()),
        }
    }

    fn sender(&self) -> Result<&std::sync::mpsc::Sender<SolverCmd>> {
        let init = self.tx.get_or_init(|| {
            let (tx, rx) = std::sync::mpsc::channel::<SolverCmd>();
            let (boot_tx, boot_rx) = std::sync::mpsc::sync_channel::<std::result::Result<(), String>>(1);
            let (thread_stack, heap_limit, js_stack_limit) = quickjs_memory_limits();
            let spawn_res = std::thread::Builder::new()
                .name("noctune-yt-qjs".into())
                .stack_size(thread_stack)
                .spawn(move || run_quickjs_worker(rx, boot_tx, heap_limit, js_stack_limit));
            if let Err(e) = spawn_res {
                return Err(format!("failed to spawn QuickJS worker thread: {e}"));
            }
            match boot_rx.recv_timeout(Duration::from_secs(10)) {
                Ok(Ok(())) => Ok(tx),
                Ok(Err(e)) => Err(e),
                Err(_) => Err("QuickJS worker boot timed out".to_string()),
            }
        });
        match init {
            Ok(tx) => Ok(tx),
            Err(e) => Err(YtMusicError::StreamExtractionFailed(e.clone())),
        }
    }

    pub async fn preprocess(&self, player_js: String) -> Result<String> {
        let tx = self.sender()?.clone();
        let (reply_tx, reply_rx) = oneshot::channel();
        tx.send(SolverCmd::Preprocess {
            player_js,
            reply: reply_tx,
        })
        .map_err(|_| YtMusicError::StreamExtractionFailed("QuickJS worker channel closed".into()))?;
        tokio::time::timeout(Duration::from_secs(20), reply_rx)
            .await
            .map_err(|_| YtMusicError::StreamExtractionFailed("QuickJS preprocess timed out".into()))?
            .map_err(|_| YtMusicError::StreamExtractionFailed("QuickJS worker dropped reply".into()))?
    }

    pub async fn load_prepared(&self, prepared_js: String) -> Result<()> {
        let tx = self.sender()?.clone();
        let (reply_tx, reply_rx) = oneshot::channel();
        tx.send(SolverCmd::LoadPrepared {
            prepared_js,
            reply: reply_tx,
        })
        .map_err(|_| YtMusicError::StreamExtractionFailed("QuickJS worker channel closed".into()))?;
        tokio::time::timeout(Duration::from_secs(10), reply_rx)
            .await
            .map_err(|_| YtMusicError::StreamExtractionFailed("QuickJS load_prepared timed out".into()))?
            .map_err(|_| YtMusicError::StreamExtractionFailed("QuickJS worker dropped reply".into()))?
    }

    pub async fn solve(&self, sig: Vec<String>, n: Vec<String>) -> Result<SolvedChallenges> {
        if sig.is_empty() && n.is_empty() {
            return Ok(SolvedChallenges::default());
        }
        let tx = self.sender()?.clone();
        let (reply_tx, reply_rx) = oneshot::channel();
        tx.send(SolverCmd::Solve {
            sig,
            n,
            reply: reply_tx,
        })
        .map_err(|_| YtMusicError::StreamExtractionFailed("QuickJS worker channel closed".into()))?;
        tokio::time::timeout(Duration::from_secs(10), reply_rx)
            .await
            .map_err(|_| YtMusicError::StreamExtractionFailed("QuickJS solve timed out".into()))?
            .map_err(|_| YtMusicError::StreamExtractionFailed("QuickJS worker dropped reply".into()))?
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

fn run_quickjs_worker(
    rx: std::sync::mpsc::Receiver<SolverCmd>,
    boot_tx: std::sync::mpsc::SyncSender<std::result::Result<(), String>>,
    heap_limit: usize,
    js_stack_limit: usize,
) {
    use rquickjs::{Context, Function, Runtime};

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

    let boot_res: std::result::Result<(), String> = ctx.with(|ctx| {
        ctx.eval::<(), _>(YT_SOLVER_LIB_JS)
            .map_err(|e| format!("lib.min.js eval failed: {}", format_qjs_error(&ctx, e)))?;
        ctx.eval::<(), _>(SOLVER_BOOTSTRAP_JS)
            .map_err(|e| format!("bootstrap eval failed: {}", format_qjs_error(&ctx, e)))?;
        ctx.eval::<(), _>(YT_SOLVER_CORE_JS)
            .map_err(|e| format!("core.min.js eval failed: {}", format_qjs_error(&ctx, e)))?;
        ctx.eval::<(), _>(SOLVER_HELPERS_JS)
            .map_err(|e| format!("helpers eval failed: {}", format_qjs_error(&ctx, e)))?;
        Ok(())
    });

    match boot_res {
        Ok(()) => {
            let _ = boot_tx.send(Ok(()));
        }
        Err(e) => {
            let _ = boot_tx.send(Err(e));
            return;
        }
    }

    while let Ok(cmd) = rx.recv() {
        match cmd {
            SolverCmd::Preprocess { player_js, reply } => {
                let res: Result<String> = ctx.with(|ctx| {
                    let func: Function<'_> = ctx
                        .globals()
                        .get("__noctune_preprocess")
                        .map_err(|e| YtMusicError::StreamExtractionFailed(format_qjs_error(&ctx, e)))?;
                    func.call::<_, String>((player_js,))
                        .map_err(|e| YtMusicError::StreamExtractionFailed(format_qjs_error(&ctx, e)))
                });
                rt.run_gc();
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
                let _ = reply.send(res);
            }
        }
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

/// Extract numeric `signatureTimestamp` (STS) from `tv-player-ias.js` / `base.js`.
pub fn extract_sts_from_js(js: &str) -> Option<u32> {
    for needle in ["signatureTimestamp:", "\"signatureTimestamp\":", "STS:"] {
        let mut search = js;
        while let Some(pos) = search.find(needle) {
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
