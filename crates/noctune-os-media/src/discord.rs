use crate::MediaPlaybackOrigin;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
#[cfg(unix)]
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const IPC_IO_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_SET_ACTIVITY_FRAMES: usize = 32;
const SET_ACTIVITY_DEADLINE: Duration = Duration::from_secs(3);

/// Official Noctune Discord Application ID ("Noctune - Клиент для Я.Музыки").
pub const DEFAULT_DISCORD_APP_ID: &str = "1583191868290764975";
pub const NOCTUNE_DISCORD_BRAND: &str = "Noctune - Клиент для Яндекс Музыки";
pub const NOCTUNE_GITHUB_URL: &str = "https://github.com/NeXySssss/Noctune";
pub const NOCTUNE_DOWNLOAD_URL: &str = "https://github.com/NeXySssss/Noctune/releases/latest";
pub const NOCTUNE_ICON_URL: &str =
    "https://raw.githubusercontent.com/NeXySssss/Noctune/main/assets/icon.png";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DiscordPresence {
    pub track_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Public HTTPS URL of the cover art (e.g. `https://avatars.yandex.net/.../400x400`).
    pub cover_url: String,
    /// Public track URL (`https://music.yandex.ru/album/<aid>/track/<tid>` or `https://music.youtube.com/watch?v=<vid>`).
    pub track_url: String,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub is_playing: bool,
    pub show_time: bool,
    #[serde(default)]
    pub origin: MediaPlaybackOrigin,
}

enum RpcMsg {
    Update(DiscordPresence),
    SetEnabled(bool),
    Shutdown,
}

struct WorkerControl {
    tx: mpsc::Sender<RpcMsg>,
    skip_clear: Arc<AtomicBool>,
}

struct RpcState {
    enabled: bool,
    worker: Option<WorkerControl>,
    retiring_skip_clear: Option<Arc<AtomicBool>>,
    last_handle: Option<std::thread::JoinHandle<()>>,
    latest: Option<DiscordPresence>,
}

pub struct DiscordRpcClient {
    state: Mutex<RpcState>,
}

impl DiscordRpcClient {
    pub fn start(initial_enabled: bool) -> Self {
        let mut state = RpcState {
            enabled: initial_enabled,
            worker: None,
            retiring_skip_clear: None,
            last_handle: None,
            latest: None,
        };
        if initial_enabled {
            Self::ensure_worker_locked(&mut state);
        }
        Self {
            state: Mutex::new(state),
        }
    }

    /// Spawn the background RPC worker if `enabled` and not already running.
    /// Returns `true` when a new worker was freshly spawned (with `st.latest` already queued once).
    /// Any retiring worker is joined by the new worker before it touches Discord IPC so a delayed
    /// `SET_ACTIVITY(null)` from the old thread can never clear the new worker's presence.
    fn ensure_worker_locked(st: &mut RpcState) -> bool {
        if !st.enabled || st.worker.is_some() {
            return false;
        }
        let (tx, rx) = mpsc::channel::<RpcMsg>();
        let skip_clear = Arc::new(AtomicBool::new(false));
        let worker_skip_clear = Arc::clone(&skip_clear);
        if let Some(latest) = st.latest.clone() {
            let _ = tx.send(RpcMsg::Update(latest));
        }
        let prev_to_join = match st.last_handle.take() {
            Some(h) if h.is_finished() => {
                let _ = h.join();
                None
            }
            other => other,
        };
        let prev_slot = Arc::new(Mutex::new(prev_to_join));
        let worker_prev_slot = Arc::clone(&prev_slot);
        match std::thread::Builder::new()
            .name("noctune-discord-rpc".into())
            .spawn(move || {
                let prev = worker_prev_slot
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take();
                if let Some(h) = prev {
                    let _ = h.join();
                }
                worker_loop(rx, true, worker_skip_clear);
            }) {
            Ok(handle) => {
                st.worker = Some(WorkerControl { tx, skip_clear });
                st.last_handle = Some(handle);
                true
            }
            Err(_) => {
                st.last_handle = prev_slot.lock().unwrap_or_else(|e| e.into_inner()).take();
                false
            }
        }
    }

