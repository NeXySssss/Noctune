use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static AUTH_ROOT_OVERRIDE: OnceLock<PathBuf> = OnceLock::new();

/// Set an explicit writable storage root for mobile platforms (Android `getFilesDir()`,
/// iOS `Documents/`) without mutating process-global environment variables.
pub fn set_auth_root(root: PathBuf) {
    let _ = AUTH_ROOT_OVERRIDE.set(root);
}

pub const OAUTH_BASE_URL: &str = "https://oauth.yandex.ru";
const PASSPORT_PWL_URL: &str = "https://passport.yandex.ru/pwl-yandex";
const MOBILEPROXY_TOKEN_URL: &str =
    "https://mobileproxy.passport.yandex.net/1/bundle/oauth/token_by_sessionid";
const MOBILE_OAUTH_TOKEN_URL: &str = "https://oauth.mobile.yandex.net/1/token";
const PASSPORT_UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// Public OAuth client credentials of the official Yandex Music mobile app (supports Device Flow,
/// x-token exchange, refresh_token, revoke_token, and implicit fallback).
pub const OAUTH_CLIENT_ID: &str = "23cabbbdc6cd418abb4b39c32c41195d";
pub const OAUTH_CLIENT_SECRET: &str = "53bc75238f0c4d08a118e51fe9203300";
/// Public Yandex Passport mobile client credentials used to exchange a Passport `Session_id`
/// cookie for an `x_token` (which is then exchanged for a Yandex Music OAuth token).
const X_TOKEN_CLIENT_ID: &str = "c0ebe342af7d48fbbbfcf2d2eedb8f9e";
const X_TOKEN_CLIENT_SECRET: &str = "ad0a908f0aa341a182a37ecd75bc319e";
const OAUTH_SCOPE: &str = "music:content music:read music:write";

#[cfg(target_os = "windows")]
const DPAPI_MAGIC: &[u8] = b"NCTN_DPAPI\x01";

#[derive(Clone, Serialize, Deserialize)]
pub struct StoredAuth {
    pub token: String,
    pub uid: u64,
    #[serde(default)]
    pub login: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_id: Option<String>,
}

impl std::fmt::Debug for StoredAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredAuth")
            .field("uid", &self.uid)
            .field("login", &self.login)
            .field("has_refresh", &self.refresh_token.is_some())
            .field("has_x_token", &self.x_token.is_some())
            .field("expires_at", &self.expires_at)
            .field("has_device_id", &self.device_id.is_some())
            .field("has_avatar_id", &self.avatar_id.is_some())
            .finish_non_exhaustive()
    }
}

impl StoredAuth {
    pub fn is_expiring_soon(&self, leeway_secs: u64) -> bool {
        let Some(exp) = self.expires_at else {
            return false;
        };
        let now = unix_now_secs();
        now.saturating_add(leeway_secs) >= exp
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceCodeResponse {
    pub device_code: String,
    pub user_code: String,
    pub verification_url: String,
    pub interval_secs: u64,
    pub expires_in_secs: u64,
}

impl DeviceCodeResponse {
    /// Complete verification URL with `?user_code=...` prefilled for 1-click browser & QR sign-in.
    pub fn verification_url_complete(&self) -> String {
        let base = self.verification_url.trim_end_matches('/');
        if base.contains('?') {
            format!("{base}&user_code={}", self.user_code)
        } else {
            format!("{base}?user_code={}", self.user_code)
        }
    }
}

#[derive(Clone)]
pub struct OAuthTokenResponse {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_in: Option<u64>,
}

impl std::fmt::Debug for OAuthTokenResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuthTokenResponse")
            .field("has_refresh", &self.refresh_token.is_some())
            .field("expires_in", &self.expires_in)
            .finish_non_exhaustive()
    }
}

impl OAuthTokenResponse {
    pub fn expires_at_unix(&self) -> Option<u64> {
        self.expires_in
            .filter(|&s| s > 0)
            .map(|s| unix_now_secs().saturating_add(s))
    }
}

#[derive(Debug, Clone)]
pub enum DevicePollResult {
    Pending,
    SlowDown,
    Authorized(OAuthTokenResponse),
    Expired,
    Denied,
    Error(String),
}

