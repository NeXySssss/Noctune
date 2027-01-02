use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;
use noctune_api::{AudioQuality, RotorFeedbackPayload, Track};
use noctune_audio::EqSettings;

static STORAGE_ROOT_OVERRIDE: OnceLock<PathBuf> = OnceLock::new();
static LOCAL_AUDIO_ROOT_OVERRIDE: OnceLock<PathBuf> = OnceLock::new();

/// Set an explicit writable storage root for mobile platforms (Android `getFilesDir()`,
/// iOS `Documents/`) without mutating process-global environment variables.
pub fn set_storage_root(root: PathBuf) {
    let _ = STORAGE_ROOT_OVERRIDE.set(root);
}

/// Set an explicit user-accessible default directory for local replacement audio files
/// (e.g. Android `Context.getExternalFilesDir("local_audio")` which requires zero runtime
/// permissions and is visible over USB MTP / file managers, unlike private `getFilesDir()`).
pub fn set_local_audio_root(root: PathBuf) {
    if !root.as_os_str().is_empty() {
        let _ = LOCAL_AUDIO_ROOT_OVERRIDE.set(root);
    }
}

/// Persisted playback session (last playing track, exact timestamp, queue, and active wave)
/// so closing/reopening the app or rebooting resumes cleanly without losing playback state.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PlaybackSession {
    pub queue: Vec<Track>,
    pub queue_index: usize,
    pub position_secs: f64,
    pub wave_active: bool,
    pub wave_title: String,
    pub wave_seeds: Vec<String>,
    pub wave_session_id: Option<String>,
    pub ai_injected_ids: Vec<String>,
}

impl PlaybackSession {
    pub fn load() -> Option<Self> {
        Self::load_path(session_path())
    }

    pub fn load_path(path: PathBuf) -> Option<Self> {
        let raw = std::fs::read_to_string(path).ok()?;
        let s: Self = serde_json::from_str(&raw).ok()?;
        if s.queue.is_empty() || s.queue_index >= s.queue.len() {
            return None;
        }
        Some(s)
    }

    pub fn save(&self) -> Result<()> {
        self.save_path(session_path())
    }

    pub fn save_path(&self, p: PathBuf) -> Result<()> {
        if self.queue.is_empty() {
            return Ok(());
        }
        // Keep a window of up to 200 tracks centered around queue_index so even 2,500+ track
        // playlists save in <1ms and stay compact on disk.
        const MAX_SAVED: usize = 200;
        let (window_queue, adj_index) = if self.queue.len() <= MAX_SAVED {
            (
                self.queue.clone(),
                self.queue_index.min(self.queue.len() - 1),
            )
        } else {
            let idx = self.queue_index.min(self.queue.len() - 1);
            let start = idx.saturating_sub(40);
            let end = (start + MAX_SAVED).min(self.queue.len());
            let start = end.saturating_sub(MAX_SAVED);
            (self.queue[start..end].to_vec(), idx - start)
        };
        let compact = Self {
            queue: window_queue,
            queue_index: adj_index,
            position_secs: if self.position_secs.is_finite() {
                self.position_secs.max(0.0)
            } else {
                0.0
            },
            wave_active: self.wave_active,
            wave_title: self.wave_title.clone(),
            wave_seeds: self.wave_seeds.clone(),
            wave_session_id: self.wave_session_id.clone(),
            ai_injected_ids: self.ai_injected_ids.clone(),
        };
        write_private_file(&p, &serde_json::to_vec(&compact)?)?;
        Ok(())
    }

    pub fn clear() {
        let _ = std::fs::remove_file(session_path());
    }
}

/// User-created folder holding pinned/grouped albums and playlists (`"alb:<id>"` or `"pl:<owner>:<kind>"`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryFolder {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub items: Vec<String>,
}

/// Saved or recently-launched Yandex Wave preset (supports filter combos, multi-seeds,
/// track/artist/album/playlist seeds, and warmed-up session cloning/feedback history).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WavePreset {
    pub id: String,
    pub name: String,
    pub seeds: Vec<String>,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default)]
    pub cover_url: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub saved_feedbacks: Vec<RotorFeedbackPayload>,
    #[serde(default)]
    pub incognito: bool,
    #[serde(default)]
    pub ai_content_reduced: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LayoutMode {
    #[default]
    Classic,
    RightPlayer,
    MobileHub,
    LiquidGlass,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GlassMaterialMode {
    Clear,
    #[default]
    #[serde(alias = "frosted")]
    Regular,
    Solid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RepeatMode {
    #[default]
    None,
    Playlist,
    Track,
}

impl RepeatMode {
    pub fn cycle(self) -> Self {
        match self {
            Self::None => Self::Playlist,
            Self::Playlist => Self::Track,
            Self::Track => Self::None,
        }
    }

    pub fn mpris_str(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Playlist => "Playlist",
            Self::Track => "Track",
        }
    }

    pub fn from_mpris(s: &str) -> Self {
        match s {
            "Playlist" => Self::Playlist,
            "Track" => Self::Track,
            _ => Self::None,
        }
    }
}

/// Saved timestamp bookmark inside a track with an optional note.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TrackBookmark {
    pub id: String,
    pub track: Track,
    pub position_secs: f64,
    pub note: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MusicProviderMode {
    /// Только Яндекс Музыка (YouTube Music полностью выключен).
    YandexOnly,
    /// Только YouTube Music (работает без аккаунта Яндекс Музыки и без запросов к ЯМ).
    YoutubeOnly,
    /// Яндекс Музыка + YouTube Music вместе.
    #[default]
    Hybrid,
}

impl MusicProviderMode {
    pub const ALL: [Self; 3] = [Self::Hybrid, Self::YandexOnly, Self::YoutubeOnly];

    pub const fn uses_yandex(self) -> bool {
        matches!(self, Self::YandexOnly | Self::Hybrid)
    }

    pub const fn uses_youtube(self) -> bool {
        matches!(self, Self::YoutubeOnly | Self::Hybrid)
    }

    pub const fn is_youtube_only(self) -> bool {
        matches!(self, Self::YoutubeOnly)
    }

    pub const fn is_yandex_only(self) -> bool {
        matches!(self, Self::YandexOnly)
    }

    pub const fn is_hybrid(self) -> bool {
        matches!(self, Self::Hybrid)
    }

    pub const fn label_ru(self) -> &'static str {
        match self {
            Self::Hybrid => "ЯМ (основная) + YT (доп.)",
            Self::YandexOnly => "Только Яндекс Музыка",
            Self::YoutubeOnly => "Только YouTube Music",
        }
    }

    pub const fn short_label_ru(self) -> &'static str {
        match self {
            Self::Hybrid => "ЯМ + YT",
            Self::YandexOnly => "Только ЯМ",
            Self::YoutubeOnly => "Только YT",
        }
    }

    pub const fn description_ru(self) -> &'static str {
        match self {
            Self::Hybrid => "Оба сервиса вместе: единый поиск, Супер-Волна, авто-подмена и оригиналы",
            Self::YandexOnly => "Чистый клиент Яндекс Музыки — YouTube Music полностью отключён",
            Self::YoutubeOnly => "Чистый клиент YouTube Music — без входа в Яндекс и запросов к ЯМ",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct YouTubeMusicSettings {
    pub enabled: bool,
    pub proxy_url: String,
    pub lan_gateway_host_enabled: bool,
    pub lan_gateway_port: u16,
    pub use_lan_gateway: bool,
    pub auto_fallback: bool,
    pub auto_uncensor: bool,
    pub unified_search: bool,
    pub super_wave_yt_percent: u8,
    pub yt_dlp_fallback: bool,
    /// Tracks whether the user explicitly toggled `yt_dlp_fallback`.
    /// Legacy desktop configs saved with the old `false` default auto-upgrade to `true`
    /// unless explicitly turned off by the user.
    #[serde(default)]
    pub yt_dlp_fallback_explicit: bool,
    pub cookie_header: String,
    pub oauth_token: String,
    pub account_name: String,
    pub account_handle: String,
    pub account_avatar_url: String,
    pub account_is_premium: bool,
    /// UTC epoch seconds when local YouTube Music auth was last set or explicitly cleared.
    /// Used by opt-in E2E cloud sync so an empty/fresh device never overwrites an active session.
    pub auth_updated_at: i64,
}

impl std::fmt::Debug for YouTubeMusicSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let proxy_redacted = if self.proxy_url.is_empty() {
            ""
        } else if self.proxy_url.contains('@') {
            "<redacted-auth-proxy>"
        } else {
            self.proxy_url.as_str()
        };
        f.debug_struct("YouTubeMusicSettings")
            .field("enabled", &self.enabled)
            .field("proxy_url", &proxy_redacted)
            .field("lan_gateway_host_enabled", &self.lan_gateway_host_enabled)
            .field("lan_gateway_port", &self.lan_gateway_port)
            .field("use_lan_gateway", &self.use_lan_gateway)
            .field("auto_fallback", &self.auto_fallback)
            .field("auto_uncensor", &self.auto_uncensor)
            .field("unified_search", &self.unified_search)
            .field("super_wave_yt_percent", &self.super_wave_yt_percent)
            .field("yt_dlp_fallback", &self.yt_dlp_fallback)
            .field(
                "cookie_header",
                &if self.cookie_header.is_empty() {
                    ""
                } else {
                    "<redacted>"
                },
            )
            .field(
                "oauth_token",
                &if self.oauth_token.is_empty() {
                    ""
                } else {
                    "<redacted>"
                },
            )
            .field("account_name", &self.account_name)
            .field("account_handle", &self.account_handle)
            .field("account_is_premium", &self.account_is_premium)
            .finish()
    }
}

impl Default for YouTubeMusicSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            proxy_url: String::new(),
            lan_gateway_host_enabled: false,
            lan_gateway_port: 47480,
            use_lan_gateway: true,
            auto_fallback: true,
            auto_uncensor: true,
            unified_search: true,
            super_wave_yt_percent: 15,
            yt_dlp_fallback: !cfg!(any(target_os = "android", target_os = "ios")),
            yt_dlp_fallback_explicit: false,
            cookie_header: String::new(),
            oauth_token: String::new(),
            account_name: String::new(),
            account_handle: String::new(),
            account_avatar_url: String::new(),
            account_is_premium: false,
            auth_updated_at: 0,
        }
    }
}

impl YouTubeMusicSettings {
    /// Effective desktop yt-dlp fallback flag: always disabled on mobile; enabled on desktop
    /// by default (and for legacy configs that never explicitly turned it off).
    pub fn effective_yt_dlp_fallback(&self) -> bool {
        if cfg!(any(target_os = "android", target_os = "ios")) {
            false
        } else if self.yt_dlp_fallback_explicit {
            self.yt_dlp_fallback
        } else {
            true
        }
    }
}

fn host_matches_domain(host: &str, domain: &str) -> bool {
    host == domain
        || (host.len() > domain.len()
            && host.ends_with(domain)
            && host.as_bytes()[host.len() - domain.len() - 1] == b'.')
}

