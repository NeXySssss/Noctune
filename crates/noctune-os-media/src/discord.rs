use crate::MediaPlaybackOrigin;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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

struct RpcState {
    enabled: bool,
    tx: Option<mpsc::Sender<RpcMsg>>,
    latest: Option<DiscordPresence>,
}

pub struct DiscordRpcClient {
    state: Mutex<RpcState>,
}

impl DiscordRpcClient {
    pub fn start(initial_enabled: bool) -> Self {
        let mut state = RpcState {
            enabled: initial_enabled,
            tx: None,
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
    fn ensure_worker_locked(st: &mut RpcState) -> bool {
        if !st.enabled || st.tx.is_some() {
            return false;
        }
        let (tx, rx) = mpsc::channel::<RpcMsg>();
        if let Some(latest) = st.latest.clone() {
            let _ = tx.send(RpcMsg::Update(latest));
        }
        if std::thread::Builder::new()
            .name("noctune-discord-rpc".into())
            .spawn(move || worker_loop(rx, true))
            .is_ok()
        {
            st.tx = Some(tx);
            return true;
        }
        false
    }

    pub fn update(&self, presence: DiscordPresence) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.latest = Some(presence.clone());
        if !st.enabled {
            return;
        }
        let freshly_spawned = Self::ensure_worker_locked(&mut st);
        if !freshly_spawned
            && let Some(tx) = st.tx.as_ref()
        {
            let _ = tx.send(RpcMsg::Update(presence));
        }
    }

    pub fn set_enabled(&self, enabled: bool) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.enabled = enabled;
        if enabled {
            let freshly_spawned = Self::ensure_worker_locked(&mut st);
            if !freshly_spawned
                && let Some(tx) = st.tx.as_ref()
            {
                let _ = tx.send(RpcMsg::SetEnabled(true));
                if let Some(latest) = st.latest.clone() {
                    let _ = tx.send(RpcMsg::Update(latest));
                }
            }
        } else if let Some(tx) = st.tx.take() {
            let _ = tx.send(RpcMsg::Shutdown);
        }
    }

    #[cfg(test)]
    fn has_active_worker(&self) -> bool {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).tx.is_some()
    }
}

impl Drop for DiscordRpcClient {
    fn drop(&mut self) {
        if let Some(tx) = self.state.lock().unwrap_or_else(|e| e.into_inner()).tx.take() {
            let _ = tx.send(RpcMsg::Shutdown);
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

fn worker_loop(rx: mpsc::Receiver<RpcMsg>, initial_enabled: bool) {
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
                            if let Some(ref mut c) = conn {
                                let _ = send_clear_activity(c);
                            }
                            return;
                        }
                        RpcMsg::SetEnabled(en) => {
                            if enabled != en {
                                enabled = en;
                                if !enabled {
                                    if let Some(ref mut c) = conn {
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
                if let Some(ref mut c) = conn {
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
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let pos_ms = (p.position_secs.max(0.0) * 1000.0).round() as i64;
        let dur_ms = (p.duration_secs.max(0.0) * 1000.0).round() as i64;
        let start_ms = now_ms - pos_ms;
        let end_ms = if dur_ms > 1000 { start_ms + dur_ms } else { 0 };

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
    let s = seconds.max(0.).floor() as u64;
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
    loop {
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
}

// ─────────────────────────── Cross-Platform Local IPC Transport ───────────────────────────

struct DiscordIpcSocket {
    #[cfg(unix)]
    stream: std::os::unix::net::UnixStream,
    #[cfg(windows)]
    pipe: std::fs::File,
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

        let mut dirs: Vec<PathBuf> = Vec::new();
        for key in ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"] {
            if let Ok(val) = std::env::var(key)
                && !val.is_empty() {
                    let base = PathBuf::from(&val);
                    dirs.push(base.clone());
                    dirs.push(base.join("app/com.discordapp.Discord"));
                    dirs.push(base.join("app/dev.vencord.Vesktop"));
                    dirs.push(base.join("snap.discord"));
                }
        }
        dirs.push(PathBuf::from("/tmp"));

        for dir in dirs {
            for i in 0..10 {
                let candidate = dir.join(format!("discord-ipc-{i}"));
                if candidate.exists()
                    && let Ok(stream) = UnixStream::connect(&candidate) {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                        return Ok(Self { stream });
                    }
            }
        }
        anyhow::bail!("No Discord IPC socket found")
    }

    #[cfg(windows)]
    fn connect_raw() -> anyhow::Result<Self> {
        use std::fs::OpenOptions;
        for i in 0..10 {
            let path = format!(r"\\.\pipe\discord-ipc-{i}");
            if let Ok(pipe) = OpenOptions::new().read(true).write(true).open(&path) {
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
            self.pipe.write_all(buf)?;
            self.pipe.flush()
        }
    }

    fn read_exact(&mut self, buf: &mut [u8]) -> std::io::Result<()> {
        #[cfg(unix)]
        {
            self.stream.read_exact(buf)
        }
        #[cfg(windows)]
        {
            self.pipe.read_exact(buf)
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
    fn concurrent_update_and_disable_never_leaks_worker() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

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