/// Active native Yandex Passport Magic QR session (`https://passport.yandex.ru/am/push/qrsecure?...`).
/// Scanning `qr_link` with a phone camera opens the Yandex / Yandex Music / Yandex Key app directly
/// with a single "Confirm sign-in" button — zero code typing.
#[derive(Clone)]
pub struct MagicQrSession {
    pub qr_link: String,
    track_id: String,
    csrf_token: String,
    submit_payload: serde_json::Value,
    cookies: std::collections::BTreeMap<String, String>,
}

impl std::fmt::Debug for MagicQrSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MagicQrSession")
            .field("qr_link_len", &self.qr_link.len())
            .field("cookie_count", &self.cookies.len())
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub enum MagicQrPollResult {
    Pending,
    Authorized {
        oauth: OAuthTokenResponse,
        x_token: String,
    },
    Expired,
    Denied,
    Error(String),
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn oauth_http_client() -> anyhow::Result<reqwest::Client> {
    crate::init_tls_crypto_provider();
    Ok(reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .connect_timeout(Duration::from_secs(10))
        .build()?)
}

pub fn oauth_authorize_url() -> String {
    format!(
        "{OAUTH_BASE_URL}/authorize?response_type=token&client_id={OAUTH_CLIENT_ID}&scope=music:content+music:read+music:write"
    )
}

/// Encode `data` into a square QR code matrix `(side, dark_modules)` (without quiet zone).
/// Uses `EcLevel::L` to keep module count minimal and blocks large & easy to scan on phones.
pub fn encode_qr_matrix(data: &str) -> Option<(usize, Vec<bool>)> {
    let code =
        qrcode::QrCode::with_error_correction_level(data.as_bytes(), qrcode::EcLevel::L).ok()?;
    let side = code.width();
    let modules = code
        .to_colors()
        .into_iter()
        .map(|c| c == qrcode::Color::Dark)
        .collect();
    Some((side, modules))
}

fn auth_config_dir() -> PathBuf {
    if let Some(root) = AUTH_ROOT_OVERRIDE.get() {
        return root.join("config");
    }
    if let Some(env_dir) = std::env::var_os("NOCTUNE_PORTABLE_DIR")
        .or_else(|| std::env::var_os("YM_PORTABLE_DIR"))
        && !env_dir.is_empty()
    {
        return PathBuf::from(env_dir).join("config");
    }
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
    {
        let has_flag = std::env::args().any(|a| a == "--portable");
        if has_flag
            || exe_dir.join("portable").exists()
            || exe_dir.join("portable.txt").exists()
            || exe_dir.join("data").is_dir()
        {
            return exe_dir.join("data").join("config");
        }
    }
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    let modern = base.join("noctune");
    let legacy = base.join("ym-native");
    if !modern.exists() && legacy.exists() {
        let _ = std::fs::rename(&legacy, &modern);
    }
    if modern.exists() || !legacy.exists() {
        modern
    } else {
        legacy
    }
}

pub fn auth_config_path() -> PathBuf {
    auth_config_dir().join("auth.json")
}

/// Persistent 32-char hex device identifier so Yandex ID shows a single stable Noctune device
/// and permits server-side token revocation (`/revoke_token`).
pub fn stable_device_id() -> String {
    let path = auth_config_dir().join("device_id");
    if let Ok(raw) = std::fs::read_to_string(&path) {
        let trimmed = raw.trim();
        if trimmed.len() == 32 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
            return trimmed.to_ascii_lowercase();
        }
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = write_private_file(&path, id.as_bytes());
    id
}

/// Human-readable device name shown on the Yandex ID approval page and active-sessions list.
pub fn default_device_name() -> String {
    let raw_host = std::env::var("COMPUTERNAME")
        .ok()
        .or_else(|| std::env::var("HOSTNAME").ok())
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .unwrap_or_default();
    let host: String = raw_host
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(28)
        .collect();
    if host.is_empty() {
        "Noctune".to_string()
    } else {
        format!("Noctune ({host})")
    }
}

/// Step 1 of OAuth Device Flow: request a short user code + `ya.ru/device` URL.
pub async fn request_device_code(device_name: Option<&str>) -> anyhow::Result<DeviceCodeResponse> {
    let id = stable_device_id();
    let name = device_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(default_device_name);

    let client = oauth_http_client()?;
    let resp = client
        .post(format!("{OAUTH_BASE_URL}/device/code"))
        .form(&[
            ("client_id", OAUTH_CLIENT_ID),
            ("device_id", id.as_str()),
            ("device_name", name.as_str()),
            ("scope", OAUTH_SCOPE),
        ])
        .send()
        .await?;
    let text = resp.text().await?;
    let val: serde_json::Value = serde_json::from_str(&text)
        .map_err(|_| anyhow::anyhow!("Некорректный ответ Yandex OAuth"))?;

    let device_code = val
        .get("device_code")
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned);
    let user_code = val
        .get("user_code")
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned);

    match (device_code, user_code) {
        (Some(device_code), Some(user_code)) => {
            let verification_url = val
                .get("verification_url")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("https://ya.ru/device")
                .to_string();
            let interval_secs = val
                .get("interval")
                .and_then(|v| v.as_u64())
                .unwrap_or(5)
                .clamp(2, 30);
            let expires_in_secs = val
                .get("expires_in")
                .and_then(|v| v.as_u64())
                .unwrap_or(300)
                .clamp(30, 900);
            Ok(DeviceCodeResponse {
                device_code,
                user_code,
                verification_url,
                interval_secs,
                expires_in_secs,
            })
        }
        _ => {
            let err = val
                .get("error_description")
                .or_else(|| val.get("error"))
                .and_then(|v| v.as_str())
                .unwrap_or("Яндекс OAuth не выдал код входа");
            anyhow::bail!("{err}");
        }
    }
}

