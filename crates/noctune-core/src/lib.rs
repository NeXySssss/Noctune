mod ai_playlist;
pub mod connect;
pub mod diagnostics;
mod dj;
pub mod jam;
mod library;
pub mod lights;
mod media_sync;
mod modules;
mod neural_worker;
mod playback;
mod queue;
mod settings;
pub mod stats;
pub mod stream_cache;
pub mod sync;
pub mod types;
pub mod uncensor;
pub mod updater;
mod wave;
pub mod ytmusic;

pub use ai_playlist::{
    AiPlaylistRequest, AiPlaylistTrack, BpmBand, EnergyArc, GeneratedAiPlaylist,
};
pub use connect::engine::ConnectEngineOptions;
pub use connect::{
    ConnectDeviceUi, ConnectEngine, ConnectEngineEvent, ConnectLocalState, ConnectTransport,
    ConnectUiSnapshot, PlaybackTarget, RemoteStateView, TrustedDeviceUi, WsRelayTransport,
};
pub use diagnostics::SavedDebugReport;
pub use jam::{JamIncomingEvent, JamRole, JamSnapshot, JamTransport, JamWireMessage};
pub use library::{DeviceLoginPoll, MagicQrLoginPoll};
pub use noctune_cache::{ConnectConfig, ConnectRelayMode, ConnectSecretsBlob, MusicProviderMode};
pub use noctune_connect_proto::{ConnectUncensorPolicy, DeviceKind, PubKey32, YtGatewayInfo};
pub use noctune_ytmusic::{
    BrowserKind, DetectedBrowser, YT_AUTH_QR_PREFIX, YtAccountInfo, YtAlbum, YtArtistDetail,
    YtCookieAuth, YtHomeItem, YtHomeShelf, YtLanPeer, YtLikeStatus, YtLyrics, YtMoodGenreItem,
    YtMoodGenreSection, YtPeerKind, YtPlaylist, YtSearchFilter, YtSearchResults, YtTrack,
    YtTrackCategory, YtTransportStatus, decode_yt_auth_qr_uri, detect_installed_browsers,
    encode_yt_auth_qr_uri, parse_flexible_yt_auth, parse_playlist_id as parse_yt_playlist_id,
};
pub use noctune_api::init_tls_crypto_provider;

pub use stats::{ListeningStatsReport, TopArtistStat, TopTrackStat};
pub use sync::{
    generate_nostr_sync_key, generate_yt_auth_e2e_key, CloudSyncStatus, SyncOutcome,
};
pub use types::{
    CombineMode, CoreNotification, HolidayTreeArtist, PlaybackOrigin, PlayerUiState,
    TrackPlaceholderExt, TrackSource, UnifiedSearchResponse, UnifiedTrackGroup,
};
pub use wave::{mood_energy_grid_to_seeds, mood_energy_label, mood_energy_to_grid};
pub use ytmusic::{
    ResolvedYtPlayback, YtService, deduplicate_unified_tracks, merge_unified_albums,
    merge_unified_artists, yt_album_to_model, yt_album_with_tracks, yt_artist_to_brief_info,
    yt_artist_to_model, yt_playlist_to_hybrid_record, yt_playlist_to_model, yt_track_to_model,
};

use anyhow::{Context, Result};
use parking_lot::RwLock;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::mpsc;
use uuid::Uuid;
use noctune_api::{AudioQuality, NoctuneApiClient, RotorFeedbackPayload, Track};
use noctune_audio::{
    AudioCommand, AudioEngine, AudioEngineOptions, DjConfig, DjSetMode, DjTransitionStyle,
    PlayTrackRequest,
};
use noctune_cache::{AppSettings, CacheStore, CloudSyncConfig, PlaybackSession};
#[cfg(any(target_os = "android", target_os = "ios"))]
use noctune_os_media::mobile_bridge;
use noctune_os_media::{DiscordRpcClient, OsMediaController};

fn saved_queue_path(uid: u64, wave: bool) -> PathBuf {
    let kind = if wave { "wave" } else { "queue" };
    noctune_cache::config_dir().join(format!("{kind}-{uid}.json"))
}

fn resolve_mobile_session_uid(st: &PlayerUiState) -> Option<u64> {
    st.account.as_ref().map(|a| a.account.uid).or_else(|| {
        st.settings
            .effective_provider_mode()
            .is_youtube_only()
            .then_some(0)
    })
}

#[cfg(any(target_os = "android", target_os = "ios"))]
enum SessionWriteCmd {
    Save(u64, PlaybackSession),
    Clear(u64),
}

struct AtomicBoolResetGuard<'a>(&'a std::sync::atomic::AtomicBool);

impl Drop for AtomicBoolResetGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::Release);
    }
}

struct RotorState {
    session_id: String,
    batch_id: Option<String>,
    seeds: Vec<String>,
    pending_feedbacks: Vec<RotorFeedbackPayload>,
    history_feedbacks: Vec<RotorFeedbackPayload>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlaybackClockSnapshot {
    pub track_id: Option<String>,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub is_playing: bool,
    pub is_buffering: bool,
}

type PreloadedBadges = (String, String, Option<String>, PlaybackOrigin);

#[derive(Default)]
pub(crate) struct YtWaveSessionState {
    pub(crate) continuation: Option<String>,
    pub(crate) used_seeds: HashSet<String>,
    pub(crate) seed_query: Option<String>,
}

pub(crate) struct PreparedTransfer {
    pub transfer_id: u64,
    pub track: Track,
    pub req: PlayTrackRequest,
    pub badge: String,
    pub uncensor_badge: Option<String>,
    pub state: Option<RemoteStateView>,
}

pub(crate) struct PendingRemotePlayManifest {
    pub active_track_id: Option<String>,
    pub shuffle: bool,
    pub smart_shuffle: bool,
    pub dj_mix: bool,
}

#[derive(Default)]
pub(crate) struct RemoteManifestSyncState {
    pub expected_rev: u64,
    pub last_requested_rev: u64,
    pub last_requested_at: Option<std::time::Instant>,
}

#[derive(Debug, Clone, Default)]
pub struct PlayerCoreConnectOverride {
    pub config: ConnectConfig,
    pub secrets: ConnectSecretsBlob,
    pub coordinator_pk_override: Option<PubKey32>,
    pub persist_to_disk: bool,
}

/// Controls how a device resolves its effective Uncensor ("Original & Explicit versions")
/// policy when receiving Noctune Connect playback transfers or remote playback commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UncensorInheritanceMode {
    /// Default: inherit controller Uncensor toggle, remote HTTP(S) manifest URLs,
    /// and catalog track overrides in memory (never mutating local `settings.json`).
    #[default]
    Inherit,
    /// Always keep Uncensor enabled locally using this device's own configuration;
    /// ignore remote controller disable or manifest overrides.
    ForceOn,
    /// Always keep Uncensor disabled locally; ignore remote Uncensor policies completely.
    ForceOff,
}

#[derive(Debug, Clone, Default)]
pub struct PlayerCoreOptions {
    pub bus_suffix: Option<String>,
    pub enable_tray: bool,
    pub device_kind: Option<DeviceKind>,
    pub audio_output_device: Option<String>,
    pub headless_audio: bool,
    pub initial_volume: Option<f32>,
    pub max_volume: Option<f32>,
    pub locked_quality: Option<AudioQuality>,
    pub stream_cache_dir: Option<PathBuf>,
    pub stream_cache_max_bytes: Option<u64>,
    pub connect_override: Option<PlayerCoreConnectOverride>,
    pub isolated_dir: Option<PathBuf>,
    pub uncensor_mode: UncensorInheritanceMode,
    pub uncensor_manifest_urls: Vec<String>,
    pub local_audio_dir: Option<PathBuf>,
    pub yt_proxy_override: Option<String>,
    pub yt_lan_gateway_enabled: Option<bool>,
    pub yt_lan_gateway_port: Option<u16>,
    pub provider_mode_override: Option<noctune_cache::MusicProviderMode>,
}

type UncensorManifestFailSlot = Arc<parking_lot::Mutex<Option<(Vec<String>, std::time::Instant)>>>;

#[derive(Default)]
pub(crate) struct RemoteVolCoalesceState {
    last_sent_at: Option<std::time::Instant>,
    pending: Option<f32>,
    flush_scheduled: bool,
}

