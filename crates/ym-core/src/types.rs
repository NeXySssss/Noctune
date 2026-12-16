use crate::updater;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use ym_api::{
    AccountStatus, Album, AlbumWithTracks, Artist, ArtistBriefInfo, LandingResponse, Playlist,
    SearchResponse, Track, TrackLyrics, WaveSettingsResponse, YnisonSnapshot,
};
use ym_audio::{DjSetMode, DjTransitionStyle, TrackDjAnalysis};
use ym_cache::{AppSettings, RepeatMode};

#[derive(Debug, Clone)]
pub enum CoreNotification {
    AuthReady(AccountStatus),
    AuthRequired(Option<String>),
    LibraryUpdated,
    LandingLoaded(LandingResponse),
    WaveSettingsLoaded(WaveSettingsResponse),
    SearchLoaded(SearchResponse),
    ArtistLoaded(ArtistBriefInfo),
    AlbumLoaded(AlbumWithTracks),
    PlaylistLoaded(Playlist),
    LyricsLoaded(TrackLyrics),
    LyricsFailed(String),
    CoverReady { url: String, path: PathBuf },
    DownloadProgress { track_id: String, done: bool, error: Option<String> },
    YnisonUpdated(YnisonSnapshot),
    UpdateAvailable(updater::UpdateInfo),
    UpdateUpToDate,
    UpdateProgress(f32),
    UpdateFailed(String),
    Toast(String),
    RaiseWindow,
    ToggleWindow,
    QuitApp,
}

#[derive(Debug, Clone, Default)]
pub struct PlayerUiState {
    pub current_track: Option<Track>,
    /// Only publish pauses for tracks played in the current session.
    pub discord_played_track: Option<String>,
    pub current_cover_path: Option<PathBuf>,
    pub quality_badge: String,
    pub is_playing: bool,
    pub is_buffering: bool,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub volume: f32,
    pub muted: bool,
    pub shuffle: bool,
    pub smart_shuffle: bool,
    pub ai_injected_ids: HashSet<String>,
    pub dj_enabled: bool,
    pub dj_style: DjTransitionStyle,
    pub dj_set_mode: DjSetMode,
    pub dj_transition_secs: f32,
    pub dj_beatmatch: bool,
    pub dj_mixing: bool,
    pub dj_mix_progress: f32,
    pub dj_active_fx: String,
    pub dj_next_track: Option<Track>,
    pub dj_neural_status: String,
    pub dj_sorting: bool,
    pub dj_analyses: HashMap<String, TrackDjAnalysis>,
    pub repeat: RepeatMode,
    pub queue: Vec<Track>,
    pub queue_index: usize,
    pub wave_active: bool,
    pub wave_title: String,
    pub wave_seeds: Vec<String>,
    pub liked_ids: HashSet<String>,
    pub disliked_ids: HashSet<String>,
    pub liked_tracks: Vec<Track>,
    pub liked_albums: Vec<Album>,
    pub liked_artists: Vec<Artist>,
    pub playlists: Vec<Playlist>,
    pub history_tracks: Vec<Track>,
    pub offline_ids: HashSet<String>,
    pub offline_tracks: Vec<(Track, u64)>,
    pub settings: AppSettings,
    pub account: Option<AccountStatus>,
    pub ynison: Option<YnisonSnapshot>,
    pub last_error: Option<String>,
}

