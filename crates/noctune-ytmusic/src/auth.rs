use std::collections::BTreeMap;
use std::io::{Read, Write};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use serde::{Deserialize, Serialize};

use crate::error::{Result, YtMusicError};
use crate::innertube::extract_sapisid_from_cookie;

pub const YT_AUTH_QR_PREFIX: &str = "noctune-ytauth://v1?d=";
const MAX_QR_DECOMPRESSED_BYTES: usize = 16 * 1024;

/// Strictly necessary YouTube Music session cookies for authenticated InnerTube calls.
/// Trimming unrelated browsing cookies keeps storage minimal and allows QR transfer to phones.
const ESSENTIAL_YT_COOKIES: &[&str] = &[
    "SAPISID",
    "__Secure-1PAPISID",
    "__Secure-3PAPISID",
    "SID",
    "__Secure-1PSID",
    "__Secure-3PSID",
    "HSID",
    "SSID",
    "APISID",
    "LOGIN_INFO",
    "SIDCC",
    "__Secure-1PSIDCC",
    "__Secure-3PSIDCC",
    "__Secure-1PSIDTS",
    "__Secure-3PSIDTS",
    "PREF",
    "SOCS",
    "CONSENT",
    "VISITOR_INFO1_LIVE",
    "YSC",
];

/// Even smaller subset specifically for QR transfer so the QR matrix stays easily scannable.
const QR_ESSENTIAL_YT_COOKIES: &[&str] = &[
    "SAPISID",
    "__Secure-1PAPISID",
    "__Secure-3PAPISID",
    "SID",
    "__Secure-1PSID",
    "__Secure-3PSID",
    "HSID",
    "SSID",
    "APISID",
    "LOGIN_INFO",
    "SIDCC",
    "__Secure-1PSIDCC",
    "__Secure-3PSIDCC",
    "__Secure-1PSIDTS",
    "__Secure-3PSIDTS",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedYtAuth {
    pub cookie_header: String,
    pub oauth_token: Option<String>,
}

/// Filter a raw Cookie header down to the essential YouTube Music authentication cookies.
pub fn compact_yt_cookie_header(raw: &str) -> String {
    filter_cookie_header(raw, ESSENTIAL_YT_COOKIES)
}

fn compact_qr_cookie_header(raw: &str) -> String {
    filter_cookie_header(raw, QR_ESSENTIAL_YT_COOKIES)
}

fn has_ascii_control(s: &str) -> bool {
    s.bytes().any(|b| b < 0x20 || b == 0x7f)
}

fn has_yt_auth_cookie(compact_cookie: &str) -> bool {
    if extract_sapisid_from_cookie(compact_cookie).is_some() {
        return true;
    }
    compact_cookie.split(';').any(|part| {
        let Some((name, val)) = part.trim().split_once('=') else {
            return false;
        };
        let key = name.trim();
        let value = val.trim();
        !value.is_empty() && QR_ESSENTIAL_YT_COOKIES.contains(&key)
    })
}

fn is_youtube_domain(domain: &str) -> bool {
    domain == "youtube.com" || domain.ends_with(".youtube.com")
}

fn filter_cookie_header(raw: &str, allowlist: &[&str]) -> String {
    let mut map: BTreeMap<&str, String> = BTreeMap::new();
    for part in raw.split(';') {
        let Some((name, val)) = part.trim().split_once('=') else {
            continue;
        };
        let key = name.trim();
        let value = val.trim();
        if value.is_empty() || has_ascii_control(key) || has_ascii_control(value) {
            continue;
        }
        if let Some(&canonical) = allowlist.iter().find(|&&k| k == key) {
            map.insert(canonical, value.to_string());
        }
    }
    let mut out = Vec::with_capacity(map.len());
    for &key in allowlist {
        if let Some(val) = map.get(key) {
            out.push(format!("{key}={val}"));
        }
    }
    out.join("; ")
}

/// Encode a YouTube Music cookie session into a compact `noctune-ytauth://v1?d=...` URI
/// suitable for desktop-to-mobile QR scanning.
pub fn encode_yt_auth_qr_uri(cookie_header: &str) -> Result<String> {
    let compact = compact_qr_cookie_header(cookie_header);
    if extract_sapisid_from_cookie(&compact).is_none() {
        return Err(YtMusicError::Unauthorized(
            "Нет активной cookie-сессии YouTube Music для переноса по QR".into(),
        ));
    }
    let mut enc = DeflateEncoder::new(Vec::new(), Compression::best());
    enc.write_all(compact.as_bytes())
        .map_err(|e| YtMusicError::InnerTubeError(format!("QR deflate failed: {e}")))?;
    let compressed = enc
        .finish()
        .map_err(|e| YtMusicError::InnerTubeError(format!("QR deflate finish failed: {e}")))?;
    let b64 = URL_SAFE_NO_PAD.encode(&compressed);
    Ok(format!("{YT_AUTH_QR_PREFIX}{b64}"))
}

/// Decode a `noctune-ytauth://v1?d=...` transfer URI back into a YouTube Music cookie header.
pub fn decode_yt_auth_qr_uri(uri: &str) -> Option<String> {
    let trimmed = uri.trim();
    let payload = trimmed
        .strip_prefix(YT_AUTH_QR_PREFIX)
        .or_else(|| {
            let prefix_len = YT_AUTH_QR_PREFIX.len();
            if trimmed
                .get(..prefix_len)
                .is_some_and(|p| p.eq_ignore_ascii_case(YT_AUTH_QR_PREFIX))
            {
                trimmed.get(prefix_len..)
            } else {
                None
            }
        })?
        .trim();
    if payload.is_empty() || payload.len() > 8192 {
        return None;
    }
    let compressed = URL_SAFE_NO_PAD.decode(payload).ok()?;
    let decoder = DeflateDecoder::new(compressed.as_slice());
    let mut limited = decoder.take((MAX_QR_DECOMPRESSED_BYTES + 1) as u64);
    let mut raw = Vec::new();
    limited.read_to_end(&mut raw).ok()?;
    if raw.len() > MAX_QR_DECOMPRESSED_BYTES {
        return None;
    }
    let decoded = String::from_utf8(raw).ok()?;
    let compact = compact_yt_cookie_header(&decoded);
    extract_sapisid_from_cookie(&compact)?;
    Some(compact)
}

/// Flexible parser for user-pasted YouTube Music credentials.
/// Accepts:
/// 1. `noctune-ytauth://v1?d=...` QR transfer URI
/// 2. `Copy as cURL` from Chrome/Firefox/Zen DevTools (`-H 'cookie: ...'` or `-b '...'`)
/// 3. `Copy Request Headers` block (`cookie: ...` / `authorization: Bearer ...`)
/// 4. Netscape `cookies.txt` export
/// 5. `Bearer <oauth_token>`
/// 6. Raw `Cookie: SAPISID=...` or `SAPISID=...; SID=...`
pub fn parse_flexible_yt_auth(input: &str) -> Option<ParsedYtAuth> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }

    // 1. Transfer QR URI
    if let Some(cookie) = decode_yt_auth_qr_uri(trimmed) {
        return Some(ParsedYtAuth {
            cookie_header: cookie,
            oauth_token: None,
        });
    }

    // 2. Copy as cURL (bash / cmd / powershell)
    if (trimmed.starts_with("curl ")
        || trimmed.starts_with("curl\t")
        || trimmed.starts_with("curl.exe ")
        || trimmed.starts_with("curl.exe\t"))
        && let Some(cookie) = extract_cookie_from_curl(trimmed)
    {
        let compact = compact_yt_cookie_header(&cookie);
        if has_yt_auth_cookie(&compact) {
            return Some(ParsedYtAuth {
                cookie_header: compact,
                oauth_token: None,
            });
        }
    }

    // 3. Netscape cookies.txt (tab-separated 7 columns)
    if looks_like_netscape_cookies(trimmed) {
        let cookie = parse_netscape_cookies_str(trimmed);
        if !cookie.is_empty() {
            return Some(ParsedYtAuth {
                cookie_header: cookie,
                oauth_token: None,
            });
        }
    }

    // 4. Multi-line HTTP request headers block
    if trimmed.contains('\n') {
        let mut found_cookie: Option<String> = None;
        let mut found_bearer: Option<String> = None;
        for line in trimmed.lines() {
            let l = line.trim();
            if let Some((k, v)) = l.split_once(':') {
                let key = k.trim();
                let val = v.trim();
                if key.eq_ignore_ascii_case("cookie") && !val.is_empty() {
                    found_cookie = Some(val.to_string());
                } else if key.eq_ignore_ascii_case("authorization")
                    && let Some(tok) = strip_bearer_prefix(val)
                {
                    found_bearer = Some(tok.to_string());
                }
            }
        }
        if found_cookie.is_some() || found_bearer.is_some() {
            let cookie = found_cookie
                .map(|c| compact_yt_cookie_header(&c))
                .filter(|c| has_yt_auth_cookie(c))
                .unwrap_or_default();
            if !cookie.is_empty() || found_bearer.is_some() {
                return Some(ParsedYtAuth {
                    cookie_header: cookie,
                    oauth_token: found_bearer,
                });
            }
        }
    }

    // 5. Direct Bearer token
    if let Some(tok) = strip_bearer_prefix(trimmed) {
        return Some(ParsedYtAuth {
            cookie_header: String::new(),
            oauth_token: Some(tok.to_string()),
        });
    }

    // 6. Direct Cookie header / raw cookie pairs
    let stripped = strip_cookie_prefix(trimmed).unwrap_or(trimmed).trim();
    if stripped.contains('=') {
        let compact = compact_yt_cookie_header(stripped);
        if has_yt_auth_cookie(&compact) {
            return Some(ParsedYtAuth {
                cookie_header: compact,
                oauth_token: None,
            });
        }
    }

    None
}

