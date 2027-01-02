use anyhow::{Context, Result};
use futures_util::StreamExt;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

pub const GITHUB_REPO: &str = "NeXySssss/Noctune";

const fn resolve_current_version(
    override_ver: Option<&'static str>,
    pkg_ver: &'static str,
) -> &'static str {
    match override_ver {
        Some(v) if !v.is_empty() => v,
        _ => pkg_ver,
    }
}

pub const CURRENT_VERSION: &str =
    resolve_current_version(option_env!("NOCTUNE_RELEASE_VERSION"), env!("CARGO_PKG_VERSION"));

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
    pub version: String,
    pub tag: String,
    pub asset_name: String,
    pub download_url: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheckOutcome {
    /// A newer release with an installable asset for the current OS is ready.
    Available(UpdateInfo),
    /// Already on the newest published release.
    UpToDate,
    /// A newer tag exists on GitHub, but no matching binary/archive for this OS is uploaded yet.
    PendingPlatformAsset { version: String },
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    digest: Option<String>,
}

const MAX_UPDATE_BYTES: u64 = 512 * 1024 * 1024;
const TRUSTED_UPDATE_HOSTS: &[&str] = &[
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "github-releases.githubusercontent.com",
];

fn asset_digest_cache() -> &'static parking_lot::Mutex<HashMap<(String, String), String>> {
    static CACHE: OnceLock<parking_lot::Mutex<HashMap<(String, String), String>>> =
        OnceLock::new();
    CACHE.get_or_init(|| parking_lot::Mutex::new(HashMap::new()))
}

fn parse_sha256_digest(raw: Option<&str>) -> Option<String> {
    let hex_str = raw?.trim().strip_prefix("sha256:")?;
    if hex_str.len() == 64 && hex_str.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(hex_str.to_ascii_lowercase())
    } else {
        None
    }
}

fn record_asset_digest(tag: &str, asset: &GhAsset) {
    if let Some(hex_digest) = parse_sha256_digest(asset.digest.as_deref()) {
        asset_digest_cache()
            .lock()
            .insert((tag.to_string(), asset.name.clone()), hex_digest);
    }
}

fn expected_asset_digest(tag: &str, asset_name: &str) -> Option<String> {
    asset_digest_cache()
        .lock()
        .get(&(tag.to_string(), asset_name.to_string()))
        .cloned()
}

fn is_trusted_update_host(host: &str) -> bool {
    let lower = host.to_ascii_lowercase();
    TRUSTED_UPDATE_HOSTS.contains(&lower.as_str())
}

fn validate_update_download_url(raw_url: &str) -> Result<reqwest::Url> {
    let parsed = reqwest::Url::parse(raw_url).context("Некорректный URL обновления")?;
    if parsed.scheme() != "https" {
        anyhow::bail!("URL обновления должен использовать HTTPS");
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        anyhow::bail!("URL обновления не должен содержать учётные данные");
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| anyhow::anyhow!("В URL обновления отсутствует хост"))?;
    if !is_trusted_update_host(host) {
        anyhow::bail!("Недоверенный хост обновления: {host}");
    }
    if host.eq_ignore_ascii_case("github.com") {
        let expected_prefix = format!("/{GITHUB_REPO}/releases/download/").to_ascii_lowercase();
        if !parsed.path().to_ascii_lowercase().starts_with(&expected_prefix) {
            anyhow::bail!("URL обновления не относится к релизу {GITHUB_REPO}");
        }
    }
    Ok(parsed)
}

fn sanitize_asset_filename(name: &str) -> Result<String> {
    if name.is_empty() || name.contains('/') || name.contains('\\') {
        anyhow::bail!("Некорректное имя файла обновления: {name}");
    }
    let file_name = Path::new(name)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| *s == name && *s != "." && *s != "..")
        .ok_or_else(|| anyhow::anyhow!("Некорректное имя файла обновления: {name}"))?;
    let lower = file_name.to_ascii_lowercase();
    if !lower.ends_with(".tar.gz") && !lower.ends_with(".zip") {
        anyhow::bail!("Неподдерживаемый формат архива обновления: {file_name}");
    }
    Ok(file_name.to_string())
}

struct TempUpdateDir {
    path: PathBuf,
}