fn parse_oauth_token(val: &serde_json::Value) -> Option<OAuthTokenResponse> {
    let access_token = val
        .get("access_token")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())?
        .to_string();
    let refresh_token = val
        .get("refresh_token")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let expires_in = val.get("expires_in").and_then(|v| v.as_u64());
    Some(OAuthTokenResponse {
        access_token,
        refresh_token,
        expires_in,
    })
}

/// Step 2 of OAuth Device Flow: poll `POST /token` once for user approval.
pub async fn poll_device_token(device_code: &str) -> DevicePollResult {
    let Ok(client) = oauth_http_client() else {
        return DevicePollResult::Pending;
    };
    let resp = match client
        .post(format!("{OAUTH_BASE_URL}/token"))
        .form(&[
            ("grant_type", "device_code"),
            ("code", device_code),
            ("client_id", OAUTH_CLIENT_ID),
            ("client_secret", OAUTH_CLIENT_SECRET),
        ])
        .send()
        .await
    {
        Ok(r) => r,
        // Keep waiting across transient Wi-Fi/DNS blips instead of dropping the active code.
        Err(_) => return DevicePollResult::Pending,
    };
    let Ok(text) = resp.text().await else {
        return DevicePollResult::Pending;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) else {
        return DevicePollResult::Pending;
    };

    if let Some(tok) = parse_oauth_token(&val) {
        return DevicePollResult::Authorized(tok);
    }

    match val.get("error").and_then(|v| v.as_str()) {
        Some("authorization_pending") => DevicePollResult::Pending,
        Some("slow_down") => DevicePollResult::SlowDown,
        Some("expired_token" | "invalid_grant") => DevicePollResult::Expired,
        Some("access_denied") => DevicePollResult::Denied,
        _ => {
            let desc = val
                .get("error_description")
                .or_else(|| val.get("error"))
                .and_then(|v| v.as_str())
                .unwrap_or("Не удалось завершить вход через Яндекс ID");
            DevicePollResult::Error(desc.to_string())
        }
    }
}

/// Silently exchange a `refresh_token` for a fresh OAuth `access_token`.
pub async fn refresh_oauth_token(refresh_token: &str) -> anyhow::Result<OAuthTokenResponse> {
    let client = oauth_http_client()?;
    let resp = client
        .post(format!("{OAUTH_BASE_URL}/token"))
        .form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
            ("client_id", OAUTH_CLIENT_ID),
            ("client_secret", OAUTH_CLIENT_SECRET),
        ])
        .send()
        .await?;
    let text = resp.text().await?;
    let val: serde_json::Value = serde_json::from_str(&text)
        .map_err(|_| anyhow::anyhow!("Некорректный ответ refresh_token"))?;
    parse_oauth_token(&val).ok_or_else(|| {
        let desc = val
            .get("error_description")
            .or_else(|| val.get("error"))
            .and_then(|v| v.as_str())
            .unwrap_or("Не удалось продлить сессию Яндекс ID");
        anyhow::anyhow!("{desc}")
    })
}