fn strip_cookie_prefix(s: &str) -> Option<&str> {
    let trimmed = s.trim();
    if trimmed
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("cookie:"))
    {
        return trimmed.get(7..).map(str::trim);
    }
    None
}

fn strip_bearer_prefix(s: &str) -> Option<&str> {
    let trimmed = s.trim();
    if trimmed
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("bearer "))
    {
        let tok = trimmed.get(7..)?.trim();
        if !tok.is_empty() && !has_ascii_control(tok) {
            return Some(tok);
        }
    }
    None
}

fn extract_cookie_header_value(val: &str) -> Option<String> {
    let (k, v) = val.split_once(':')?;
    if k.trim().eq_ignore_ascii_case("cookie") {
        let c = v.trim();
        if !c.is_empty() {
            return Some(c.to_string());
        }
    }
    None
}

fn extract_cookie_from_curl(raw: &str) -> Option<String> {
    let is_cmd = raw.starts_with("curl.exe ")
        || raw.starts_with("curl.exe\t")
        || raw.contains("^\r\n")
        || raw.contains("^\n");

    // Normalize Windows cmd `^` and POSIX `\` line continuations
    let normalized = if is_cmd {
        raw.replace("^\r\n", " ").replace("^\n", " ")
    } else {
        raw.replace("\\\r\n", " ").replace("\\\n", " ")
    };

    // Shell-like token scanner preserving quoted argument values (POSIX bash / ANSI-C / cmd.exe)
    let tokens = shell_split_loose(&normalized, is_cmd);
    let mut i = 0;
    while i < tokens.len() {
        let tok = tokens[i].as_str();
        if matches!(tok, "-H" | "--header") {
            if let Some(val) = tokens.get(i + 1)
                && let Some(c) = extract_cookie_header_value(val)
            {
                return Some(c);
            }
            i += 2;
            continue;
        }
        if let Some(val) = tok
            .strip_prefix("--header=")
            .or_else(|| tok.strip_prefix("-H"))
            && let Some(c) = extract_cookie_header_value(val)
        {
            return Some(c);
        }
        if matches!(tok, "-b" | "--cookie") {
            if let Some(val) = tokens.get(i + 1) {
                let c = val.trim();
                let compact = compact_yt_cookie_header(c);
                if c.contains('=') && has_yt_auth_cookie(&compact) {
                    return Some(c.to_string());
                }
            }
            i += 2;
            continue;
        }
        if let Some(val) = tok
            .strip_prefix("--cookie=")
            .or_else(|| tok.strip_prefix("-b"))
        {
            let c = val.trim();
            let compact = compact_yt_cookie_header(c);
            if c.contains('=') && has_yt_auth_cookie(&compact) {
                return Some(c.to_string());
            }
        }
        i += 1;
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum QuoteMode {
    Single,
    Double,
    AnsiC,
}

fn parse_hex_escape(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
    max_digits: usize,
) -> Option<char> {
    let mut val: u32 = 0;
    let mut count = 0;
    while count < max_digits {
        let Some(&next) = chars.peek() else {
            break;
        };
        let Some(digit) = next.to_digit(16) else {
            break;
        };
        chars.next();
        val = val.saturating_mul(16).saturating_add(digit);
        count += 1;
    }
    if count == 0 {
        None
    } else {
        char::from_u32(val)
    }
}

fn parse_octal_escape(
    first: char,
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
) -> Option<char> {
    let mut val = first.to_digit(8)?;
    for _ in 0..2 {
        let Some(&next) = chars.peek() else {
            break;
        };
        let Some(digit) = next.to_digit(8) else {
            break;
        };
        chars.next();
        val = val.saturating_mul(8).saturating_add(digit);
    }
    char::from_u32(val & 0xff)
}

fn shell_split_loose(s: &str, is_cmd: bool) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut has_token = false;
    let mut quote: Option<QuoteMode> = None;
    let mut chars = s.chars().peekable();
    while let Some(ch) = chars.next() {
        match quote {
            Some(QuoteMode::Single) => {
                if ch == '\'' {
                    quote = None;
                } else {
                    cur.push(ch);
                }
            }
            Some(QuoteMode::Double) => {
                if ch == '"' {
                    quote = None;
                } else if is_cmd && ch == '^' {
                    if let Some(&next) = chars.peek() {
                        if next == '"' {
                            chars.next();
                            quote = None;
                        } else if next == '\\' {
                            chars.next();
                            if let Some(&after_slash) = chars.peek()
                                && after_slash == '^'
                            {
                                let mut lookahead = chars.clone();
                                lookahead.next();
                                if lookahead.next() == Some('"') {
                                    chars.next();
                                    chars.next();
                                    cur.push('"');
                                    continue;
                                }
                            }
                            cur.push('\\');
                        } else {
                            chars.next();
                            cur.push(next);
                        }
                    } else {
                        cur.push(ch);
                    }
                } else if ch == '\\' {
                    if let Some(&next) = chars.peek() {
                        if matches!(next, '"' | '\\' | '$' | '`') {
                            chars.next();
                            cur.push(next);
                        } else {
                            cur.push('\\');
                        }
                    } else {
                        cur.push('\\');
                    }
                } else {
                    cur.push(ch);
                }
            }
            Some(QuoteMode::AnsiC) => {
                if ch == '\'' {
                    quote = None;
                } else if ch == '\\' {
                    if let Some(next) = chars.next() {
                        match next {
                            'n' => cur.push('\n'),
                            'r' => cur.push('\r'),
                            't' => cur.push('\t'),
                            'b' => cur.push('\x08'),
                            'f' => cur.push('\x0c'),
                            'v' => cur.push('\x0b'),
                            'a' => cur.push('\x07'),
                            'e' | 'E' => cur.push('\x1b'),
                            '\\' => cur.push('\\'),
                            '\'' => cur.push('\''),
                            '"' => cur.push('"'),
                            '?' => cur.push('?'),
                            'x' => {
                                if let Some(c) = parse_hex_escape(&mut chars, 2) {
                                    cur.push(c);
                                } else {
                                    cur.push('\\');
                                    cur.push('x');
                                }
                            }
                            'u' => {
                                if let Some(c) = parse_hex_escape(&mut chars, 4) {
                                    cur.push(c);
                                } else {
                                    cur.push('\\');
                                    cur.push('u');
                                }
                            }
                            'U' => {
                                if let Some(c) = parse_hex_escape(&mut chars, 8) {
                                    cur.push(c);
                                } else {
                                    cur.push('\\');
                                    cur.push('U');
                                }
                            }
                            d @ '0'..='7' => {
                                if let Some(c) = parse_octal_escape(d, &mut chars) {
                                    cur.push(c);
                                } else {
                                    cur.push('\\');
                                    cur.push(d);
                                }
                            }
                            other => {
                                cur.push('\\');
                                cur.push(other);
                            }
                        }
                    } else {
                        cur.push('\\');
                    }
                } else {
                    cur.push(ch);
                }
            }
            None => match ch {
                '\'' => {
                    has_token = true;
                    quote = Some(QuoteMode::Single);
                }
                '"' => {
                    has_token = true;
                    quote = Some(QuoteMode::Double);
                }
                '$' if !is_cmd && chars.peek() == Some(&'\'') => {
                    chars.next();
                    has_token = true;
                    quote = Some(QuoteMode::AnsiC);
                }
                '\\' if !is_cmd => {
                    has_token = true;
                    if let Some(next) = chars.next() {
                        cur.push(next);
                    }
                }
                '^' if is_cmd => {
                    has_token = true;
                    if let Some(next) = chars.next() {
                        if next == '"' {
                            quote = Some(QuoteMode::Double);
                        } else {
                            cur.push(next);
                        }
                    }
                }
                c if c.is_whitespace() => {
                    if has_token {
                        out.push(std::mem::take(&mut cur));
                        has_token = false;
                    }
                }
                _ => {
                    has_token = true;
                    cur.push(ch);
                }
            },
        }
    }
    if has_token {
        out.push(cur);
    }
    out
}

fn looks_like_netscape_cookies(s: &str) -> bool {
    if s.contains("# Netscape HTTP Cookie File") || s.contains("# HTTP Cookie File") {
        return true;
    }
    s.lines()
        .filter(|l| {
            let t = l.trim();
            !t.is_empty() && !t.starts_with('#')
        })
        .take(5)
        .any(|l| l.split('\t').count() >= 7)
}

pub fn parse_netscape_cookies_str(raw: &str) -> String {
    let now = chrono::Utc::now().timestamp();
    let mut pairs: BTreeMap<String, String> = BTreeMap::new();
    for line in raw.lines() {
        let t = line.trim();
        if t.is_empty() || (t.starts_with('#') && !t.starts_with("#HttpOnly_")) {
            continue;
        }
        let clean_line = t.strip_prefix("#HttpOnly_").unwrap_or(t);
        let cols: Vec<&str> = clean_line.split('\t').collect();
        if cols.len() < 7 {
            continue;
        }
        let domain = cols[0].trim().to_ascii_lowercase();
        if !is_youtube_domain(&domain) {
            continue;
        }
        if let Ok(exp) = cols[4].trim().parse::<i64>()
            && exp > 0
            && exp < now
        {
            continue;
        }
        let name = cols[5].trim();
        let value = cols[6].trim();
        if !name.is_empty()
            && !value.is_empty()
            && !has_ascii_control(name)
            && !has_ascii_control(value)
            && !name.contains(';')
            && !value.contains(';')
        {
            pairs.insert(name.to_string(), value.to_string());
        }
    }
    let joined = pairs
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ");
    compact_yt_cookie_header(&joined)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserKind {
    Zen,
    Firefox,
    LibreWolf,
    Floorp,
    Brave,
    Chrome,
    Chromium,
    Edge,
    Vivaldi,
    Opera,
    Safari,
}

impl BrowserKind {
    pub const ALL: &'static [BrowserKind] = &[
        Self::Zen,
        Self::Firefox,
        Self::Brave,
        Self::Chrome,
        Self::Chromium,
        Self::Edge,
        Self::Vivaldi,
        Self::LibreWolf,
        Self::Floorp,
        Self::Opera,
        Self::Safari,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Zen => "Zen",
            Self::Firefox => "Firefox",
            Self::LibreWolf => "LibreWolf",
            Self::Floorp => "Floorp",
            Self::Brave => "Brave",
            Self::Chrome => "Chrome",
            Self::Chromium => "Chromium",
            Self::Edge => "Edge",
            Self::Vivaldi => "Vivaldi",
            Self::Opera => "Opera",
            Self::Safari => "Safari",
        }
    }

    pub const fn ytdlp_name(self) -> Option<&'static str> {
        match self {
            Self::Firefox => Some("firefox"),
            Self::Brave => Some("brave"),
            Self::Chrome => Some("chrome"),
            Self::Chromium => Some("chromium"),
            Self::Edge => Some("edge"),
            Self::Vivaldi => Some("vivaldi"),
            Self::Opera => Some("opera"),
            Self::Safari => Some("safari"),
            Self::Zen | Self::LibreWolf | Self::Floorp => None,
        }
    }

    pub const fn is_gecko(self) -> bool {
        matches!(
            self,
            Self::Zen | Self::Firefox | Self::LibreWolf | Self::Floorp
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectedBrowser {
    pub kind: BrowserKind,
    pub label: String,
    pub profile_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserCookieCandidate {
    pub browser: BrowserKind,
    pub profile_name: String,
    pub cookie_header: String,
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod desktop_browser {
    use super::*;
    use std::path::{Path, PathBuf};

    fn browser_profile_roots(kind: BrowserKind) -> Vec<PathBuf> {
        let mut roots = Vec::new();
        let home = dirs::home_dir();
        let config = dirs::config_dir();
        let data_local = dirs::data_local_dir();

        #[cfg(target_os = "linux")]
        {
            if let Some(h) = &home {
                match kind {
                    BrowserKind::Zen => {
                        roots.push(h.join(".zen"));
                        roots.push(h.join(".var/app/app.zen_browser.zen/.zen"));
                    }
                    BrowserKind::Firefox => {
                        roots.push(h.join(".mozilla/firefox"));
                        roots.push(h.join(".var/app/org.mozilla.firefox/.mozilla/firefox"));
                        roots.push(h.join("snap/firefox/common/.mozilla/firefox"));
                    }
                    BrowserKind::LibreWolf => {
                        roots.push(h.join(".librewolf"));
                        roots.push(h.join(".var/app/io.gitlab.librewolf-community/.librewolf"));
                    }
                    BrowserKind::Floorp => {
                        roots.push(h.join(".floorp"));
                    }
                    BrowserKind::Brave => {
                        if let Some(c) = &config {
                            roots.push(c.join("BraveSoftware/Brave-Browser"));
                        }
                        roots.push(h.join(".var/app/com.brave.Browser/config/BraveSoftware/Brave-Browser"));
                    }
                    BrowserKind::Chrome => {
                        if let Some(c) = &config {
                            roots.push(c.join("google-chrome"));
                        }
                    }
                    BrowserKind::Chromium => {
                        if let Some(c) = &config {
                            roots.push(c.join("chromium"));
                        }
                    }
                    BrowserKind::Edge => {
                        if let Some(c) = &config {
                            roots.push(c.join("microsoft-edge"));
                        }
                    }
                    BrowserKind::Vivaldi => {
                        if let Some(c) = &config {
                            roots.push(c.join("vivaldi"));
                        }
                    }
                    BrowserKind::Opera => {
                        if let Some(c) = &config {
                            roots.push(c.join("opera"));
                        }
                    }
                    BrowserKind::Safari => {}
                }
            }
            let _ = data_local;
        }

        #[cfg(target_os = "macos")]
        {
            if let Some(h) = &home {
                let app_sup = h.join("Library/Application Support");
                match kind {
                    BrowserKind::Zen => roots.push(app_sup.join("zen/Profiles")),
                    BrowserKind::Firefox => roots.push(app_sup.join("Firefox/Profiles")),
                    BrowserKind::LibreWolf => roots.push(app_sup.join("LibreWolf/Profiles")),
                    BrowserKind::Floorp => roots.push(app_sup.join("Floorp/Profiles")),
                    BrowserKind::Brave => roots.push(app_sup.join("BraveSoftware/Brave-Browser")),
                    BrowserKind::Chrome => roots.push(app_sup.join("Google/Chrome")),
                    BrowserKind::Chromium => roots.push(app_sup.join("Chromium")),
                    BrowserKind::Edge => roots.push(app_sup.join("Microsoft Edge")),
                    BrowserKind::Vivaldi => roots.push(app_sup.join("Vivaldi")),
                    BrowserKind::Opera => roots.push(app_sup.join("com.operasoftware.Opera")),
                    BrowserKind::Safari => {
                        roots.push(h.join("Library/Containers/com.apple.Safari/Data/Library/Cookies"));
                    }
                }
            }
            let _ = (config, data_local);
        }

        #[cfg(target_os = "windows")]
        {
            let roaming = dirs::config_dir();
            match kind {
                BrowserKind::Zen => {
                    if let Some(r) = &roaming {
                        roots.push(r.join("zen\\Profiles"));
                    }
                }
                BrowserKind::Firefox => {
                    if let Some(r) = &roaming {
                        roots.push(r.join("Mozilla\\Firefox\\Profiles"));
                    }
                }
                BrowserKind::LibreWolf => {
                    if let Some(r) = &roaming {
                        roots.push(r.join("librewolf\\Profiles"));
                    }
                }
                BrowserKind::Floorp => {
                    if let Some(r) = &roaming {
                        roots.push(r.join("Floorp\\Profiles"));
                    }
                }
                BrowserKind::Brave => {
                    if let Some(l) = &data_local {
                        roots.push(l.join("BraveSoftware\\Brave-Browser\\User Data"));
                    }
                }
                BrowserKind::Chrome => {
                    if let Some(l) = &data_local {
                        roots.push(l.join("Google\\Chrome\\User Data"));
                    }
                }
                BrowserKind::Chromium => {
                    if let Some(l) = &data_local {
                        roots.push(l.join("Chromium\\User Data"));
                    }
                }
                BrowserKind::Edge => {
                    if let Some(l) = &data_local {
                        roots.push(l.join("Microsoft\\Edge\\User Data"));
                    }
                }
                BrowserKind::Vivaldi => {
                    if let Some(l) = &data_local {
                        roots.push(l.join("Vivaldi\\User Data"));
                    }
                }
                BrowserKind::Opera => {
                    if let Some(r) = &roaming {
                        roots.push(r.join("Opera Software\\Opera Stable"));
                    }
                }
                BrowserKind::Safari => {}
            }
            let _ = (home, config);
        }

        roots
    }

    fn discover_gecko_cookie_dbs(kind: BrowserKind) -> Vec<(String, PathBuf)> {
        let mut found = Vec::new();
        for root in browser_profile_roots(kind) {
            if !root.is_dir() {
                continue;
            }
            let direct = root.join("cookies.sqlite");
            if direct.is_file() {
                let name = root
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("default")
                    .to_string();
                found.push((name, direct));
            }
            if let Ok(entries) = std::fs::read_dir(&root) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_dir() {
                        let db = p.join("cookies.sqlite");
                        if db.is_file() {
                            let name = p
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("profile")
                                .to_string();
                            found.push((name, db));
                        }
                    }
                }
            }
        }
        // Prefer most recently modified cookie DB first so active profile wins quickly
        found.sort_by(|a, b| {
            let ma = std::fs::metadata(&a.1).and_then(|m| m.modified()).ok();
            let mb = std::fs::metadata(&b.1).and_then(|m| m.modified()).ok();
            mb.cmp(&ma)
        });
        found
    }

    fn discover_chromium_profiles(kind: BrowserKind) -> Vec<(String, PathBuf)> {
        let mut found = Vec::new();
        for root in browser_profile_roots(kind) {
            if !root.is_dir() {
                continue;
            }
            if kind == BrowserKind::Safari {
                let f = root.join("Cookies.binarycookies");
                if f.is_file() {
                    found.push(("Default".to_string(), f));
                }
                continue;
            }
            for sub in ["Cookies", "Network/Cookies"] {
                let direct = root.join(sub);
                if direct.is_file() {
                    found.push(("Default".to_string(), direct));
                    break;
                }
            }
            if let Ok(entries) = std::fs::read_dir(&root) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if !p.is_dir() {
                        continue;
                    }
                    let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
                        continue;
                    };
                    if name != "Default" && !name.starts_with("Profile ") {
                        continue;
                    }
                    for sub in ["Cookies", "Network/Cookies"] {
                        let db = p.join(sub);
                        if db.is_file() {
                            found.push((name.to_string(), db));
                            break;
                        }
                    }
                }
            }
        }
        found.sort_by(|a, b| {
            let ma = std::fs::metadata(&a.1).and_then(|m| m.modified()).ok();
            let mb = std::fs::metadata(&b.1).and_then(|m| m.modified()).ok();
            mb.cmp(&ma)
        });
        found
    }

    pub fn detect_installed_browsers() -> Vec<DetectedBrowser> {
        let mut out = Vec::new();
        for &kind in BrowserKind::ALL {
            let count = if kind.is_gecko() {
                discover_gecko_cookie_dbs(kind).len()
            } else {
                discover_chromium_profiles(kind).len()
            };
            if count > 0 {
                out.push(DetectedBrowser {
                    kind,
                    label: kind.label().to_string(),
                    profile_count: count,
                });
            }
        }
        out
    }

    /// Read YouTube cookie candidates from a Firefox/Zen `cookies.sqlite` database.
    /// Copies the SQLite file (+ `-wal` / `-shm`) into a private temp directory so
    /// running browsers never cause `SQLITE_BUSY` locks.
    pub fn extract_gecko_candidates_from_sqlite(
        db_path: &Path,
        browser: BrowserKind,
        profile_name: &str,
    ) -> Vec<BrowserCookieCandidate> {
        let tmp_dir = std::env::temp_dir().join(format!("noctune-ytcookie-{}", uuid::Uuid::new_v4()));
        if std::fs::create_dir_all(&tmp_dir).is_err() {
            return Vec::new();
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp_dir, std::fs::Permissions::from_mode(0o700));
        }

        let dst_db = tmp_dir.join("cookies.sqlite");
        let copy_ok = std::fs::copy(db_path, &dst_db).is_ok();
        if copy_ok {
            for suffix in ["-wal", "-shm"] {
                let mut src_os = db_path.as_os_str().to_os_string();
                src_os.push(suffix);
                let src_side = PathBuf::from(src_os);
                if src_side.is_file() {
                    let mut dst_os = dst_db.as_os_str().to_os_string();
                    dst_os.push(suffix);
                    let _ = std::fs::copy(src_side, PathBuf::from(dst_os));
                }
            }
        }

        let mut candidates = Vec::new();
        if copy_ok
            && let Ok(conn) = rusqlite::Connection::open_with_flags(
                &dst_db,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
        {
            let now = chrono::Utc::now().timestamp();
            let query = "SELECT name, value, originAttributes FROM moz_cookies \
                         WHERE (LOWER(host) = 'youtube.com' OR LOWER(host) LIKE '%.youtube.com') \
                           AND (expiry = 0 OR expiry > ?1) \
                         ORDER BY lastAccessed ASC";
            if let Ok(mut stmt) = conn.prepare(query)
                && let Ok(rows) = stmt.query_map([now], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2).unwrap_or_default(),
                    ))
                })
            {
                let mut by_container: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
                for row in rows.flatten() {
                    let (name, val, oa) = row;
                    if !name.is_empty()
                        && !val.is_empty()
                        && !has_ascii_control(&name)
                        && !has_ascii_control(&val)
                        && !name.contains(';')
                        && !val.contains(';')
                    {
                        by_container.entry(oa).or_default().insert(name, val);
                    }
                }
                for (oa, map) in by_container {
                    let raw_joined = map
                        .into_iter()
                        .map(|(k, v)| format!("{k}={v}"))
                        .collect::<Vec<_>>()
                        .join("; ");
                    let compact = compact_yt_cookie_header(&raw_joined);
                    if extract_sapisid_from_cookie(&compact).is_some() {
                        let label = if oa.is_empty() {
                            profile_name.to_string()
                        } else {
                            format!("{profile_name} ({oa})")
                        };
                        candidates.push(BrowserCookieCandidate {
                            browser,
                            profile_name: label,
                            cookie_header: compact,
                        });
                    }
                }
            }
        }

        let _ = std::fs::remove_dir_all(&tmp_dir);
        candidates
    }

    fn chromium_profile_dir_from_cookie_db(db_path: &Path) -> Option<PathBuf> {
        let parent = db_path.parent()?;
        if parent
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("Network"))
        {
            parent.parent().map(Path::to_path_buf)
        } else {
            Some(parent.to_path_buf())
        }
    }

    struct TempCookieDirGuard(Option<PathBuf>);

    impl Drop for TempCookieDirGuard {
        fn drop(&mut self) {
            if let Some(dir) = self.0.take() {
                let _ = std::fs::remove_dir_all(dir);
            }
        }
    }

    async fn extract_via_ytdlp_browser(
        browser: BrowserKind,
        profile_name: &str,
        db_path: &Path,
    ) -> Option<BrowserCookieCandidate> {
        let ytdlp_browser = browser.ytdlp_name()?;
        let tmp_dir =
            std::env::temp_dir().join(format!("noctune-ytdlp-ck-{}", uuid::Uuid::new_v4()));
        let tmp_dir_create = tmp_dir.clone();
        let created = tokio::task::spawn_blocking(move || -> bool {
            if std::fs::create_dir_all(&tmp_dir_create).is_err() {
                return false;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(
                    &tmp_dir_create,
                    std::fs::Permissions::from_mode(0o700),
                );
            }
            true
        })
        .await
        .unwrap_or(false);
        if !created {
            return None;
        }
        let mut dir_guard = TempCookieDirGuard(Some(tmp_dir.clone()));
        let out_file = tmp_dir.join("cookies.txt");

        let spec = if browser == BrowserKind::Safari {
            ytdlp_browser.to_string()
        } else if let Some(profile_dir) = chromium_profile_dir_from_cookie_db(db_path)
            && let Some(dir_str) = profile_dir.to_str()
            && !dir_str.is_empty()
        {
            format!("{ytdlp_browser}:{dir_str}")
        } else if profile_name.is_empty() {
            ytdlp_browser.to_string()
        } else {
            format!("{ytdlp_browser}:{profile_name}")
        };

        let mut cmd = tokio::process::Command::new("yt-dlp");
        cmd.arg("--no-warnings")
            .arg("--ignore-errors")
            .arg("--simulate")
            .arg("--no-playlist")
            .arg("--cookies-from-browser")
            .arg(&spec)
            .arg("--cookies")
            .arg(&out_file)
            // Non-network target so yt-dlp dumps local cookies immediately without contacting YouTube.
            .arg("about:blank")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);

        if let Ok(mut child) = cmd.spawn()
            && tokio::time::timeout(std::time::Duration::from_secs(12), child.wait())
                .await
                .is_err()
        {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }

        let tmp_dir_cleanup = dir_guard.0.take();
        let profile_name_owned = profile_name.to_string();
        tokio::task::spawn_blocking(move || {
            let result = std::fs::read_to_string(&out_file).ok().and_then(|raw| {
                let compact = parse_netscape_cookies_str(&raw);
                extract_sapisid_from_cookie(&compact)?;
                Some(BrowserCookieCandidate {
                    browser,
                    profile_name: profile_name_owned,
                    cookie_header: compact,
                })
            });
            if let Some(dir) = tmp_dir_cleanup {
                let _ = std::fs::remove_dir_all(dir);
            }
            result
        })
        .await
        .ok()
        .flatten()
    }

    /// Extract candidate YouTube Music cookie sessions from the requested browser
    /// (or across all detected browsers when `kind` is `None`).
    pub async fn extract_browser_candidates(
        kind: Option<BrowserKind>,
        _proxy_url: Option<&str>,
    ) -> Vec<BrowserCookieCandidate> {
        let discovered = tokio::task::spawn_blocking(move || {
            let targets: Vec<BrowserKind> = match kind {
                Some(k) => vec![k],
                None => detect_installed_browsers()
                    .into_iter()
                    .map(|b| b.kind)
                    .collect(),
            };

            let mut gecko_out = Vec::new();
            let mut chromium_profiles = Vec::new();
            for browser in targets {
                if browser.is_gecko() {
                    for (profile_name, db_path) in discover_gecko_cookie_dbs(browser) {
                        gecko_out.extend(extract_gecko_candidates_from_sqlite(
                            &db_path,
                            browser,
                            &profile_name,
                        ));
                    }
                } else {
                    for (profile_name, db_path) in discover_chromium_profiles(browser) {
                        chromium_profiles.push((browser, profile_name, db_path));
                    }
                }
            }
            (gecko_out, chromium_profiles)
        })
        .await;

        let Ok((mut out, chromium_profiles)) = discovered else {
            return Vec::new();
        };

        for (browser, profile_name, db_path) in chromium_profiles {
            if let Some(cand) = extract_via_ytdlp_browser(browser, &profile_name, &db_path).await {
                out.push(cand);
            }
        }
        out
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub use desktop_browser::{
    detect_installed_browsers, extract_browser_candidates, extract_gecko_candidates_from_sqlite,
};

#[cfg(any(target_os = "android", target_os = "ios"))]
pub fn detect_installed_browsers() -> Vec<DetectedBrowser> {
    Vec::new()
}

#[cfg(any(target_os = "android", target_os = "ios"))]
pub async fn extract_browser_candidates(
    _kind: Option<BrowserKind>,
    _proxy_url: Option<&str>,
) -> Vec<BrowserCookieCandidate> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_uri_roundtrips_and_strips_non_essential_cookies() {
        let raw = "SID=sid123; SAPISID=sapi456; __Secure-3PAPISID=s3p789; RANDOM_TRACKER=junk_value_xyz";
        let uri = encode_yt_auth_qr_uri(raw).expect("encode");
        assert!(uri.starts_with(YT_AUTH_QR_PREFIX));
        assert!(uri.len() < 200);
        let decoded = decode_yt_auth_qr_uri(&uri).expect("decode");
        assert!(decoded.contains("SAPISID=sapi456"));
        assert!(decoded.contains("SID=sid123"));
        assert!(decoded.contains("__Secure-3PAPISID=s3p789"));
        assert!(!decoded.contains("RANDOM_TRACKER"));
    }

    #[test]
    fn parse_flexible_yt_auth_supports_curl_headers_netscape_and_qr() {
        let curl = "curl 'https://music.youtube.com/youtubei/v1/browse' \\\n  -H 'accept: */*' \\\n  -H 'cookie: SID=aaa; SAPISID=bbb; UNUSED=1' \\\n  --compressed";
        let parsed = parse_flexible_yt_auth(curl).expect("curl");
        assert!(parsed.cookie_header.contains("SAPISID=bbb"));
        assert!(parsed.cookie_header.contains("SID=aaa"));
        assert!(!parsed.cookie_header.contains("UNUSED"));

        let headers = "Host: music.youtube.com\ncookie: __Secure-3PAPISID=ccc; SID=ddd\nOrigin: https://music.youtube.com";
        let parsed_hdr = parse_flexible_yt_auth(headers).expect("headers");
        assert!(parsed_hdr.cookie_header.contains("__Secure-3PAPISID=ccc"));

        let netscape = "# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\teee\n.youtube.com\tTRUE\t/\tTRUE\t0\tSID\tfff\n.example.com\tTRUE\t/\tFALSE\t0\tSAPISID\twrong\n";
        let parsed_ns = parse_flexible_yt_auth(netscape).expect("netscape");
        assert!(parsed_ns.cookie_header.contains("SAPISID=eee"));
        assert!(parsed_ns.cookie_header.contains("SID=fff"));
        assert!(!parsed_ns.cookie_header.contains("wrong"));

        let qr_uri = encode_yt_auth_qr_uri("SAPISID=qr_sid; SID=qr_1").expect("qr");
        let parsed_qr = parse_flexible_yt_auth(&qr_uri).expect("qr parse");
        assert!(parsed_qr.cookie_header.contains("SAPISID=qr_sid"));
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn gecko_sqlite_extractor_filters_expired_and_splits_containers() {
        let dir = std::env::temp_dir().join(format!("noctune-gecko-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("cookies.sqlite");
        {
            let conn = rusqlite::Connection::open(&db).unwrap();
            conn.execute_batch(
                "CREATE TABLE moz_cookies (
                    id INTEGER PRIMARY KEY,
                    originAttributes TEXT NOT NULL DEFAULT '',
                    name TEXT,
                    value TEXT,
                    host TEXT,
                    expiry INTEGER,
                    lastAccessed INTEGER
                );",
            )
            .unwrap();
            let future = chrono::Utc::now().timestamp() + 86_400;
            conn.execute(
                "INSERT INTO moz_cookies (originAttributes, name, value, host, expiry, lastAccessed) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params!["", "SAPISID", "fresh_sapi", ".youtube.com", future, 200],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO moz_cookies (originAttributes, name, value, host, expiry, lastAccessed) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params!["", "SID", "fresh_sid", ".youtube.com", future, 200],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO moz_cookies (originAttributes, name, value, host, expiry, lastAccessed) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params!["", "SAPISID", "expired_sapi", ".youtube.com", 100, 300],
            )
            .unwrap();
        }
        let cands = extract_gecko_candidates_from_sqlite(&db, BrowserKind::Zen, "main");
        assert_eq!(cands.len(), 1);
        assert!(cands[0].cookie_header.contains("SAPISID=fresh_sapi"));
        assert!(!cands[0].cookie_header.contains("expired_sapi"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_flexible_yt_auth_rejects_arbitrary_kv_and_strips_cookie_case_insensitively() {
        assert!(parse_flexible_yt_auth("https://music.youtube.com/watch?v=abc123").is_none());
        assert!(parse_flexible_yt_auth("foo=bar; baz=qux").is_none());
        assert!(parse_flexible_yt_auth("PREF=tz=UTC; VISITOR_INFO1_LIVE=xyz").is_none());
        assert!(parse_flexible_yt_auth("curl 'https://music.youtube.com/watch?v=abc'").is_none());

        let parsed = parse_flexible_yt_auth("COOKIE: SAPISID=sapi_ci; SID=sid_ci")
            .expect("uppercase COOKIE prefix");
        assert_eq!(parsed.cookie_header, "SAPISID=sapi_ci; SID=sid_ci");

        let psid = parse_flexible_yt_auth("CoOkIe: __Secure-1PSID=psid_val")
            .expect("mixed case cookie prefix with PSID");
        assert_eq!(psid.cookie_header, "__Secure-1PSID=psid_val");
    }

    #[test]
    fn curl_parser_supports_ansi_c_apostrophes_attached_flags_and_cmd_quotes() {
        let ansi = "curl 'https://music.youtube.com/youtubei/v1/browse' -H $'cookie: SAPISID=a1; SID=s1\\x3b __Secure-3PAPISID=p3'";
        let parsed_ansi = parse_flexible_yt_auth(ansi).expect("ansi-c curl");
        assert!(parsed_ansi.cookie_header.contains("SAPISID=a1"));
        assert!(parsed_ansi.cookie_header.contains("SID=s1"));
        assert!(parsed_ansi.cookie_header.contains("__Secure-3PAPISID=p3"));

        let apostrophe = "curl 'https://music.youtube.com/' -H 'user-agent: foo'\\''s bar' -H 'cookie: SAPISID=ap1; SID=ap2'";
        let parsed_ap = parse_flexible_yt_auth(apostrophe).expect("apostrophe curl");
        assert!(parsed_ap.cookie_header.contains("SAPISID=ap1"));
        assert!(parsed_ap.cookie_header.contains("SID=ap2"));

        let attached_h = "curl 'https://music.youtube.com/' -H'cookie: SAPISID=ah1; SID=ah2'";
        let parsed_ah = parse_flexible_yt_auth(attached_h).expect("attached -H");
        assert!(parsed_ah.cookie_header.contains("SAPISID=ah1"));

        let attached_b = "curl 'https://music.youtube.com/' -b'SAPISID=ab1; SID=ab2'";
        let parsed_ab = parse_flexible_yt_auth(attached_b).expect("attached -b");
        assert!(parsed_ab.cookie_header.contains("SAPISID=ab1"));

        let caret_posix = "curl 'https://music.youtube.com/' -H 'cookie: SAPISID=ab^cd; SID=s^1'";
        let parsed_caret = parse_flexible_yt_auth(caret_posix).expect("posix caret");
        assert!(parsed_caret.cookie_header.contains("SAPISID=ab^cd"));
        assert!(parsed_caret.cookie_header.contains("SID=s^1"));

        let cmd = "curl ^\"https://music.youtube.com/^\" ^\r\n  -H ^\"cookie: SAPISID=cmd1; SID=cmd2^\" ^";
        let parsed_cmd = parse_flexible_yt_auth(cmd).expect("cmd curl");
        assert!(parsed_cmd.cookie_header.contains("SAPISID=cmd1"));
        assert!(parsed_cmd.cookie_header.contains("SID=cmd2"));

        let decoy_b = "curl 'https://music.youtube.com/' -base=1 -H 'cookie: SAPISID=real1; SID=real2'";
        let parsed_decoy = parse_flexible_yt_auth(decoy_b).expect("decoy -b flag");
        assert!(parsed_decoy.cookie_header.contains("SAPISID=real1"));
    }

    #[test]
    fn filter_cookie_header_rejects_control_chars_and_netscape_rejects_lookalike_domains() {
        let injected = "SAPISID=bad\r\nX-Evil: 1; SID=good; HSID=nul\0byte; APISID=ok";
        let filtered = compact_yt_cookie_header(injected);
        assert!(!filtered.contains("SAPISID"));
        assert!(!filtered.contains("HSID"));
        assert!(filtered.contains("SID=good"));
        assert!(filtered.contains("APISID=ok"));

        let qr_bad_raw = "SAPISID=bad\r\nX-Evil: 1; SID=good";
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::best());
        enc.write_all(qr_bad_raw.as_bytes()).expect("deflate write");
        let compressed = enc.finish().expect("deflate finish");
        let bad_uri = format!("{YT_AUTH_QR_PREFIX}{}", URL_SAFE_NO_PAD.encode(&compressed));
        assert!(decode_yt_auth_qr_uri(&bad_uri).is_none());

        let netscape = "\
# Netscape HTTP Cookie File
evil-youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tevil1
notyoutube.com\tTRUE\t/\tTRUE\t0\tSID\tevil2
youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\texact_ok
music.youtube.com\tTRUE\t/\tTRUE\t0\tSID\tsub_ok
";
        let parsed = parse_netscape_cookies_str(netscape);
        assert!(parsed.contains("SAPISID=exact_ok"));
        assert!(parsed.contains("SID=sub_ok"));
        assert!(!parsed.contains("evil1"));
        assert!(!parsed.contains("evil2"));
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn gecko_sqlite_extractor_rejects_lookalike_domains_and_control_chars() {
        let dir =
            std::env::temp_dir().join(format!("noctune-gecko-sec-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let db = dir.join("cookies.sqlite");
        {
            let conn = rusqlite::Connection::open(&db).expect("open sqlite");
            conn.execute_batch(
                "CREATE TABLE moz_cookies (
                    id INTEGER PRIMARY KEY,
                    originAttributes TEXT NOT NULL DEFAULT '',
                    name TEXT,
                    value TEXT,
                    host TEXT,
                    expiry INTEGER,
                    lastAccessed INTEGER
                );",
            )
            .expect("create table");
            let future = chrono::Utc::now().timestamp() + 86_400;
            for (name, val, host) in [
                ("SAPISID", "evil_lookalike", ".evil-youtube.com"),
                ("SID", "evil_notyt", "notyoutube.com"),
                ("HSID", "ctrl\r\nval", ".youtube.com"),
                ("SAPISID", "good_exact", "youtube.com"),
                ("SID", "good_sub", "music.youtube.com"),
            ] {
                conn.execute(
                    "INSERT INTO moz_cookies (originAttributes, name, value, host, expiry, lastAccessed) VALUES ('', ?1, ?2, ?3, ?4, 100)",
                    rusqlite::params![name, val, host, future],
                )
                .expect("insert cookie");
            }
        }
        let cands = extract_gecko_candidates_from_sqlite(&db, BrowserKind::Firefox, "default");
        assert_eq!(cands.len(), 1);
        assert!(cands[0].cookie_header.contains("SAPISID=good_exact"));
        assert!(cands[0].cookie_header.contains("SID=good_sub"));
        assert!(!cands[0].cookie_header.contains("evil_lookalike"));
        assert!(!cands[0].cookie_header.contains("evil_notyt"));
        assert!(!cands[0].cookie_header.contains("ctrl"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
