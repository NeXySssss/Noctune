use crate::config::{SpeakerPaths, write_private_file};
use anyhow::{Context, Result, anyhow, bail};
use noctune_api::{
    DeviceCodeResponse, DevicePollResult, MagicQrPollResult, MagicQrSession, NoctuneApiClient,
    OAuthTokenResponse, StoredAuth, encode_qr_matrix, load_saved_auth, parse_token_input,
    poll_device_token, poll_magic_qr, request_device_code, save_auth, stable_device_id,
    start_magic_qr,
};
use std::fmt::Write as _;
use std::path::Path;
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginMethod {
    Auto { ascii: bool },
    Token(String),
    MagicQr { ascii: bool },
    DeviceCode { ascii: bool },
}

/// Render `data` as a compact terminal QR code using UTF-8 half-blocks (`▀`, `▄`, `█`, ` `)
/// or pure ASCII (`#`, ` `).
pub fn render_qr_terminal(data: &str, ascii: bool) -> Result<String> {
    let (side, modules) =
        encode_qr_matrix(data).ok_or_else(|| anyhow!("failed to encode QR code matrix"))?;
    const QUIET: usize = 2;
    let total = side + QUIET * 2;
    let is_dark = |r: usize, c: usize| -> bool {
        if r < QUIET || c < QUIET || r >= side + QUIET || c >= side + QUIET {
            false
        } else {
            let mr = r - QUIET;
            let mc = c - QUIET;
            modules.get(mr * side + mc).copied().unwrap_or(false)
        }
    };

    let mut out = String::new();
    if ascii {
        for r in 0..total {
            for c in 0..total {
                out.push_str(if is_dark(r, c) { "##" } else { "  " });
            }
            out.push('\n');
        }
    } else {
        let mut r = 0;
        while r < total {
            for c in 0..total {
                let top = is_dark(r, c);
                let bot = if r + 1 < total {
                    is_dark(r + 1, c)
                } else {
                    false
                };
                let ch = match (top, bot) {
                    (true, true) => '█',
                    (true, false) => '▀',
                    (false, true) => '▄',
                    (false, false) => ' ',
                };
                out.push(ch);
            }
            out.push('\n');
            r += 2;
        }
    }
    Ok(out)
}

pub fn read_saved_auth(data_dir: Option<&Path>) -> Option<StoredAuth> {
    match data_dir {
        Some(dir) => load_auth_at(&SpeakerPaths::resolve(Some(dir)).auth_json),
        None => load_saved_auth(),
    }
}

pub fn load_auth_at(path: &Path) -> Option<StoredAuth> {
    let raw = std::fs::read(path).ok()?;
    let auth: StoredAuth = serde_json::from_slice(&raw).ok()?;
    if auth.token.trim().is_empty() {
        None
    } else {
        Some(auth)
    }
}

pub fn save_auth_to(data_dir: Option<&Path>, auth: &StoredAuth) -> Result<()> {
    match data_dir {
        Some(dir) => {
            let paths = SpeakerPaths::resolve(Some(dir));
            let json = serde_json::to_vec_pretty(auth)?;
            write_private_file(&paths.auth_json, &json)?;
            Ok(())
        }
        None => save_auth(auth),
    }
}

fn resolve_device_id(data_dir: Option<&Path>) -> String {
    let Some(dir) = data_dir else {
        return stable_device_id();
    };
    let path = SpeakerPaths::resolve(Some(dir)).device_id_file;
    if let Ok(raw) = std::fs::read_to_string(&path) {
        let trimmed = raw.trim();
        if trimmed.len() == 32 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
            return trimmed.to_ascii_lowercase();
        }
    }
    let id = Uuid::new_v4().simple().to_string();
    let _ = write_private_file(&path, id.as_bytes());
    id
}

async fn verify_and_save_auth(
    oauth: OAuthTokenResponse,
    x_token: Option<String>,
    device_id: Option<String>,
    data_dir: Option<&Path>,
) -> Result<StoredAuth> {
    let expires_at = oauth.expires_at_unix();
    let client = NoctuneApiClient::new(&oauth.access_token, 0)?;
    let status = client
        .account_status_full()
        .await
        .context("failed verifying Yandex Music account status")?;
    let auth = StoredAuth {
        token: oauth.access_token,
        uid: status.account.uid,
        login: status.account.login.clone(),
        refresh_token: oauth.refresh_token,
        x_token,
        expires_at,
        device_id,
        avatar_id: status.avatar_id.clone(),
    };
    save_auth_to(data_dir, &auth)?;
    Ok(auth)
}

pub async fn login_with_token(token_or_url: &str, data_dir: Option<&Path>) -> Result<StoredAuth> {
    let token = parse_token_input(token_or_url)
        .ok_or_else(|| anyhow!("invalid Yandex Music token or OAuth redirect URL"))?;
    let client = NoctuneApiClient::new(&token, 0)?;
    let status = client
        .account_status_full()
        .await
        .context("failed validating token with Yandex Music API")?;
    let auth = StoredAuth {
        token,
        uid: status.account.uid,
        login: status.account.login.clone(),
        refresh_token: None,
        x_token: None,
        expires_at: None,
        device_id: None,
        avatar_id: status.avatar_id.clone(),
    };
    save_auth_to(data_dir, &auth)?;
    Ok(auth)
}