/// Revoke a device-bound OAuth token on Yandex's server during logout.
pub async fn revoke_oauth_token(access_token: &str) -> anyhow::Result<()> {
    let client = oauth_http_client()?;
    let resp = client
        .post(format!("{OAUTH_BASE_URL}/revoke_token"))
        .form(&[
            ("access_token", access_token),
            ("client_id", OAUTH_CLIENT_ID),
            ("client_secret", OAUTH_CLIENT_SECRET),
        ])
        .send()
        .await?;
    let text = resp.text().await?;
    let val: serde_json::Value = serde_json::from_str(&text)
        .map_err(|_| anyhow::anyhow!("Некорректный ответ revoke_token"))?;
    if val.get("status").and_then(|v| v.as_str()) == Some("ok") {
        Ok(())
    } else {
        let desc = val
            .get("error_description")
            .or_else(|| val.get("error"))
            .and_then(|v| v.as_str())
            .unwrap_or("Не удалось отозвать токен на сервере");
        anyhow::bail!("{desc}");
    }
}

fn absorb_set_cookies(
    headers: &reqwest::header::HeaderMap,
    jar: &mut std::collections::BTreeMap<String, String>,
) {
    for value in headers.get_all(reqwest::header::SET_COOKIE) {
        let Ok(raw) = value.to_str() else { continue };
        let first = raw.split(';').next().unwrap_or("");
        if let Some((name, val)) = first.split_once('=') {
            let name = name.trim();
            let val = val.trim();
            if name.is_empty() {
                continue;
            }
            if val.is_empty() || raw.to_ascii_lowercase().contains("max-age=0") {
                jar.remove(name);
            } else {
                jar.insert(name.to_string(), val.to_string());
            }
        }
    }
}

fn cookie_header_string(jar: &std::collections::BTreeMap<String, String>) -> String {
    jar.iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ")
}

fn extract_pwl_csrf(html: &str) -> Option<String> {
    let idx = html.find("__CSRF__")?;
    let rest = &html[idx + "__CSRF__".len()..];
    let q1 = rest.find('"')?;
    let after = &rest[q1 + 1..];
    let q2 = after.find('"')?;
    let tok = after[..q2].trim();
    (!tok.is_empty()).then(|| tok.to_string())
}

/// Start a native Yandex Passport Magic QR sign-in session (`qrsecure`).
/// Scanning the returned `qr_link` opens the Yandex / Yandex Music app directly on mobile
/// for 1-tap approval without typing any code.
pub async fn start_magic_qr() -> anyhow::Result<MagicQrSession> {
    let client = oauth_http_client()?;
    let mut cookies = std::collections::BTreeMap::new();

    // 1. Bootstrap Passport pwl-yandex session + CSRF token
    let r1 = client
        .get(PASSPORT_PWL_URL)
        .header(reqwest::header::USER_AGENT, PASSPORT_UA)
        .send()
        .await?;
    if !r1.status().is_success() {
        anyhow::bail!("Яндекс Паспорт вернул HTTP {}", r1.status().as_u16());
    }
    absorb_set_cookies(r1.headers(), &mut cookies);
    let html = r1.text().await?;
    let csrf_token = extract_pwl_csrf(&html)
        .ok_or_else(|| anyhow::anyhow!("Не удалось получить CSRF-токен Яндекс Паспорта"))?;

    // 2. Create auth track
    let r2 = client
        .post(format!("{PASSPORT_PWL_URL}/api/passport/auth/password/submit"))
        .header(reqwest::header::USER_AGENT, PASSPORT_UA)
        .header(reqwest::header::COOKIE, cookie_header_string(&cookies))
        .header("X-CSRF-Token", &csrf_token)
        .header(reqwest::header::ORIGIN, "https://passport.yandex.ru")
        .header(reqwest::header::REFERER, PASSPORT_PWL_URL)
        .json(&serde_json::json!({ "retpath": "https://passport.yandex.ru/" }))
        .send()
        .await?;
    if !r2.status().is_success() {
        anyhow::bail!("Ошибка создания сессии QR (HTTP {})", r2.status().as_u16());
    }
    absorb_set_cookies(r2.headers(), &mut cookies);
    let submit_payload: serde_json::Value = r2.json().await?;
    let track_id = submit_payload
        .get("track_id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("Яндекс Паспорт не вернул track_id"))?
        .to_string();

    // 3. Request Magic QR deep link (`https://passport.yandex.ru/am/push/qrsecure?...`)
    let r3 = client
        .post(format!("{PASSPORT_PWL_URL}/api/passport/auth/magic/code"))
        .header(reqwest::header::USER_AGENT, PASSPORT_UA)
        .header(reqwest::header::COOKIE, cookie_header_string(&cookies))
        .header("X-CSRF-Token", &csrf_token)
        .header(reqwest::header::ORIGIN, "https://passport.yandex.ru")
        .header(reqwest::header::REFERER, PASSPORT_PWL_URL)
        .form(&[
            ("location_id", "0"),
            ("magic_track_id", track_id.as_str()),
            ("track_id", ""),
        ])
        .send()
        .await?;
    if !r3.status().is_success() {
        anyhow::bail!("Ошибка генерации QR-кода (HTTP {})", r3.status().as_u16());
    }
    absorb_set_cookies(r3.headers(), &mut cookies);
    let j3: serde_json::Value = r3.json().await?;
    let qr_link = j3
        .get("link")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("Яндекс Паспорт не вернул QR-ссылку"))?
        .to_string();

    Ok(MagicQrSession {
        qr_link,
        track_id,
        csrf_token,
        submit_payload,
        cookies,
    })
}

