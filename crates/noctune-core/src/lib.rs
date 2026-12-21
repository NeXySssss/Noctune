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

pub use ai_playlist::{
    AiPlaylistRequest, AiPlaylistTrack, BpmBand, EnergyArc, GeneratedAiPlaylist,
};
pub use connect::{
    ConnectDeviceUi, ConnectEngine, ConnectEngineEvent, ConnectLocalState, ConnectTransport,
    ConnectUiSnapshot, PlaybackTarget, RemoteStateView, TrustedDeviceUi, WsRelayTransport,
};
pub use diagnostics::SavedDebugReport;
pub use jam::{JamIncomingEvent, JamRole, JamSnapshot, JamTransport, JamWireMessage};
pub use library::{DeviceLoginPoll, MagicQrLoginPoll};
pub use noctune_cache::{ConnectConfig, ConnectRelayMode, ConnectSecretsBlob};
pub use noctune_connect_proto::{DeviceKind, PubKey32};
pub use stats::{ListeningStatsReport, TopArtistStat, TopTrackStat};
pub use sync::{generate_nostr_sync_key, CloudSyncStatus, SyncOutcome};
pub use types::{
    CombineMode, CoreNotification, HolidayTreeArtist, PlayerUiState, TrackPlaceholderExt,
};
pub use wave::{mood_energy_grid_to_seeds, mood_energy_label, mood_energy_to_grid};

use anyhow::Result;
use parking_lot::RwLock;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::mpsc;
use uuid::Uuid;
use noctune_api::{
    RotorFeedbackPayload, Track, NoctuneApiClient,
};
use noctune_audio::{
    AudioCommand, AudioEngine, DjConfig, DjSetMode,
    DjTransitionStyle, PlayTrackRequest,
};
use noctune_cache::{AppSettings, CacheStore, CloudSyncConfig, PlaybackSession};
#[cfg(any(target_os = "android", target_os = "ios"))]
use noctune_os_media::mobile_bridge;
use noctune_os_media::{DiscordRpcClient, OsMediaController};

fn saved_queue_path(uid: u64, wave: bool) -> PathBuf {
    let kind = if wave { "wave" } else { "queue" };
    noctune_cache::config_dir().join(format!("{kind}-{uid}.json"))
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

type PreloadedBadges = (String, String, Option<String>);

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
    session_writer: mpsc::UnboundedSender<(u64, PlaybackSession)>,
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
    uncensor_manifest: Arc<RwLock<Option<uncensor::ReplacementManifest>>>,
    uncensor_manifest_gen: Arc<std::sync::atomic::AtomicU64>,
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
    last_user_action_ms: std::sync::atomic::AtomicI64,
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
}


impl PlayerCore {
    pub async fn start(
        bus_suffix: Option<&str>,
        enable_tray: bool,
    ) -> Result<(Arc<Self>, mpsc::UnboundedReceiver<CoreNotification>)> {
        let (connect, connect_rx) = ConnectEngine::start();
        Self::start_with_connect_engine(bus_suffix, enable_tray, connect, connect_rx, None, false)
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
        let (connect, connect_rx) = ConnectEngine::start_with_ws_config(
            connect_config,
            connect_secrets,
            coordinator_pk_override,
            persist_connect_to_disk,
        );
        Self::start_with_connect_engine(
            bus_suffix,
            enable_tray,
            connect,
            connect_rx,
            isolated_dir,
            !persist_connect_to_disk,
        )
        .await
    }

    async fn start_with_connect_engine(
        bus_suffix: Option<&str>,
        enable_tray: bool,
        connect: ConnectEngine,
        mut connect_rx: mpsc::UnboundedReceiver<ConnectEngineEvent>,
        isolated_dir: Option<PathBuf>,
        isolated_flag: bool,
    ) -> Result<(Arc<Self>, mpsc::UnboundedReceiver<CoreNotification>)> {
        let isolated_storage = isolated_flag || isolated_dir.is_some();
        let mut settings = if isolated_storage {
            AppSettings::default()
        } else {
            AppSettings::load()
        };
        let is_mobile = cfg!(any(target_os = "android", target_os = "ios"));
        if !isolated_storage && settings.migrate_mobile_audio_defaults(is_mobile) {
            let _ = settings.save();
        }
        let sync_cfg = if isolated_storage {
            CloudSyncConfig::default()
        } else {
            CloudSyncConfig::load()
        };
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
            Arc::new(CacheStore::open()?)
        };
        let volume = settings.playback_volume(is_mobile);
        let audio = Arc::new(AudioEngine::new(volume)?);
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
        let spectrum_needed = settings.modules.visualizer
            || settings.show_holiday_lights(chrono::Local::now().date_naive());
        audio.set_spectrum_enabled(spectrum_needed);

