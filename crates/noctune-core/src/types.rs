use crate::ai_playlist::GeneratedAiPlaylist;
use crate::jam::JamSnapshot;
use crate::stats::ListeningStatsReport;
use crate::sync::CloudSyncStatus;
use crate::updater;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use noctune_api::{
    AccountStatus, Album, AlbumWithTracks, Artist, ArtistBriefInfo, LandingResponse, MultivibeRoom,
    Playlist, RotorLastWave, RotorStationItem, RotorTrackParameters, SearchResponse, Track,
    TrackCreditItem, TrackLyrics, WaveSettingsResponse, YnisonSnapshot,
};
use noctune_audio::{DjSetMode, DjTransitionStyle, TrackDjAnalysis};
use noctune_cache::{AppSettings, RepeatMode};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CombineMode {
    Union,
    Intersect,
    Difference,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HolidayTreeArtist {
    pub artist_id: String,
    pub name: String,
    pub cover_url: Option<String>,
    pub plays: u32,
    pub from_history: bool,
}

#[derive(Debug, Clone)]
pub enum CoreNotification {
    AuthReady(AccountStatus),
    AccountUpdated(AccountStatus),
    AccountUpdateFailed(String),
    AuthRequired(Option<String>),
    LibraryUpdated,
    LandingLoaded(LandingResponse),
    LandingLoadFailed(String),
    WaveSettingsLoaded(WaveSettingsResponse),
    RotorCatalogLoaded {
        stations: Vec<RotorStationItem>,
        dashboard: Vec<RotorStationItem>,
        last_wave: Option<RotorLastWave>,
        mood_level: u8,
        energy_level: u8,
    },
    LastWaveUpdated(Option<RotorLastWave>),
    MultivibeRoomsLoaded(Vec<MultivibeRoom>),
    MultivibeRoomCreated(MultivibeRoom),
    AiPlaylistGenerated(GeneratedAiPlaylist),
    AiPlaylistFailed(String),
    AiPlaylistSaved {
        owner_uid: u64,
        kind: u64,
        title: String,
        track_count: usize,
    },
    AiPlaylistSaveFailed(String),
    PlaylistDeleted {
        owner_uid: u64,
        kind: u64,
    },
    DislikedTrack {
        track: Track,
        was_liked: bool,
    },
    UnlikedTrack {
        track: Track,
    },
    StatsTracksResolved(Vec<Track>),
    SearchLoaded(SearchResponse),
    SearchFailed(String),
    ArtistLoaded(ArtistBriefInfo),
    ArtistLoadFailed { artist_id: String, error: String },
    AlbumLoaded(AlbumWithTracks),
    AlbumLoadFailed { album_id: String, error: String },
    PlaylistLoaded(Playlist),
    PlaylistLoadFailed { owner_uid: u64, kind: u64, error: String },
    LyricsLoaded(TrackLyrics),
    LyricsFailed { track_id: String, error: String },
    TrackCreditsLoaded {
        track_id: String,
        credits: Vec<TrackCreditItem>,
    },
    LyricsTranslated {
        track_id: String,
        translations: Vec<String>,
    },
    LyricsTranslationFailed,
    ListeningStatsLoaded(ListeningStatsReport),
    CloudSyncUpdated(CloudSyncStatus),
    HolidayTreeArtistsLoaded(Vec<HolidayTreeArtist>),
    JamUpdated(JamSnapshot),
    CoverReady { url: String, path: PathBuf },
    DownloadProgress { track_id: String, done: bool, error: Option<String> },
    YnisonUpdated(YnisonSnapshot),
    UpdateAvailable(updater::UpdateInfo),
    UpdatePendingBuild(String),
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
    pub wave_session_id: Option<String>,
    pub wave_feedback_count: usize,
    pub wave_incognito: bool,
    pub wave_ai_reduced: bool,
    pub wave_generative_active: bool,
    pub wave_track_params: HashMap<String, RotorTrackParameters>,
    pub multivibe_rooms: Vec<MultivibeRoom>,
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
    pub auth_method: String,
    pub token_expires_at: Option<u64>,
    pub ynison: Option<YnisonSnapshot>,
    pub last_error: Option<String>,
    pub playback_speed: f32,
    pub pitch_semitones: f32,
    pub ab_loop_a: Option<f64>,
    pub ab_loop_b: Option<f64>,
    pub sleep_timer_end_ts: Option<i64>,
    pub sleep_after_current: bool,
    pub jam: JamSnapshot,
    pub track_tags: HashMap<String, Vec<String>>,
    pub track_ratings: HashMap<String, u8>,
    pub current_track_uncensor_badge: Option<String>,
    pub uncensor_manifest_count: usize,
    pub uncensor_manifest_ids: HashSet<String>,
    pub uncensor_manifest_statuses: Vec<(String, usize, Option<String>)>,
    pub unavailable_track_ids: HashSet<String>,
    pub queue_revision: u64,
    pub cloud_sync: CloudSyncStatus,
}

