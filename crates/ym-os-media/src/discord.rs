use serde_json::{json, Value};
use std::io::{Read, Write};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Public Discord Application ID named "Яндекс Музыку" (shows as "Слушает Яндекс Музыку" with Yandex Music icon).
pub const DEFAULT_DISCORD_APP_ID: &str = "1269826362399522849";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DiscordPresence {
    pub track_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Public HTTPS URL of the cover art (e.g. `https://avatars.yandex.net/.../400x400`).
    pub cover_url: String,
    /// Public Yandex Music track URL (`https://music.yandex.ru/album/<aid>/track/<tid>`).
    pub track_url: String,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub is_playing: bool,
}

enum RpcMsg {
    Update(DiscordPresence),
    SetEnabled(bool),
    Shutdown,
}

pub struct DiscordRpcClient {
    tx: mpsc::Sender<RpcMsg>,
}

impl DiscordRpcClient {
    pub fn start(initial_enabled: bool) -> Self {
        let (tx, rx) = mpsc::channel::<RpcMsg>();
        let _ = std::thread::Builder::new()
            .name("ym-discord-rpc".into())
            .spawn(move || worker_loop(rx, initial_enabled));
        Self { tx }
    }

    pub fn update(&self, presence: DiscordPresence) {
        let _ = self.tx.send(RpcMsg::Update(presence));
    }

    pub fn set_enabled(&self, enabled: bool) {
        let _ = self.tx.send(RpcMsg::SetEnabled(enabled));
    }
}

impl Drop for DiscordRpcClient {
    fn drop(&mut self) {
        let _ = self.tx.send(RpcMsg::Shutdown);
    }
}

#[derive(Clone)]
struct SentState {
    track_id: String,
    is_playing: bool,
    start_ms: i64,
    end_ms: i64,
}

fn worker_loop(rx: mpsc::Receiver<RpcMsg>, initial_enabled: bool) {
    let mut enabled = initial_enabled;
    let mut conn: Option<DiscordIpcSocket> = None;
    let mut latest: Option<DiscordPresence> = None;
    let mut last_sent: Option<SentState> = None;
    let mut last_connect_try = Instant::now() - Duration::from_secs(60);

    loop {
        let timeout = if enabled && conn.is_none() && latest.as_ref().is_some_and(|p| p.is_playing) {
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
                if enabled && conn.is_none() && latest.as_ref().is_some_and(|p| p.is_playing) {
                    dirty = true;
                }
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

        // Just like Spotify: clear Discord activity when paused/stopped
        if !p.is_playing || p.track_id.is_empty() {
            if last_sent.as_ref().is_some_and(|s| s.is_playing) {
                if let Some(ref mut c) = conn {
                    if send_clear_activity(c).is_err() {
                        conn = None;
                    }
                }
                last_sent = Some(SentState {
                    track_id: p.track_id.clone(),
                    is_playing: false,
                    start_ms: 0,
                    end_ms: 0,
                });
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
        let end_ms = if dur_ms > 1000 {
            start_ms + dur_ms
        } else {
            0
        };

        // Deduplicate: skip redundant updates unless track changed, play resumed, or user seeked > 2.5s
        if let Some(ref prev) = last_sent {
            if prev.is_playing
                && prev.track_id == p.track_id
                && (prev.start_ms - start_ms).abs() < 2500
                && (prev.end_ms - end_ms).abs() < 2500
            {
                continue;
            }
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
            match send_listening_activity(c, p, start_ms, end_ms) {
                Ok(()) => {
                    last_sent = Some(SentState {
                        track_id: p.track_id.clone(),
                        is_playing: true,
                        start_ms,
                        end_ms,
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

fn send_listening_activity(
    sock: &mut DiscordIpcSocket,
    p: &DiscordPresence,
    start_ms: i64,
    end_ms: i64,
) -> anyhow::Result<()> {
    let details = discord_str(&p.title);
    let state = discord_str(&p.artist);

    let mut activity = serde_json::Map::new();
    // ActivityType::Listening = 2 -> renders "Слушает Яндекс Музыку" + live progress bar!
    activity.insert("type".into(), json!(2));
    // StatusDisplayType::Details = 2 -> shows "♫ • <Track Title>" in server member list!
    activity.insert("status_display_type".into(), json!(2));
    activity.insert("details".into(), json!(details));
    activity.insert("state".into(), json!(state));

    if end_ms > start_ms {
        activity.insert(
            "timestamps".into(),
            json!({
                "start": start_ms,
                "end": end_ms,
            }),
        );
    } else {
        activity.insert("timestamps".into(), json!({ "start": start_ms }));
    }

    let mut assets = serde_json::Map::new();
    if p.cover_url.starts_with("http://") || p.cover_url.starts_with("https://") {
        assets.insert("large_image".into(), json!(p.cover_url));
    }
    if !p.album.trim().is_empty() {
        assets.insert("large_text".into(), json!(discord_str(&p.album)));
    }
    if !assets.is_empty() {
        activity.insert("assets".into(), Value::Object(assets));
    }

    if p.track_url.starts_with("https://") {
        activity.insert(
            "buttons".into(),
            json!([{
                "label": "Открыть в Яндекс Музыке",
                "url": p.track_url,
            }]),
        );
    }

    let payload = json!({
        "cmd": "SET_ACTIVITY",
        "args": {
            "pid": std::process::id(),
            "activity": Value::Object(activity),
        },
        "nonce": uuid::Uuid::new_v4().to_string(),
    });

    sock.send_frame(1, &payload)?;
    let _ = sock.recv_frame()?;
    Ok(())
}

fn send_clear_activity(sock: &mut DiscordIpcSocket) -> anyhow::Result<()> {
    let payload = json!({
        "cmd": "SET_ACTIVITY",
        "args": {
            "pid": std::process::id(),
            "activity": Value::Null,
        },
        "nonce": uuid::Uuid::new_v4().to_string(),
    });
    sock.send_frame(1, &payload)?;
    let _ = sock.recv_frame()?;
    Ok(())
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
            if let Ok(val) = std::env::var(key) {
                if !val.is_empty() {
                    let base = PathBuf::from(&val);
                    dirs.push(base.clone());
                    dirs.push(base.join("app/com.discordapp.Discord"));
                    dirs.push(base.join("app/dev.vencord.Vesktop"));
                    dirs.push(base.join("snap.discord"));
                }
            }
        }
        dirs.push(PathBuf::from("/tmp"));

        for dir in dirs {
            for i in 0..10 {
                let candidate = dir.join(format!("discord-ipc-{i}"));
                if candidate.exists() {
                    if let Ok(stream) = UnixStream::connect(&candidate) {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                        return Ok(Self { stream });
                    }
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
