use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::OnceLock;

static AUTH_ROOT_OVERRIDE: OnceLock<PathBuf> = OnceLock::new();

/// Set an explicit writable storage root for mobile platforms (Android `getFilesDir()`,
/// iOS `Documents/`) without mutating process-global environment variables.
pub fn set_auth_root(root: PathBuf) {
    let _ = AUTH_ROOT_OVERRIDE.set(root);
}

pub const OAUTH_CLIENT_ID: &str = "97fe03033fa34407ac9bcf91d5afed5b";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredAuth {
    pub token: String,
    pub uid: u64,
    #[serde(default)]
    pub login: String,
}

pub fn oauth_authorize_url() -> String {
    format!(
        "https://oauth.yandex.ru/authorize?response_type=token&client_id={OAUTH_CLIENT_ID}&scope=music:content+music:read+music:write"
    )
}

pub fn auth_config_path() -> PathBuf {
    if let Some(root) = AUTH_ROOT_OVERRIDE.get() {
        return root.join("config").join("auth.json");
    }
    if let Some(env_dir) = std::env::var_os("YM_PORTABLE_DIR")
        && !env_dir.is_empty() {
            return PathBuf::from(env_dir).join("config").join("auth.json");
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
            return exe_dir.join("data").join("config").join("auth.json");
        }
    }
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    let modern = base.join("noctune");
    let legacy = base.join("ym-native");
    if !modern.exists() && legacy.exists() {
        let _ = std::fs::rename(&legacy, &modern);
    }
    let dir = if modern.exists() || !legacy.exists() {
        modern
    } else {
        legacy
    };
    dir.join("auth.json")
}

pub fn save_auth(auth: &StoredAuth) -> anyhow::Result<()> {
    let path = auth_config_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(auth)?;
    std::fs::write(&path, json)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

pub fn clear_auth() {
    let _ = std::fs::remove_file(auth_config_path());
}

pub fn load_saved_auth() -> Option<StoredAuth> {
    let text = std::fs::read_to_string(auth_config_path()).ok()?;
    let auth: StoredAuth = serde_json::from_str(&text).ok()?;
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

    // 1. Check cider-ctl token cache on Linux
    #[cfg(unix)]
    {
        if let Ok(uid_str) = std::fs::read_to_string("/proc/self/loginuid") {
            let _ = uid_str;
        }
        // Scan /tmp/cider_ctl_ym_auth_*.json
        if let Ok(entries) = std::fs::read_dir("/tmp") {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.starts_with("cider_ctl_ym_auth_") && name.ends_with(".json")
                    && let Ok(text) = std::fs::read_to_string(entry.path())
                        && let Ok(val) = serde_json::from_str::<serde_json::Value>(&text)
                            && let Some(tok) = val.get("token").and_then(|v| v.as_str())
                                && tok.starts_with("y0_") && tok.len() > 25 {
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
                    && let Some(tok) = extract_y0_token(&bytes) {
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
            if end - i >= 35 && end - i <= 200
                && let Ok(s) = std::str::from_utf8(&data[i..end]) {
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
    if clean.len() >= 16 {
        Some(clean.to_string())
    } else {
        None
    }
}