/// Returns `true` only for YouTube / Google media & InnerTube hosts (never `yandex.*`).
pub fn is_youtube_media_host(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.bytes().any(|b| b.is_ascii_control()) {
        return false;
    }
    let normalized = if let Some(rest) = trimmed.strip_prefix("//") {
        if rest.starts_with('/') || rest.starts_with('\\') {
            return false;
        }
        format!("https://{rest}")
    } else {
        trimmed.to_owned()
    };
    if let Some((_, after_scheme)) = normalized.split_once("://") {
        let raw_authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
        if raw_authority.contains('\\') {
            return false;
        }
    }
    let Ok(parsed) = reqwest::Url::parse(&normalized) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    let Some(host_str) = parsed.host_str() else {
        return false;
    };
    let host = host_str.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() || host.starts_with("yandex.") || host.contains(".yandex.") {
        return false;
    }

    host_matches_domain(&host, "ytimg.com")
        || host_matches_domain(&host, "ggpht.com")
        || host == "lh3.googleusercontent.com"
        || host_matches_domain(&host, "googlevideo.com")
        || host_matches_domain(&host, "youtube.com")
        || host == "youtu.be"
        || host == "youtubei.googleapis.com"
}

/// Configuration and toggles for all Spicetify-inspired Noctune modules.
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ModulesConfig {
    pub power_bar: bool,
    pub visualizer: bool,
    pub debug_hud: bool,
    pub visualizer_style: String,
    pub listening_stats: bool,
    pub speed_pitch: bool,
    pub ab_loop: bool,
    pub sleep_timer: bool,
    pub playlist_tools: bool,
    pub tagify: bool,
    pub queue_time: bool,
    pub trashbin: bool,
    pub pip_lyrics: bool,
    pub lyrics_plus: bool,
    pub lyrics_translate_lang: String,
    pub dj_info_credits: bool,
    pub cat_jam: bool,
    pub bookmarks_enabled: bool,
    pub dynamic_lights: bool,
    pub wled_url: String,
    pub ha_url: String,
    pub ha_token: String,
    pub ha_entity: String,
    pub jam_enabled: bool,
    pub jam_port: u16,
    pub jam_last_url: String,
    pub blocked_artists: Vec<String>,
    pub blocked_tracks: Vec<String>,
    /// Human-readable `"Artist — Title"` labels for Trashbin-blocked track IDs.
    #[serde(default)]
    pub blocked_track_labels: HashMap<String, String>,
    pub bookmarks: Vec<TrackBookmark>,
    pub prefer_original_tracks: bool,
    pub uncensor_manifest_url: String,
    pub uncensor_manifest_urls: Vec<String>,
    pub uncensor_external_warn_acked: bool,
    pub local_audio_overrides: HashMap<String, String>,
    /// Optional custom directory scanned for local replacement audio files.
    /// Empty means use [`default_local_audio_dir`].
    #[serde(default)]
    pub local_audio_dir: String,
    /// Explicit per-track Yandex catalog replacements (`track_id -> target_track_id`).
    /// When `target_track_id == track_id`, auto-uncensor is suppressed and the original plays.
    #[serde(default)]
    pub uncensor_track_overrides: HashMap<String, String>,
    /// Human-readable labels for `uncensor_track_overrides` entries.
    #[serde(default)]
    pub uncensor_track_override_labels: HashMap<String, String>,
}

impl ModulesConfig {
    /// Combined deduplicated list of external uncensor manifests (`uncensor_manifest_urls`
    /// plus legacy `uncensor_manifest_url` if set and not already present).
    pub fn effective_uncensor_manifest_urls(&self) -> Vec<String> {
        let mut out = Vec::new();
        for u in &self.uncensor_manifest_urls {
            let t = u.trim();
            if !t.is_empty() && !out.iter().any(|x: &String| x == t) {
                out.push(t.to_string());
            }
        }
        let legacy = self.uncensor_manifest_url.trim();
        if !legacy.is_empty() && !out.iter().any(|x| x == legacy) {
            out.push(legacy.to_string());
        }
        out
    }

    /// Resolve the active local audio folder (custom user path with `~` / `~/` expansion, or platform default).
    pub fn effective_local_audio_dir(&self) -> PathBuf {
        let raw = self.local_audio_dir.trim();
        if raw.is_empty() {
            return default_local_audio_dir();
        }
        if raw == "~"
            && let Some(home) = dirs::home_dir()
        {
            return home;
        }
        if let Some(rest) = raw.strip_prefix("~/")
            && let Some(home) = dirs::home_dir()
        {
            return home.join(rest);
        }
        PathBuf::from(raw)
    }

    /// Count of explicit per-track replacements (local files + manual catalog versions).
    pub fn manual_uncensor_override_count(&self) -> usize {
        let mut ids: std::collections::HashSet<&str> = self
            .local_audio_overrides
            .keys()
            .map(String::as_str)
            .collect();
        ids.extend(self.uncensor_track_overrides.keys().map(String::as_str));
        ids.len()
    }
}

impl Default for ModulesConfig {
    fn default() -> Self {
        Self {
            power_bar: false,
            visualizer: false,
            debug_hud: false,
            visualizer_style: "bars".to_string(),
            listening_stats: false,
            speed_pitch: false,
            ab_loop: false,
            sleep_timer: false,
            playlist_tools: false,
            tagify: false,
            queue_time: false,
            trashbin: false,
            pip_lyrics: false,
            lyrics_plus: false,
            lyrics_translate_lang: "ru".to_string(),
            dj_info_credits: false,
            cat_jam: false,
            bookmarks_enabled: false,
            dynamic_lights: false,
            wled_url: String::new(),
            ha_url: String::new(),
            ha_token: String::new(),
            ha_entity: String::new(),
            jam_enabled: false,
            jam_port: 47470,
            jam_last_url: String::new(),
            blocked_artists: Vec::new(),
            blocked_tracks: Vec::new(),
            blocked_track_labels: HashMap::new(),
            bookmarks: Vec::new(),
            prefer_original_tracks: false,
            uncensor_manifest_url: String::new(),
            uncensor_manifest_urls: Vec::new(),
            uncensor_external_warn_acked: false,
            local_audio_overrides: HashMap::new(),
            local_audio_dir: String::new(),
            uncensor_track_overrides: HashMap::new(),
            uncensor_track_override_labels: HashMap::new(),
        }
    }
}

impl std::fmt::Debug for ModulesConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModulesConfig")
            .field("power_bar", &self.power_bar)
            .field("visualizer", &self.visualizer)
            .field("debug_hud", &self.debug_hud)
            .field("visualizer_style", &self.visualizer_style)
            .field("listening_stats", &self.listening_stats)
            .field("speed_pitch", &self.speed_pitch)
            .field("ab_loop", &self.ab_loop)
            .field("sleep_timer", &self.sleep_timer)
            .field("playlist_tools", &self.playlist_tools)
            .field("tagify", &self.tagify)
            .field("queue_time", &self.queue_time)
            .field("trashbin", &self.trashbin)
            .field("pip_lyrics", &self.pip_lyrics)
            .field("lyrics_plus", &self.lyrics_plus)
            .field("lyrics_translate_lang", &self.lyrics_translate_lang)
            .field("dj_info_credits", &self.dj_info_credits)
            .field("cat_jam", &self.cat_jam)
            .field("bookmarks_enabled", &self.bookmarks_enabled)
            .field("dynamic_lights", &self.dynamic_lights)
            .field("wled_url", &self.wled_url)
            .field("ha_url", &self.ha_url)
            .field(
                "ha_token",
                &if self.ha_token.is_empty() {
                    ""
                } else {
                    "<redacted>"
                },
            )
            .field("ha_entity", &self.ha_entity)
            .field("jam_enabled", &self.jam_enabled)
            .field("jam_port", &self.jam_port)
            .field("jam_last_url", &self.jam_last_url)
            .field("blocked_artists", &self.blocked_artists)
            .field("blocked_tracks", &self.blocked_tracks)
            .field("blocked_track_labels", &self.blocked_track_labels)
            .field("bookmarks", &self.bookmarks)
            .field("prefer_original_tracks", &self.prefer_original_tracks)
            .field("uncensor_manifest_url", &self.uncensor_manifest_url)
            .field("uncensor_manifest_urls", &self.uncensor_manifest_urls)
            .field(
                "uncensor_external_warn_acked",
                &self.uncensor_external_warn_acked,
            )
            .field("local_audio_overrides", &self.local_audio_overrides)
            .field("local_audio_dir", &self.local_audio_dir)
            .field("uncensor_track_overrides", &self.uncensor_track_overrides)
            .field(
                "uncensor_track_override_labels",
                &self.uncensor_track_override_labels,
            )
            .finish()
    }
}

fn strip_proxy_credentials(proxy_url: &str) -> String {
    let trimmed = proxy_url.trim();
    if trimmed.is_empty() || !trimmed.contains('@') {
        return trimmed.to_owned();
    }
    if let Ok(mut parsed) = reqwest::Url::parse(trimmed) {
        let _ = parsed.set_username("");
        let _ = parsed.set_password(None);
        return parsed.to_string();
    }
    String::new()
}

fn serialize_scrubbed_settings<S>(
    settings: &AppSettings,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    let mut scrubbed = settings.clone();
    scrubbed.modules.ha_token.clear();
    scrubbed.yt_music.cookie_header.clear();
    scrubbed.yt_music.oauth_token.clear();
    scrubbed.yt_music.proxy_url = strip_proxy_credentials(&scrubbed.yt_music.proxy_url);
    scrubbed.yt_music.account_name.clear();
    scrubbed.yt_music.account_handle.clear();
    scrubbed.yt_music.account_avatar_url.clear();
    scrubbed.yt_music.account_is_premium = false;
    scrubbed.serialize(serializer)
}

/// Portable full backup of Noctune settings, track tags, and track ratings.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NoctuneBackup {
    pub version: u32,
    pub exported_at: i64,
    #[serde(serialize_with = "serialize_scrubbed_settings")]
    pub settings: AppSettings,
    #[serde(default)]
    pub track_tags: HashMap<String, Vec<String>>,
    #[serde(default)]
    pub track_ratings: HashMap<String, u8>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatCoat {
    #[default]
    Ginger,
    Grey,
    White,
    Black,
    Random,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MobileInterface {
    #[default]
    Classic,
    Monolith,
    LiquidGlass,
}

impl MobileInterface {
    pub fn default_colors(self) -> (&'static str, &'static str) {
        match self {
            Self::Classic => ("gold", "obsidian"),
            Self::Monolith => AppSettings::mobile_theme_defaults(),
            Self::LiquidGlass => ("amber", "graphite"),
        }
    }

    pub const fn storage_key(self) -> &'static str {
        match self {
            Self::Classic => "classic",
            Self::Monolith => "monolith",
            Self::LiquidGlass => "liquid_glass",
        }
    }
}