        let (os_media, mut media_rx) = OsMediaController::start(bus_suffix, enable_tray).await?;
        os_media.set_menubar_widget_enabled(settings.macos_menubar_widget);
        let os_media = Arc::new(os_media);
        let discord = DiscordRpcClient::start(settings.discord_rpc_enabled);
        let (notify_tx, notify_rx) = mpsc::unbounded_channel();

        // Instant startup from local SQLite cache (< 50 ms)
        let (likes_rev, cached_likes) = cache.load_liked_tracks();
        let cached_liked_ids: HashSet<String> = cached_likes.iter().map(|t| t.id.clone()).collect();
        let cached_playlists = cache.load_playlists();
        let cached_history = cache.load_history(100);
        let offline_list = cache.list_offline_tracks();
        let offline_ids: HashSet<String> = offline_list.iter().map(|(t, _)| t.id.clone()).collect();
        let offline_tracks: Vec<(Track, u64)> = offline_list
            .into_iter()
            .map(|(t, e)| (t, e.size_bytes))
            .collect();
        let (track_tags, track_ratings) = if settings.modules.tagify {
            (cache.load_all_tags(), cache.load_all_ratings())
        } else {
            (HashMap::new(), HashMap::new())
        };
        let (jam_event_tx, mut jam_event_rx) = mpsc::unbounded_channel();
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(5))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let stream_http = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(12))
            .read_timeout(std::time::Duration::from_secs(15))
            .tcp_keepalive(std::time::Duration::from_secs(20))
            .pool_max_idle_per_host(4)
            .user_agent("YandexMusicDesktop/5.128.0")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let stream_cache = if let Some(ref iso) = isolated_dir {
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

        #[cfg(any(target_os = "android", target_os = "ios"))]
        let session_writer = {
            let (send, mut writes) = mpsc::unbounded_channel::<(u64, PlaybackSession)>();
            // A single worker owns the temporary files, preserving seek order.
            tokio::spawn(async move {
                while let Some((uid, session)) = writes.recv().await {
                    let _ = tokio::task::spawn_blocking(move || {
                        if session.wave_active
                            && let Err(e) = session.save_path(saved_queue_path(uid, true))
                        {
                            tracing::warn!("Could not save wave: {e}");
                        }
                        if let Err(e) = session.save_path(saved_queue_path(uid, false)) {
                            tracing::warn!("Could not checkpoint playback: {e}");
                        }
                    }).await;
                }
            });
            send
        };
        #[cfg(any(target_os = "android", target_os = "ios"))]
        let restored_session = if isolated_storage {
            None
        } else {
            noctune_api::load_saved_auth().and_then(|saved| {
                let path = saved_queue_path(saved.uid, false);
                if !path.exists() {
                    let old = noctune_cache::settings::session_path();
                    if old.is_file() { let _ = std::fs::rename(old, &path); }
                }
                PlaybackSession::load_path(path)
            })
        };
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        let restored_session = if isolated_storage {
            None
        } else {
            PlaybackSession::load()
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
            ..Default::default()
        };
        ui_state.ensure_queue_item_ids_sync();

        let (connect_remote_cmd_tx, mut connect_remote_cmd_rx) = mpsc::unbounded_channel();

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
            spectrum_ui_active: std::sync::atomic::AtomicBool::new(true),
            dj_inflight: Arc::new(RwLock::new(HashSet::new())),
            active_track_req: Arc::new(RwLock::new(None)),
            next_track_req: Arc::new(RwLock::new(None)),
            neural_worker: neural_worker::NeuralWorker::default(),
            #[cfg(any(target_os = "android", target_os = "ios"))]
            session_writer,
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
            last_user_action_ms: std::sync::atomic::AtomicI64::new(0),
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
        });

        // Background task 0b: Preload user-configured replacement manifests if enabled
        if core.state.read().settings.modules.prefer_original_tracks
            && !core
                .state
                .read()
                .settings
                .modules
                .effective_uncensor_manifest_urls()
                .is_empty()
        {
            let core_man = core.clone();
            tokio::spawn(async move {
                core_man.reload_uncensor_manifests(false).await;
            });
        }

        // Background task 0: Handle incoming Noctune Jam events (coalesce queued StateSynced
        // snapshots so slow track loads never replay stale intermediate tracks or timestamps!)
        let core_jam = core.clone();
        tokio::spawn(async move {
            let mut deferred = std::collections::VecDeque::new();
            loop {
                let next_ev = if let Some(ev) = deferred.pop_front() {
                    Some(ev)
                } else {
                    jam_event_rx.recv().await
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
                        }
                    }
                }
                core_jam.handle_jam_event(ev).await;
            }
        });

        // Background task 1: Handle incoming MPRIS / tray events
        let core_ev = core.clone();
        tokio::spawn(async move {
            while let Some(ev) = media_rx.recv().await {
                core_ev.handle_media_event(ev).await;
            }
        });

        // iOS AVAudioSession interruption & headphone-unplug bridge: keep PlayerCore + Lock Screen
        // in sync with phone calls, Siri, alarms, and AirPods disconnects.
        #[cfg(target_os = "ios")]
        {
            use noctune_audio::IosAudioEvent;
            use std::sync::atomic::{AtomicBool, Ordering};

            let core_ios = core.clone();
            let rt_ios = core.rt_handle.clone();
            let resume_after_interrupt = Arc::new(AtomicBool::new(false));
            noctune_audio::set_ios_audio_interrupt_hook(move |ev| {
                let core_c = core_ios.clone();
                let flag = resume_after_interrupt.clone();
                rt_ios.spawn(async move {
                    match ev {
                        IosAudioEvent::InterruptPause => {
                            let was_playing = core_c.state.read().is_playing;
                            flag.store(was_playing, Ordering::Release);
                            if was_playing {
                                core_c.pause();
                                core_c.push_mpris_now().await;
                            }
                        }
                        IosAudioEvent::InterruptResume => {
                            if flag.swap(false, Ordering::AcqRel) {
                                core_c.play();
                                core_c.push_mpris_now().await;
                            }
                        }
                        IosAudioEvent::RouteUnpluggedPause => {
                            flag.store(false, Ordering::Release);
                            if core_c.state.read().is_playing {
                                core_c.pause();
                                core_c.push_mpris_now().await;
                            }
                        }
                    }
                });
            });
        }

        // Background task 1b: Handle incoming Android Auto / iOS MediaSession commands
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            core.sync_mobile_browse_tree();
            let mut mobile_rx = mobile_bridge::register_command_channel();
            let core_mob = core.clone();
            tokio::spawn(async move {
                while let Some(cmd) = mobile_rx.recv().await {
                    core_mob.handle_mobile_command(cmd).await;
                }
            });
        }

        // Background task 2: core telemetry, MPRIS sync, gapless detection & auto-advance
        let core_tick = core.clone();
        tokio::spawn(async move {
            let mut mpris_counter = 0u32;
            loop {
                let active = core_tick.tick(mpris_counter.is_multiple_of(2)).await;
                mpris_counter = mpris_counter.wrapping_add(1);
                let delay = if active {
                    std::time::Duration::from_millis(120)
                } else {
                    std::time::Duration::from_millis(1000)
                };
                tokio::select! {
                    _ = tokio::time::sleep(delay) => {}
                    _ = core_tick.tick_wake.notified() => {
                        mpris_counter = 0;
                    }
                }
            }
        });

        // Background task 3: Noctune Connect v2 event loop & ordered remote command runner
        let core_connect = core.clone();
        tokio::spawn(async move {
            while let Some(ev) = connect_rx.recv().await {
                core_connect.handle_connect_event(ev).await;
            }
        });
        let core_remote_cmd = core.clone();
        tokio::spawn(async move {
            while let Some(cmd) = connect_remote_cmd_rx.recv().await {
                core_remote_cmd.execute_remote_command(cmd).await;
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

    /// Current music level for audio-reactive visuals.
    pub fn signal_level(&self) -> f32 {
        self.audio.signal_level()
    }

    /// Wait-free audio-clock position in seconds for native-VSync seekbar & karaoke rendering.
    /// Never leaks the outgoing track's clock while a track skip/load is resolving.
    pub fn live_position_secs(&self) -> f64 {
        if self.playback_target().is_remote() {
            if let Some(ms) = self.connect.project_remote_pos_ms() {
                let pos = ms as f64 / 1000.0;
                let dur = self.state.read().duration_secs;
                return if dur.is_finite() && dur > 0.0 {
                    pos.clamp(0.0, dur)
                } else {
                    pos.max(0.0)
                };
            }
            return self.state.read().position_secs;
        }
        if self.loading_inflight.load(std::sync::atomic::Ordering::Acquire) > 0 {
            return self.state.read().position_secs;
        }
        self.audio
            .position_secs()
            .unwrap_or_else(|| self.state.read().position_secs)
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
        if self.isolated_storage {
            return;
        }
        let live_pos = position.unwrap_or_else(|| self.live_position_secs());
        let (session, track_id, _owner) = {
            let st = self.state.read();
            if st.queue.is_empty() {
                return;
            }
            let tid = st.current_track.as_ref().map(|t| t.id.clone());
            let idx = st.queue_index.min(st.queue.len()-1);
            let end = (idx.saturating_sub(40)+200).min(st.queue.len());
            let start = end.saturating_sub(200);
            let s = PlaybackSession {
                queue: st.queue[start..end].to_vec(),
                queue_index: idx-start,
                position_secs: live_pos,
                wave_active: st.wave_active,
                wave_title: st.wave_title.clone(),
                wave_seeds: st.wave_seeds.clone(),
                wave_session_id: st.wave_session_id.clone(),
                ai_injected_ids: st.ai_injected_ids.iter().cloned().collect(),
            };
            let owner = if cfg!(any(target_os = "android", target_os = "ios")) {
                let Some(account) = st.account.as_ref() else { return };
                Some(account.account.uid)
            } else { None };
            (s, tid, owner)
        };
        *self.last_saved_session_pos.write() = (track_id, live_pos);
        #[cfg(any(target_os = "android", target_os = "ios"))]
        if let Some(uid) = _owner {
            let _ = self.session_writer.send((uid, session));
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        self.rt_handle.spawn_blocking(move || { let _ = session.save(); });
    }

    async fn saved_mobile_wave(uid: u64) -> Option<PlaybackSession> {
        tokio::task::spawn_blocking(move || PlaybackSession::load_path(saved_queue_path(uid, true)))
            .await.ok().flatten()
            .filter(|s| s.wave_active && s.queue_index < s.queue.len())
    }

    pub async fn mobile_wave_preview(&self) -> Option<Track> {
        let uid = self.state.read().account.as_ref()?.account.uid;
        let session = Self::saved_mobile_wave(uid).await?;
        if self.state.read().account.as_ref()?.account.uid != uid { return None; }
        session.queue.into_iter().nth(session.queue_index)
    }

    /// Resume the user's station independently of a more recent playlist.
    pub async fn resume_mobile_wave(self: &Arc<Self>) {
        if self.guard_jam_guest_transport() { return; }
        if self.playback_target().is_remote() {
            self.start_wave(vec!["user:onyourwave".into()], "Моя волна".into())
                .await;
            return;
        }
        if self.state.read().wave_active {
            self.play();
            return;
        }
        let (user, revision, generation) = {
            let st = self.state.read();
            (st.account.as_ref().map(|a| a.account.uid), st.queue_revision,
             self.play_generation.load(std::sync::atomic::Ordering::Acquire))
        };
        let Some(uid) = user else { return };
        let saved = Self::saved_mobile_wave(uid).await;
        if self.guard_jam_guest_transport() { return; }
        {
            let st = self.state.read();
            if st.account.as_ref().map(|a| a.account.uid) != Some(uid)
                || st.queue_revision != revision
                || self.play_generation.load(std::sync::atomic::Ordering::Acquire) != generation {
                return;
            }
        }
        let Some(saved) = saved else {
            self.start_wave(vec!["user:onyourwave".into()], "Моя волна".into()).await;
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

    async fn restore_playback_after_auth(self: &Arc<Self>) {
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

    pub fn client(&self) -> Option<NoctuneApiClient> {
        self.client.read().clone()
    }

    pub fn emit(&self, n: CoreNotification) {
        let _ = self.notify_tx.send(n);
    }

    pub(crate) fn save_settings_if_persistent(&self, settings: &AppSettings) {
        if !self.isolated_storage {
            let _ = settings.save();
        }
    }

    pub(crate) fn record_user_action(&self) {
        self.last_user_action_ms.store(
            chrono::Utc::now().timestamp_millis(),
            std::sync::atomic::Ordering::Release,
        );
    }
}

impl Drop for PlayerCore {
    fn drop(&mut self) {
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
}
