use crate::PlayerCore;
use anyhow::Result;
use chrono::Utc;
use parking_lot::Mutex;
use std::borrow::Cow;
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Instant;
use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};

const MAX_LOG_LINES: usize = 600;
const REPORT_LOG_LINES: usize = 250;
const MAX_DIAG_EVENTS: usize = 80;
const MAX_SAVED_REPORTS: usize = 5;

static LOG_INIT: OnceLock<()> = OnceLock::new();
static START_INSTANT: OnceLock<Instant> = OnceLock::new();
static LOG_RING: OnceLock<Mutex<VecDeque<String>>> = OnceLock::new();
static DIAG_EVENTS: OnceLock<Mutex<VecDeque<String>>> = OnceLock::new();

fn log_ring() -> &'static Mutex<VecDeque<String>> {
    LOG_RING.get_or_init(|| Mutex::new(VecDeque::with_capacity(MAX_LOG_LINES)))
}

fn diag_events() -> &'static Mutex<VecDeque<String>> {
    DIAG_EVENTS.get_or_init(|| Mutex::new(VecDeque::with_capacity(MAX_DIAG_EVENTS)))
}

fn push_bounded(ring: &Mutex<VecDeque<String>>, cap: usize, line: String) {
    let mut g = ring.lock();
    while g.len() >= cap {
        g.pop_front();
    }
    g.push_back(line);
}

#[derive(Default)]
struct FieldVisitor {
    message: Option<String>,
    fields: Vec<(String, String)>,
}

impl FieldVisitor {
    fn record_pair(&mut self, field: &Field, value: String) {
        if field.name() == "message" {
            self.message = Some(value);
        } else {
            self.fields.push((field.name().to_string(), value));
        }
    }

    fn into_summary(self) -> String {
        let mut out = self.message.unwrap_or_default();
        for (k, v) in self.fields {
            if !out.is_empty() {
                out.push(' ');
            }
            let _ = write!(out, "{k}={v}");
        }
        out
    }
}

impl Visit for FieldVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.record_pair(field, format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.record_pair(field, value.to_string());
    }
}

struct RingLogLayer;

impl<S: Subscriber> Layer<S> for RingLogLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        let mut visitor = FieldVisitor::default();
        event.record(&mut visitor);
        let ts = Utc::now().format("%Y-%m-%d %H:%M:%S%.3f");
        let raw = format!(
            "{ts} [{}] {}: {}",
            meta.level(),
            meta.target(),
            visitor.into_summary()
        );
        push_bounded(log_ring(), MAX_LOG_LINES, sanitize_debug_text_owned(raw));
    }
}

/// Idempotent logging initializer installing the bounded in-memory ring buffer layer
/// (and optional stderr fmt layer for desktop builds).
pub fn init_logging(emit_stderr: bool) {
    START_INSTANT.get_or_init(Instant::now);
    LOG_INIT.get_or_init(|| {
        let filter = EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| EnvFilter::new("info"));
        let base = tracing_subscriber::registry()
            .with(filter)
            .with(RingLogLayer);
        if emit_stderr {
            let _ = base.with(tracing_subscriber::fmt::layer()).try_init();
        } else {
            let _ = base.try_init();
        }
    });
}

/// Record a concise, privacy-sanitized diagnostic event (e.g. wave refill / recovery / load error).
pub fn record_diag_event(kind: &str, detail: impl AsRef<str>) {
    let ts = Utc::now().format("%H:%M:%S%.3f");
    let raw = format!("{ts} [{kind}] {}", detail.as_ref());
    push_bounded(diag_events(), MAX_DIAG_EVENTS, sanitize_debug_text_owned(raw));
}

#[derive(Debug, Clone)]
pub struct SavedDebugReport {
    pub path: PathBuf,
    pub text: String,
    pub line_count: usize,
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':' | b'+' | b'/' | b'=')
}

fn is_kv_value_char(b: u8) -> bool {
    !matches!(b, b'&' | b'#' | b' ' | b'\t' | b'\n' | b'\r' | b'"' | b'\'' | b',' | b';' | b')' | b']' | b'}')
}

