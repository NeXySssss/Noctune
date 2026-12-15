use anyhow::{Context, Result};
use futures_util::StreamExt;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const GITHUB_REPO: &str = "NeXySssss/ym-rust";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone)]
pub struct UpdateInfo {
    pub version: String,
    pub tag: String,
    pub notes: String,
    pub html_url: String,
    pub asset_name: String,
    pub download_url: String,
    pub size_bytes: u64,
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    body: String,
    html_url: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

/// Remove `.old` backup left behind after a self-update on Windows/macOS.
pub fn cleanup_old_binary() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let old_exe = exe.with_extension(if cfg!(windows) { "exe.old" } else { "old" });
    if old_exe.exists() {
        let _ = std::fs::remove_file(&old_exe);
    }
    #[cfg(target_os = "macos")]
    if let Some(app_bundle) = find_macos_app_bundle(&exe) {
        let old_app = app_bundle.with_extension("app.old");
        if old_app.exists() {
            let _ = std::fs::remove_dir_all(&old_app);
        }
    }
}

pub fn parse_semver(tag: &str) -> Option<(u64, u64, u64)> {
    let clean = tag.trim().trim_start_matches(['v', 'V']);
    let core = clean.split('-').next().unwrap_or(clean);
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer_version(remote_tag: &str, current: &str) -> bool {
    match (parse_semver(remote_tag), parse_semver(current)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

fn pick_platform_asset(assets: &[GhAsset]) -> Option<&GhAsset> {
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
fn apply_archive_and_relaunch(_archive_path: &Path, _tmp_dir: &Path) -> Result<()> {
    anyhow::bail!("Автообновление на мобильных платформах выполняется через установку нового APK/IPA")
}

#[cfg(target_os = "linux")]
    {
        assets
            .iter()
            .find(|a| a.name.contains("linux") && a.name.ends_with(".tar.gz"))
            .or_else(|| assets.iter().find(|a| a.name.contains("linux")))
    }
    #[cfg(target_os = "windows")]
    {
        assets
            .iter()
            .find(|a| a.name.contains("windows") && a.name.ends_with(".zip"))
            .or_else(|| assets.iter().find(|a| a.name.ends_with(".exe")))
    }
    #[cfg(target_os = "macos")]
    {
        assets
            .iter()
            .find(|a| a.name.contains("macos") && a.name.ends_with(".zip"))
            .or_else(|| assets.iter().find(|a| a.name.contains("macos")))
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        let _ = assets;
        None
    }
}

/// Check GitHub Releases (`releases/latest`) for a newer version matching the current OS.
pub async fn check_for_update() -> Result<Option<UpdateInfo>> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent(format!("ym-native/{CURRENT_VERSION}"))
        .build()?;

    let url = format!("https://api.github.com/repos/{GITHUB_REPO}/releases/latest");
    let resp = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .context("Не удалось связаться с GitHub Releases")?;

    if resp.status().as_u16() == 404 {
        return Ok(None);
    }
    if !resp.status().is_success() {
        anyhow::bail!("GitHub API ответил статусом {}", resp.status());
    }

    let rel: GhRelease = resp.json().await?;
    if !is_newer_version(&rel.tag_name, CURRENT_VERSION) {
        return Ok(None);
    }

    let Some(asset) = pick_platform_asset(&rel.assets) else {
        return Ok(None);
    };

    let version = rel
        .tag_name
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();

    Ok(Some(UpdateInfo {
        version,
        tag: rel.tag_name,
        notes: rel.body,
        html_url: rel.html_url,
        asset_name: asset.name.clone(),
        download_url: asset.browser_download_url.clone(),
        size_bytes: asset.size,
    }))
}

/// Download the release asset with progress, atomically replace the running binary/app,
/// and spawn the new version. Caller should exit the old process cleanly on `Ok(())`.
pub async fn download_and_install_update<F>(info: &UpdateInfo, on_progress: F) -> Result<()>
where
    F: Fn(f32) + Send + Sync + 'static,
{
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(300))
        .user_agent(format!("ym-native/{CURRENT_VERSION}"))
        .build()?;

    let resp = client
        .get(&info.download_url)
        .send()
        .await
        .context("Ошибка скачивания обновления")?;

    if !resp.status().is_success() {
        anyhow::bail!("Не удалось скачать файл обновления (HTTP {})", resp.status());
    }

    let total = resp.content_length().unwrap_or(info.size_bytes).max(1);
    let tmp_dir = std::env::temp_dir().join(format!("ym-native-update-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir)?;
    let archive_path = tmp_dir.join(&info.asset_name);

    {
        use tokio::io::AsyncWriteExt;
        let mut file = tokio::fs::File::create(&archive_path).await?;
        let mut stream = resp.bytes_stream();
        let mut downloaded = 0u64;
        let mut last_pct = 0u32;

        while let Some(chunk) = stream.next().await {
            let data = chunk.context("Обрыв соединения при скачивании")?;
            file.write_all(&data).await?;
            downloaded += data.len() as u64;
            let frac = (downloaded as f32 / total as f32).clamp(0.0, 1.0);
            let pct = (frac * 100.0) as u32;
            if pct != last_pct {
                last_pct = pct;
                on_progress(frac);
            }
        }
        file.flush().await?;
    }
    on_progress(1.0);

    let archive_clone = archive_path.clone();
    let tmp_clone = tmp_dir.clone();
    tokio::task::spawn_blocking(move || apply_archive_and_relaunch(&archive_clone, &tmp_clone))
        .await
        .context("Сбой потока установки обновления")??;

    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
fn apply_archive_and_relaunch(_archive_path: &Path, _tmp_dir: &Path) -> Result<()> {
    anyhow::bail!("Автообновление на мобильных платформах выполняется через установку нового APK/IPA")
}

#[cfg(target_os = "linux")]
fn apply_archive_and_relaunch(archive_path: &Path, tmp_dir: &Path) -> Result<()> {
    use flate2::read::GzDecoder;
    use std::os::unix::fs::PermissionsExt;

    let exe = std::env::current_exe().context("Не удалось определить путь бинарника")?;
    let exe_dir = exe
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Некорректный путь бинарника"))?;

    let gz_file = std::fs::File::open(archive_path)?;
    let dec = GzDecoder::new(gz_file);
    let mut tar = tar::Archive::new(dec);
    let mut extracted_bin: Option<PathBuf> = None;

    for entry in tar.entries()? {
        let mut entry = entry?;
        let path = entry.path()?;
        if path.file_name().and_then(|s| s.to_str()) == Some("ym-native") {
            let dst = tmp_dir.join("ym-native-new");
            entry.unpack(&dst)?;
            extracted_bin = Some(dst);
            break;
        }
    }

    let new_bin =
        extracted_bin.ok_or_else(|| anyhow::anyhow!("В архиве обновления не найден ym-native"))?;

    // Write staged file inside the same directory as `exe` so `rename` is atomic on the same FS!
    let staged = exe_dir.join(format!(".ym-native.update.{}", std::process::id()));
    std::fs::copy(&new_bin, &staged).with_context(|| {
        format!(
            "Нет прав на запись в {} (установите обновление вручную)",
            exe_dir.display()
        )
    })?;
    std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))?;
    // On Linux, atomic rename over a running ELF succeeds without ETXTBSY!
    std::fs::rename(&staged, &exe).context("Не удалось заменить бинарник ym-native")?;
    let _ = std::fs::remove_dir_all(tmp_dir);

    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::Command::new(&exe)
        .args(&args)
        .spawn()
        .context("Обновление установлено, но перезапуск не удался")?;

    Ok(())
}

#[cfg(target_os = "windows")]
fn apply_archive_and_relaunch(archive_path: &Path, tmp_dir: &Path) -> Result<()> {
    let exe = std::env::current_exe().context("Не удалось определить путь ym-native.exe")?;
    let exe_dir = exe
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Некорректный путь exe"))?;

    let file = std::fs::File::open(archive_path)?;
    let mut zip = zip::ZipArchive::new(file)?;
    let new_exe = tmp_dir.join("ym-native.exe");
    let mut found = false;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        if entry.name().ends_with("ym-native.exe") {
            let mut out = std::fs::File::create(&new_exe)?;
            std::io::copy(&mut entry, &mut out)?;
            found = true;
            break;
        }
    }
    if !found {
        anyhow::bail!("В архиве обновления не найден ym-native.exe");
    }

    // On Windows, a running .exe cannot be overwritten directly, but CAN be renamed!
    let old_exe = exe.with_extension("exe.old");
    let _ = std::fs::remove_file(&old_exe);
    let staged = exe_dir.join("ym-native.exe.new");
    std::fs::copy(&new_exe, &staged)?;
    std::fs::rename(&exe, &old_exe).context("Не удалось переименовать текущий ym-native.exe")?;
    if let Err(e) = std::fs::rename(&staged, &exe) {
        let _ = std::fs::rename(&old_exe, &exe);
        return Err(e.into());
    }
    let _ = std::fs::remove_dir_all(tmp_dir);

    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::Command::new(&exe)
        .args(&args)
        .spawn()
        .context("Обновление установлено, но перезапуск не удался")?;

    Ok(())
}

#[cfg(target_os = "macos")]
fn find_macos_app_bundle(exe: &Path) -> Option<PathBuf> {
    // Expected layout: /Applications/YM-Rust.app/Contents/MacOS/ym-native
    let macos_dir = exe.parent()?;
    let contents_dir = macos_dir.parent()?;
    let app_dir = contents_dir.parent()?;
    if app_dir.extension().and_then(|s| s.to_str()) == Some("app") {
        Some(app_dir.to_path_buf())
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
fn apply_archive_and_relaunch(archive_path: &Path, tmp_dir: &Path) -> Result<()> {
    let exe = std::env::current_exe().context("Не удалось определить путь приложения")?;
    let extract_dir = tmp_dir.join("extracted");
    std::fs::create_dir_all(&extract_dir)?;

    let status = std::process::Command::new("/usr/bin/ditto")
        .args(["-xk"])
        .arg(archive_path)
        .arg(&extract_dir)
        .status()
        .context("Не удалось запустить ditto для распаковки")?;
    if !status.success() {
        anyhow::bail!("Ошибка распаковки архива обновления");
    }

    let new_app = extract_dir.join("YM-Rust.app");
    if !new_app.is_dir() {
        anyhow::bail!("В архиве обновления не найден YM-Rust.app");
    }

    if let Some(cur_app) = find_macos_app_bundle(&exe) {
        let old_app = cur_app.with_extension("app.old");
        let _ = std::fs::remove_dir_all(&old_app);
        std::fs::rename(&cur_app, &old_app)
            .context("Нет прав на замену YM-Rust.app (переместите в /Applications)")?;
        if let Err(e) = std::fs::rename(&new_app, &cur_app) {
            let _ = std::fs::rename(&old_app, &cur_app);
            return Err(e.into());
        }
        let _ = std::fs::remove_dir_all(&old_app);
        let _ = std::process::Command::new("/usr/bin/xattr")
            .args(["-cr"])
            .arg(&cur_app)
            .status();
        let _ = std::fs::remove_dir_all(tmp_dir);
        std::process::Command::new("/usr/bin/open")
            .args(["-n"])
            .arg(&cur_app)
            .spawn()
            .context("Обновление установлено, но перезапуск не удался")?;
    } else {
        // Standalone binary invocation (outside .app bundle)
        let new_bin = new_app.join("Contents/MacOS/ym-native");
        let staged = exe.with_extension("update.tmp");
        std::fs::copy(&new_bin, &staged)?;
        std::fs::rename(&staged, &exe)?;
        let _ = std::fs::remove_dir_all(tmp_dir);
        std::process::Command::new(&exe).spawn()?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_semver_comparison() {
        assert!(is_newer_version("v0.2.0", "0.1.0"));
        assert!(is_newer_version("0.2.1", "0.2.0"));
        assert!(is_newer_version("v1.0.0", "0.9.9"));
        assert!(!is_newer_version("v0.2.0", "0.2.0"));
        assert!(!is_newer_version("v0.1.9", "0.2.0"));
        assert!(!is_newer_version("windows-portable", "0.1.0"));
    }
}