fn default_adaptive_quality() -> bool {
    cfg!(any(target_os = "android", target_os = "ios"))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub quality: AudioQuality,
    #[serde(default = "default_adaptive_quality")]
    pub adaptive_quality: bool,
    pub volume: f32,
    pub muted: bool,
    pub shuffle: bool,
    pub smart_shuffle: bool,
    pub repeat: RepeatMode,
    pub normalization: bool,
    pub crossfade_secs: f32,
    pub dj_enabled: bool,
    pub dj_style: String,
    pub dj_set_mode: String,
    pub dj_transition_secs: f32,
    pub dj_beatmatch: bool,
    pub eq: EqSettings,
    pub max_cache_mb: u64,
    pub minimize_to_tray: bool,
    pub macos_menubar_widget: bool,
    pub stream_widget_enabled: bool,
    pub stream_widget_show_cover: bool,
    pub stream_widget_show_progress: bool,
    pub ynison_enabled: bool,
    pub discord_rpc_enabled: bool,
    pub discord_show_paused: bool,
    pub discord_show_cover: bool,
    pub discord_show_time: bool,
    #[serde(default)]
    pub show_scrollbar: bool,
    #[serde(default)]
    pub desktop_fps: u16,
    pub desktop_vsync: bool,
    #[serde(default)]
    pub last_seen_release: String,
    #[serde(default)]
    pub beta_updates_enabled: bool,
    pub ui_scale: f32,
    pub theme_accent: String,
    pub theme_bg: String,
    #[serde(default)]
    pub layout_mode: LayoutMode,
    #[serde(default)]
    pub desktop_glass_material: GlassMaterialMode,
    pub holiday_lights: bool,
    pub holiday_cat_repairs: bool,
    pub holiday_cat_coat: CatCoat,
    pub holiday_tree: bool,
    pub snow_effect: bool,
    pub mobile_reduce_motion: bool,
    #[serde(default)]
    pub mobile_reduce_transparency: bool,
    pub mobile_nav_labels: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mobile_lg_nav_labels: Option<bool>,
    pub mobile_interface: MobileInterface,
    #[serde(default)]
    pub mobile_onboarding_done: bool,
    #[serde(default)]
    pub mobile_notif_prompted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mobile_alternate_theme: Option<(String, String)>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub mobile_interface_bgs: HashMap<String, String>,
    pub mobile_follow_lyrics: bool,
    pub mobile_lyrics_offset_ms: i32,
    #[serde(default)]
    pub mobile_audio_profile: u8,
    pub ios_live_activity: bool,
    pub last_fireworks_year: Option<i32>,
    pub sidebar_width: f32,
    #[serde(default)]
    pub desktop_sidebar_collapsed: bool,
    pub right_panel_width: f32,
    pub pinned_items: Vec<String>,
    pub custom_names: HashMap<String, String>,
    pub folders: Vec<LibraryFolder>,
    pub wave_presets: Vec<WavePreset>,
    pub recent_waves: Vec<WavePreset>,
    pub wave_ai_reduced: bool,
    pub wave_incognito: bool,
    pub wave_allow_explicit: bool,
    pub wave_child_safe: bool,
    pub wave_mood_level: u8,
    pub wave_energy_level: u8,
    pub modules: ModulesConfig,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_mode: Option<MusicProviderMode>,
    #[serde(default)]
    pub yt_music: YouTubeMusicSettings,
}

impl AppSettings {
    /// Active music service mode (`YandexOnly`, `YoutubeOnly`, or `Hybrid`),
    /// seamlessly migrating legacy `settings.json` files that only stored `yt_music.enabled`.
    pub fn effective_provider_mode(&self) -> MusicProviderMode {
        match self.provider_mode {
            Some(mode) => mode,
            None => {
                if self.yt_music.enabled {
                    MusicProviderMode::Hybrid
                } else {
                    MusicProviderMode::YandexOnly
                }
            }
        }
    }

    pub fn set_provider_mode(&mut self, mode: MusicProviderMode) {
        self.provider_mode = Some(mode);
        self.yt_music.enabled = mode.uses_youtube();
    }
    pub fn switch_mobile_interface(&mut self, next: MobileInterface) {
        if self.mobile_interface == next {
            return;
        }
        // Preserve the user's chosen accent across Classic <-> Monolith <-> LiquidGlass swaps;
        // store and restore each interface's background preset independently.
        let prev = self.mobile_interface;
        let prev_bg = self.theme_bg.clone();
        self.mobile_interface_bgs
            .insert(prev.storage_key().to_owned(), prev_bg.clone());

        let legacy_alt_bg = if matches!(next, MobileInterface::Classic | MobileInterface::Monolith)
            && matches!(prev, MobileInterface::Classic | MobileInterface::Monolith)
        {
            self.mobile_alternate_theme.take().map(|(_, bg)| bg)
        } else {
            None
        };
        let next_bg = self
            .mobile_interface_bgs
            .get(next.storage_key())
            .cloned()
            .or(legacy_alt_bg)
            .unwrap_or_else(|| next.default_colors().1.to_owned());

        self.theme_bg = next_bg;
        self.mobile_alternate_theme = Some((self.theme_accent.clone(), prev_bg));
        self.mobile_interface = next;
    }

    /// Default accent and background for Monolith.
    pub fn mobile_theme_defaults() -> (&'static str, &'static str) {
        ("amber", "monolith")
    }

    /// Android supplies its own media volume curve. Older mobile builds silently
    /// stored the desktop default (0.15, or -34 dB) without a volume control.
    pub fn playback_volume(&self, android: bool) -> f32 {
        if android && self.volume == 0.15 { 1.0 } else { self.volume }
    }

    /// One-time migration for Android installs upgrading from legacy desktop defaults
    /// (`normalization = true` at -14 LUFS, which attenuates modern tracks 6–8 dB below
    /// official Yandex Music, and desktop software `volume = 0.15`).
    /// Preserves any subsequent user choice once `mobile_audio_profile >= 1`.
    pub fn migrate_mobile_audio_defaults(&mut self, android: bool) -> bool {
        if !android || self.mobile_audio_profile >= 1 {
            return false;
        }
        self.mobile_audio_profile = 1;
        self.normalization = false;
        if self.volume == 0.15 {
            self.volume = 1.0;
        }
        true
    }
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            quality: AudioQuality::Lossless,
            adaptive_quality: default_adaptive_quality(),
            volume: if cfg!(any(target_os = "android", target_os = "ios")) { 1.0 } else { 0.15 },
            muted: false,
            shuffle: false,
            smart_shuffle: false,
            repeat: RepeatMode::None,
            normalization: !cfg!(any(target_os = "android", target_os = "ios")),
            crossfade_secs: 0.0,
            dj_enabled: false,
            dj_style: "auto".to_string(),
            dj_set_mode: "party".to_string(),
            dj_transition_secs: 8.0,
            dj_beatmatch: true,
            eq: EqSettings::flat(),
            max_cache_mb: 1024,
            minimize_to_tray: true,
            macos_menubar_widget: true,
            stream_widget_enabled: false,
            stream_widget_show_cover: true,
            stream_widget_show_progress: true,
            ynison_enabled: true,
            discord_rpc_enabled: true,
            discord_show_paused: true,
            discord_show_cover: true,
            discord_show_time: true,
            show_scrollbar: false,
            desktop_fps: 0,
            desktop_vsync: true,
            last_seen_release: String::new(),
            beta_updates_enabled: false,
            ui_scale: 1.0,
            theme_accent: "gold".to_owned(),
            theme_bg: "obsidian".to_owned(),
            layout_mode: LayoutMode::Classic,
            desktop_glass_material: GlassMaterialMode::Regular,
            holiday_lights: true,
            holiday_cat_repairs: true,
            holiday_cat_coat: CatCoat::default(),
            holiday_tree: true,
            snow_effect: true,
            mobile_reduce_motion: false,
            mobile_reduce_transparency: false,
            mobile_nav_labels: false,
            mobile_lg_nav_labels: None,
            mobile_interface: MobileInterface::default(),
            mobile_onboarding_done: false,
            mobile_notif_prompted: false,
            mobile_alternate_theme: None,
            mobile_interface_bgs: HashMap::new(),
            mobile_follow_lyrics: true,
            mobile_lyrics_offset_ms: 0,
            mobile_audio_profile: if cfg!(any(target_os = "android", target_os = "ios")) { 1 } else { 0 },
            ios_live_activity: true,
            last_fireworks_year: None,
            sidebar_width: 274.0,
            desktop_sidebar_collapsed: false,
            right_panel_width: 302.0,
            pinned_items: Vec::new(),
            custom_names: HashMap::new(),
            folders: Vec::new(),
            wave_presets: Vec::new(),
            recent_waves: Vec::new(),
            wave_ai_reduced: true,
            wave_incognito: false,
            wave_allow_explicit: true,
            wave_child_safe: false,
            wave_mood_level: 2,
            wave_energy_level: 2,
            modules: ModulesConfig::default(),
            provider_mode: Some(MusicProviderMode::Hybrid),
            yt_music: YouTubeMusicSettings::default(),
        }
    }
}

pub struct WavePresetDraft {
    pub name: String,
    pub seeds: Vec<String>,
    pub subtitle: String,
    pub cover_url: Option<String>,
    pub session_id: Option<String>,
    pub saved_feedbacks: Vec<RotorFeedbackPayload>,
    pub incognito: bool,
    pub ai_content_reduced: bool,
}

impl AppSettings {
    /// Local calendar dates for the New Year holiday event (Dec 15 – Jan 15 inclusive).
    pub fn is_holiday_event(date: chrono::NaiveDate) -> bool {
        use chrono::Datelike;
        matches!((date.month(), date.day()), (12, 15..=31) | (1, 1..=15))
    }

    /// Local calendar dates, including both ends of the holiday season.
    pub fn show_holiday_lights(&self, date: chrono::NaiveDate) -> bool {
        self.holiday_lights && Self::is_holiday_event(date)
    }

    pub fn show_holiday_snow(&self, date: chrono::NaiveDate) -> bool {
        self.snow_effect && Self::is_holiday_event(date)
    }

    pub fn show_holiday_tree(&self, date: chrono::NaiveDate) -> bool {
        self.holiday_tree && Self::is_holiday_event(date)
    }

    pub fn is_pinned(&self, key: &str) -> bool {
        self.pinned_items.iter().any(|k| k == key)
    }

    pub fn toggle_pin(&mut self, key: &str) -> bool {
        if let Some(pos) = self.pinned_items.iter().position(|k| k == key) {
            self.pinned_items.remove(pos);
            false
        } else {
            self.pinned_items.insert(0, key.to_string());
            true
        }
    }

    pub fn display_name<'a>(&'a self, key: &str, original: &'a str) -> &'a str {
        self.custom_names
            .get(key)
            .map(|s| s.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(original)
    }

    pub fn set_custom_name(&mut self, key: &str, new_name: &str) {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            self.custom_names.remove(key);
        } else {
            self.custom_names
                .insert(key.to_string(), trimmed.to_string());
        }
    }

    pub fn item_folder_id(&self, key: &str) -> Option<&str> {
        self.folders
            .iter()
            .find(|f| f.items.iter().any(|k| k == key))
            .map(|f| f.id.as_str())
    }

    pub fn move_item_to_folder(&mut self, key: &str, folder_id: &str) {
        for f in &mut self.folders {
            f.items.retain(|k| k != key);
        }
        if let Some(target) = self.folders.iter_mut().find(|f| f.id == folder_id)
            && !target.items.iter().any(|k| k == key) {
                target.items.push(key.to_string());
            }
    }

    pub fn remove_item_from_folders(&mut self, key: &str) -> bool {
        let mut removed = false;
        for f in &mut self.folders {
            let before = f.items.len();
            f.items.retain(|k| k != key);
            if f.items.len() != before {
                removed = true;
            }
        }
        removed
    }

    pub fn create_folder(&mut self, name: &str, initial_item: Option<String>) -> LibraryFolder {
        let id = format!("fld_{}", uuid::Uuid::new_v4().simple());
        let mut items = Vec::new();
        if let Some(k) = initial_item {
            for f in &mut self.folders {
                f.items.retain(|x| x != &k);
            }
            items.push(k);
        }
        let folder = LibraryFolder {
            id,
            name: name.trim().to_string(),
            items,
        };
        self.folders.push(folder.clone());
        folder
    }