async fn run_magic_qr_session(
    mut session: MagicQrSession,
    ascii: bool,
    data_dir: Option<&Path>,
) -> Result<StoredAuth> {
    let qr = render_qr_terminal(&session.qr_link, ascii)?;
    println!("Scan this QR code with the Yandex / Yandex Music app to sign in:\n");
    print!("{qr}");
    println!("\nOr open link:\n  {}\n", session.qr_link);
    println!("Waiting for confirmation...");

    let deadline = Instant::now() + Duration::from_secs(300);
    loop {
        if Instant::now() >= deadline {
            bail!("Magic QR login timed out");
        }
        match poll_magic_qr(&mut session).await {
            MagicQrPollResult::Pending => {
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            MagicQrPollResult::Authorized { oauth, x_token } => {
                return verify_and_save_auth(oauth, Some(x_token), None, data_dir).await;
            }
            MagicQrPollResult::Expired => bail!("Magic QR session expired; retry login"),
            MagicQrPollResult::Denied => bail!("Magic QR sign-in was denied"),
            MagicQrPollResult::Error(msg) => bail!("Magic QR error: {msg}"),
        }
    }
}

async fn run_device_code_flow(
    resp: DeviceCodeResponse,
    ascii: bool,
    data_dir: Option<&Path>,
) -> Result<StoredAuth> {
    let full_url = resp.verification_url_complete();
    let mut msg = String::new();
    let _ = writeln!(msg, "Open {} in a browser and enter code:", resp.verification_url);
    let _ = writeln!(msg, "  Code: {}", resp.user_code);
    let _ = writeln!(msg, "  Direct link: {full_url}");
    println!("{msg}");
    if let Ok(qr) = render_qr_terminal(&full_url, ascii) {
        print!("{qr}");
    }
    println!("\nWaiting for authorization...");

    let mut interval = Duration::from_secs(resp.interval_secs.max(2));
    let deadline = Instant::now() + Duration::from_secs(resp.expires_in_secs.max(30));
    loop {
        if Instant::now() >= deadline {
            bail!("Device OAuth code expired");
        }
        tokio::time::sleep(interval).await;
        match poll_device_token(&resp.device_code).await {
            DevicePollResult::Pending => {}
            DevicePollResult::SlowDown => {
                interval = (interval + Duration::from_secs(5)).min(Duration::from_secs(30));
            }
            DevicePollResult::Authorized(oauth) => {
                let dev_id = resolve_device_id(data_dir);
                return verify_and_save_auth(oauth, None, Some(dev_id), data_dir).await;
            }
            DevicePollResult::Expired => bail!("Device OAuth code expired; retry login"),
            DevicePollResult::Denied => bail!("Device OAuth authorization denied"),
            DevicePollResult::Error(err) => bail!("Device OAuth error: {err}"),
        }
    }
}

pub async fn login(method: LoginMethod, data_dir: Option<&Path>) -> Result<StoredAuth> {
    match method {
        LoginMethod::Token(raw) => login_with_token(&raw, data_dir).await,
        LoginMethod::MagicQr { ascii } => {
            let session = start_magic_qr()
                .await
                .context("failed starting Yandex Magic QR login")?;
            run_magic_qr_session(session, ascii, data_dir).await
        }
        LoginMethod::DeviceCode { ascii } => {
            let resp = request_device_code(None)
                .await
                .context("failed requesting Yandex Device OAuth code")?;
            run_device_code_flow(resp, ascii, data_dir).await
        }
        LoginMethod::Auto { ascii } => match start_magic_qr().await {
            Ok(session) => run_magic_qr_session(session, ascii, data_dir).await,
            Err(err) => {
                eprintln!("Magic QR unavailable ({err}); falling back to Device OAuth...");
                let resp = request_device_code(None)
                    .await
                    .context("failed requesting Yandex Device OAuth code")?;
                run_device_code_flow(resp, ascii, data_dir).await
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_terminal_rendering_produces_compact_utf8_and_ascii() {
        let utf8 = render_qr_terminal("https://ya.ru/device?user_code=ABCD", false).unwrap();
        assert!(!utf8.is_empty());
        assert!(utf8.chars().all(|c| matches!(c, '█' | '▀' | '▄' | ' ' | '\n')));
        assert!(utf8.contains('█') || utf8.contains('▀') || utf8.contains('▄'));

        let ascii = render_qr_terminal("https://ya.ru/device?user_code=ABCD", true).unwrap();
        assert!(!ascii.is_empty());
        assert!(ascii.chars().all(|c| matches!(c, '#' | ' ' | '\n')));
        assert!(ascii.contains('#'));

        // UTF-8 half-block mode is roughly half as many lines as ASCII mode
        let utf8_lines = utf8.lines().count();
        let ascii_lines = ascii.lines().count();
        assert!(utf8_lines < ascii_lines);
    }

    #[test]
    fn isolated_auth_save_and_load_roundtrips_without_touching_globals() {
        struct Guard(std::path::PathBuf);
        impl Drop for Guard {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let dir = Guard(std::env::temp_dir().join(format!("noctune-spk-auth-{}", Uuid::new_v4())));
        std::fs::create_dir_all(&dir.0).unwrap();
        let auth = StoredAuth {
            token: "y0_test_token_123456".to_string(),
            uid: 42,
            login: "speaker_user".to_string(),
            refresh_token: Some("rt_1".to_string()),
            x_token: None,
            expires_at: Some(2_000_000_000),
            device_id: Some("a".repeat(32)),
            avatar_id: None,
        };
        save_auth_to(Some(&dir.0), &auth).unwrap();
        let loaded = read_saved_auth(Some(&dir.0)).expect("load saved auth");
        assert_eq!(loaded.uid, 42);
        assert_eq!(loaded.login, "speaker_user");
        assert_eq!(loaded.token, "y0_test_token_123456");
    }
}