    pub fn update(&self, presence: DiscordPresence) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.latest = Some(presence.clone());
        if !st.enabled {
            return;
        }
        let freshly_spawned = Self::ensure_worker_locked(&mut st);
        if !freshly_spawned
            && let Some(w) = st.worker.as_ref()
        {
            let _ = w.tx.send(RpcMsg::Update(presence));
        }
    }

    pub fn set_enabled(&self, enabled: bool) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.enabled = enabled;
        if enabled {
            if st.worker.is_none()
                && let Some(flag) = st.retiring_skip_clear.take()
            {
                flag.store(true, Ordering::Release);
            }
            let freshly_spawned = Self::ensure_worker_locked(&mut st);
            if !freshly_spawned
                && let Some(w) = st.worker.as_ref()
            {
                let _ = w.tx.send(RpcMsg::SetEnabled(true));
                if let Some(latest) = st.latest.clone() {
                    let _ = w.tx.send(RpcMsg::Update(latest));
                }
            }
        } else if let Some(w) = st.worker.take() {
            let _ = w.tx.send(RpcMsg::Shutdown);
            st.retiring_skip_clear = Some(w.skip_clear);
        }
    }

    #[cfg(test)]
    fn has_active_worker(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .worker
            .is_some()
    }
}

impl Drop for DiscordRpcClient {
    fn drop(&mut self) {
        let handle = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.enabled = false;
            st.retiring_skip_clear = None;
            if let Some(w) = st.worker.take() {
                let _ = w.tx.send(RpcMsg::Shutdown);
            }
            st.last_handle.take()
        };
        if let Some(h) = handle {
            let _ = h.join();
        }
    }
}

struct SentState {
    presence: DiscordPresence,
    start_ms: i64,
    sent_at: Instant,
}

impl SentState {
    fn matches(&self, next: &DiscordPresence, start_ms: i64) -> bool {
        let last = &self.presence;
        // A periodic refresh also detects a restarted Discord client.
        if self.sent_at.elapsed() >= Duration::from_secs(60)
            || last.track_id != next.track_id
            || last.is_playing != next.is_playing
            || last.show_time != next.show_time
            || last.cover_url != next.cover_url
            || last.title != next.title
            || last.artist != next.artist
            || last.album != next.album
            || last.track_url != next.track_url
            || last.origin != next.origin
        {
            return false;
        }
        !next.show_time
            || (last.duration_secs == next.duration_secs
                && if next.is_playing {
                    self.start_ms.abs_diff(start_ms) < 1000
                } else {
                    last.position_secs.floor() == next.position_secs.floor()
                })
    }
}

fn compute_timestamps(now_ms: i64, position_secs: f64, duration_secs: f64) -> (i64, i64) {
    let pos_secs = if position_secs.is_finite() {
        position_secs.max(0.0)
    } else {
        0.0
    };
    let dur_secs = if duration_secs.is_finite() {
        duration_secs.max(0.0)
    } else {
        0.0
    };
    let pos_ms = (pos_secs * 1000.0).round() as i64;
    let dur_ms = (dur_secs * 1000.0).round() as i64;
    let start_ms = now_ms.saturating_sub(pos_ms);
    let end_ms = if dur_ms > 1000 {
        start_ms.saturating_add(dur_ms)
    } else {
        0
    };
    (start_ms, end_ms)
}