    pub fn record_recent_wave(
        &mut self,
        name: String,
        seeds: Vec<String>,
        subtitle: String,
        cover_url: Option<String>,
    ) {
        if seeds.is_empty() {
            return;
        }
        // Skip plain default "Моя волна" with no filters/seeds
        if seeds.len() == 1 && seeds[0] == "user:onyourwave" {
            return;
        }
        self.recent_waves.retain(|w| w.seeds != seeds);
        self.recent_waves.insert(
            0,
            WavePreset {
                id: format!("rw_{}", uuid::Uuid::new_v4().simple()),
                name,
                seeds,
                subtitle,
                cover_url,
                session_id: None,
                saved_feedbacks: Vec::new(),
                incognito: self.wave_incognito,
                ai_content_reduced: self.wave_ai_reduced,
            },
        );
        self.recent_waves.truncate(12);
    }

    pub fn save_wave_preset_full(&mut self, draft: WavePresetDraft) -> WavePreset {
        let WavePresetDraft {
            name,
            seeds,
            subtitle,
            cover_url,
            session_id,
            saved_feedbacks,
            incognito,
            ai_content_reduced,
        } = draft;
        // When saving a warmed-up session snapshot (with session_id), allow multiple distinct
        // presets even on the same base seeds (e.g. two different warmed-up "Моя волна" vibes)
        // if the user gave it a different name.
        if let Some(existing) = self.wave_presets.iter_mut().find(|p| {
            p.seeds == seeds && (session_id.is_none() || p.name.eq_ignore_ascii_case(&name))
        }) {
            existing.name = name;
            if !subtitle.is_empty() {
                existing.subtitle = subtitle;
            }
            if cover_url.is_some() {
                existing.cover_url = cover_url;
            }
            if session_id.is_some() {
                existing.session_id = session_id;
            }
            if !saved_feedbacks.is_empty() {
                existing.saved_feedbacks = saved_feedbacks;
            }
            existing.incognito = incognito;
            existing.ai_content_reduced = ai_content_reduced;
            return existing.clone();
        }
        let preset = WavePreset {
            id: format!("wp_{}", uuid::Uuid::new_v4().simple()),
            name,
            seeds,
            subtitle,
            cover_url,
            session_id,
            saved_feedbacks,
            incognito,
            ai_content_reduced,
        };
        self.wave_presets.insert(0, preset.clone());
        preset
    }
}

static DETECTED_PORTABLE_ROOT: OnceLock<Option<PathBuf>> = OnceLock::new();
static CONFIG_DIR_CACHE: OnceLock<PathBuf> = OnceLock::new();
static DATA_DIR_CACHE: OnceLock<PathBuf> = OnceLock::new();
static CACHE_DIR_CACHE: OnceLock<PathBuf> = OnceLock::new();

/// Detect portable mode:
/// Active if `NOCTUNE_PORTABLE_DIR` (or legacy `YM_PORTABLE_DIR`) is set, `--portable` was passed,
/// or a `portable` / `portable.txt` marker file (or `data/` folder) exists right next to the executable.
pub fn portable_root() -> Option<PathBuf> {
    if let Some(root) = STORAGE_ROOT_OVERRIDE.get() {
        return Some(root.clone());
    }
    DETECTED_PORTABLE_ROOT
        .get_or_init(|| {
            if let Some(env_dir) = std::env::var_os("NOCTUNE_PORTABLE_DIR")
                .or_else(|| std::env::var_os("YM_PORTABLE_DIR"))
                && !env_dir.is_empty()
            {
                return Some(PathBuf::from(env_dir));
            }
            let exe_dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
            let has_flag = std::env::args().any(|a| a == "--portable");
            if has_flag
                || exe_dir.join("portable").exists()
                || exe_dir.join("portable.txt").exists()
                || exe_dir.join("data").is_dir()
            {
                return Some(exe_dir.join("data"));
            }
            None
        })
        .clone()
}

fn resolve_app_dir(base: PathBuf) -> PathBuf {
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

pub fn config_dir() -> PathBuf {
    if let Some(root) = portable_root() {
        return root.join("config");
    }
    CONFIG_DIR_CACHE
        .get_or_init(|| resolve_app_dir(dirs::config_dir().unwrap_or_else(|| PathBuf::from("."))))
        .clone()
}

pub fn data_dir() -> PathBuf {
    if let Some(root) = portable_root() {
        return root.join("library");
    }
    DATA_DIR_CACHE
        .get_or_init(|| {
            resolve_app_dir(dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")))
        })
        .clone()
}

pub fn cache_dir() -> PathBuf {
    if let Some(root) = portable_root() {
        return root.join("cache");
    }
    CACHE_DIR_CACHE
        .get_or_init(|| resolve_app_dir(dirs::cache_dir().unwrap_or_else(|| PathBuf::from("."))))
        .clone()
}

/// Default directory for user-supplied local replacement audio files.
/// On Android this prefers `Context.getExternalFilesDir("local_audio")` (user-accessible via
/// USB MTP & file managers with zero storage permissions) when registered via
/// [`set_local_audio_root`], then `<storage_root>/local_audio` on iOS/portable builds, and on
/// desktop falls back to the system Music directory.
pub fn default_local_audio_dir() -> PathBuf {
    if let Some(root) = LOCAL_AUDIO_ROOT_OVERRIDE.get() {
        return root.clone();
    }
    if let Some(root) = portable_root() {
        return root.join("local_audio");
    }
    dirs::audio_dir().unwrap_or_else(|| data_dir().join("local_audio"))
}

/// Well-known platform audio directories offered as quick presets in mobile/desktop settings.
pub fn platform_local_audio_dirs() -> Vec<(String, PathBuf)> {
    #[allow(unused_mut)]
    let mut out = Vec::new();
    #[cfg(target_os = "android")]
    {
        out.push((
            "Музыка (/storage/emulated/0/Music)".to_owned(),
            PathBuf::from("/storage/emulated/0/Music"),
        ));
        out.push((
            "Загрузки (/storage/emulated/0/Download)".to_owned(),
            PathBuf::from("/storage/emulated/0/Download"),
        ));
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        let default_dir = default_local_audio_dir();
        if let Some(audio) = dirs::audio_dir()
            && audio != default_dir
        {
            out.push(("Музыка".to_owned(), audio));
        }
        if let Some(dl) = dirs::download_dir()
            && dl != default_dir
        {
            out.push(("Загрузки".to_owned(), dl));
        }
    }
    out
}

pub fn settings_path() -> PathBuf {
    config_dir().join("settings.json")
}

pub fn session_path() -> PathBuf {
    config_dir().join("session.json")
}

pub(crate) fn is_portable_or_override_storage() -> bool {
    portable_root().is_some()
}

pub(crate) fn write_private_file(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let tmp_name = format!(
        ".{}.tmp.{}",
        path.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("private"),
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
        if let Err(err) = f.write_all(bytes).and_then(|()| f.sync_all()) {
            drop(f);
            let _ = std::fs::remove_file(&tmp_path);
            return Err(err);
        }
    }
    #[cfg(not(unix))]
    {
        if let Err(err) = std::fs::write(&tmp_path, bytes) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(err);
        }
    }
    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

pub fn sync_config_path() -> PathBuf {
    config_dir().join("sync_config.json")
}

/// Zero-cost cloud synchronization backend for stats, tags, ratings, and preferences.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudSyncBackend {
    #[default]
    Disabled,
    WebDav,
    Nostr,
}

impl CloudSyncBackend {
    pub fn label(self) -> &'static str {
        match self {
            Self::Disabled => "Выкл",
            Self::Nostr => "По ключу",
            Self::WebDav => "WebDAV",
        }
    }
}

/// Stored in a dedicated `0600` file (`sync_config.json`), strictly separated from
/// `AppSettings` and `NoctuneBackup` so WebDAV passwords & Nostr sync keys never leak.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CloudSyncConfig {
    pub backend: CloudSyncBackend,
    pub auto_sync: bool,
    pub sync_profile: bool,
    /// Opt-in zero-knowledge E2E synchronization of YouTube Music session cookies across devices.
    /// Disabled by default; encrypted client-side with a dedicated HKDF-derived ChaCha20-Poly1305 key.
    pub sync_yt_auth: bool,
    /// Locally generated 256-bit E2E key (`NYTK1-...`) used to encrypt `yt_auth.enc` on WebDAV
    /// so even the WebDAV storage provider (Yandex.Disk / Nextcloud) cannot decrypt YouTube cookies.
    /// Never uploaded to any server; transferred device-to-device via Sync QR.
    pub yt_auth_e2e_key: String,
    pub webdav_url: String,
    pub webdav_username: String,
    pub webdav_password: String,
    pub webdav_remote_dir: String,
    pub nostr_sync_key: String,
    pub nostr_relays: Vec<String>,
    pub last_sync_ts: Option<i64>,
    pub last_sync_summary: String,
}

impl std::fmt::Debug for CloudSyncConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CloudSyncConfig")
            .field("backend", &self.backend)
            .field("auto_sync", &self.auto_sync)
            .field("sync_profile", &self.sync_profile)
            .field("sync_yt_auth", &self.sync_yt_auth)
            .field(
                "yt_auth_e2e_key",
                &if self.yt_auth_e2e_key.is_empty() {
                    ""
                } else {
                    "<redacted>"
                },
            )
            .field("webdav_url", &self.webdav_url)
            .field("webdav_username", &self.webdav_username)
            .field(
                "webdav_password",
                &if self.webdav_password.is_empty() {
                    ""
                } else {
                    "<redacted>"
                },
            )
            .field("webdav_remote_dir", &self.webdav_remote_dir)
            .field(
                "nostr_sync_key",
                &if self.nostr_sync_key.is_empty() {
                    ""
                } else {
                    "<redacted>"
                },
            )
            .field("nostr_relays", &self.nostr_relays)
            .field("last_sync_ts", &self.last_sync_ts)
            .field("last_sync_summary", &self.last_sync_summary)
            .finish()
    }
}

impl Default for CloudSyncConfig {
    fn default() -> Self {
        Self {
            backend: CloudSyncBackend::Disabled,
            auto_sync: true,
            sync_profile: true,
            sync_yt_auth: false,
            yt_auth_e2e_key: String::new(),
            webdav_url: "https://app.koofr.net/dav/Koofr".to_string(),
            webdav_username: String::new(),
            webdav_password: String::new(),
            webdav_remote_dir: "NoctuneSync".to_string(),
            nostr_sync_key: String::new(),
            nostr_relays: Vec::new(),
            last_sync_ts: None,
            last_sync_summary: String::new(),
        }
    }
}

impl CloudSyncConfig {
    pub fn is_configured(&self) -> bool {
        match self.backend {
            CloudSyncBackend::Disabled => false,
            CloudSyncBackend::WebDav => {
                !self.webdav_url.trim().is_empty()
                    && !self.webdav_username.trim().is_empty()
                    && !self.webdav_password.is_empty()
            }
            CloudSyncBackend::Nostr => !self.nostr_sync_key.trim().is_empty(),
        }
    }