/// Exchange a Passport `x_token` for a full Yandex Music OAuth token.
pub async fn exchange_x_token_for_music_token(x_token: &str) -> anyhow::Result<OAuthTokenResponse> {
    let client = oauth_http_client()?;
    let resp = client
        .post(MOBILE_OAUTH_TOKEN_URL)
        .form(&[
            ("client_id", OAUTH_CLIENT_ID),
            ("client_secret", OAUTH_CLIENT_SECRET),
            ("grant_type", "x-token"),
            ("access_token", x_token),
        ])
        .send()
        .await?;
    let text = resp.text().await?;
    let val: serde_json::Value = serde_json::from_str(&text)
        .map_err(|_| anyhow::anyhow!("Некорректный ответ обмена x-token"))?;
    parse_oauth_token(&val).ok_or_else(|| {
        let desc = val
            .get("error_description")
            .or_else(|| val.get("error"))
            .and_then(|v| v.as_str())
            .unwrap_or("Не удалось обменять x-token на токен Яндекс Музыки");
        anyhow::anyhow!("{desc}")
    })
}

/// Poll an active native Magic QR session once. Once approved on the phone, exchanges the
/// Passport `Session_id` cookies -> `x_token` -> Yandex Music OAuth token automatically.
pub async fn poll_magic_qr(session: &mut MagicQrSession) -> MagicQrPollResult {
    let Ok(client) = oauth_http_client() else {
        return MagicQrPollResult::Pending;
    };
    let resp = match client
        .post(format!("{PASSPORT_PWL_URL}/api/passport/auth/magic/code/status"))
        .header(reqwest::header::USER_AGENT, PASSPORT_UA)
        .header(reqwest::header::COOKIE, cookie_header_string(&session.cookies))
        .header("X-CSRF-Token", &session.csrf_token)
        .header(reqwest::header::ORIGIN, "https://passport.yandex.ru")
        .header(reqwest::header::REFERER, PASSPORT_PWL_URL)
        .json(&session.submit_payload)
        .send()
        .await
    {
        Ok(r) => r,
        Err(_) => return MagicQrPollResult::Pending,
    };
    absorb_set_cookies(resp.headers(), &mut session.cookies);
    let Ok(val) = resp.json::<serde_json::Value>().await else {
        return MagicQrPollResult::Pending;
    };

    let state = val.get("state").and_then(|v| v.as_str()).unwrap_or("");
    if state == "otp_auth_finished" {
        let finish_track = val
            .get("trackId")
            .or_else(|| val.get("track_id"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(&session.track_id)
            .to_string();

        // Finalize Passport session cookies (`Session_id`, `sessionid2`, ...)
        let r_sess = match client
            .post(format!("{PASSPORT_PWL_URL}/api/passport/sessions/get_session"))
            .header(reqwest::header::USER_AGENT, PASSPORT_UA)
            .header(reqwest::header::COOKIE, cookie_header_string(&session.cookies))
            .header("X-CSRF-Token", &session.csrf_token)
            .header(reqwest::header::ORIGIN, "https://passport.yandex.ru")
            .header(reqwest::header::REFERER, PASSPORT_PWL_URL)
            .form(&[("track_id", finish_track.as_str())])
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => return MagicQrPollResult::Error(format!("Ошибка получения сессии: {e}")),
        };
        absorb_set_cookies(r_sess.headers(), &mut session.cookies);
        let _ = r_sess.bytes().await;

        let cookie_str = cookie_header_string(&session.cookies);
        // Exchange Passport Session_id cookies -> x_token
        let r_xtok = match client
            .post(MOBILEPROXY_TOKEN_URL)
            .header("Ya-Client-Host", "passport.yandex.ru")
            .header("Ya-Client-Cookie", cookie_str)
            .form(&[
                ("client_id", X_TOKEN_CLIENT_ID),
                ("client_secret", X_TOKEN_CLIENT_SECRET),
            ])
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => return MagicQrPollResult::Error(format!("Ошибка обмена сессии: {e}")),
        };
        let Ok(j_xtok) = r_xtok.json::<serde_json::Value>().await else {
            return MagicQrPollResult::Error("Некорректный ответ token_by_sessionid".into());
        };
        let Some(x_token) = j_xtok
            .get("access_token")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
        else {
            let err = j_xtok
                .get("errors")
                .and_then(|v| v.as_array())
                .and_then(|a| a.first())
                .and_then(|v| v.as_str())
                .unwrap_or("Не удалось получить x-token из сессии Яндекса");
            return MagicQrPollResult::Error(err.to_string());
        };

        // Exchange x_token -> full Yandex Music OAuth token
        match exchange_x_token_for_music_token(&x_token).await {
            Ok(oauth) => MagicQrPollResult::Authorized { oauth, x_token },
            Err(e) => MagicQrPollResult::Error(e.to_string()),
        }
    } else if matches!(state, "otp_auth_rejected" | "declined" | "canceled" | "cancelled") {
        MagicQrPollResult::Denied
    } else if state.contains("expired")
        || val
            .get("errors")
            .and_then(|v| v.as_array())
            .is_some_and(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str())
                    .any(|e| e.contains("track") || e.contains("expired"))
            })
    {
        MagicQrPollResult::Expired
    } else {
        MagicQrPollResult::Pending
    }
}

