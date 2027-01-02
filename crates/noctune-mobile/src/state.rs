//! Single source of truth for mobile UI state, actions, render snapshots, and Russian pluralization.

use crate::metrics::Metrics;
use crate::motion::{CarouselMotion, KaraokeFollower, PlayerSlideMotion, SheetMotion};
use crate::theme::ThemePalette;
pub use crate::widgets::primitives::PlayerRailTarget;
use noctune_api::{
    Album, ArtistBriefInfo, AudioQuality, LandingResponse, Playlist, SearchResponse, Track,
    TrackLyrics,
};
use noctune_audio::{DjSetMode, DjTransitionStyle, EqSettings};
pub use noctune_cache::settings::MobileInterface;
use noctune_cache::settings::CatCoat;
use noctune_cache::{ConnectConfig, ConnectRelayMode, MusicProviderMode, RepeatMode};
use noctune_core::{
    AiPlaylistRequest, DeviceKind, PlaybackOrigin, PlayerUiState, TrackSource,
    UnifiedSearchResponse, YtTrack, YtTransportStatus,
};
use parking_lot::RwLock;
use serde::Deserialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};

pub const MAX_COVER_PATHS: usize = 256;
#[cfg(any(target_os = "android", target_os = "ios"))]
pub const MAX_IMAGE_CACHE_COVERS: usize = 96;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub const MAX_IMAGE_CACHE_COVERS: usize = 48;
pub const MAX_COVER_DECODE_RETRIES: u8 = 2;

#[derive(Clone, Copy, Debug)]
pub struct CoverRetryState {
    pub failures: u8,
    pub retries_issued: u8,
    pub retry_after: std::time::Instant,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NavRoute {
    Studio,
    #[default]
    Home,
    Tree,
    Stats,
    Jam,
    Search,
    Library,
    Queue,
    DjMix,
    Equalizer,
    Settings,
    Profile,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LibrarySubTab {
    #[default]
    Likes,
    Playlists,
    Albums,
    Offline,
    History,
}

#[derive(Clone, Debug)]
pub struct OpenedCollection {
    pub title: String,
    pub kind_label: String,
    pub subtitle: Option<String>,
    pub cover_url: Option<String>,
    pub tracks: Vec<Track>,
}

/// Format an integer count with the proper Russian singular/paucal/plural noun form.
pub fn plural_ru(n: usize, one: &str, few: &str, many: &str) -> String {
    let rem100 = n % 100;
    let rem10 = n % 10;
    let word = if (11..=14).contains(&rem100) {
        many
    } else {
        match rem10 {
            1 => one,
            2..=4 => few,
            _ => many,
        }
    };
    format!("{n} {word}")
}

pub fn fmt_time(secs: f64) -> String {
    let total = secs.max(0.0).floor() as u64;
    let m = total / 60;
    let s = total % 60;
    format!("{m}:{s:02}")
}

pub fn eq_preset(name: &str) -> EqSettings {
    let mut eq = EqSettings::default();
    eq.enabled = name != "flat";
    eq.preset_name = name.to_string();
    eq.preamp_db = match name {
        "bass" => -2.5,
        "club" | "rock" => -2.0,
        "vocal" => -1.5,
        _ => 0.0,
    };
    let bands: [f32; 32] = match name {
        "bass" => [
            5.5, 5.2, 4.8, 4.2, 3.5, 2.8, 2.0, 1.2, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
            0.0, 0.0, 0.2, 0.5, 0.8, 1.0, 1.2, 1.2, 1.0, 0.8, 0.5, 0.3, 0.0, 0.0, 0.0,
        ],
        "club" => [
            4.8, 4.5, 4.0, 3.2, 2.4, 1.5, 0.5, -0.5, -1.0, -1.0, -0.8, -0.5, 0.0, 0.5, 1.0, 1.5,
            2.0, 2.2, 2.5, 2.8, 3.0, 3.2, 3.0, 2.8, 2.5, 2.2, 2.0, 1.8, 1.5, 1.2, 1.0, 0.8,
        ],
        "vocal" => [
            -2.0, -2.0, -1.5, -1.0, -0.5, 0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5, 3.8, 4.0, 4.0,
            3.8, 3.5, 3.0, 2.5, 2.0, 1.5, 1.0, 0.5, 0.0, -0.5, -0.8, -1.0, -1.0, -1.2, -1.5, -1.5,
        ],
        "rock" => [
            3.5, 3.2, 2.8, 2.2, 1.5, 0.8, 0.0, -0.8, -1.2, -1.5, -1.2, -0.8, 0.0, 0.8, 1.5, 2.0,
            2.5, 3.0, 3.2, 3.5, 3.5, 3.2, 3.0, 2.8, 2.5, 2.2, 2.0, 1.8, 1.5, 1.2, 1.0, 0.8,
        ],
        "night" => [
            -3.0, -2.5, -2.0, -1.5, -1.0, -0.5, 0.0, 0.5, 1.0, 1.2, 1.5, 1.5, 1.5, 1.2, 1.0, 0.8,
            0.5, 0.2, 0.0, -0.3, -0.6, -1.0, -1.5, -2.0, -2.2, -2.5, -2.8, -3.0, -3.2, -3.5, -3.5,
            -3.8,
        ],
        _ => [0.0; 32],
    };
    eq.gains_db = bands.to_vec();
    eq
}

pub fn eq_preset_ru(name: &str) -> &'static str {
    match name {
        "custom" => "Свои",
        "bass" => "Бас",
        "club" => "Клуб",
        "vocal" => "Вокал",
        "rock" => "Рок",
        "night" => "Ночь",
        _ => "Ровно",
    }
}

pub fn dj_style_name(style: DjTransitionStyle) -> &'static str {
    match style {
        DjTransitionStyle::Auto => "Авто",
        DjTransitionStyle::ClubPhrase => "Обмен басом",
        DjTransitionStyle::EchoDrop => "Затухание с эхом",
        DjTransitionStyle::FilterSweep => "Через фильтр",
        DjTransitionStyle::RollDrop => "Быстрый",
    }
}

#[derive(Clone, Debug)]
pub struct ListEntry {
    pub title: String,
    pub subtitle: String,
    pub meta: String,
    pub is_ai: bool,
    pub cover_url: Option<String>,
    pub is_liked: bool,
    pub can_like: bool,
    pub source_badge: Option<String>,
    pub alt_switch_action: Option<UiAction>,
    pub yt_versions_track: Option<Track>,
    pub action: EntryAction,
}

#[derive(Clone, Debug)]
pub struct CardEntry {
    pub title: String,
    pub subtitle: String,
    pub cover_url: Option<String>,
    pub action: EntryAction,
}