    pub fn load() -> Self {
        std::fs::read_to_string(sync_config_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<()> {
        let p = sync_config_path();
        let body = serde_json::to_string_pretty(self)?;
        write_private_file(&p, body.as_bytes())?;
        Ok(())
    }

    /// Encode this Cloud Sync configuration into a compact `noctune://sync?...` pairing URI
    /// suitable for QR code transfer from desktop to mobile.
    pub fn to_pairing_uri(&self) -> Option<String> {
        if !self.is_configured() {
            return None;
        }
        let a = if self.auto_sync { "1" } else { "0" };
        let p = if self.sync_profile { "1" } else { "0" };
        let yt_param = if self.sync_yt_auth { "&yt=1" } else { "" };
        match self.backend {
            CloudSyncBackend::Disabled => None,
            CloudSyncBackend::Nostr => {
                let mut uri = format!(
                    "noctune://sync?v=1&m=nostr&k={}&a={a}&p={p}{yt_param}",
                    pct_encode(self.nostr_sync_key.trim())
                );
                if self.sync_yt_auth && !self.yt_auth_e2e_key.trim().is_empty() {
                    uri.push_str("&yk=");
                    uri.push_str(&pct_encode(self.yt_auth_e2e_key.trim()));
                }
                if !self.nostr_relays.is_empty() {
                    let relays = self
                        .nostr_relays
                        .iter()
                        .map(|r| r.trim())
                        .filter(|r| !r.is_empty())
                        .collect::<Vec<_>>()
                        .join(",");
                    if !relays.is_empty() {
                        uri.push_str("&r=");
                        uri.push_str(&pct_encode(&relays));
                    }
                }
                Some(uri)
            }
            CloudSyncBackend::WebDav => {
                let mut uri = format!(
                    "noctune://sync?v=1&m=webdav&u={}&d={}&n={}&w={}&a={a}&p={p}{yt_param}",
                    pct_encode(self.webdav_url.trim()),
                    pct_encode(self.webdav_remote_dir.trim()),
                    pct_encode(self.webdav_username.trim()),
                    pct_encode(&self.webdav_password),
                );
                if self.sync_yt_auth && !self.yt_auth_e2e_key.trim().is_empty() {
                    uri.push_str("&yk=");
                    uri.push_str(&pct_encode(self.yt_auth_e2e_key.trim()));
                }
                Some(uri)
            }
        }
    }

    /// Parse a scanned QR payload or pasted pairing code (`noctune://sync?...` or a raw Nostr sync key).
    pub fn from_pairing_input(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(query) = strip_prefix_ascii_case(trimmed, "noctune://sync?") {
            let mut mode = String::new();
            let mut key = String::new();
            let mut relays = Vec::new();
            let mut url = String::new();
            let mut dir = "NoctuneSync".to_string();
            let mut user = String::new();
            let mut pass = String::new();
            let mut auto_sync = true;
            let mut sync_profile = true;
            let mut sync_yt_auth = false;
            let mut yt_auth_e2e_key = String::new();
            for pair in query.split('&') {
                let Some((k, v)) = pair.split_once('=') else {
                    continue;
                };
                let val = pct_decode(v)?;
                match k {
                    "m" => mode = val.to_ascii_lowercase(),
                    "k" => key = val.trim().to_owned(),
                    "r" => {
                        relays = val
                            .split(',')
                            .map(|s| s.trim().to_owned())
                            .filter(|s| !s.is_empty())
                            .collect();
                    }
                    "u" => url = val.trim().to_owned(),
                    "d" => {
                        let d = val.trim();
                        if !d.is_empty() {
                            dir = d.to_owned();
                        }
                    }
                    "n" => user = val.trim().to_owned(),
                    "w" => pass = val,
                    "a" => auto_sync = val != "0" && !val.eq_ignore_ascii_case("false"),
                    "p" => sync_profile = val != "0" && !val.eq_ignore_ascii_case("false"),
                    "yt" => sync_yt_auth = val == "1" || val.eq_ignore_ascii_case("true"),
                    "yk" => yt_auth_e2e_key = val.trim().to_owned(),
                    _ => {}
                }
            }
            let cfg = match mode.as_str() {
                "nostr" if !key.is_empty() => Self {
                    backend: CloudSyncBackend::Nostr,
                    auto_sync,
                    sync_profile,
                    sync_yt_auth,
                    yt_auth_e2e_key,
                    nostr_sync_key: key,
                    nostr_relays: relays,
                    ..Default::default()
                },
                "webdav" if !url.is_empty() && !user.is_empty() && !pass.is_empty() => Self {
                    backend: CloudSyncBackend::WebDav,
                    auto_sync,
                    sync_profile,
                    sync_yt_auth,
                    yt_auth_e2e_key,
                    webdav_url: url,
                    webdav_remote_dir: dir,
                    webdav_username: user,
                    webdav_password: pass,
                    ..Default::default()
                },
                _ => return None,
            };
            return cfg.is_configured().then_some(cfg);
        }

        // Legacy fallback: raw Nostr sync key from older desktop QR codes
        let lower = trimmed.to_ascii_lowercase();
        if !trimmed.contains(char::is_whitespace)
            && !lower.starts_with("noct-")
            && !lower.starts_with("http://")
            && !lower.starts_with("https://")
            && !lower.starts_with("ws://")
            && !lower.starts_with("wss://")
            && !lower.starts_with("noctune://")
            && trimmed.len() >= 16
        {
            return Some(Self {
                backend: CloudSyncBackend::Nostr,
                auto_sync: true,
                sync_profile: true,
                nostr_sync_key: trimmed.to_owned(),
                ..Default::default()
            });
        }
        None
    }
}

fn strip_prefix_ascii_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    if head.eq_ignore_ascii_case(prefix) {
        s.get(prefix.len()..)
    } else {
        None
    }
}

/// Format an active Noctune Jam room into a compact `noctune://jam?...` QR URI.
pub fn format_jam_pairing_uri(room_code: &str, room_url: &str) -> Option<String> {
    let code = room_code.trim();
    if !code.is_empty() {
        return Some(format!("noctune://jam?code={}", pct_encode(code)));
    }
    let url = room_url.trim();
    if !url.is_empty() {
        return Some(format!("noctune://jam?url={}", pct_encode(url)));
    }
    None
}

/// Extract a Jam join target (either `NOCT-XXXX-XXXX` room code or `ws://...` URL)
/// from a scanned QR URI or pasted text.
pub fn parse_jam_pairing_input(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(query) = strip_prefix_ascii_case(trimmed, "noctune://jam?") {
        for pair in query.split('&') {
            let Some((k, v)) = pair.split_once('=') else {
                continue;
            };
            let val = pct_decode(v)?;
            let val = val.trim();
            if (k == "code" || k == "url") && !val.is_empty() {
                return Some(val.to_owned());
            }
        }
        return None;
    }
    let upper = trimmed.to_ascii_uppercase();
    if upper.starts_with("NOCT-") && trimmed.len() >= 9 && !trimmed.contains(char::is_whitespace) {
        return Some(upper);
    }
    let lower = trimmed.to_ascii_lowercase();
    if (lower.starts_with("ws://") || lower.starts_with("wss://"))
        && !trimmed.contains(char::is_whitespace)
    {
        return Some(trimmed.to_owned());
    }
    None
}

fn pct_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            out.push('%');
            out.push(char::from(HEX[(b >> 4) as usize]));
            out.push(char::from(HEX[(b & 0x0f) as usize]));
        }
    }
    out
}

fn pct_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = (bytes[i + 1] as char).to_digit(16)?;
            let lo = (bytes[i + 2] as char).to_digit(16)?;
            out.push(((hi << 4) | lo) as u8);
            i += 3;
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