fn write_private_file(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp_name = format!(
        ".{}.tmp.{}",
        path.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("auth"),
        uuid::Uuid::new_v4().simple()
    );
    let tmp_path = path.with_file_name(tmp_name);
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp_path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    #[cfg(not(unix))]
    {
        std::fs::write(&tmp_path, bytes)?;
    }
    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn dpapi_transform(input: &[u8], protect: bool) -> std::io::Result<Vec<u8>> {
    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }
    #[link(name = "crypt32")]
    unsafe extern "system" {
        fn CryptProtectData(
            p_data_in: *const DataBlob,
            sz_data_descr: *const u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut std::ffi::c_void,
            p_prompt_struct: *mut std::ffi::c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;
        fn CryptUnprotectData(
            p_data_in: *const DataBlob,
            ppsz_data_descr: *mut *mut u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut std::ffi::c_void,
            p_prompt_struct: *mut std::ffi::c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(h_mem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    }

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;
    let cb_data = u32::try_from(input.len()).map_err(std::io::Error::other)?;
    let in_blob = DataBlob {
        cb_data,
        pb_data: input.as_ptr().cast_mut(),
    };
    let mut out_blob = DataBlob {
        cb_data: 0,
        pb_data: std::ptr::null_mut(),
    };
    let ok = unsafe {
        if protect {
            CryptProtectData(
                &raw const in_blob,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &raw mut out_blob,
            )
        } else {
            CryptUnprotectData(
                &raw const in_blob,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &raw mut out_blob,
            )
        }
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error());
    }
    let slice = unsafe { std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize) };
    let out = slice.to_vec();
    unsafe {
        let _ = LocalFree(out_blob.pb_data.cast::<std::ffi::c_void>());
    }
    Ok(out)
}

pub fn save_auth(auth: &StoredAuth) -> anyhow::Result<()> {
    let path = auth_config_path();
    let json = serde_json::to_vec_pretty(auth)?;
    #[cfg(target_os = "windows")]
    let payload = {
        let mut out = Vec::with_capacity(DPAPI_MAGIC.len() + json.len() + 64);
        out.extend_from_slice(DPAPI_MAGIC);
        out.extend_from_slice(&dpapi_transform(&json, true)?);
        out
    };
    #[cfg(not(target_os = "windows"))]
    let payload = json;

    write_private_file(&path, &payload)?;
    Ok(())
}

pub fn clear_auth() {
    let _ = std::fs::remove_file(auth_config_path());
}

pub fn load_saved_auth() -> Option<StoredAuth> {
    let raw = std::fs::read(auth_config_path()).ok()?;
    #[cfg(target_os = "windows")]
    let json_bytes = if let Some(cipher) = raw.strip_prefix(DPAPI_MAGIC) {
        dpapi_transform(cipher, false).ok()?
    } else {
        raw
    };
    #[cfg(not(target_os = "windows"))]
    let json_bytes = raw;

    let auth: StoredAuth = serde_json::from_slice(&json_bytes).ok()?;
    if auth.token.trim().is_empty() {
        None
    } else {
        Some(auth)
    }
}

/// Automatically discover an existing Yandex Music OAuth token on this machine so
/// the user doesn't have to re-login if official Yandex Music or cider-ctl is already signed in.
pub fn auto_discover_token() -> Option<String> {
    if let Some(saved) = load_saved_auth() {
        return Some(saved.token);
    }
    discover_external_token()
}

/// Scan only external apps on this machine (cider-ctl / official Yandex Music Electron LevelDB),
/// ignoring Noctune's own saved `auth.json`.
pub fn discover_external_token() -> Option<String> {
    // 1. Check cider-ctl token cache on Linux
    #[cfg(unix)]
    {
        if let Ok(entries) = std::fs::read_dir("/tmp") {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.starts_with("cider_ctl_ym_auth_")
                    && name.ends_with(".json")
                    && let Ok(text) = std::fs::read_to_string(entry.path())
                    && let Ok(val) = serde_json::from_str::<serde_json::Value>(&text)
                    && let Some(tok) = val.get("token").and_then(|v| v.as_str())
                    && tok.starts_with("y0_")
                    && tok.len() > 25
                {
                    return Some(tok.to_string());
                }
            }
        }
    }

    // 2. Scan official YandexMusic Electron Local Storage leveldb
    if let Some(cfg) = dirs::config_dir() {
        let ldb_dir = cfg
            .join("YandexMusic")
            .join("Local Storage")
            .join("leveldb");
        if let Ok(entries) = std::fs::read_dir(&ldb_dir) {
            let mut files: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    matches!(
                        p.extension().and_then(|s| s.to_str()),
                        Some("ldb") | Some("log")
                    )
                })
                .collect();
            files.sort();
            files.reverse();
            for path in files {
                if let Ok(bytes) = std::fs::read(&path)
                    && let Some(tok) = extract_y0_token(&bytes)
                {
                    return Some(tok);
                }
            }
        }
    }

    None
}