fn worker_loop(rx: mpsc::Receiver<RpcMsg>, initial_enabled: bool, skip_clear: Arc<AtomicBool>) {
    let mut enabled = initial_enabled;
    let mut conn: Option<DiscordIpcSocket> = None;
    let mut latest: Option<DiscordPresence> = None;
    let mut last_sent: Option<SentState> = None;
    let mut last_connect_try = Instant::now() - Duration::from_secs(60);

    loop {
        let reconnect =
            enabled && conn.is_none() && latest.as_ref().is_some_and(|p| !p.track_id.is_empty());
        let timeout = if reconnect {
            Duration::from_secs(4)
        } else {
            Duration::from_secs(30)
        };

        let mut dirty = false;
        match rx.recv_timeout(timeout) {
            Ok(msg) => {
                // Coalesce burst updates and handle control messages
                let mut queue = vec![msg];
                while let Ok(more) = rx.try_recv() {
                    queue.push(more);
                }
                for m in queue {
                    match m {
                        RpcMsg::Shutdown => {
                            if !skip_clear.load(Ordering::Acquire)
                                && let Some(ref mut c) = conn
                            {
                                let _ = send_clear_activity(c);
                            }
                            return;
                        }
                        RpcMsg::SetEnabled(en) => {
                            if enabled != en {
                                enabled = en;
                                if !enabled {
                                    if !skip_clear.load(Ordering::Acquire)
                                        && let Some(ref mut c) = conn
                                    {
                                        let _ = send_clear_activity(c);
                                    }
                                    conn = None;
                                    last_sent = None;
                                } else {
                                    dirty = true;
                                }
                            }
                        }
                        RpcMsg::Update(p) => {
                            latest = Some(p);
                            dirty = true;
                        }
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                dirty = reconnect;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if !skip_clear.load(Ordering::Acquire)
                    && let Some(ref mut c) = conn
                {
                    let _ = send_clear_activity(c);
                }
                return;
            }
        }

        if !enabled || !dirty {
            continue;
        }

        let Some(ref p) = latest else {
            continue;
        };

        if p.track_id.is_empty() {
            if last_sent.take().is_some()
                && let Some(c) = &mut conn
                && send_clear_activity(c).is_err()
            {
                conn = None;
            }
            continue;
        }

        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
            .unwrap_or(0);
        let (start_ms, end_ms) = compute_timestamps(now_ms, p.position_secs, p.duration_secs);

        if last_sent
            .as_ref()
            .is_some_and(|prev| prev.matches(p, start_ms))
        {
            continue;
        }

        // Connect lazily with backoff so we never spam if Discord isn't running
        if conn.is_none() {
            if last_connect_try.elapsed() < Duration::from_secs(4) {
                continue;
            }
            last_connect_try = Instant::now();
            match DiscordIpcSocket::connect_and_handshake(DEFAULT_DISCORD_APP_ID) {
                Ok(c) => {
                    tracing::info!("Connected to Discord IPC Rich Presence");
                    conn = Some(c);
                }
                Err(e) => {
                    tracing::debug!("Discord IPC unavailable: {e}");
                    continue;
                }
            }
        }

        if let Some(ref mut c) = conn {
            match set_activity(c, listening_activity(p, start_ms, end_ms)) {
                Ok(()) => {
                    last_sent = Some(SentState {
                        presence: p.clone(),
                        start_ms,
                        sent_at: Instant::now(),
                    });
                }
                Err(e) => {
                    tracing::debug!("Discord IPC write failed ({e}), will reconnect");
                    conn = None;
                    last_sent = None;
                }
            }
        }
    }
}

fn discord_str(s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return "ㅤ".into();
    }
    let count = trimmed.chars().count();
    if count == 1 {
        return format!("{trimmed}ㅤ");
    }
    if count > 128 {
        let mut out: String = trimmed.chars().take(127).collect();
        out.push('…');
        out
    } else {
        trimmed.to_string()
    }
}

fn clock(seconds: f64) -> String {
    let s = if seconds.is_finite() {
        seconds.max(0.).floor() as u64
    } else {
        0
    };
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

fn resolve_track_open_url(p: &DiscordPresence) -> Option<String> {
    let trimmed = p.track_url.trim();
    if trimmed.starts_with("https://") {
        return Some(trimmed.to_string());
    }
    if let Some(vid) = p.track_id.strip_prefix("yt:").map(str::trim).filter(|s| !s.is_empty()) {
        return Some(format!("https://music.youtube.com/watch?v={vid}"));
    }
    None
}

fn listening_activity(p: &DiscordPresence, start_ms: i64, end_ms: i64) -> Value {
    let details = discord_str(&p.title);
    let mut state = if p.is_playing {
        "▶ Играет"
    } else {
        "⏸ Пауза"
    }
    .to_owned();
    if p.show_time && !p.is_playing {
        state.push_str(&format!(" · {}", clock(p.position_secs)));
        if p.duration_secs > 0.0 {
            state.push_str(&format!(" / {}", clock(p.duration_secs)));
        }
    }
    if p.origin.is_youtube() {
        state.push_str(&format!(" · {}", p.origin.badge_str()));
    }
    if !p.artist.trim().is_empty() {
        state.push_str(&format!(" · {}", p.artist));
    }

    let mut activity = serde_json::Map::new();
    // ActivityType::Listening = 2 -> renders "Слушает ..." + live progress bar.
    activity.insert("type".into(), json!(2));
    // StatusDisplayType::Details = 2 -> shows "♫ • <Track Title>" in server member list.
    activity.insert("status_display_type".into(), json!(2));
    activity.insert("details".into(), json!(details));
    activity.insert("state".into(), json!(discord_str(&state)));

    if p.show_time && p.is_playing && end_ms > start_ms {
        activity.insert(
            "timestamps".into(),
            json!({
                "start": start_ms,
                "end": end_ms,
            }),
        );
    } else if p.show_time && p.is_playing {
        activity.insert("timestamps".into(), json!({ "start": start_ms }));
    }

    let mut assets = serde_json::Map::new();
    if p.cover_url.starts_with("http://") || p.cover_url.starts_with("https://") {
        assets.insert("large_image".into(), json!(p.cover_url));
        let large_text = if !p.album.trim().is_empty() {
            if p.origin.is_youtube() {
                discord_str(&format!("{} · {}", p.album.trim(), p.origin.badge_str()))
            } else {
                discord_str(&p.album)
            }
        } else if p.origin.is_youtube() {
            discord_str(&format!("{NOCTUNE_DISCORD_BRAND} · {}", p.origin.badge_str()))
        } else {
            NOCTUNE_DISCORD_BRAND.to_string()
        };
        assets.insert("large_text".into(), json!(large_text));
        assets.insert("small_image".into(), json!(NOCTUNE_ICON_URL));
        assets.insert("small_text".into(), json!(NOCTUNE_DISCORD_BRAND));
    }
    if !assets.is_empty() {
        activity.insert("assets".into(), Value::Object(assets));
    }

    let mut buttons = Vec::with_capacity(2);
    if let Some(url) = resolve_track_open_url(p) {
        buttons.push(json!({
            "label": "Открыть трек",
            "url": url,
        }));
    }
    buttons.push(json!({
        "label": "Скачать Noctune",
        "url": NOCTUNE_DOWNLOAD_URL,
    }));
    activity.insert("buttons".into(), Value::Array(buttons));

    Value::Object(activity)
}

fn send_clear_activity(sock: &mut DiscordIpcSocket) -> anyhow::Result<()> {
    set_activity(sock, Value::Null)
}

fn set_activity(sock: &mut DiscordIpcSocket, activity: Value) -> anyhow::Result<()> {
    let payload = json!({
        "cmd": "SET_ACTIVITY",
        "args": {
            "pid": std::process::id(),
            "activity": activity,
        },
        "nonce": uuid::Uuid::new_v4().to_string(),
    });
    sock.send_frame(1, &payload)?;
    let deadline = Instant::now() + SET_ACTIVITY_DEADLINE;
    for _ in 0..MAX_SET_ACTIVITY_FRAMES {
        if Instant::now() >= deadline {
            anyhow::bail!("Timed out waiting for Discord SET_ACTIVITY reply");
        }
        let (op, reply) = sock.recv_frame()?;
        if op == 2 || reply["evt"] == "ERROR" {
            anyhow::bail!(
                "Discord rejected SET_ACTIVITY: {}",
                reply["data"]["message"]
            );
        }
        if op == 1 && reply["nonce"] == payload["nonce"] {
            return Ok(());
        }
    }
    anyhow::bail!("Exceeded frame limit waiting for Discord SET_ACTIVITY reply")
}

// ─────────────────────────── Cross-Platform Local IPC Transport ───────────────────────────

#[cfg(windows)]
mod win_pipe {
    use std::ffi::c_void;
    use std::io;
    use std::time::{Duration, Instant};

    type Handle = *mut c_void;

    const INVALID_HANDLE_VALUE: Handle = (-1isize) as Handle;
    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const OPEN_EXISTING: u32 = 3;
    const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
    const ERROR_MORE_DATA: u32 = 234;
    const ERROR_IO_PENDING: u32 = 997;
    const WAIT_OBJECT_0: u32 = 0;
    const WAIT_TIMEOUT: u32 = 258;

    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        h_event: Handle,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateFileW(
            lp_file_name: *const u16,
            dw_desired_access: u32,
            dw_share_mode: u32,
            lp_security_attributes: *mut c_void,
            dw_creation_disposition: u32,
            dw_flags_and_attributes: u32,
            h_template_file: Handle,
        ) -> Handle;
        fn CreateEventW(
            lp_event_attributes: *mut c_void,
            b_manual_reset: i32,
            b_initial_state: i32,
            lp_name: *const u16,
        ) -> Handle;
        fn ResetEvent(h_event: Handle) -> i32;
        fn ReadFile(
            h_file: Handle,
            lp_buffer: *mut c_void,
            n_number_of_bytes_to_read: u32,
            lp_number_of_bytes_read: *mut u32,
            lp_overlapped: *mut Overlapped,
        ) -> i32;
        fn WriteFile(
            h_file: Handle,
            lp_buffer: *const c_void,
            n_number_of_bytes_to_write: u32,
            lp_number_of_bytes_written: *mut u32,
            lp_overlapped: *mut Overlapped,
        ) -> i32;
        fn GetOverlappedResult(
            h_file: Handle,
            lp_overlapped: *mut Overlapped,
            lp_number_of_bytes_transferred: *mut u32,
            b_wait: i32,
        ) -> i32;
        fn CancelIoEx(h_file: Handle, lp_overlapped: *mut Overlapped) -> i32;
        fn WaitForSingleObject(h_handle: Handle, dw_milliseconds: u32) -> u32;
        fn CloseHandle(h_object: Handle) -> i32;
        fn GetLastError() -> u32;
    }

    pub struct WinNamedPipe {
        handle: Handle,
        event: Handle,
    }

    // Safety: `WinNamedPipe` exclusively owns its handles and is only accessed via `&mut self`.
    unsafe impl Send for WinNamedPipe {}

    impl Drop for WinNamedPipe {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.event);
                let _ = CloseHandle(self.handle);
            }
        }
    }

    impl WinNamedPipe {
        pub fn open(path: &str) -> io::Result<Self> {
            let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
            let handle = unsafe {
                CreateFileW(
                    wide.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    std::ptr::null_mut(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED,
                    std::ptr::null_mut(),
                )
            };
            if handle.is_null() || handle == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            let event = unsafe { CreateEventW(std::ptr::null_mut(), 1, 0, std::ptr::null()) };
            if event.is_null() {
                let err = io::Error::last_os_error();
                unsafe {
                    let _ = CloseHandle(handle);
                }
                return Err(err);
            }
            Ok(Self { handle, event })
        }

        pub fn write_all_timeout(&mut self, mut buf: &[u8], timeout: Duration) -> io::Result<()> {
            let deadline = Instant::now() + timeout;
            while !buf.is_empty() {
                let n = self.write_chunk(buf, deadline)?;
                if n == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::WriteZero,
                        "Discord IPC pipe write returned 0 bytes",
                    ));
                }
                buf = &buf[n..];
            }
            Ok(())
        }

        pub fn read_exact_timeout(
            &mut self,
            mut buf: &mut [u8],
            timeout: Duration,
        ) -> io::Result<()> {
            let deadline = Instant::now() + timeout;
            while !buf.is_empty() {
                let n = self.read_chunk(buf, deadline)?;
                if n == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "Discord IPC pipe closed while reading",
                    ));
                }
                buf = &mut buf[n..];
            }
            Ok(())
        }

        fn remaining_ms(deadline: Instant, op: &str) -> io::Result<u32> {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("Discord IPC {op} timed out"),
                ));
            }
            Ok(rem.as_millis().clamp(1, u32::MAX as u128) as u32)
        }

        fn read_chunk(&mut self, buf: &mut [u8], deadline: Instant) -> io::Result<usize> {
            let timeout_ms = Self::remaining_ms(deadline, "read")?;
            unsafe {
                let _ = ResetEvent(self.event);
            }
            let mut ov = Overlapped {
                internal: 0,
                internal_high: 0,
                offset: 0,
                offset_high: 0,
                h_event: self.event,
            };
            let to_read = buf.len().min(u32::MAX as usize) as u32;
            let mut transferred: u32 = 0;
            let ok = unsafe {
                ReadFile(
                    self.handle,
                    buf.as_mut_ptr().cast(),
                    to_read,
                    &mut transferred,
                    &mut ov,
                )
            };
            if ok != 0 {
                return Ok(transferred as usize);
            }
            let err = unsafe { GetLastError() };
            if err == ERROR_MORE_DATA {
                return Ok(transferred as usize);
            }
            if err != ERROR_IO_PENDING {
                return Err(io::Error::from_raw_os_error(err as i32));
            }
            self.finish_overlapped(&mut ov, timeout_ms, true, "read")
        }

        fn write_chunk(&mut self, buf: &[u8], deadline: Instant) -> io::Result<usize> {
            let timeout_ms = Self::remaining_ms(deadline, "write")?;
            unsafe {
                let _ = ResetEvent(self.event);
            }
            let mut ov = Overlapped {
                internal: 0,
                internal_high: 0,
                offset: 0,
                offset_high: 0,
                h_event: self.event,
            };
            let to_write = buf.len().min(u32::MAX as usize) as u32;
            let mut transferred: u32 = 0;
            let ok = unsafe {
                WriteFile(
                    self.handle,
                    buf.as_ptr().cast(),
                    to_write,
                    &mut transferred,
                    &mut ov,
                )
            };
            if ok != 0 {
                return Ok(transferred as usize);
            }
            let err = unsafe { GetLastError() };
            if err != ERROR_IO_PENDING {
                return Err(io::Error::from_raw_os_error(err as i32));
            }
            self.finish_overlapped(&mut ov, timeout_ms, false, "write")
        }

        fn finish_overlapped(
            &self,
            ov: &mut Overlapped,
            timeout_ms: u32,
            allow_more_data: bool,
            op: &str,
        ) -> io::Result<usize> {
            let wait = unsafe { WaitForSingleObject(self.event, timeout_ms) };
            if wait == WAIT_OBJECT_0 {
                let mut done: u32 = 0;
                let got = unsafe { GetOverlappedResult(self.handle, ov, &mut done, 0) };
                if got != 0 {
                    return Ok(done as usize);
                }
                let gerr = unsafe { GetLastError() };
                if allow_more_data && gerr == ERROR_MORE_DATA {
                    return Ok(done as usize);
                }
                return Err(io::Error::from_raw_os_error(gerr as i32));
            }
            let wait_err = io::Error::last_os_error();
            // Always cancel and synchronously drain before returning so the kernel
            // cannot touch the caller's stack buffer or OVERLAPPED struct after return.
            let _ = unsafe { CancelIoEx(self.handle, ov) };
            let mut drained: u32 = 0;
            let _ = unsafe { GetOverlappedResult(self.handle, ov, &mut drained, 1) };
            if wait == WAIT_TIMEOUT {
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("Discord IPC {op} timed out"),
                ))
            } else {
                Err(wait_err)
            }
        }
    }
}