impl Drop for TempUpdateDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn create_unique_temp_update_dir() -> Result<TempUpdateDir> {
    let base = std::env::temp_dir();
    for _ in 0..16 {
        let candidate = base.join(format!("noctune-update-{}", uuid::Uuid::new_v4().simple()));
        match std::fs::create_dir(&candidate) {
            Ok(()) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(
                        &candidate,
                        std::fs::Permissions::from_mode(0o700),
                    );
                }
                return Ok(TempUpdateDir { path: candidate });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    anyhow::bail!("Не удалось создать временную директорию для обновления")
}

/// Remove `.old` / `.new` backup leftovers after a self-update on Windows/macOS.
pub fn cleanup_old_binary() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let old_exe = exe.with_extension(if cfg!(windows) { "exe.old" } else { "old" });
    if old_exe.exists() {
        let _ = std::fs::remove_file(&old_exe);
    }
    #[cfg(target_os = "windows")]
    {
        let new_exe = exe.with_extension("exe.new");
        if new_exe.exists() {
            let _ = std::fs::remove_file(&new_exe);
        }
        if let Some(exe_dir) = exe.parent() {
            let named_new = exe_dir.join("noctune.exe.new");
            if named_new.exists() {
                let _ = std::fs::remove_file(&named_new);
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        let standalone_tmp = exe.with_extension("update.tmp");
        if standalone_tmp.exists() {
            let _ = std::fs::remove_file(&standalone_tmp);
        }
        if let Some(app_bundle) = find_macos_app_bundle(&exe) {
            for ext in ["app.old", "app.new"] {
                let leftover = app_bundle.with_extension(ext);
                if leftover.exists() {
                    let _ = std::fs::remove_dir_all(&leftover);
                }
            }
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

fn is_prerelease_tag(tag: &str) -> bool {
    tag.trim().trim_start_matches(['v', 'V']).contains('-')
}

// Numbered test builds use tags such as beta2, (Beta1), beta.10 and rc1.
// A stable version always outranks a prerelease with the same numeric version.
fn version_key(tag: &str) -> Option<((u64, u64, u64), u8, u64)> {
    let core = parse_semver(tag)?;
    let Some((_, suffix)) = tag.trim().split_once('-') else {
        return Some((core, 4, 0));
    };
    let suffix = suffix.trim_matches(['(', ')', ' ']).to_ascii_lowercase();
    let (stage, number) = if let Some(n) = suffix.strip_prefix("rc") {
        (3, n)
    } else if let Some(n) = suffix.strip_prefix("beta") {
        (2, n)
    } else if let Some(n) = suffix.strip_prefix("alpha") {
        (1, n)
    } else {
        (0, "")
    };
    let trimmed = number.trim_start_matches(['.', '-', '_', ' ']);
    let digit_len = trimmed
        .bytes()
        .take_while(|b| b.is_ascii_digit())
        .count();
    let number = trimmed[..digit_len].parse().unwrap_or(0);
    Some((core, stage, number))
}

pub fn is_newer_version(remote_tag: &str, current: &str) -> bool {
    match (version_key(remote_tag), version_key(current)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

#[derive(Clone, Copy)]
enum TargetPlatform {
    Linux,
    Windows,
    MacOs,
    Other,
}

fn current_platform() -> TargetPlatform {
    match std::env::consts::OS {
        "linux" => TargetPlatform::Linux,
        "windows" => TargetPlatform::Windows,
        "macos" => TargetPlatform::MacOs,
        _ => TargetPlatform::Other,
    }
}

fn is_app_asset_name(lower: &str) -> bool {
    !lower.contains("relay") && !lower.contains("speaker")
}

fn matches_arch_token(lower: &str, arch: &str) -> bool {
    match arch {
        "x86_64" => lower.contains("x86_64") || lower.contains("x64") || lower.contains("amd64"),
        "aarch64" => lower.contains("aarch64") || lower.contains("arm64"),
        _ => false,
    }
}

fn pick_asset_for_platform_and_arch<'a>(
    assets: &'a [GhAsset],
    platform: TargetPlatform,
    arch: &str,
) -> Option<&'a GhAsset> {
    let candidates = stable_archive_names(platform, arch);
    if let Some(exact) = candidates
        .iter()
        .find_map(|name| assets.iter().find(|a| a.name == *name))
    {
        return Some(exact);
    }
    match platform {
        TargetPlatform::Linux => assets.iter().find(|a| {
            let lower = a.name.to_ascii_lowercase();
            lower.contains("linux")
                && lower.ends_with(".tar.gz")
                && is_app_asset_name(&lower)
                && matches_arch_token(&lower, arch)
        }),
        TargetPlatform::Windows => assets.iter().find(|a| {
            let lower = a.name.to_ascii_lowercase();
            lower.contains("windows")
                && lower.ends_with(".zip")
                && is_app_asset_name(&lower)
                && matches_arch_token(&lower, arch)
        }),
        TargetPlatform::MacOs => assets.iter().find(|a| {
            let lower = a.name.to_ascii_lowercase();
            lower.contains("macos")
                && lower.ends_with(".zip")
                && is_app_asset_name(&lower)
                && (matches_arch_token(&lower, arch) || lower.contains("universal"))
        }),
        TargetPlatform::Other => None,
    }
}

fn candidate_asset_names(platform: TargetPlatform) -> &'static [&'static str] {
    stable_archive_names(platform, std::env::consts::ARCH)
}

fn clean_version(tag: &str) -> String {
    tag.trim().trim_start_matches(['v', 'V']).to_string()
}

fn select_best_release_for(
    releases: &[GhRelease],
    current: &str,
    platform: TargetPlatform,
    arch: &str,
) -> UpdateCheckOutcome {
    let mut ranked: Vec<((u64, u64, u64), &GhRelease)> = releases
        .iter()
        .filter(|r| !r.draft && !r.prerelease && !is_prerelease_tag(&r.tag_name))
        .filter_map(|r| parse_semver(&r.tag_name).map(|sv| (sv, r)))
        .collect();
    ranked.sort_by_key(|a| std::cmp::Reverse(a.0));

    let mut newest_pending: Option<String> = None;
    for (_, rel) in ranked {
        if !is_newer_version(&rel.tag_name, current) {
            break;
        }
        if let Some(asset) = pick_asset_for_platform_and_arch(&rel.assets, platform, arch) {
            record_asset_digest(&rel.tag_name, asset);
            return UpdateCheckOutcome::Available(UpdateInfo {
                version: clean_version(&rel.tag_name),
                tag: rel.tag_name.clone(),
                asset_name: asset.name.clone(),
                download_url: asset.browser_download_url.clone(),
                size_bytes: asset.size,
            });
        }
        if newest_pending.is_none() {
            newest_pending = Some(clean_version(&rel.tag_name));
        }
    }

    match newest_pending {
        Some(version) => UpdateCheckOutcome::PendingPlatformAsset { version },
        None => UpdateCheckOutcome::UpToDate,
    }
}

fn select_best_release(
    releases: &[GhRelease],
    current: &str,
    platform: TargetPlatform,
) -> UpdateCheckOutcome {
    select_best_release_for(releases, current, platform, std::env::consts::ARCH)
}

/// The manual test channel only selects numbered GitHub pre-releases. The rolling
/// `preview` tag has independently uploaded platform assets and no comparable version.
fn select_best_prerelease_for(
    releases: &[GhRelease],
    current: &str,
    platform: TargetPlatform,
    arch: &str,
) -> UpdateCheckOutcome {
    let mut ranked: Vec<_> = releases
        .iter()
        .filter(|r| !r.draft && r.prerelease)
        .filter_map(|r| version_key(&r.tag_name).map(|key| (key, r)))
        .collect();
    ranked.sort_by_key(|a| std::cmp::Reverse(a.0));

    let candidates = stable_archive_names(platform, arch);
    let mut newest_pending = None;
    for (_, rel) in ranked {
        if !is_newer_version(&rel.tag_name, current) {
            break;
        }
        // Only archives understood by the existing platform installer.
        let asset = candidates
            .iter()
            .find_map(|name| rel.assets.iter().find(|asset| asset.name == *name));
        if let Some(asset) = asset {
            record_asset_digest(&rel.tag_name, asset);
            return UpdateCheckOutcome::Available(UpdateInfo {
                version: clean_version(&rel.tag_name),
                tag: rel.tag_name.clone(),
                asset_name: asset.name.clone(),
                download_url: asset.browser_download_url.clone(),
                size_bytes: asset.size,
            });
        }
        newest_pending.get_or_insert_with(|| clean_version(&rel.tag_name));
    }
    match newest_pending {
        Some(version) => UpdateCheckOutcome::PendingPlatformAsset { version },
        None => UpdateCheckOutcome::UpToDate,
    }
}

fn parse_atom_release_tags(xml: &str) -> Vec<String> {
    parse_atom_tags(xml, false)
}

fn parse_atom_prerelease_tags(xml: &str) -> Vec<String> {
    parse_atom_tags(xml, true)
}

fn parse_atom_tags(xml: &str, prerelease: bool) -> Vec<String> {
    let mut tags = Vec::new();
    let needle = "/releases/tag/";
    let mut rest = xml;
    while let Some(pos) = rest.find(needle) {
        rest = &rest[pos + needle.len()..];
        let end = rest
            .find(['"', '\'', '<', ' ', '\n', '\r', '&', '?'])
            .unwrap_or(rest.len());
        let tag = rest[..end].trim();
        if !tag.is_empty()
            && is_prerelease_tag(tag) == prerelease
            && parse_semver(tag).is_some()
            && !tags.iter().any(|t| t == tag)
        {
            tags.push(tag.to_string());
        }
        rest = &rest[end..];
    }
    tags.sort_by_key(|a| std::cmp::Reverse(version_key(a)));
    tags
}

async fn check_via_github_api(
    client: &reqwest::Client,
    platform: TargetPlatform,
    prerelease: bool,
) -> Result<UpdateCheckOutcome> {
    let url = format!("https://api.github.com/repos/{GITHUB_REPO}/releases?per_page=15");
    let resp = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .context("Не удалось связаться с GitHub API")?;

    if resp.status().as_u16() == 404 && !prerelease {
        return Ok(UpdateCheckOutcome::UpToDate);
    }
    if !resp.status().is_success() {
        anyhow::bail!("GitHub API ответил статусом {}", resp.status());
    }

    let releases: Vec<GhRelease> = resp.json().await?;
    Ok(if prerelease {
        select_best_prerelease_for(&releases, CURRENT_VERSION, platform, std::env::consts::ARCH)
    } else {
        select_best_release(&releases, CURRENT_VERSION, platform)
    })
}

/// Zero-rate-limit fallback via `github.com/releases.atom` + direct asset `HEAD` probe.
/// Keeps updates working reliably even behind shared VPN / CGNAT IPs where `api.github.com`
/// returns HTTP 403 rate limit exceeded.
async fn check_via_web_fallback(
    client: &reqwest::Client,
    platform: TargetPlatform,
    prerelease: bool,
) -> Result<UpdateCheckOutcome> {
    let atom_url = format!("https://github.com/{GITHUB_REPO}/releases.atom");
    let mut tags = if prerelease {
        // A failed lookup is not evidence that there are no beta releases.
        let body = client
            .get(&atom_url)
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        parse_atom_prerelease_tags(&body)
    } else {
        match client.get(&atom_url).send().await {
            Ok(resp) if resp.status().is_success() => {
                let body = resp.text().await.unwrap_or_default();
                parse_atom_release_tags(&body)
            }
            _ => Vec::new(),
        }
    };

    if tags.is_empty() && !prerelease {
        crate::init_tls_crypto_provider();
        let no_redirect = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(format!("noctune/{CURRENT_VERSION}"))
            .build()?;
        let latest_url = format!("https://github.com/{GITHUB_REPO}/releases/latest");
        let resp = no_redirect
            .head(&latest_url)
            .send()
            .await
            .context("Не удалось связаться с GitHub Releases")?;
        if let Some(loc) = resp.headers().get("location").and_then(|v| v.to_str().ok())
            && let Some((_, tag)) = loc.rsplit_once("/releases/tag/")
        {
            let tag = tag.trim();
            if parse_semver(tag).is_some() && !is_prerelease_tag(tag) {
                tags.push(tag.to_string());
            }
        }
    }

    let candidates = candidate_asset_names(platform);
    let mut newest_pending: Option<String> = None;

    for tag in tags
        .into_iter()
        .filter(|t| is_newer_version(t, CURRENT_VERSION))
        .take(5)
    {
        for &asset_name in candidates {
            let download_url =
                format!("https://github.com/{GITHUB_REPO}/releases/download/{tag}/{asset_name}");
            if let Ok(head) = client.head(&download_url).send().await
                && head.status().is_success()
            {
                let size_bytes = head
                    .headers()
                    .get(reqwest::header::CONTENT_LENGTH)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0);
                return Ok(UpdateCheckOutcome::Available(UpdateInfo {
                    version: clean_version(&tag),
                    tag,
                    asset_name: asset_name.to_string(),
                    download_url,
                    size_bytes,
                }));
            }
        }
        if newest_pending.is_none() {
            newest_pending = Some(clean_version(&tag));
        }
    }

    Ok(match newest_pending {
        Some(version) => UpdateCheckOutcome::PendingPlatformAsset { version },
        None => UpdateCheckOutcome::UpToDate,
    })
}

#[derive(Deserialize)]
pub struct ReleaseNotes {
    pub tag_name: String,
    #[serde(default)]
    pub published_at: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    draft: bool,
    pub prerelease: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

/// Result of explicitly switching a test build back to the stable channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StableRollbackTarget {
    Available(UpdateInfo),
    PendingPlatformAsset { version: String },
    NotAvailable,
}

fn stable_archive_names(platform: TargetPlatform, arch: &str) -> &'static [&'static str] {
    match (platform, arch) {
        (TargetPlatform::Linux, "x86_64") => &[
            "noctune-linux-x86_64.tar.gz",
            "ym-native-linux-x86_64.tar.gz",
        ],
        (TargetPlatform::Windows, "x86_64") => &[
            "noctune-windows-x64-portable.zip",
            "ym-native-windows-x64-portable.zip",
        ],
        (TargetPlatform::Linux, "aarch64") => &[
            "noctune-linux-aarch64.tar.gz",
            "noctune-linux-arm64.tar.gz",
            "ym-native-linux-aarch64.tar.gz",
            "ym-native-linux-arm64.tar.gz",
        ],
        (TargetPlatform::MacOs, "aarch64") => &[
            "noctune-macos-arm64.zip",
            "noctune-macos-universal.zip",
            "ym-native-macos-arm64.zip",
            "ym-native-macos-universal.zip",
        ],
        (TargetPlatform::MacOs, "x86_64") => &[
            "noctune-macos-x86_64.zip",
            "noctune-macos-universal.zip",
            "ym-native-macos-x86_64.zip",
            "ym-native-macos-universal.zip",
        ],
        _ => &[],
    }
}

fn select_stable_rollback(
    releases: &[ReleaseNotes],
    current: &str,
    platform: TargetPlatform,
    arch: &str,
) -> Option<StableRollbackTarget> {
    let candidates = stable_archive_names(platform, arch);
    if candidates.is_empty() {
        return None;
    }

    // Prefer the GitHub release flag when the installed tag is present. The
    // release workflow embeds NOCTUNE_RELEASE_VERSION (including beta suffix),
    // so old test builds outside the history still know they're pre-releases.
    let current_version = clean_version(current);
    let is_test = releases
        .iter()
        .find(|r| !r.draft && clean_version(&r.tag_name) == current_version)
        .map_or_else(|| is_prerelease_tag(current), |r| r.prerelease);
    if !is_test {
        return None;
    }

    // Deliberately do not use is_newer_version: this is a manual channel
    // switch, and the most recent stable release may be numerically older.
    // GitHub prerelease/draft flags are authoritative for the target.
    let Some((_, release)) = releases
        .iter()
        .filter(|r| !r.draft && !r.prerelease && !is_prerelease_tag(&r.tag_name))
        .filter_map(|r| version_key(&r.tag_name).map(|key| (key, r)))
        .max_by_key(|(key, _)| *key)
    else {
        return Some(StableRollbackTarget::NotAvailable);
    };

    let version = clean_version(&release.tag_name);
    let Some(asset) = candidates.iter().find_map(|name| {
        release.assets.iter().find(|asset| asset.name == *name)
    }) else {
        // Do not silently install an older stable release or another OS/arch
        // build if the latest stable target doesn't have this desktop asset.
        return Some(StableRollbackTarget::PendingPlatformAsset { version });
    };

    record_asset_digest(&release.tag_name, asset);
    Some(StableRollbackTarget::Available(UpdateInfo {
        version,
        tag: release.tag_name.clone(),
        asset_name: asset.name.clone(),
        download_url: asset.browser_download_url.clone(),
        size_bytes: asset.size,
    }))
}

/// Available only for test builds. Called on the explicitly opened release
/// history, not by normal (automatic) update checks.
pub fn stable_rollback_target(releases: &[ReleaseNotes]) -> Option<StableRollbackTarget> {
    select_stable_rollback(
        releases,
        CURRENT_VERSION,
        current_platform(),
        std::env::consts::ARCH,
    )
}

/// Fetch published release notes and asset metadata. Installation remains a separate action.
pub async fn release_history() -> Result<Vec<ReleaseNotes>> {
    crate::init_tls_crypto_provider();
    let url = format!("https://api.github.com/repos/{GITHUB_REPO}/releases?per_page=100");
    let mut releases: Vec<ReleaseNotes> = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .user_agent(format!("noctune/{CURRENT_VERSION}"))
        .build()?
        .get(url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    releases.retain(|r| !r.draft && !r.tag_name.is_empty());
    releases.sort_by(|a, b| b.published_at.cmp(&a.published_at));
    Ok(releases)
}

/// Check GitHub Releases for the newest installable version matching the current OS.
/// Scans recent releases (so a partial/in-progress latest release without this OS's asset
/// never hides an older installable update or lies "up to date") and automatically falls
/// back to rate-limit-free `github.com` endpoints if `api.github.com` returns 403/429.
pub async fn check_for_update() -> Result<UpdateCheckOutcome> {
    check_update_channel(false).await
}

/// Explicit, user-initiated test release check. Never used by silent auto-updates.
pub async fn check_for_prerelease() -> Result<UpdateCheckOutcome> {
    check_update_channel(true).await
}

async fn check_update_channel(prerelease: bool) -> Result<UpdateCheckOutcome> {
    crate::init_tls_crypto_provider();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent(format!("noctune/{CURRENT_VERSION}"))
        .build()?;
    let platform = current_platform();

    match check_via_github_api(&client, platform, prerelease).await {
        Ok(outcome) => Ok(outcome),
        Err(api_err) => {
            tracing::warn!(
                "GitHub API update check failed ({api_err:#}), trying github.com fallback"
            );
            check_via_web_fallback(&client, platform, prerelease)
                .await
                .map_err(|fb_err| {
                    anyhow::anyhow!(
                        "Не удалось проверить обновления ({api_err}; fallback: {fb_err})"
                    )
                })
        }
    }
}

/// Download the release asset with progress, atomically replace the running binary/app,
/// and spawn the new version. Caller should exit the old process cleanly on `Ok(())`.
pub async fn download_and_install_update<F>(info: &UpdateInfo, on_progress: F) -> Result<()>
where
    F: Fn(f32) + Send + Sync + 'static,
{
    let safe_asset_name = sanitize_asset_filename(&info.asset_name)?;
    let validated_url = validate_update_download_url(&info.download_url)?;

    crate::init_tls_crypto_provider();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(300))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 10 {
                return attempt.error("Слишком много перенаправлений при скачивании обновления");
            }
            let next = attempt.url();
            if next.scheme() != "https"
                || !next.username().is_empty()
                || next.password().is_some()
                || !next.host_str().is_some_and(is_trusted_update_host)
            {
                return attempt.error("Перенаправление на недоверенный хост обновления");
            }
            attempt.follow()
        }))
        .user_agent(format!("noctune/{CURRENT_VERSION}"))
        .build()?;

    let resp = client
        .get(validated_url)
        .send()
        .await
        .context("Ошибка скачивания обновления")?;

    if !resp.status().is_success() {
        anyhow::bail!("Не удалось скачать файл обновления (HTTP {})", resp.status());
    }

    let expected_content_len = resp.content_length().filter(|&n| n > 0);
    let total = expected_content_len.or_else(|| (info.size_bytes > 0).then_some(info.size_bytes));
    if let Some(expected) = total
        && expected > MAX_UPDATE_BYTES
    {
        anyhow::bail!("Файл обновления превышает допустимый размер");
    }

    let tmp_dir = tokio::task::spawn_blocking(create_unique_temp_update_dir)
        .await
        .context("Сбой создания временной директории обновления")??;
    let archive_path = tmp_dir.path.join(&safe_asset_name);

    let mut hasher = Sha256::new();
    let mut downloaded = 0u64;
    {
        use tokio::io::AsyncWriteExt;
        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&archive_path)
            .await
            .context("Не удалось создать временный файл обновления")?;
        let mut stream = resp.bytes_stream();
        let mut last_pct = 0u32;

        while let Some(chunk) = stream.next().await {
            let data = chunk.context("Обрыв соединения при скачивании")?;
            let next_total = downloaded.saturating_add(data.len() as u64);
            if next_total > MAX_UPDATE_BYTES {
                anyhow::bail!("Файл обновления превышает допустимый размер");
            }
            file.write_all(&data).await?;
            hasher.update(&data);
            downloaded = next_total;
            if let Some(total_bytes) = total
                && total_bytes > 0
            {
                let frac = (downloaded as f32 / total_bytes as f32).clamp(0.0, 1.0);
                if frac.is_finite() {
                    let pct = (frac * 100.0) as u32;
                    if pct != last_pct {
                        last_pct = pct;
                        on_progress(frac);
                    }
                }
            }
        }
        file.flush().await?;
    }

    if let Some(cl) = expected_content_len
        && downloaded != cl
    {
        anyhow::bail!("Неполное скачивание обновления: {downloaded} из {cl} байт");
    }
    if info.size_bytes > 0 && downloaded != info.size_bytes {
        anyhow::bail!(
            "Размер скачанного обновления не совпадает: {downloaded} вместо {}",
            info.size_bytes
        );
    }
    if downloaded == 0 {
        anyhow::bail!("Скачанный файл обновления пуст");
    }
    if let Some(expected_sha256) = expected_asset_digest(&info.tag, &info.asset_name) {
        let actual_sha256 = hex::encode(hasher.finalize());
        if !actual_sha256.eq_ignore_ascii_case(&expected_sha256) {
            anyhow::bail!("Контрольная сумма SHA-256 обновления не совпадает");
        }
    }
    on_progress(1.0);

    let archive_clone = archive_path.clone();
    let tmp_clone = tmp_dir.path.clone();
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
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry.path()?;
        if matches!(
            path.file_name().and_then(|s| s.to_str()),
            Some("noctune" | "ym-native")
        ) {
            let dst = tmp_dir.join("noctune-new");
            entry.unpack(&dst)?;
            extracted_bin = Some(dst);
            break;
        }
    }

    let new_bin = extracted_bin
        .ok_or_else(|| anyhow::anyhow!("В архиве обновления не найден бинарник noctune"))?;

    // Write staged file inside the same directory as `exe` so `rename` is atomic on the same FS!
    let staged = exe_dir.join(format!(".noctune.update.{}", std::process::id()));
    if let Err(e) = std::fs::copy(&new_bin, &staged) {
        let _ = std::fs::remove_file(&staged);
        return Err(anyhow::Error::from(e).context(format!(
            "Нет прав на запись в {} (установи обновление вручную)",
            exe_dir.display()
        )));
    }
    if let Err(e) = std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755)) {
        let _ = std::fs::remove_file(&staged);
        return Err(e.into());
    }
    // On Linux, atomic rename over a running ELF succeeds without ETXTBSY!
    if let Err(e) = std::fs::rename(&staged, &exe) {
        let _ = std::fs::remove_file(&staged);
        return Err(anyhow::Error::from(e).context("Не удалось заменить бинарник noctune"));
    }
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
    let exe = std::env::current_exe().context("Не удалось определить путь noctune.exe")?;
    let exe_dir = exe
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Некорректный путь exe"))?;

    let file = std::fs::File::open(archive_path)?;
    let mut zip = zip::ZipArchive::new(file)?;
    let new_exe = tmp_dir.join("noctune.exe");
    let mut found = false;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        if !entry.is_file() {
            continue;
        }
        let name = entry.name()?.into_owned();
        let normalized = name.replace('\\', "/");
        if matches!(
            Path::new(&normalized)
                .file_name()
                .and_then(|s| s.to_str())
                .map(|s| s.to_ascii_lowercase())
                .as_deref(),
            Some("noctune.exe" | "ym-native.exe")
        ) {
            let mut out = std::fs::File::create(&new_exe)?;
            std::io::copy(&mut entry, &mut out)?;
            found = true;
            break;
        }
    }
    if !found {
        anyhow::bail!("В архиве обновления не найден noctune.exe");
    }

    // On Windows, a running .exe cannot be overwritten directly, but CAN be renamed!
    let old_exe = exe.with_extension("exe.old");
    let _ = std::fs::remove_file(&old_exe);
    let staged = exe_dir.join("noctune.exe.new");
    if let Err(e) = std::fs::copy(&new_exe, &staged) {
        let _ = std::fs::remove_file(&staged);
        return Err(e.into());
    }
    if let Err(e) = std::fs::rename(&exe, &old_exe) {
        let _ = std::fs::remove_file(&staged);
        return Err(anyhow::Error::from(e).context("Не удалось переименовать текущий noctune.exe"));
    }
    if let Err(e) = std::fs::rename(&staged, &exe) {
        let _ = std::fs::rename(&old_exe, &exe);
        let _ = std::fs::remove_file(&staged);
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
    // Expected layout: /Applications/Noctune.app/Contents/MacOS/noctune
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

    let new_app = if extract_dir.join("Noctune.app").is_dir() {
        extract_dir.join("Noctune.app")
    } else if extract_dir.join("YM-Rust.app").is_dir() {
        extract_dir.join("YM-Rust.app")
    } else {
        anyhow::bail!("В архиве обновления не найден Noctune.app");
    };

    if let Some(cur_app) = find_macos_app_bundle(&exe) {
        // Stage next to `cur_app` first so the final swap is always same-filesystem atomic
        // even when `/Applications` or user's folder is on a separate volume from `/var/folders`.
        let staged_app = cur_app.with_extension("app.new");
        let old_app = cur_app.with_extension("app.old");
        let _ = std::fs::remove_dir_all(&staged_app);
        let _ = std::fs::remove_dir_all(&old_app);
        let stage_status = std::process::Command::new("/usr/bin/ditto")
            .arg(&new_app)
            .arg(&staged_app)
            .status()
            .context("Нет прав на запись рядом с Noctune.app (перемести в /Applications)")?;
        if !stage_status.success() {
            let _ = std::fs::remove_dir_all(&staged_app);
            anyhow::bail!("Нет прав на запись рядом с Noctune.app (перемести в /Applications)");
        }
        std::fs::rename(&cur_app, &old_app)
            .context("Нет прав на замену Noctune.app (перемести в /Applications)")?;
        if let Err(e) = std::fs::rename(&staged_app, &cur_app) {
            let _ = std::fs::rename(&old_app, &cur_app);
            let _ = std::fs::remove_dir_all(&staged_app);
            return Err(e.into());
        }
        let _ = std::fs::remove_dir_all(&old_app);
        let _ = std::process::Command::new("/usr/bin/xattr")
            .args(["-cr"])
            .arg(&cur_app)
            .status();
        let _ = std::fs::remove_dir_all(tmp_dir);
        let args: Vec<String> = std::env::args().skip(1).collect();
        let mut cmd = std::process::Command::new("/usr/bin/open");
        cmd.args(["-n"]).arg(&cur_app);
        if !args.is_empty() {
            cmd.arg("--args").args(&args);
        }
        let open_status = cmd
            .status()
            .context("Обновление установлено, но перезапуск не удался")?;
        if !open_status.success() {
            anyhow::bail!(
                "Обновление установлено, но перезапуск не удался (/usr/bin/open: {open_status})"
            );
        }
    } else {
        // Standalone binary invocation (outside .app bundle)
        use std::os::unix::fs::PermissionsExt;
        let modern_bin = new_app.join("Contents/MacOS/noctune");
        let new_bin = if modern_bin.exists() {
            modern_bin
        } else {
            new_app.join("Contents/MacOS/ym-native")
        };
        let staged = exe.with_extension("update.tmp");
        if let Err(e) = std::fs::copy(&new_bin, &staged) {
            let _ = std::fs::remove_file(&staged);
            return Err(e.into());
        }
        if let Err(e) = std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755)) {
            let _ = std::fs::remove_file(&staged);
            return Err(e.into());
        }
        if let Err(e) = std::fs::rename(&staged, &exe) {
            let _ = std::fs::remove_file(&staged);
            return Err(e.into());
        }
        let _ = std::fs::remove_dir_all(tmp_dir);
        let args: Vec<String> = std::env::args().skip(1).collect();
        std::process::Command::new(&exe)
            .args(&args)
            .spawn()
            .context("Обновление установлено, но перезапуск не удался")?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_asset(name: &str) -> GhAsset {
        GhAsset {
            name: name.to_string(),
            browser_download_url: format!("https://example.invalid/{name}"),
            size: 1234,
            digest: None,
        }
    }

    #[test]
    fn resolve_current_version_prefers_non_empty_release_override() {
        assert_eq!(resolve_current_version(Some("0.8.5"), "0.8.4"), "0.8.5");
        assert_eq!(resolve_current_version(Some(""), "0.8.4"), "0.8.4");
        assert_eq!(resolve_current_version(None, "0.8.4"), "0.8.4");
    }

    #[test]
    fn test_semver_comparison() {
        assert!(is_newer_version("v0.2.0", "0.1.0"));
        assert!(is_newer_version("0.2.1", "0.2.0"));
        assert!(is_newer_version("v1.0.0", "0.9.9"));
        assert!(is_newer_version("v0.8.7", "0.8.7-beta"));
        assert!(!is_newer_version("v0.8.7-beta", "0.8.7"));
        assert!(!is_newer_version("v0.8.7-beta", "0.8.7-beta"));
        assert!(!is_newer_version("v0.2.0", "0.2.0"));
        assert!(!is_newer_version("v0.1.9", "0.2.0"));
        assert!(!is_newer_version("windows-portable", "0.1.0"));
    }

    #[test]
    fn beta_versions_compare_by_stage_and_number() {
        assert!(is_newer_version("v0.9.4-(Beta2)", "0.9.4-(Beta1)"));
        assert!(is_newer_version("v0.9.4-beta10", "0.9.4-beta2"));
        assert!(is_newer_version("v0.9.4-beta2-fix1", "0.9.4-beta1"));
        assert!(is_newer_version("v0.9.4-beta.2+meta", "0.9.4-beta1"));
        assert!(is_newer_version("v0.9.4-rc1", "0.9.4-Beta3"));
        assert!(!is_newer_version("v0.9.4-beta1", "0.9.4-beta2"));
        assert!(!is_newer_version("v0.9.4-beta1", "0.9.4"));
        assert!(!is_newer_version("v0.9.4-Beta1", "0.9.4-(Beta1)"));
    }

    #[test]
    fn prerelease_check_ignores_stable_drafts_and_unversioned_preview() {
        let releases = vec![
            GhRelease {
                tag_name: "v0.9.7-beta1".into(),
                draft: true,
                prerelease: true,
                assets: vec![mk_asset("noctune-windows-x64-portable.zip")],
            },
            GhRelease {
                tag_name: "v0.9.6".into(),
                draft: false,
                prerelease: false,
                assets: vec![mk_asset("noctune-windows-x64-portable.zip")],
            },
            GhRelease {
                tag_name: "preview".into(),
                draft: false,
                prerelease: true,
                assets: vec![mk_asset("noctune-windows-x64-portable.zip")],
            },
            GhRelease {
                tag_name: "v0.9.4-(Beta10)".into(),
                draft: false,
                prerelease: true,
                assets: vec![mk_asset("noctune-windows-x64-portable.zip")],
            },
            GhRelease {
                tag_name: "v0.9.4-beta2".into(),
                draft: false,
                prerelease: true,
                assets: vec![mk_asset("noctune-windows-x64-portable.zip")],
            },
        ];
        assert!(matches!(
            select_best_prerelease_for(&releases, "0.9.3", TargetPlatform::Windows, "x86_64"),
            UpdateCheckOutcome::Available(ref i) if i.tag == "v0.9.4-(Beta10)"
        ));
        assert_eq!(
            select_best_prerelease_for(&releases, "0.9.4", TargetPlatform::Windows, "x86_64"),
            UpdateCheckOutcome::UpToDate,
        );
        assert!(matches!(
            select_best_release_for(&releases, "0.9.3", TargetPlatform::Windows, "x86_64"),
            UpdateCheckOutcome::Available(ref i) if i.tag == "v0.9.6"
        ));
    }

    #[test]
    fn prerelease_check_uses_only_installable_platform_archives() {
        let releases = vec![
            GhRelease {
                tag_name: "v0.9.5-beta2".into(),
                draft: false,
                prerelease: true,
                assets: vec![
                    mk_asset("noctune-macos-arm64.dmg"),
                    mk_asset("noctune-linux-aarch64.tar.gz"),
                ],
            },
            GhRelease {
                tag_name: "v0.9.5-beta1".into(),
                draft: false,
                prerelease: true,
                assets: vec![
                    mk_asset("noctune-macos-arm64.zip"),
                    mk_asset("noctune-windows-x64-portable.zip"),
                ],
            },
        ];
        assert!(matches!(
            select_best_prerelease_for(&releases, "0.9.4", TargetPlatform::MacOs, "aarch64"),
            UpdateCheckOutcome::Available(ref i) if i.tag == "v0.9.5-beta1"
        ));
        assert_eq!(
            select_best_prerelease_for(&releases, "0.9.4", TargetPlatform::MacOs, "x86_64"),
            UpdateCheckOutcome::PendingPlatformAsset {
                version: "0.9.5-beta2".into()
            }
        );
        assert!(matches!(
            select_best_prerelease_for(&releases, "0.9.4", TargetPlatform::Windows, "x86_64"),
            UpdateCheckOutcome::Available(ref i) if i.tag == "v0.9.5-beta1"
        ));
        assert_eq!(
            select_best_prerelease_for(&releases, "0.9.4", TargetPlatform::Linux, "x86_64"),
            UpdateCheckOutcome::PendingPlatformAsset {
                version: "0.9.5-beta2".into()
            }
        );
        assert!(matches!(
            select_best_prerelease_for(&releases, "0.9.4", TargetPlatform::Linux, "aarch64"),
            UpdateCheckOutcome::Available(ref i)
                if i.tag == "v0.9.5-beta2" && i.asset_name == "noctune-linux-aarch64.tar.gz"
        ));
    }

    #[test]
    fn pick_asset_enforces_arch_archive_format_and_excludes_speaker_relay() {
        let linux_bad = vec![
            mk_asset("noctune-linux-x86_64.tar.gz"),
            mk_asset("noctune-linux-aarch64.deb"),
            mk_asset("noctune-linux-aarch64.AppImage"),
            mk_asset("noctune-linux-aarch64.tar.gz.sha256"),
            mk_asset("noctune-relay-linux-aarch64.tar.gz"),
            mk_asset("noctune-speaker-linux-aarch64.tar.gz"),
        ];
        assert!(pick_asset_for_platform_and_arch(&linux_bad, TargetPlatform::Linux, "aarch64").is_none());

        let win_bad = vec![
            mk_asset("noctune-speaker-windows-x64.zip"),
            mk_asset("noctune-relay-windows-x64.zip"),
            mk_asset("noctune-windows-x64.exe"),
        ];
        assert!(pick_asset_for_platform_and_arch(&win_bad, TargetPlatform::Windows, "x86_64").is_none());

        let mac_bad = vec![
            mk_asset("noctune-macos-arm64.zip"),
            mk_asset("noctune-macos-x86_64.dmg"),
        ];
        assert!(pick_asset_for_platform_and_arch(&mac_bad, TargetPlatform::MacOs, "x86_64").is_none());
    }

    #[test]
    fn url_and_filename_validation_reject_untrusted_sources() {
        assert!(validate_update_download_url(
            "https://github.com/NeXySssss/Noctune/releases/download/v0.9.5/noctune-linux-x86_64.tar.gz"
        ).is_ok());
        assert!(validate_update_download_url(
            "https://objects.githubusercontent.com/github-production-release-asset/123"
        ).is_ok());
        assert!(validate_update_download_url(
            "http://github.com/NeXySssss/Noctune/releases/download/v0.9.5/noctune-linux-x86_64.tar.gz"
        ).is_err());
        assert!(validate_update_download_url(
            "https://evil.example/noctune-linux-x86_64.tar.gz"
        ).is_err());
        assert!(validate_update_download_url(
            "https://github.com/Other/Repo/releases/download/v1/noctune.tar.gz"
        ).is_err());
        assert!(sanitize_asset_filename("noctune-linux-x86_64.tar.gz").is_ok());
        assert!(sanitize_asset_filename("../evil.tar.gz").is_err());
        assert!(sanitize_asset_filename("sub/dir.zip").is_err());
        assert!(sanitize_asset_filename("installer.exe").is_err());
    }

    #[test]
    fn prerelease_atom_fallback_excludes_stable_and_rolling_preview() {
        let xml = r#"<feed>
            <entry><link href="https://github.com/NeXySssss/Noctune/releases/tag/v0.9.4-(Beta2)"/></entry>
            <entry><link href="https://github.com/NeXySssss/Noctune/releases/tag/v0.9.4-beta10"/></entry>
            <entry><link href="https://github.com/NeXySssss/Noctune/releases/tag/v0.9.4"/></entry>
            <entry><link href="https://github.com/NeXySssss/Noctune/releases/tag/preview"/></entry>
        </feed>"#;
        assert_eq!(
            parse_atom_prerelease_tags(xml),
            vec!["v0.9.4-beta10", "v0.9.4-(Beta2)"]
        );
    }

    #[test]
    fn select_best_release_falls_back_when_latest_lacks_platform_asset() {
        let releases = vec![
            GhRelease {
                tag_name: "v0.9.0".into(),
                draft: true,
                prerelease: false,
                assets: vec![mk_asset("noctune-macos-arm64.zip")],
            },
            GhRelease {
                tag_name: "v0.8.0".into(),
                draft: false,
                prerelease: false,
                assets: vec![
                    mk_asset("noctune-linux-x86_64.tar.gz"),
                    mk_asset("noctune-windows-x64-portable.zip"),
                ],
            },
            GhRelease {
                tag_name: "v0.7.4".into(),
                draft: false,
                prerelease: false,
                assets: vec![
                    mk_asset("noctune-linux-x86_64.tar.gz"),
                    mk_asset("noctune-macos-arm64.zip"),
                    mk_asset("noctune-windows-x64-portable.zip"),
                ],
            },
        ];

        // macOS user on v0.5.0 must still see v0.7.4 even while v0.8.0 lacks macOS asset!
        let from_05 = select_best_release_for(&releases, "0.5.0", TargetPlatform::MacOs, "aarch64");
        assert!(
            matches!(from_05, UpdateCheckOutcome::Available(ref i) if i.version == "0.7.4"),
            "expected v0.7.4 fallback for macOS v0.5.0, got {from_05:?}"
        );

        // macOS user already on v0.7.4 must be told v0.8.0 build is pending, NOT "up to date"!
        let from_074 = select_best_release_for(&releases, "0.7.4", TargetPlatform::MacOs, "aarch64");
        assert_eq!(
            from_074,
            UpdateCheckOutcome::PendingPlatformAsset {
                version: "0.8.0".into()
            }
        );

        // Linux user on v0.5.0 gets v0.8.0 directly (and ignores draft v0.9.0)
        let linux_05 = select_best_release_for(&releases, "0.5.0", TargetPlatform::Linux, "x86_64");
        assert!(
            matches!(linux_05, UpdateCheckOutcome::Available(ref i) if i.version == "0.8.0"),
            "expected v0.8.0 for Linux, got {linux_05:?}"
        );

        // Linux user on v0.8.0 is genuinely up to date
        assert_eq!(
            select_best_release_for(&releases, "0.8.0", TargetPlatform::Linux, "x86_64"),
            UpdateCheckOutcome::UpToDate
        );
    }

    #[test]
    fn stable_rollback_accepts_older_release_and_ignores_drafts_and_betas() {
        let releases: Vec<ReleaseNotes> = serde_json::from_value(serde_json::json!([
            {"tag_name": "v0.9.9", "draft": true, "prerelease": false},
            {"tag_name": "v0.9.8", "draft": false, "prerelease": true,
             "assets": [{"name": "noctune-windows-x64-portable.zip", "browser_download_url": "https://example.invalid/beta"}]},
            {"tag_name": "v0.9.7-beta1", "draft": false, "prerelease": false,
             "assets": [{"name": "noctune-windows-x64-portable.zip", "browser_download_url": "https://example.invalid/tag-beta"}]},
            {"tag_name": "v0.9.3", "draft": false, "prerelease": false,
             "assets": [{"name": "noctune-windows-x64-portable.zip", "browser_download_url": "https://example.invalid/stable"}]},
            {"tag_name": "v0.9.2", "draft": false, "prerelease": false,
             "assets": [{"name": "noctune-windows-x64-portable.zip", "browser_download_url": "https://example.invalid/old"}]}
        ])).expect("valid GitHub release fixtures");
        assert!(matches!(
            select_stable_rollback(&releases, "0.9.4-(Beta3)", TargetPlatform::Windows, "x86_64"),
            Some(StableRollbackTarget::Available(ref i))
                if i.tag == "v0.9.3" && i.download_url == "https://example.invalid/stable"
        ));
        assert_eq!(
            select_stable_rollback(&releases, "0.9.3", TargetPlatform::Windows, "x86_64"),
            None
        );
    }

    #[test]
    fn stable_rollback_uses_github_prerelease_flag_and_same_numeric_version() {
        let releases: Vec<ReleaseNotes> = serde_json::from_value(serde_json::json!([
            {"tag_name": "v0.9.4", "prerelease": false,
             "assets": [{"name": "noctune-linux-x86_64.tar.gz", "browser_download_url": "https://example.invalid/linux"}]},
            {"tag_name": "v0.9.5", "prerelease": true}
        ])).expect("valid GitHub release fixtures");
        for current in ["0.9.4-(Beta3)", "0.9.5"] {
            assert!(matches!(
                select_stable_rollback(&releases, current, TargetPlatform::Linux, "x86_64"),
                Some(StableRollbackTarget::Available(ref i)) if i.tag == "v0.9.4"
            ));
        }
    }

    #[test]
    fn stable_rollback_requires_the_latest_stable_platform_archive() {
        let releases: Vec<ReleaseNotes> = serde_json::from_value(serde_json::json!([
            {"tag_name": "v0.9.4", "prerelease": false, "assets": [
                {"name": "noctune-linux-aarch64.tar.gz", "browser_download_url": "https://example.invalid/arm"},
                {"name": "noctune-macos-arm64.zip", "browser_download_url": "https://example.invalid/mac"},
                {"name": "noctune-speaker-windows-x64.zip", "browser_download_url": "https://example.invalid/speaker"}
            ]},
            {"tag_name": "v0.9.3", "prerelease": false, "assets": [
                {"name": "noctune-linux-x86_64.tar.gz", "browser_download_url": "https://example.invalid/old-linux"},
                {"name": "noctune-windows-x64-portable.zip", "browser_download_url": "https://example.invalid/old-win"}
            ]}
        ])).expect("valid GitHub release fixtures");
        assert!(matches!(
            select_stable_rollback(&releases, "0.9.5-beta1", TargetPlatform::MacOs, "aarch64"),
            Some(StableRollbackTarget::Available(ref i)) if i.asset_name == "noctune-macos-arm64.zip"
        ));
        assert!(matches!(
            select_stable_rollback(&releases, "0.9.5-beta1", TargetPlatform::Linux, "aarch64"),
            Some(StableRollbackTarget::Available(ref i)) if i.asset_name == "noctune-linux-aarch64.tar.gz"
        ));
        assert_eq!(
            select_stable_rollback(&releases, "0.9.5-beta1", TargetPlatform::MacOs, "x86_64"),
            Some(StableRollbackTarget::PendingPlatformAsset { version: "0.9.4".into() })
        );
        for platform in [TargetPlatform::Linux, TargetPlatform::Windows] {
            assert_eq!(
                select_stable_rollback(&releases, "0.9.5-beta1", platform, "x86_64"),
                Some(StableRollbackTarget::PendingPlatformAsset { version: "0.9.4".into() })
            );
        }
        assert_eq!(
            select_stable_rollback(&releases, "0.9.5-beta1", TargetPlatform::Other, "aarch64"),
            None
        );
    }

    #[test]
    fn parse_atom_release_tags_extracts_and_sorts_semver_descending() {
        let xml = r#"
            <feed>
              <entry><link href="https://github.com/NeXySssss/Noctune/releases/tag/v0.7.4"/></entry>
              <entry><link href="https://github.com/NeXySssss/Noctune/releases/tag/v0.8.0"/></entry>
              <entry><link href="https://github.com/NeXySssss/Noctune/releases/tag/v0.8.0"/></entry>
              <entry><link href="https://github.com/NeXySssss/Noctune/releases/tag/v0.8.7-beta"/></entry>
              <entry><link href="https://github.com/NeXySssss/Noctune/releases/tag/nightly"/></entry>
              <entry><link href="https://github.com/NeXySssss/Noctune/releases/tag/v0.5.0"/></entry>
            </feed>
        "#;
        assert_eq!(
            parse_atom_release_tags(xml),
            vec!["v0.8.0", "v0.7.4", "v0.5.0"]
        );
    }
}