fn extract_y0_token(data: &[u8]) -> Option<String> {
    let needle = b"y0_";
    let mut i = 0;
    while i + needle.len() < data.len() {
        if &data[i..i + 3] == needle {
            let mut end = i + 3;
            while end < data.len()
                && (data[end].is_ascii_alphanumeric() || data[end] == b'_' || data[end] == b'-')
            {
                end += 1;
            }
            if end - i >= 35
                && end - i <= 200
                && let Ok(s) = std::str::from_utf8(&data[i..end])
            {
                return Some(s.to_string());
            }
            i = end;
        } else {
            i += 1;
        }
    }
    None
}

/// Extract OAuth token if user pasted either a raw `y0_...` token or the full OAuth redirect URL
/// (`...#access_token=y0_...&token_type=bearer...`).
pub fn parse_token_input(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(idx) = trimmed.find("access_token=") {
        let rest = &trimmed[idx + "access_token=".len()..];
        let tok = rest.split(['&', '#', ' ', '\n', '\r']).next().unwrap_or("");
        if !tok.is_empty() {
            return Some(tok.to_string());
        }
    }
    let clean = trimmed
        .strip_prefix("OAuth ")
        .or_else(|| trimmed.strip_prefix("Bearer "))
        .unwrap_or(trimmed)
        .trim();
    if clean.len() >= 16 && !clean.contains(char::is_whitespace) {
        Some(clean.to_string())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_auth_debug_never_leaks_secrets_and_loads_legacy_json() {
        let legacy = r#"{"token":"y0_super_secret_token_value","uid":12345,"login":"tester"}"#;
        let auth: StoredAuth = serde_json::from_str(legacy).expect("legacy auth.json must parse");
        assert_eq!(auth.uid, 12345);
        assert!(auth.refresh_token.is_none());
        assert!(auth.expires_at.is_none());
        assert!(!auth.is_expiring_soon(3600));

        let full = StoredAuth {
            refresh_token: Some("ref_secret_refresh_val".into()),
            expires_at: Some(unix_now_secs().saturating_add(120)),
            device_id: Some("0123456789abcdef0123456789abcdef".into()),
            ..auth
        };
        assert!(full.is_expiring_soon(300));
        assert!(!full.is_expiring_soon(30));

        let dbg = format!("{full:?}");
        assert!(!dbg.contains("y0_super_secret_token_value"));
        assert!(!dbg.contains("ref_secret_refresh_val"));
    }

    #[test]
    fn parse_token_input_handles_urls_headers_and_raw_tokens() {
        assert_eq!(
            parse_token_input("https://music.yandex.ru/#access_token=y0_AgAAAAB1234567890&token_type=bearer").as_deref(),
            Some("y0_AgAAAAB1234567890")
        );
        assert_eq!(
            parse_token_input("OAuth y0_AgAAAAB1234567890").as_deref(),
            Some("y0_AgAAAAB1234567890")
        );
        assert!(parse_token_input("too short").is_none());
    }

    #[test]
    fn device_code_url_and_qr_matrix_are_valid() {
        let dc = DeviceCodeResponse {
            device_code: "dev123".into(),
            user_code: "abcd1234".into(),
            verification_url: "https://ya.ru/device".into(),
            interval_secs: 5,
            expires_in_secs: 300,
        };
        let url = dc.verification_url_complete();
        assert_eq!(url, "https://ya.ru/device?user_code=abcd1234");

        let (side, modules) = encode_qr_matrix(&url).expect("QR encoding must succeed");
        assert!(side >= 21 && modules.len() == side * side);
        assert!(modules.iter().any(|&m| m) && modules.iter().any(|&m| !m));
    }

    #[tokio::test]
    #[ignore]
    async fn live_yandex_device_flow_request_and_poll_pending() {
        let code = request_device_code(Some("Noctune (E2E)"))
            .await
            .expect("Yandex OAuth /device/code must succeed");
        assert!(!code.device_code.is_empty());
        assert_eq!(code.user_code.len(), 8);
        assert!(code.verification_url_complete().contains(&code.user_code));
        let (side, modules) =
            encode_qr_matrix(&code.verification_url_complete()).expect("QR must encode live URL");
        assert!(side >= 25 && modules.len() == side * side);

        let poll = poll_device_token(&code.device_code).await;
        assert!(
            matches!(poll, DevicePollResult::Pending | DevicePollResult::SlowDown),
            "expected Pending before user approves, got {poll:?}"
        );
    }

    #[tokio::test]
    #[ignore]
    async fn live_yandex_magic_qr_start_and_poll_pending() {
        let mut session = start_magic_qr()
            .await
            .expect("Yandex Passport Magic QR start must succeed");
        assert!(
            session.qr_link.contains("passport.yandex.ru/am/push/qrsecure"),
            "unexpected QR link: {}",
            session.qr_link
        );
        let (side, modules) =
            encode_qr_matrix(&session.qr_link).expect("QR must encode qrsecure deep link");
        assert!(side >= 33 && modules.len() == side * side);
        let poll = poll_magic_qr(&mut session).await;
        assert!(
            matches!(poll, MagicQrPollResult::Pending),
            "expected Pending before phone scan, got {poll:?}"
        );
    }
}