pub struct PlayerCore {
    pub state: Arc<RwLock<PlayerUiState>>,
    client: Arc<RwLock<Option<NoctuneApiClient>>>,
    audio: Arc<AudioEngine>,
    rt_handle: tokio::runtime::Handle,
    cache: Arc<CacheStore>,
    os_media: Arc<OsMediaController>,
    discord: DiscordRpcClient,
    rotor: Arc<RwLock<Option<RotorState>>>,
    rotor_refill_lock: Arc<tokio::sync::Mutex<()>>,
    notify_tx: mpsc::UnboundedSender<CoreNotification>,
    cover_inflight: Arc<RwLock<HashSet<String>>>,
    play_session_id: Arc<RwLock<String>>,
    preloaded_track_id: Arc<RwLock<Option<String>>>,
    preloaded_track_meta: Arc<RwLock<Option<Track>>>,
    preloaded_track_badges: Arc<RwLock<Option<PreloadedBadges>>>,
    last_finished_counter: Arc<RwLock<u64>>,
    play_generation: Arc<std::sync::atomic::AtomicU64>,
    load_generation: Arc<std::sync::atomic::AtomicU64>,
    current_track_gen: Arc<std::sync::atomic::AtomicU64>,
    last_reported_track_gen: Arc<std::sync::atomic::AtomicU64>,
    ab_loop_last_seek_ms: Arc<std::sync::atomic::AtomicU64>,
    loading_inflight: Arc<std::sync::atomic::AtomicUsize>,
    liked_revision: Arc<RwLock<i64>>,
    cover_map: Arc<RwLock<library::CoverMap>>,
    spectrum_ui_active: std::sync::atomic::AtomicBool,
    dj_inflight: Arc<RwLock<HashSet<String>>>,
    active_track_req: Arc<RwLock<Option<PlayTrackRequest>>>,
    next_track_req: Arc<RwLock<Option<PlayTrackRequest>>>,
    neural_worker: neural_worker::NeuralWorker,
    #[cfg(any(target_os = "android", target_os = "ios"))]
    session_writer: mpsc::UnboundedSender<SessionWriteCmd>,
    settings_writer: mpsc::UnboundedSender<AppSettings>,
    shutdown_tx: tokio::sync::watch::Sender<bool>,
    restore_auth_inflight: Arc<std::sync::atomic::AtomicBool>,
    last_saved_session_pos: Arc<RwLock<(Option<String>, f64)>>,
    http: reqwest::Client,
    stream_http: reqwest::Client,
    stream_cache: Arc<stream_cache::StreamCache>,
    prefetch_gen: Arc<std::sync::atomic::AtomicU64>,
    prefetch_lock: Arc<tokio::sync::Mutex<()>>,
    mid_track_recovery: Arc<RwLock<(Option<String>, u8)>>,
    jam: Arc<jam::JamController>,
    jam_event_tx: mpsc::UnboundedSender<jam::JamIncomingEvent>,
    uncensor_cache: Arc<RwLock<HashMap<String, Option<Track>>>>,
    uncensor_manifest: Arc<RwLock<Option<Arc<uncensor::ReplacementManifest>>>>,
    uncensor_manifest_gen: Arc<std::sync::atomic::AtomicU64>,
    uncensor_mode: UncensorInheritanceMode,
    configured_uncensor_manifests: Vec<String>,
    inherited_uncensor_policy: Arc<RwLock<Option<ConnectUncensorPolicy>>>,
    loaded_uncensor_manifest_urls: Arc<RwLock<Vec<String>>>,
    last_uncensor_manifest_fail: UncensorManifestFailSlot,
    sleep_fade_orig_vol: Arc<RwLock<Option<f32>>>,
    unshuffled_queue: Arc<RwLock<Option<Vec<Track>>>>,
    sync_config: Arc<RwLock<CloudSyncConfig>>,
    sync_inflight: Arc<std::sync::atomic::AtomicBool>,
    sync_dirty: Arc<std::sync::atomic::AtomicBool>,
    tick_wake: Arc<tokio::sync::Notify>,
    last_mpris_fp: Arc<parking_lot::Mutex<Option<media_sync::MprisFingerprint>>>,
    live_lyrics: Arc<RwLock<Option<noctune_api::TrackLyrics>>>,
    live_lyrics_requested: Arc<RwLock<Option<String>>>,
    live_activity_accent: Arc<RwLock<(u32, u32)>>,
    last_live_activity: Arc<parking_lot::Mutex<Option<media_sync::LiveActivitySyncState>>>,
    jam_last_heartbeat_at: Arc<RwLock<Option<std::time::Instant>>>,
    jam_host_was_buffering: Arc<std::sync::atomic::AtomicBool>,
    connect: ConnectEngine,
    app_in_background: std::sync::atomic::AtomicBool,
    isolated_storage: bool,
    is_headless_speaker: bool,
    max_volume: f32,
    locked_quality: Option<AudioQuality>,
    last_user_action_ms: std::sync::atomic::AtomicI64,
    last_remote_transport_cmd_ms: std::sync::atomic::AtomicI64,
    last_remote_vol_cmd_ms: Arc<std::sync::atomic::AtomicI64>,
    remote_vol_coalesce: Arc<parking_lot::Mutex<RemoteVolCoalesceState>>,
    active_playback_context: Arc<RwLock<noctune_connect_proto::PlaybackContext>>,
    prepared_transfer: Arc<RwLock<Option<PreparedTransfer>>>,
    remote_manifest: Arc<RwLock<Option<noctune_connect_proto::QueueManifest>>>,
    remote_manifest_sender: Arc<RwLock<Option<String>>>,
    remote_manifest_sync: Arc<parking_lot::Mutex<RemoteManifestSyncState>>,
    hydrated_inflight: Arc<RwLock<HashSet<String>>>,
    last_cleared_upcoming: Arc<RwLock<Option<Vec<Track>>>>,
    last_connect_state_pub: Arc<parking_lot::Mutex<Option<std::time::Instant>>>,
    last_connect_clock_pub: Arc<parking_lot::Mutex<Option<std::time::Instant>>>,
    last_connect_manifest_pub: Arc<parking_lot::Mutex<Option<(u64, std::time::Instant)>>>,
    last_connect_window_pub: Arc<parking_lot::Mutex<Option<std::time::Instant>>>,
    connect_window_dirty: std::sync::atomic::AtomicBool,
    connect_remote_cmd_tx: mpsc::UnboundedSender<noctune_connect_proto::RemotePlaybackCmd>,
    clock_sync_target: Arc<RwLock<Option<noctune_connect_proto::PlaybackClock>>>,
    clock_sync_base_speed: Arc<RwLock<Option<f32>>>,
    clock_sync_slew_active: std::sync::atomic::AtomicBool,
    pending_remote_play_manifest: Arc<RwLock<Option<PendingRemotePlayManifest>>>,
    pub(crate) yt: Arc<ytmusic::YtService>,
    pub(crate) yt_proxy_override: Option<String>,
    pub(crate) yt_lan_gateway_override: Option<bool>,
    pub(crate) yt_lan_gateway_port_override: Option<u16>,
    pub(crate) yt_to_ym_cache: Arc<RwLock<HashMap<String, Option<Track>>>>,
    pub(crate) yt_discovered_playlists: Arc<RwLock<HashMap<u64, noctune_api::Playlist>>>,
    pub(crate) wave_consecutive_err_skips: Arc<std::sync::atomic::AtomicUsize>,
    pub(crate) provider_mode_gen: Arc<std::sync::atomic::AtomicU64>,
    pub(crate) provider_mode_atomic: Arc<std::sync::atomic::AtomicU8>,
    pub(crate) yt_enabled_atomic: Arc<std::sync::atomic::AtomicBool>,
    pub(crate) yt_wave_state: Arc<RwLock<YtWaveSessionState>>,
    pub(crate) yt_search_continuations: Arc<RwLock<HashMap<(String, String), String>>>,
    pub(crate) yt_browser_refresh_lock: Arc<tokio::sync::Mutex<Option<std::time::Instant>>>,
}


impl PlayerCore {
    pub async fn start(
        bus_suffix: Option<&str>,
        enable_tray: bool,
    ) -> Result<(Arc<Self>, mpsc::UnboundedReceiver<CoreNotification>)> {
        Self::start_with_options(PlayerCoreOptions {
            bus_suffix: bus_suffix.map(str::to_string),
            enable_tray,
            ..Default::default()
        })
        .await
    }

    pub async fn start_with_connect(
        bus_suffix: Option<&str>,
        enable_tray: bool,
        connect_config: ConnectConfig,
        connect_secrets: ConnectSecretsBlob,
        coordinator_pk_override: Option<PubKey32>,
        persist_connect_to_disk: bool,
        isolated_dir: Option<PathBuf>,
    ) -> Result<(Arc<Self>, mpsc::UnboundedReceiver<CoreNotification>)> {
        Self::start_with_options(PlayerCoreOptions {
            bus_suffix: bus_suffix.map(str::to_string),
            enable_tray,
            connect_override: Some(PlayerCoreConnectOverride {
                config: connect_config,
                secrets: connect_secrets,
                coordinator_pk_override,
                persist_to_disk: persist_connect_to_disk,
            }),
            isolated_dir,
            ..Default::default()
        })
        .await
    }

    pub async fn start_with_options(
        opts: PlayerCoreOptions,
    ) -> Result<(Arc<Self>, mpsc::UnboundedReceiver<CoreNotification>)> {
        init_tls_crypto_provider();
        let (connect, connect_rx, isolated_flag) = match opts.connect_override.clone() {
            Some(co) => {
                let persist = co.persist_to_disk;
                let (c, rx) = ConnectEngine::start_with_options(ConnectEngineOptions {
                    config: co.config,
                    secrets: co.secrets,
                    coordinator_pk_override: co.coordinator_pk_override,
                    persist_to_disk: persist,
                    device_kind: opts.device_kind,
                });
                (c, rx, !persist)
            }
            None => {
                let (c, rx) = ConnectEngine::start_with_device_kind(opts.device_kind);
                (c, rx, false)
            }
        };
        Self::start_with_connect_engine_and_options(connect, connect_rx, opts, isolated_flag).await
    }

    #[cfg(test)]
    async fn start_with_connect_engine(
        bus_suffix: Option<&str>,
        enable_tray: bool,
        connect: ConnectEngine,
        connect_rx: mpsc::UnboundedReceiver<ConnectEngineEvent>,
        isolated_dir: Option<PathBuf>,
        isolated_flag: bool,
    ) -> Result<(Arc<Self>, mpsc::UnboundedReceiver<CoreNotification>)> {
        let opts = PlayerCoreOptions {
            bus_suffix: bus_suffix.map(str::to_string),
            enable_tray,
            isolated_dir,
            ..Default::default()
        };
        Self::start_with_connect_engine_and_options(connect, connect_rx, opts, isolated_flag).await
    }

