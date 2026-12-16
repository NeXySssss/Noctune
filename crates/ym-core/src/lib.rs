pub mod updater;

use anyhow::Result;
use parking_lot::RwLock;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::mpsc;
use uuid::Uuid;
use ym_api::{
    clear_auth, decode_hex_key, decrypt_encraw_in_place, save_auth, AccountStatus, Album,
    AlbumWithTracks, Artist, ArtistBriefInfo, AudioQuality, LandingResponse, Playlist,
    SearchResponse, StoredAuth, Track, TrackLyrics, WaveSettingsResponse, YmClient, YnisonClient,
    YnisonSnapshot,
};
use ym_audio::{
    analyze_track_media, is_neural_model_ready, plan_dj_mix_order, r128_gain,
    read_transition_file, trim_process_heap, AudioCommand, AudioEngine, DjConfig, DjSetMode,
    DjTransitionStyle, EqSettings, NeuralWorkerJob, PlayTrackRequest, TrackDjAnalysis,
    TrackMediaInput,
};
use ym_cache::{AppSettings, CacheStore, PlaybackSession, RepeatMode};
use ym_os_media::{
    mobile_bridge, DiscordPresence, DiscordRpcClient, MediaEvent, MediaStateSnapshot,
    MobileCommand, MobileMediaItem, MobilePlaybackSnapshot, OsMediaController, PlaybackStatus,
};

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

struct RotorState {
    session_id: String,
    batch_id: Option<String>,
    refilling: bool,
}

pub struct PlayerCore {
    pub state: Arc<RwLock<PlayerUiState>>,
    client: Arc<RwLock<Option<YmClient>>>,
    audio: Arc<AudioEngine>,
    rt_handle: tokio::runtime::Handle,
    cache: Arc<CacheStore>,
    os_media: Arc<OsMediaController>,
    discord: DiscordRpcClient,
    rotor: Arc<RwLock<Option<RotorState>>>,
    notify_tx: mpsc::UnboundedSender<CoreNotification>,
    cover_inflight: Arc<RwLock<HashSet<String>>>,
    play_session_id: Arc<RwLock<String>>,
    preloaded_track_id: Arc<RwLock<Option<String>>>,
    preloaded_track_meta: Arc<RwLock<Option<Track>>>,
    last_finished_counter: Arc<RwLock<u64>>,
    play_generation: Arc<std::sync::atomic::AtomicU64>,
    loading_inflight: Arc<std::sync::atomic::AtomicUsize>,
    liked_revision: Arc<RwLock<i64>>,
    cover_map: Arc<RwLock<HashMap<String, PathBuf>>>,
    dj_inflight: Arc<RwLock<HashSet<String>>>,
    active_track_req: Arc<RwLock<Option<PlayTrackRequest>>>,
    next_track_req: Arc<RwLock<Option<PlayTrackRequest>>>,
    neural_inflight: Arc<RwLock<Option<(String, String)>>>,
    neural_ready_pair: Arc<RwLock<Option<(String, String)>>>,
    last_saved_session_pos: Arc<RwLock<(Option<String>, f64)>>,
}

impl PlayerCore {
    pub async fn start(
        bus_suffix: Option<&str>,
        enable_tray: bool,
    ) -> Result<(Arc<Self>, mpsc::UnboundedReceiver<CoreNotification>)> {
        let settings = AppSettings::load();
        let cache = Arc::new(CacheStore::open()?);
        let audio = Arc::new(AudioEngine::new(settings.volume)?);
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

        let (os_media, mut media_rx) = OsMediaController::start(bus_suffix, enable_tray).await?;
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

        let restored_session = PlaybackSession::load();
        let (
            init_track,
            init_queue,
            init_idx,
            init_pos,
            init_dur,
            init_wave_active,
            init_wave_title,
            init_wave_seeds,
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
                HashSet::new(),
            )
        };

        let ui_state = PlayerUiState {
            current_track: init_track,
            queue: init_queue,
            queue_index: init_idx,
            position_secs: init_pos,
            duration_secs: init_dur,
            wave_active: init_wave_active,
            wave_title: init_wave_title,
            wave_seeds: init_wave_seeds,
            ai_injected_ids: init_ai_ids,
            volume: settings.volume,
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
            settings,
            ..Default::default()
        };

        let core = Arc::new(Self {
            state: Arc::new(RwLock::new(ui_state)),
            client: Arc::new(RwLock::new(None)),
            audio,
            rt_handle: tokio::runtime::Handle::current(),
            cache,
            os_media,
            discord,
            rotor: Arc::new(RwLock::new(None)),
            notify_tx,
            cover_inflight: Arc::new(RwLock::new(HashSet::new())),
            play_session_id: Arc::new(RwLock::new(Uuid::new_v4().to_string())),
            preloaded_track_id: Arc::new(RwLock::new(None)),
            preloaded_track_meta: Arc::new(RwLock::new(None)),
            last_finished_counter: Arc::new(RwLock::new(0)),
            play_generation: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            loading_inflight: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            liked_revision: Arc::new(RwLock::new(likes_rev)),
            cover_map: Arc::new(RwLock::new(HashMap::new())),
            dj_inflight: Arc::new(RwLock::new(HashSet::new())),
            active_track_req: Arc::new(RwLock::new(None)),
            next_track_req: Arc::new(RwLock::new(None)),
            neural_inflight: Arc::new(RwLock::new(None)),
            neural_ready_pair: Arc::new(RwLock::new(None)),
            last_saved_session_pos: Arc::new(RwLock::new((None, -100.0))),
        });

        // Background task 1: Handle incoming MPRIS / tray events
        let core_ev = core.clone();
        tokio::spawn(async move {
            while let Some(ev) = media_rx.recv().await {
                core_ev.handle_media_event(ev).await;
            }
        });

        // Background task 1b: Handle incoming Android Auto / iOS MediaSession commands
        core.sync_mobile_browse_tree();
        let mut mobile_rx = mobile_bridge::register_command_channel();
        let core_mob = core.clone();
        tokio::spawn(async move {
            while let Some(cmd) = mobile_rx.recv().await {
                core_mob.handle_mobile_command(cmd).await;
            }
        });