impl AppSettings {
    fn load_from_path(path: &std::path::Path) -> Self {
        let raw = match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(err) => {
                tracing::warn!("Failed to read settings file {}: {err}", path.display());
                return Self::default();
            }
        };
        match serde_json::from_str(&raw) {
            Ok(settings) => settings,
            Err(err) => {
                let uuid_hex = uuid::Uuid::new_v4().simple().to_string();
                let short_id = uuid_hex.get(..8).unwrap_or(uuid_hex.as_str());
                let quarantine_name = format!(
                    "{}.corrupt.{}.{}",
                    path.file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("settings.json"),
                    chrono::Utc::now().timestamp(),
                    short_id
                );
                let quarantine_path = path.with_file_name(quarantine_name);
                match std::fs::rename(path, &quarantine_path) {
                    Ok(()) => {
                        tracing::warn!(
                            "Corrupt settings file {} ({err}); quarantined to {}",
                            path.display(),
                            quarantine_path.display()
                        );
                    }
                    Err(rename_err) => {
                        tracing::warn!(
                            "Corrupt settings file {} ({err}); failed to quarantine to {}: {rename_err}",
                            path.display(),
                            quarantine_path.display()
                        );
                    }
                }
                Self::default()
            }
        }
    }

    pub fn load() -> Self {
        Self::load_from_path(&settings_path())
    }

    pub fn save(&self) -> Result<()> {
        let p = settings_path();
        let body = serde_json::to_string_pretty(self)?;
        write_private_file(&p, body.as_bytes())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn vsync_defaults_on_and_respects_saved_override() {
        assert!(super::AppSettings::default().desktop_vsync);
        let old: super::AppSettings = serde_json::from_str(r#"{"desktop_fps":60}"#).unwrap();
        assert!(old.desktop_vsync);
        assert_eq!(old.desktop_fps, 60);
        let saved: super::AppSettings = serde_json::from_str(r#"{"desktop_vsync":false}"#).unwrap();
        assert!(!saved.desktop_vsync);
    }

    use super::{
        AppSettings, CloudSyncBackend, CloudSyncConfig, LayoutMode, ModulesConfig, NoctuneBackup,
        TrackBookmark, WavePresetDraft, format_jam_pairing_uri, parse_jam_pairing_input,
    };
    use chrono::NaiveDate;
    use std::collections::HashMap;
    use noctune_api::Track;

    #[test]
    fn account_queue_round_trip_keeps_position_and_wave_in_a_bounded_window() {
        use super::PlaybackSession;
        let dir = std::env::temp_dir().join(format!("noctune-queue-test-{}",std::process::id()));
        let path = dir.join("user-1-wave.json");
        let session = PlaybackSession {
            queue: (0..2500).map(|id| Track {id: id.to_string(), ..Default::default()}).collect(),
            queue_index: 2091,
            wave_active: true,
            wave_title: "Моя волна".into(),
            position_secs: 126.75,
            wave_seeds: vec!["user:onyourwave".into()],
            ..Default::default()
        };
        session.save_path(path.clone()).unwrap();
        PlaybackSession::default().save_path(path.clone()).unwrap();
        assert!(PlaybackSession::load_path(dir.join("user-2-wave.json")).is_none());
        let restored = PlaybackSession::load_path(path.clone()).unwrap();
        assert_eq!(restored.queue.len(), 200);
        assert_eq!(restored.queue[restored.queue_index].id, "2091");
        assert_eq!(restored.wave_seeds, session.wave_seeds);
        assert_eq!(restored.position_secs, 126.75);
        assert!(restored.wave_active);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn holiday_lights_follow_local_calendar_and_saved_preference() {
        let mut settings: AppSettings = serde_json::from_str("{}").unwrap();
        assert!(settings.holiday_cat_repairs);
        assert!(settings.holiday_tree);
        assert!(settings.snow_effect);
        assert!(!settings.stream_widget_enabled);
        assert!(settings.stream_widget_show_cover);
        assert!(settings.stream_widget_show_progress);
        let date = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        for day in [
            date(2026, 12, 15),
            date(2026, 12, 31),
            date(2027, 1, 1),
            date(2027, 1, 15),
        ] {
            assert!(settings.show_holiday_lights(day), "{day}");
            assert!(settings.show_holiday_snow(day), "{day}");
            assert!(settings.show_holiday_tree(day), "{day}");
        }
        for day in [date(2026, 12, 14), date(2027, 1, 16), date(2027, 7, 1)] {
            assert!(!settings.show_holiday_lights(day), "{day}");
            assert!(!settings.show_holiday_snow(day), "{day}");
            assert!(!settings.show_holiday_tree(day), "{day}");
        }
        settings.holiday_lights = false;
        settings.snow_effect = false;
        settings.holiday_tree = false;
        let saved = serde_json::to_string(&settings).unwrap();
        let restored: AppSettings = serde_json::from_str(&saved).unwrap();
        assert!(!restored.show_holiday_lights(date(2027, 12, 25)));
        assert!(!restored.show_holiday_snow(date(2027, 12, 25)));
        assert!(!restored.show_holiday_tree(date(2027, 12, 25)));
    }

    #[test]
    fn wave_preset_preserves_warm_session_and_feedbacks() {
        let mut settings: AppSettings = serde_json::from_str("{}").unwrap();
        assert!(settings.wave_ai_reduced);
        assert!(!settings.wave_incognito);
        assert!(settings.wave_allow_explicit);
        let fb = noctune_api::RotorFeedbackPayload {
            event: noctune_api::RotorFeedbackEvent {
                event_type: "like".into(),
                timestamp: "2026-12-17T03:00:00Z".into(),
                track_id: Some("12345".into()),
                total_played_seconds: Some(42.0),
            },
            batch_id: Some("batch-1".into()),
        };
        let p1 = settings.save_wave_preset_full(WavePresetDraft {
            name: "Ночной кайф".into(),
            seeds: vec!["user:onyourwave".into()],
            subtitle: "Персональный поток".into(),
            cover_url: None,
            session_id: Some("sess-abc".into()),
            saved_feedbacks: vec![fb.clone()],
            incognito: true,
            ai_content_reduced: true,
        });
        let p2 = settings.save_wave_preset_full(WavePresetDraft {
            name: "Утренний движ".into(),
            seeds: vec!["user:onyourwave".into()],
            subtitle: "Персональный поток".into(),
            cover_url: None,
            session_id: Some("sess-xyz".into()),
            saved_feedbacks: vec![fb],
            incognito: false,
            ai_content_reduced: true,
        });
        assert_eq!(settings.wave_presets.len(), 2);
        assert_eq!(p1.session_id.as_deref(), Some("sess-abc"));
        assert_eq!(p2.session_id.as_deref(), Some("sess-xyz"));
        assert!(p1.incognito);
        assert!(p2.ai_content_reduced);
    }

    #[test]
    fn android_uses_system_volume_without_losing_mute_or_desktop_gain() {
        let mut settings = AppSettings { volume: 0.15, muted: true, ..Default::default() };
        assert_eq!(settings.playback_volume(true), 1.0);
        assert!(settings.muted);
        assert_eq!(settings.playback_volume(false), 0.15);
        settings.volume = 0.0;
        assert_eq!(settings.playback_volume(true), 0.0);
    }

    #[test]
    fn android_audio_profile_migrates_legacy_normalization_once_and_respects_user_toggle() {
        // Legacy mobile settings.json saved from older builds with desktop defaults
        let mut legacy: AppSettings =
            serde_json::from_str(r#"{"volume": 0.15, "normalization": true}"#).unwrap();
        assert_eq!(legacy.mobile_audio_profile, 0);

        // Desktop must never be touched by mobile migration
        assert!(!legacy.migrate_mobile_audio_defaults(false));
        assert!(legacy.normalization);
        assert_eq!(legacy.volume, 0.15);

        // First launch on Android migrates legacy defaults to match official Yandex Music loudness
        assert!(legacy.migrate_mobile_audio_defaults(true));
        assert_eq!(legacy.mobile_audio_profile, 1);
        assert!(!legacy.normalization);
        assert_eq!(legacy.volume, 1.0);

        // If user explicitly re-enables normalization later, migration does NOT override it again
        legacy.normalization = true;
        assert!(!legacy.migrate_mobile_audio_defaults(true));
        assert!(legacy.normalization);
    }

    #[test]
    fn adaptive_quality_deserializes_with_platform_default_and_roundtrips() {
        let parsed: AppSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(
            parsed.adaptive_quality,
            cfg!(any(target_os = "android", target_os = "ios"))
        );

        let enabled: AppSettings = serde_json::from_str(r#"{"adaptive_quality": true}"#).unwrap();
        assert!(enabled.adaptive_quality);
        let json = serde_json::to_string(&enabled).unwrap();
        assert!(json.contains(r#""adaptive_quality":true"#));

        let disabled: AppSettings = serde_json::from_str(r#"{"adaptive_quality": false}"#).unwrap();
        assert!(!disabled.adaptive_quality);
    }

    #[test]
    fn modules_config_defaults_and_backwards_compat() {
        // Legacy settings JSON without `modules` field must deserialize with defaults
        let legacy_json = r#"{"volume": 0.42, "theme_accent": "cyan"}"#;
        let settings: AppSettings = serde_json::from_str(legacy_json).unwrap();
        assert!((settings.volume - 0.42).abs() < 1e-6);
        assert_eq!(settings.theme_accent, "cyan");
        assert_eq!(settings.playback_volume(true), 0.42);

        let m = &settings.modules;
        assert!(!m.power_bar);
        assert!(!m.visualizer);
        assert_eq!(m.visualizer_style, "bars");
        assert!(!m.listening_stats);
        assert!(!m.speed_pitch);
        assert!(!m.ab_loop);
        assert!(!m.sleep_timer);
        assert!(!m.playlist_tools);
        assert!(!m.tagify);
        assert!(!m.queue_time);
        assert!(!m.trashbin);
        assert!(!m.pip_lyrics);
        assert!(!m.lyrics_plus);
        assert_eq!(m.lyrics_translate_lang, "ru");
        assert!(!m.dj_info_credits);
        assert!(!m.cat_jam);
        assert!(!m.bookmarks_enabled);
        assert!(!m.dynamic_lights);
        assert!(m.wled_url.is_empty());
        assert!(m.ha_url.is_empty());
        assert!(m.ha_token.is_empty());
        assert!(m.ha_entity.is_empty());
        assert!(!m.jam_enabled);
        assert_eq!(m.jam_port, 47470);
        assert!(m.jam_last_url.is_empty());
        assert!(m.blocked_artists.is_empty());
        assert!(m.blocked_tracks.is_empty());
        assert!(m.bookmarks.is_empty());
        assert!(!m.prefer_original_tracks);
        assert!(m.local_audio_overrides.is_empty());

        // Partial `modules` object fills missing keys from defaults
        let partial_json = r#"{"modules": {"cat_jam": true, "jam_port": 55555}}"#;
        let partial: AppSettings = serde_json::from_str(partial_json).unwrap();
        assert!(partial.modules.cat_jam);
        assert_eq!(partial.modules.jam_port, 55555);
        assert!(!partial.modules.power_bar);
        assert_eq!(partial.modules.visualizer_style, "bars");
        assert_eq!(partial.modules.lyrics_translate_lang, "ru");
        assert_eq!(ModulesConfig::default().jam_port, 47470);
    }

    #[test]
    fn noctune_backup_roundtrip() {
        let mut settings = AppSettings::default();
        settings.modules.cat_jam = true;
        settings.modules.dynamic_lights = true;
        settings.modules.wled_url = "http://192.168.1.50".to_string();
        settings.modules.blocked_artists = vec!["spam artist".to_string()];
        settings.modules.blocked_tracks = vec!["999".to_string()];
        settings.modules.prefer_original_tracks = false;
        settings
            .modules
            .local_audio_overrides
            .insert("42".to_string(), "/music/42.flac".to_string());
        settings.modules.bookmarks.push(TrackBookmark {
            id: "bm-1".to_string(),
            track: Track {
                id: "42".to_string(),
                title: "Test Track".to_string(),
                duration_ms: 180_000,
                ..Default::default()
            },
            position_secs: 63.5,
            note: "Great drop".to_string(),
            created_at: 1_700_000_000,
        });

        let mut track_tags = HashMap::new();
        track_tags.insert("42".to_string(), vec!["chill".to_string(), "night".to_string()]);
        let mut track_ratings = HashMap::new();
        track_ratings.insert("42".to_string(), 5);

        let backup = NoctuneBackup {
            version: 1,
            exported_at: 1_700_000_123,
            settings,
            track_tags,
            track_ratings,
        };

        let json = serde_json::to_string_pretty(&backup).unwrap();
        let restored: NoctuneBackup = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.version, 1);
        assert_eq!(restored.exported_at, 1_700_000_123);
        assert_eq!(restored.settings.modules, backup.settings.modules);
        assert_eq!(restored.track_tags, backup.track_tags);
        assert_eq!(restored.track_ratings, backup.track_ratings);
    }

    #[test]
    fn effective_uncensor_manifest_urls_dedupes_and_migrates_legacy() {
        let mut m = ModulesConfig::default();
        assert!(m.effective_uncensor_manifest_urls().is_empty());

        m.uncensor_manifest_urls = vec![
            " https://a.example/list_v2.json ".to_string(),
            String::new(),
            "https://b.example/list.json".to_string(),
            "https://a.example/list_v2.json".to_string(),
        ];
        m.uncensor_manifest_url = "https://legacy.example/list_v2.json".to_string();
        assert_eq!(
            m.effective_uncensor_manifest_urls(),
            vec![
                "https://a.example/list_v2.json",
                "https://b.example/list.json",
                "https://legacy.example/list_v2.json",
            ]
        );

        // If legacy is already present in list, don't duplicate it
        m.uncensor_manifest_url = "https://b.example/list.json".to_string();
        assert_eq!(
            m.effective_uncensor_manifest_urls(),
            vec![
                "https://a.example/list_v2.json",
                "https://b.example/list.json",
            ]
        );
    }

    #[test]
    fn uncensor_local_dir_and_track_overrides_defaults_and_roundtrip() {
        let mut m = ModulesConfig::default();
        assert!(m.local_audio_dir.is_empty());
        assert!(m.uncensor_track_overrides.is_empty());
        assert!(m.uncensor_track_override_labels.is_empty());
        assert_eq!(m.manual_uncensor_override_count(), 0);
        assert_eq!(m.effective_local_audio_dir(), super::default_local_audio_dir());

        m.local_audio_dir = "/tmp/noctune-custom-audio".to_string();
        assert_eq!(
            m.effective_local_audio_dir(),
            std::path::PathBuf::from("/tmp/noctune-custom-audio")
        );

        m.local_audio_overrides
            .insert("100".to_string(), "/tmp/100.flac".to_string());
        m.uncensor_track_overrides
            .insert("200".to_string(), "201".to_string());
        m.uncensor_track_override_labels
            .insert("200".to_string(), "Artist — Song (Explicit)".to_string());
        // Overlapping track ID is deduplicated in manual count
        m.uncensor_track_overrides
            .insert("100".to_string(), "100".to_string());
        assert_eq!(m.manual_uncensor_override_count(), 2);

        let json = serde_json::to_string(&m).unwrap();
        let back: ModulesConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(back, m);

        // Old JSON without the new keys deserializes cleanly
        let legacy: ModulesConfig = serde_json::from_str(r#"{"prefer_original_tracks":true}"#).unwrap();
        assert!(legacy.prefer_original_tracks);
        assert!(legacy.local_audio_dir.is_empty());
        assert!(legacy.uncensor_track_overrides.is_empty());
    }

    #[test]
    fn resolve_app_dir_migrates_legacy_ym_native_and_prefers_noctune() {
        let base = std::env::temp_dir().join(format!("noctune-dir-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(base.join("ym-native")).unwrap();
        std::fs::write(base.join("ym-native/settings.json"), "{}").unwrap();

        let resolved = super::resolve_app_dir(base.clone());
        assert_eq!(resolved, base.join("noctune"));
        assert!(base.join("noctune/settings.json").exists());
        assert!(!base.join("ym-native").exists());

        let fresh_base = std::env::temp_dir().join(format!("noctune-fresh-test-{}", uuid::Uuid::new_v4()));
        assert_eq!(super::resolve_app_dir(fresh_base.clone()), fresh_base.join("noctune"));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn layout_mode_roundtrip_and_backwards_compat() {
        let legacy: AppSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(legacy.layout_mode, LayoutMode::Classic);

        for (mode, expected_json) in [
            (LayoutMode::Classic, "\"classic\""),
            (LayoutMode::RightPlayer, "\"right_player\""),
            (LayoutMode::MobileHub, "\"mobile_hub\""),
            (LayoutMode::LiquidGlass, "\"liquid_glass\""),
        ] {
            assert_eq!(serde_json::to_string(&mode).unwrap(), expected_json);
            let s = AppSettings { layout_mode: mode, ..Default::default() };
            let raw = serde_json::to_string(&s).unwrap();
            let parsed: AppSettings = serde_json::from_str(&raw).unwrap();
            assert_eq!(parsed.layout_mode, mode);
        }
    }

    #[test]
    fn mobile_layout_survives_restart_and_preserves_accent_across_swaps() {
        use super::MobileInterface;
        let mut settings: AppSettings = serde_json::from_str(
            r#"{"theme_accent":"cyan","theme_bg":"midnight","mobile_nav_labels":true}"#,
        ).unwrap();
        assert_eq!(settings.mobile_interface, MobileInterface::Classic);
        settings.switch_mobile_interface(MobileInterface::Monolith);
        assert_eq!(settings.theme_accent, "cyan");
        assert_eq!(settings.theme_bg, "monolith");
        settings.theme_accent = "crimson".into();
        settings.switch_mobile_interface(MobileInterface::Monolith);
        let mut saved: AppSettings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert_eq!(saved.mobile_interface, MobileInterface::Monolith);
        saved.switch_mobile_interface(MobileInterface::Classic);
        assert_eq!(saved.theme_accent, "crimson");
        assert_eq!(saved.theme_bg, "midnight");
        assert!(saved.mobile_nav_labels);
        saved.switch_mobile_interface(MobileInterface::Monolith);
        assert_eq!(saved.theme_accent, "crimson");
        assert_eq!(saved.theme_bg, "monolith");
    }

    #[test]
    fn mobile_lg_nav_labels_persists_independently_of_classic() {
        let legacy: AppSettings = serde_json::from_str(r#"{"mobile_nav_labels":false}"#).unwrap();
        assert!(!legacy.mobile_nav_labels);
        assert_eq!(legacy.mobile_lg_nav_labels, None);

        let mut settings = AppSettings {
            mobile_lg_nav_labels: Some(false),
            mobile_nav_labels: true,
            ..Default::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        let restored: AppSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.mobile_lg_nav_labels, Some(false));
        assert!(restored.mobile_nav_labels);

        settings.mobile_lg_nav_labels = Some(true);
        settings.mobile_nav_labels = false;
        let restored_on: AppSettings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert_eq!(restored_on.mobile_lg_nav_labels, Some(true));
        assert!(!restored_on.mobile_nav_labels);
    }

    #[test]
    fn mobile_and_desktop_theme_defaults_preserve_compatibility() {
        assert_eq!(AppSettings::mobile_theme_defaults(), ("amber", "monolith"));
        let defaults = AppSettings::default();
        assert_eq!(defaults.theme_accent, "gold");
        assert_eq!(defaults.theme_bg, "obsidian");
    }

    #[test]
    fn mobile_liquid_glass_serde_and_three_way_interface_swap() {
        use super::MobileInterface;

        let encoded = serde_json::to_string(&MobileInterface::LiquidGlass).unwrap();
        assert_eq!(encoded, r#""liquid_glass""#);
        let decoded: MobileInterface = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, MobileInterface::LiquidGlass);
        assert_eq!(MobileInterface::LiquidGlass.default_colors(), ("amber", "graphite"));

        let legacy: AppSettings = serde_json::from_str(r#"{"theme_accent":"cyber"}"#).unwrap();
        assert!(!legacy.mobile_reduce_transparency);
        assert_eq!(legacy.mobile_interface, MobileInterface::Classic);

        let mut s = AppSettings {
            theme_accent: "cyber".into(),
            theme_bg: "midnight".into(),
            mobile_reduce_transparency: true,
            ..Default::default()
        };
        let roundtrip: AppSettings =
            serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert!(roundtrip.mobile_reduce_transparency);

        // 3-way swap preserves accent and restores each interface's own background.
        s.switch_mobile_interface(MobileInterface::Monolith);
        assert_eq!(s.theme_accent, "cyber");
        assert_eq!(s.theme_bg, "monolith");

        s.switch_mobile_interface(MobileInterface::LiquidGlass);
        assert_eq!(s.theme_accent, "cyber");
        assert_eq!(s.theme_bg, "graphite");

        s.theme_accent = "crimson".into();
        s.theme_bg = "plum".into();

        // Reload from disk and cycle back through all three interfaces.
        let mut reloaded: AppSettings =
            serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(reloaded.mobile_interface, MobileInterface::LiquidGlass);

        reloaded.switch_mobile_interface(MobileInterface::Classic);
        assert_eq!(reloaded.theme_accent, "crimson");
        assert_eq!(reloaded.theme_bg, "midnight");

        reloaded.switch_mobile_interface(MobileInterface::Monolith);
        assert_eq!(reloaded.theme_accent, "crimson");
        assert_eq!(reloaded.theme_bg, "monolith");

        reloaded.switch_mobile_interface(MobileInterface::LiquidGlass);
        assert_eq!(reloaded.theme_accent, "crimson");
        assert_eq!(reloaded.theme_bg, "plum");
        assert!(reloaded.mobile_reduce_transparency);
    }

    #[test]
    fn sync_and_jam_pairing_uris_roundtrip_cleanly() {
        let nostr = CloudSyncConfig {
            backend: CloudSyncBackend::Nostr,
            auto_sync: true,
            sync_profile: false,
            nostr_sync_key: "noctune-sync-secret-key-123456".into(),
            nostr_relays: vec!["wss://relay.damus.io".into()],
            ..Default::default()
        };
        let uri = nostr.to_pairing_uri().expect("nostr uri");
        assert!(uri.starts_with("noctune://sync?"));
        let parsed = CloudSyncConfig::from_pairing_input(&uri).expect("parse nostr");
        assert_eq!(parsed.backend, CloudSyncBackend::Nostr);
        assert_eq!(parsed.nostr_sync_key, nostr.nostr_sync_key);
        assert_eq!(parsed.nostr_relays, nostr.nostr_relays);
        assert!(parsed.auto_sync);
        assert!(!parsed.sync_profile);

        let webdav = CloudSyncConfig {
            backend: CloudSyncBackend::WebDav,
            auto_sync: false,
            sync_profile: true,
            sync_yt_auth: true,
            yt_auth_e2e_key: "NYTK1-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into(),
            webdav_url: "https://app.koofr.net/dav/Koofr".into(),
            webdav_remote_dir: "Noctune Sync/Мои".into(),
            webdav_username: "user+1@example.com".into(),
            webdav_password: "p@ss&w=rd%100!".into(),
            ..Default::default()
        };
        let wuri = webdav.to_pairing_uri().expect("webdav uri");
        assert!(wuri.contains("&yt=1"));
        assert!(wuri.contains("&yk=NYTK1-"));
        let wparsed = CloudSyncConfig::from_pairing_input(&wuri).expect("parse webdav");
        assert_eq!(wparsed.backend, CloudSyncBackend::WebDav);
        assert_eq!(wparsed.webdav_url, webdav.webdav_url);
        assert_eq!(wparsed.webdav_remote_dir, webdav.webdav_remote_dir);
        assert_eq!(wparsed.webdav_username, webdav.webdav_username);
        assert_eq!(wparsed.webdav_password, webdav.webdav_password);
        assert!(!wparsed.auto_sync);
        assert!(wparsed.sync_profile);
        assert!(wparsed.sync_yt_auth);
        assert_eq!(wparsed.yt_auth_e2e_key, webdav.yt_auth_e2e_key);

        // Opt-out must omit `&yt=1` and `&yk=` from pairing URI
        let mut webdav_no_yt = webdav;
        webdav_no_yt.sync_yt_auth = false;
        let wuri_off = webdav_no_yt.to_pairing_uri().expect("webdav uri off");
        assert!(!wuri_off.contains("&yt="));
        assert!(!wuri_off.contains("&yk="));
        let wparsed_off = CloudSyncConfig::from_pairing_input(&wuri_off).expect("parse webdav off");
        assert!(!wparsed_off.sync_yt_auth);
        assert!(wparsed_off.yt_auth_e2e_key.is_empty());

        // Legacy raw key fallback
        let legacy = CloudSyncConfig::from_pairing_input("noctune-sync-legacy-key-0001")
            .expect("parse legacy key");
        assert_eq!(legacy.backend, CloudSyncBackend::Nostr);
        assert_eq!(legacy.nostr_sync_key, "noctune-sync-legacy-key-0001");

        // Jam pairing URI
        let juri = format_jam_pairing_uri("NOCT-AB12-CD34", "ws://192.168.1.5:7878").unwrap();
        assert_eq!(juri, "noctune://jam?code=NOCT-AB12-CD34");
        assert_eq!(parse_jam_pairing_input(&juri).as_deref(), Some("NOCT-AB12-CD34"));
        let lan_uri = format_jam_pairing_uri("", "ws://192.168.1.5:7878/ws").unwrap();
        assert_eq!(
            parse_jam_pairing_input(&lan_uri).as_deref(),
            Some("ws://192.168.1.5:7878/ws")
        );
        assert_eq!(parse_jam_pairing_input("noct-ab12-cd34").as_deref(), Some("NOCT-AB12-CD34"));
        assert!(CloudSyncConfig::from_pairing_input("NOCT-AB12-CD34").is_none());
    }

    #[test]
    fn playback_session_backward_compatible_wave_session_id() {
        use super::PlaybackSession;
        let old_json = r#"{
            "queue": [],
            "queue_index": 0,
            "position_secs": 12.5,
            "wave_active": true,
            "wave_title": "Моя волна",
            "wave_seeds": ["user:onyourwave"],
            "ai_injected_ids": []
        }"#;
        let parsed: PlaybackSession = serde_json::from_str(old_json).expect("old session json");
        assert!(parsed.wave_session_id.is_none());
        assert!(parsed.wave_active);

        let updated = PlaybackSession {
            wave_session_id: Some("sid-abc-123".into()),
            ..parsed
        };
        let roundtrip: PlaybackSession =
            serde_json::from_str(&serde_json::to_string(&updated).expect("serialize"))
                .expect("deserialize");
        assert_eq!(roundtrip.wave_session_id.as_deref(), Some("sid-abc-123"));
    }

    #[test]
    fn youtube_music_settings_defaults_partial_compat_and_redacted_debug() {
        use super::{MusicProviderMode, YouTubeMusicSettings};

        // Legacy settings JSON without `yt_music` populates full defaults
        let legacy: AppSettings = serde_json::from_str(r#"{"volume": 0.5}"#).unwrap();
        assert_eq!(legacy.yt_music, YouTubeMusicSettings::default());
        assert!(legacy.yt_music.enabled);
        assert_eq!(legacy.effective_provider_mode(), MusicProviderMode::Hybrid);

        // Legacy JSON with `yt_music.enabled = false` and no `provider_mode` maps to YandexOnly
        let legacy_ym_only: AppSettings =
            serde_json::from_str(r#"{"yt_music": {"enabled": false}}"#).unwrap();
        assert_eq!(
            legacy_ym_only.effective_provider_mode(),
            MusicProviderMode::YandexOnly
        );

        // Explicit provider_mode roundtrips cleanly across all 3 modes
        for mode in MusicProviderMode::ALL {
            let mut s = AppSettings::default();
            s.set_provider_mode(mode);
            assert_eq!(s.effective_provider_mode(), mode);
            assert_eq!(s.yt_music.enabled, mode.uses_youtube());
            let json = serde_json::to_string(&s).unwrap();
            let back: AppSettings = serde_json::from_str(&json).unwrap();
            assert_eq!(back.effective_provider_mode(), mode);
            assert_eq!(back.yt_music.enabled, mode.uses_youtube());
        }
        assert!(legacy.yt_music.proxy_url.is_empty());
        assert!(!legacy.yt_music.lan_gateway_host_enabled);
        assert_eq!(legacy.yt_music.lan_gateway_port, 47480);
        assert!(legacy.yt_music.use_lan_gateway);
        assert!(legacy.yt_music.auto_fallback);
        assert!(legacy.yt_music.auto_uncensor);
        assert!(legacy.yt_music.unified_search);
        assert_eq!(legacy.yt_music.super_wave_yt_percent, 15);
        assert_eq!(
            legacy.yt_music.yt_dlp_fallback,
            !cfg!(any(target_os = "android", target_os = "ios"))
        );
        assert_eq!(
            legacy.yt_music.effective_yt_dlp_fallback(),
            !cfg!(any(target_os = "android", target_os = "ios"))
        );
        assert!(legacy.yt_music.cookie_header.is_empty());
        assert!(legacy.yt_music.oauth_token.is_empty());

        // Partial `yt_music` JSON merges missing keys from defaults
        let partial: AppSettings = serde_json::from_str(
            r#"{"yt_music": {"proxy_url": "socks5h://127.0.0.1:1080", "super_wave_yt_percent": 40, "lan_gateway_host_enabled": true}}"#,
        )
        .unwrap();
        assert_eq!(partial.yt_music.proxy_url, "socks5h://127.0.0.1:1080");
        assert_eq!(partial.yt_music.super_wave_yt_percent, 40);
        assert!(partial.yt_music.lan_gateway_host_enabled);
        assert_eq!(partial.yt_music.lan_gateway_port, 47480);
        assert!(partial.yt_music.auto_fallback);

        // Roundtrip + Debug redaction of secrets
        let mut custom = YouTubeMusicSettings {
            proxy_url: "socks5h://user:secret@10.0.0.2:1080".into(),
            cookie_header: "SAPISID=secret_cookie".into(),
            oauth_token: "ya29.secret_oauth".into(),
            yt_dlp_fallback: true,
            ..Default::default()
        };
        let dbg = format!("{custom:?}");
        assert!(!dbg.contains("secret_cookie"));
        assert!(!dbg.contains("secret_oauth"));
        assert!(!dbg.contains("user:secret"));

        custom.proxy_url = "http://127.0.0.1:8080".into();
        let json = serde_json::to_string(&custom).unwrap();
        let restored: YouTubeMusicSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, custom);
    }

    #[test]
    fn youtube_media_host_matching_allows_only_yt_and_rejects_yandex() {
        use super::is_youtube_media_host;

        assert!(is_youtube_media_host("https://i.ytimg.com/vi/abc/hqdefault.jpg"));
        assert!(is_youtube_media_host("https://yt3.ggpht.com/a/default-user"));
        assert!(is_youtube_media_host("https://lh3.googleusercontent.com/xyz=w544-h544"));
        assert!(is_youtube_media_host("https://rr1---sn-4g5e6nsz.googlevideo.com/videoplayback"));
        assert!(is_youtube_media_host("https://music.youtube.com/watch?v=123"));
        assert!(is_youtube_media_host("https://youtu.be/dQw4w9WgXcQ"));
        assert!(is_youtube_media_host("https://youtubei.googleapis.com/youtubei/v1/search"));

        // Never matches Yandex or spoofed subdomains
        assert!(!is_youtube_media_host("https://avatars.yandex.net/get-music-content/1/200x200"));
        assert!(!is_youtube_media_host("https://music.yandex.ru/track/123"));
        assert!(!is_youtube_media_host("https://i.ytimg.com.yandex.ru/fake.jpg"));
        assert!(!is_youtube_media_host("https://evil-ytimg.com/fake.jpg"));
        assert!(!is_youtube_media_host("https://evil.com\\@music.youtube.com/"));
        assert!(!is_youtube_media_host("https://music.yandex.ru\\@i.ytimg.com/"));
        assert!(!is_youtube_media_host("https://i.ytimg.com\\@evil.com/"));
        assert!(!is_youtube_media_host("https://evil.com\t@music.youtube.com/"));
        assert!(!is_youtube_media_host("///i.ytimg.com/vi/abc/hqdefault.jpg"));
        assert!(!is_youtube_media_host("ftp://i.ytimg.com/vi/abc/hqdefault.jpg"));
        assert!(!is_youtube_media_host(""));
        assert!(!is_youtube_media_host("not-a-url"));
    }

    #[test]
    fn modules_debug_and_backup_serialization_scrub_secrets() {
        let mut settings = AppSettings::default();
        settings.modules.ha_token = "ha-super-secret-token".into();
        settings.yt_music.cookie_header = "SAPISID=yt-cookie-secret".into();
        settings.yt_music.oauth_token = "ya29.yt-oauth-secret".into();
        settings.yt_music.proxy_url = "socks5h://alice:proxy-pass@10.0.0.2:1080".into();

        let modules_dbg = format!("{:?}", settings.modules);
        assert!(!modules_dbg.contains("ha-super-secret-token"));
        assert!(modules_dbg.contains("<redacted>"));

        let backup = NoctuneBackup {
            version: 1,
            exported_at: 1_700_000_000,
            settings,
            track_tags: HashMap::new(),
            track_ratings: HashMap::new(),
        };
        let json = serde_json::to_string(&backup).unwrap();
        assert!(!json.contains("ha-super-secret-token"));
        assert!(!json.contains("yt-cookie-secret"));
        assert!(!json.contains("yt-oauth-secret"));
        assert!(!json.contains("proxy-pass"));
        assert!(!json.contains("alice:"));
        let restored: NoctuneBackup = serde_json::from_str(&json).unwrap();
        assert!(restored.settings.modules.ha_token.is_empty());
        assert!(restored.settings.yt_music.cookie_header.is_empty());
        assert!(restored.settings.yt_music.oauth_token.is_empty());
        assert_eq!(
            restored.settings.yt_music.proxy_url,
            "socks5h://10.0.0.2:1080"
        );
    }

    #[test]
    fn pairing_uris_handle_mixed_case_and_nostr_yt_e2e_key() {
        let nostr = CloudSyncConfig {
            backend: CloudSyncBackend::Nostr,
            sync_yt_auth: true,
            yt_auth_e2e_key: "NYTK1-NOSTRKEY12345".into(),
            nostr_sync_key: "noctune-sync-secret-key-123456".into(),
            ..Default::default()
        };
        let uri = nostr.to_pairing_uri().expect("nostr uri");
        assert!(uri.contains("&yt=1"));
        assert!(uri.contains("&yk=NYTK1-NOSTRKEY12345"));

        let mixed = uri.replacen("noctune://sync?", "Noctune://Sync?", 1);
        let parsed = CloudSyncConfig::from_pairing_input(&mixed).expect("mixed-case sync uri");
        assert_eq!(parsed.backend, CloudSyncBackend::Nostr);
        assert!(parsed.sync_yt_auth);
        assert_eq!(parsed.yt_auth_e2e_key, "NYTK1-NOSTRKEY12345");

        assert!(CloudSyncConfig::from_pairing_input("NOCTUNE://JAM?code=NOCT-AB12-CD34").is_none());
        assert!(CloudSyncConfig::from_pairing_input("HTTPS://example.com/some/path").is_none());
        assert!(CloudSyncConfig::from_pairing_input("HTTP://example.com/some/path").is_none());
        assert_eq!(
            parse_jam_pairing_input("Noctune://Jam?code=NOCT-AB12-CD34").as_deref(),
            Some("NOCT-AB12-CD34")
        );
    }

    #[test]
    fn corrupt_settings_file_is_quarantined_and_private_write_sets_mode() {
        let dir = std::env::temp_dir().join(format!("noctune-settings-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        super::write_private_file(&path, b"{not valid json").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let loaded = AppSettings::load_from_path(&path);
        assert_eq!(loaded.theme_accent, AppSettings::default().theme_accent);
        assert!(!path.exists());
        let entries: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            entries.iter().any(|n| n.starts_with("settings.json.corrupt.")),
            "expected quarantined file, got {entries:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn glass_material_mode_roundtrip_and_backwards_compat() {
        use super::GlassMaterialMode;

        // Legacy settings JSON without `desktop_glass_material` populates `Regular`.
        let legacy: AppSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(legacy.desktop_glass_material, GlassMaterialMode::Regular);

        for (mode, expected_json) in [
            (GlassMaterialMode::Clear, "\"clear\""),
            (GlassMaterialMode::Regular, "\"regular\""),
            (GlassMaterialMode::Solid, "\"solid\""),
        ] {
            assert_eq!(serde_json::to_string(&mode).unwrap(), expected_json);
            let s = AppSettings {
                desktop_glass_material: mode,
                ..Default::default()
            };
            let raw = serde_json::to_string(&s).unwrap();
            let parsed: AppSettings = serde_json::from_str(&raw).unwrap();
            assert_eq!(parsed.desktop_glass_material, mode);
        }

        // Legacy `"frosted"` value maps cleanly to `Regular`.
        let legacy_frosted: AppSettings =
            serde_json::from_str(r#"{"desktop_glass_material":"frosted"}"#).unwrap();
        assert_eq!(
            legacy_frosted.desktop_glass_material,
            GlassMaterialMode::Regular
        );
    }
}