    async fn start_with_connect_engine_and_options(
        connect: ConnectEngine,
        mut connect_rx: mpsc::UnboundedReceiver<ConnectEngineEvent>,
        opts: PlayerCoreOptions,
        isolated_flag: bool,
    ) -> Result<(Arc<Self>, mpsc::UnboundedReceiver<CoreNotification>)> {
        let bus_suffix = opts.bus_suffix.as_deref();
        let enable_tray = opts.enable_tray;
        let isolated_dir = opts.isolated_dir;
        let isolated_storage = isolated_flag || isolated_dir.is_some();
        let is_mobile = cfg!(any(target_os = "android", target_os = "ios"));
        let (mut settings, sync_cfg) = if isolated_storage {
            (AppSettings::default(), CloudSyncConfig::default())
        } else {
            tokio::task::spawn_blocking(move || {
                let mut loaded = AppSettings::load();
                if loaded.migrate_mobile_audio_defaults(is_mobile) {
                    let _ = loaded.save();
                }
                let sync_cfg = CloudSyncConfig::load();
                (loaded, sync_cfg)
            })
            .await
            .context("Failed to load initial settings")?
        };
        let locked_quality = opts.locked_quality;
        if let Some(q) = locked_quality {
            settings.quality = q;
        }
        let uncensor_mode = opts.uncensor_mode;
        let mut configured_uncensor_manifests = Vec::new();
        for raw_url in &opts.uncensor_manifest_urls {
            let trimmed = raw_url.trim();
            if !trimmed.is_empty()
                && !configured_uncensor_manifests.iter().any(|u| u == trimmed)
            {
                configured_uncensor_manifests.push(trimmed.to_string());
            }
        }
        if let Some(ref local_dir) = opts.local_audio_dir {
            let dir_str = local_dir.to_string_lossy().trim().to_string();
            if !dir_str.is_empty() {
                settings.modules.local_audio_dir = dir_str;
            }
        }
        let yt_proxy_override = opts
            .yt_proxy_override
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if let Some(ref proxy) = yt_proxy_override {
            settings.yt_music.proxy_url = proxy.clone();
        }
        let yt_lan_gateway_override = opts.yt_lan_gateway_enabled;
        if let Some(enabled) = yt_lan_gateway_override {
            settings.yt_music.lan_gateway_host_enabled = enabled;
        }
        let yt_lan_gateway_port_override = opts.yt_lan_gateway_port;
        if let Some(port) = yt_lan_gateway_port_override {
            settings.yt_music.lan_gateway_port = port;
        }
        if let Some(mode) = opts.provider_mode_override {
            settings.set_provider_mode(mode);
        }
        let init_provider_mode = settings.effective_provider_mode();
        let init_yt_enabled = init_provider_mode.uses_youtube() && settings.yt_music.enabled;
        let yt = Arc::new(ytmusic::YtService::new(
            &settings.yt_music,
            yt_proxy_override.as_deref(),
        ));
        let init_yt_status = if init_yt_enabled {
            yt.status()
        } else {
            YtTransportStatus::Unavailable {
                reason: "YouTube Music отключён".to_string(),
            }
        };
        let init_yt_status_text = if init_yt_enabled {
            init_yt_status.ui_label()
        } else {
            "YT: отключён".to_string()
        };
        let max_volume = opts
            .max_volume
            .map(|v| {
                if v.is_finite() {
                    v.clamp(0.01, 1.0)
                } else {
                    1.0
                }
            })
            .unwrap_or(1.0);
        let cloud_sync_status = CloudSyncStatus {
            backend: sync_cfg.backend,
            configured: sync_cfg.is_configured(),
            auto_sync: sync_cfg.auto_sync,
            syncing: false,
            last_sync_ts: sync_cfg.last_sync_ts,
            last_summary: sync_cfg.last_sync_summary.clone(),
            last_error: None,
        };
        let cache = if isolated_storage {
            Arc::new(CacheStore::open_in_memory()?)
        } else {
            let opened = tokio::task::spawn_blocking(CacheStore::open)
                .await
                .context("Failed to join SQLite cache open task")??;
            Arc::new(opened)
        };
        let raw_volume = opts
            .initial_volume
            .filter(|v| v.is_finite())
            .unwrap_or_else(|| settings.playback_volume(is_mobile));
        let volume = raw_volume.clamp(0.0, max_volume);
        settings.volume = volume;
        let headless_audio = opts.headless_audio
            || std::env::var("NOCTUNE_HEADLESS_AUDIO")
                .map(|v| matches!(v.trim(), "1" | "true" | "TRUE" | "yes" | "YES"))
                .unwrap_or(false);
        let audio = Arc::new(AudioEngine::new_with_options(AudioEngineOptions {
            initial_volume: volume,
            output_device: opts.audio_output_device.clone(),
            headless: headless_audio,
        })?);
        audio.send(AudioCommand::SetMuted(settings.muted));
        audio.send(AudioCommand::SetEq(settings.eq.clone()));
        audio.send(AudioCommand::SetNormalization(settings.normalization));
        let dj_style = DjTransitionStyle::from_str_id(&settings.dj_style);
        let dj_set_mode = DjSetMode::from_str_id(&settings.dj_set_mode);
        let dj_cfg = DjConfig {
            enabled: settings.dj_enabled,
            style: dj_style,
            set_mode: dj_set_mode,
            transition_secs: settings.dj_transition_secs.clamp(4.0, 16.0),
            beatmatch: settings.dj_beatmatch,
        };
        audio.send(AudioCommand::SetCrossfadeSecs(settings.crossfade_secs));
        audio.send(AudioCommand::SetDjConfig(dj_cfg));
        let is_headless_speaker = opts.device_kind == Some(DeviceKind::Speaker);
        let spectrum_needed = !is_headless_speaker
            && (settings.modules.visualizer
                || settings.show_holiday_lights(chrono::Local::now().date_naive()));
        audio.set_spectrum_enabled(spectrum_needed);

        let (os_media, mut media_rx) = OsMediaController::start(bus_suffix, enable_tray).await?;
        os_media.set_menubar_widget_enabled(settings.macos_menubar_widget);
        let os_media = Arc::new(os_media);
        let discord = DiscordRpcClient::start(!is_headless_speaker && settings.discord_rpc_enabled);
        let (notify_tx, notify_rx) = mpsc::unbounded_channel();

        // Instant startup from local SQLite cache (< 50 ms); skip desktop library tables on
        // headless speakers so 238 MiB embedded targets don't burn RAM on UI collections.
        let (
            likes_rev,
            cached_likes,
            cached_liked_ids,
            cached_playlists,
            cached_history,
            offline_ids,
            offline_tracks,
            track_tags,
            track_ratings,
        ) = if is_headless_speaker {
            (
                0,
                Vec::new(),
                HashSet::new(),
                Vec::new(),
                Vec::new(),
                HashSet::new(),
                Vec::new(),
                HashMap::new(),
                HashMap::new(),
            )
        } else {
            let cache_for_load = Arc::clone(&cache);
            let load_tagify = settings.modules.tagify;
            tokio::task::spawn_blocking(move || {
                let (likes_rev, cached_likes) = cache_for_load.load_liked_tracks();
                let cached_liked_ids: HashSet<String> =
                    cached_likes.iter().map(|t| t.id.clone()).collect();
                let cached_playlists = cache_for_load.load_playlists();
                let cached_history = cache_for_load.load_history(100);
                let offline_list = cache_for_load.list_offline_tracks();
                let offline_ids: HashSet<String> =
                    offline_list.iter().map(|(t, _)| t.id.clone()).collect();
                let offline_tracks: Vec<(Track, u64)> = offline_list
                    .into_iter()
                    .map(|(t, e)| (t, e.size_bytes))
                    .collect();
                let (track_tags, track_ratings) = if load_tagify {
                    (
                        cache_for_load.load_all_tags(),
                        cache_for_load.load_all_ratings(),
                    )
                } else {
                    (HashMap::new(), HashMap::new())
                };
                (
                    likes_rev,
                    cached_likes,
                    cached_liked_ids,
                    cached_playlists,
                    cached_history,
                    offline_ids,
                    offline_tracks,
                    track_tags,
                    track_ratings,
                )
            })
            .await
            .context("Failed to load initial SQLite cache")?
        };
        let (jam_event_tx, mut jam_event_rx) = mpsc::unbounded_channel();
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(5))
            .pool_max_idle_per_host(if is_headless_speaker || cfg!(feature = "lite") {
                2
            } else {
                4
            })
            .pool_idle_timeout(std::time::Duration::from_secs(
                if is_headless_speaker || cfg!(feature = "lite") {
                    15
                } else {
                    60
                },
            ))
            .build()
            .inspect_err(|err| tracing::warn!("Failed to build API HTTP client: {err}"))
            .context("Failed to build API HTTP client")?;
        let stream_http = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(12))
            .read_timeout(std::time::Duration::from_secs(15))
            .tcp_keepalive(std::time::Duration::from_secs(20))
            .pool_max_idle_per_host(if is_headless_speaker || cfg!(feature = "lite") {
                2
            } else {
                4
            })
            .pool_idle_timeout(std::time::Duration::from_secs(
                if is_headless_speaker || cfg!(feature = "lite") {
                    15
                } else {
                    60
                },
            ))
            .user_agent("YandexMusicDesktop/5.128.0")
            .build()
            .inspect_err(|err| tracing::warn!("Failed to build stream HTTP client: {err}"))
            .context("Failed to build stream HTTP client")?;
        let stream_cache = if opts.stream_cache_dir.is_some() || opts.stream_cache_max_bytes.is_some()
        {
            let default_dir = if let Some(ref iso) = isolated_dir {
                iso.join("stream_cache")
            } else if isolated_storage {
                std::env::temp_dir().join(format!("noctune-stream-iso-{}", Uuid::new_v4()))
            } else {
                noctune_cache::cache_dir().join("stream_cache")
            };
            let dir = opts.stream_cache_dir.unwrap_or(default_dir);
            let max_bytes = opts
                .stream_cache_max_bytes
                .unwrap_or(stream_cache::STREAM_CACHE_MAX_BYTES);
            Arc::new(stream_cache::StreamCache::new(dir, max_bytes))
        } else if let Some(ref iso) = isolated_dir {
            Arc::new(stream_cache::StreamCache::new(
                iso.join("stream_cache"),
                64 * 1024 * 1024,
            ))
        } else if isolated_storage {
            let tmp = std::env::temp_dir().join(format!("noctune-stream-iso-{}", Uuid::new_v4()));
            Arc::new(stream_cache::StreamCache::new(tmp, 64 * 1024 * 1024))
        } else {
            Arc::new(stream_cache::StreamCache::open_default())
        };

        // Single FIFO worker owns settings.json writes (no blocking I/O on Tokio, no core cycle).
        let (settings_writer, mut settings_rx) = mpsc::unbounded_channel::<AppSettings>();
        tokio::spawn(async move {
            while let Some(mut latest) = settings_rx.recv().await {
                while let Ok(newer) = settings_rx.try_recv() {
                    latest = newer;
                }
                let _ = tokio::task::spawn_blocking(move || {
                    if let Err(e) = latest.save() {
                        tracing::warn!("Could not save settings: {e}");
                    }
                })
                .await;
            }
        });

        #[cfg(any(target_os = "android", target_os = "ios"))]
        let session_writer = {
            let (send, mut writes) = mpsc::unbounded_channel::<SessionWriteCmd>();
            // A single worker owns the temporary files, preserving save/clear/seek order.
            tokio::spawn(async move {
                while let Some(cmd) = writes.recv().await {
                    let _ = tokio::task::spawn_blocking(move || match cmd {
                        SessionWriteCmd::Save(uid, session) => {
                            if session.wave_active
                                && let Err(e) = session.save_path(saved_queue_path(uid, true))
                            {
                                tracing::warn!("Could not save wave: {e}");
                            }
                            if let Err(e) = session.save_path(saved_queue_path(uid, false)) {
                                tracing::warn!("Could not checkpoint playback: {e}");
                            }
                        }
                        SessionWriteCmd::Clear(uid) => {
                            let _ = std::fs::remove_file(saved_queue_path(uid, false));
                        }
                    })
                    .await;
                }
            });
            send
        };
        #[cfg(any(target_os = "android", target_os = "ios"))]
        let restored_session = if isolated_storage {
            None
        } else {
            tokio::task::spawn_blocking(|| {
                let uid = noctune_api::load_saved_auth().map(|s| s.uid).unwrap_or(0);
                let path = saved_queue_path(uid, false);
                if !path.exists() {
                    let old = noctune_cache::settings::session_path();
                    if old.is_file() {
                        let _ = std::fs::rename(old, &path);
                    }
                }
                PlaybackSession::load_path(path)
            })
            .await
            .ok()
            .flatten()
        };
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        let restored_session = if isolated_storage || is_headless_speaker {
            None
        } else {
            tokio::task::spawn_blocking(PlaybackSession::load)
                .await
                .ok()
                .flatten()
        };
        let has_restored_track = restored_session
            .as_ref()
            .is_some_and(|s| !s.queue.is_empty());
        let (
            init_track,
            init_queue,
            init_idx,
            init_pos,
            init_dur,
            init_wave_active,
            init_wave_title,
            init_wave_seeds,
            init_wave_session_id,
            init_ai_ids,
        ) = if let Some(s) = restored_session {
            let idx = s.queue_index.min(s.queue.len().saturating_sub(1));
            let tr = s.queue.get(idx).cloned();
            let dur = tr.as_ref().map(|t| t.duration_secs()).unwrap_or(0.0);
            let pos = if dur > 1.0 {
                s.position_secs.clamp(0.0, (dur - 1.0).max(0.0))
            } else {
                s.position_secs.max(0.0)
            };
            let ai_set: HashSet<String> = s.ai_injected_ids.into_iter().collect();
            (
                tr,
                s.queue,
                idx,
                pos,
                dur,
                s.wave_active,
                s.wave_title,
                s.wave_seeds,
                s.wave_session_id.filter(|id| !id.trim().is_empty()),
                ai_set,
            )
        } else {
            (
                None,
                Vec::new(),
                0,
                0.0,
                0.0,
                false,
                String::new(),
                Vec::new(),
                None,
                HashSet::new(),
            )
        };

        let init_rotor = if init_wave_active {
            init_wave_session_id.as_ref().map(|sid| RotorState {
                session_id: sid.clone(),
                batch_id: None,
                seeds: init_wave_seeds.clone(),
                pending_feedbacks: Vec::new(),
                history_feedbacks: Vec::new(),
            })
        } else {
            None
        };

        let mut ui_state = PlayerUiState {
            current_track: init_track,
            queue: init_queue,
            queue_index: init_idx,
            position_secs: init_pos,
            duration_secs: init_dur,
            wave_active: init_wave_active,
            wave_title: init_wave_title,
            wave_seeds: init_wave_seeds,
            wave_session_id: init_wave_session_id,
            wave_incognito: settings.wave_incognito,
            wave_ai_reduced: settings.wave_ai_reduced,
            wave_allow_explicit: settings.wave_allow_explicit,
            wave_child_safe: settings.wave_child_safe,
            wave_mood_level: settings.wave_mood_level,
            wave_energy_level: settings.wave_energy_level,
            ai_injected_ids: init_ai_ids,
            volume,
            muted: settings.muted,
            shuffle: settings.shuffle,
            smart_shuffle: settings.smart_shuffle,
            dj_enabled: settings.dj_enabled,
            dj_style,
            dj_set_mode,
            dj_transition_secs: settings.dj_transition_secs.clamp(4.0, 16.0),
            dj_beatmatch: settings.dj_beatmatch,
            repeat: settings.repeat,
            liked_ids: cached_liked_ids,
            liked_tracks: cached_likes,
            playlists: cached_playlists,
            history_tracks: cached_history,
            offline_ids,
            offline_tracks,
            track_tags,
            track_ratings,
            playback_speed: 1.0,
            pitch_semitones: 0.0,
            settings,
            cloud_sync: cloud_sync_status,
            connect: connect.snapshot(),
            yt_transport_status: init_yt_status,
            yt_transport_status_text: init_yt_status_text,
            ..Default::default()
        };
        ui_state.ensure_queue_item_ids_sync();

        let (connect_remote_cmd_tx, mut connect_remote_cmd_rx) = mpsc::unbounded_channel();
        let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);

        let core = Arc::new(Self {
            state: Arc::new(RwLock::new(ui_state)),
            client: Arc::new(RwLock::new(None)),
            audio,
            rt_handle: tokio::runtime::Handle::current(),
            cache,
            os_media,
            discord,
            rotor: Arc::new(RwLock::new(init_rotor)),
            rotor_refill_lock: Arc::new(tokio::sync::Mutex::new(())),
            notify_tx,
            cover_inflight: Arc::new(RwLock::new(HashSet::new())),
            play_session_id: Arc::new(RwLock::new(Uuid::new_v4().to_string())),
            preloaded_track_id: Arc::new(RwLock::new(None)),
            preloaded_track_meta: Arc::new(RwLock::new(None)),
            preloaded_track_badges: Arc::new(RwLock::new(None)),
            last_finished_counter: Arc::new(RwLock::new(0)),
            play_generation: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            load_generation: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            current_track_gen: Arc::new(std::sync::atomic::AtomicU64::new(u64::from(
                has_restored_track,
            ))),
            last_reported_track_gen: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            ab_loop_last_seek_ms: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            loading_inflight: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            liked_revision: Arc::new(RwLock::new(likes_rev)),
            cover_map: Arc::new(RwLock::new(library::CoverMap::default())),
            spectrum_ui_active: std::sync::atomic::AtomicBool::new(!is_headless_speaker),
            dj_inflight: Arc::new(RwLock::new(HashSet::new())),
            active_track_req: Arc::new(RwLock::new(None)),
            next_track_req: Arc::new(RwLock::new(None)),
            neural_worker: neural_worker::NeuralWorker::default(),
            #[cfg(any(target_os = "android", target_os = "ios"))]
            session_writer,
            settings_writer,
            shutdown_tx,
            restore_auth_inflight: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            last_saved_session_pos: Arc::new(RwLock::new((None, -100.0))),
            http,
            stream_http,
            stream_cache,
            prefetch_gen: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            prefetch_lock: Arc::new(tokio::sync::Mutex::new(())),
            mid_track_recovery: Arc::new(RwLock::new((None, 0))),
            jam: Arc::new(jam::JamController::new()),
            jam_event_tx,
            uncensor_cache: Arc::new(RwLock::new(HashMap::new())),
            uncensor_manifest: Arc::new(RwLock::new(None)),
            uncensor_manifest_gen: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            uncensor_mode,
            configured_uncensor_manifests,
            inherited_uncensor_policy: Arc::new(RwLock::new(None)),
            loaded_uncensor_manifest_urls: Arc::new(RwLock::new(Vec::new())),
            last_uncensor_manifest_fail: Arc::new(parking_lot::Mutex::new(None)),
            sleep_fade_orig_vol: Arc::new(RwLock::new(None)),
            unshuffled_queue: Arc::new(RwLock::new(None)),
            sync_config: Arc::new(RwLock::new(sync_cfg)),
            sync_inflight: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            sync_dirty: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            tick_wake: Arc::new(tokio::sync::Notify::new()),
            last_mpris_fp: Arc::new(parking_lot::Mutex::new(None)),
            live_lyrics: Arc::new(RwLock::new(None)),
            live_lyrics_requested: Arc::new(RwLock::new(None)),
            live_activity_accent: Arc::new(RwLock::new((0xFF6B2C, 0x2A140B))),
            last_live_activity: Arc::new(parking_lot::Mutex::new(None)),
            jam_last_heartbeat_at: Arc::new(RwLock::new(None)),
            jam_host_was_buffering: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            connect,
            app_in_background: std::sync::atomic::AtomicBool::new(false),
            isolated_storage,
            is_headless_speaker,
            max_volume,
            locked_quality,
            last_user_action_ms: std::sync::atomic::AtomicI64::new(0),
            last_remote_transport_cmd_ms: std::sync::atomic::AtomicI64::new(0),
            last_remote_vol_cmd_ms: Arc::new(std::sync::atomic::AtomicI64::new(0)),
            remote_vol_coalesce: Arc::new(parking_lot::Mutex::new(
                RemoteVolCoalesceState::default(),
            )),
            active_playback_context: Arc::new(RwLock::new(
                noctune_connect_proto::PlaybackContext::None,
            )),
            prepared_transfer: Arc::new(RwLock::new(None)),
            remote_manifest: Arc::new(RwLock::new(None)),
            remote_manifest_sender: Arc::new(RwLock::new(None)),
            remote_manifest_sync: Arc::new(parking_lot::Mutex::new(
                RemoteManifestSyncState::default(),
            )),
            hydrated_inflight: Arc::new(RwLock::new(HashSet::new())),
            last_cleared_upcoming: Arc::new(RwLock::new(None)),
            last_connect_state_pub: Arc::new(parking_lot::Mutex::new(None)),
            last_connect_clock_pub: Arc::new(parking_lot::Mutex::new(None)),
            last_connect_manifest_pub: Arc::new(parking_lot::Mutex::new(None)),
            last_connect_window_pub: Arc::new(parking_lot::Mutex::new(None)),
            connect_window_dirty: std::sync::atomic::AtomicBool::new(false),
            connect_remote_cmd_tx,
            clock_sync_target: Arc::new(RwLock::new(None)),
            clock_sync_base_speed: Arc::new(RwLock::new(None)),
            clock_sync_slew_active: std::sync::atomic::AtomicBool::new(false),
            pending_remote_play_manifest: Arc::new(RwLock::new(None)),
            yt,
            yt_proxy_override,
            yt_lan_gateway_override,
            yt_lan_gateway_port_override,
            yt_to_ym_cache: Arc::new(RwLock::new(HashMap::new())),
            yt_discovered_playlists: Arc::new(RwLock::new(HashMap::new())),
            wave_consecutive_err_skips: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            provider_mode_gen: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            provider_mode_atomic: Arc::new(std::sync::atomic::AtomicU8::new(
                Self::encode_provider_mode(init_provider_mode),
            )),
            yt_enabled_atomic: Arc::new(std::sync::atomic::AtomicBool::new(init_yt_enabled)),
            yt_wave_state: Arc::new(RwLock::new(YtWaveSessionState::default())),
            yt_search_continuations: Arc::new(RwLock::new(HashMap::new())),
            yt_browser_refresh_lock: Arc::new(tokio::sync::Mutex::new(None)),
        });

        {
            let weak_core = Arc::downgrade(&core);
            core.yt.set_cookie_rotated_callback(Some(Arc::new(move |merged_cookie| {
                if let Some(c) = weak_core.upgrade() {
                    c.apply_rotated_yt_cookie(merged_cookie);
                }
            })));
            // On headless speakers / lite builds, do NOT eagerly boot QuickJS + meriyah AST
            // parser at startup (~60-90 MiB RSS spike on 238 MiB targets); warm lazily only if
            // a YouTube track is actually requested.
            if init_yt_enabled && !is_headless_speaker && !cfg!(feature = "lite") {
                let yt_warm = core.yt.clone();
                tokio::spawn(async move {
                    yt_warm.warm_native_tv_player().await;
                });
            }
        }

        // Project initial cached library strictly for the active provider mode.
        if !is_headless_speaker {
            core.filter_state_for_provider_mode(core.provider_mode());
        }

        // Background task 0b: Preload configured replacement manifests if uncensor is enabled.
        // Skip eager boot download/DOM parse on headless speakers / lite builds so 238 MiB
        // embedded targets don't spike RSS at startup; manifests load lazily if needed.
        if !is_headless_speaker
            && !cfg!(feature = "lite")
            && core.effective_uncensor_enabled()
            && !core.effective_uncensor_manifest_urls().is_empty()
        {
            let core_man = Arc::downgrade(&core);
            tokio::spawn(async move {
                if let Some(c) = core_man.upgrade() {
                    c.reload_uncensor_manifests(false).await;
                }
            });
        }

        // Background task 0: Handle incoming Noctune Jam events (coalesce consecutive StateSynced
        // snapshots without reordering past SnapshotChanged or other control events).
        let core_jam = Arc::downgrade(&core);
        let mut jam_shut = shutdown_rx.clone();
        tokio::spawn(async move {
            let mut deferred = std::collections::VecDeque::new();
            loop {
                let next_ev = if let Some(ev) = deferred.pop_front() {
                    Some(ev)
                } else {
                    tokio::select! {
                        biased;
                        changed = jam_shut.changed() => {
                            if changed.is_err() || *jam_shut.borrow() {
                                break;
                            }
                            continue;
                        }
                        ev = jam_event_rx.recv() => ev,
                    }
                };
                let Some(mut ev) = next_ev else {
                    break;
                };
                if matches!(ev, jam::JamIncomingEvent::StateSynced { .. }) {
                    while let Ok(newer) = jam_event_rx.try_recv() {
                        if matches!(newer, jam::JamIncomingEvent::StateSynced { .. }) {
                            ev = newer;
                        } else {
                            deferred.push_back(newer);
                            break;
                        }
                    }
                }
                let Some(c) = core_jam.upgrade() else {
                    break;
                };
                c.handle_jam_event(ev).await;
            }
        });

        // Background task 1: Handle incoming MPRIS / tray events
        let core_ev = Arc::downgrade(&core);
        let mut media_shut = shutdown_rx.clone();
        tokio::spawn(async move {
            loop {
                let ev = tokio::select! {
                    biased;
                    changed = media_shut.changed() => {
                        if changed.is_err() || *media_shut.borrow() {
                            break;
                        }
                        continue;
                    }
                    ev = media_rx.recv() => ev,
                };
                let Some(ev) = ev else {
                    break;
                };
                let Some(c) = core_ev.upgrade() else {
                    break;
                };
                c.handle_media_event(ev).await;
            }
        });

        // iOS AVAudioSession interruption & headphone-unplug bridge: serialize events through
        // a single ordered worker so rapid pause/resume transitions never reorder.
        #[cfg(target_os = "ios")]
        {
            use noctune_audio::IosAudioEvent;

            let (ios_tx, mut ios_rx) = mpsc::unbounded_channel::<IosAudioEvent>();
            let core_ios = Arc::downgrade(&core);
            let mut ios_shut = shutdown_rx.clone();
            let mut resume_after_interrupt = false;
            tokio::spawn(async move {
                loop {
                    let ev = tokio::select! {
                        biased;
                        changed = ios_shut.changed() => {
                            if changed.is_err() || *ios_shut.borrow() {
                                break;
                            }
                            continue;
                        }
                        ev = ios_rx.recv() => ev,
                    };
                    let Some(ev) = ev else {
                        break;
                    };
                    let Some(core_c) = core_ios.upgrade() else {
                        break;
                    };
                    match ev {
                        IosAudioEvent::InterruptPause => {
                            let was_playing = core_c.state.read().is_playing;
                            resume_after_interrupt = was_playing;
                            if was_playing {
                                core_c.pause();
                                core_c.push_mpris_now().await;
                            }
                        }
                        IosAudioEvent::InterruptResume => {
                            if std::mem::take(&mut resume_after_interrupt) {
                                core_c.play();
                                core_c.push_mpris_now().await;
                            }
                        }
                        IosAudioEvent::RouteUnpluggedPause => {
                            resume_after_interrupt = false;
                            if core_c.state.read().is_playing {
                                core_c.pause();
                                core_c.push_mpris_now().await;
                            }
                        }
                    }
                }
            });
            noctune_audio::set_ios_audio_interrupt_hook(move |ev| {
                let _ = ios_tx.send(ev);
            });
        }

        // Background task 1b: Handle incoming Android Auto / iOS MediaSession commands
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            core.sync_mobile_browse_tree();
            let mut mobile_rx = mobile_bridge::register_command_channel();
            let core_mob = Arc::downgrade(&core);
            let mut mob_shut = shutdown_rx.clone();
            tokio::spawn(async move {
                loop {
                    let cmd = tokio::select! {
                        biased;
                        changed = mob_shut.changed() => {
                            if changed.is_err() || *mob_shut.borrow() {
                                break;
                            }
                            continue;
                        }
                        cmd = mobile_rx.recv() => cmd,
                    };
                    let Some(cmd) = cmd else {
                        break;
                    };
                    let Some(c) = core_mob.upgrade() else {
                        break;
                    };
                    c.handle_mobile_command(cmd).await;
                }
            });
        }

        // Background task 2: core telemetry, MPRIS sync, gapless detection & auto-advance
        let core_tick = Arc::downgrade(&core);
        let tick_wake = Arc::clone(&core.tick_wake);
        let mut tick_shut = shutdown_rx.clone();
        tokio::spawn(async move {
            let mut mpris_counter = 0u32;
            loop {
                if *tick_shut.borrow() {
                    break;
                }
                let Some(c) = core_tick.upgrade() else {
                    break;
                };
                let active = c.tick(mpris_counter.is_multiple_of(2)).await;
                drop(c);
                mpris_counter = mpris_counter.wrapping_add(1);
                let delay = if active {
                    std::time::Duration::from_millis(120)
                } else {
                    std::time::Duration::from_millis(1000)
                };
                tokio::select! {
                    biased;
                    changed = tick_shut.changed() => {
                        if changed.is_err() || *tick_shut.borrow() {
                            break;
                        }
                    }
                    _ = tokio::time::sleep(delay) => {}
                    _ = tick_wake.notified() => {
                        mpris_counter = 0;
                    }
                }
            }
        });

        // Background task 3: Noctune Connect v2 event loop & ordered remote command runner
        let core_connect = Arc::downgrade(&core);
        let mut conn_shut = shutdown_rx.clone();
        tokio::spawn(async move {
            loop {
                let ev = tokio::select! {
                    biased;
                    changed = conn_shut.changed() => {
                        if changed.is_err() || *conn_shut.borrow() {
                            break;
                        }
                        continue;
                    }
                    ev = connect_rx.recv() => ev,
                };
                let Some(ev) = ev else {
                    break;
                };
                let Some(c) = core_connect.upgrade() else {
                    break;
                };
                c.handle_connect_event(ev).await;
            }
        });
        let core_remote_cmd = Arc::downgrade(&core);
        let mut cmd_shut = shutdown_rx;
        tokio::spawn(async move {
            loop {
                let cmd = tokio::select! {
                    biased;
                    changed = cmd_shut.changed() => {
                        if changed.is_err() || *cmd_shut.borrow() {
                            break;
                        }
                        continue;
                    }
                    cmd = connect_remote_cmd_rx.recv() => cmd,
                };
                let Some(cmd) = cmd else {
                    break;
                };
                let Some(c) = core_remote_cmd.upgrade() else {
                    break;
                };
                c.dispatch_remote_command(cmd);
            }
        });

        Ok((core, notify_rx))
    }

    /// Update the RGB accent palette shown in iOS Live Activities & Dynamic Island.
    pub fn set_live_activity_accent(&self, accent_rgb: u32, secondary_rgb: u32) {
        let next = (accent_rgb & 0x00FF_FFFF, secondary_rgb & 0x00FF_FFFF);
        let mut slot = self.live_activity_accent.write();
        if *slot != next {
            *slot = next;
            drop(slot);
            self.tick_wake.notify_one();
        }
    }

    pub fn cache(&self) -> &Arc<CacheStore> {
        &self.cache
    }

    pub fn yt_service(&self) -> &Arc<ytmusic::YtService> {
        &self.yt
    }

    /// Current music level for audio-reactive visuals.
    pub fn signal_level(&self) -> f32 {
        self.audio.signal_level()
    }

    /// Wait-free audio-clock position in seconds for native-VSync seekbar & karaoke rendering.
    /// Never leaks the outgoing track's clock while a track skip/load is resolving.
    pub fn live_position_secs(&self) -> f64 {
        if self.playback_target().is_remote() {
            let remote_ms = self.connect.project_remote_pos_ms();
            let st = self.state.read();
            let dur = st.duration_secs;
            let raw = remote_ms
                .map(|ms| ms as f64 / 1000.0)
                .unwrap_or(st.position_secs);
            drop(st);
            if !raw.is_finite() {
                return 0.0;
            }
            return if dur.is_finite() && dur > 0.0 {
                raw.clamp(0.0, dur)
            } else {
                raw.max(0.0)
            };
        }
        let load_idle = self
            .loading_inflight
            .load(std::sync::atomic::Ordering::Acquire)
            == 0;
        let st = self.state.read();
        let dur = st.duration_secs;
        let raw = if load_idle {
            match (
                st.current_track.as_ref().map(|t| t.id.as_str()),
                self.audio.active_track_position(),
            ) {
                (Some(cur_id), Some((audio_id, live_pos))) if audio_id == cur_id => live_pos,
                _ => st.position_secs,
            }
        } else {
            st.position_secs
        };
        drop(st);
        if !raw.is_finite() {
            return 0.0;
        }
        if dur.is_finite() && dur > 0.0 {
            raw.clamp(0.0, dur)
        } else {
            raw.max(0.0)
        }
    }

    /// Atomically reads a consistent playback clock snapshot under a single `self.state.read()`.
    /// Verifies `loading_inflight == 0`, `has_active_track`, and `active_track_id == current_track.id`
    /// before reading the live audio clock, clamping `position_secs` to `0.0..=duration_secs`
    /// (or `0.0` when `duration_secs <= 0.0`).
    pub fn playback_clock_snapshot(&self) -> PlaybackClockSnapshot {
        let is_remote = self.playback_target().is_remote();
        let remote_clock = if is_remote {
            self.connect.remote_clock()
        } else {
            None
        };
        let remote_pos_ms = if is_remote {
            self.connect.project_remote_pos_ms()
        } else {
            None
        };

        let st = self.state.read();
        let track_id = st.current_track.as_ref().map(|t| t.id.clone());
        let duration_secs = if st.duration_secs.is_finite() && st.duration_secs > 0.0 {
            st.duration_secs
        } else {
            0.0
        };
        let (raw_pos, is_playing, is_buffering) = if is_remote {
            let pos = remote_pos_ms
                .map(|ms| ms as f64 / 1000.0)
                .unwrap_or(st.position_secs);
            let (playing, buffering) = match remote_clock {
                Some(ref c) => (
                    matches!(
                        c.state,
                        noctune_connect_proto::ClockState::Playing
                            | noctune_connect_proto::ClockState::DjTransition { .. }
                    ),
                    matches!(c.state, noctune_connect_proto::ClockState::Buffering),
                ),
                None => (st.is_playing, st.is_buffering),
            };
            (pos, playing, buffering)
        } else {
            let load_idle = self
                .loading_inflight
                .load(std::sync::atomic::Ordering::Acquire)
                == 0;
            let pos = if load_idle {
                match (track_id.as_deref(), self.audio.active_track_position()) {
                    (Some(cur_id), Some((audio_id, live_pos))) if audio_id == cur_id => live_pos,
                    _ => st.position_secs,
                }
            } else {
                st.position_secs
            };
            (pos, st.is_playing, st.is_buffering)
        };
        let position_secs = if duration_secs > 0.0 && raw_pos.is_finite() {
            raw_pos.clamp(0.0, duration_secs)
        } else {
            0.0
        };
        PlaybackClockSnapshot {
            track_id,
            position_secs,
            duration_secs,
            is_playing,
            is_buffering,
        }
    }

    /// Set whether any UI surface (e.g. visible visualizer / non-minimized window) currently
    /// consumes live FFT spectrum data. Defaults to `true` for backwards compatibility.
    pub fn set_spectrum_ui_active(&self, active: bool) {
        let prev = self
            .spectrum_ui_active
            .swap(active, std::sync::atomic::Ordering::AcqRel);
        if prev != active {
            self.sync_audio_spectrum_needed();
        }
    }

    /// Synchronize lazy audio FFT allocation with whether UI, visualizer, or holiday lights need it.
    pub fn sync_audio_spectrum_needed(&self) {
        if self.is_headless_speaker {
            self.audio.set_spectrum_enabled(false);
            return;
        }
        let ui_active = self
            .spectrum_ui_active
            .load(std::sync::atomic::Ordering::Acquire);
        let needed = ui_active && {
            let st = self.state.read();
            st.settings.modules.visualizer
                || st.settings.show_holiday_lights(chrono::Local::now().date_naive())
        };
        self.audio.set_spectrum_enabled(needed);
    }

    /// Persist the current playback session (track, exact timestamp, queue, active wave) atomically on a blocking worker.
    pub fn save_session_now(&self) {
        self.save_session_at(None);
    }

    fn save_session_at(&self, position: Option<f64>) {
        if self.isolated_storage || self.is_headless_speaker {
            return;
        }
        let live_pos = position.unwrap_or_else(|| self.live_position_secs());
        let (session, track_id, owner) = {
            let st = self.state.read();
            let owner = if cfg!(any(target_os = "android", target_os = "ios")) {
                let Some(uid) = resolve_mobile_session_uid(&st) else {
                    return;
                };
                Some(uid)
            } else {
                None
            };
            if st.queue.is_empty() {
                (None, None, owner)
            } else {
                let tid = st.current_track.as_ref().map(|t| t.id.clone());
                let idx = st.queue_index.min(st.queue.len() - 1);
                let end = (idx.saturating_sub(40) + 200).min(st.queue.len());
                let start = end.saturating_sub(200);
                let s = PlaybackSession {
                    queue: st.queue[start..end].to_vec(),
                    queue_index: idx - start,
                    position_secs: live_pos,
                    wave_active: st.wave_active,
                    wave_title: st.wave_title.clone(),
                    wave_seeds: st.wave_seeds.clone(),
                    wave_session_id: st.wave_session_id.clone(),
                    ai_injected_ids: st.ai_injected_ids.iter().cloned().collect(),
                };
                (Some(s), tid, owner)
            }
        };
        let Some(session) = session else {
            *self.last_saved_session_pos.write() = (None, -100.0);
            #[cfg(any(target_os = "android", target_os = "ios"))]
            if let Some(uid) = owner {
                let _ = self.session_writer.send(SessionWriteCmd::Clear(uid));
            }
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            {
                let _ = owner;
                self.rt_handle.spawn_blocking(|| {
                    let _ = std::fs::remove_file(noctune_cache::settings::session_path());
                });
            }
            return;
        };
        *self.last_saved_session_pos.write() = (track_id, live_pos);
        #[cfg(any(target_os = "android", target_os = "ios"))]
        if let Some(uid) = owner {
            let _ = self
                .session_writer
                .send(SessionWriteCmd::Save(uid, session));
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            let _ = owner;
            self.rt_handle.spawn_blocking(move || {
                let _ = session.save();
            });
        }
    }

    async fn saved_mobile_wave(uid: u64) -> Option<PlaybackSession> {
        tokio::task::spawn_blocking(move || PlaybackSession::load_path(saved_queue_path(uid, true)))
            .await.ok().flatten()
            .filter(|s| s.wave_active && s.queue_index < s.queue.len())
    }

    fn effective_mobile_session_uid(&self) -> Option<u64> {
        let st = self.state.read();
        resolve_mobile_session_uid(&st)
    }

    pub async fn mobile_wave_preview(&self) -> Option<Track> {
        let uid = self.effective_mobile_session_uid()?;
        let session = Self::saved_mobile_wave(uid).await?;
        if self.effective_mobile_session_uid() != Some(uid) {
            return None;
        }
        session.queue.into_iter().nth(session.queue_index)
    }

    /// Resume the user's station independently of a more recent playlist.
    pub async fn resume_mobile_wave(self: &Arc<Self>) {
        if self.guard_jam_guest_transport() { return; }
        let yt_only = self.is_youtube_only();
        if self.playback_target().is_remote() {
            let title = if yt_only {
                "Волна YouTube Music"
            } else {
                "Моя волна"
            };
            self.start_wave(vec!["user:onyourwave".into()], title.into())
                .await;
            return;
        }
        if self.state.read().wave_active {
            self.play();
            return;
        }
        let (user, revision, generation) = {
            let st = self.state.read();
            let uid = resolve_mobile_session_uid(&st);
            (
                uid,
                st.queue_revision,
                self.play_generation.load(std::sync::atomic::Ordering::Acquire),
            )
        };
        let Some(uid) = user else { return };
        let saved = Self::saved_mobile_wave(uid).await;
        if self.guard_jam_guest_transport() { return; }
        {
            let st = self.state.read();
            let cur_uid = resolve_mobile_session_uid(&st);
            if cur_uid != Some(uid)
                || st.queue_revision != revision
                || self.play_generation.load(std::sync::atomic::Ordering::Acquire) != generation {
                return;
            }
        }
        let saved = saved.filter(|s| !yt_only || s.queue.get(s.queue_index).is_some_and(Track::is_youtube));
        let Some(saved) = saved else {
            let title = if yt_only {
                "Волна YouTube Music"
            } else {
                "Моя волна"
            };
            self.start_wave(vec!["user:onyourwave".into()], title.into())
                .await;
            return;
        };
        self.save_session_now();
        let restored_sid = saved.wave_session_id.filter(|id| !id.trim().is_empty());
        *self.rotor.write() = restored_sid.as_ref().map(|sid| RotorState {
            session_id: sid.clone(),
            batch_id: None,
            seeds: saved.wave_seeds.clone(),
            pending_feedbacks: Vec::new(),
            history_feedbacks: Vec::new(),
        });
        {
            let mut st = self.state.write();
            st.set_queue_with_fresh_ids(saved.queue);
            st.queue_index = saved.queue_index;
            st.queue_revision = st.queue_revision.wrapping_add(1);
            st.wave_active = true;
            st.wave_title = saved.wave_title;
            st.wave_seeds = saved.wave_seeds;
            st.wave_session_id = restored_sid;
            st.wave_feedback_count = 0;
            st.ai_injected_ids = saved.ai_injected_ids.into_iter().collect();
        }
        self.publish_connect_queue_manifest();
        self.play_current_index_at(true, saved.position_secs).await;
    }

    /// Reset all wave filter settings, clear in-memory rotor/YT wave session state, and delete
    /// the saved mobile wave snapshot so the next launch starts from clean default "Моя волна".
    pub fn reset_wave_filters_and_saved_session(&self) -> Option<u64> {
        *self.rotor.write() = None;
        *self.yt_wave_state.write() = YtWaveSessionState::default();
        let (uid, settings_to_save) = {
            let mut st = self.state.write();
            st.settings.wave_mood_level = 2;
            st.settings.wave_energy_level = 2;
            st.settings.wave_ai_reduced = false;
            st.settings.wave_incognito = false;
            st.settings.wave_allow_explicit = true;
            st.settings.wave_child_safe = false;
            st.wave_mood_level = 2;
            st.wave_energy_level = 2;
            st.wave_ai_reduced = false;
            st.wave_incognito = false;
            st.wave_allow_explicit = true;
            st.wave_child_safe = false;
            st.wave_seeds.clear();
            st.wave_session_id = None;
            st.wave_feedback_count = 0;
            let settings_to_save = (!self.isolated_storage).then(|| st.settings.clone());
            (resolve_mobile_session_uid(&st), settings_to_save)
        };
        if let Some(settings) = settings_to_save {
            self.save_settings_if_persistent(&settings);
        }
        if !self.isolated_storage
            && let Some(uid) = uid
        {
            let _ = std::fs::remove_file(saved_queue_path(uid, true));
        }
        uid
    }

    /// Reset Yandex/YouTube Wave filters and persisted mobile wave snapshot, and optionally
    /// start a fresh default wave (`user:onyourwave`).
    pub async fn reset_wave_to_default(self: &Arc<Self>, start_immediately: bool) {
        if self.guard_jam_guest_transport() {
            return;
        }
        self.reset_wave_filters_and_saved_session();
        if start_immediately {
            let title = if self.is_youtube_only() {
                "Волна YouTube Music"
            } else {
                "Моя волна"
            };
            self.start_wave(vec!["user:onyourwave".into()], title.into())
                .await;
        }
    }

    async fn restore_playback_after_auth(self: &Arc<Self>) {
        if self
            .restore_auth_inflight
            .compare_exchange(
                false,
                true,
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Acquire,
            )
            .is_err()
        {
            return;
        }
        let _inflight_guard = AtomicBoolResetGuard(&self.restore_auth_inflight);
        let generation = self.play_generation.load(std::sync::atomic::Ordering::Acquire);
        // Only restore if audio engine hasn't already started playing something else
        if self.audio.snapshot().track_id.is_some() {
            return;
        }
        let (track, pos) = {
            let st = self.state.read();
            let Some(tr) = st.current_track.clone() else {
                return;
            };
            (tr, st.position_secs)
        };
        if let Some(cover_url) = track.cover_url(300) {
            self.request_cover(cover_url);
        }
        if let Ok((mut req, badge, uncensor_badge)) = self.resolve_track_request(&track, false).await {
            // A newer user action or logout wins even before the audio callback runs.
            if self.audio.snapshot().track_id.is_some()
                || self.play_generation.load(std::sync::atomic::Ordering::Acquire) != generation
                || self.state.read().current_track.as_ref().map(|t| &t.id) != Some(&track.id) {
                return;
            }
            req.start_position_secs = pos;
            {
                let mut st = self.state.write();
                st.quality_badge = badge;
                st.current_track_uncensor_badge = uncensor_badge;
            }
            *self.active_track_req.write() = Some(req.clone());
            self.spawn_dj_analyze(&req);
            self.audio.send(AudioCommand::LoadTrack(req));
            self.maybe_preload_next().await;
            self.push_mpris_now().await;
        }
    }

    fn encode_provider_mode(mode: MusicProviderMode) -> u8 {
        match mode {
            MusicProviderMode::Hybrid => 0,
            MusicProviderMode::YandexOnly => 1,
            MusicProviderMode::YoutubeOnly => 2,
        }
    }

    fn decode_provider_mode(raw: u8) -> MusicProviderMode {
        match raw {
            1 => MusicProviderMode::YandexOnly,
            2 => MusicProviderMode::YoutubeOnly,
            _ => MusicProviderMode::Hybrid,
        }
    }

    /// Mirror `provider_mode` and `yt_enabled` into lock-free atomics so `provider_mode()`,
    /// `is_youtube_enabled()`, and `client()` NEVER acquire `self.state` (preventing any
    /// re-entrant `RwLock` deadlock when called while `self.state` is locked).
    pub(crate) fn sync_provider_atomics_from(&self, settings: &AppSettings) {
        let mode = settings.effective_provider_mode();
        let yt_on = mode.uses_youtube() && settings.yt_music.enabled;
        self.provider_mode_atomic.store(
            Self::encode_provider_mode(mode),
            std::sync::atomic::Ordering::Release,
        );
        self.yt_enabled_atomic
            .store(yt_on, std::sync::atomic::Ordering::Release);
    }

    pub fn provider_mode(&self) -> MusicProviderMode {
        Self::decode_provider_mode(
            self.provider_mode_atomic
                .load(std::sync::atomic::Ordering::Acquire),
        )
    }

    pub fn is_youtube_only(&self) -> bool {
        self.provider_mode().is_youtube_only()
    }

    pub fn is_youtube_enabled(&self) -> bool {
        self.yt_enabled_atomic
            .load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn is_yt_authenticated(&self) -> bool {
        let st = self.state.read();
        !st.settings.yt_music.cookie_header.trim().is_empty()
            || !st.settings.yt_music.oauth_token.trim().is_empty()
    }

    /// Returns the Yandex Music API client ONLY when the active `MusicProviderMode`
    /// allows Yandex (`Hybrid` or `YandexOnly`). In `YoutubeOnly` mode this always
    /// returns `None`, strictly guaranteeing zero Yandex API calls without erasing
    /// saved Yandex credentials on disk.
    pub fn client(&self) -> Option<NoctuneApiClient> {
        if !self.provider_mode().uses_yandex() {
            return None;
        }
        self.client.read().clone()
    }

    pub fn emit(&self, n: CoreNotification) {
        let _ = self.notify_tx.send(n);
    }

    pub(crate) fn save_settings_if_persistent(&self, settings: &AppSettings) {
        if !self.isolated_storage {
            let _ = self.settings_writer.send(settings.clone());
        }
    }

    pub(crate) fn save_settings_async_if_persistent(&self, settings: AppSettings) {
        if !self.isolated_storage && !self.is_headless_speaker {
            let _ = self.settings_writer.send(settings);
        }
    }

    pub(crate) fn record_user_action(&self) {
        self.last_user_action_ms.store(
            chrono::Utc::now().timestamp_millis(),
            std::sync::atomic::Ordering::Release,
        );
    }

    pub fn max_volume(&self) -> f32 {
        self.max_volume
    }

    pub fn locked_quality(&self) -> Option<AudioQuality> {
        self.locked_quality
    }

    pub fn release_audio_output(&self) -> bool {
        self.audio.release_output()
    }

    pub fn release_audio_output_if_idle(&self) -> bool {
        if self.prepared_transfer.read().is_some() {
            return false;
        }
        if !self.playback_target().is_remote() {
            let st = self.state.read();
            if st.is_playing || st.is_buffering {
                return false;
            }
            if self
                .loading_inflight
                .load(std::sync::atomic::Ordering::Acquire)
                > 0
            {
                return false;
            }
        }
        self.audio.release_output_if_idle()
    }

    pub fn ensure_audio_output(&self) -> Result<()> {
        self.audio.ensure_output_open()
    }

    pub fn is_audio_output_open(&self) -> bool {
        self.audio.is_output_open()
    }

    pub async fn shutdown_gracefully(&self) {
        let _ = self.shutdown_tx.send(true);
        self.jam.stop();
        self.stop_local();
        self.save_session_now();
        let _ = self.release_audio_output();
        self.yt.stop_lan_gateway().await;
        self.connect.sleep_and_shutdown().await;
    }
}

