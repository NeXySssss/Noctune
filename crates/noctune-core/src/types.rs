use crate::ai_playlist::GeneratedAiPlaylist;
pub use crate::connect::{
    ConnectDeviceUi, ConnectUiSnapshot, PlaybackTarget, TrustedDeviceUi,
};
pub use noctune_connect_proto::DeviceKind;
use crate::jam::JamSnapshot;
use crate::stats::ListeningStatsReport;
use crate::sync::CloudSyncStatus;
use crate::updater;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use noctune_api::{
    AccountStatus, Album, AlbumWithTracks, Artist, ArtistBriefInfo, LandingResponse, MultivibeRoom,
    Pager, Playlist, RotorLastWave, RotorStationItem, RotorTrackParameters, SearchResponse, Track,
    TrackCreditItem, TrackLyrics, WaveSettingsResponse, YnisonSnapshot,
};
use noctune_audio::{DjSetMode, DjTransitionStyle, TrackDjAnalysis};
pub use noctune_cache::{ConnectConfig, ConnectRelayMode};
use noctune_cache::{AppSettings, RepeatMode};

pub const PLACEHOLDER_TITLE_PREFIX: &str = "Загрузка трека ";

/// Extension helper providing `Track::placeholder(track_id)` for out-of-window Connect queue items.
pub trait TrackPlaceholderExt {
    fn placeholder(track_id: &str) -> Track;
    fn is_placeholder(&self) -> bool;
}

impl TrackPlaceholderExt for Track {
    fn placeholder(track_id: &str) -> Track {
        Track {
            id: track_id.to_string(),
            title: format!("{PLACEHOLDER_TITLE_PREFIX}{track_id}"),
            available: true,
            ..Default::default()
        }
    }

    fn is_placeholder(&self) -> bool {
        self.duration_ms == 0
            && self.artists.is_empty()
            && self.albums.is_empty()
            && self.title.starts_with(PLACEHOLDER_TITLE_PREFIX)
    }
}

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
    SearchPageLoaded {
        query: String,
        kind: String,
        page: u32,
        response: SearchResponse,
    },
    SearchPageFailed(String),
    ArtistLoaded(ArtistBriefInfo),
    ArtistLoadFailed { artist_id: String, error: String },
    ArtistAlbumsPageLoaded {
        artist_id: String,
        sort_by: String,
        page: u32,
        pager: Pager,
        albums: Vec<Album>,
    },
    ArtistAlbumsPageFailed {
        artist_id: String,
        sort_by: String,
        error: String,
    },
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
    ConnectUpdated(ConnectUiSnapshot),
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
    pub queue_item_ids: Vec<u64>,
    #[doc(hidden)]
    pub next_queue_item_id: u64,
    pub queue_index: usize,
    pub wave_active: bool,
    pub wave_title: String,
    pub wave_seeds: Vec<String>,
    pub wave_session_id: Option<String>,
    pub wave_feedback_count: usize,
    pub wave_incognito: bool,
    pub wave_ai_reduced: bool,
    pub wave_allow_explicit: bool,
    pub wave_child_safe: bool,
    pub wave_mood_level: u8,
    pub wave_energy_level: u8,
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
    pub connect: ConnectUiSnapshot,
}

impl PlayerUiState {
    pub(crate) fn alloc_queue_item_id(&mut self) -> u64 {
        if self.next_queue_item_id == 0 {
            self.next_queue_item_id = 1;
        }
        let id = self.next_queue_item_id;
        self.next_queue_item_id = self.next_queue_item_id.saturating_add(1);
        id
    }

    pub(crate) fn ensure_queue_item_ids_sync(&mut self) {
        if self.queue_item_ids.len() < self.queue.len() {
            let missing = self.queue.len() - self.queue_item_ids.len();
            for _ in 0..missing {
                let id = self.alloc_queue_item_id();
                self.queue_item_ids.push(id);
            }
        } else if self.queue_item_ids.len() > self.queue.len() {
            self.queue_item_ids.truncate(self.queue.len());
        }
    }

    pub(crate) fn active_queue_item_id(&mut self) -> Option<u64> {
        self.ensure_queue_item_ids_sync();
        self.queue_item_ids.get(self.queue_index).copied()
    }

    pub(crate) fn set_queue_with_fresh_ids(&mut self, tracks: Vec<Track>) {
        self.queue = tracks;
        self.queue_item_ids.clear();
        self.queue_item_ids.reserve(self.queue.len());
        for _ in 0..self.queue.len() {
            let id = self.alloc_queue_item_id();
            self.queue_item_ids.push(id);
        }
    }

    pub(crate) fn push_queue_track(&mut self, track: Track) -> u64 {
        self.ensure_queue_item_ids_sync();
        let id = self.alloc_queue_item_id();
        self.queue.push(track);
        self.queue_item_ids.push(id);
        id
    }

    pub(crate) fn insert_queue_track(&mut self, index: usize, track: Track) -> u64 {
        self.ensure_queue_item_ids_sync();
        let idx = index.min(self.queue.len());
        let id = self.alloc_queue_item_id();
        self.queue.insert(idx, track);
        self.queue_item_ids.insert(idx, id);
        id
    }

    pub(crate) fn remove_queue_track(&mut self, index: usize) -> (Track, Option<u64>) {
        self.ensure_queue_item_ids_sync();
        let tr = self.queue.remove(index);
        let qid = (index < self.queue_item_ids.len()).then(|| self.queue_item_ids.remove(index));
        (tr, qid)
    }

    pub(crate) fn move_queue_track(&mut self, from: usize, to: usize) {
        self.ensure_queue_item_ids_sync();
        let tr = self.queue.remove(from);
        let qid = self.queue_item_ids.remove(from);
        self.queue.insert(to, tr);
        self.queue_item_ids.insert(to, qid);
    }

    pub(crate) fn swap_queue_tracks(&mut self, i: usize, j: usize) {
        self.ensure_queue_item_ids_sync();
        self.queue.swap(i, j);
        self.queue_item_ids.swap(i, j);
    }

    pub(crate) fn truncate_queue(&mut self, new_len: usize) {
        self.ensure_queue_item_ids_sync();
        self.queue.truncate(new_len);
        self.queue_item_ids.truncate(new_len);
    }

    pub(crate) fn split_off_queue(&mut self, at: usize) -> Vec<Track> {
        self.ensure_queue_item_ids_sync();
        let _ = self.queue_item_ids.split_off(at);
        self.queue.split_off(at)
    }

    pub(crate) fn drain_filter_queue_tail(
        &mut self,
        start: usize,
        mut keep: impl FnMut(&Track) -> bool,
    ) {
        self.ensure_queue_item_ids_sync();
        if start >= self.queue.len() {
            return;
        }
        let tail_tracks: Vec<Track> = self.queue.drain(start..).collect();
        let tail_ids: Vec<u64> = self.queue_item_ids.drain(start..).collect();
        for (tr, qid) in tail_tracks.into_iter().zip(tail_ids) {
            if keep(&tr) {
                self.queue.push(tr);
                self.queue_item_ids.push(qid);
            }
        }
    }
}