        // Background task 2: 20 Hz telemetry, MPRIS sync, gapless detection & auto-advance
        let core_tick = core.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_millis(120));
            let mut mpris_counter = 0u32;
            loop {
                interval.tick().await;
                core_tick.tick(mpris_counter % 2 == 0).await;
                mpris_counter = mpris_counter.wrapping_add(1);
            }
        });

        Ok((core, notify_rx))
    }

    pub fn cache(&self) -> &Arc<CacheStore> {
        &self.cache
    }

    /// Current music level for audio-reactive visuals.
    pub fn signal_level(&self) -> f32 {
        self.audio.signal_level()
    }

    /// Lock-free / sub-10ms audio-clock position in seconds for 60 FPS seekbar & karaoke rendering.
    pub fn live_position_secs(&self) -> f64 {
        let snap = self.audio.snapshot();
        if snap.track_id.is_some() {
            snap.position_secs
        } else {
            self.state.read().position_secs
        }
    }

    /// Persist the current playback session (track, exact timestamp, queue, active wave) atomically.
    pub fn save_session_now(&self) {
        let live_pos = self.live_position_secs();
        let (session, track_id) = {
            let st = self.state.read();
            if st.queue.is_empty() {
                return;
            }
            let tid = st.current_track.as_ref().map(|t| t.id.clone());
            let s = PlaybackSession {
                queue: st.queue.clone(),
                queue_index: st.queue_index,
                position_secs: live_pos,
                wave_active: st.wave_active,
                wave_title: st.wave_title.clone(),
                wave_seeds: st.wave_seeds.clone(),
                ai_injected_ids: st.ai_injected_ids.iter().cloned().collect(),
            };
            (s, tid)
        };
        if session.save().is_ok() {
            *self.last_saved_session_pos.write() = (track_id, live_pos);
        }
    }

    async fn restore_playback_after_auth(self: &Arc<Self>) {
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
        if let Some(cover_url) = track.cover_url(600) {
            self.request_cover(cover_url);
        }
        if let Ok((mut req, badge)) = self.resolve_track_request(&track, false).await {
            // Double-check user didn't start a different track while we were resolving
            if self.audio.snapshot().track_id.is_some() {
                return;
            }
            req.start_position_secs = pos;
            self.state.write().quality_badge = badge;
            *self.active_track_req.write() = Some(req.clone());
            self.spawn_dj_analyze(&req);
            self.audio.send(AudioCommand::LoadTrack(req));
            self.maybe_preload_next().await;
            self.push_mpris_now().await;
        }
    }

    pub fn client(&self) -> Option<YmClient> {
        self.client.read().clone()
    }

    pub fn emit(&self, n: CoreNotification) {
        let _ = self.notify_tx.send(n);
    }

    /// Authenticate with a Yandex OAuth token, validate against `account/status`, persist, and sync library.
    pub async fn login_with_token(self: &Arc<Self>, token: String) -> Result<AccountStatus> {
        let tmp = YmClient::new(token.clone(), 0)?;
        let status = tmp.account_status().await?;
        let uid = status.account.uid;
        if uid == 0 {
            anyhow::bail!("Токен недействителен (uid = 0)");
        }
        let client = tmp.with_uid(uid);
        *self.client.write() = Some(client);
        let _ = save_auth(&StoredAuth {
            token,
            uid,
            login: status.account.login.clone(),
        });
        self.state.write().account = Some(status.clone());
        self.emit(CoreNotification::AuthReady(status.clone()));

        // Kick off landing, wave settings, library & Ynison IN PARALLEL so Home renders in <300ms!
        let me1 = self.clone();
        tokio::spawn(async move {
            me1.load_landing().await;
        });
        let me2 = self.clone();
        tokio::spawn(async move {
            me2.load_wave_settings().await;
        });
        let me3 = self.clone();
        tokio::spawn(async move {
            me3.sync_library().await;
            if me3.state.read().settings.ynison_enabled {
                me3.refresh_ynison().await;
            }
        });
        let me4 = self.clone();
        tokio::spawn(async move {
            me4.restore_playback_after_auth().await;
        });

        Ok(status)
    }

    pub fn logout(&self) {
        clear_auth();
        *self.client.write() = None;
        self.audio.send(AudioCommand::Stop);
        let mut st = self.state.write();
        st.account = None;
        st.current_track = None;
        st.discord_played_track = None;
        st.is_playing = false;
        self.emit(CoreNotification::AuthRequired(None));
    }

    pub async fn sync_library(self: &Arc<Self>) {
        let Some(cli) = self.client() else { return };

        // 1. Likes (incremental by revision!)
        if let Ok(lib) = cli.get_liked_track_ids().await {
            let ids: HashSet<String> = lib.tracks.iter().map(|t| t.id.clone()).collect();
            self.state.write().liked_ids = ids;

            let old_rev = *self.liked_revision.read();
            let cached_empty = self.state.read().liked_tracks.is_empty();
            if lib.revision != old_rev || cached_empty {
                let id_list: Vec<String> = lib.tracks.iter().map(|t| t.id.clone()).collect();
                if let Ok(tracks) = cli.get_tracks(&id_list).await {
                    let _ = self.cache.save_liked_tracks(lib.revision, &tracks);
                    *self.liked_revision.write() = lib.revision;
                    self.state.write().liked_tracks = tracks;
                }
            }
        }

        // 2. Dislikes
        if let Ok(dis) = cli.get_disliked_track_ids().await {
            self.state.write().disliked_ids = dis.tracks.into_iter().map(|t| t.id).collect();
        }

        // 3. Playlists (own + liked editorial/yearly/other playlists like "Мой 2026", "Мой 2025", etc.)
        {
            let mut merged = Vec::new();
            let mut seen = HashSet::new();
            if let Ok(own) = cli.get_playlists().await {
                for pl in own {
                    if seen.insert((pl.owner_uid(), pl.kind)) {
                        merged.push(pl);
                    }
                }
            }
            if let Ok(liked_pls) = cli.get_liked_playlists().await {
                for pl in liked_pls {
                    if seen.insert((pl.owner_uid(), pl.kind)) {
                        merged.push(pl);
                    }
                }
            }
            if !merged.is_empty() {
                let _ = self.cache.save_playlists(&merged);
                self.state.write().playlists = merged;
            }
        }

        // 4. Liked albums & artists
        if let Ok(albums) = cli.get_liked_albums().await {
            self.state.write().liked_albums = albums;
        }
        if let Ok(artists) = cli.get_liked_artists().await {
            self.state.write().liked_artists = artists;
        }

        self.sync_mobile_browse_tree();
        self.emit(CoreNotification::LibraryUpdated);
    }

    pub async fn load_landing(self: &Arc<Self>) {
        let Some(cli) = self.client() else { return };
        match cli.get_landing().await {
            Ok(resp) => self.emit(CoreNotification::LandingLoaded(resp)),
            Err(e) => tracing::warn!("Landing load failed: {e:#}"),
        }
    }

    pub async fn load_wave_settings(self: &Arc<Self>) {
        let Some(cli) = self.client() else { return };
        if let Ok(ws) = cli.rotor_wave_settings().await {
            self.emit(CoreNotification::WaveSettingsLoaded(ws));
        }
    }

    pub async fn search(self: &Arc<Self>, query: String, kind: String) {
        let Some(cli) = self.client() else { return };
        if query.trim().is_empty() {
            return;
        }
        match cli.search(query.trim(), &kind, 0).await {
            Ok(res) => self.emit(CoreNotification::SearchLoaded(res)),
            Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка поиска: {e}"))),
        }
    }

    pub async fn load_artist(self: &Arc<Self>, artist_id: String) {
        let Some(cli) = self.client() else { return };
        match cli.get_artist_brief(&artist_id).await {
            Ok(info) => self.emit(CoreNotification::ArtistLoaded(info)),
            Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка артиста: {e}"))),
        }
    }

    pub async fn load_album(self: &Arc<Self>, album_id: String) {
        let Some(cli) = self.client() else { return };
        match cli.get_album_with_tracks(&album_id).await {
            Ok(alb) => self.emit(CoreNotification::AlbumLoaded(alb)),
            Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка альбома: {e}"))),
        }
    }

    pub async fn load_playlist(self: &Arc<Self>, owner_uid: u64, kind: u64) {
        let Some(cli) = self.client() else { return };
        match cli.get_playlist(owner_uid, kind).await {
            Ok(pl) => self.emit(CoreNotification::PlaylistLoaded(pl)),
            Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка плейлиста: {e}"))),
        }
    }

    pub async fn load_lyrics(self: &Arc<Self>, track_id: String) {
        let Some(cli) = self.client() else { return };
        match cli.get_lyrics(&track_id).await {
            Ok(lyr) => self.emit(CoreNotification::LyricsLoaded(lyr)),
            Err(e) => self.emit(CoreNotification::LyricsFailed(e.to_string())),
        }
    }

    pub async fn create_playlist(self: &Arc<Self>, title: String) {
        let Some(cli) = self.client() else { return };
        if title.trim().is_empty() {
            return;
        }
        match cli.create_playlist(title.trim(), "private").await {
            Ok(pl) => {
                self.emit(CoreNotification::Toast(format!("Плейлист «{}» создан", pl.title)));
                self.sync_library().await;
            }
            Err(e) => self.emit(CoreNotification::Toast(format!("Не удалось создать плейлист: {e}"))),
        }
    }

    pub async fn rename_playlist(self: &Arc<Self>, kind: u64, new_title: String) {
        let Some(cli) = self.client() else { return };
        match cli.rename_playlist(kind, new_title.trim()).await {
            Ok(pl) => {
                self.emit(CoreNotification::Toast(format!("Переименовано в «{}»", pl.title)));
                self.sync_library().await;
                self.emit(CoreNotification::PlaylistLoaded(pl));
            }
            Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка переименования: {e}"))),
        }
    }

    pub async fn delete_playlist(self: &Arc<Self>, kind: u64) {
        let Some(cli) = self.client() else { return };
        match cli.delete_playlist(kind).await {
            Ok(()) => {
                self.emit(CoreNotification::Toast("Плейлист удалён".into()));
                self.sync_library().await;
            }
            Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка удаления: {e}"))),
        }
    }

    pub async fn add_track_to_playlist(self: &Arc<Self>, kind: u64, track: Track) {
        let Some(cli) = self.client() else { return };
        let owner_uid = cli.uid();
        match cli.get_playlist(owner_uid, kind).await {
            Ok(pl) => {
                match cli
                    .playlist_add_track(kind, pl.revision, &track.id, track.album_id())
                    .await
                {
                    Ok(updated) => {
                        self.emit(CoreNotification::Toast(format!(
                            "Добавлено в «{}»",
                            updated.title
                        )));
                        self.sync_library().await;
                    }
                    Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка добавления: {e}"))),
                }
            }
            Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка плейлиста: {e}"))),
        }
    }

    pub async fn remove_track_from_playlist(self: &Arc<Self>, kind: u64, index: usize) {
        let Some(cli) = self.client() else { return };
        let owner_uid = cli.uid();
        if let Ok(pl) = cli.get_playlist(owner_uid, kind).await {
            match cli.playlist_remove_track(kind, pl.revision, index).await {
                Ok(updated) => {
                    self.emit(CoreNotification::Toast("Трек удалён из плейлиста".into()));
                    self.emit(CoreNotification::PlaylistLoaded(updated));
                    self.sync_library().await;
                }
                Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка удаления: {e}"))),
            }
        }
    }

    /// Start Rotor v2 ("My Vibe" or Vibe by track/artist/playlist/mood seeds).
    pub async fn start_wave(self: &Arc<Self>, seeds: Vec<String>, title: String) {
        let Some(cli) = self.client() else {
            self.emit(CoreNotification::Toast("Сначала войди в аккаунт".into()));
            return;
        };
        match cli.rotor_session_new(seeds.clone()).await {
            Ok(resp) => {
                let tracks: Vec<Track> = resp.sequence.into_iter().map(|s| s.track).collect();
                if tracks.is_empty() {
                    self.emit(CoreNotification::Toast("Волна не вернула треки".into()));
                    return;
                }
                let wave_name = resp
                    .wave
                    .as_ref()
                    .map(|w| w.name.clone())
                    .filter(|n| !n.is_empty())
                    .unwrap_or(title);
                let sid = resp.radio_session_id.clone();
                let bid = resp.batch_id.clone();

                *self.rotor.write() = Some(RotorState {
                    session_id: sid.clone(),
                    batch_id: bid.clone(),
                    refilling: false,
                });
                {
                    let mut st = self.state.write();
                    st.wave_active = true;
                    st.wave_title = wave_name;
                    st.wave_seeds = seeds;
                }
                let cli_fb = cli.clone();
                tokio::spawn(async move {
                    let _ = cli_fb
                        .rotor_session_feedback(&sid, "radioStarted", None, None, bid.as_deref())
                        .await;
                });

                self.play_queue(tracks, 0, true).await;
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!("Ошибка запуска Волны: {e}")));
            }
        }
    }

    /// Play a list of tracks starting at `start_index`.
    pub async fn play_queue(
        self: &Arc<Self>,
        tracks: Vec<Track>,
        start_index: usize,
        keep_rotor: bool,
    ) {
        if tracks.is_empty() {
            return;
        }
        if !keep_rotor {
            *self.rotor.write() = None;
            let mut st = self.state.write();
            st.wave_active = false;
            st.wave_title.clear();
            st.ai_injected_ids.clear();
        }
        let idx = start_index.min(tracks.len() - 1);
        let (need_shuffle, need_smart_shuffle) = {
            let mut st = self.state.write();
            st.queue = tracks;
            if st.shuffle && !keep_rotor && st.queue.len() > 2 {
                // Keep chosen track at front (index 0) and shuffle the rest so Queue view matches play order
                st.queue.swap(0, idx);
                st.queue_index = 0;
                (true, st.smart_shuffle)
            } else {
                st.queue_index = idx;
                (false, false)
            }
        };
        if need_shuffle {
            self.shuffle_upcoming_queue();
        }
        self.play_current_index(true).await;
        self.sync_mobile_browse_tree();
        if need_smart_shuffle {
            let me = self.clone();
            tokio::spawn(async move {
                me.inject_smart_shuffle_tracks(None).await;
            });
        }
    }

    pub fn enqueue_next(&self, track: Track) {
        let mut st = self.state.write();
        if st.queue.is_empty() {
            st.queue.push(track);
            st.queue_index = 0;
        } else {
            let pos = (st.queue_index + 1).min(st.queue.len());
            st.queue.insert(pos, track);
        }
        self.emit(CoreNotification::Toast("Добавлено следующим в очередь".into()));
    }

    pub fn enqueue_tail(&self, track: Track) {
        self.state.write().queue.push(track);
        self.emit(CoreNotification::Toast("Добавлено в конец очереди".into()));
    }

    fn clear_preload_sync(&self) {
        *self.preloaded_track_id.write() = None;
        *self.preloaded_track_meta.write() = None;
        *self.next_track_req.write() = None;
        *self.neural_ready_pair.write() = None;
        *self.neural_inflight.write() = None;
        self.audio.send(AudioCommand::ClearPreload);
    }

    pub fn remove_from_queue(&self, index: usize) {
        let mut need_clear = false;
        {
            let mut st = self.state.write();
            if index < st.queue.len() && index != st.queue_index {
                let was_next = index == st.queue_index + 1;
                st.queue.remove(index);
                if index < st.queue_index {
                    st.queue_index -= 1;
                }
                if was_next {
                    need_clear = true;
                }
            }
        }
        if need_clear {
            self.clear_preload_sync();
        }
    }

    pub fn clear_upcoming_queue(&self) {
        {
            let mut st = self.state.write();
            if st.queue.is_empty() {
                return;
            }
            let cur = st.queue_index.min(st.queue.len() - 1);
            st.queue.truncate(cur + 1);
        }
        self.clear_preload_sync();
    }

    pub async fn jump_to_queue_index(self: &Arc<Self>, index: usize) {
        let len = self.state.read().queue.len();
        if index < len {
            self.state.write().queue_index = index;
            self.play_current_index(true).await;
        self.sync_mobile_browse_tree();
        }
    }

    async fn resolve_track_request(&self, track: &Track, start_playing: bool) -> Result<(PlayTrackRequest, String)> {
        let cached_dj = self.state.read().dj_analyses.get(&track.id).cloned();
        // 1. Offline local file takes priority — zero network, instant play!
        if let Some(off) = self.cache.get_offline_track(&track.id) {
            let badge = format!("OFFLINE {}", off.codec.to_uppercase());
            return Ok((
                PlayTrackRequest {
                    track_id: track.id.clone(),
                    media: TrackMediaInput::LocalFile {
                        path: off.file_path,
                        codec_hint: Some(off.codec),
                    },
                    duration_ms: track.duration_ms,
                    r128_lufs: track.r128.as_ref().map(|r| r.i),
                    r128_peak: track.r128.as_ref().map(|r| r.tp),
                    start_playing,
                    start_position_secs: 0.0,
                    dj_analysis: cached_dj,
                },
                badge,
            ));
        }

        let cli = self
            .client()
            .ok_or_else(|| anyhow::anyhow!("Не авторизован"))?;
        let quality = self.state.read().settings.quality;
        let info = cli.get_file_info(&track.id, quality).await?;
        let url = info
            .best_url()
            .ok_or_else(|| anyhow::anyhow!("Пустой URL аудиопотока"))?
            .to_string();
        let badge = info.badge();
        let key_hex = if info.transport == "encraw" {
            info.key.clone()
        } else {
            None
        };
        Ok((
            PlayTrackRequest {
                track_id: track.id.clone(),
                media: TrackMediaInput::EncrawUrl {
                    url,
                    key_hex,
                    codec_hint: Some(info.codec.clone()),
                },
                duration_ms: track.duration_ms,
                r128_lufs: track.r128.as_ref().map(|r| r.i),
                r128_peak: track.r128.as_ref().map(|r| r.tp),
                start_playing,
                start_position_secs: 0.0,
                dj_analysis: cached_dj,
            },
            badge,
        ))
    }

    fn spawn_dj_analyze(self: &Arc<Self>, req: &PlayTrackRequest) {
        if !self.state.read().dj_enabled {
            return;
        }
        if req.dj_analysis.is_some()
            || self.state.read().dj_analyses.contains_key(&req.track_id)
        {
            return;
        }
        {
            let mut inf = self.dj_inflight.write();
            if !inf.insert(req.track_id.clone()) {
                return;
            }
        }
        let me = self.clone();
        let tid = req.track_id.clone();
        let media = req.media.clone();
        let dur_ms = req.duration_ms;
        tokio::spawn(async move {
            let tid_inner = tid.clone();
            let res = tokio::task::spawn_blocking(move || {
                let r = analyze_track_media(&media, dur_ms);
                trim_process_heap();
                r
            })
            .await;
            me.dj_inflight.write().remove(&tid_inner);
            if let Ok(Ok(analysis)) = res {
                {
                    let mut st = me.state.write();
                    // Keep DJ analysis cache bounded so RAM stays lean
                    if st.dj_analyses.len() >= 64 {
                        st.dj_analyses.clear();
                    }
                    st.dj_analyses.insert(tid_inner.clone(), analysis.clone());
                }
                me.audio.send(AudioCommand::UpdateTrackDjAnalysis {
                    track_id: tid_inner,
                    analysis,
                });
                // Once BPM/beat-grid is ready, immediately pre-render the Neural 4-Stem transition!
                me.maybe_spawn_neural_dj_render(None);
            }
        });
    }

    /// Background pre-renderer for the REAL HTDemucs 4-Stem + Signalsmith Stretch AI DJ engine!
    /// Separates the transition windows of Deck A and Deck B into 4 stems (`vocals`, `drums`, `bass`, `other`),
    /// locks beat grids, prevents vocal clash, and arms the pre-rendered PCM inside `AudioEngine`.
    fn maybe_spawn_neural_dj_render(self: &Arc<Self>, forced_trigger_secs: Option<f64>) {
        let (enabled, style, set_mode, transition_secs, beatmatch, norm_enabled) = {
            let st = self.state.read();
            (
                st.dj_enabled,
                st.dj_style,
                st.dj_set_mode,
                st.dj_transition_secs,
                st.dj_beatmatch,
                st.settings.normalization,
            )
        };
        if !enabled && forced_trigger_secs.is_none() {
            return;
        }

        let Some(req_a) = self.active_track_req.read().clone() else {
            return;
        };
        let Some(req_b) = self.next_track_req.read().clone() else {
            return;
        };
        if req_a.track_id == req_b.track_id {
            return;
        }

        let pair = (req_a.track_id.clone(), req_b.track_id.clone());

        if forced_trigger_secs.is_none() {
            // Wait if BPM analysis for A or B is currently running (it will re-trigger us in ~120ms!)
            {
                let inf = self.dj_inflight.read();
                if inf.contains(&req_a.track_id) || inf.contains(&req_b.track_id) {
                    return;
                }
            }
            if self.neural_ready_pair.read().as_ref() == Some(&pair) {
                return;
            }
            if self.neural_inflight.read().as_ref() == Some(&pair) {
                return;
            }
        }

        *self.neural_inflight.write() = Some(pair.clone());
        if forced_trigger_secs.is_some() {
            *self.neural_ready_pair.write() = None;
        }

        let analysis_a = self.state.read().dj_analyses.get(&req_a.track_id).cloned();
        let analysis_b = self.state.read().dj_analyses.get(&req_b.track_id).cloned();
        let gain_a = if norm_enabled {
            match (req_a.r128_lufs, req_a.r128_peak) {
                (Some(i), Some(tp)) => r128_gain(i, tp),
                _ => 1.0,
            }
        } else {
            1.0
        };
        let gain_b = if norm_enabled {
            match (req_b.r128_lufs, req_b.r128_peak) {
                (Some(i), Some(tp)) => r128_gain(i, tp),
                _ => 1.0,
            }
        } else {
            1.0
        };

        let me = self.clone();
        tokio::spawn(async move {
            let pair_for_task = pair.clone();
            let job = NeuralWorkerJob {
                from_track_id: req_a.track_id.clone(),
                media_a: req_a.media.clone(),
                dur_a_ms: req_a.duration_ms,
                gain_a,
                analysis_a,
                to_track_id: req_b.track_id.clone(),
                media_b: req_b.media.clone(),
                dur_b_ms: req_b.duration_ms,
                gain_b,
                analysis_b,
                set_mode,
                style,
                transition_secs,
                beatmatch,
                forced_trigger_secs,
            };

            let me_status = me.clone();
            let res = tokio::task::spawn_blocking(move || -> anyhow::Result<ym_audio::PreRenderedTransition> {
                use std::io::BufRead;
                let exe = std::env::current_exe()?;
                let uid = Uuid::new_v4();
                let tmp = std::env::temp_dir();
                let job_path = tmp.join(format!("ym-dj-job-{uid}.json"));
                let out_path = tmp.join(format!("ym-dj-out-{uid}.bin"));
                std::fs::write(&job_path, serde_json::to_vec(&job)?)?;

                let mut cmd = std::process::Command::new(&exe);
                cmd.arg("--neural-dj-worker")
                    .arg(&job_path)
                    .arg(&out_path)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::piped());
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
                }

                let mut child = cmd.spawn()?;
                if let Some(stderr) = child.stderr.take() {
                    let reader = std::io::BufReader::new(stderr);
                    for line in reader.lines().map_while(Result::ok) {
                        if let Some(msg) = line.strip_prefix("STATUS:") {
                            me_status.state.write().dj_neural_status = msg.to_string();
                        }
                    }
                }
                let status = child.wait()?;
                let _ = std::fs::remove_file(&job_path);
                if !status.success() {
                    let _ = std::fs::remove_file(&out_path);
                    anyhow::bail!("AI worker exited with {status}");
                }
                let tr = read_transition_file(&out_path)?;
                let _ = std::fs::remove_file(&out_path);
                Ok(tr)
            })
            .await;

            // Clear inflight marker if it's still ours
            {
                let mut inf = me.neural_inflight.write();
                if inf.as_ref() == Some(&pair_for_task) {
                    *inf = None;
                }
            }

            match res {
                Ok(Ok(transition)) => {
                    // Verify active + next haven't changed while HTDemucs was rendering!
                    let still_current = me
                        .active_track_req
                        .read()
                        .as_ref()
                        .map(|r| r.track_id == pair_for_task.0)
                        .unwrap_or(false)
                        && me
                            .next_track_req
                            .read()
                            .as_ref()
                            .map(|r| r.track_id == pair_for_task.1)
                            .unwrap_or(false);
                    if still_current {
                        *me.neural_ready_pair.write() = Some(pair_for_task);
                        me.audio
                            .send(AudioCommand::SetPreRenderedTransition(transition));
                    }
                }
                Ok(Err(e)) => {
                    tracing::warn!("Neural 4-stem DJ render skipped (using clean DSP fallback): {e:#}");
                    me.state.write().dj_neural_status = format!("DSP-резерв ({e})");
                }
                Err(e) => {
                    tracing::warn!("Neural DJ task join error: {e}");
                }
            }
        });
    }

    async fn play_current_index(self: &Arc<Self>, start_playing: bool) {
        let my_gen = self
            .play_generation
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1;
        let (target_idx, track) = {
            let st = self.state.read();
            (st.queue_index, st.queue.get(st.queue_index).cloned())
        };
        let Some(track) = track else { return };

        // Mark an async track load in-flight so tick()'s safety-net NEVER rewinds queue_index
        // back to the previous track while resolve_track_request() is awaiting network!
        struct LoadGuard(Arc<std::sync::atomic::AtomicUsize>);
        impl Drop for LoadGuard {
            fn drop(&mut self) {
                self.0.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
            }
        }
        self.loading_inflight
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        let _load_guard = LoadGuard(self.loading_inflight.clone());

        // Scrobble previous track if any
        self.report_previous_play(false).await;
        if self.play_generation.load(std::sync::atomic::Ordering::Acquire) != my_gen {
            return;
        }

        *self.play_session_id.write() = Uuid::new_v4().to_string();
        self.clear_preload_sync();

        {
            let mut st = self.state.write();
            st.queue_index = target_idx.min(st.queue.len().saturating_sub(1));
            st.current_track = Some(track.clone());
            st.is_buffering = true;
            st.position_secs = 0.0;
            st.duration_secs = track.duration_secs();
            st.last_error = None;
            st.current_cover_path = track
                .cover_url(600)
                .and_then(|u| self.cover_map.read().get(&u).cloned());
        }

        // Cache cover in background (for GUI + local file:// MPRIS artUrl)
        if let Some(cover_url) = track.cover_url(600) {
            self.request_cover(cover_url);
        }

        // Record local history
        let _ = self.cache.record_history(&track);
        self.state.write().history_tracks = self.cache.load_history(100);

        match self.resolve_track_request(&track, start_playing).await {
            Ok((req, badge)) => {
                // Drop stale async load if the user already skipped to another track!
                if self.play_generation.load(std::sync::atomic::Ordering::Acquire) != my_gen {
                    return;
                }
                {
                    let mut st = self.state.write();
                    st.queue_index = target_idx.min(st.queue.len().saturating_sub(1));
                    st.current_track = Some(track.clone());
                    st.quality_badge = badge;
                    st.dj_neural_status.clear();
                }
                *self.active_track_req.write() = Some(req.clone());
                *self.next_track_req.write() = None;
                *self.neural_ready_pair.write() = None;
                *self.neural_inflight.write() = None;
                self.spawn_dj_analyze(&req);
                self.audio.send(AudioCommand::LoadTrack(req));
                self.save_session_now();
                self.send_rotor_feedback("trackStarted", &track.id, None);
                self.push_mpris_now().await;
                self.maybe_refill_rotor().await;
                self.maybe_preload_next().await;
            }
            Err(e) => {
                if self.play_generation.load(std::sync::atomic::Ordering::Acquire) != my_gen {
                    return;
                }
                let msg = format!("Не удалось загрузить «{}»: {e}", track.title);
                tracing::error!("{msg}");
                {
                    let mut st = self.state.write();
                    st.is_buffering = false;
                    st.is_playing = false;
                    st.last_error = Some(msg.clone());
                }
                self.emit(CoreNotification::Toast(msg));
            }
        }
    }

    async fn maybe_preload_next(self: &Arc<Self>) {
        let next_track = {
            let st = self.state.read();
            let cur_id = st.current_track.as_ref().map(|t| t.id.as_str());
            if st.repeat == RepeatMode::Track {
                st.queue.get(st.queue_index).cloned()
            } else if st.queue_index + 1 < st.queue.len() {
                st.queue
                    .get(st.queue_index + 1)
                    .filter(|t| cur_id != Some(t.id.as_str()))
                    .cloned()
            } else if st.repeat == RepeatMode::Playlist && !st.queue.is_empty() {
                st.queue
                    .first()
                    .filter(|t| st.queue.len() == 1 || cur_id != Some(t.id.as_str()))
                    .cloned()
            } else {
                None
            }
        };
        let Some(next) = next_track else {
            self.clear_preload_sync();
            return;
        };
        if self.preloaded_track_id.read().as_deref() == Some(next.id.as_str()) {
            return;
        }
        *self.preloaded_track_id.write() = Some(next.id.clone());
        *self.preloaded_track_meta.write() = Some(next.clone());
        if let Some(u) = next.cover_url(200) {
            self.request_cover(u);
        }

        let expected_id = next.id.clone();
        let me = self.clone();
        tokio::spawn(async move {
            if let Ok((req, _)) = me.resolve_track_request(&next, true).await {
                // Drop stale async preload if repeat mode or queue changed while resolving!
                if me.preloaded_track_id.read().as_deref() != Some(expected_id.as_str()) {
                    return;
                }
                *me.next_track_req.write() = Some(req.clone());
                *me.neural_ready_pair.write() = None;
                me.spawn_dj_analyze(&req);
                me.audio.send(AudioCommand::PreloadNext(req));
                me.maybe_spawn_neural_dj_render(None);
            }
        });
    }

    async fn maybe_refill_rotor(self: &Arc<Self>) {
        let should_refill = {
            let st = self.state.read();
            let remaining = st.queue.len().saturating_sub(st.queue_index + 1);
            st.wave_active && remaining <= 2
        };
        if !should_refill {
            return;
        }
        let (sid, queue_ids) = {
            let mut rg = self.rotor.write();
            let Some(ref mut r) = *rg else { return };
            if r.refilling {
                return;
            }
            r.refilling = true;
            let st = self.state.read();
            let ids: Vec<String> = st
                .queue
                .iter()
                .rev()
                .take(10)
                .map(|t| t.id.clone())
                .collect();
            (r.session_id.clone(), ids)
        };
        let Some(cli) = self.client() else { return };
        let me = self.clone();
        tokio::spawn(async move {
            match cli.rotor_session_tracks(&sid, &queue_ids).await {
                Ok(resp) => {
                    let mut st = me.state.write();
                    for item in resp.sequence {
                        st.queue.push(item.track);
                    }
                    if let Some(ref mut r) = *me.rotor.write() {
                        if let Some(bid) = resp.batch_id {
                            r.batch_id = Some(bid);
                        }
                        r.refilling = false;
                    }
                }
                Err(e) => {
                    tracing::warn!("Rotor refill error: {e:#}");
                    if let Some(ref mut r) = *me.rotor.write() {
                        r.refilling = false;
                    }
                }
            }
        });
    }

    fn send_rotor_feedback(&self, event_type: &str, track_id: &str, played_secs: Option<f64>) {
        let Some(cli) = self.client() else { return };
        let info = self
            .rotor
            .read()
            .as_ref()
            .map(|r| (r.session_id.clone(), r.batch_id.clone()));
        let Some((sid, bid)) = info else { return };
        let ev = event_type.to_string();
        let tid = track_id.to_string();
        tokio::spawn(async move {
            let _ = cli
                .rotor_session_feedback(&sid, &ev, Some(&tid), played_secs, bid.as_deref())
                .await;
        });
    }

    async fn report_previous_play(&self, finished: bool) {
        let Some(cli) = self.client() else { return };
        let (track, pos, wave) = {
            let st = self.state.read();
            (st.current_track.clone(), st.position_secs, st.wave_active)
        };
        let Some(track) = track else { return };
        if pos < 3.0 {
            return;
        }
        let pid = self.play_session_id.read().clone();
        let from = if wave { "desktop_win-radio" } else { "desktop_win-own_playlists" };
        if wave {
            self.send_rotor_feedback(
                if finished { "trackFinished" } else { "skip" },
                &track.id,
                Some(pos),
            );
        }
        tokio::spawn(async move {
            let _ = cli.send_play_audio(&track, &pid, from, pos, pos).await;
        });
    }

    pub fn play(self: &Arc<Self>) {
        if self.audio.snapshot().track_id.is_none() && self.state.read().current_track.is_some() {
            // Restored session hasn't loaded into the audio engine yet — load & play from saved timestamp!
            let me = self.clone();
            tokio::spawn(async move {
                let (track, pos) = {
                    let st = me.state.read();
                    (st.current_track.clone(), st.position_secs)
                };
                if let Some(tr) = track {
                    if let Ok((mut req, badge)) = me.resolve_track_request(&tr, true).await {
                        req.start_position_secs = pos;
                        me.state.write().quality_badge = badge;
                        *me.active_track_req.write() = Some(req.clone());
                        me.spawn_dj_analyze(&req);
                        me.audio.send(AudioCommand::LoadTrack(req));
                        me.maybe_preload_next().await;
                    }
                }
            });
            return;
        }
        self.audio.send(AudioCommand::SetPlaying(true));
        self.state.write().is_playing = true;
    }

    pub fn pause(&self) {
        self.audio.send(AudioCommand::SetPlaying(false));
        self.state.write().is_playing = false;
        self.save_session_now();
    }

    pub fn toggle_play_pause(self: &Arc<Self>) {
        let playing = self.state.read().is_playing;
        if playing {
            self.pause();
        } else {
            self.play();
        }
    }

    pub fn stop(&self) {
        self.audio.send(AudioCommand::Stop);
        let mut st = self.state.write();
        st.is_playing = false;
        st.discord_played_track = None;
        st.position_secs = 0.0;
    }

    pub async fn seek_secs(&self, secs: f64) {
        let dur = self.state.read().duration_secs;
        let clamped = if dur > 0.0 {
            secs.clamp(0.0, dur)
        } else {
            secs.max(0.0)
        };
        self.audio.send(AudioCommand::SeekSecs(clamped));
        self.state.write().position_secs = clamped;
        self.save_session_now();
        self.os_media
            .emit_seeked((clamped * 1_000_000.0) as i64)
            .await;
    }

    pub async fn next_track(self: &Arc<Self>) {
        let next_idx = {
            let st = self.state.read();
            if st.queue.is_empty() {
                None
            } else if st.queue_index + 1 < st.queue.len() {
                Some(st.queue_index + 1)
            } else if st.repeat == RepeatMode::Playlist {
                Some(0)
            } else {
                None
            }
        };
        if let Some(idx) = next_idx {
            self.state.write().queue_index = idx;
            self.play_current_index(true).await;
        self.sync_mobile_browse_tree();
        } else {
            self.pause();
        }
    }

    pub async fn prev_track(self: &Arc<Self>) {
        let pos = self.state.read().position_secs;
        if pos > 4.0 {
            self.seek_secs(0.0).await;
            return;
        }
        let prev_idx = {
            let st = self.state.read();
            if st.queue.is_empty() {
                None
            } else if st.queue_index > 0 {
                Some(st.queue_index - 1)
            } else if st.repeat == RepeatMode::Playlist {
                Some(st.queue.len() - 1)
            } else {
                Some(0)
            }
        };
        if let Some(idx) = prev_idx {
            self.state.write().queue_index = idx;
            self.play_current_index(true).await;
        self.sync_mobile_browse_tree();
        }
    }

    pub fn set_volume(&self, v: f32) {
        let v = v.clamp(0.0, 1.0);
        self.audio.send(AudioCommand::SetVolume(v));
        let mut st = self.state.write();
        st.volume = v;
        if v > 0.0 && st.muted {
            st.muted = false;
            self.audio.send(AudioCommand::SetMuted(false));
        }
        st.settings.volume = v;
        st.settings.muted = st.muted;
        let _ = st.settings.save();
    }

    pub fn toggle_mute(&self) {
        let mut st = self.state.write();
        st.muted = !st.muted;
        self.audio.send(AudioCommand::SetMuted(st.muted));
        st.settings.muted = st.muted;
        let _ = st.settings.save();
    }

    pub fn set_shuffle(&self, val: bool) {
        let mut st = self.state.write();
        st.shuffle = val;
        if !val {
            st.smart_shuffle = false;
            st.settings.smart_shuffle = false;
        }
        st.settings.shuffle = val;
        let _ = st.settings.save();
    }

    /// Spotify-style 3-mode Shuffle cycle: Off -> Shuffle -> Smart Shuffle (AI) -> Off.
    pub async fn cycle_shuffle_mode(self: &Arc<Self>, seed_hint: Option<String>) {
        let next_mode = {
            let st = self.state.read();
            if !st.shuffle && !st.smart_shuffle {
                1u8 // Regular Shuffle
            } else if st.shuffle && !st.smart_shuffle {
                2u8 // Smart Shuffle (AI)
            } else {
                0u8 // Off
            }
        };

        match next_mode {
            1 => {
                {
                    let mut st = self.state.write();
                    st.shuffle = true;
                    st.smart_shuffle = false;
                    st.settings.shuffle = true;
                    st.settings.smart_shuffle = false;
                    let _ = st.settings.save();
                }
                self.shuffle_upcoming_queue();
                self.emit(CoreNotification::Toast("Перемешивание включено".into()));
            }
            2 => {
                {
                    let mut st = self.state.write();
                    st.shuffle = true;
                    st.smart_shuffle = true;
                    st.settings.shuffle = true;
                    st.settings.smart_shuffle = true;
                    let _ = st.settings.save();
                }
                self.emit(CoreNotification::Toast(
                    "Умный шафл ✦ — подбираю подходящие треки...".into(),
                ));
                self.inject_smart_shuffle_tracks(seed_hint).await;
            }
            _ => {
                {
                    let mut st = self.state.write();
                    st.shuffle = false;
                    st.smart_shuffle = false;
                    st.settings.shuffle = false;
                    st.settings.smart_shuffle = false;
                    let cur_idx = st.queue_index;
                    let injected = st.ai_injected_ids.clone();
                    if !injected.is_empty() && cur_idx + 1 < st.queue.len() {
                        let tail: Vec<Track> = st
                            .queue
                            .drain((cur_idx + 1)..)
                            .filter(|t| !injected.contains(&t.id))
                            .collect();
                        st.queue.extend(tail);
                    }
                    st.ai_injected_ids.clear();
                    let _ = st.settings.save();
                }
                self.clear_preload_sync();
                self.maybe_preload_next().await;
                self.emit(CoreNotification::Toast("Перемешивание выключено".into()));
            }
        }
    }

    fn shuffle_upcoming_queue(&self) {
        let mut st = self.state.write();
        let start = st.queue_index + 1;
        if start + 1 >= st.queue.len() {
            return;
        }
        let mut x = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(42);
        let len = st.queue.len();
        for i in (start + 1..len).rev() {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let j = start + (x as usize) % (i - start + 1);
            st.queue.swap(i, j);
        }
    }

    fn track_dedup_key(t: &Track) -> (String, String) {
        let title = t.title.trim().to_lowercase();
        let artist = t.artist_names().trim().to_lowercase();
        (title, artist)
    }

    /// Fetch AI recommendations from Yandex Rotor seeded across the ENTIRE queue/playlist and
    /// interleave them evenly throughout the whole upcoming queue (zero duplicates, zero clumping!).
    pub async fn inject_smart_shuffle_tracks(self: &Arc<Self>, seed_hint: Option<String>) {
        let Some(cli) = self.client() else { return };

        let (
            mut existing_ids,
            mut existing_keys,
            disliked,
            seed_groups,
            target_total_ai,
            existing_ai_upcoming,
            user_upcoming_count,
        ) = {
            let st = self.state.read();
            let cur_idx = st.queue_index.min(st.queue.len().saturating_sub(1));
            let existing_ids: HashSet<String> = st.queue.iter().map(|t| t.id.clone()).collect();
            let existing_keys: HashSet<(String, String)> =
                st.queue.iter().map(Self::track_dedup_key).collect();
            let disliked = st.disliked_ids.clone();

            let upcoming_slice = if cur_idx + 1 < st.queue.len() {
                &st.queue[(cur_idx + 1)..]
            } else {
                &[]
            };
            let user_upcoming: Vec<&Track> = upcoming_slice
                .iter()
                .filter(|t| !st.ai_injected_ids.contains(&t.id))
                .collect();
            let existing_ai_upcoming = upcoming_slice.len().saturating_sub(user_upcoming.len());
            let user_upcoming_count = user_upcoming.len();

            // Aim for ~1 AI track per 3 user tracks across the ENTIRE queue (e.g. ~200+ for 800-track queue!)
            let target_total_ai = if user_upcoming_count == 0 {
                24usize
            } else {
                (user_upcoming_count / 3).clamp(16, 220)
            };

            // Build diverse seed groups sampled across the ENTIRE queue so recommendations cover the whole playlist
            let mut seed_groups: Vec<Vec<String>> = Vec::new();
            if let Some(hint) = seed_hint {
                seed_groups.push(vec![hint]);
            }
            if let Some(ref cur) = st.current_track {
                seed_groups.push(vec![format!("track:{}", cur.id)]);
            }
            if !user_upcoming.is_empty() {
                let sample_count = (target_total_ai / 14).clamp(4, 10);
                let step = (user_upcoming.len() / sample_count).max(1);
                let mut used_seed_ids = HashSet::new();
                for tr in user_upcoming.iter().step_by(step).take(sample_count) {
                    if used_seed_ids.insert(tr.id.clone()) {
                        seed_groups.push(vec![format!("track:{}", tr.id)]);
                    }
                }
            }
            if seed_groups.is_empty() {
                seed_groups.push(vec!["user:onyourwave".into()]);
            }

            (
                existing_ids,
                existing_keys,
                disliked,
                seed_groups,
                target_total_ai,
                existing_ai_upcoming,
                user_upcoming_count,
            )
        };

        // How many NEW unique AI tracks do we need to cover the entire queue?
        let needed_new = if existing_ai_upcoming < target_total_ai {
            (target_total_ai - existing_ai_upcoming).max(16)
        } else {
            // User explicitly clicked +AI again on a filled queue — fetch a fresh wave (~24 tracks)
            24
        };

        if user_upcoming_count > 40 {
            self.emit(CoreNotification::Toast(format!(
                "Умный шафл ✦: подбираю ~{needed_new} AI-треков на всю очередь ({user_upcoming_count})..."
            )));
        }

        // Run Rotor seed sessions in parallel batches so even 200+ tracks load in ~1–2 seconds!
        let pages_per_seed: usize = if needed_new > 80 { 4 } else if needed_new > 30 { 3 } else { 2 };
        let mut handles = Vec::with_capacity(seed_groups.len());
        for seeds in seed_groups {
            let cli_c = cli.clone();
            handles.push(tokio::spawn(async move {
                let mut batch = Vec::new();
                let resp = match cli_c.rotor_session_new(seeds.clone()).await {
                    Ok(r) => r,
                    Err(_) => return batch,
                };
                let sid = resp.radio_session_id;
                let mut seen_local: Vec<String> = Vec::new();
                for item in resp.sequence {
                    seen_local.push(item.track.id.clone());
                    batch.push(item.track);
                }
                for _ in 0..pages_per_seed {
                    let qids: Vec<String> =
                        seen_local.iter().rev().take(12).cloned().collect();
                    match cli_c.rotor_session_tracks(&sid, &qids).await {
                        Ok(more) => {
                            if more.sequence.is_empty() {
                                break;
                            }
                            for item in more.sequence {
                                seen_local.push(item.track.id.clone());
                                batch.push(item.track);
                            }
                        }
                        Err(_) => break,
                    }
                }
                batch
            }));
        }

        let mut candidates: Vec<Track> = Vec::with_capacity(needed_new);
        for h in handles {
            if let Ok(tracks) = h.await {
                for tr in tracks {
                    if candidates.len() >= needed_new {
                        break;
                    }
                    let key = Self::track_dedup_key(&tr);
                    if !disliked.contains(&tr.id)
                        && !existing_ids.contains(&tr.id)
                        && !existing_keys.contains(&key)
                    {
                        existing_ids.insert(tr.id.clone());
                        existing_keys.insert(key);
                        candidates.push(tr);
                    }
                }
            }
        }

        if candidates.is_empty() {
            self.emit(CoreNotification::Toast(
                "Умный шафл ✦: не удалось подобрать новые уникальные треки".into(),
            ));
            return;
        }

        // Shuffle candidates so tracks from different seed batches mix smoothly across the queue
        if candidates.len() > 1 {
            let mut x = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(1337);
            for i in (1..candidates.len()).rev() {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                let j = (x as usize) % (i + 1);
                candidates.swap(i, j);
            }
        }

        let added_count = candidates.len();
        {
            let mut st = self.state.write();
            let cur_idx = st.queue_index.min(st.queue.len().saturating_sub(1));
            let tail: Vec<Track> = if cur_idx + 1 < st.queue.len() {
                st.queue.drain((cur_idx + 1)..).collect()
            } else {
                Vec::new()
            };

            // Separate existing tail into clean deduplicated user tracks + previously injected AI tracks
            let mut seen_ids: HashSet<String> = st
                .queue
                .iter()
                .map(|t| t.id.clone())
                .collect();
            let mut seen_keys: HashSet<(String, String)> = st
                .queue
                .iter()
                .map(Self::track_dedup_key)
                .collect();

            let mut user_tail: Vec<Track> = Vec::with_capacity(tail.len());
            let mut all_ai: Vec<Track> = Vec::with_capacity(candidates.len() + 32);

            for tr in tail {
                let key = Self::track_dedup_key(&tr);
                if !seen_ids.insert(tr.id.clone()) || !seen_keys.insert(key) {
                    continue; // Purge any pre-existing duplicates!
                }
                if st.ai_injected_ids.contains(&tr.id) {
                    all_ai.push(tr);
                } else {
                    user_tail.push(tr);
                }
            }
            for tr in candidates {
                let key = Self::track_dedup_key(&tr);
                if seen_ids.insert(tr.id.clone()) && seen_keys.insert(key) {
                    st.ai_injected_ids.insert(tr.id.clone());
                    all_ai.push(tr);
                }
            }

            // Interleave AI tracks evenly across the ENTIRE user_tail (never 2 AI tracks back-to-back!)
            let mut merged = Vec::with_capacity(user_tail.len() + all_ai.len());
            if user_tail.is_empty() {
                merged.extend(all_ai);
            } else if all_ai.is_empty() {
                merged.extend(user_tail);
            } else {
                // Compute exact even spacing across the full upcoming queue (at least 2 user tracks between AI tracks)
                let spacing = ((user_tail.len() as f64) / (all_ai.len() as f64))
                    .floor()
                    .max(2.0) as usize;
                let mut ai_iter = all_ai.into_iter();
                let mut since_ai = 0usize;
                for tr in user_tail {
                    merged.push(tr);
                    since_ai += 1;
                    if since_ai >= spacing {
                        if let Some(ai_tr) = ai_iter.next() {
                            merged.push(ai_tr);
                            since_ai = 0;
                        }
                    }
                }
                // Any tiny overflow (if AI > user_tail/2) goes gently at the end
                merged.extend(ai_iter);
            }

            st.queue.extend(merged);
        }

        self.clear_preload_sync();
        self.save_session_now();
        self.maybe_preload_next().await;
        self.emit(CoreNotification::Toast(format!(
            "Умный шафл ✦: +{added_count} уникальных AI-треков по всей очереди"
        )));
    }

    /// Start a queue directly in Spotify-style Smart Shuffle mode.
    pub async fn play_queue_smart_shuffle(
        self: &Arc<Self>,
        mut tracks: Vec<Track>,
        seed_hint: Option<String>,
    ) {
        if tracks.is_empty() {
            return;
        }
        // Shuffle initial list
        if tracks.len() > 1 {
            let mut x = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(7);
            for i in (1..tracks.len()).rev() {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                let j = (x as usize) % (i + 1);
                tracks.swap(i, j);
            }
        }
        {
            let mut st = self.state.write();
            st.shuffle = true;
            st.smart_shuffle = true;
            st.ai_injected_ids.clear();
            st.settings.shuffle = true;
            st.settings.smart_shuffle = true;
            let _ = st.settings.save();
        }
        self.play_queue(tracks, 0, false).await;
        self.inject_smart_shuffle_tracks(seed_hint).await;
    }

    /// Configure the real-time stratum-dsp Club AI DJ automix engine.
    pub async fn set_dj_config(
        self: &Arc<Self>,
        enabled: bool,
        style: DjTransitionStyle,
        set_mode: DjSetMode,
        transition_secs: f32,
        beatmatch: bool,
    ) {
        let secs = transition_secs.clamp(4.0, 16.0);
        let cfg = DjConfig {
            enabled,
            style,
            set_mode,
            transition_secs: secs,
            beatmatch,
        };
        {
            let mut st = self.state.write();
            st.dj_enabled = enabled;
            st.dj_style = style;
            st.dj_set_mode = set_mode;
            st.dj_transition_secs = secs;
            st.dj_beatmatch = beatmatch;
            st.settings.dj_enabled = enabled;
            st.settings.dj_style = style.as_str_id().to_string();
            st.settings.dj_set_mode = set_mode.as_str_id().to_string();
            st.settings.dj_transition_secs = secs;
            st.settings.dj_beatmatch = beatmatch;
            let _ = st.settings.save();
        }
        self.audio.send(AudioCommand::SetDjConfig(cfg));
        *self.neural_ready_pair.write() = None;
        *self.neural_inflight.write() = None;

        if enabled {
            // Immediately ensure active & next tracks are resolved, analyzed, and neural-rendered!
            let cur_track = self.state.read().current_track.clone();
            if let Some(tr) = cur_track {
                let need_active = self
                    .active_track_req
                    .read()
                    .as_ref()
                    .map(|r| r.track_id != tr.id)
                    .unwrap_or(true);
                if need_active || !self.state.read().dj_analyses.contains_key(&tr.id) {
                    if let Ok((req, _)) = self.resolve_track_request(&tr, true).await {
                        *self.active_track_req.write() = Some(req.clone());
                        self.spawn_dj_analyze(&req);
                    }
                }
            }
            self.clear_preload_sync();
            self.maybe_preload_next().await;
            self.maybe_spawn_neural_dj_render(None);
        } else {
            self.state.write().dj_neural_status.clear();
        }
    }

    /// Fire a Club DJ transition IMMEDIATELY into the next track (Pioneer CDJ "Drop Now" button!).
    pub async fn trigger_dj_mix_now(self: &Arc<Self>) {
        let (cur_track, next_track) = {
            let st = self.state.read();
            let cur = st.current_track.clone();
            let next = if st.queue_index + 1 < st.queue.len() {
                st.queue.get(st.queue_index + 1).cloned()
            } else if !st.queue.is_empty() && st.repeat == RepeatMode::Playlist {
                st.queue.first().cloned()
            } else {
                None
            };
            (cur, next)
        };
        let Some(next) = next_track else {
            self.emit(CoreNotification::Toast("Нет следующего трека для сведения".into()));
            return;
        };

        // Ensure Deck A request is known
        if let Some(ref cur) = cur_track {
            let need_a = self
                .active_track_req
                .read()
                .as_ref()
                .map(|r| r.track_id != cur.id)
                .unwrap_or(true);
            if need_a {
                if let Ok((req, _)) = self.resolve_track_request(cur, true).await {
                    *self.active_track_req.write() = Some(req.clone());
                    self.spawn_dj_analyze(&req);
                }
            }
        }

        // Ensure Deck B is loaded before firing!
        if self.preloaded_track_id.read().as_deref() != Some(next.id.as_str()) {
            *self.preloaded_track_id.write() = Some(next.id.clone());
            *self.preloaded_track_meta.write() = Some(next.clone());
            if let Some(u) = next.cover_url(200) {
                self.request_cover(u);
            }
            if let Ok((req, _)) = self.resolve_track_request(&next, true).await {
                *self.next_track_req.write() = Some(req.clone());
                self.spawn_dj_analyze(&req);
                self.audio.send(AudioCommand::PreloadNext(req));
                tokio::time::sleep(std::time::Duration::from_millis(120)).await;
            }
        }

        // If HTDemucs neural model is already loaded and there's >13s left in Track A,
        // pre-render a fast 1-chunk (~4.5s compute) 4-stem beatmatched transition firing in ~5.5s!
        let snap = self.audio.snapshot();
        if is_neural_model_ready() && snap.duration_secs > 15.0 && (snap.duration_secs - snap.position_secs) > 13.0 {
            self.emit(CoreNotification::Toast(
                "⚡ AI DJ: разделяю 4 стема, сведу через ~5 сек...".into(),
            ));
            self.maybe_spawn_neural_dj_render(Some(snap.position_secs + 5.5));
            return;
        }

        self.audio.send(AudioCommand::TriggerDjMixNow);
    }

    /// Analyze upcoming tracks with `stratum-dsp` (BPM + Camelot key) and reorder the queue into
    /// a harmonically smooth DJ set!
    pub async fn sort_queue_for_dj_mix(self: &Arc<Self>) {
        let (cur_track, upcoming) = {
            let mut st = self.state.write();
            if st.dj_sorting {
                return;
            }
            let start = st.queue_index + 1;
            if start + 1 >= st.queue.len() {
                self.emit(CoreNotification::Toast(
                    "В очереди мало треков для DJ-сортировки".into(),
                ));
                return;
            }
            st.dj_sorting = true;
            let cur = st.current_track.clone();
            let batch: Vec<Track> = st.queue[start..].iter().take(12).cloned().collect();
            (cur, batch)
        };

        self.emit(CoreNotification::Toast(format!(
            "AI DJ: анализирую BPM и тональность {} треков...",
            upcoming.len()
        )));

        // Analyze current + up to 12 upcoming tracks (cached tracks skip instantly!)
        let mut to_analyze = Vec::new();
        if let Some(ref c) = cur_track {
            to_analyze.push(c.clone());
        }
        to_analyze.extend(upcoming.iter().cloned());

        for tr in to_analyze {
            if self.state.read().dj_analyses.contains_key(&tr.id) {
                continue;
            }
            if let Ok((req, _)) = self.resolve_track_request(&tr, false).await {
                let media = req.media;
                let dur_ms = req.duration_ms;
                if let Ok(Ok(analysis)) =
                    tokio::task::spawn_blocking(move || analyze_track_media(&media, dur_ms)).await
                {
                    self.state
                        .write()
                        .dj_analyses
                        .insert(tr.id.clone(), analysis.clone());
                    self.audio.send(AudioCommand::UpdateTrackDjAnalysis {
                        track_id: tr.id,
                        analysis,
                    });
                }
            }
        }

        let ordered_count = {
            let mut st = self.state.write();
            st.dj_sorting = false;
            let start = st.queue_index + 1;
            let batch_len = st.queue.len().saturating_sub(start).min(12);
            if batch_len >= 2 {
                let anchor = st
                    .current_track
                    .as_ref()
                    .and_then(|c| st.dj_analyses.get(&c.id))
                    .cloned();
                let slice_analyses: Vec<Option<TrackDjAnalysis>> = st.queue[start..start + batch_len]
                    .iter()
                    .map(|t| st.dj_analyses.get(&t.id).cloned())
                    .collect();
                let order = plan_dj_mix_order(&slice_analyses, anchor.as_ref());
                let old_slice: Vec<Track> = st.queue[start..start + batch_len].to_vec();
                for (dst, src_idx) in order.into_iter().enumerate() {
                    st.queue[start + dst] = old_slice[src_idx].clone();
                }
                batch_len
            } else {
                0
            }
        };

        *self.preloaded_track_id.write() = None;
        self.maybe_preload_next().await;

        if ordered_count >= 2 {
            self.emit(CoreNotification::Toast(format!(
                "AI DJ: {ordered_count} треков выстроены по BPM и Camelot-тональности"
            )));
        }
    }

    /// Turn on AI DJ mode, launch a playlist, and automatically order the mix harmonically!
    pub async fn play_queue_dj_mix(self: &Arc<Self>, tracks: Vec<Track>, start_index: usize) {
        if tracks.is_empty() {
            return;
        }
        let (style, set_mode, secs, beatmatch) = {
            let st = self.state.read();
            (st.dj_style, st.dj_set_mode, st.dj_transition_secs, st.dj_beatmatch)
        };
        // Preserve the user's saved DJ set_mode, style, duration, and beatmatch settings!
        self.set_dj_config(true, style, set_mode, secs, beatmatch)
            .await;
        self.play_queue(tracks, start_index, false).await;
        let me = self.clone();
        tokio::spawn(async move {
            me.sort_queue_for_dj_mix().await;
        });
    }

    pub fn set_repeat(self: &Arc<Self>, mode: RepeatMode) {
        {
            let mut st = self.state.write();
            st.repeat = mode;
            st.settings.repeat = mode;
            let _ = st.settings.save();
        }
        // Immediately drop any stale preloaded track (e.g. Track-repeat self-preload!)
        // and asynchronously preload the real next track + update MPRIS LoopStatus.
        self.clear_preload_sync();
        let me = self.clone();
        self.rt_handle.spawn(async move {
            me.maybe_preload_next().await;
            me.push_mpris_now().await;
        });
    }

    pub fn set_quality(&self, q: AudioQuality) {
        let mut st = self.state.write();
        st.settings.quality = q;
        let _ = st.settings.save();
    }

    pub fn set_normalization(&self, enabled: bool) {
        self.audio.send(AudioCommand::SetNormalization(enabled));
        let mut st = self.state.write();
        st.settings.normalization = enabled;
        let _ = st.settings.save();
    }

    pub fn set_crossfade(&self, secs: f32) {
        let s = secs.clamp(0.0, 10.0);
        self.audio.send(AudioCommand::SetCrossfadeSecs(s));
        let mut st = self.state.write();
        st.settings.crossfade_secs = s;
        let _ = st.settings.save();
    }

    pub fn set_eq(&self, eq: EqSettings) {
        self.audio.send(AudioCommand::SetEq(eq.clone()));
        let mut st = self.state.write();
        st.settings.eq = eq;
        let _ = st.settings.save();
    }

    pub fn set_minimize_to_tray(&self, v: bool) {
        let mut st = self.state.write();
        st.settings.minimize_to_tray = v;
        let _ = st.settings.save();
    }

    pub fn set_ynison_enabled(&self, v: bool) {
        let mut st = self.state.write();
        st.settings.ynison_enabled = v;
        let _ = st.settings.save();
    }

    pub fn set_discord_rpc_enabled(&self, v: bool) {
        {
            let mut st = self.state.write();
            st.settings.discord_rpc_enabled = v;
            let _ = st.settings.save();
        }
        self.discord.set_enabled(v);
    }

    /// Mutate and persist `AppSettings` (pins, custom renames, folders, wave presets) atomically.
    pub fn mutate_settings(&self, f: impl FnOnce(&mut AppSettings)) {
        {
            let mut st = self.state.write();
            f(&mut st.settings);
            let _ = st.settings.save();
        }
        self.sync_mobile_browse_tree();
        self.emit(CoreNotification::LibraryUpdated);
    }

    pub async fn check_for_updates(self: &Arc<Self>, silent: bool) {
        match updater::check_for_update().await {
            Ok(Some(info)) => {
                self.emit(CoreNotification::UpdateAvailable(info));
            }
            Ok(None) => {
                if !silent {
                    self.emit(CoreNotification::UpdateUpToDate);
                }
            }
            Err(e) => {
                if !silent {
                    self.emit(CoreNotification::UpdateFailed(e.to_string()));
                } else {
                    tracing::debug!("Silent update check failed: {e:#}");
                }
            }
        }
    }

    pub async fn install_update(self: &Arc<Self>, info: updater::UpdateInfo) {
        let me = self.clone();
        let res = updater::download_and_install_update(&info, move |frac| {
            me.emit(CoreNotification::UpdateProgress(frac));
        })
        .await;
        match res {
            Ok(()) => {
                self.emit(CoreNotification::Toast("Обновление установлено — перезапуск...".into()));
                self.emit(CoreNotification::QuitApp);
            }
            Err(e) => {
                self.emit(CoreNotification::UpdateFailed(format!("{e:#}")));
            }
        }
    }

    pub fn set_ui_layout(&self, ui_scale: f32, sidebar_width: f32, right_panel_width: f32) {
        let mut st = self.state.write();
        st.settings.ui_scale = ui_scale.clamp(0.75, 1.50);
        st.settings.sidebar_width = sidebar_width.clamp(190.0, 440.0);
        st.settings.right_panel_width = right_panel_width.clamp(240.0, 540.0);
        let _ = st.settings.save();
    }

    pub fn set_theme(&self, accent: String, bg: String) {
        let mut st = self.state.write();
        st.settings.theme_accent = accent;
        st.settings.theme_bg = bg;
        let _ = st.settings.save();
    }

    pub async fn toggle_like_track(self: &Arc<Self>, track: Track) {
        let Some(cli) = self.client() else { return };
        let already = self.state.read().liked_ids.contains(&track.id);
        let res = if already {
            cli.unlike_track(&track.id).await
        } else {
            cli.like_track(&track.id).await
        };
        match res {
            Ok(()) => {
                let mut st = self.state.write();
                if already {
                    st.liked_ids.remove(&track.id);
                    st.liked_tracks.retain(|t| t.id != track.id);
                } else {
                    st.liked_ids.insert(track.id.clone());
                    st.disliked_ids.remove(&track.id);
                    if !st.liked_tracks.iter().any(|t| t.id == track.id) {
                        st.liked_tracks.insert(0, track.clone());
                    }
                    self.send_rotor_feedback("like", &track.id, None);
                }
                self.sync_mobile_browse_tree();
        self.emit(CoreNotification::LibraryUpdated);
            }
            Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка лайка: {e}"))),
        }
    }

    pub async fn dislike_track(self: &Arc<Self>, track: Track) {
        let Some(cli) = self.client() else { return };
        let already = self.state.read().disliked_ids.contains(&track.id);
        let res = if already {
            cli.undislike_track(&track.id).await
        } else {
            cli.dislike_track(&track.id).await
        };
        if res.is_ok() {
            {
                let mut st = self.state.write();
                if already {
                    st.disliked_ids.remove(&track.id);
                } else {
                    st.disliked_ids.insert(track.id.clone());
                    st.liked_ids.remove(&track.id);
                    self.send_rotor_feedback("dislike", &track.id, None);
                }
            }
            if !already {
                let is_cur = self
                    .state
                    .read()
                    .current_track
                    .as_ref()
                    .map(|t| t.id == track.id)
                    .unwrap_or(false);
                if is_cur {
                    self.next_track().await;
                }
            }
        }
    }

    /// Download & decrypt a track for offline playback.
    pub async fn download_offline_track(self: &Arc<Self>, track: Track) {
        let Some(cli) = self.client() else { return };
        let quality = self.state.read().settings.quality;
        let tid = track.id.clone();

        let result: Result<()> = async {
            let info = cli.get_file_info(&tid, quality).await?;
            let url = info
                .best_url()
                .ok_or_else(|| anyhow::anyhow!("Нет URL для скачивания"))?
                .to_string();
            let mut bytes = cli.http().get(&url).send().await?.bytes().await?.to_vec();
            if info.transport == "encraw" {
                if let Some(ref key_hex) = info.key {
                    let key = decode_hex_key(key_hex)?;
                    decrypt_encraw_in_place(&key, 0, &mut bytes);
                }
            }
            let ext = if info.codec.contains("mp4") {
                "m4a"
            } else if info.codec.contains("flac") {
                "flac"
            } else if info.codec.contains("aac") {
                "aac"
            } else {
                "mp3"
            };
            let dest = self.cache.offline_dir().join(format!("{tid}.{ext}"));
            let tmp = dest.with_extension("tmp");
            tokio::fs::write(&tmp, &bytes).await?;
            tokio::fs::rename(&tmp, &dest).await?;
            self.cache
                .save_offline_track(&track, dest, &info.codec, bytes.len() as u64)?;
            Ok(())
        }
        .await;

        match result {
            Ok(()) => {
                let offline_list = self.cache.list_offline_tracks();
                let mut st = self.state.write();
                st.offline_ids = offline_list.iter().map(|(t, _)| t.id.clone()).collect();
                st.offline_tracks = offline_list
                    .into_iter()
                    .map(|(t, e)| (t, e.size_bytes))
                    .collect();
                self.emit(CoreNotification::DownloadProgress {
                    track_id: tid,
                    done: true,
                    error: None,
                });
                self.emit(CoreNotification::Toast(format!("Скачано: {}", track.title)));
            }
            Err(e) => {
                self.emit(CoreNotification::DownloadProgress {
                    track_id: tid,
                    done: false,
                    error: Some(e.to_string()),
                });
                self.emit(CoreNotification::Toast(format!("Ошибка загрузки: {e}")));
            }
        }
    }

    pub fn remove_offline_track(&self, track_id: &str) {
        let _ = self.cache.remove_offline_track(track_id);
        let offline_list = self.cache.list_offline_tracks();
        let mut st = self.state.write();
        st.offline_ids = offline_list.iter().map(|(t, _)| t.id.clone()).collect();
        st.offline_tracks = offline_list
            .into_iter()
            .map(|(t, e)| (t, e.size_bytes))
            .collect();
        self.emit(CoreNotification::Toast("Удалено из офлайн-кеша".into()));
    }

    pub async fn refresh_ynison(self: &Arc<Self>) {
        let Some(cli) = self.client() else { return };
        let yn = YnisonClient::new(cli.token());
        match yn.pull_state().await {
            Ok(snap) => {
                self.state.write().ynison = Some(snap.clone());
                self.emit(CoreNotification::YnisonUpdated(snap));
            }
            Err(e) => {
                tracing::debug!("Ynison sync skipped: {e:#}");
            }
        }
    }

    pub fn request_cover(self: &Arc<Self>, url: String) {
        if let Some(p) = self.cover_map.read().get(&url).cloned() {
            self.emit(CoreNotification::CoverReady { url, path: p });
            return;
        }
        let disk_path = self.cache.cover_cache_path(&url);
        if disk_path.exists() {
            self.cover_map.write().insert(url.clone(), disk_path.clone());
            self.maybe_update_current_cover(&url, &disk_path);
            self.emit(CoreNotification::CoverReady {
                url,
                path: disk_path,
            });
            return;
        }
        {
            let mut inf = self.cover_inflight.write();
            if !inf.insert(url.clone()) {
                return;
            }
        }
        let me = self.clone();
        tokio::spawn(async move {
            let res = me.cache.ensure_cover_cached(&url).await;
            me.cover_inflight.write().remove(&url);
            if let Ok(path) = res {
                me.cover_map.write().insert(url.clone(), path.clone());
                me.maybe_update_current_cover(&url, &path);
                me.emit(CoreNotification::CoverReady { url, path });
                me.push_mpris_now().await;
            }
        });
    }

    fn maybe_update_current_cover(&self, url: &str, path: &PathBuf) {
        let mut st = self.state.write();
        if let Some(ref cur) = st.current_track {
            if cur.cover_url(600).as_deref() == Some(url) {
                st.current_cover_path = Some(path.clone());
            }
        }
    }

    async fn handle_media_event(self: &Arc<Self>, ev: MediaEvent) {
        match ev {
            MediaEvent::Play => self.play(),
            MediaEvent::Pause => self.pause(),
            MediaEvent::PlayPause => self.toggle_play_pause(),
            MediaEvent::Stop => self.stop(),
            MediaEvent::Next => self.next_track().await,
            MediaEvent::Previous => self.prev_track().await,
            MediaEvent::SeekOffsetUs(off) => {
                let cur = self.state.read().position_secs;
                self.seek_secs(cur + off as f64 / 1_000_000.0).await;
            }
            MediaEvent::SetPositionUs(pos) => {
                self.seek_secs(pos as f64 / 1_000_000.0).await;
            }
            MediaEvent::SetVolume(v) => self.set_volume(v as f32),
            MediaEvent::SetShuffle(s) => self.set_shuffle(s),
            MediaEvent::SetRepeat(r) => self.set_repeat(r),
            MediaEvent::Raise => self.emit(CoreNotification::RaiseWindow),
            MediaEvent::ToggleWindow => self.emit(CoreNotification::ToggleWindow),
            MediaEvent::Quit => self.emit(CoreNotification::QuitApp),
        }
        self.push_mpris_now().await;
    }

    async fn tick(self: &Arc<Self>, sync_mpris: bool) {
        let snap = self.audio.snapshot();
        let gapless_next = self.audio.take_gapless_switch();

        let prev_fin = *self.last_finished_counter.read();
        let finished_now = snap.finished_counter != prev_fin;
        if finished_now {
            *self.last_finished_counter.write() = snap.finished_counter;
        }

        {
            let mut st = self.state.write();
            let load_busy = self.loading_inflight.load(std::sync::atomic::Ordering::Acquire) > 0;
            if snap.track_id.is_some() && !load_busy {
                st.position_secs = snap.position_secs;
            }
            if snap.duration_secs > 0.0 && !load_busy {
                st.duration_secs = snap.duration_secs;
            }
            st.is_playing = snap.is_playing;
            if snap.is_playing && snap.track_id != st.discord_played_track {
                st.discord_played_track.clone_from(&snap.track_id);
            }
            st.is_buffering = snap.is_buffering || load_busy;
            st.dj_mixing = snap.dj_mixing;
            st.dj_mix_progress = snap.dj_mix_progress;
            if st.dj_active_fx != snap.dj_active_fx {
                st.dj_active_fx = snap.dj_active_fx;
            }
            if snap.dj_mixing {
                let target_id = snap.dj_next_track_id.as_deref();
                let need_update = match (&st.dj_next_track, target_id) {
                    (Some(cur_b), Some(tid)) => cur_b.id != tid,
                    (None, _) => true,
                    _ => false,
                };
                if need_update {
                    let meta_opt = self.preloaded_track_meta.read().clone();
                    let found = if let Some(tid) = target_id {
                        meta_opt
                            .filter(|m| m.id == tid)
                            .or_else(|| st.queue.iter().find(|t| t.id == tid).cloned())
                    } else {
                        None
                    }
                    .or_else(|| st.queue.get(st.queue_index + 1).cloned());
                    st.dj_next_track = found;
                }
            } else if st.dj_next_track.is_some() {
                st.dj_next_track = None;
            }
            if let Some(err) = snap.last_error {
                st.last_error = Some(err);
            }
        }

        if let Some(next_id) = gapless_next {
            // Audio engine already switched seamlessly to the preloaded next track!
            self.play_generation
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            self.report_previous_play(true).await;
            let preloaded_fallback = self.preloaded_track_meta.read().clone();
            let switched_track = {
                let mut st = self.state.write();
                let expected_idx = if st.repeat == RepeatMode::Track {
                    st.queue_index
                } else if st.queue_index + 1 < st.queue.len() {
                    st.queue_index + 1
                } else {
                    0
                };
                // Find the EXACT track that the audio engine switched to — prefer expected_idx,
                // then search FORWARD from queue_index + 1 so duplicate IDs earlier in the queue
                // never rewind playback into a loop!
                let resolved: Option<(Option<usize>, Track)> = if let Some(tr) =
                    st.queue.get(expected_idx).filter(|t| t.id == next_id).cloned()
                {
                    Some((Some(expected_idx), tr))
                } else if let Some(rel) = st
                    .queue
                    .get(st.queue_index + 1..)
                    .and_then(|tail| tail.iter().position(|t| t.id == next_id))
                {
                    let found_idx = st.queue_index + 1 + rel;
                    Some((Some(found_idx), st.queue[found_idx].clone()))
                } else if let Some(found_idx) = st.queue.iter().position(|t| t.id == next_id) {
                    Some((Some(found_idx), st.queue[found_idx].clone()))
                } else if let Some(meta) = preloaded_fallback.filter(|m| m.id == next_id) {
                    Some((None, meta))
                } else {
                    st.queue.get(expected_idx).cloned().map(|tr| (Some(expected_idx), tr))
                };

                if let Some((idx_opt, tr)) = resolved {
                    if let Some(new_idx) = idx_opt {
                        st.queue_index = new_idx;
                    }
                    st.current_track = Some(tr.clone());
                    st.current_cover_path = tr
                        .cover_url(600)
                        .and_then(|u| self.cover_map.read().get(&u).cloned());
                    st.duration_secs = tr.duration_secs();
                    st.position_secs = snap.position_secs;
                    st.dj_next_track = None;
                    Some(tr)
                } else {
                    None
                }
            };
            if let Some(tr) = switched_track {
                if let Some(u) = tr.cover_url(600) {
                    self.request_cover(u);
                }
                let _ = self.cache.record_history(&tr);
                self.send_rotor_feedback("trackStarted", &tr.id, None);
            }
            let promoted = self.next_track_req.write().take();
            if promoted.as_ref().map(|r| r.track_id.as_str()) == Some(next_id.as_str()) {
                *self.active_track_req.write() = promoted;
            }
            *self.neural_ready_pair.write() = None;
            *self.neural_inflight.write() = None;
            *self.preloaded_track_id.write() = None;
            *self.preloaded_track_meta.write() = None;
            self.state.write().dj_neural_status.clear();
            self.save_session_now();
            self.maybe_refill_rotor().await;
            self.maybe_preload_next().await;
            self.push_mpris_now().await;
        } else if finished_now {
            // Track finished without gapless preload — advance automatically!
            self.report_previous_play(true).await;
            let repeat = self.state.read().repeat;
            if repeat == RepeatMode::Track {
                self.play_current_index(true).await;
        self.sync_mobile_browse_tree();
            } else {
                self.next_track().await;
            }
        } else {
            // Safety-net sync: ONLY heal divergence when NO track load is in flight and AudioEngine
            // has settled (prevents rewinding queue_index back to the old track while Next is loading!).
            let load_busy = self.loading_inflight.load(std::sync::atomic::Ordering::Acquire) > 0;
            let cur_matches_active = self
                .active_track_req
                .read()
                .as_ref()
                .zip(snap.track_id.as_ref())
                .map(|(req, playing)| req.track_id == *playing)
                .unwrap_or(true);
            if !load_busy && !snap.is_buffering && cur_matches_active {
                if let Some(ref playing_id) = snap.track_id {
                    let diverged = self
                        .state
                        .read()
                        .current_track
                        .as_ref()
                        .map(|t| t.id.as_str() != playing_id.as_str())
                        .unwrap_or(false);
                    if diverged && !snap.dj_mixing {
                        let meta_fb = self.preloaded_track_meta.read().clone();
                        let mut st = self.state.write();
                        if let Some(rel) = st
                            .queue
                            .get(st.queue_index + 1..)
                            .and_then(|tail| tail.iter().position(|t| t.id == *playing_id))
                        {
                            let idx = st.queue_index + 1 + rel;
                            let tr = st.queue[idx].clone();
                            st.queue_index = idx;
                            st.current_cover_path = tr
                                .cover_url(600)
                                .and_then(|u| self.cover_map.read().get(&u).cloned());
                            st.duration_secs = tr.duration_secs();
                            st.current_track = Some(tr);
                        } else if let Some(idx) = st.queue.iter().position(|t| t.id == *playing_id) {
                            let tr = st.queue[idx].clone();
                            st.queue_index = idx;
                            st.current_cover_path = tr
                                .cover_url(600)
                                .and_then(|u| self.cover_map.read().get(&u).cloned());
                            st.duration_secs = tr.duration_secs();
                            st.current_track = Some(tr);
                        } else if let Some(tr) = meta_fb.filter(|m| m.id == *playing_id) {
                            st.current_cover_path = tr
                                .cover_url(600)
                                .and_then(|u| self.cover_map.read().get(&u).cloned());
                            st.duration_secs = tr.duration_secs();
                            st.current_track = Some(tr);
                        }
                    }
                }
            }
            // Periodically checkpoint playback timestamp every ~4 seconds while playing
            if snap.is_playing && snap.track_id.is_some() {
                let should_save = {
                    let (ref prev_id, prev_pos) = *self.last_saved_session_pos.read();
                    prev_id != &snap.track_id || (snap.position_secs - prev_pos).abs() >= 4.0
                };
                if should_save {
                    self.save_session_now();
                }
            }
            if sync_mpris {
                self.push_mpris_now().await;
            }
        }
    }

    pub async fn push_mpris_now(&self) {
        let (mpris, discord_presence) = {
            let st = self.state.read();
            let status = if st.current_track.is_none() {
                PlaybackStatus::Stopped
            } else if st.is_playing {
                PlaybackStatus::Playing
            } else {
                PlaybackStatus::Paused
            };
            let (track_id, title, artists, album, track_url, art_url, http_cover) =
                match &st.current_track {
                    Some(t) => {
                        let http_cov = t.cover_url(400).unwrap_or_default();
                        let art = st
                            .current_cover_path
                            .as_ref()
                            .map(|p| format!("file://{}", p.display()))
                            .or_else(|| t.cover_url(600))
                            .unwrap_or_default();
                        (
                            t.id.clone(),
                            t.display_title(),
                            t.artists.iter().map(|a| a.name.clone()).collect(),
                            t.album_title(),
                            t.track_url(),
                            art,
                            http_cov,
                        )
                    }
                    None => (
                        String::new(),
                        String::new(),
                        Vec::new(),
                        String::new(),
                        String::new(),
                        String::new(),
                        String::new(),
                    ),
                };
            let playing = status == PlaybackStatus::Playing;
            let show_paused = st.settings.discord_show_paused
                && st.discord_played_track.as_deref() == Some(track_id.as_str());
            let dp = if st.settings.discord_rpc_enabled && (playing || show_paused) {
                DiscordPresence {
                    track_id: track_id.clone(),
                    title: title.clone(),
                    artist: artists.join(", "),
                    album: album.clone(),
                    cover_url: if st.settings.discord_show_cover { http_cover } else { String::new() },
                    track_url: track_url.clone(),
                    position_secs: st.position_secs,
                    duration_secs: st.duration_secs,
                    is_playing: playing,
                    show_time: st.settings.discord_show_time,
                }
            } else {
                DiscordPresence::default()
            };
            let snap = MediaStateSnapshot {
                status,
                track_id,
                title,
                artists,
                album,
                track_url,
                art_url,
                duration_us: (st.duration_secs * 1_000_000.0) as i64,
                position_us: (st.position_secs * 1_000_000.0) as i64,
                volume: if st.muted { 0.0 } else { st.volume as f64 },
                shuffle: st.shuffle,
                repeat: st.repeat,
                can_go_next: !st.queue.is_empty(),
                can_go_previous: !st.queue.is_empty(),
            };
            (snap, dp)
        };
        self.discord.update(discord_presence);
        let mob_snap = {
            let st = self.state.read();
            let state_str = if st.current_track.is_none() {
                "stopped"
            } else if st.is_buffering {
                "buffering"
            } else if st.is_playing {
                "playing"
            } else {
                "paused"
            };
            let is_liked = st
                .current_track
                .as_ref()
                .map(|t| st.liked_ids.contains(&t.id))
                .unwrap_or(false);
            MobilePlaybackSnapshot {
                state: state_str.into(),
                track_id: mpris.track_id.clone(),
                title: mpris.title.clone(),
                artist: mpris.artists.join(", "),
                album: mpris.album.clone(),
                art_url: mpris.art_url.clone(),
                position_ms: (st.position_secs * 1000.0) as i64,
                duration_ms: (st.duration_secs * 1000.0) as i64,
                is_liked,
                can_next: mpris.can_go_next,
                can_prev: mpris.can_go_previous,
                dj_active: st.dj_enabled,
                wave_active: st.wave_active,
            }
        };
        mobile_bridge::update_playback(mob_snap);
        self.os_media.update(mpris).await;
    }

    /// Refresh the Android Auto / CarPlay browse tree from the current in-memory library & queue.
    pub fn sync_mobile_browse_tree(&self) {
        let st = self.state.read();

        let mut wave_items = vec![MobileMediaItem {
            id: "play:wave:default".into(),
            title: "Моя волна".into(),
            subtitle: "Запустить бесконечный поток".into(),
            art_url: String::new(),
            browsable: false,
            playable: true,
        }];
        for (i, p) in st.settings.wave_presets.iter().enumerate() {
            wave_items.push(MobileMediaItem {
                id: format!("play:wave:preset:{i}"),
                title: p.name.clone(),
                subtitle: if p.subtitle.is_empty() {
                    "Сохранённый пресет волны".into()
                } else {
                    p.subtitle.clone()
                },
                art_url: p.cover_url.clone().unwrap_or_default(),
                browsable: false,
                playable: true,
            });
        }
        for (i, p) in st.settings.recent_waves.iter().take(6).enumerate() {
            wave_items.push(MobileMediaItem {
                id: format!("play:wave:recent:{i}"),
                title: p.name.clone(),
                subtitle: "Недавняя волна".into(),
                art_url: p.cover_url.clone().unwrap_or_default(),
                browsable: false,
                playable: true,
            });
        }
        mobile_bridge::set_browse_children("wave", wave_items);

        let mut like_items = Vec::new();
        if !st.liked_tracks.is_empty() {
            like_items.push(MobileMediaItem {
                id: "play:likes:dj".into(),
                title: "Мне нравится — AI DJ Mix".into(),
                subtitle: format!("{} треков с бесшовным сведением", st.liked_tracks.len()),
                art_url: String::new(),
                browsable: false,
                playable: true,
            });
            like_items.push(MobileMediaItem {
                id: "play:likes:smart".into(),
                title: "Мне нравится — Smart Shuffle ✦".into(),
                subtitle: "Любимые + AI-подборки".into(),
                art_url: String::new(),
                browsable: false,
                playable: true,
            });
            for (i, t) in st.liked_tracks.iter().take(60).enumerate() {
                like_items.push(MobileMediaItem {
                    id: format!("play:like:{i}"),
                    title: t.display_title(),
                    subtitle: t.artist_names(),
                    art_url: t.cover_url(200).unwrap_or_default(),
                    browsable: false,
                    playable: true,
                });
            }
        }
        mobile_bridge::set_browse_children("likes", like_items);

        let pl_items: Vec<MobileMediaItem> = st
            .playlists
            .iter()
            .map(|p| MobileMediaItem {
                id: format!("play:pl:{}:{}", p.owner_uid(), p.kind),
                title: p.title.clone(),
                subtitle: format!("{} треков", p.track_count),
                art_url: p.cover_url(200).unwrap_or_default(),
                browsable: false,
                playable: true,
            })
            .collect();
        mobile_bridge::set_browse_children("playlists", pl_items);

        let queue_items: Vec<MobileMediaItem> = st
            .queue
            .iter()
            .enumerate()
            .skip(st.queue_index.saturating_sub(2))
            .take(50)
            .map(|(idx, t)| MobileMediaItem {
                id: format!("play:queue:{idx}"),
                title: t.display_title(),
                subtitle: t.artist_names(),
                art_url: t.cover_url(200).unwrap_or_default(),
                browsable: false,
                playable: true,
            })
            .collect();
        mobile_bridge::set_browse_children("queue", queue_items);

        let offline_items: Vec<MobileMediaItem> = st
            .offline_tracks
            .iter()
            .enumerate()
            .take(60)
            .map(|(idx, (t, _))| MobileMediaItem {
                id: format!("play:offline:{idx}"),
                title: t.display_title(),
                subtitle: t.artist_names(),
                art_url: t.cover_url(200).unwrap_or_default(),
                browsable: false,
                playable: true,
            })
            .collect();
        mobile_bridge::set_browse_children("offline", offline_items);
    }

    async fn handle_mobile_command(self: &Arc<Self>, cmd: MobileCommand) {
        match cmd {
            MobileCommand::Play => self.play(),
            MobileCommand::Pause => self.pause(),
            MobileCommand::PlayPause => self.toggle_play_pause(),
            MobileCommand::Stop => self.stop(),
            MobileCommand::Next => self.next_track().await,
            MobileCommand::Previous => self.prev_track().await,
            MobileCommand::SeekMs(ms) => self.seek_secs(ms.max(0) as f64 / 1000.0).await,
            MobileCommand::ToggleLike => {
                let cur = self.state.read().current_track.clone();
                if let Some(t) = cur {
                    self.toggle_like_track(t).await;
                }
            }
            MobileCommand::PlayMediaId(id) => {
                if id == "play:wave:default" {
                    self.start_wave(vec!["user:onyourwave".into()], "Моя волна".into())
                        .await;
                } else if let Some(rest) = id.strip_prefix("play:wave:preset:") {
                    if let Ok(idx) = rest.parse::<usize>() {
                        let preset = self.state.read().settings.wave_presets.get(idx).cloned();
                        if let Some(p) = preset {
                            self.start_wave(p.seeds, p.name).await;
                        }
                    }
                } else if let Some(rest) = id.strip_prefix("play:wave:recent:") {
                    if let Ok(idx) = rest.parse::<usize>() {
                        let preset = self.state.read().settings.recent_waves.get(idx).cloned();
                        if let Some(p) = preset {
                            self.start_wave(p.seeds, p.name).await;
                        }
                    }
                } else if id == "play:likes:dj" {
                    let tracks = self.state.read().liked_tracks.clone();
                    if !tracks.is_empty() {
                        self.play_queue_dj_mix(tracks, 0).await;
                    }
                } else if id == "play:likes:smart" {
                    let tracks = self.state.read().liked_tracks.clone();
                    if !tracks.is_empty() {
                        self.play_queue_smart_shuffle(tracks, Some("Мне нравится".into()))
                            .await;
                    }
                } else if let Some(rest) = id.strip_prefix("play:like:") {
                    if let Ok(idx) = rest.parse::<usize>() {
                        let tracks = self.state.read().liked_tracks.clone();
                        if idx < tracks.len() {
                            self.play_queue(tracks, idx, false).await;
                        }
                    }
                } else if let Some(rest) = id.strip_prefix("play:pl:") {
                    let mut parts = rest.split(':');
                    if let (Some(owner_s), Some(kind_s)) = (parts.next(), parts.next()) {
                        if let (Ok(owner), Ok(kind)) = (owner_s.parse::<u64>(), kind_s.parse::<u64>()) {
                            if let Some(client) = self.client() {
                                if let Ok(pl) = client.get_playlist(owner, kind).await {
                                    let tracks: Vec<Track> = pl
                                        .tracks
                                        .into_iter()
                                        .filter_map(|item| item.track)
                                        .collect();
                                    if !tracks.is_empty() {
                                        self.play_queue(tracks, 0, false).await;
                                    }
                                }
                            }
                        }
                    }
                } else if let Some(rest) = id.strip_prefix("play:queue:") {
                    if let Ok(idx) = rest.parse::<usize>() {
                        self.jump_to_queue_index(idx).await;
                    }
                } else if let Some(rest) = id.strip_prefix("play:offline:") {
                    if let Ok(idx) = rest.parse::<usize>() {
                        let tracks: Vec<Track> = self
                            .state
                            .read()
                            .offline_tracks
                            .iter()
                            .map(|(t, _)| t.clone())
                            .collect();
                        if idx < tracks.len() {
                            self.play_queue(tracks, idx, false).await;
                        }
                    }
                }
            }
            MobileCommand::SearchAndPlay(query) => {
                let q = query.trim().to_string();
                if q.is_empty() {
                    self.start_wave(vec!["user:onyourwave".into()], "Моя волна".into())
                        .await;
                } else if let Some(client) = self.client() {
                    if let Ok(res) = client.search(&q, "track", 0).await {
                        if let Some(tr_res) = res.tracks {
                            if !tr_res.results.is_empty() {
                                self.play_queue(tr_res.results, 0, false).await;
                            }
                        }
                    }
                }
            }
        }
        self.sync_mobile_browse_tree();
        self.push_mpris_now().await;
    }
}