impl Drop for PlayerCore {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
        self.kill_neural_worker();
        self.connect.shutdown();
    }
}

#[cfg(test)]
pub(crate) async fn test_core_lock() -> (tokio::sync::MutexGuard<'static, ()>, PathBuf) {
    use std::sync::OnceLock;
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    let guard = LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let root = ROOT
        .get_or_init(|| {
            let dir = std::env::temp_dir().join(format!("noctune-core-tests-{}", Uuid::new_v4()));
            let _ = std::fs::create_dir_all(&dir);
            noctune_cache::set_storage_root(dir.clone());
            dir
        })
        .clone();
    let _ = std::fs::remove_file(noctune_cache::config_dir().join("settings.json"));
    let _ = std::fs::remove_file(noctune_cache::settings::session_path());
    (guard, root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn playback_clock_snapshot_clamps_and_respects_loading_and_duration() {
        let (_guard, _root) = test_core_lock().await;
        let (core, _rx) = PlayerCore::start(Some("noctune_clock_test"), false)
            .await
            .unwrap();

        // Empty state -> 0.0 / 0.0
        let empty = core.playback_clock_snapshot();
        assert_eq!(
            empty,
            PlaybackClockSnapshot {
                track_id: None,
                position_secs: 0.0,
                duration_secs: 0.0,
                is_playing: false,
                is_buffering: false,
            }
        );

        // duration <= 0.0 forces position_secs = 0.0
        {
            let mut st = core.state.write();
            st.current_track = Some(Track {
                id: "t1".into(),
                title: "Live".into(),
                duration_ms: 0,
                ..Default::default()
            });
            st.position_secs = 42.0;
            st.duration_secs = 0.0;
            st.is_playing = true;
            st.is_buffering = true;
        }
        let zero_dur = core.playback_clock_snapshot();
        assert_eq!(zero_dur.track_id.as_deref(), Some("t1"));
        assert_eq!(zero_dur.position_secs, 0.0);
        assert_eq!(zero_dur.duration_secs, 0.0);
        assert!(zero_dur.is_playing);
        assert!(zero_dur.is_buffering);

        // Over-duration position is clamped to duration_secs; negative clamped to 0.0
        {
            let mut st = core.state.write();
            st.duration_secs = 180.0;
            st.position_secs = 250.0;
            st.is_buffering = false;
        }
        let clamped_hi = core.playback_clock_snapshot();
        assert_eq!(clamped_hi.position_secs, 180.0);
        assert_eq!(clamped_hi.duration_secs, 180.0);

        core.state.write().position_secs = -5.0;
        let clamped_lo = core.playback_clock_snapshot();
        assert_eq!(clamped_lo.position_secs, 0.0);
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[tokio::test]
    async fn spectrum_ui_active_gates_fft_allocation() {
        let (_guard, _root) = test_core_lock().await;
        let (core, _rx) = PlayerCore::start(Some("noctune_spec_ui_test"), false)
            .await
            .unwrap();

        core.mutate_modules(|m| m.visualizer = true);
        assert!(core.audio.is_spectrum_enabled());

        core.set_spectrum_ui_active(false);
        assert!(!core.audio.is_spectrum_enabled());

        // Module re-sync while UI hidden must keep FFT off.
        core.sync_audio_spectrum_needed();
        assert!(!core.audio.is_spectrum_enabled());

        core.set_spectrum_ui_active(true);
        assert!(core.audio.is_spectrum_enabled());
    }

    #[tokio::test]
    async fn player_core_options_max_volume_clamping_and_locked_quality() {
        let (_guard, root) = test_core_lock().await;
        let iso = root.join(format!("core-opts-{}", Uuid::new_v4()));
        let custom_cache = iso.join("custom_stream_cache");
        std::fs::create_dir_all(&iso).unwrap();

        let (core, _rx) = PlayerCore::start_with_options(PlayerCoreOptions {
            bus_suffix: Some("noctune_opts_clamp_test".into()),
            enable_tray: false,
            headless_audio: true,
            initial_volume: Some(0.95),
            max_volume: Some(0.60),
            locked_quality: Some(AudioQuality::High),
            stream_cache_dir: Some(custom_cache.clone()),
            stream_cache_max_bytes: Some(123_456),
            isolated_dir: Some(iso.clone()),
            ..Default::default()
        })
        .await
        .unwrap();

        assert!((core.max_volume() - 0.60).abs() < 1e-6);
        assert!((core.state.read().volume - 0.60).abs() < 1e-6);
        assert_eq!(core.locked_quality(), Some(AudioQuality::High));
        assert_eq!(core.state.read().settings.quality, AudioQuality::High);
        assert!(custom_cache.is_dir());

        // Local set_volume above ceiling is clamped
        core.set_volume(0.85);
        assert!((core.state.read().volume - 0.60).abs() < 1e-6);
        assert!((core.state.read().settings.volume - 0.60).abs() < 1e-6);

        // Remote SetVolume above ceiling is clamped
        core.execute_remote_command(noctune_connect_proto::RemotePlaybackCmd::SetVolume {
            volume: 0.99,
        })
        .await;
        assert!((core.state.read().volume - 0.60).abs() < 1e-6);

        // Remote SetVolume below ceiling applies normally
        core.execute_remote_command(noctune_connect_proto::RemotePlaybackCmd::SetVolume {
            volume: 0.42,
        })
        .await;
        assert!((core.state.read().volume - 0.42).abs() < 1e-6);

        // set_quality / set_adaptive_quality cannot override locked_quality
        core.set_quality(AudioQuality::Lossless);
        core.set_adaptive_quality(true);
        assert_eq!(core.state.read().settings.quality, AudioQuality::High);

        let _ = std::fs::remove_dir_all(&iso);
    }

    #[tokio::test]
    async fn player_core_audio_idle_release_prepare_transfer_restore_and_shutdown_gracefully() {
        let (_guard, root) = test_core_lock().await;
        let iso = root.join(format!("core-idle-rel-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&iso).unwrap();

        let relay = noctune_relay::spawn_relay(noctune_relay::RelayConfig {
            listen_addr: "127.0.0.1:0".to_string(),
            public_url: "ws://127.0.0.1:0/v1/ws".to_string(),
            max_conns_per_ip: 128,
            handshake_burst: 256,
            handshake_refill_per_sec: 256.0,
            ..noctune_relay::RelayConfig::default()
        })
        .await
        .unwrap();

        let room = noctune_connect_proto::RoomIdentity::generate().unwrap();
        let peer_id = noctune_connect_proto::DeviceIdentity::generate().unwrap();
        let spk_id_obj = noctune_connect_proto::DeviceIdentity::generate().unwrap();
        let now_ms = chrono::Utc::now().timestamp_millis();
        let peer_cert = room.sign_device_cert(peer_id.device_pk, now_ms).unwrap();
        let spk_cert = room.sign_device_cert(spk_id_obj.device_pk, now_ms).unwrap();
        let gk = room.initial_group_key().unwrap();
        let manifest = noctune_connect_proto::RoomManifest::new_signed(
            &room,
            vec![
                noctune_connect_proto::TrustedDeviceEntry {
                    device_pk: peer_id.device_pk,
                    device_name: "Peer".into(),
                    device_kind: DeviceKind::Desktop,
                    cert: peer_cert.clone(),
                    added_at_ms: now_ms,
                },
                noctune_connect_proto::TrustedDeviceEntry {
                    device_pk: spk_id_obj.device_pk,
                    device_name: "Test Speaker".into(),
                    device_kind: DeviceKind::Speaker,
                    cert: spk_cert.clone(),
                    added_at_ms: now_ms,
                },
            ],
            now_ms,
        )
        .unwrap();

        let mut peer_secrets = ConnectSecretsBlob::default();
        peer_secrets.device_identity =
            noctune_cache::StoredDeviceIdentity::from_device_identity(&peer_id);
        peer_secrets.set_room_secret(room.room_secret());
        peer_secrets.device_cert = Some(peer_cert);
        peer_secrets.upsert_group_key(gk.key_epoch, &gk.key);
        peer_secrets.room_manifest = Some(manifest.clone());
        let (peer_engine, mut peer_events) = ConnectEngine::start_with_options(ConnectEngineOptions {
            config: ConnectConfig {
                enabled: true,
                relay_mode: ConnectRelayMode::Private,
                private_relay_url: relay.http_url().to_string(),
                device_name: "Peer".into(),
                ..Default::default()
            },
            secrets: peer_secrets,
            coordinator_pk_override: Some(relay.relay_pk()),
            persist_to_disk: false,
            device_kind: Some(DeviceKind::Desktop),
        });

        let mut spk_secrets = ConnectSecretsBlob::default();
        spk_secrets.device_identity =
            noctune_cache::StoredDeviceIdentity::from_device_identity(&spk_id_obj);
        spk_secrets.set_room_secret(room.room_secret());
        spk_secrets.device_cert = Some(spk_cert);
        spk_secrets.upsert_group_key(gk.key_epoch, &gk.key);
        spk_secrets.room_manifest = Some(manifest);
        let (core, _rx) = PlayerCore::start_with_options(PlayerCoreOptions {
            bus_suffix: Some("noctune_idle_release_test".into()),
            enable_tray: false,
            device_kind: Some(DeviceKind::Speaker),
            headless_audio: true,
            initial_volume: Some(0.95),
            max_volume: Some(0.60),
            connect_override: Some(PlayerCoreConnectOverride {
                config: ConnectConfig {
                    enabled: true,
                    relay_mode: ConnectRelayMode::Private,
                    private_relay_url: relay.http_url().to_string(),
                    device_name: "Test Speaker".into(),
                    ..Default::default()
                },
                secrets: spk_secrets,
                coordinator_pk_override: Some(relay.relay_pk()),
                persist_to_disk: false,
            }),
            isolated_dir: Some(iso.clone()),
            ..Default::default()
        })
        .await
        .unwrap();
        let spk_id = core.connect_engine().self_device_id().to_string();

        // Wait until peer sees speaker online as DeviceKind::Speaker
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let snap = peer_engine.snapshot();
                if snap.connected
                    && snap.devices.iter().any(|d| {
                        d.device_id == spk_id && d.online && d.device_kind == DeviceKind::Speaker
                    })
                {
                    break;
                }
                if peer_events.recv().await.is_none() {
                    panic!("peer_events ended");
                }
            }
        })
        .await
        .expect("peer sees speaker online");

        // Remote SetVolume above max_volume clamps locally and publishes clamped 0.60 to peer
        core.execute_remote_command(noctune_connect_proto::RemotePlaybackCmd::SetVolume {
            volume: 0.99,
        })
        .await;
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let snap = peer_engine.snapshot();
                if let Some(dev) = snap.devices.iter().find(|d| d.device_id == spk_id)
                    && (dev.volume - 0.60).abs() < 1e-4
                {
                    break;
                }
                if peer_events.recv().await.is_none() {
                    panic!("peer_events ended before clamped volume observed");
                }
            }
        })
        .await
        .expect("peer observes clamped 0.60 volume from speaker");

        assert!(core.is_audio_output_open());

        // Refuses idle release while marked playing
        core.state.write().is_playing = true;
        assert!(!core.release_audio_output_if_idle());
        assert!(core.is_audio_output_open());

        // Succeeds once idle
        core.state.write().is_playing = false;
        assert!(core.release_audio_output_if_idle());
        assert!(!core.is_audio_output_open());

        // prepare_transfer_playback restores audio output before confirming ready
        core.prepare_transfer_playback(42, None).await;
        assert!(core.is_audio_output_open());

        // shutdown_gracefully stops playback, releases audio output, and sends DeviceSleep
        core.shutdown_gracefully().await;
        assert!(!core.is_audio_output_open());
        assert!(!core.connect_engine().is_connected());

        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let snap = peer_engine.snapshot();
                if let Some(dev) = snap.devices.iter().find(|d| d.device_id == spk_id)
                    && (!dev.online || dev.is_sleeping)
                {
                    break;
                }
                if peer_events.recv().await.is_none() {
                    panic!("peer_events ended before speaker sleep");
                }
            }
        })
        .await
        .expect("peer observes speaker offline after shutdown_gracefully");

        peer_engine.shutdown();
        relay.shutdown().await;
        let _ = std::fs::remove_dir_all(&iso);
    }

    #[tokio::test]
    async fn reset_wave_filters_and_saved_session_clears_state_and_file() {
        let (_guard, _root) = test_core_lock().await;
        let (core, _rx) = PlayerCore::start_with_options(PlayerCoreOptions {
            bus_suffix: Some("noctune_wave_reset_test".into()),
            headless_audio: true,
            ..PlayerCoreOptions::default()
        })
        .await
        .expect("test PlayerCore");

        let test_uid = 999_888_777_666u64;
        let wave_path = saved_queue_path(test_uid, true);
        let _ = std::fs::write(&wave_path, b"{}");
        {
            let mut st = core.state.write();
            st.account = Some(noctune_api::AccountStatus {
                account: noctune_api::UserAccount {
                    uid: test_uid,
                    ..Default::default()
                },
                ..Default::default()
            });
            st.settings.wave_mood_level = 0;
            st.settings.wave_energy_level = 4;
            st.settings.wave_ai_reduced = true;
            st.settings.wave_incognito = true;
            st.settings.wave_allow_explicit = false;
            st.settings.wave_child_safe = true;
            st.wave_mood_level = 0;
            st.wave_energy_level = 4;
            st.wave_ai_reduced = true;
            st.wave_incognito = true;
            st.wave_allow_explicit = false;
            st.wave_child_safe = true;
            st.wave_seeds = vec!["genre:rock".into()];
            st.wave_session_id = Some("sid-old".into());
            st.wave_feedback_count = 7;
        }
        *core.rotor.write() = Some(RotorState {
            session_id: "sid-old".into(),
            batch_id: None,
            seeds: vec!["genre:rock".into()],
            pending_feedbacks: Vec::new(),
            history_feedbacks: Vec::new(),
        });

        assert_eq!(core.reset_wave_filters_and_saved_session(), Some(test_uid));
        assert!(!wave_path.exists());
        assert!(core.rotor.read().is_none());
        {
            let st = core.state.read();
            assert_eq!(st.settings.wave_mood_level, 2);
            assert_eq!(st.settings.wave_energy_level, 2);
            assert!(!st.settings.wave_ai_reduced);
            assert!(!st.settings.wave_incognito);
            assert!(st.settings.wave_allow_explicit);
            assert!(!st.settings.wave_child_safe);
            assert_eq!(st.wave_mood_level, 2);
            assert_eq!(st.wave_energy_level, 2);
            assert!(!st.wave_ai_reduced);
            assert!(!st.wave_incognito);
            assert!(st.wave_allow_explicit);
            assert!(!st.wave_child_safe);
            assert!(st.wave_seeds.is_empty());
            assert!(st.wave_session_id.is_none());
            assert_eq!(st.wave_feedback_count, 0);
        }

        // Isolated PlayerCore must never delete persisted wave files on disk.
        let iso = std::env::temp_dir().join(format!("noctune-wave-iso-{}", Uuid::new_v4()));
        let _ = std::fs::create_dir_all(&iso);
        let (iso_core, _iso_rx) = PlayerCore::start_with_options(PlayerCoreOptions {
            bus_suffix: Some("noctune_wave_reset_iso_test".into()),
            headless_audio: true,
            isolated_dir: Some(iso.clone()),
            ..PlayerCoreOptions::default()
        })
        .await
        .expect("isolated PlayerCore");
        let _ = std::fs::write(&wave_path, b"{}");
        iso_core.state.write().account = Some(noctune_api::AccountStatus {
            account: noctune_api::UserAccount {
                uid: test_uid,
                ..Default::default()
            },
            ..Default::default()
        });
        assert_eq!(iso_core.reset_wave_filters_and_saved_session(), Some(test_uid));
        assert!(wave_path.exists());

        let _ = std::fs::remove_file(&wave_path);
        let _ = std::fs::remove_dir_all(&iso);
    }

    #[test]
    fn tls_crypto_provider_installs_and_builds_reqwest_client() {
        crate::init_tls_crypto_provider();
        crate::init_tls_crypto_provider();
        assert!(rustls::crypto::CryptoProvider::get_default().is_some());
        assert!(reqwest::Client::builder().build().is_ok());
    }
}