fn is_word_boundary_before(bytes: &[u8], idx: usize) -> bool {
    if idx == 0 {
        return true;
    }
    let prev = bytes[idx - 1];
    !(prev.is_ascii_alphanumeric() || prev == b'_')
}

fn eq_ignore_ascii_at(hay: &[u8], pos: usize, needle: &[u8]) -> bool {
    hay.len().saturating_sub(pos) >= needle.len()
        && hay[pos..pos + needle.len()].eq_ignore_ascii_case(needle)
}

fn contains_bytes(hay: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    hay.windows(needle.len()).any(|w| w == needle)
}

fn contains_ignore_ascii_case(hay: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    hay.windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle))
}

fn redact_prefix_token(input: &str, prefix: &[u8], min_tail: usize, case_insensitive: bool) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        let matched = if case_insensitive {
            eq_ignore_ascii_at(bytes, i, prefix)
        } else {
            bytes[i..].starts_with(prefix)
        };
        if matched && is_word_boundary_before(bytes, i) {
            let start = i + prefix.len();
            let mut end = start;
            while end < bytes.len() && is_token_char(bytes[end]) {
                end += 1;
            }
            if end - start >= min_tail {
                out.push_str(&input[i..start]);
                out.push_str("[REDACTED]");
                i = end;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_auth_headers(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        let matched_prefix = if is_word_boundary_before(bytes, i) {
            if eq_ignore_ascii_at(bytes, i, b"oauth ") {
                Some(6)
            } else if eq_ignore_ascii_at(bytes, i, b"bearer ") {
                Some(7)
            } else if eq_ignore_ascii_at(bytes, i, b"sapisidhash ") {
                Some(12)
            } else {
                None
            }
        } else {
            None
        };
        if let Some(plen) = matched_prefix {
            let start = i + plen;
            let mut end = start;
            while end < bytes.len() && is_token_char(bytes[end]) {
                end += 1;
            }
            if end > start {
                out.push_str(&input[i..start]);
                out.push_str("[REDACTED]");
                i = end;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_scheme_uri(input: &str, scheme: &[u8]) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if eq_ignore_ascii_at(bytes, i, scheme) {
            let mut end = i + scheme.len();
            while end < bytes.len()
                && !matches!(
                    bytes[end],
                    b' ' | b'\t' | b'\n' | b'\r' | b'"' | b'\'' | b')' | b'>' | b']' | b'}' | b','
                )
            {
                end += 1;
            }
            out.push_str(&input[i..i + scheme.len()]);
            out.push_str("[REDACTED]");
            i = end;
            continue;
        }
        let ch = input[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_url_basic_auth(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if eq_ignore_ascii_at(bytes, i, b"://") {
            let auth_start = i + 3;
            let mut end = auth_start;
            let mut at_pos = None;
            let mut colon_pos = None;
            while end < bytes.len()
                && !matches!(bytes[end], b'/' | b'?' | b'#' | b' ' | b'\t' | b'\n' | b'\r' | b'"' | b'\'')
            {
                if bytes[end] == b':' && colon_pos.is_none() {
                    colon_pos = Some(end);
                } else if bytes[end] == b'@' {
                    at_pos = Some(end);
                    break;
                }
                end += 1;
            }
            if let Some(at) = at_pos {
                if colon_pos.is_some() {
                    out.push_str("://***:***@");
                } else {
                    out.push_str("://***@");
                }
                i = at + 1;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

const KV_SECRET_KEYS: [&[u8]; 16] = [
    b"access_token",
    b"refresh_token",
    b"webdav_password",
    b"private_key",
    b"cookie_header",
    b"oauth_token",
    b"room_secret",
    b"sapisid",
    b"password",
    b"key_hex",
    b"secret",
    b"token",
    b"pass",
    b"sign",
    b"auth",
    b"cookie",
];

fn has_kv_secret_marker(bytes: &[u8]) -> bool {
    bytes.iter().enumerate().any(|(i, &b)| {
        b == b'='
            && (KV_SECRET_KEYS
                .iter()
                .any(|key| i >= key.len() && bytes[i - key.len()..i].eq_ignore_ascii_case(key))
                || (i >= 4 && bytes[i - 4..i].eq_ignore_ascii_case(b"code")))
    })
}

fn redact_kv_secrets(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        let mut matched_len = None;
        if is_word_boundary_before(bytes, i) {
            for key in KV_SECRET_KEYS {
                if eq_ignore_ascii_at(bytes, i, key) {
                    let after = i + key.len();
                    if after < bytes.len() && bytes[after] == b'=' {
                        matched_len = Some(after + 1);
                        break;
                    }
                }
            }
            // Also redact `code=` query params (OAuth / device / Jam codes)
            if matched_len.is_none()
                && eq_ignore_ascii_at(bytes, i, b"code=")
                && i > 0
                && matches!(bytes[i - 1], b'?' | b'&')
            {
                matched_len = Some(i + 5);
            }
        }
        if let Some(val_start) = matched_len {
            let mut end = val_start;
            while end < bytes.len() && is_kv_value_char(bytes[end]) {
                end += 1;
            }
            if end > val_start {
                out.push_str(&input[i..val_start]);
                out.push_str("[REDACTED]");
                i = end;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

const JSON_SECRET_KEYS: [&[u8]; 14] = [
    b"\"access_token\"",
    b"\"refresh_token\"",
    b"\"webdav_password\"",
    b"\"private_key\"",
    b"\"cookie_header\"",
    b"\"oauth_token\"",
    b"\"room_secret\"",
    b"\"sapisid\"",
    b"\"password\"",
    b"\"key_hex\"",
    b"\"secret\"",
    b"\"token\"",
    b"\"nsec\"",
    b"\"nostr_sync_key\"",
];

fn has_json_secret_marker(bytes: &[u8]) -> bool {
    bytes.contains(&b'"')
        && bytes.contains(&b':')
        && JSON_SECRET_KEYS
            .iter()
            .any(|key| contains_ignore_ascii_case(bytes, key))
}

fn redact_json_secrets(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        let mut hit = None;
        for key in JSON_SECRET_KEYS {
            if eq_ignore_ascii_at(bytes, i, key) {
                let mut p = i + key.len();
                while p < bytes.len() && bytes[p].is_ascii_whitespace() {
                    p += 1;
                }
                if p < bytes.len() && bytes[p] == b':' {
                    p += 1;
                    while p < bytes.len() && bytes[p].is_ascii_whitespace() {
                        p += 1;
                    }
                    if p < bytes.len() && bytes[p] == b'"' {
                        let val_start = p + 1;
                        let mut val_end = val_start;
                        while val_end < bytes.len() {
                            if bytes[val_end] == b'\\' && val_end + 1 < bytes.len() {
                                val_end += 2;
                                continue;
                            }
                            if bytes[val_end] == b'"' {
                                break;
                            }
                            val_end += 1;
                        }
                        if val_end < bytes.len() {
                            hit = Some((val_start, val_end));
                            break;
                        }
                    }
                }
            }
        }
        if let Some((val_start, val_end)) = hit {
            out.push_str(&input[i..val_start]);
            out.push_str("[REDACTED]");
            out.push('"');
            i = val_end + 1;
            continue;
        }
        let ch = input[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_emails(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'@' {
            let mut local_start = i;
            while local_start > 0
                && (bytes[local_start - 1].is_ascii_alphanumeric()
                    || matches!(bytes[local_start - 1], b'.' | b'_' | b'-' | b'+'))
            {
                local_start -= 1;
            }
            let mut dom_end = i + 1;
            let mut has_dot = false;
            while dom_end < bytes.len()
                && (bytes[dom_end].is_ascii_alphanumeric()
                    || matches!(bytes[dom_end], b'.' | b'-'))
            {
                if bytes[dom_end] == b'.' {
                    has_dot = true;
                }
                dom_end += 1;
            }
            let local_len = i - local_start;
            let dom_len = dom_end - (i + 1);
            let local_trimmed = out.len().saturating_sub(local_len);
            if local_len > 0 && dom_len >= 4 && has_dot && bytes[dom_end - 1] != b'.' {
                out.truncate(local_trimmed);
                out.push_str("***@");
                out.push_str(&input[i + 1..dom_end]);
                i = dom_end;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn sanitize_debug_text_cow(input: &str) -> Cow<'_, str> {
    let mut s = Cow::Borrowed(input);

    if contains_bytes(s.as_bytes(), b"://") {
        if contains_ignore_ascii_case(s.as_bytes(), b"noctune-sync://") {
            s = Cow::Owned(redact_scheme_uri(&s, b"noctune-sync://"));
        }
        if contains_ignore_ascii_case(s.as_bytes(), b"noctune://sync?") {
            s = Cow::Owned(redact_scheme_uri(&s, b"noctune://sync?"));
        }
        if contains_ignore_ascii_case(s.as_bytes(), b"noctune-ytauth://") {
            s = Cow::Owned(redact_scheme_uri(&s, b"noctune-ytauth://"));
        }
        if s.as_bytes().contains(&b'@') && contains_bytes(s.as_bytes(), b"://") {
            s = Cow::Owned(redact_url_basic_auth(&s));
        }
    }
    if contains_ignore_ascii_case(s.as_bytes(), b"oauth ")
        || contains_ignore_ascii_case(s.as_bytes(), b"bearer ")
        || contains_ignore_ascii_case(s.as_bytes(), b"sapisidhash ")
    {
        s = Cow::Owned(redact_auth_headers(&s));
    }
    if contains_bytes(s.as_bytes(), b"y0_") {
        s = Cow::Owned(redact_prefix_token(&s, b"y0_", 8, false));
    }
    if contains_bytes(s.as_bytes(), b"y1_") {
        s = Cow::Owned(redact_prefix_token(&s, b"y1_", 8, false));
    }
    if contains_ignore_ascii_case(s.as_bytes(), b"nsec1") {
        s = Cow::Owned(redact_prefix_token(&s, b"nsec1", 8, true));
    }
    if contains_bytes(s.as_bytes(), b"NSYNC1-") {
        s = Cow::Owned(redact_prefix_token(&s, b"NSYNC1-", 8, false));
    }
    if contains_bytes(s.as_bytes(), b"NYTK1-") {
        s = Cow::Owned(redact_prefix_token(&s, b"NYTK1-", 8, false));
    }
    if has_json_secret_marker(s.as_bytes()) {
        s = Cow::Owned(redact_json_secrets(&s));
    }
    if has_kv_secret_marker(s.as_bytes()) {
        s = Cow::Owned(redact_kv_secrets(&s));
    }
    if s.as_bytes().contains(&b'@') && s.as_bytes().contains(&b'.') {
        s = Cow::Owned(redact_emails(&s));
    }
    s
}

fn sanitize_debug_text_owned(input: String) -> String {
    match sanitize_debug_text_cow(&input) {
        Cow::Borrowed(_) => input,
        Cow::Owned(sanitized) => sanitized,
    }
}

/// Remove credentials, tokens, private keys, pairing URIs, and emails from diagnostic text.
pub fn sanitize_debug_text(input: &str) -> String {
    sanitize_debug_text_cow(input).into_owned()
}

fn mask_uid(uid: u64) -> String {
    let s = uid.to_string();
    if s.len() <= 4 {
        "***".to_string()
    } else {
        format!("***{}", &s[s.len() - 4..])
    }
}

fn mask_session_id(sid: &str) -> String {
    let trimmed = sid.trim();
    if trimmed.is_empty() {
        return "<empty>".to_string();
    }
    let short: String = trimmed.chars().take(8).collect();
    if trimmed.chars().count() > 8 {
        format!("{short}…")
    } else {
        short
    }
}

fn prune_old_reports(dir: &Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with("noctune-debug-") && name.ends_with(".txt") {
                Some((name, e.path()))
            } else {
                None
            }
        })
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, path) in files.into_iter().skip(keep) {
        let _ = std::fs::remove_file(path);
    }
}

impl PlayerCore {
    /// Collect a privacy-safe diagnostic report covering playback, audio engine,
    /// My Wave / Rotor state, queue window, sync status, diagnostic events, and recent logs.
    pub fn collect_debug_report(&self) -> String {
        let mut out = String::with_capacity(8192);
        let now_utc = Utc::now().to_rfc3339();
        let uptime_secs = START_INSTANT
            .get()
            .map(|t| t.elapsed().as_secs())
            .unwrap_or(0);
        let auth_present = self.client.read().is_some();
        let audio = self.audio.snapshot();
        let rotor_snap = self.rotor.read().as_ref().map(|r| {
            (
                mask_session_id(&r.session_id),
                r.batch_id.is_some(),
                r.seeds.clone(),
                r.pending_feedbacks.len(),
                r.history_feedbacks.len(),
            )
        });
        let refill_busy = self.rotor_refill_lock.try_lock().is_err();
        let loading_inflight = self
            .loading_inflight
            .load(std::sync::atomic::Ordering::Acquire);
        let sync_cfg = self.sync_config.read().clone();

        let _ = writeln!(out, "Noctune Debug Report");
        let _ = writeln!(out, "====================");
        let _ = writeln!(out, "\n[App]");
        let _ = writeln!(out, "version: {}", env!("CARGO_PKG_VERSION"));
        let _ = writeln!(out, "os: {}", std::env::consts::OS);
        let _ = writeln!(out, "arch: {}", std::env::consts::ARCH);
        let _ = writeln!(out, "uptime_secs: {uptime_secs}");
        let _ = writeln!(out, "timestamp_utc: {now_utc}");

        {
            let st = self.state.read();
            let _ = writeln!(out, "\n[Account]");
            let _ = writeln!(out, "auth_present: {auth_present}");
            if let Some(ref acc) = st.account {
                let _ = writeln!(out, "logged_in: true");
                let _ = writeln!(out, "uid: {}", mask_uid(acc.account.uid));
                let _ = writeln!(out, "has_active_plus: {}", acc.has_active_plus());
            } else {
                let _ = writeln!(out, "logged_in: false");
            }

            let _ = writeln!(out, "\n[Playback & Audio]");
            let _ = writeln!(out, "is_playing: {}", st.is_playing);
            let _ = writeln!(out, "is_buffering: {}", st.is_buffering);
            let _ = writeln!(out, "loading_inflight: {loading_inflight}");
            let _ = writeln!(
                out,
                "position_secs: {:.2} / {:.2}",
                st.position_secs, st.duration_secs
            );
            let _ = writeln!(
                out,
                "quality_setting: {:?} (adaptive={})",
                st.settings.quality, st.settings.adaptive_quality
            );
            let _ = writeln!(
                out,
                "net_health: bw_kbps={} recent_issue_120s={} stream_cache_mb={:.1}",
                noctune_audio::estimated_bandwidth_bps()
                    .map(|b| (b / 1024).to_string())
                    .unwrap_or_else(|| "unknown".into()),
                noctune_audio::had_recent_network_issue(120),
                self.stream_cache.total_bytes() as f64 / 1_048_576.0
            );
            let _ = writeln!(out, "quality_badge: {}", st.quality_badge);
            let _ = writeln!(
                out,
                "playback_origin: {:?} ({})",
                st.current_playback_origin,
                st.current_playback_origin.badge()
            );
            let _ = writeln!(
                out,
                "uncensor_badge: {}",
                st.current_track_uncensor_badge.as_deref().unwrap_or("none")
            );
            let _ = writeln!(out, "repeat: {:?}", st.repeat);
            let _ = writeln!(out, "shuffle: {}", st.shuffle);
            let _ = writeln!(out, "smart_shuffle: {}", st.smart_shuffle);
            let _ = writeln!(
                out,
                "speed: {:.2} pitch_semitones: {:.1}",
                st.playback_speed, st.pitch_semitones
            );
            let _ = writeln!(
                out,
                "eq: enabled={} preset={} preamp_db={:.1}",
                st.settings.eq.enabled, st.settings.eq.preset_name, st.settings.eq.preamp_db
            );
            let _ = writeln!(
                out,
                "dj: enabled={} style={:?} mode={:?} mixing={} progress={:.2} fx={}",
                st.dj_enabled,
                st.dj_style,
                st.dj_set_mode,
                audio.dj_mixing,
                audio.dj_mix_progress,
                audio.dj_active_fx
            );
            let _ = writeln!(
                out,
                "audio_telemetry: track_id={} stream_quality={} pos={:.2}/{:.2} playing={} buffering={} finished_counter={} last_finished_err={} err={}",
                audio.track_id.as_deref().unwrap_or("none"),
                audio.stream_quality.as_deref().unwrap_or("none"),
                audio.position_secs,
                audio.duration_secs,
                audio.is_playing,
                audio.is_buffering,
                audio.finished_counter,
                audio.last_finished_was_error,
                audio.last_error.as_deref().unwrap_or("none")
            );
            let _ = writeln!(
                out,
                "state_last_error: {}",
                st.last_error.as_deref().unwrap_or("none")
            );

            let remaining = st.queue.len().saturating_sub(st.queue_index + 1);
            let _ = writeln!(out, "\n[Wave & Queue]");
            let _ = writeln!(out, "wave_active: {}", st.wave_active);
            let _ = writeln!(out, "wave_generative_active: {}", st.wave_generative_active);
            let _ = writeln!(out, "wave_title: {}", st.wave_title);
            let _ = writeln!(out, "wave_seeds: {:?}", st.wave_seeds);
            let _ = writeln!(
                out,
                "wave_session_id: {}",
                st.wave_session_id
                    .as_deref()
                    .map(mask_session_id)
                    .unwrap_or_else(|| "none".into())
            );
            let _ = writeln!(out, "wave_incognito: {}", st.wave_incognito);
            let _ = writeln!(out, "wave_ai_reduced: {}", st.wave_ai_reduced);
            let _ = writeln!(out, "rotor_refill_busy: {refill_busy}");
            if let Some((sid, has_batch, rseeds, pending, hist)) = rotor_snap {
                let _ = writeln!(
                    out,
                    "rotor_present: true sid={sid} batch_present={has_batch} pending_fbs={pending} hist_fbs={hist} seeds={rseeds:?}"
                );
            } else {
                let _ = writeln!(out, "rotor_present: false");
            }
            let _ = writeln!(
                out,
                "queue_len: {} queue_index: {} queue_revision: {} remaining: {}",
                st.queue.len(),
                st.queue_index,
                st.queue_revision,
                remaining
            );
            if !st.queue.is_empty() {
                let win_start = st.queue_index.saturating_sub(3);
                let win_end = (st.queue_index + 6).min(st.queue.len());
                for (idx, tr) in st.queue.iter().enumerate().take(win_end).skip(win_start) {
                    let marker = if idx == st.queue_index { ">" } else { " " };
                    let _ = writeln!(
                        out,
                        "  {marker} [{idx}] id={} yt={} avail={} dur_ms={}",
                        tr.id,
                        tr.is_youtube(),
                        tr.available,
                        tr.duration_ms
                    );
                }
            }

            let _ = writeln!(out, "\n[Modules & Sync]");
            let _ = writeln!(
                out,
                "modules: uncensor={} listening_stats={} sleep_timer={} holiday_lights={} snow={}",
                st.settings.modules.prefer_original_tracks,
                st.settings.modules.listening_stats,
                st.settings.modules.sleep_timer,
                st.settings.holiday_lights,
                st.settings.snow_effect
            );
            let _ = writeln!(
                out,
                "jam: role={:?} peers={} transport={:?}",
                st.jam.role,
                st.jam.peer_count,
                st.jam.transport
            );
            let _ = writeln!(
                out,
                "cloud_sync: backend={:?} auto={} profile={} yt_auth={} last_error={}",
                sync_cfg.backend,
                sync_cfg.auto_sync,
                sync_cfg.sync_profile,
                sync_cfg.sync_yt_auth,
                st.cloud_sync.last_error.as_deref().unwrap_or("none")
            );
            let _ = writeln!(
                out,
                "library: likes={} playlists={} offline={} history={} unavailable_ids={}",
                st.liked_tracks.len(),
                st.playlists.len(),
                st.offline_tracks.len(),
                st.history_tracks.len(),
                st.unavailable_track_ids.len()
            );
            let _ = writeln!(out, "ios_live_activity: {}", st.settings.ios_live_activity);

            let yt = &st.settings.yt_music;
            let yt_proxy_disp = if yt.proxy_url.trim().is_empty() {
                "none".to_string()
            } else {
                noctune_ytmusic::mask_proxy_display(yt.proxy_url.trim())
            };
            let _ = writeln!(out, "\n[YouTube Music]");
            let _ = writeln!(
                out,
                "provider_mode: {:?} enabled: {} status: {} ({:?})",
                st.settings.effective_provider_mode(),
                yt.enabled,
                st.yt_transport_status_text,
                st.yt_transport_status
            );
            let _ = writeln!(
                out,
                "proxy: {yt_proxy_disp} lan_gw_host: {} port: {} use_lan_gw: {}",
                yt.lan_gateway_host_enabled, yt.lan_gateway_port, yt.use_lan_gateway
            );
            let _ = writeln!(
                out,
                "auto_fallback: {} auto_uncensor: {} unified_search: {} super_wave_yt_percent: {} yt_dlp: {} stream_cache_entries: {}",
                yt.auto_fallback,
                yt.auto_uncensor,
                yt.unified_search,
                yt.super_wave_yt_percent,
                yt.yt_dlp_fallback,
                self.yt.stream_cache_len()
            );
        }

        let _ = writeln!(out, "\n[Diagnostic Events]");
        {
            let evs = diag_events().lock();
            if evs.is_empty() {
                let _ = writeln!(out, "(none)");
            } else {
                for line in evs.iter() {
                    let _ = writeln!(out, "{line}");
                }
            }
        }

        let _ = writeln!(out, "\n[Recent Logs]");
        {
            let logs = log_ring().lock();
            if logs.is_empty() {
                let _ = writeln!(out, "(empty)");
            } else {
                let start = logs.len().saturating_sub(REPORT_LOG_LINES);
                for line in logs.iter().skip(start) {
                    let _ = writeln!(out, "{line}");
                }
            }
        }

        sanitize_debug_text_owned(out)
    }

    /// Save a privacy-safe debug report under `<config_dir>/diagnostics/` and prune old files (keep 5 newest).
    pub fn save_debug_report(&self) -> Result<SavedDebugReport> {
        let text = self.collect_debug_report();
        let line_count = text.lines().count();
        let dir = noctune_cache::config_dir().join("diagnostics");
        std::fs::create_dir_all(&dir)?;
        let ts = Utc::now().format("%Y%m%d-%H%M%S-%3f");
        let path = dir.join(format!("noctune-debug-{ts}.txt"));
        let tmp = dir.join(format!("noctune-debug-{ts}.txt.tmp"));
        std::fs::write(&tmp, text.as_bytes())?;
        std::fs::rename(&tmp, &path)?;
        prune_old_reports(&dir, MAX_SAVED_REPORTS);
        Ok(SavedDebugReport {
            path,
            text,
            line_count,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_debug_text_redacts_secrets_and_preserves_normal_fields() {
        let sample = concat!(
            "Authorization: OAuth y0_AgAAAAAB1234567890xyz ",
            "Bearer abcDEF1234567890 ",
            "nsec1qqqqqqqqqqqqqqqqqqqq ",
            "NSYNC1-SuperSecretNostrKey123456 ",
            "NYTK1-SuperSecretWebDavKey654321 ",
            "noctune-sync://nostr?key=supersecret&relays=wss://r.example ",
            "noctune://sync?v=1&m=webdav&w=secretpass&yk=NYTK1-LeakInUri999 ",
            "noctune-ytauth://v1?c=SAPISID_SECRET_PAYLOAD ",
            "https://alice:hunter2@dav.example.com/noctune?token=tok123&code=9999 ",
            "https://tok_only@dav.example.com/noctune refresh_token=rf_kv123 room_secret=rs_kv456 ",
            "{\"access_token\":\"tok_json\",\"refresh_token\":\"rf_json\",\"room_secret\":\"rs_json\",\"webdav_password\":\"pw_json\",\"track_id\":\"12345678\"} ",
            "user=test.user@yandex.ru id=159185055 err=timeout"
        );
        let clean = sanitize_debug_text(sample);
        assert!(!clean.contains("y0_AgAAAAAB1234567890xyz"));
        assert!(!clean.contains("abcDEF1234567890"));
        assert!(!clean.contains("nsec1qqqqqqqqqqqqqqqqqqqq"));
        assert!(!clean.contains("SuperSecretNostrKey123456"));
        assert!(!clean.contains("SuperSecretWebDavKey654321"));
        assert!(!clean.contains("supersecret"));
        assert!(!clean.contains("secretpass"));
        assert!(!clean.contains("LeakInUri999"));
        assert!(!clean.contains("SAPISID_SECRET_PAYLOAD"));
        assert!(!clean.contains("hunter2"));
        assert!(!clean.contains("tok_only"));
        assert!(!clean.contains("tok123"));
        assert!(!clean.contains("9999"));
        assert!(!clean.contains("rf_kv123"));
        assert!(!clean.contains("rs_kv456"));
        assert!(!clean.contains("tok_json"));
        assert!(!clean.contains("rf_json"));
        assert!(!clean.contains("rs_json"));
        assert!(!clean.contains("pw_json"));
        assert!(!clean.contains("test.user@yandex.ru"));
        assert!(clean.contains("***@yandex.ru"));
        assert!(clean.contains("12345678"));
        assert!(clean.contains("id=159185055"));
        assert!(clean.contains("err=timeout"));
    }

    #[test]
    fn ring_buffer_and_diag_events_capture_and_sanitize() {
        let ring = Mutex::new(VecDeque::with_capacity(4));
        for i in 0..7 {
            push_bounded(&ring, 4, format!("line-{i}"));
        }
        let items: Vec<String> = ring.lock().iter().cloned().collect();
        assert_eq!(items, vec!["line-3", "line-4", "line-5", "line-6"]);

        record_diag_event("wave_test", "token=secret_value_abc id=42");
        let joined = diag_events().lock().iter().cloned().collect::<Vec<_>>().join("\n");
        assert!(!joined.contains("secret_value_abc"));
        assert!(joined.contains("id=42"));
    }

    #[tokio::test]
    async fn save_debug_report_writes_sections_and_prunes_to_five() {
        let (_guard, _root) = crate::test_core_lock().await;
        let (core, _rx) = PlayerCore::start(Some("noctune_diag_test"), false)
            .await
            .expect("start core");
        {
            let mut st = core.state.write();
            st.last_error = Some("HTTP 401 Authorization: OAuth y0_SecretTokenValue123".into());
            st.wave_active = true;
            st.wave_session_id = Some("sid-12345678-rest".into());
        }
        let mut last = None;
        for _ in 0..7 {
            last = Some(core.save_debug_report().expect("save report"));
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        let saved = last.expect("last saved");
        assert!(saved.path.is_file());
        assert!(saved.text.contains("[App]"));
        assert!(saved.text.contains("[Playback & Audio]"));
        assert!(saved.text.contains("[Wave & Queue]"));
        assert!(saved.text.contains("[Diagnostic Events]"));
        assert!(saved.text.contains("[Recent Logs]"));
        assert!(!saved.text.contains("y0_SecretTokenValue123"));
        assert!(saved.text.contains("sid-1234…"));

        let dir = saved.path.parent().expect("diagnostics dir");
        let count = std::fs::read_dir(dir)
            .expect("read dir")
            .flatten()
            .filter(|e| {
                let n = e.file_name().to_string_lossy().to_string();
                n.starts_with("noctune-debug-") && n.ends_with(".txt")
            })
            .count();
        assert_eq!(count, MAX_SAVED_REPORTS);
    }
}