#[derive(Clone, Debug)]
pub enum EntryAction {
    FiledPlaylist { owner_uid: u64, kind: u64, title: String },
    Folder(String),
    WavePreset { seeds: Vec<String>, title: String },
    PlayTrackInList { tracks: Arc<Vec<Track>>, index: usize },
    OpenPlaylist { owner_uid: u64, kind: u64, title: String },
    Artist(String),
    Album(String),
    LoadMoreArtistAlbums { artist_id: String, next_page: u32 },
    LoadMoreSearch {
        query: String,
        kind: String,
        filter_idx: usize,
        next_page: u32,
    },
    JumpQueue { index: usize, revision: u64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryMode {
    Play,
    Random,
    Smart,
    Dj,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QueueChoice {
    Save,
    AddRecommendations,
    ShowPlayed(bool),
    ReviewClear,
    Clear { revision: u64, index: usize },
}

#[derive(Clone, Debug, PartialEq)]
pub enum ChoiceValue {
    Interface(MobileInterface),
    Library(LibraryMode),
    Quality(AudioQuality),
    Preset(&'static str),
    Coat(CatCoat),
    Room(String),
    Wave(String),
    Logout,
    ResetEq,
    ResetColors,
    TrackWave,
    MixNow,
    SleepMenu,
    SleepTimeMenu,
    SleepCountMenu,
    SleepTracks(u32),
    SleepAfterTrack,
    SleepMinutes(Option<u64>),
    Accent(&'static str),
    Background(&'static str),
    Fade(u8),
    LyricsOffset(i32),
    CoverLimit(u64),
    ClearCovers,
    Queue(QueueChoice),
    DjTransition(DjTransitionStyle),
    DjMode(DjSetMode),
    DjDuration(u8),
    MovePlaylist(String, Option<String>),
    NewPlaylistFolder(String),
    CloudSyncBackend(noctune_cache::CloudSyncBackend),
    UncensorToggleManifest(String),
    UncensorConfirmManifest(String),
    UncensorPasteManifest,
    UncensorReloadManifests,
    UncensorClearManifests,
    SetLocalAudioDir(String),
    PasteLocalAudioDir,
    CopyLocalAudioDir(String),
    ScanLocalAudioDir,
    OpenLocalAudioDirPicker,
    RequestAudioStoragePermission,
    UncensorSearchTrack(Track),
    UncensorApplyCatalog {
        track_id: String,
        replacement_id: String,
        label: String,
    },
    UncensorPickLocalForTrack(Track),
    UncensorBindLocalFile {
        track_id: String,
        path: String,
    },
    UncensorPasteLocalForTrack(Track),
    UncensorRevertTrack {
        track_id: String,
        pin_original: bool,
    },
    UncensorClearCache,
    UncensorClearAllOverrides,
    ConnectRelayMode(ConnectRelayMode),
    ConnectTrustedDeviceSelect {
        device_id: String,
        device_name: String,
    },
    ConnectRevokeDevice(String),
    YtProxyInput,
    YtProxyClear,
    YtWaveMix(u8),
    YtAuthScanQr,
    YtAuthPaste,
    YtAuthManualSheet,
    YtAuthVerify,
    YtAuthImportLibrary,
    YtAuthClear,
    YtVersionSelect(usize),
    YtVersionPlay(usize),
    YtVersionQueue(usize),
    YtVersionQueueTail(usize),
    YtVersionPin(usize),
    YtVersionUnpin(String),
    YtImportPlaylistPaste,
    ProviderMode(MusicProviderMode),
    OpenArtist {
        id: String,
        name: String,
    },
}

#[derive(Clone, Debug)]
pub struct ChoiceEntry {
    pub value: ChoiceValue,
    pub label: String,
    pub current: bool,
}

impl ChoiceEntry {
    pub fn new(value: ChoiceValue, label: impl Into<String>, current: bool) -> Self {
        Self {
            value,
            label: label.into(),
            current,
        }
    }
}

#[derive(Clone, Debug)]
pub struct StorageReport {
    pub sizes: (u64, u64),
    pub cleared: bool,
    pub trimmed: bool,
    pub failed: bool,
}

#[derive(Default)]
pub struct StudioState {
    pub ai: bool,
    pub request: AiPlaylistRequest,
    pub anchor: bool,
    pub busy: bool,
    pub saving: bool,
    pub result: Option<(String, Vec<Track>)>,
    pub status: String,
    pub last_wave: Option<noctune_api::RotorLastWave>,
    pub stations: Vec<noctune_api::RotorStationItem>,
    pub loading: bool,
    pub query: String,
    pub page: usize,
    pub selected: Vec<(String, String)>,
    pub diversity: usize,
    pub language: usize,
    pub mood: usize,
    pub energy: usize,
    pub room: usize,
    pub preset: usize,
    pub genres_open: bool,
    pub clean_open: bool,
    pub room_manage_open: bool,
    pub preset_open: bool,
}

impl StudioState {
    pub fn reset_drawers(&mut self) {
        self.genres_open = false;
        self.clean_open = false;
        self.room_manage_open = false;
        self.preset_open = false;
    }

    pub fn matches(&self) -> impl Iterator<Item = &noctune_api::RotorStationItem> {
        self.stations.iter().filter(|item| {
            self.query.is_empty()
                || item.station.name.to_lowercase().contains(&self.query)
                || item.seed().to_lowercase().contains(&self.query)
        })
    }
}

/// Shared draw-time snapshot read by `PortalList`, `SeekBar`, `EqSlider`, `HourChart`,
/// `WaveOrb`, and `Winter` widgets.
pub struct RenderSnapshot {
    pub palette: ThemePalette,
    pub reduce_motion: bool,
    pub foreground: bool,
    pub wave_visible: bool,
    pub route_transitioning: bool,
    pub is_playing: bool,
    pub is_buffering: bool,
    pub snow_enabled: bool,
    pub lights_enabled: bool,
    pub cat_enabled: bool,
    pub cat_coat: CatCoat,

    pub progress_frac: f32,
    pub seek_dragging: bool,
    pub seek_preview_frac: f32,
    pub eq_group: usize,
    pub eq_settings: EqSettings,
    pub hourly_counts: [u32; 24],

    pub new_release_cards: Arc<Vec<CardEntry>>,
    pub new_releases_total: usize,
    pub chart_track_cards: Arc<Vec<CardEntry>>,
    pub chart_tracks_title: String,
    pub artist_release_cards: Arc<Vec<CardEntry>>,
    pub editorial_cards: Arc<Vec<CardEntry>>,
    pub playlist_cards: Arc<Vec<CardEntry>>,
    pub search_entries: Arc<Vec<ListEntry>>,
    pub library_entries: Arc<Vec<ListEntry>>,
    pub queue_entries: Arc<Vec<ListEntry>>,
    pub choice_entries: Arc<Vec<ChoiceEntry>>,
    pub queue_show_played: bool,
    pub queue_has_current: bool,
    pub queue_index: usize,
    pub current_track_id: Option<String>,
    pub current_track: Option<Track>,
    pub library_empty_message: &'static str,
    pub library_numbered: bool,
    pub library_hide_like: bool,
    pub search_in_progress: bool,
    pub search_failed: bool,
    pub search_has_response: bool,

    pub lyrics: Option<Arc<TrackLyrics>>,
    pub lyrics_track_id: Option<String>,
    pub lyrics_loading: bool,
    pub lyrics_failed: bool,
    pub active_line: Option<usize>,
    pub active_word: Option<(usize, usize)>,
    pub previous_line: Option<usize>,
    pub lyrics_blend: f32,

    pub cover_paths: HashMap<String, PathBuf>,
    pub cover_order: VecDeque<String>,
    pub cover_requests: HashMap<String, std::time::Instant>,
    pub cover_decode_retries: HashMap<String, CoverRetryState>,
    pub recent_cover_paths: VecDeque<PathBuf>,
    pub evicted_cover_paths: Vec<PathBuf>,
    pub current_cover_path: Option<PathBuf>,

    pub connect_volume: f32,
    pub connect_muted: bool,
    pub connect_volume_dragging: bool,
    pub connect_volume_preview: f32,
    pub connect_is_remote: bool,
    pub connect_connected: bool,
    pub current_playback_origin: PlaybackOrigin,
    pub provider_mode: MusicProviderMode,
    pub yt_status_text: String,
}

impl RenderSnapshot {
    /// Record a cover path hit in real LRU order (oldest at front, most recent at back).
    pub fn record_recent_cover_path(&mut self, path: PathBuf) {
        if self.recent_cover_paths.back() == Some(&path) {
            return;
        }
        self.recent_cover_paths.retain(|p| p != &path);
        self.recent_cover_paths.push_back(path);
        let cap = MAX_IMAGE_CACHE_COVERS.saturating_mul(2);
        while self.recent_cover_paths.len() > cap {
            self.recent_cover_paths.pop_front();
        }
    }

    /// Insert or refresh a cached cover path while keeping `cover_paths` bounded to `MAX_COVER_PATHS`.
    /// Returns any evicted cover paths so the caller can evict them from Makepad's `ImageCache` if needed.
    pub fn insert_cover_path(&mut self, url: String, path: PathBuf) -> Vec<PathBuf> {
        if self.cover_paths.contains_key(&url) {
            self.cover_order.retain(|existing| existing != &url);
        }
        self.cover_order.push_back(url.clone());
        self.cover_paths.insert(url, path);

        let mut evicted = Vec::new();
        while self.cover_paths.len() > MAX_COVER_PATHS {
            let Some(oldest) = self.cover_order.pop_front() else {
                break;
            };
            if let Some(old_path) = self.cover_paths.remove(&oldest) {
                evicted.push(old_path);
            }
        }
        evicted
    }

    /// Remove a missing/corrupt cover path from all snapshot maps and return any URLs mapped to it.
    pub fn invalidate_cover_path(&mut self, path: &std::path::Path) -> Vec<String> {
        let mut removed_urls = Vec::new();
        self.cover_paths.retain(|url, p| {
            if p.as_path() == path {
                removed_urls.push(url.clone());
                false
            } else {
                true
            }
        });
        if !removed_urls.is_empty() {
            self.cover_order
                .retain(|url| !removed_urls.iter().any(|removed| removed == url));
        }
        self.recent_cover_paths.retain(|p| p.as_path() != path);
        self.evicted_cover_paths.retain(|p| p.as_path() != path);
        if self.current_cover_path.as_deref() == Some(path) {
            self.current_cover_path = None;
        }
        removed_urls
    }

    /// Record an async image decode failure for `url`.
    /// Returns `true` if the caller should immediately issue a single retry download.
    /// Further failures back off and cap total retries at `MAX_COVER_DECODE_RETRIES` per session.
    pub fn record_cover_decode_failure(&mut self, url: &str, now: std::time::Instant) -> bool {
        while self.cover_decode_retries.len() >= 512
            && !self.cover_decode_retries.contains_key(url)
        {
            let approx_failure_time = |st: &CoverRetryState| -> std::time::Instant {
                let offset = if st.retries_issued >= MAX_COVER_DECODE_RETRIES {
                    std::time::Duration::from_secs(24 * 60 * 60)
                } else if st.failures <= 1 {
                    std::time::Duration::from_secs(15)
                } else {
                    std::time::Duration::from_secs(30)
                };
                st.retry_after.checked_sub(offset).unwrap_or(st.retry_after)
            };
            let Some(oldest_key) = self
                .cover_decode_retries
                .iter()
                .min_by_key(|(_, st)| approx_failure_time(st))
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            self.cover_decode_retries.remove(&oldest_key);
        }
        let state = self
            .cover_decode_retries
            .entry(url.to_owned())
            .or_insert(CoverRetryState {
                failures: 0,
                retries_issued: 0,
                retry_after: now,
            });
        state.failures = state.failures.saturating_add(1);
        self.cover_requests.insert(url.to_owned(), now);
        if state.retries_issued == 0 && MAX_COVER_DECODE_RETRIES > 0 {
            state.retries_issued = 1;
            state.retry_after = now + std::time::Duration::from_secs(15);
            true
        } else if state.retries_issued < MAX_COVER_DECODE_RETRIES {
            state.retry_after = now + std::time::Duration::from_secs(30);
            false
        } else {
            state.retry_after = now + std::time::Duration::from_secs(24 * 60 * 60);
            false
        }
    }

    /// Gate non-blocking cover network requests with 15s deduplication and bounded decode-error backoff.
    pub fn allow_cover_request(&mut self, url: &str, now: std::time::Instant) -> bool {
        if let Some(retry) = self.cover_decode_retries.get_mut(url) {
            if retry.retries_issued >= MAX_COVER_DECODE_RETRIES || now < retry.retry_after {
                return false;
            }
            retry.retries_issued = retry.retries_issued.saturating_add(1);
            retry.retry_after = now + std::time::Duration::from_secs(30);
        }
        if self
            .cover_requests
            .get(url)
            .is_some_and(|t| now.duration_since(*t).as_secs() < 15)
        {
            return false;
        }
        if self.cover_requests.len() >= 512 && !self.cover_requests.contains_key(url) {
            self.cover_requests
                .retain(|_, t| now.duration_since(*t).as_secs() < 15);
            while self.cover_requests.len() >= 512 {
                let Some(oldest_key) = self
                    .cover_requests
                    .iter()
                    .min_by_key(|(_, t)| **t)
                    .map(|(k, _)| k.clone())
                else {
                    break;
                };
                self.cover_requests.remove(&oldest_key);
            }
        }
        self.cover_requests.insert(url.to_owned(), now);
        true
    }

    /// Prune `cover_paths` down to `keep_urls` (active + preloaded next track covers), returning evicted paths.
    pub fn prune_cover_paths(&mut self, keep_urls: &HashSet<String>) -> Vec<PathBuf> {
        self.cover_order.retain(|url| keep_urls.contains(url));
        self.cover_requests.retain(|url, _| keep_urls.contains(url));
        let mut evicted = Vec::new();
        self.cover_paths.retain(|url, path| {
            if keep_urls.contains(url) {
                true
            } else {
                evicted.push(path.clone());
                false
            }
        });
        let kept_paths: HashSet<PathBuf> = self.cover_paths.values().cloned().collect();
        self.recent_cover_paths
            .retain(|p| kept_paths.contains(p) || self.current_cover_path.as_ref() == Some(p));
        self.evicted_cover_paths.clear();
        evicted
    }

    /// Clear all cached cover paths and pending requests, returning removed paths.
    pub fn clear_cover_paths(&mut self) -> Vec<PathBuf> {
        self.cover_order.clear();
        self.cover_requests.clear();
        self.cover_decode_retries.clear();
        self.recent_cover_paths.clear();
        self.evicted_cover_paths.clear();
        self.cover_paths.drain().map(|(_, p)| p).collect()
    }
}

/// Collect cover URLs that should survive background/low-memory trims (current track + preloaded next track).
pub fn active_cover_urls(st: &PlayerUiState) -> HashSet<String> {
    let mut urls = HashSet::new();
    let mut push_track = |track: &Track| {
        for size in [200, 300, 400] {
            if let Some(url) = track.cover_url(size) {
                urls.insert(url);
            }
        }
    };
    if let Some(ref current) = st.current_track {
        push_track(current);
    }
    if let Some(ref dj_next) = st.dj_next_track {
        push_track(dj_next);
    }
    if !st.queue.is_empty() {
        let next_idx = if st.queue_index + 1 < st.queue.len() {
            Some(st.queue_index + 1)
        } else if st.repeat == RepeatMode::Playlist && st.queue.len() > 1 {
            Some(0)
        } else {
            None
        };
        if let Some(next_track) = next_idx.and_then(|i| st.queue.get(i)) {
            push_track(next_track);
        }
    }
    urls
}

/// Collect local cover file paths that should remain in `ImageCache` during trims.
pub fn active_cover_paths(st: Option<&PlayerUiState>, snap: &RenderSnapshot) -> HashSet<PathBuf> {
    let mut paths = HashSet::new();
    if let Some(ref p) = snap.current_cover_path {
        paths.insert(p.clone());
    }
    if let Some(st) = st {
        if let Some(ref p) = st.current_cover_path {
            paths.insert(p.clone());
        }
        for url in active_cover_urls(st) {
            if let Some(p) = snap.cover_paths.get(&url) {
                paths.insert(p.clone());
            }
        }
    }
    paths
}

impl Default for RenderSnapshot {
    fn default() -> Self {
        Self {
            palette: ThemePalette::default(),
            reduce_motion: false,
            foreground: true,
            wave_visible: true,
            route_transitioning: false,
            is_playing: false,
            is_buffering: false,
            snow_enabled: false,
            lights_enabled: false,
            cat_enabled: true,
            cat_coat: CatCoat::Ginger,
            progress_frac: 0.0,
            seek_dragging: false,
            seek_preview_frac: 0.0,
            eq_group: 0,
            eq_settings: EqSettings::default(),
            hourly_counts: [0; 24],
            new_release_cards: Arc::default(),
            new_releases_total: 0,
            chart_track_cards: Arc::default(),
            chart_tracks_title: String::new(),
            artist_release_cards: Arc::default(),
            editorial_cards: Arc::default(),
            playlist_cards: Arc::default(),
            search_entries: Arc::default(),
            library_entries: Arc::default(),
            queue_entries: Arc::default(),
            choice_entries: Arc::default(),
            queue_show_played: false,
            queue_has_current: false,
            queue_index: 0,
            current_track_id: None,
            current_track: None,
            library_empty_message: "",
            library_numbered: false,
            library_hide_like: false,
            search_in_progress: false,
            search_failed: false,
            search_has_response: false,
            lyrics: None,
            lyrics_track_id: None,
            lyrics_loading: false,
            lyrics_failed: false,
            active_line: None,
            active_word: None,
            previous_line: None,
            lyrics_blend: 0.0,
            cover_paths: HashMap::new(),
            cover_order: VecDeque::new(),
            cover_requests: HashMap::new(),
            cover_decode_retries: HashMap::new(),
            recent_cover_paths: VecDeque::new(),
            evicted_cover_paths: Vec::new(),
            current_cover_path: None,
            connect_volume: 1.0,
            connect_muted: false,
            connect_volume_dragging: false,
            connect_volume_preview: 1.0,
            connect_is_remote: false,
            connect_connected: false,
            current_playback_origin: PlaybackOrigin::default(),
            provider_mode: noctune_cache::AppSettings::default().effective_provider_mode(),
            yt_status_text: "YT: не проверялось".to_owned(),
        }
    }
}

static RENDER_SNAPSHOT: LazyLock<RwLock<RenderSnapshot>> =
    LazyLock::new(|| RwLock::new(RenderSnapshot::default()));

pub fn render_snapshot() -> &'static RwLock<RenderSnapshot> {
    &RENDER_SNAPSHOT
}

#[derive(Clone, Debug)]
pub enum UiAction {
    Navigate(NavRoute),
    SwitchPlayerRail(PlayerRailTarget),
    GoBack,
    SyncUi,
    RebuildLists,
    Redraw,
    ShowToast(String),
    SlidePlayer(bool),
    ToggleLyrics,
    OpenStudio { ai: bool },
    OpenCollection { title: String, tracks: Vec<Track> },
    OpenChoices { title: String, hint: String, options: Vec<ChoiceEntry> },
    CloseChoices,
    ApplyChoice(ChoiceValue),
    ShowAuthOverlay { visible: bool, dismissible: bool },
    StartAuth,
    CancelAuth(String),
    OpenOAuthUrl(String),
    EnterLocalAccess,
    ExecuteEntry(EntryAction),
    OpenTrackArtist(Track),
    OpenTrackAlbum(Track),
    OpenTrackActions { track: Track, slot: Option<(usize, u64)> },
    CloseTrackActions,
    RequestStats(Option<i64>),
    RequestSearch(String),
    ScheduleSearchDebounce,
    ClearSearch,
    RefreshStorage { clear: bool },
    RequestLyrics { track_id: String },
    FollowLyricsNow,
    SeekFraction(f64),
    TogglePlayPause,
    NextTrack,
    PrevTrack,
    ToggleLike(Track),
    CycleShuffle,
    CycleRepeat,
    DownloadOffline(Track),
    RemoveOffline(String),
    OpenNotificationsSettings,
    CopyToClipboard(String),
    PickAuthInterface(MobileInterface),
    PickAuthAccent(&'static str),
    CompleteOnboarding,
    OpenStylePicker,
    CopyAuthCode,
    RefreshAccountProfile,
    OpenExternalUrl(String),
    OpenLibraryTab { tab: LibrarySubTab, artists_mode: bool },
    OpenQrScanner,
    SyncCloudNow,
    PasteCloudSyncCode,
    ToggleCloudAutoSync,
    ToggleCloudSyncProfile,
    ToggleCloudSyncYtAuth,
    RequestNotificationPermission,
    RequestCameraPermission,
    CollectDebugReport,
    OpenConnectSheet(ConnectSheetMode),
    CloseConnectSheet,
    ConnectTransferTo(String),
    ConnectTakeoverLocal,
    ConnectSetActiveVolume(f32),
    ConnectToggleActiveMute,
    ConnectToggleEnabled,
    ConnectGenerateQr,
    ConnectCreateCode,
    ConnectJoinInput(String),
    ConnectSaveDeviceName(String),
    ConnectSavePrivateUrl(String),
    ConnectPasteInput,
    ConnectDeriveFromCloudSync,
    YtCheckConnection,
    YtSetProxy(String),
    YtSetCookie(String),
    YtClearCookie,
    YtSearchSwitchSource {
        canonical_key: String,
    },
    YtVersionsLoad(Track),
    YtVersionPlay {
        base_track: Track,
        yt_track: YtTrack,
    },
    YtVersionQueue {
        yt_track: YtTrack,
        next: bool,
    },
    YtVersionPin {
        ym_track_id: String,
        yt_track: YtTrack,
    },
    YtVersionUnpin(String),
    YtImportPlaylist(String),
    YtOpenImportSheet,
    YtOpenProxySheet,
    YtOpenAuthSheet,
    YtSubmitModalInput(String),
    YtPasteModalInput,
    YtClearModalInput,
    YtToggleEnabled(bool),
    YtToggleUseLanGateway(bool),
    YtToggleAutoFallback(bool),
    YtToggleAutoUncensor(bool),
    YtToggleUnifiedSearch(bool),
    YtSetWaveMixPercent(u8),
    SetProviderMode(MusicProviderMode),
    OpenProviderModePicker,
    FetchSearchCategory {
        query: String,
        filter_idx: usize,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum YtInputModalKind {
    Proxy,
    Cookie,
    ImportPlaylist,
}

#[derive(Clone, Debug, Default)]
pub struct YtVersionsSheetState {
    pub open: bool,
    pub loading: bool,
    pub track: Option<Track>,
    pub versions: Vec<YtTrack>,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConnectSheetMode {
    #[default]
    Devices,
    ShowQr,
    CreateCode,
    JoinInput,
    EditDeviceName,
    EditPrivateUrl,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ConnectDeviceUiItem {
    pub device_id: String,
    pub device_name: String,
    pub device_kind: DeviceKind,
    pub device_kind_label: &'static str,
    pub is_self: bool,
    pub is_active: bool,
    pub is_sleeping: bool,
    pub volume: f32,
    pub muted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustedDeviceUiItem {
    pub device_id: String,
    pub device_name: String,
    pub device_kind: DeviceKind,
    pub device_kind_label: &'static str,
    pub is_self: bool,
    pub fingerprint: String,
}

pub struct MobileConnectState {
    pub config: ConnectConfig,
    pub enabled: bool,
    pub connected: bool,
    pub is_remote: bool,
    pub active_device_id: Option<String>,
    pub active_device_name: String,
    pub status_text: String,
    pub room_id: Option<String>,
    pub active_volume: f32,
    pub active_muted: bool,
    pub devices: Vec<ConnectDeviceUiItem>,
    pub trusted_devices: Vec<TrustedDeviceUiItem>,
    pub pairing_qr_uri: Option<String>,
    pub spake2_code: Option<String>,
    pub spake2_expires_at_ms: Option<i64>,
    pub last_error: Option<String>,

    pub sheet_open: bool,
    pub sheet_height: f64,
    pub sheet_motion: Option<SheetMotion>,
    pub sheet_mode: ConnectSheetMode,
    pub root_mode: ConnectSheetMode,
    pub busy: bool,
    pub active_input: String,
}

impl Default for MobileConnectState {
    fn default() -> Self {
        let config = ConnectConfig::load();
        let device_name = config.device_name.clone();
        Self {
            enabled: config.enabled,
            config,
            connected: false,
            is_remote: false,
            active_device_id: None,
            active_device_name: device_name,
            status_text: "Выключено".to_owned(),
            room_id: None,
            active_volume: 1.0,
            active_muted: false,
            devices: Vec::new(),
            trusted_devices: Vec::new(),
            pairing_qr_uri: None,
            spake2_code: None,
            spake2_expires_at_ms: None,
            last_error: None,
            sheet_open: false,
            sheet_height: 0.0,
            sheet_motion: None,
            sheet_mode: ConnectSheetMode::Devices,
            root_mode: ConnectSheetMode::Devices,
            busy: false,
            active_input: String::new(),
        }
    }
}

impl MobileConnectState {
    /// Returns `true` when the active ConnectSheet drilled into a sub-mode below `root_mode`
    /// and Back should step back to `root_mode` rather than dismissing the sheet.
    pub fn connect_can_step_back(&self) -> bool {
        self.sheet_open && self.sheet_mode != self.root_mode
    }

    pub fn sync_from_config(&mut self, cfg: ConnectConfig) {
        self.enabled = cfg.enabled;
        if self.active_device_name.trim().is_empty() || !self.is_remote {
            self.active_device_name = cfg.device_name.clone();
        }
        if !cfg.enabled && !self.connected {
            self.status_text = "Выключено".to_owned();
        }
        self.config = cfg;
    }

    pub fn spake2_remaining_secs(&self, now_ms: i64) -> Option<u64> {
        let exp = self.spake2_expires_at_ms?;
        if exp <= now_ms {
            Some(0)
        } else {
            Some(((exp - now_ms) as u64).div_ceil(1000))
        }
    }

    pub fn format_device_fingerprint(device_id: &str) -> String {
        let trimmed = device_id.trim();
        let count = trimmed.chars().count();
        if count <= 12 {
            trimmed.to_owned()
        } else {
            let head: String = trimmed.chars().take(6).collect();
            let tail: String = trimmed.chars().skip(count - 4).collect();
            format!("{head}…{tail}")
        }
    }

    pub fn apply_core_snapshot(&mut self, snap: noctune_core::types::ConnectUiSnapshot) {
        self.enabled = snap.enabled;
        self.config.enabled = snap.enabled;
        self.config.device_name = snap.self_device_name.clone();
        self.config.device_id = snap.self_device_id.clone();
        self.config.relay_mode = snap.relay_mode;
        self.config.coordinator_url = snap.coordinator_url;
        self.config.private_relay_url = snap.private_relay_url;
        self.connected = snap.connected;
        self.is_remote = snap.target.is_remote();
        self.active_device_id = snap.active_device_id;
        self.active_device_name = snap
            .active_device_name
            .or_else(|| snap.target.remote_device_name().map(str::to_owned))
            .unwrap_or(snap.self_device_name);
        self.status_text = snap.status_text;
        self.room_id = snap.room_id;
        self.active_volume = snap.active_device_volume;
        self.active_muted = snap.active_device_muted;
        self.devices = snap
            .devices
            .into_iter()
            .map(|d| ConnectDeviceUiItem {
                device_id: d.device_id,
                device_name: d.device_name,
                device_kind: d.device_kind,
                device_kind_label: d.device_kind.label_ru(),
                is_self: d.is_self,
                is_active: d.is_active,
                is_sleeping: d.is_sleeping,
                volume: d.volume,
                muted: d.muted,
            })
            .collect();
        self.trusted_devices = snap
            .trusted_devices
            .into_iter()
            .map(|d| TrustedDeviceUiItem {
                device_id: d.device_id,
                device_name: d.device_name,
                device_kind: d.device_kind,
                device_kind_label: d.device_kind.label_ru(),
                is_self: d.is_self,
                fingerprint: d.key_fingerprint,
            })
            .collect();
        self.pairing_qr_uri = snap.pairing_qr_uri;
        self.spake2_code = snap.spake2_code;
        self.spake2_expires_at_ms = snap.spake2_expires_at_ms;
        self.last_error = snap.last_error;
        if !self.enabled
            || self.connected
            || self.room_id.is_some()
            || self.spake2_code.is_some()
            || self.last_error.is_some()
        {
            self.busy = false;
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaybackStamp {
    pub queue_revision: u64,
    pub queue_index: usize,
    pub current_track_id: Option<String>,
    pub is_playing: bool,
    pub is_buffering: bool,
    pub dj_mixing: bool,
    pub liked_ids_len: usize,
    pub playlists_len: usize,
    pub liked_albums_len: usize,
    pub liked_artists_len: usize,
    pub offline_tracks_len: usize,
    pub history_tracks_len: usize,
    pub liked_tracks_len: usize,
    pub current_cover_path: Option<PathBuf>,
    pub current_track_uncensor_badge: Option<String>,
    pub uncensor_overrides_len: usize,
    pub prefer_original_tracks: bool,
    pub uncensor_manifest_count: usize,
    pub current_playback_origin: PlaybackOrigin,
    pub provider_mode: MusicProviderMode,
    pub yt_enabled: bool,
    pub yt_use_lan_gateway: bool,
    pub yt_auto_fallback: bool,
    pub yt_auto_uncensor: bool,
    pub yt_unified_search: bool,
    pub yt_wave_mix_percent: u8,
}

impl PlaybackStamp {
    pub fn catalog_counts(&self) -> (usize, usize, usize, usize, usize, usize, usize) {
        (
            self.liked_ids_len,
            self.playlists_len,
            self.liked_albums_len,
            self.liked_artists_len,
            self.offline_tracks_len,
            self.history_tracks_len,
            self.liked_tracks_len,
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingDetailLoad {
    Artist(String),
    Album(String),
    Playlist { owner_uid: u64, kind: u64 },
}

impl PendingDetailLoad {
    pub fn matches(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Artist(a), Self::Artist(b)) => !a.is_empty() && a == b,
            (Self::Album(a), Self::Album(b)) => !a.is_empty() && a == b,
            (
                Self::Playlist {
                    owner_uid: a_uid,
                    kind: a_kind,
                },
                Self::Playlist {
                    owner_uid: b_uid,
                    kind: b_kind,
                },
            ) => a_kind == b_kind && a_uid == b_uid,
            _ => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingDetailRequest {
    pub request_id: u64,
    pub origin_route: NavRoute,
    pub target: PendingDetailLoad,
}

pub struct MobileState {
    pub route: NavRoute,
    pub settings_section: usize,
    pub settings_query: String,
    pub interface: MobileInterface,
    pub mobile_lg_nav_labels: bool,
    pub lib_sub: LibrarySubTab,
    pub lib_positions: [(usize, f64); 5],
    pub eq_origin: Option<NavRoute>,
    pub eq_from_player: bool,
    pub queue_origin: Option<NavRoute>,
    pub queue_from_player: bool,
    pub rail_origin: Option<NavRoute>,
    pub rail_from_player: bool,
    pub dj_entered_from_queue: bool,
    pub return_route: Option<NavRoute>,

    pub now_playing_open: bool,
    pub lyrics_open: bool,
    pub player_slide: Option<PlayerSlideMotion>,
    pub pull_height: Option<f64>,
    pub carousel: Option<CarouselMotion>,
    pub karaoke: KaraokeFollower,
    pub ime_height_dp: f64,

    pub choice_open: bool,
    pub choice_height: f64,
    pub sheet_motion: Option<SheetMotion>,
    pub pending_track: Option<(Track, Option<(usize, u64)>)>,
    pub confirm_download_removal: bool,

    pub auth_visible: bool,
    pub auth_dismissible: bool,
    pub auth_pick_style: bool,
    pub auth_busy: bool,
    pub auth_code: Option<String>,
    pub auth_copied: bool,
    pub auth_error: String,
    pub local_access: bool,
    pub confirm_url: Option<String>,

    pub search_query: String,
    pub search_filter: usize,
    pub search_resp: Option<SearchResponse>,
    pub search_pages: [u32; 4],
    pub search_exhausted: [bool; 4],
    pub yt_search_tabs_fetched: [bool; 4],
    pub search_loading_more: bool,
    pub landing: Option<LandingResponse>,
    pub landing_failed: bool,
    pub landing_fetched_at: Option<std::time::Instant>,
    pub landing_last_attempt: Option<std::time::Instant>,
    pub new_releases_albums_only: bool,
    pub opened_playlist: Option<OpenedCollection>,
    pub opened_artist: Option<ArtistBriefInfo>,
    pub artist_show_all_releases: bool,
    pub artist_albums_loading: bool,
    pub lib_albums_show_artists: bool,
    pub folder: Option<String>,
    pub moving_playlist: Option<String>,

    pub queue_form_open: bool,
    pub queue_show_played: bool,
    pub queue_snapshot: Option<u64>,

    pub stats_days: Option<i64>,
    pub stats_busy: bool,
    pub stats_cache: Option<(Option<i64>, noctune_core::ListeningStatsReport)>,
    pub stats_rendered: bool,
    pub studio: StudioState,
    pub eq_group: usize,

    pub wave_owner: Option<u64>,
    pub wave_preview: Option<Track>,
    pub tree_artists: Vec<noctune_core::HolidayTreeArtist>,
    pub tree_loading: bool,
    pub covers_since_trim: usize,
    pub recent_cover_paths: VecDeque<PathBuf>,
    pub storage_sizes: Option<(u64, u64)>,

    pub suspended: bool,
    pub local_date: Option<chrono::NaiveDate>,
    pub palette_key: Option<(u32, u32)>,
    pub palette: ThemePalette,
    pub playback_stamp: Option<PlaybackStamp>,
    pub toast_message: Option<String>,
    pub toast_ticks: u32,
    pub pending_detail_load: Option<PendingDetailLoad>,
    pub detail_request_id: u64,
    pub pending_detail_request: Option<PendingDetailRequest>,
    pub search_request_id: u64,
    pub pending_search_request: Option<(u64, String)>,
    pub media_started: bool,
    pub service_status: Option<bool>,
    pub notif_granted: Option<bool>,
    pub camera_granted: Option<bool>,
    pub notif_prompted_session: bool,
    pub metrics: Metrics,
    pub perf_summary: Option<String>,
    pub connect: MobileConnectState,
    pub current_playback_origin: PlaybackOrigin,
    pub provider_mode: MusicProviderMode,
    pub yt_transport_status: YtTransportStatus,
    pub yt_status_text: String,
    pub unified_search: Option<UnifiedSearchResponse>,
    pub yt_versions_sheet: YtVersionsSheetState,
    pub yt_input_modal: Option<YtInputModalKind>,
}

impl Default for MobileState {
    fn default() -> Self {
        let mut studio = StudioState::default();
        studio.request.track_count = 25;
        Self {
            route: NavRoute::Home,
            settings_section: 0,
            settings_query: String::new(),
            interface: MobileInterface::default(),
            mobile_lg_nav_labels: true,
            lib_sub: LibrarySubTab::Likes,
            lib_positions: [(0, 0.0); 5],
            eq_origin: None,
            eq_from_player: false,
            queue_origin: None,
            queue_from_player: false,
            rail_origin: None,
            rail_from_player: false,
            dj_entered_from_queue: false,
            return_route: None,
            now_playing_open: false,
            lyrics_open: false,
            player_slide: None,
            pull_height: None,
            carousel: None,
            karaoke: KaraokeFollower::default(),
            ime_height_dp: 0.0,
            choice_open: false,
            choice_height: 0.0,
            sheet_motion: None,
            pending_track: None,
            confirm_download_removal: false,
            auth_visible: false,
            auth_dismissible: false,
            auth_pick_style: false,
            auth_busy: false,
            auth_code: None,
            auth_copied: false,
            auth_error: String::new(),
            local_access: false,
            confirm_url: None,
            search_query: String::new(),
            search_filter: 0,
            search_resp: None,
            search_pages: [0; 4],
            search_exhausted: [false; 4],
            yt_search_tabs_fetched: [false; 4],
            search_loading_more: false,
            landing: None,
            landing_failed: false,
            landing_fetched_at: None,
            landing_last_attempt: None,
            new_releases_albums_only: false,
            opened_playlist: None,
            opened_artist: None,
            artist_show_all_releases: false,
            artist_albums_loading: false,
            lib_albums_show_artists: false,
            folder: None,
            moving_playlist: None,
            queue_form_open: false,
            queue_show_played: false,
            queue_snapshot: None,
            stats_days: Some(7),
            stats_busy: false,
            stats_cache: None,
            stats_rendered: false,
            studio,
            eq_group: 0,
            wave_owner: None,
            wave_preview: None,
            tree_artists: Vec::new(),
            tree_loading: false,
            covers_since_trim: 0,
            recent_cover_paths: VecDeque::new(),
            storage_sizes: None,
            suspended: false,
            local_date: None,
            palette_key: None,
            palette: ThemePalette::default(),
            playback_stamp: None,
            toast_message: None,
            toast_ticks: 0,
            pending_detail_load: None,
            detail_request_id: 0,
            pending_detail_request: None,
            search_request_id: 0,
            pending_search_request: None,
            media_started: false,
            service_status: None,
            notif_granted: None,
            camera_granted: None,
            notif_prompted_session: false,
            metrics: Metrics::default(),
            perf_summary: None,
            connect: MobileConnectState::default(),
            current_playback_origin: PlaybackOrigin::default(),
            provider_mode: noctune_cache::AppSettings::default().effective_provider_mode(),
            yt_transport_status: YtTransportStatus::default(),
            yt_status_text: YtTransportStatus::default().ui_label(),
            unified_search: None,
            yt_versions_sheet: YtVersionsSheetState::default(),
            yt_input_modal: None,
        }
    }
}

fn track_source_badge(st: &PlayerUiState, track: &Track) -> Option<String> {
    if st
        .current_track
        .as_ref()
        .is_some_and(|cur| cur.id == track.id)
    {
        match st.current_playback_origin {
            PlaybackOrigin::YtUncut | PlaybackOrigin::YtFallback | PlaybackOrigin::Yt => {
                return Some(st.current_playback_origin.badge().to_owned());
            }
            PlaybackOrigin::YmFlac => {}
        }
    }
    if track.is_youtube() {
        Some("YT".to_owned())
    } else {
        None
    }
}

pub(crate) fn playlist_subtitle(pl: &Playlist, with_prefix: bool) -> String {
    let is_yt_or_hybrid = pl.owner_uid() == 0 || pl.is_hybrid_or_youtube();
    if pl.track_count == 0 && is_yt_or_hybrid {
        if with_prefix {
            "Плейлист YT".to_owned()
        } else {
            "YouTube Music".to_owned()
        }
    } else {
        let count = plural_ru(pl.track_count as usize, "трек", "трека", "треков");
        if with_prefix {
            format!("Плейлист · {count}")
        } else {
            count
        }
    }
}

impl MobileState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Clear transient drag/slide/carousel gesture state on `MobileState`.
    pub fn reset_active_gestures(&mut self) {
        self.pull_height = None;
        self.player_slide = None;
        self.carousel = None;
    }

    /// Returns `true` while the soft virtual keyboard (IME) is visible on screen.
    pub fn is_ime_visible(&self) -> bool {
        self.ime_height_dp > 1.0
    }

    /// Effective visibility of bottom-bar tab labels for the active interface.
    /// `LiquidGlass` shows all 5 labels by default unless explicitly disabled by the user;
    /// `Classic` uses `settings.mobile_nav_labels` (defaults `false`); `Monolith` never uses captions.
    pub fn effective_nav_labels(&self, settings: Option<&noctune_cache::AppSettings>) -> bool {
        match self.interface {
            MobileInterface::LiquidGlass => settings
                .and_then(|s| s.mobile_lg_nav_labels)
                .unwrap_or(self.mobile_lg_nav_labels),
            MobileInterface::Classic => settings.is_some_and(|s| s.mobile_nav_labels),
            MobileInterface::Monolith => false,
        }
    }

    /// Register a new async Artist / Album / Playlist detail load tagged with a monotonic request ID
    /// and the originating route, invalidating any previous in-flight detail request.
    pub fn begin_detail_request(&mut self, target: PendingDetailLoad) -> u64 {
        self.detail_request_id = self.detail_request_id.wrapping_add(1);
        let id = self.detail_request_id;
        self.pending_detail_request = Some(PendingDetailRequest {
            request_id: id,
            origin_route: self.route,
            target,
        });
        id
    }

    /// Invalidate any pending async Artist / Album / Playlist detail request so late responses
    /// cannot hijack navigation after the user switched routes or opened an auth/blocking state.
    pub fn cancel_pending_detail_request(&mut self) {
        if self.pending_detail_request.take().is_some() {
            self.detail_request_id = self.detail_request_id.wrapping_add(1);
        }
    }

    /// Validate and consume an incoming async detail response.
    /// Drops stale, unsolicited, or hijacking responses when `auth_visible`, `now_playing_open`,
    /// route changed, or request ID / target no longer matches.
    pub fn take_matching_detail_request(
        &mut self,
        target: &PendingDetailLoad,
        alt_target: Option<&PendingDetailLoad>,
    ) -> bool {
        if self.auth_visible
            || self.now_playing_open
            || self.choice_open
            || self.connect.sheet_open
            || self.pending_track.is_some()
        {
            return false;
        }
        let Some(ref pending) = self.pending_detail_request else {
            return false;
        };
        if pending.request_id != self.detail_request_id || self.route != pending.origin_route {
            return false;
        }
        let matched = pending.target.matches(target)
            || alt_target.is_some_and(|alt| pending.target.matches(alt));
        if matched {
            self.pending_detail_request = None;
            true
        } else {
            false
        }
    }

    /// Consume a pending detail request if a failure notification matches the currently active request.
    pub fn take_matching_detail_failure(&mut self, target: &PendingDetailLoad) -> bool {
        if self.auth_visible
            || self.now_playing_open
            || self.choice_open
            || self.connect.sheet_open
            || self.pending_track.is_some()
        {
            return false;
        }
        let matched = self.pending_detail_request.as_ref().is_some_and(|pending| {
            pending.request_id == self.detail_request_id
                && self.route == pending.origin_route
                && pending.target.matches(target)
        });
        if matched {
            self.pending_detail_request = None;
        }
        matched
    }

    /// Advance `search_request_id` and register the active query for matching async search results.
    pub fn begin_search_request(&mut self, query: &str) -> u64 {
        self.search_request_id = self.search_request_id.wrapping_add(1);
        let id = self.search_request_id;
        self.pending_search_request = Some((id, query.trim().to_owned()));
        id
    }

    /// Advance `search_request_id` and clear any active search request (on clear / edit / mode switch).
    pub fn invalidate_search_request(&mut self) -> u64 {
        self.search_request_id = self.search_request_id.wrapping_add(1);
        self.pending_search_request = None;
        self.search_request_id
    }

    /// Validate whether an incoming async search notification still matches the user's current query
    /// and request generation.
    pub fn accept_search_response(&self, response_query: &str) -> bool {
        let active = self.search_query.trim();
        if active.is_empty() {
            return false;
        }
        let resp_q = response_query.trim();
        if !resp_q.is_empty() && !resp_q.eq_ignore_ascii_case(active) {
            return false;
        }
        if let Some((req_id, ref pending_q)) = self.pending_search_request {
            req_id == self.search_request_id && pending_q.trim().eq_ignore_ascii_case(active)
        } else {
            self.search_request_id == 0 && !resp_q.is_empty()
        }
    }

    /// Validate whether an incoming async search failure still matches the active search request
    /// generation (and query when provided). Rejects stale failures from earlier queries or cleared search.
    pub fn accept_search_failure(
        &self,
        request_id: Option<u64>,
        failed_query: Option<&str>,
    ) -> bool {
        let active = self.search_query.trim();
        if active.is_empty() {
            return false;
        }
        if let Some(req_id) = request_id
            && req_id != self.search_request_id
        {
            return false;
        }
        if let Some(q) = failed_query {
            let q = q.trim();
            if !q.is_empty() && !q.eq_ignore_ascii_case(active) {
                return false;
            }
        }
        match &self.pending_search_request {
            Some((pending_id, pending_q)) => {
                *pending_id == self.search_request_id
                    && pending_q.trim().eq_ignore_ascii_case(active)
                    && request_id.is_none_or(|id| id == *pending_id)
            }
            None => false,
        }
    }

    pub fn active_lib_sub(&self) -> LibrarySubTab {
        self.lib_sub
    }

    pub fn note_recent_cover_path(&mut self, path: PathBuf) {
        if self.recent_cover_paths.back() == Some(&path) {
            return;
        }
        self.recent_cover_paths.retain(|p| p != &path);
        self.recent_cover_paths.push_back(path);
        while self.recent_cover_paths.len() > MAX_IMAGE_CACHE_COVERS {
            self.recent_cover_paths.pop_front();
        }
    }

    pub fn visible_queue_range(
        len: usize,
        index: usize,
        has_current: bool,
        played: bool,
    ) -> Range<usize> {
        let current = has_current.then_some(index).filter(|&i| i < len);
        if played {
            0..current.unwrap_or_default()
        } else {
            current.map_or(0, |i| i + 1)..len
        }
    }

    pub fn current_in_queue(st: &PlayerUiState) -> bool {
        st.current_track.as_ref().is_some_and(|track| {
            st.queue
                .get(st.queue_index)
                .is_some_and(|queued| queued.id == track.id)
        })
    }

    /// Resolve and apply theme palette. Returns `true` if the resolved palette changed.
    pub fn apply_palette(&mut self, accent_id: &str, bg_id: &str) -> bool {
        let resolved = match self.interface {
            MobileInterface::Classic => ThemePalette::classic(accent_id, bg_id),
            MobileInterface::Monolith => ThemePalette::resolve(accent_id, bg_id),
            MobileInterface::LiquidGlass => ThemePalette::liquid_glass(accent_id, bg_id),
        };
        let key = resolved.key();
        if self.palette_key == Some(key) {
            return false;
        }
        self.palette_key = Some(key);
        self.palette = resolved;
        render_snapshot().write().palette = resolved;
        true
    }

    pub fn sync_render_flags(&self, st: &PlayerUiState, date: chrono::NaiveDate) {
        let home = self.route == NavRoute::Home && !self.now_playing_open;
        let lights = home && st.settings.show_holiday_lights(date);
        let snow = home && st.settings.snow_effect && !st.settings.mobile_reduce_motion;

        let mut snap = render_snapshot().write();
        let wave_visible =
            !snap.route_transitioning && !self.suspended && home && !self.auth_visible;
        snap.reduce_motion = st.settings.mobile_reduce_motion;
        snap.foreground = !self.suspended;
        snap.wave_visible = wave_visible;
        snap.is_playing = st.is_playing;
        snap.is_buffering = st.is_buffering;
        snap.snow_enabled = snow;
        snap.lights_enabled = lights;
        snap.cat_enabled = st.settings.holiday_cat_repairs && !st.settings.mobile_reduce_motion;
        snap.cat_coat = st.settings.holiday_cat_coat;
        snap.eq_group = self.eq_group;
        snap.eq_settings = st.settings.eq.clone();
        snap.queue_index = st.queue_index;
        snap.queue_show_played = self.queue_show_played;
        snap.queue_has_current = Self::current_in_queue(st);
        snap.current_track_id = st.current_track.as_ref().map(|t| t.id.clone());
        snap.current_track = st.current_track.clone();
        snap.current_cover_path = st.current_cover_path.clone();
        snap.provider_mode = st.settings.effective_provider_mode();
        snap.connect_is_remote = self.connect.is_remote;
        snap.connect_connected = self.connect.connected;
        snap.connect_muted = if self.connect.is_remote {
            self.connect.active_muted
        } else {
            st.muted
        };
        if !snap.connect_volume_dragging {
            let vol = if self.connect.is_remote {
                self.connect.active_volume
            } else {
                st.volume
            }
            .clamp(0.0, 1.0);
            snap.connect_volume = vol;
            snap.connect_volume_preview = vol;
        }
    }

    pub fn rebuild_lists(&self, st: &PlayerUiState) {
        if self.metrics.enabled {
            self.metrics.lists.set(self.metrics.lists.get() + 1);
        }

        let mode = st.settings.effective_provider_mode();

        // 1a. New Releases Shelf (albums/singles), Track/Chart Shelf (YT Quick Picks / Trending / Charts),
        //     and Editorial Shelf (playlists + wave presets)
        let mut new_releases = Vec::new();
        let mut new_releases_total = 0usize;
        let mut seen_nr = HashSet::new();
        let mut chart_tracks_raw: Vec<Track> = Vec::new();
        let mut chart_tracks_title = String::new();
        let mut seen_chart = HashSet::new();
        let mut editorial = Vec::new();
        let mut seen_ed = HashSet::new();
        if let Some(ref landing) = self.landing {
            for block in &landing.blocks {
                if block.block_type == "new-releases" {
                    for ent in &block.entities {
                        if let Ok(alb) = Album::deserialize(&ent.data)
                            && !alb.id.is_empty()
                            && !alb.title.is_empty()
                            && seen_nr.insert(alb.id.clone())
                        {
                            new_releases_total += 1;
                            if self.new_releases_albums_only && !alb.is_full_album() {
                                continue;
                            }
                            let artists = alb.artist_names();
                            let subtitle = if artists.is_empty() {
                                alb.kind_label().to_string()
                            } else {
                                format!("{artists} · {}", alb.kind_label())
                            };
                            new_releases.push(CardEntry {
                                title: alb.display_title(),
                                subtitle,
                                cover_url: alb.cover_url(400),
                                action: EntryAction::Album(alb.id.clone()),
                            });
                        }
                    }
                    continue;
                }
                if block.block_type == "chart" {
                    let mut block_added = false;
                    for ent in &block.entities {
                        let tr_opt: Option<Track> = ent
                            .data
                            .get("track")
                            .and_then(|v| Track::deserialize(v).ok())
                            .or_else(|| Track::deserialize(&ent.data).ok());
                        if let Some(tr) = tr_opt
                            && !tr.id.is_empty()
                            && !tr.title.is_empty()
                            && seen_chart.insert(tr.id.clone())
                        {
                            chart_tracks_raw.push(tr);
                            block_added = true;
                        }
                    }
                    if block_added && chart_tracks_title.is_empty() && !block.title.trim().is_empty()
                    {
                        chart_tracks_title = block.title.trim().to_owned();
                    }
                    continue;
                }
                for ent in &block.entities {
                    let pl_opt: Option<Playlist> = ent
                        .data
                        .get("data")
                        .and_then(|v| Playlist::deserialize(v).ok())
                        .or_else(|| Playlist::deserialize(&ent.data).ok());
                    if let Some(pl) = pl_opt.filter(|p| !p.title.is_empty() && p.kind > 0)
                        && seen_ed.insert((pl.owner_uid(), pl.kind))
                    {
                        editorial.push(CardEntry {
                            title: pl.title.clone(),
                            subtitle: playlist_subtitle(&pl, false),
                            cover_url: pl.cover_url(400),
                            action: EntryAction::OpenPlaylist {
                                owner_uid: pl.owner_uid(),
                                kind: pl.kind,
                                title: pl.title.clone(),
                            },
                        });
                    }
                }
            }
        }
        let chart_tracks_arc = Arc::new(chart_tracks_raw);
        let chart_track_cards: Vec<CardEntry> = chart_tracks_arc
            .iter()
            .enumerate()
            .map(|(index, t)| CardEntry {
                title: t.display_title(),
                subtitle: t.artist_names(),
                cover_url: t.cover_url(400),
                action: EntryAction::PlayTrackInList {
                    tracks: Arc::clone(&chart_tracks_arc),
                    index,
                },
            })
            .collect();
        if !mode.is_youtube_only() {
            for p in &st.settings.wave_presets {
                editorial.push(CardEntry {
                    title: p.name.clone(),
                    subtitle: "Пресет волны".into(),
                    cover_url: p.cover_url.clone(),
                    action: EntryAction::WavePreset {
                        seeds: p.seeds.clone(),
                        title: p.name.clone(),
                    },
                });
            }
        }

        // 1b. Artist Releases Shelf (when viewing an opened artist)
        let mut artist_releases = Vec::new();
        if self.opened_playlist.is_none()
            && let Some(ref artist) = self.opened_artist
        {
            for alb in &artist.albums {
                let subtitle = match alb.release_date_short() {
                    Some(d) => format!("{d} · {}", alb.kind_label()),
                    None => alb.kind_label().to_string(),
                };
                artist_releases.push(CardEntry {
                    title: alb.display_title(),
                    subtitle,
                    cover_url: alb.cover_url(400),
                    action: EntryAction::Album(alb.id.clone()),
                });
            }
        }

        // 1c. Personal Playlists Shelf
        let mut pls = Vec::with_capacity(st.playlists.len());
        for pl in &st.playlists {
            pls.push(CardEntry {
                title: pl.title.clone(),
                subtitle: playlist_subtitle(pl, false),
                cover_url: pl.cover_url(400),
                action: EntryAction::OpenPlaylist {
                    owner_uid: pl.owner_uid(),
                    kind: pl.kind,
                    title: pl.title.clone(),
                },
            });
        }

        // 2. Search list
        let mut search = Vec::new();
        let trimmed_query = self.search_query.trim();
        let unified_active = self.unified_search.as_ref().filter(|u| {
            !mode.is_yandex_only()
                && (trimmed_query.is_empty() || u.query.eq_ignore_ascii_case(trimmed_query))
                && (mode.is_youtube_only()
                    || (st.settings.yt_music.enabled && st.settings.yt_music.unified_search)
                    || self.search_resp.is_none())
        });
        if let Some(unified) = unified_active {
            match self.search_filter {
                0 if !unified.tracks.is_empty() || self.search_resp.is_none() => {
                    let mut all_tracks_vec = Vec::with_capacity(unified.tracks.len());
                    let mut seen_ids: HashSet<&str> = HashSet::new();
                    for group in &unified.tracks {
                        if let Some(ref ym) = group.ym_track
                            && !ym.id.is_empty()
                        {
                            seen_ids.insert(ym.id.as_str());
                        }
                        if let Some(ref yt) = group.yt_track
                            && !yt.id.is_empty()
                        {
                            seen_ids.insert(yt.id.as_str());
                        }
                        if let Some(t) = group.active_track() {
                            all_tracks_vec.push(t.clone());
                        }
                    }
                    let unified_count = all_tracks_vec.len();
                    if self.search_pages[0] > 0
                        && let Some(trs) = self.search_resp.as_ref().and_then(|r| r.tracks.as_ref())
                    {
                        for t in &trs.results {
                            if t.id.is_empty() || seen_ids.insert(t.id.as_str()) {
                                all_tracks_vec.push(t.clone());
                            }
                        }
                    }
                    let all_tracks = Arc::new(all_tracks_vec);
                    let mut idx = 0usize;
                    for group in &unified.tracks {
                        let Some(t) = group.active_track() else {
                            continue;
                        };
                        let allow_switch = mode.is_hybrid() && group.can_switch_source();
                        let badge = if allow_switch {
                            Some(match &group.selected_source {
                                TrackSource::YouTube { .. } => "YT ⇄ YM".to_owned(),
                                TrackSource::Yandex => "YM ⇄ YT".to_owned(),
                            })
                        } else if !group.badge.is_empty() {
                            Some(group.badge.to_owned())
                        } else {
                            track_source_badge(st, t)
                        };
                        search.push(ListEntry {
                            title: t.display_title(),
                            subtitle: crate::uncensor_ui::track_list_subtitle(st, t),
                            meta: fmt_time(t.duration_secs()),
                            is_ai: false,
                            cover_url: t.cover_url(200),
                            is_liked: st.liked_ids.contains(&t.id),
                            can_like: true,
                            source_badge: badge,
                            alt_switch_action: allow_switch.then(|| {
                                UiAction::YtSearchSwitchSource {
                                    canonical_key: group.canonical_key.clone(),
                                }
                            }),
                            yt_versions_track: None,
                            action: EntryAction::PlayTrackInList {
                                tracks: Arc::clone(&all_tracks),
                                index: idx,
                            },
                        });
                        idx += 1;
                    }
                    for (i, t) in all_tracks.iter().enumerate().skip(unified_count) {
                        search.push(ListEntry {
                            title: t.display_title(),
                            subtitle: crate::uncensor_ui::track_list_subtitle(st, t),
                            meta: fmt_time(t.duration_secs()),
                            is_ai: false,
                            cover_url: t.cover_url(200),
                            is_liked: st.liked_ids.contains(&t.id),
                            can_like: true,
                            source_badge: track_source_badge(st, t),
                            alt_switch_action: None,
                            yt_versions_track: None,
                            action: EntryAction::PlayTrackInList {
                                tracks: Arc::clone(&all_tracks),
                                index: i,
                            },
                        });
                    }
                }
                1 if !unified.artists.is_empty() || self.search_resp.is_none() => {
                    let mut seen_artists: HashSet<String> = HashSet::new();
                    let mut push_artist = |list: &mut Vec<ListEntry>, artist: &noctune_api::Artist| {
                        if !artist.id.is_empty() && !seen_artists.insert(artist.id.clone()) {
                            return;
                        }
                        let is_yt = artist.is_youtube();
                        list.push(ListEntry {
                            title: artist.name.clone(),
                            subtitle: if is_yt {
                                "Исполнитель · YouTube".into()
                            } else {
                                "Исполнитель".into()
                            },
                            meta: "›".into(),
                            cover_url: artist.cover_url(200),
                            is_ai: false,
                            is_liked: false,
                            can_like: false,
                            source_badge: is_yt.then(|| "YT".to_owned()),
                            alt_switch_action: None,
                            yt_versions_track: None,
                            action: EntryAction::Artist(artist.id.clone()),
                        });
                    };
                    for artist in &unified.artists {
                        push_artist(&mut search, artist);
                    }
                    if self.search_pages[1] > 0
                        && let Some(bucket) = self.search_resp.as_ref().and_then(|r| r.artists.as_ref())
                    {
                        for artist in &bucket.results {
                            push_artist(&mut search, artist);
                        }
                    }
                }
                2 if !unified.albums.is_empty() || self.search_resp.is_none() => {
                    let mut seen_albums: HashSet<String> = HashSet::new();
                    let mut push_album = |list: &mut Vec<ListEntry>, album: &Album| {
                        if !album.id.is_empty() && !seen_albums.insert(album.id.clone()) {
                            return;
                        }
                        let is_yt = album.is_youtube();
                        let artists = album.artist_names();
                        let subtitle = match (artists.is_empty(), album.release_date_short()) {
                            (false, Some(d)) => format!("{artists} · {d}"),
                            (false, None) => artists,
                            (true, Some(d)) => d,
                            (true, None) => String::new(),
                        };
                        list.push(ListEntry {
                            title: album.display_title(),
                            subtitle,
                            meta: album.kind_label().to_owned(),
                            cover_url: album.cover_url(200),
                            is_ai: false,
                            is_liked: false,
                            can_like: false,
                            source_badge: is_yt.then(|| "YT".to_owned()),
                            alt_switch_action: None,
                            yt_versions_track: None,
                            action: EntryAction::Album(album.id.clone()),
                        });
                    };
                    for album in &unified.albums {
                        push_album(&mut search, album);
                    }
                    if self.search_pages[2] > 0
                        && let Some(bucket) = self.search_resp.as_ref().and_then(|r| r.albums.as_ref())
                    {
                        for album in &bucket.results {
                            push_album(&mut search, album);
                        }
                    }
                }
                3 if !unified.playlists.is_empty() || self.search_resp.is_none() => {
                    let mut seen_playlists: HashSet<(u64, u64)> = HashSet::new();
                    let mut push_playlist = |list: &mut Vec<ListEntry>, pl: &Playlist| {
                        if !seen_playlists.insert((pl.owner_uid(), pl.kind)) {
                            return;
                        }
                        let is_yt = pl.is_hybrid_or_youtube() || pl.owner_uid() == 0;
                        list.push(ListEntry {
                            title: pl.title.clone(),
                            subtitle: playlist_subtitle(pl, true),
                            meta: String::new(),
                            is_ai: false,
                            cover_url: pl.cover_url(200),
                            is_liked: false,
                            can_like: false,
                            source_badge: is_yt.then(|| "YT".to_owned()),
                            alt_switch_action: None,
                            yt_versions_track: None,
                            action: EntryAction::OpenPlaylist {
                                owner_uid: pl.owner_uid(),
                                kind: pl.kind,
                                title: pl.title.clone(),
                            },
                        });
                    };
                    for pl in &unified.playlists {
                        push_playlist(&mut search, pl);
                    }
                    if self.search_pages[3] > 0
                        && let Some(bucket) =
                            self.search_resp.as_ref().and_then(|r| r.playlists.as_ref())
                    {
                        for pl in &bucket.results {
                            push_playlist(&mut search, pl);
                        }
                    }
                }
                _ => {}
            }
        }
        if let Some(ref resp) = self.search_resp {
            let push_more = |list: &mut Vec<ListEntry>,
                             filter_idx: usize,
                             kind: &str,
                             loaded: usize,
                             total: u32| {
                if trimmed_query.is_empty() {
                    return;
                }
                let display_total = (total as usize).max(loaded);
                let subtitle = if self.search_loading_more {
                    "Загружаем…".into()
                } else {
                    format!("Показано {loaded} из {display_total}")
                };
                list.push(ListEntry {
                    title: "Показать ещё".into(),
                    subtitle,
                    meta: "↓".into(),
                    is_ai: false,
                    cover_url: None,
                    is_liked: false,
                    can_like: false,
                    source_badge: None,
                    alt_switch_action: None,
                    yt_versions_track: None,
                    action: EntryAction::LoadMoreSearch {
                        query: trimmed_query.to_owned(),
                        kind: kind.to_owned(),
                        filter_idx,
                        next_page: self.search_pages[filter_idx] + 1,
                    },
                });
            };
            if let Some(trs) = resp.tracks.as_ref().filter(|_| self.search_filter == 0) {
                if search.is_empty() {
                    let all_tracks = Arc::new(trs.results.clone());
                    for (i, t) in trs.results.iter().enumerate() {
                        search.push(ListEntry {
                            title: t.display_title(),
                            subtitle: crate::uncensor_ui::track_list_subtitle(st, t),
                            meta: fmt_time(t.duration_secs()),
                            is_ai: false,
                            cover_url: t.cover_url(200),
                            is_liked: st.liked_ids.contains(&t.id),
                            can_like: true,
                            source_badge: track_source_badge(st, t),
                            alt_switch_action: None,
                            yt_versions_track: None,
                            action: EntryAction::PlayTrackInList {
                                tracks: Arc::clone(&all_tracks),
                                index: i,
                            },
                        });
                    }
                }
                if !self.search_exhausted[0] && trs.has_more(self.search_pages[0]) {
                    let rendered_loaded = search.len();
                    push_more(&mut search, 0, "track", rendered_loaded, trs.total);
                }
            }
            if let Some(bucket) = resp.artists.as_ref().filter(|_| self.search_filter == 1) {
                if search.is_empty() {
                    for artist in &bucket.results {
                        let is_yt = artist.is_youtube();
                        search.push(ListEntry {
                            title: artist.name.clone(),
                            subtitle: if is_yt {
                                "Исполнитель · YouTube".into()
                            } else {
                                "Исполнитель".into()
                            },
                            meta: "›".into(),
                            cover_url: artist.cover_url(200),
                            is_ai: false,
                            is_liked: false,
                            can_like: false,
                            source_badge: is_yt.then(|| "YT".to_owned()),
                            alt_switch_action: None,
                            yt_versions_track: None,
                            action: EntryAction::Artist(artist.id.clone()),
                        });
                    }
                }
                if !self.search_exhausted[1] && bucket.has_more(self.search_pages[1]) {
                    let rendered_loaded = search.len();
                    push_more(&mut search, 1, "artist", rendered_loaded, bucket.total);
                }
            }
            if let Some(bucket) = resp.albums.as_ref().filter(|_| self.search_filter == 2) {
                if search.is_empty() {
                    for album in &bucket.results {
                        let is_yt = album.is_youtube();
                        let artists = album.artist_names();
                        let subtitle = match (artists.is_empty(), album.release_date_short()) {
                            (false, Some(d)) => format!("{artists} · {d}"),
                            (false, None) => artists,
                            (true, Some(d)) => d,
                            (true, None) => String::new(),
                        };
                        search.push(ListEntry {
                            title: album.display_title(),
                            subtitle,
                            meta: album.kind_label().to_owned(),
                            cover_url: album.cover_url(200),
                            is_ai: false,
                            is_liked: false,
                            can_like: false,
                            source_badge: is_yt.then(|| "YT".to_owned()),
                            alt_switch_action: None,
                            yt_versions_track: None,
                            action: EntryAction::Album(album.id.clone()),
                        });
                    }
                }
                if !self.search_exhausted[2] && bucket.has_more(self.search_pages[2]) {
                    let rendered_loaded = search.len();
                    push_more(&mut search, 2, "album", rendered_loaded, bucket.total);
                }
            }
            if let Some(pls_bucket) = resp.playlists.as_ref().filter(|_| self.search_filter == 3) {
                if search.is_empty() {
                    for pl in &pls_bucket.results {
                        let is_yt = pl.is_hybrid_or_youtube() || pl.owner_uid() == 0;
                        search.push(ListEntry {
                            title: pl.title.clone(),
                            subtitle: playlist_subtitle(pl, true),
                            meta: String::new(),
                            is_ai: false,
                            cover_url: pl.cover_url(200),
                            is_liked: false,
                            can_like: false,
                            source_badge: is_yt.then(|| "YT".to_owned()),
                            alt_switch_action: None,
                            yt_versions_track: None,
                            action: EntryAction::OpenPlaylist {
                                owner_uid: pl.owner_uid(),
                                kind: pl.kind,
                                title: pl.title.clone(),
                            },
                        });
                    }
                }
                if !self.search_exhausted[3] && pls_bucket.has_more(self.search_pages[3]) {
                    let rendered_loaded = search.len();
                    push_more(
                        &mut search,
                        3,
                        "playlist",
                        rendered_loaded,
                        pls_bucket.total,
                    );
                }
            }
        }

        // 3. Library list
        let mut lib = Vec::new();
        if let Some(ref opened) = self.opened_playlist {
            let all_tracks = Arc::new(opened.tracks.clone());
            for (i, t) in opened.tracks.iter().enumerate() {
                lib.push(ListEntry {
                    title: t.display_title(),
                    subtitle: crate::uncensor_ui::track_list_subtitle(st, t),
                    meta: fmt_time(t.duration_secs()),
                    is_ai: false,
                    cover_url: t.cover_url(200),
                    is_liked: st.liked_ids.contains(&t.id),
                    can_like: true,
                    source_badge: track_source_badge(st, t),
                    alt_switch_action: None,
                    yt_versions_track: None,
                    action: EntryAction::PlayTrackInList {
                        tracks: Arc::clone(&all_tracks),
                        index: i,
                    },
                });
            }
        } else if let Some(ref artist) = self.opened_artist {
            if self.artist_show_all_releases || artist.popular_tracks.is_empty() {
                for alb in &artist.albums {
                    let subtitle = match alb.release_date_short() {
                        Some(d) => format!("{} · {d}", alb.kind_label()),
                        None => alb.kind_label().to_string(),
                    };
                    lib.push(ListEntry {
                        title: alb.display_title(),
                        subtitle,
                        meta: "›".into(),
                        is_ai: false,
                        cover_url: alb.cover_url(200),
                        is_liked: false,
                        can_like: false,
                        source_badge: None,
                        alt_switch_action: None,
                        yt_versions_track: None,
                        action: EntryAction::Album(alb.id.clone()),
                    });
                }
                if let Some(ref pager) = artist.albums_pager
                    && pager.has_more()
                {
                    let subtitle = if self.artist_albums_loading {
                        "Загружаем…".into()
                    } else {
                        format!("Показано {} из {}", artist.albums.len(), pager.total)
                    };
                    lib.push(ListEntry {
                        title: "Показать ещё релизы".into(),
                        subtitle,
                        meta: "↓".into(),
                        is_ai: false,
                        cover_url: None,
                        is_liked: false,
                        can_like: false,
                        source_badge: None,
                        alt_switch_action: None,
                        yt_versions_track: None,
                        action: EntryAction::LoadMoreArtistAlbums {
                            artist_id: artist.artist.id.clone(),
                            next_page: pager.page + 1,
                        },
                    });
                }
                for alb in &artist.also_albums {
                    let subtitle = match alb.release_date_short() {
                        Some(d) => format!("Участвует · {d}"),
                        None => "Участвует в альбоме".into(),
                    };
                    lib.push(ListEntry {
                        title: alb.display_title(),
                        subtitle,
                        meta: "›".into(),
                        is_ai: false,
                        cover_url: alb.cover_url(200),
                        is_liked: false,
                        can_like: false,
                        source_badge: None,
                        alt_switch_action: None,
                        yt_versions_track: None,
                        action: EntryAction::Album(alb.id.clone()),
                    });
                }
            } else {
                let all_tracks = Arc::new(artist.popular_tracks.clone());
                for (i, t) in artist.popular_tracks.iter().enumerate() {
                    lib.push(ListEntry {
                        title: t.display_title(),
                        subtitle: crate::uncensor_ui::track_list_subtitle(st, t),
                        meta: fmt_time(t.duration_secs()),
                        is_ai: false,
                        cover_url: t.cover_url(200),
                        is_liked: st.liked_ids.contains(&t.id),
                        can_like: true,
                        source_badge: track_source_badge(st, t),
                        alt_switch_action: None,
                        yt_versions_track: None,
                        action: EntryAction::PlayTrackInList {
                            tracks: Arc::clone(&all_tracks),
                            index: i,
                        },
                    });
                }
            }
        } else {
            match self.lib_sub {
                LibrarySubTab::Likes => {
                    let all_tracks = Arc::new(st.liked_tracks.clone());
                    for (i, t) in st.liked_tracks.iter().enumerate() {
                        lib.push(ListEntry {
                            title: t.display_title(),
                            subtitle: crate::uncensor_ui::track_list_subtitle(st, t),
                            meta: fmt_time(t.duration_secs()),
                            is_ai: false,
                            cover_url: t.cover_url(200),
                            is_liked: true,
                            can_like: true,
                            source_badge: track_source_badge(st, t),
                            alt_switch_action: None,
                            yt_versions_track: None,
                            action: EntryAction::PlayTrackInList {
                                tracks: Arc::clone(&all_tracks),
                                index: i,
                            },
                        });
                    }
                }
                LibrarySubTab::Playlists => {
                    let choosing = self.moving_playlist.is_some();
                    if !choosing && self.folder.is_none() {
                        for folder in &st.settings.folders {
                            let count = folder.items.iter().filter(|k| k.starts_with("pl:")).count();
                            let hint = format!(
                                "Папка · {}",
                                plural_ru(count, "плейлист", "плейлиста", "плейлистов")
                            );
                            lib.push(ListEntry {
                                title: folder.name.clone(),
                                subtitle: hint,
                                meta: "›".into(),
                                is_ai: false,
                                cover_url: None,
                                is_liked: false,
                                can_like: false,
                                source_badge: None,
                                alt_switch_action: None,
                                yt_versions_track: None,
                                action: EntryAction::Folder(folder.id.clone()),
                            });
                        }
                    }
                    for pl in &st.playlists {
                        let key = format!("pl:{}:{}", pl.owner_uid(), pl.kind);
                        if choosing || st.settings.item_folder_id(&key) != self.folder.as_deref() {
                            continue;
                        }
                        lib.push(ListEntry {
                            title: pl.title.clone(),
                            subtitle: playlist_subtitle(pl, false),
                            meta: String::new(),
                            is_ai: false,
                            cover_url: pl.cover_url(200),
                            is_liked: false,
                            can_like: false,
                            source_badge: None,
                            alt_switch_action: None,
                            yt_versions_track: None,
                            action: EntryAction::FiledPlaylist {
                                owner_uid: pl.owner_uid(),
                                kind: pl.kind,
                                title: pl.title.clone(),
                            },
                        });
                    }
                }
                LibrarySubTab::Albums => {
                    if self.lib_albums_show_artists && !st.liked_artists.is_empty() {
                        for artist in &st.liked_artists {
                            lib.push(ListEntry {
                                title: artist.name.clone(),
                                subtitle: "Исполнитель".into(),
                                meta: "›".into(),
                                is_ai: false,
                                cover_url: artist.cover_url(200),
                                is_liked: false,
                                can_like: false,
                                source_badge: None,
                                alt_switch_action: None,
                                yt_versions_track: None,
                                action: EntryAction::Artist(artist.id.clone()),
                            });
                        }
                    } else {
                        for alb in &st.liked_albums {
                            let artists = alb.artist_names();
                            let subtitle = match (artists.is_empty(), alb.release_date_short()) {
                                (false, Some(d)) => format!("{artists} · {d}"),
                                (false, None) => artists,
                                (true, Some(d)) => d,
                                (true, None) => String::new(),
                            };
                            lib.push(ListEntry {
                                title: alb.display_title(),
                                subtitle,
                                meta: alb.kind_label().to_owned(),
                                is_ai: false,
                                cover_url: alb.cover_url(200),
                                is_liked: false,
                                can_like: false,
                                source_badge: None,
                                alt_switch_action: None,
                                yt_versions_track: None,
                                action: EntryAction::Album(alb.id.clone()),
                            });
                        }
                    }
                }
                LibrarySubTab::Offline => {
                    let all_tracks = Arc::new(
                        st.offline_tracks
                            .iter()
                            .map(|(t, _)| t.clone())
                            .collect::<Vec<_>>(),
                    );
                    for (i, (t, sz)) in st.offline_tracks.iter().enumerate() {
                        let mb = *sz as f64 / (1024.0 * 1024.0);
                        lib.push(ListEntry {
                            title: t.display_title(),
                            subtitle: crate::uncensor_ui::track_list_subtitle(st, t),
                            meta: format!("{mb:.1} МБ"),
                            is_ai: false,
                            cover_url: t.cover_url(200),
                            is_liked: st.liked_ids.contains(&t.id),
                            can_like: true,
                            source_badge: track_source_badge(st, t),
                            alt_switch_action: None,
                            yt_versions_track: None,
                            action: EntryAction::PlayTrackInList {
                                tracks: Arc::clone(&all_tracks),
                                index: i,
                            },
                        });
                    }
                }
                LibrarySubTab::History => {
                    let all_tracks = Arc::new(st.history_tracks.clone());
                    for (i, t) in st.history_tracks.iter().enumerate() {
                        lib.push(ListEntry {
                            title: t.display_title(),
                            subtitle: crate::uncensor_ui::track_list_subtitle(st, t),
                            meta: fmt_time(t.duration_secs()),
                            is_ai: false,
                            cover_url: t.cover_url(200),
                            is_liked: st.liked_ids.contains(&t.id),
                            can_like: true,
                            source_badge: track_source_badge(st, t),
                            alt_switch_action: None,
                            yt_versions_track: None,
                            action: EntryAction::PlayTrackInList {
                                tracks: Arc::clone(&all_tracks),
                                index: i,
                            },
                        });
                    }
                }
            }
        }

        // 4. Queue list
        let mut queue = Vec::with_capacity(st.queue.len());
        for (i, t) in st.queue.iter().enumerate() {
            let is_ai = st.ai_injected_ids.contains(&t.id);
            queue.push(ListEntry {
                title: t.display_title(),
                subtitle: crate::uncensor_ui::track_list_subtitle(st, t),
                meta: fmt_time(t.duration_secs()),
                is_ai,
                cover_url: t.cover_url(200),
                is_liked: st.liked_ids.contains(&t.id),
                can_like: true,
                source_badge: track_source_badge(st, t),
                alt_switch_action: None,
                yt_versions_track: None,
                action: EntryAction::JumpQueue {
                    index: i,
                    revision: st.queue_revision,
                },
            });
        }

        let mut snap = render_snapshot().write();
        snap.new_release_cards = Arc::new(new_releases);
        snap.new_releases_total = new_releases_total;
        snap.chart_track_cards = Arc::new(chart_track_cards);
        snap.chart_tracks_title = chart_tracks_title;
        snap.artist_release_cards = Arc::new(artist_releases);
        snap.editorial_cards = Arc::new(editorial);
        snap.playlist_cards = Arc::new(pls);
        snap.search_entries = Arc::new(search);
        snap.search_has_response = self.search_resp.is_some() || unified_active.is_some();
        snap.current_playback_origin = st.current_playback_origin;
        snap.provider_mode = mode;
        snap.yt_status_text = self.yt_status_text.clone();
        snap.library_entries = Arc::new(lib);
        snap.library_numbered = self.opened_playlist.is_some();
        snap.library_hide_like = self.opened_playlist.is_none()
            && self.opened_artist.is_none()
            && self.folder.is_none()
            && self.lib_sub == LibrarySubTab::Likes;
        snap.queue_entries = Arc::new(queue);
        snap.queue_index = st.queue_index;
        snap.queue_show_played = self.queue_show_played;
        snap.queue_has_current = Self::current_in_queue(st);
        snap.current_track_id = st.current_track.as_ref().map(|t| t.id.clone());
        snap.current_track = st.current_track.clone();
    }
}

/// Extract ordered, deduplicated `(id, name)` artist navigation targets from a track.
/// Includes artists with either a non-empty `id` or a non-empty `name`; falls back to
/// `track.artist_names()` only when it is a real name (not the unknown-artist placeholder).
pub fn track_artist_targets(track: &Track) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for artist in &track.artists {
        let id = artist.id.trim().to_owned();
        let name = artist.name.trim().to_owned();
        if id.is_empty() && name.is_empty() {
            continue;
        }
        let dup = out.iter().any(|(existing_id, existing_name)| {
            (!id.is_empty() && existing_id == &id)
                || (id.is_empty()
                    && existing_id.is_empty()
                    && existing_name.eq_ignore_ascii_case(&name))
        });
        if !dup {
            let label = if name.is_empty() { id.clone() } else { name };
            out.push((id, label));
        }
    }
    if out.is_empty() {
        let fallback = track.artist_names();
        let trimmed = fallback.trim();
        if !trimmed.is_empty() && trimmed != "Неизвестный исполнитель" {
            out.push((String::new(), trimmed.to_owned()));
        }
    }
    out
}

/// Extract the first non-empty album ID attached to `track`, if any.
pub fn track_album_id(track: &Track) -> Option<String> {
    track.albums.iter().find_map(|album| {
        let id = album.id.trim();
        (!id.is_empty()).then(|| id.to_owned())
    })
}

#[cfg(test)]
pub(crate) fn snapshot_test_guard() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .unwrap_or_else(|err| err.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plural_ru_handles_all_russian_declension_buckets() {
        let cases = [
            (0, "0 треков"),
            (1, "1 трек"),
            (2, "2 трека"),
            (3, "3 трека"),
            (4, "4 трека"),
            (5, "5 треков"),
            (10, "10 треков"),
            (11, "11 треков"),
            (12, "12 треков"),
            (13, "13 треков"),
            (14, "14 треков"),
            (20, "20 треков"),
            (21, "21 трек"),
            (22, "22 трека"),
            (25, "25 треков"),
            (101, "101 трек"),
            (111, "111 треков"),
            (114, "114 треков"),
            (821, "821 трек"),
            (1004, "1004 трека"),
        ];
        for (n, expected) in cases {
            assert_eq!(plural_ru(n, "трек", "трека", "треков"), expected);
        }
        assert_eq!(plural_ru(2, "устройство", "устройства", "устройств"), "2 устройства");
        assert_eq!(plural_ru(5, "плейлист", "плейлиста", "плейлистов"), "5 плейлистов");
    }

    #[test]
    fn visible_queue_range_handles_played_and_upcoming() {
        assert_eq!(MobileState::visible_queue_range(5, 2, true, false), 3..5);
        assert_eq!(MobileState::visible_queue_range(5, 2, true, true), 0..2);
        assert_eq!(MobileState::visible_queue_range(1, 0, true, false), 1..1);
        assert_eq!(MobileState::visible_queue_range(0, 99, true, false), 0..0);
        assert_eq!(MobileState::visible_queue_range(4, 99, true, false), 0..4);
        assert_eq!(MobileState::visible_queue_range(4, 1, false, false), 0..4);
        assert_eq!(MobileState::visible_queue_range(4, 1, false, true), 0..0);
    }

    #[test]
    fn mobile_state_palette_and_list_projection_use_plural_ru() {
        let _guard = snapshot_test_guard();
        let mut state = MobileState::new();
        assert!(state.apply_palette("crimson", "midnight"));
        assert!(!state.apply_palette("crimson", "midnight"));

        let mut ui = PlayerUiState::default();
        ui.playlists.push(Playlist {
            kind: 1,
            title: "Избранное".into(),
            track_count: 821,
            ..Default::default()
        });
        state.rebuild_lists(&ui);
        let snap = render_snapshot().read();
        assert_eq!(snap.playlist_cards.len(), 1);
        assert_eq!(snap.playlist_cards[0].subtitle, "821 трек");
    }

    #[test]
    fn plural_ru_exhaustive_0_to_1000_and_concurrent_snapshot_stress() {
        let _guard = snapshot_test_guard();
        fn ref_plural_ru(n: usize) -> String {
            let mod100 = n % 100;
            let mod10 = n % 10;
            let w = if (11..=14).contains(&mod100) {
                "треков"
            } else if mod10 == 1 {
                "трек"
            } else if (2..=4).contains(&mod10) {
                "трека"
            } else {
                "треков"
            };
            format!("{n} {w}")
        }
        for n in 0..=1000 {
            assert_eq!(plural_ru(n, "трек", "трека", "треков"), ref_plural_ru(n));
        }
        assert_eq!(
            plural_ru(usize::MAX, "трек", "трека", "треков"),
            ref_plural_ru(usize::MAX)
        );

        let barrier = Arc::new(std::sync::Barrier::new(6));
        let mut handles = Vec::new();
        for _ in 0..4 {
            let b = Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                b.wait();
                for i in 0..400 {
                    let (entries, lyrics, cards) = {
                        let snap = render_snapshot().read();
                        (
                            snap.library_entries.clone(),
                            snap.lyrics.clone(),
                            snap.editorial_cards.clone(),
                        )
                    };
                    let _ = (entries.len(), lyrics.is_some(), cards.len());
                    let mut snap = render_snapshot().write();
                    snap.cover_requests
                        .insert(format!("https://example.com/{i}"), std::time::Instant::now());
                    if snap.cover_requests.len() > 64 {
                        snap.cover_requests.clear();
                    }
                }
            }));
        }
        for _ in 0..2 {
            let b = Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                b.wait();
                let state = MobileState::new();
                let ui = PlayerUiState::default();
                for _ in 0..400 {
                    state.rebuild_lists(&ui);
                }
            }));
        }
        for h in handles {
            h.join().expect("concurrency stress thread panicked");
        }
    }

    #[test]
    fn eq_presets_apply_negative_headroom_preamp_matching_desktop() {
        assert_eq!(eq_preset("bass").preamp_db, -2.5);
        assert_eq!(eq_preset("club").preamp_db, -2.0);
        assert_eq!(eq_preset("rock").preamp_db, -2.0);
        assert_eq!(eq_preset("vocal").preamp_db, -1.5);
        assert_eq!(eq_preset("night").preamp_db, 0.0);
        assert_eq!(eq_preset("flat").preamp_db, 0.0);
        assert!(eq_preset("bass").enabled);
        assert!(!eq_preset("flat").enabled);
    }

    #[test]
    fn render_snapshot_cover_paths_evicts_oldest_at_cap_and_prunes_to_active() {
        let mut snap = RenderSnapshot::default();
        for i in 0..(MAX_COVER_PATHS + 10) {
            let evicted = snap.insert_cover_path(
                format!("https://example.com/{i}"),
                PathBuf::from(format!("/tmp/cover_{i}.jpg")),
            );
            if i >= MAX_COVER_PATHS {
                assert_eq!(evicted.len(), 1);
            } else {
                assert!(evicted.is_empty());
            }
        }
        assert_eq!(snap.cover_paths.len(), MAX_COVER_PATHS);
        assert!(!snap.cover_paths.contains_key("https://example.com/0"));
        assert!(snap
            .cover_paths
            .contains_key(&format!("https://example.com/{}", MAX_COVER_PATHS + 9)));

        let mut keep = HashSet::new();
        keep.insert(format!("https://example.com/{}", MAX_COVER_PATHS + 9));
        let pruned = snap.prune_cover_paths(&keep);
        assert_eq!(pruned.len(), MAX_COVER_PATHS - 1);
        assert_eq!(snap.cover_paths.len(), 1);
    }

    #[test]
    fn landing_new_releases_artist_discography_and_saved_albums_project_cleanly() {
        let _guard = snapshot_test_guard();
        use noctune_api::{Artist, LandingBlock, LandingEntity, Pager};

        let mut state = MobileState::new();
        let album_full = Album {
            id: "45451495".into(),
            title: "коммершл".into(),
            year: Some(2026),
            release_date: Some("2026-12-18T00:00:00+03:00".into()),
            album_type: None,
            artists: vec![Artist {
                id: "6373919".into(),
                name: "плм".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let album_single = Album {
            id: "45450000".into(),
            title: "сингл".into(),
            year: Some(2026),
            release_date: Some("2026-12-17T00:00:00+03:00".into()),
            album_type: Some("single".into()),
            artists: vec![Artist {
                id: "1".into(),
                name: "тест".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        state.landing = Some(LandingResponse {
            blocks: vec![LandingBlock {
                id: "new-releases".into(),
                block_type: "new-releases".into(),
                title: "Новые релизы".into(),
                entities: vec![
                    LandingEntity {
                        id: "45450000".into(),
                        entity_type: "album".into(),
                        data: serde_json::to_value(&album_single).unwrap(),
                    },
                    LandingEntity {
                        id: "45451495".into(),
                        entity_type: "album".into(),
                        data: serde_json::to_value(&album_full).unwrap(),
                    },
                ],
            }],
        });

        let mut ui = PlayerUiState::default();
        ui.liked_albums.push(album_full.clone());
        ui.liked_artists.push(Artist {
            id: "6373919".into(),
            name: "плм".into(),
            ..Default::default()
        });

        // 1. Landing new-releases: all releases appear in new_release_cards, NOT dropped as non-playlists.
        state.rebuild_lists(&ui);
        {
            let snap = render_snapshot().read();
            assert_eq!(snap.new_releases_total, 2);
            assert_eq!(snap.new_release_cards.len(), 2);
            assert_eq!(snap.new_release_cards[1].title, "коммершл");
            assert!(matches!(
                snap.new_release_cards[1].action,
                EntryAction::Album(ref id) if id == "45451495"
            ));
        }

        // 2. Albums-only filter keeps full albums (type=null) and hides singles.
        state.new_releases_albums_only = true;
        state.rebuild_lists(&ui);
        {
            let snap = render_snapshot().read();
            assert_eq!(snap.new_releases_total, 2);
            assert_eq!(snap.new_release_cards.len(), 1);
            assert_eq!(snap.new_release_cards[0].title, "коммершл");
        }

        // 3. LibrarySubTab::Albums exposes saved albums and saved artists toggle.
        state.lib_sub = LibrarySubTab::Albums;
        state.lib_albums_show_artists = false;
        state.rebuild_lists(&ui);
        {
            let snap = render_snapshot().read();
            assert_eq!(snap.library_entries.len(), 1);
            assert_eq!(snap.library_entries[0].title, "коммершл");
        }
        state.lib_albums_show_artists = true;
        state.rebuild_lists(&ui);
        {
            let snap = render_snapshot().read();
            assert_eq!(snap.library_entries.len(), 1);
            assert_eq!(snap.library_entries[0].title, "плм");
        }
        // Fallback: if liked_artists becomes empty while lib_albums_show_artists is true, show saved albums instead of trapping user.
        ui.liked_artists.clear();
        state.rebuild_lists(&ui);
        {
            let snap = render_snapshot().read();
            assert_eq!(snap.library_entries.len(), 1);
            assert_eq!(snap.library_entries[0].title, "коммершл");
            assert!(snap.library_entries[0].subtitle.contains("18 дек 2026"));
        }

        // 3b. Search Albums tab shows release date and LoadMoreSearch row, and hides it when exhausted.
        state.search_query = "плм".into();
        state.search_filter = 2;
        state.search_resp = Some(SearchResponse {
            albums: Some(noctune_api::SearchBucket {
                total: 25,
                per_page: 10,
                results: vec![album_full.clone()],
            }),
            ..Default::default()
        });
        state.rebuild_lists(&ui);
        {
            let snap = render_snapshot().read();
            assert_eq!(snap.search_entries.len(), 2);
            assert!(snap.search_entries[0].subtitle.contains("18 дек 2026"));
            assert!(matches!(
                snap.search_entries[1].action,
                EntryAction::LoadMoreSearch {
                    ref kind,
                    filter_idx: 2,
                    next_page: 1,
                    ..
                } if kind == "album"
            ));
        }
        state.search_exhausted[2] = true;
        state.rebuild_lists(&ui);
        {
            let snap = render_snapshot().read();
            assert_eq!(snap.search_entries.len(), 1);
        }

        // 4. Opened artist projects releases carousel + popular tracks, and full discography + pager in all-releases mode.
        state.opened_artist = Some(ArtistBriefInfo {
            artist: Artist {
                id: "6373919".into(),
                name: "плм".into(),
                ..Default::default()
            },
            albums: vec![album_full.clone(), album_single.clone()],
            popular_tracks: vec![Track {
                id: "t1".into(),
                title: "хит".into(),
                ..Default::default()
            }],
            albums_pager: Some(Pager {
                page: 0,
                per_page: 2,
                total: 5,
            }),
            ..Default::default()
        });
        state.artist_show_all_releases = false;
        state.rebuild_lists(&ui);
        {
            let snap = render_snapshot().read();
            assert_eq!(snap.artist_release_cards.len(), 2);
            assert_eq!(snap.artist_release_cards[0].title, "коммершл");
            assert_eq!(snap.library_entries.len(), 1);
            assert_eq!(snap.library_entries[0].title, "хит");
        }
        state.artist_show_all_releases = true;
        state.rebuild_lists(&ui);
        {
            let snap = render_snapshot().read();
            assert_eq!(snap.library_entries.len(), 3); // 2 releases + LoadMore row
            assert_eq!(snap.library_entries[0].title, "коммершл");
            assert!(matches!(
                snap.library_entries[2].action,
                EntryAction::LoadMoreArtistAlbums { next_page: 1, .. }
            ));
        }
    }

    #[test]
    fn sync_render_flags_keeps_wave_hidden_during_route_transition() {
        let _guard = snapshot_test_guard();
        let state = MobileState::new();
        let ui = PlayerUiState::default();
        let date = chrono::NaiveDate::from_ymd_opt(2026, 12, 20).unwrap();

        render_snapshot().write().route_transitioning = true;
        state.sync_render_flags(&ui, date);
        assert!(
            !render_snapshot().read().wave_visible,
            "wave_visible must remain false while route_transitioning is true"
        );

        render_snapshot().write().route_transitioning = false;
        state.sync_render_flags(&ui, date);
        assert!(
            render_snapshot().read().wave_visible,
            "wave_visible should turn back on once route_transitioning clears on Home"
        );
    }

    #[test]
    fn cover_decode_failure_invalidates_path_and_caps_retries_with_backoff() {
        let mut snap = RenderSnapshot::default();
        let url = "https://example.com/corrupt.jpg";
        let path = PathBuf::from("/tmp/corrupt_cover.jpg");
        snap.insert_cover_path(url.to_owned(), path.clone());
        snap.record_recent_cover_path(path.clone());
        snap.current_cover_path = Some(path.clone());

        let removed = snap.invalidate_cover_path(&path);
        assert_eq!(removed, vec![url.to_owned()]);
        assert!(!snap.cover_paths.contains_key(url));
        assert!(!snap.recent_cover_paths.contains(&path));
        assert!(snap.current_cover_path.is_none());

        let t0 = std::time::Instant::now();
        // Failure #1 -> immediate single retry (retries_issued = 1)
        assert!(snap.record_cover_decode_failure(url, t0));
        assert!(!snap.allow_cover_request(url, t0));
        assert!(!snap.allow_cover_request(url, t0 + std::time::Duration::from_secs(10)));

        // Failure #2 -> backs off 30s without immediate retry
        assert!(!snap.record_cover_decode_failure(url, t0 + std::time::Duration::from_secs(2)));
        assert!(!snap.allow_cover_request(url, t0 + std::time::Duration::from_secs(20)));
        // After 30s backoff, retry #2 is allowed once
        assert!(snap.allow_cover_request(url, t0 + std::time::Duration::from_secs(35)));
        // Session cap MAX_COVER_DECODE_RETRIES (2) reached: never re-requests again
        assert!(!snap.allow_cover_request(url, t0 + std::time::Duration::from_secs(120)));
        assert!(!snap.record_cover_decode_failure(url, t0 + std::time::Duration::from_secs(121)));
        assert!(!snap.allow_cover_request(url, t0 + std::time::Duration::from_secs(7200)));
    }

    #[test]
    fn mobile_connect_state_tracks_countdown_fingerprint_and_render_volume() {
        let _guard = snapshot_test_guard();
        let mut state = MobileState::new();
        state.connect.spake2_expires_at_ms = Some(100_000);
        assert_eq!(state.connect.spake2_remaining_secs(90_000), Some(10));
        assert_eq!(state.connect.spake2_remaining_secs(100_000), Some(0));
        assert_eq!(
            MobileConnectState::format_device_fingerprint(
                "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
            ),
            "012345…cdef"
        );

        let ui = PlayerUiState {
            volume: 0.65,
            muted: false,
            ..Default::default()
        };
        let date = chrono::NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
        state.connect.is_remote = false;
        state.sync_render_flags(&ui, date);
        {
            let snap = render_snapshot().read();
            assert!((snap.connect_volume - 0.65).abs() < 1e-6);
            assert!(!snap.connect_muted);
            assert!(!snap.connect_is_remote);
        }

        state.connect.is_remote = true;
        state.connect.active_volume = 0.35;
        state.connect.active_muted = true;
        state.sync_render_flags(&ui, date);
        {
            let snap = render_snapshot().read();
            assert!((snap.connect_volume - 0.35).abs() < 1e-6);
            assert!(snap.connect_muted);
            assert!(snap.connect_is_remote);
        }

        let core_snap = noctune_core::types::ConnectUiSnapshot {
            enabled: true,
            connected: true,
            relay_mode: ConnectRelayMode::Official,
            coordinator_url: "https://connect.noctune.app".into(),
            private_relay_url: String::new(),
            status_text: "В сети · 2 устройства".into(),
            room_id: Some("room-123".into()),
            self_device_id: "self-id".into(),
            self_device_name: "Pixel".into(),
            target: noctune_core::types::PlaybackTarget::Remote {
                device_id: "desk-id".into(),
                device_name: "MacBook Pro".into(),
            },
            active_device_id: Some("desk-id".into()),
            active_device_name: Some("MacBook Pro".into()),
            active_device_volume: 0.42,
            active_device_muted: true,
            devices: vec![
                noctune_core::types::ConnectDeviceUi {
                    device_id: "desk-id".into(),
                    device_name: "MacBook Pro".into(),
                    device_kind: noctune_core::types::DeviceKind::Desktop,
                    is_active: true,
                    is_self: false,
                    is_sleeping: false,
                    volume: 0.42,
                    muted: true,
                    online: true,
                    yt_gateway: None,
                },
                noctune_core::types::ConnectDeviceUi {
                    device_id: "spk-id".into(),
                    device_name: "Колонка в гостиной".into(),
                    device_kind: noctune_core::types::DeviceKind::Speaker,
                    is_active: false,
                    is_self: false,
                    is_sleeping: false,
                    volume: 0.70,
                    muted: false,
                    online: true,
                    yt_gateway: None,
                },
            ],
            trusted_devices: vec![
                noctune_core::types::TrustedDeviceUi {
                    device_id: "desk-id".into(),
                    device_name: "MacBook Pro".into(),
                    device_kind: noctune_core::types::DeviceKind::Desktop,
                    key_fingerprint: "abcdef…1234".into(),
                    issued_at_ms: 1_700_000_000_000,
                    is_self: false,
                },
                noctune_core::types::TrustedDeviceUi {
                    device_id: "spk-id".into(),
                    device_name: "Колонка в гостиной".into(),
                    device_kind: noctune_core::types::DeviceKind::Speaker,
                    key_fingerprint: "112233…4455".into(),
                    issued_at_ms: 1_700_000_000_001,
                    is_self: false,
                },
            ],
            pairing_qr_uri: Some("noctune-connect://join?v=2".into()),
            spake2_code: Some("ABCD-EFGH".into()),
            spake2_expires_at_ms: Some(123_456),
            last_error: None,
        };
        state.connect.busy = true;
        state.connect.apply_core_snapshot(core_snap);
        assert!(state.connect.connected);
        assert!(state.connect.is_remote);
        assert_eq!(state.connect.active_device_name, "MacBook Pro");
        assert!((state.connect.active_volume - 0.42).abs() < 1e-6);
        assert!(state.connect.active_muted);
        assert_eq!(state.connect.devices.len(), 2);
        assert_eq!(state.connect.devices[0].device_kind, DeviceKind::Desktop);
        assert_eq!(state.connect.devices[1].device_kind, DeviceKind::Speaker);
        assert_eq!(state.connect.devices[1].device_kind_label, "Колонка");
        assert_eq!(state.connect.trusted_devices.len(), 2);
        assert_eq!(state.connect.trusted_devices[1].device_kind, DeviceKind::Speaker);
        assert_eq!(state.connect.trusted_devices[1].device_kind_label, "Колонка");
        assert_eq!(state.connect.spake2_code.as_deref(), Some("ABCD-EFGH"));
        assert!(!state.connect.busy);
    }

    #[test]
    fn unified_search_populates_yt_source_badges_and_switch_action() {
        let _guard = snapshot_test_guard();
        let st = PlayerUiState::default();
        let mut ym = Track::default();
        ym.id = "100".into();
        ym.title = "Test Track".into();
        let mut yt = Track::default();
        yt.id = "yt:abc123".into();
        yt.title = "Test Track".into();

        let mut mobile = MobileState::new();
        mobile.search_query = "test".into();
        mobile.unified_search = Some(UnifiedSearchResponse {
            query: "test".into(),
            tracks: vec![noctune_core::UnifiedTrackGroup {
                canonical_key: "artist::test track".into(),
                ym_track: Some(ym),
                yt_track: Some(yt),
                default_source: TrackSource::Yandex,
                selected_source: TrackSource::Yandex,
                badge: "YM",
            }],
            albums: Vec::new(),
            artists: Vec::new(),
            playlists: Vec::new(),
        });
        mobile.rebuild_lists(&st);
        let snap = render_snapshot().read();
        assert_eq!(snap.search_entries.len(), 1);
        let row = &snap.search_entries[0];
        assert_eq!(row.source_badge.as_deref(), Some("YM ⇄ YT"));
        assert!(matches!(
            row.alt_switch_action,
            Some(UiAction::YtSearchSwitchSource { ref canonical_key }) if canonical_key == "artist::test track"
        ));
        assert!(matches!(
            row.action,
            EntryAction::PlayTrackInList { ref tracks, index }
                if tracks.get(index).is_some()
        ));
    }

    #[test]
    fn unified_search_preserves_merged_yt_and_ym_across_all_tabs() {
        let _guard = snapshot_test_guard();
        let st = PlayerUiState::default();

        let ym_artist = noctune_api::Artist {
            id: "10".into(),
            name: "Кино".into(),
            ..Default::default()
        };
        let yt_artist = noctune_api::Artist {
            id: "yt:UC123".into(),
            name: "Kino Live".into(),
            ..Default::default()
        };
        let ym_album = Album {
            id: "20".into(),
            title: "Группа крови".into(),
            ..Default::default()
        };
        let yt_album = Album {
            id: "yt:MPREb_1".into(),
            title: "Gruppa Krovi (Remaster)".into(),
            ..Default::default()
        };
        let ym_pl = Playlist {
            uid: 99,
            kind: 3,
            title: "Мой YM плейлист".into(),
            track_count: 10,
            ..Default::default()
        };
        let yt_pl = Playlist {
            uid: 0,
            kind: 42,
            title: "YT Mix".into(),
            description: Some("https://music.youtube.com/playlist?list=PL42".into()),
            track_count: 5,
            ..Default::default()
        };

        let mut mobile = MobileState::new();
        mobile.search_query = "кино".into();
        mobile.search_resp = Some(SearchResponse {
            text: "кино".into(),
            artists: Some(noctune_api::SearchBucket {
                total: 1,
                per_page: 20,
                results: vec![ym_artist.clone()],
            }),
            albums: Some(noctune_api::SearchBucket {
                total: 1,
                per_page: 20,
                results: vec![ym_album.clone()],
            }),
            playlists: Some(noctune_api::SearchBucket {
                total: 1,
                per_page: 20,
                results: vec![ym_pl.clone()],
            }),
            ..Default::default()
        });
        mobile.unified_search = Some(UnifiedSearchResponse {
            query: "кино".into(),
            tracks: vec![noctune_core::UnifiedTrackGroup {
                canonical_key: "kino::gruppa".into(),
                ym_track: Some(Track {
                    id: "1".into(),
                    title: "Группа крови".into(),
                    ..Default::default()
                }),
                yt_track: None,
                default_source: TrackSource::Yandex,
                selected_source: TrackSource::Yandex,
                badge: "YM",
            }],
            artists: vec![ym_artist, yt_artist],
            albums: vec![ym_album, yt_album],
            playlists: vec![ym_pl, yt_pl],
        });

        for filter in 0..=3 {
            mobile.search_filter = filter;
            mobile.rebuild_lists(&st);
            let snap = render_snapshot().read();
            match filter {
                0 => assert_eq!(snap.search_entries.len(), 1),
                1 => {
                    assert_eq!(snap.search_entries.len(), 2);
                    assert_eq!(snap.search_entries[0].subtitle, "Исполнитель");
                    assert_eq!(snap.search_entries[0].source_badge, None);
                    assert_eq!(snap.search_entries[1].subtitle, "Исполнитель · YouTube");
                    assert_eq!(snap.search_entries[1].source_badge.as_deref(), Some("YT"));
                }
                2 => {
                    assert_eq!(snap.search_entries.len(), 2);
                    assert_eq!(snap.search_entries[0].source_badge, None);
                    assert_eq!(snap.search_entries[1].source_badge.as_deref(), Some("YT"));
                }
                3 => {
                    assert_eq!(snap.search_entries.len(), 2);
                    assert_eq!(snap.search_entries[0].source_badge, None);
                    assert_eq!(snap.search_entries[1].source_badge.as_deref(), Some("YT"));
                }
                _ => unreachable!(),
            }
        }
    }

    #[test]
    fn format_device_fingerprint_handles_multibyte_utf8() {
        assert_eq!(MobileConnectState::format_device_fingerprint("short"), "short");
        assert_eq!(
            MobileConnectState::format_device_fingerprint("0123456789ab"),
            "0123456789ab"
        );
        // 10 Cyrillic chars = 20 UTF-8 bytes (char count <= 12 -> keep intact).
        assert_eq!(
            MobileConnectState::format_device_fingerprint("абвгдежзий"),
            "абвгдежзий"
        );
        // 14 Cyrillic chars = 28 UTF-8 bytes -> first 6 chars + "…" + last 4 chars.
        assert_eq!(
            MobileConnectState::format_device_fingerprint("абвгдежзийклмн"),
            "абвгде…клмн"
        );
        assert_eq!(
            MobileConnectState::format_device_fingerprint("🎵🎶🎸🎹🎺🎻🥁🎷🎙🎧🎤📻📺"),
            "🎵🎶🎸🎹🎺🎻…🎧🎤📻📺"
        );
    }

    #[test]
    fn mobile_connect_apply_core_snapshot_clears_busy_on_terminal_states() {
        let make_snap = |enabled: bool, connected: bool, room_id: Option<&str>| {
            noctune_core::types::ConnectUiSnapshot {
                enabled,
                connected,
                relay_mode: ConnectRelayMode::Official,
                coordinator_url: "https://connect.noctune.app".into(),
                private_relay_url: String::new(),
                status_text: String::new(),
                room_id: room_id.map(str::to_owned),
                self_device_id: "self".into(),
                self_device_name: "Phone".into(),
                target: noctune_core::types::PlaybackTarget::Local,
                active_device_id: None,
                active_device_name: None,
                active_device_volume: 1.0,
                active_device_muted: false,
                devices: Vec::new(),
                trusted_devices: Vec::new(),
                pairing_qr_uri: None,
                spake2_code: None,
                spake2_expires_at_ms: None,
                last_error: None,
            }
        };

        let mut connect = MobileConnectState::default();
        connect.busy = true;
        connect.apply_core_snapshot(make_snap(true, true, None));
        assert!(!connect.busy);

        connect.busy = true;
        connect.apply_core_snapshot(make_snap(true, false, Some("room-1")));
        assert!(!connect.busy);

        connect.busy = true;
        connect.apply_core_snapshot(make_snap(false, false, None));
        assert!(!connect.busy);

        // Still pending while enabled, disconnected, no room, no code, no error.
        connect.busy = true;
        connect.apply_core_snapshot(make_snap(true, false, None));
        assert!(connect.busy);
    }

    #[test]
    fn pending_detail_load_rejects_wildcards_and_failure_checks_origin_route() {
        assert!(!PendingDetailLoad::Artist(String::new())
            .matches(&PendingDetailLoad::Artist("123".into())));
        assert!(!PendingDetailLoad::Artist(String::new())
            .matches(&PendingDetailLoad::Artist(String::new())));
        assert!(PendingDetailLoad::Artist("123".into())
            .matches(&PendingDetailLoad::Artist("123".into())));
        assert!(!PendingDetailLoad::Album(String::new())
            .matches(&PendingDetailLoad::Album("456".into())));
        assert!(!PendingDetailLoad::Playlist {
            owner_uid: 0,
            kind: 3,
        }
        .matches(&PendingDetailLoad::Playlist {
            owner_uid: 99,
            kind: 3,
        }));
        assert!(PendingDetailLoad::Playlist {
            owner_uid: 0,
            kind: 42,
        }
        .matches(&PendingDetailLoad::Playlist {
            owner_uid: 0,
            kind: 42,
        }));

        let mut state = MobileState::new();
        state.route = NavRoute::Search;
        state.begin_detail_request(PendingDetailLoad::Artist("art-1".into()));
        state.route = NavRoute::Home;
        assert!(!state.take_matching_detail_failure(&PendingDetailLoad::Artist("art-1".into())));
        state.route = NavRoute::Search;
        assert!(state.take_matching_detail_failure(&PendingDetailLoad::Artist("art-1".into())));
    }

    #[test]
    fn cover_retry_and_request_caps_preserve_active_retries_and_allow_new_urls() {
        let mut snap = RenderSnapshot::default();
        let t0 = std::time::Instant::now();
        // Seed 1 active retry at t0 + 100s and 511 older exhausted entries at t0..t0+511ms.
        for i in 0..511 {
            let url = format!("https://example.com/old/{i}.jpg");
            snap.cover_decode_retries.insert(
                url,
                CoverRetryState {
                    failures: 2,
                    retries_issued: MAX_COVER_DECODE_RETRIES,
                    retry_after: t0
                        + std::time::Duration::from_millis(i)
                        + std::time::Duration::from_secs(24 * 60 * 60),
                },
            );
        }
        let active_url = "https://example.com/active.jpg";
        snap.record_cover_decode_failure(active_url, t0 + std::time::Duration::from_secs(100));
        assert_eq!(snap.cover_decode_retries.len(), 512);

        let new_url = "https://example.com/new.jpg";
        assert!(snap.record_cover_decode_failure(new_url, t0 + std::time::Duration::from_secs(101)));
        assert_eq!(snap.cover_decode_retries.len(), 512);
        assert!(snap.cover_decode_retries.contains_key(active_url));
        assert!(!snap.cover_decode_retries.contains_key("https://example.com/old/0.jpg"));

        let mut req_snap = RenderSnapshot::default();
        for i in 0..512 {
            assert!(req_snap.allow_cover_request(
                &format!("https://example.com/req/{i}.jpg"),
                t0 + std::time::Duration::from_millis(i),
            ));
        }
        assert!(req_snap.allow_cover_request(
            "https://example.com/req/overflow.jpg",
            t0 + std::time::Duration::from_secs(1),
        ));
        assert_eq!(req_snap.cover_requests.len(), 512);
        assert!(!req_snap.cover_requests.contains_key("https://example.com/req/0.jpg"));
    }

    #[test]
    fn unified_search_pagination_preserves_unified_results_and_counts_rendered_rows() {
        let _guard = snapshot_test_guard();
        let st = PlayerUiState::default();
        let ym1 = Track {
            id: "ym1".into(),
            title: "Track 1".into(),
            ..Default::default()
        };
        let ym2 = Track {
            id: "ym2".into(),
            title: "Track 2".into(),
            ..Default::default()
        };
        let yt1 = Track {
            id: "yt:v1".into(),
            title: "YT Only".into(),
            ..Default::default()
        };

        let mut mobile = MobileState::new();
        mobile.search_query = "song".into();
        mobile.unified_search = Some(UnifiedSearchResponse {
            query: "song".into(),
            tracks: vec![
                noctune_core::UnifiedTrackGroup {
                    canonical_key: "a::track 1".into(),
                    ym_track: Some(ym1.clone()),
                    yt_track: None,
                    default_source: TrackSource::Yandex,
                    selected_source: TrackSource::Yandex,
                    badge: "YM",
                },
                noctune_core::UnifiedTrackGroup {
                    canonical_key: "a::yt only".into(),
                    ym_track: None,
                    yt_track: Some(yt1.clone()),
                    default_source: TrackSource::YouTube {
                        video_id: "v1".into(),
                    },
                    selected_source: TrackSource::YouTube {
                        video_id: "v1".into(),
                    },
                    badge: "YT",
                },
            ],
            albums: Vec::new(),
            artists: Vec::new(),
            playlists: Vec::new(),
        });
        mobile.search_resp = Some(SearchResponse {
            text: "song".into(),
            tracks: Some(noctune_api::SearchBucket {
                total: 10,
                per_page: 1,
                results: vec![ym1.clone()],
            }),
            ..Default::default()
        });

        // Page 0: rendered count is 2 (ym1 + yt1), NOT YM bucket len (1).
        mobile.rebuild_lists(&st);
        {
            let snap = render_snapshot().read();
            assert_eq!(snap.search_entries.len(), 3);
            assert_eq!(snap.search_entries[2].subtitle, "Показано 2 из 10");
        }

        // Page 1: unified results stay visible and ym2 is appended without duplicating ym1.
        mobile.search_pages[0] = 1;
        if let Some(ref mut resp) = mobile.search_resp
            && let Some(ref mut bucket) = resp.tracks
        {
            bucket.results.push(ym2);
        }
        mobile.rebuild_lists(&st);
        {
            let snap = render_snapshot().read();
            assert_eq!(snap.search_entries.len(), 4);
            assert_eq!(snap.search_entries[0].title, "Track 1");
            assert_eq!(snap.search_entries[1].title, "YT Only");
            assert_eq!(snap.search_entries[1].source_badge.as_deref(), Some("YT"));
            assert_eq!(snap.search_entries[2].title, "Track 2");
            assert_eq!(snap.search_entries[3].subtitle, "Показано 3 из 10");
        }
    }
}