struct DiscordIpcSocket {
    #[cfg(unix)]
    stream: std::os::unix::net::UnixStream,
    #[cfg(windows)]
    pipe: win_pipe::WinNamedPipe,
}

impl DiscordIpcSocket {
    fn connect_and_handshake(client_id: &str) -> anyhow::Result<Self> {
        let mut sock = Self::connect_raw()?;
        let hs = json!({
            "v": 1,
            "client_id": client_id,
        });
        sock.send_frame(0, &hs)?;
        let (op, reply) = sock.recv_frame()?;
        if op == 2 {
            anyhow::bail!("Discord IPC closed during handshake: {reply}");
        }
        Ok(sock)
    }

    #[cfg(unix)]
    fn connect_raw() -> anyhow::Result<Self> {
        use std::os::unix::net::UnixStream;
        use std::path::PathBuf;

        let mut seen = std::collections::HashSet::new();
        let mut dirs: Vec<PathBuf> = Vec::new();
        let mut push_unique = |p: PathBuf| {
            if seen.insert(p.clone()) {
                dirs.push(p);
            }
        };
        for key in ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"] {
            if let Ok(val) = std::env::var(key)
                && !val.is_empty()
            {
                let base = PathBuf::from(&val);
                push_unique(base.clone());
                push_unique(base.join("app/com.discordapp.Discord"));
                push_unique(base.join("app/dev.vencord.Vesktop"));
                push_unique(base.join("snap.discord"));
            }
        }
        push_unique(PathBuf::from("/tmp"));

        for dir in dirs {
            for i in 0..10 {
                let candidate = dir.join(format!("discord-ipc-{i}"));
                if candidate.exists()
                    && let Ok(stream) = UnixStream::connect(&candidate) {
                        let _ = stream.set_read_timeout(Some(IPC_IO_TIMEOUT));
                        let _ = stream.set_write_timeout(Some(IPC_IO_TIMEOUT));
                        return Ok(Self { stream });
                    }
            }
        }
        anyhow::bail!("No Discord IPC socket found")
    }

    #[cfg(windows)]
    fn connect_raw() -> anyhow::Result<Self> {
        for i in 0..10 {
            let path = format!(r"\\.\pipe\discord-ipc-{i}");
            if let Ok(pipe) = win_pipe::WinNamedPipe::open(&path) {
                return Ok(Self { pipe });
            }
        }
        anyhow::bail!("No Discord IPC named pipe found")
    }

    fn send_frame(&mut self, opcode: u32, payload: &Value) -> anyhow::Result<()> {
        let body = serde_json::to_vec(payload)?;
        let mut header = [0u8; 8];
        header[0..4].copy_from_slice(&opcode.to_le_bytes());
        header[4..8].copy_from_slice(&(body.len() as u32).to_le_bytes());
        self.write_all(&header)?;
        self.write_all(&body)?;
        Ok(())
    }

    fn recv_frame(&mut self) -> anyhow::Result<(u32, Value)> {
        let mut header = [0u8; 8];
        self.read_exact(&mut header)?;
        let opcode = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        let len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        if len > 1024 * 1024 {
            anyhow::bail!("Discord IPC frame too large: {len}");
        }
        let mut body = vec![0u8; len];
        self.read_exact(&mut body)?;
        let val: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        if opcode == 3 {
            // Respond to PING with PONG
            let _ = self.send_frame(4, &val);
        }
        Ok((opcode, val))
    }

    fn write_all(&mut self, buf: &[u8]) -> std::io::Result<()> {
        #[cfg(unix)]
        {
            self.stream.write_all(buf)?;
            self.stream.flush()
        }
        #[cfg(windows)]
        {
            self.pipe.write_all_timeout(buf, IPC_IO_TIMEOUT)
        }
    }

    fn read_exact(&mut self, buf: &mut [u8]) -> std::io::Result<()> {
        #[cfg(unix)]
        {
            self.stream.read_exact(buf)
        }
        #[cfg(windows)]
        {
            self.pipe.read_exact_timeout(buf, IPC_IO_TIMEOUT)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playing() -> DiscordPresence {
        DiscordPresence {
            track_id: "42".into(),
            title: "Зимний свет".into(),
            artist: "Север".into(),
            album: "Декабрь".into(),
            cover_url: "https://example.org/cover.jpg".into(),
            track_url: "https://music.yandex.ru/track/42".into(),
            position_secs: 84.4,
            duration_secs: 232.,
            is_playing: true,
            show_time: true,
            origin: MediaPlaybackOrigin::YmFlac,
        }
    }

    #[test]
    fn playing_keeps_art_brand_buttons_and_live_timestamps() {
        let p = playing();
        let activity = listening_activity(&p, 1000, 233000);
        assert_eq!(activity["details"], p.title);
        assert_eq!(activity["state"], "▶ Играет · Север");
        assert_eq!(activity["assets"]["large_image"], p.cover_url);
        assert_eq!(activity["assets"]["large_text"], p.album);
        assert_eq!(activity["assets"]["small_image"], NOCTUNE_ICON_URL);
        assert_eq!(activity["assets"]["small_text"], NOCTUNE_DISCORD_BRAND);
        assert_eq!(activity["timestamps"], json!({"start":1000,"end":233000}));
        assert_eq!(
            activity["buttons"],
            json!([
                { "label": "Открыть трек", "url": p.track_url },
                { "label": "Скачать Noctune", "url": NOCTUNE_DOWNLOAD_URL }
            ])
        );

        let mut no_link = p;
        no_link.track_url.clear();
        no_link.album.clear();
        let fallback = listening_activity(&no_link, 1000, 233000);
        assert_eq!(fallback["assets"]["large_text"], NOCTUNE_DISCORD_BRAND);
        assert_eq!(
            fallback["buttons"],
            json!([{ "label": "Скачать Noctune", "url": NOCTUNE_DOWNLOAD_URL }])
        );
    }

    #[test]
    fn discord_rpc_worker_starts_lazily_and_stops_when_disabled() {
        let client = DiscordRpcClient::start(false);
        assert!(!client.has_active_worker());
        client.update(playing());
        assert!(!client.has_active_worker());
        client.set_enabled(true);
        assert!(client.has_active_worker());
        client.set_enabled(false);
        assert!(!client.has_active_worker());
    }

    #[test]
    fn compute_timestamps_saturates_extreme_values() {
        let (start, end) = compute_timestamps(1_700_000_000_000, f64::INFINITY, f64::INFINITY);
        assert_eq!(start, 1_700_000_000_000);
        assert_eq!(end, 0);

        let (start, end) = compute_timestamps(1_700_000_000_000, f64::NAN, 1e20);
        assert_eq!(start, 1_700_000_000_000);
        assert_eq!(end, i64::MAX);

        let (start, end) = compute_timestamps(5_000, 10.0, 200.0);
        assert_eq!(start, -5_000);
        assert_eq!(end, 195_000);
    }

    #[test]
    fn concurrent_update_and_disable_never_leaks_worker() {
        let client = Arc::new(DiscordRpcClient::start(false));
        let done = Arc::new(AtomicBool::new(false));
        let mut updaters = Vec::new();
        for i in 0..4 {
            let c = client.clone();
            let d = done.clone();
            updaters.push(std::thread::spawn(move || {
                let mut n = 0u32;
                while !d.load(Ordering::Acquire) {
                    let mut p = playing();
                    p.track_id = format!("{i}-{n}");
                    c.update(p);
                    n = n.wrapping_add(1);
                }
            }));
        }

        for _ in 0..80 {
            client.set_enabled(true);
            std::thread::yield_now();
            client.set_enabled(false);
            assert!(
                !client.has_active_worker(),
                "worker must never survive set_enabled(false) during concurrent updates"
            );
        }

        done.store(true, Ordering::Release);
        for h in updaters {
            h.join().unwrap();
        }
        assert!(!client.has_active_worker());
        client.update(playing());
        assert!(!client.has_active_worker());
    }

    #[test]
    fn paused_clock_is_static_and_options_hide_fields() {
        let mut p = playing();
        p.is_playing = false;
        let activity = listening_activity(&p, 1000, 233000);
        assert_eq!(activity["state"], "⏸ Пауза · 1:24 / 3:52 · Север");
        assert!(activity.get("timestamps").is_none());
        assert_eq!(activity["assets"]["large_image"], p.cover_url);
        p.show_time = false;
        p.cover_url.clear();
        let hidden = listening_activity(&p, 1000, 233000);
        assert_eq!(hidden["state"], "⏸ Пауза · Север");
        assert!(hidden.get("assets").is_none());
        p.is_playing = true;
        assert!(
            listening_activity(&p, 1000, 233000)
                .get("timestamps")
                .is_none()
        );
    }

    #[test]
    fn update_after_seek_pause_resume_and_settings_changes() {
        let mut p = playing();
        let mut sent = SentState {
            presence: p.clone(),
            start_ms: 10000,
            sent_at: Instant::now(),
        };
        assert!(sent.matches(&p, 10050));
        assert!(!sent.matches(&p, 18000));
        p.is_playing = false;
        assert!(!sent.matches(&p, 10000));
        sent.presence = p.clone();
        assert!(sent.matches(&p, 20000));
        p.position_secs += 10.;
        assert!(!sent.matches(&p, 20000));
        sent.presence = p.clone();
        p.is_playing = true;
        assert!(!sent.matches(&p, 10000));
        sent.presence = p.clone();
        p.show_time = false;
        assert!(!sent.matches(&p, 10000));
        sent.presence = p.clone();
        p.cover_url.clear();
        assert!(!sent.matches(&p, 10000));
    }

    #[test]
    fn youtube_origins_and_music_youtube_url_surface_in_discord_activity() {
        let mut p = playing();
        p.track_id = "yt:dQw4w9WgXcQ".into();
        p.track_url = "https://music.youtube.com/watch?v=dQw4w9WgXcQ".into();
        p.origin = MediaPlaybackOrigin::YtUncut;

        let act = listening_activity(&p, 1000, 233000);
        assert_eq!(act["state"], "▶ Играет · YT UNCUT · Север");
        assert_eq!(act["assets"]["large_text"], "Декабрь · YT UNCUT");
        assert_eq!(
            act["buttons"],
            json!([
                { "label": "Открыть трек", "url": "https://music.youtube.com/watch?v=dQw4w9WgXcQ" },
                { "label": "Скачать Noctune", "url": NOCTUNE_DOWNLOAD_URL }
            ])
        );

        let mut p_fallback = p.clone();
        p_fallback.track_url.clear();
        p_fallback.album.clear();
        p_fallback.origin = MediaPlaybackOrigin::YtFallback;
        let act_fb = listening_activity(&p_fallback, 1000, 233000);
        assert_eq!(act_fb["state"], "▶ Играет · YT FALLBACK · Север");
        assert_eq!(
            act_fb["assets"]["large_text"],
            format!("{NOCTUNE_DISCORD_BRAND} · YT FALLBACK")
        );
        assert_eq!(
            act_fb["buttons"][0]["url"],
            "https://music.youtube.com/watch?v=dQw4w9WgXcQ"
        );

        let sent = SentState {
            presence: p.clone(),
            start_ms: 1000,
            sent_at: Instant::now(),
        };
        assert!(!sent.matches(&p_fallback, 1000));
    }
}
