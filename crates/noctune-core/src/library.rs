use crate::{CoreNotification, PlayerCore};
use anyhow::Result;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use noctune_api::{
    clear_auth, decode_hex_key, decrypt_encraw_in_place, exchange_x_token_for_music_token,
    load_saved_auth, poll_device_token, poll_magic_qr, refresh_oauth_token, request_device_code,
    revoke_oauth_token, save_auth, stable_device_id, start_magic_qr, AccountStatus,
    DeviceCodeResponse, DevicePollResult, MagicQrPollResult, MagicQrSession, OAuthTokenResponse,
    StoredAuth, Track, NoctuneApiClient, YnisonClient,
};
use noctune_audio::AudioCommand;

#[derive(Debug, Clone)]
pub enum DeviceLoginPoll {
    Pending,
    SlowDown,
    Authorized(Box<AccountStatus>),
    Expired,
    Denied,
    Error(String),
}

#[derive(Debug, Clone)]
pub enum MagicQrLoginPoll {
    Pending,
    Authorized(Box<AccountStatus>),
    Expired,
    Denied,
    Error(String),
}

impl PlayerCore {
    async fn finish_login(
        self: &Arc<Self>,
        token: String,
        refresh_token: Option<String>,
        x_token: Option<String>,
        expires_at: Option<u64>,
        device_id: Option<String>,
    ) -> Result<AccountStatus> {
        let tmp = NoctuneApiClient::new(token.clone(), 0)?;
        let status = tmp.account_status_full().await?;
        let uid = status.account.uid;
        if uid == 0 {
            anyhow::bail!("Токен недействителен (uid = 0)");
        }
        let client = tmp.with_uid(uid);
        *self.client.write() = Some(client);
        let auth_method = if x_token.is_some() {
            "Magic QR (Passport)"
        } else if refresh_token.is_some() {
            "OAuth (автообновление)"
        } else {
            "OAuth-токен"
        }
        .to_string();
        let _ = save_auth(&StoredAuth {
            token,
            uid,
            login: status.account.login.clone(),
            refresh_token,
            x_token,
            expires_at,
            device_id,
            avatar_id: status.avatar_id.clone(),
        });
        if let Some(av_url) = status.avatar_url() {
            self.request_cover(av_url);
        }
        {
            let mut st = self.state.write();
            st.account = Some(status.clone());
            st.auth_method = auth_method;
            st.token_expires_at = expires_at;
        }
        self.emit(CoreNotification::AuthReady(status.clone()));

        // Kick off landing, wave settings, library & Ynison IN PARALLEL so Home renders in <300ms!
        let me1 = self.clone();
        self.rt_handle.spawn(async move {
            me1.load_landing().await;
        });
        let me2 = self.clone();
        self.rt_handle.spawn(async move {
            me2.load_wave_settings().await;
        });
        let me3 = self.clone();
        self.rt_handle.spawn(async move {
            me3.sync_library().await;
            if me3.state.read().settings.ynison_enabled {
                me3.refresh_ynison(false).await;
            }
        });
        let me4 = self.clone();
        self.rt_handle.spawn(async move {
            me4.restore_playback_after_auth().await;
        });

        Ok(status)
    }

    /// Authenticate with a raw Yandex OAuth token, validate against `account/status`, persist, and sync library.
    pub async fn login_with_token(self: &Arc<Self>, token: String) -> Result<AccountStatus> {
        self.finish_login(token, None, None, None, None).await
    }

    /// Re-fetch full account status (Plus subscription, expiry, options, avatar) from Yandex API.
    pub async fn refresh_account_status(self: &Arc<Self>) -> Result<AccountStatus> {
        let Some(client) = self.client.read().clone() else {
            let msg = "Не авторизован".to_string();
            self.emit(CoreNotification::AccountUpdateFailed(msg.clone()));
            anyhow::bail!("{msg}");
        };
        let status = match client.account_status_full().await {
            Ok(s) => s,
            Err(e) => {
                self.emit(CoreNotification::AccountUpdateFailed(format!("{e}")));
                return Err(e);
            }
        };
        if let Some(mut saved) = load_saved_auth()
            && saved.uid == status.account.uid
            && (saved.avatar_id != status.avatar_id || saved.login != status.account.login)
        {
            saved.login = status.account.login.clone();
            saved.avatar_id = status.avatar_id.clone();
            let _ = save_auth(&saved);
        }
        if let Some(av_url) = status.avatar_url() {
            self.request_cover(av_url);
        }
        self.state.write().account = Some(status.clone());
        self.emit(CoreNotification::AccountUpdated(status.clone()));
        Ok(status)
    }

    /// Authenticate with an OAuth Device Flow / refresh response (persists `refresh_token`,
    /// `expires_at`, and Noctune's stable `device_id` for silent renewal & server logout).
    pub async fn login_with_oauth(
        self: &Arc<Self>,
        oauth: OAuthTokenResponse,
    ) -> Result<AccountStatus> {
        let expires_at = oauth.expires_at_unix();
        self.finish_login(
            oauth.access_token,
            oauth.refresh_token,
            None,
            expires_at,
            Some(stable_device_id()),
        )
        .await
    }

    /// Authenticate with a native Magic QR result (`oauth` + long-lived Passport `x_token`).
    pub async fn login_with_magic_qr(
        self: &Arc<Self>,
        oauth: OAuthTokenResponse,
        x_token: String,
    ) -> Result<AccountStatus> {
        let expires_at = oauth.expires_at_unix();
        self.finish_login(
            oauth.access_token,
            oauth.refresh_token,
            Some(x_token),
            expires_at,
            None,
        )
        .await
    }

    async fn renew_saved_session(
        self: &Arc<Self>,
        refresh_token: Option<&str>,
        x_token: Option<&str>,
    ) -> Option<AccountStatus> {
        if let Some(rt) = refresh_token
            && let Ok(fresh) = refresh_oauth_token(rt).await
            && let Ok(status) = self.login_with_oauth(fresh).await
        {
            return Some(status);
        }
        if let Some(xt) = x_token
            && let Ok(fresh) = exchange_x_token_for_music_token(xt).await
            && let Ok(status) = self.login_with_magic_qr(fresh, xt.to_string()).await
        {
            return Some(status);
        }
        None
    }

    /// Restore Noctune's own saved session on startup, silently renewing expiring/expired tokens
    /// via `refresh_token` or `x_token`. Never reads external apps automatically (opt-in via button).
    pub async fn try_restore_saved_auth(self: &Arc<Self>) -> Result<Option<AccountStatus>> {
        let Some(saved) = load_saved_auth() else {
            return Ok(None);
        };
        if saved.is_expiring_soon(86_400)
            && let Some(status) = self
                .renew_saved_session(saved.refresh_token.as_deref(), saved.x_token.as_deref())
                .await
        {
            return Ok(Some(status));
        }

        let saved_refresh = saved.refresh_token.clone();
        let saved_x = saved.x_token.clone();
        match self
            .finish_login(
                saved.token,
                saved.refresh_token,
                saved.x_token,
                saved.expires_at,
                saved.device_id,
            )
            .await
        {
            Ok(status) => Ok(Some(status)),
            Err(first_err) => {
                if let Some(status) = self
                    .renew_saved_session(saved_refresh.as_deref(), saved_x.as_deref())
                    .await
                {
                    return Ok(Some(status));
                }
                Err(first_err)
            }
        }
    }

    /// Start native Yandex Passport Magic QR sign-in (`qrsecure` deep link for Yandex mobile apps).
    pub async fn start_magic_qr_login(&self) -> Result<MagicQrSession> {
        start_magic_qr().await
    }

    /// Poll a native Magic QR session once; automatically signs in and saves the session on approval.
    pub async fn poll_magic_qr_login(
        self: &Arc<Self>,
        session: &mut MagicQrSession,
    ) -> MagicQrLoginPoll {
        match poll_magic_qr(session).await {
            MagicQrPollResult::Pending => MagicQrLoginPoll::Pending,
            MagicQrPollResult::Expired => MagicQrLoginPoll::Expired,
            MagicQrPollResult::Denied => MagicQrLoginPoll::Denied,
            MagicQrPollResult::Error(msg) => MagicQrLoginPoll::Error(msg),
            MagicQrPollResult::Authorized { oauth, x_token } => {
                match self.login_with_magic_qr(oauth, x_token).await {
                    Ok(status) => MagicQrLoginPoll::Authorized(Box::new(status)),
                    Err(e) => MagicQrLoginPoll::Error(e.to_string()),
                }
            }
        }
    }

    /// Start OAuth Device Flow (`POST https://oauth.yandex.ru/device/code`).
    pub async fn start_device_login(&self) -> Result<DeviceCodeResponse> {
        request_device_code(None).await
    }

    /// Poll OAuth Device Flow once; automatically signs in and saves the session on approval.
    pub async fn poll_device_login(self: &Arc<Self>, device_code: &str) -> DeviceLoginPoll {
        match poll_device_token(device_code).await {
            DevicePollResult::Pending => DeviceLoginPoll::Pending,
            DevicePollResult::SlowDown => DeviceLoginPoll::SlowDown,
            DevicePollResult::Expired => DeviceLoginPoll::Expired,
            DevicePollResult::Denied => DeviceLoginPoll::Denied,
            DevicePollResult::Error(msg) => DeviceLoginPoll::Error(msg),
            DevicePollResult::Authorized(oauth) => match self.login_with_oauth(oauth).await {
                Ok(status) => DeviceLoginPoll::Authorized(Box::new(status)),
                Err(e) => DeviceLoginPoll::Error(e.to_string()),
            },
        }
    }

    pub fn logout(&self) {
        self.load_generation.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        #[cfg(target_os = "android")]
        self.play_generation.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        // Only revoke on Yandex's server if Noctune itself issued this device-bound token
        // (never revoke tokens auto-imported from the official Yandex Music desktop app).
        let cache = self.cache.clone();
        self.rt_handle.spawn(async move {
            let revoke_tok = load_saved_auth()
                .filter(|a| a.device_id.is_some())
                .map(|a| a.token);
            clear_auth();
            noctune_cache::PlaybackSession::clear();
            let _ = cache.clear_account_data();
            if let Some(tok) = revoke_tok
                && let Err(e) = revoke_oauth_token(&tok).await
            {
                tracing::debug!("Server token revoke skipped: {e}");
            }
        });
        *self.client.write() = None;
        *self.rotor.write() = None;
        *self.liked_revision.write() = 0;
        *self.unshuffled_queue.write() = None;
        self.clear_preload_sync();
        self.audio.send(AudioCommand::Stop);
        {
            let mut st = self.state.write();
            st.account = None;
            st.current_track = None;
            st.current_cover_path = None;
            st.discord_played_track = None;
            st.is_playing = false;
            st.is_buffering = false;
            st.position_secs = 0.0;
            st.duration_secs = 0.0;
            st.queue.clear();
            st.queue_index = 0;
            st.queue_revision = st.queue_revision.wrapping_add(1);
            st.liked_tracks.clear();
            st.liked_ids.clear();
            st.disliked_ids.clear();
            st.playlists.clear();
            st.liked_albums.clear();
            st.liked_artists.clear();
            st.history_tracks.clear();
            st.multivibe_rooms.clear();
            st.ynison = None;
            st.wave_active = false;
            st.wave_generative_active = false;
            st.wave_title.clear();
            st.wave_seeds.clear();
            st.wave_session_id = None;
            st.wave_feedback_count = 0;
            st.ai_injected_ids.clear();
            st.unavailable_track_ids.clear();
            st.last_error = None;
        }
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
            let own_res = cli.get_playlists().await;
            let own_ok = own_res.is_ok();
            if let Ok(own) = own_res {
                for pl in own {
                    if seen.insert((pl.owner_uid(), pl.kind)) {
                        merged.push(pl);
                    }
                }
            }
            let liked_pls_res = cli.get_liked_playlists().await;
            let liked_ok = liked_pls_res.is_ok();
            if let Ok(liked_pls) = liked_pls_res {
                for pl in liked_pls {
                    if seen.insert((pl.owner_uid(), pl.kind)) {
                        merged.push(pl);
                    }
                }
            }
            if own_ok || liked_ok {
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
        let Some(cli) = self.client() else {
            self.emit(CoreNotification::LandingLoadFailed("Нет активной сессии".into()));
            return;
        };
        match cli.get_landing().await {
            Ok(resp) => self.emit(CoreNotification::LandingLoaded(resp)),
            Err(e) => {
                tracing::warn!("Landing load failed: {e:#}");
                self.emit(CoreNotification::LandingLoadFailed(e.to_string()));
            }
        }
    }

    pub async fn load_wave_settings(self: &Arc<Self>) {
        let Some(cli) = self.client() else { return };
        if let Ok(ws) = cli.rotor_wave_settings().await {
            self.emit(CoreNotification::WaveSettingsLoaded(ws));
        }
    }

    pub async fn search(self: &Arc<Self>, query: String, kind: String) {
        let Some(cli) = self.client() else {
            self.emit(CoreNotification::SearchFailed("Нет активной сессии".into()));
            return;
        };
        if query.trim().is_empty() {
            return;
        }
        match cli.search(query.trim(), &kind, 0).await {
            Ok(res) => self.emit(CoreNotification::SearchLoaded(res)),
            Err(e) => {
                self.emit(CoreNotification::SearchFailed(e.to_string()));
                self.emit(CoreNotification::Toast(format!("Ошибка поиска: {e}")));
            }
        }
    }

    pub async fn load_artist(self: &Arc<Self>, artist_id: String) {
        let Some(cli) = self.client() else {
            self.emit(CoreNotification::ArtistLoadFailed {
                artist_id,
                error: "Нет активной сессии".into(),
            });
            return;
        };
        match cli.get_artist_brief(&artist_id).await {
            Ok(info) => self.emit(CoreNotification::ArtistLoaded(info)),
            Err(e) => {
                self.emit(CoreNotification::ArtistLoadFailed {
                    artist_id,
                    error: e.to_string(),
                });
                self.emit(CoreNotification::Toast(format!("Ошибка артиста: {e}")));
            }
        }
    }

    pub async fn load_album(self: &Arc<Self>, album_id: String) {
        let Some(cli) = self.client() else {
            self.emit(CoreNotification::AlbumLoadFailed {
                album_id,
                error: "Нет активной сессии".into(),
            });
            return;
        };
        match cli.get_album_with_tracks(&album_id).await {
            Ok(alb) => self.emit(CoreNotification::AlbumLoaded(alb)),
            Err(e) => {
                self.emit(CoreNotification::AlbumLoadFailed {
                    album_id,
                    error: e.to_string(),
                });
                self.emit(CoreNotification::Toast(format!("Ошибка альбома: {e}")));
            }
        }
    }

    pub async fn play_album_by_id(self: &Arc<Self>, album_id: String) {
        let Some(cli) = self.client() else { return };
        match cli.get_album_with_tracks(&album_id).await {
            Ok(alb) => {
                let tracks = alb.all_tracks();
                if tracks.is_empty() {
                    self.emit(CoreNotification::Toast("В альбоме нет доступных треков".into()));
                } else {
                    self.play_queue(tracks, 0, false).await;
                }
            }
            Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка альбома: {e}"))),
        }
    }

    pub async fn play_playlist_by_id(self: &Arc<Self>, owner_uid: u64, kind: u64) {
        let Some(cli) = self.client() else { return };
        match cli.get_playlist(owner_uid, kind).await {
            Ok(pl) => {
                let tracks: Vec<Track> = pl.tracks.into_iter().filter_map(|e| e.track).collect();
                if tracks.is_empty() {
                    self.emit(CoreNotification::Toast("В плейлисте нет треков".into()));
                } else {
                    self.play_queue(tracks, 0, false).await;
                }
            }
            Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка плейлиста: {e}"))),
        }
    }

    pub async fn load_playlist(self: &Arc<Self>, owner_uid: u64, kind: u64) {
        let Some(cli) = self.client() else {
            self.emit(CoreNotification::PlaylistLoadFailed {
                owner_uid,
                kind,
                error: "Нет активной сессии".into(),
            });
            return;
        };
        match cli.get_playlist(owner_uid, kind).await {
            Ok(pl) => self.emit(CoreNotification::PlaylistLoaded(pl)),
            Err(e) => {
                self.emit(CoreNotification::PlaylistLoadFailed {
                    owner_uid,
                    kind,
                    error: e.to_string(),
                });
                self.emit(CoreNotification::Toast(format!("Ошибка плейлиста: {e}")));
            }
        }
    }

    pub async fn load_lyrics(self: &Arc<Self>, track_id: String) {
        let Some(cli) = self.client() else {
            self.emit(CoreNotification::LyricsFailed {
                track_id,
                error: "Нет активной сессии".into(),
            });
            return;
        };
        match cli.get_lyrics(&track_id).await {
            Ok(lyr) => self.emit(CoreNotification::LyricsLoaded(lyr)),
            Err(e) => self.emit(CoreNotification::LyricsFailed {
                track_id,
                error: e.to_string(),
            }),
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

    pub async fn create_playlist_with_track(self: &Arc<Self>, title: String, track: Track) {
        let Some(cli) = self.client() else { return };
        let clean = title.trim();
        if clean.is_empty() {
            return;
        }
        match cli.create_playlist(clean, "private").await {
            Ok(pl) => match cli
                .playlist_add_track(pl.kind, pl.revision, &track.id, track.album_id())
                .await
            {
                Ok(updated) => {
                    self.emit(CoreNotification::Toast(format!(
                        "Создан «{}» и добавлен трек",
                        updated.title
                    )));
                    self.emit(CoreNotification::PlaylistLoaded(updated));
                    self.sync_library().await;
                }
                Err(e) => {
                    self.emit(CoreNotification::Toast(format!(
                        "Плейлист создан, но трек не добавился: {e}"
                    )));
                    self.sync_library().await;
                }
            },
            Err(e) => self.emit(CoreNotification::Toast(format!(
                "Не удалось создать плейлист: {e}"
            ))),
        }
    }

    pub async fn rename_playlist(self: &Arc<Self>, kind: u64, new_title: String) {
        let Some(cli) = self.client() else { return };
        let uid = cli.uid();
        match cli.rename_playlist(kind, new_title.trim()).await {
            Ok(pl) => {
                // Remove any stale local alias so the new Yandex Music title is reflected everywhere.
                {
                    let mut st = self.state.write();
                    let pl_key = format!("pl:{uid}:{kind}");
                    if st.settings.custom_names.remove(&pl_key).is_some() {
                        let _ = st.settings.save();
                    }
                }
                self.emit(CoreNotification::Toast(format!("Переименовано в «{}»", pl.title)));
                self.sync_library().await;
                self.emit(CoreNotification::PlaylistLoaded(pl));
            }
            Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка переименования: {e}"))),
        }
    }

    pub async fn delete_playlist(self: &Arc<Self>, kind: u64) {
        let Some(cli) = self.client() else { return };
        let uid = cli.uid();
        match cli.delete_playlist(kind).await {
            Ok(()) => {
                {
                    let mut st = self.state.write();
                    let pl_key = format!("pl:{uid}:{kind}");
                    st.settings.custom_names.remove(&pl_key);
                    st.settings.pinned_items.retain(|k| k != &pl_key);
                    st.settings.remove_item_from_folders(&pl_key);
                    let _ = st.settings.save();
                }
                self.emit(CoreNotification::PlaylistDeleted {
                    owner_uid: uid,
                    kind,
                });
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
                let already_present = pl.tracks.iter().any(|e| {
                    e.id == track.id || e.track.as_ref().is_some_and(|t| t.id == track.id)
                });
                if already_present {
                    self.emit(CoreNotification::Toast(format!(
                        "Трек уже есть в «{}»",
                        pl.title
                    )));
                    return;
                }
                match cli
                    .playlist_add_track(kind, pl.revision, &track.id, track.album_id())
                    .await
                {
                    Ok(updated) => {
                        self.emit(CoreNotification::Toast(format!(
                            "Добавлено в «{}»",
                            updated.title
                        )));
                        self.emit(CoreNotification::PlaylistLoaded(updated));
                        self.sync_library().await;
                    }
                    Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка добавления: {e}"))),
                }
            }
            Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка плейлиста: {e}"))),
        }
    }

    pub async fn deduplicate_playlist(self: &Arc<Self>, kind: u64) {
        let Some(cli) = self.client() else { return };
        let owner_uid = cli.uid();
        let Ok(mut pl) = cli.get_playlist(owner_uid, kind).await else {
            self.emit(CoreNotification::Toast("Не удалось загрузить плейлист".into()));
            return;
        };
        let mut seen = HashSet::new();
        let mut dup_indices = Vec::new();
        for (i, item) in pl.tracks.iter().enumerate() {
            let tid = item
                .track
                .as_ref()
                .map(|t| t.id.as_str())
                .unwrap_or(item.id.as_str());
            if !seen.insert(tid.to_string()) {
                dup_indices.push(i);
            }
        }
        if dup_indices.is_empty() {
            self.emit(CoreNotification::Toast("Дубликатов не найдено".into()));
            return;
        }
        let mut removed = 0usize;
        for idx in dup_indices.into_iter().rev() {
            match cli.playlist_remove_track(kind, pl.revision, idx).await {
                Ok(updated) => {
                    pl = updated;
                    removed += 1;
                }
                Err(e) => {
                    self.emit(CoreNotification::Toast(format!(
                        "Удалено {removed} дубл., затем ошибка: {e}"
                    )));
                    break;
                }
            }
        }
        if removed > 0 {
            self.emit(CoreNotification::Toast(format!(
                "Удалено дубликатов: {removed}"
            )));
            self.emit(CoreNotification::PlaylistLoaded(pl));
            self.sync_library().await;
        }
    }

    pub async fn remove_track_from_playlist(
        self: &Arc<Self>,
        kind: u64,
        hint_index: usize,
        expected_track_id: Option<String>,
    ) {
        let Some(cli) = self.client() else { return };
        let owner_uid = cli.uid();
        match cli.get_playlist(owner_uid, kind).await {
            Ok(pl) => {
                let server_index = if let Some(ref tid) = expected_track_id {
                    let hint_matches = pl
                        .tracks
                        .get(hint_index)
                        .is_some_and(|e| e.id == *tid || e.track.as_ref().is_some_and(|t| t.id == *tid));
                    if hint_matches {
                        Some(hint_index)
                    } else {
                        pl.tracks
                            .iter()
                            .position(|e| e.id == *tid || e.track.as_ref().is_some_and(|t| t.id == *tid))
                    }
                } else {
                    (hint_index < pl.tracks.len()).then_some(hint_index)
                };
                let Some(idx) = server_index else {
                    self.emit(CoreNotification::Toast("Трек уже отсутствует в плейлисте".into()));
                    self.emit(CoreNotification::PlaylistLoaded(pl));
                    return;
                };
                match cli.playlist_remove_track(kind, pl.revision, idx).await {
                    Ok(updated) => {
                        self.emit(CoreNotification::Toast("Трек удалён из плейлиста".into()));
                        self.emit(CoreNotification::PlaylistLoaded(updated));
                        self.sync_library().await;
                    }
                    Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка удаления: {e}"))),
                }
            }
            Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка плейлиста: {e}"))),
        }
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
                {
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
                    }
                }
                self.send_rotor_feedback(if already { "unlike" } else { "like" }, &track.id, None);
                self.sync_mobile_browse_tree();
                self.emit(CoreNotification::LibraryUpdated);
                if already {
                    self.emit(CoreNotification::UnlikedTrack { track });
                }
            }
            Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка лайка: {e}"))),
        }
    }

    pub async fn toggle_like_artist(self: &Arc<Self>, artist: noctune_api::Artist) {
        let Some(cli) = self.client() else { return };
        let already = self
            .state
            .read()
            .liked_artists
            .iter()
            .any(|a| a.id == artist.id);
        let res = if already {
            cli.unlike_artist(&artist.id).await
        } else {
            cli.like_artist(&artist.id).await
        };
        match res {
            Ok(()) => {
                {
                    let mut st = self.state.write();
                    if already {
                        st.liked_artists.retain(|a| a.id != artist.id);
                    } else if !st.liked_artists.iter().any(|a| a.id == artist.id) {
                        st.liked_artists.insert(0, artist.clone());
                    }
                }
                self.emit(CoreNotification::LibraryUpdated);
                self.emit(CoreNotification::Toast(if already {
                    format!("«{}» убран из любимых артистов", artist.name)
                } else {
                    format!("«{}» добавлен в любимые артисты", artist.name)
                }));
            }
            Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка артиста: {e}"))),
        }
    }

    pub async fn toggle_like_album(self: &Arc<Self>, album: noctune_api::Album) {
        let Some(cli) = self.client() else { return };
        let already = self
            .state
            .read()
            .liked_albums
            .iter()
            .any(|a| a.id == album.id);
        let res = if already {
            cli.unlike_album(&album.id).await
        } else {
            cli.like_album(&album.id).await
        };
        match res {
            Ok(()) => {
                {
                    let mut st = self.state.write();
                    if already {
                        st.liked_albums.retain(|a| a.id != album.id);
                        let key = format!("alb:{}", album.id);
                        st.settings.pinned_items.retain(|k| k != &key);
                        st.settings.remove_item_from_folders(&key);
                        let _ = st.settings.save();
                    } else if !st.liked_albums.iter().any(|a| a.id == album.id) {
                        st.liked_albums.insert(0, album.clone());
                    }
                }
                self.emit(CoreNotification::LibraryUpdated);
                self.emit(CoreNotification::Toast(if already {
                    format!("Альбом «{}» убран из медиатеки", album.title)
                } else {
                    format!("Альбом «{}» сохранён в медиатеку", album.title)
                }));
            }
            Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка альбома: {e}"))),
        }
    }

    pub async fn ensure_album_liked(self: &Arc<Self>, album: noctune_api::Album) {
        let already = self
            .state
            .read()
            .liked_albums
            .iter()
            .any(|a| a.id == album.id);
        if !already {
            self.toggle_like_album(album).await;
        }
    }

    pub async fn toggle_like_playlist(self: &Arc<Self>, playlist: noctune_api::Playlist) {
        let Some(cli) = self.client() else { return };
        let owner_uid = playlist.owner_uid();
        let kind = playlist.kind;
        if owner_uid == cli.uid() {
            return;
        }
        let already = self
            .state
            .read()
            .playlists
            .iter()
            .any(|p| p.owner_uid() == owner_uid && p.kind == kind);
        let res = if already {
            cli.unlike_playlist(owner_uid, kind).await
        } else {
            cli.like_playlist(owner_uid, kind).await
        };
        match res {
            Ok(()) => {
                {
                    let mut st = self.state.write();
                    if already {
                        st.playlists
                            .retain(|p| !(p.owner_uid() == owner_uid && p.kind == kind));
                        let key = format!("pl:{owner_uid}:{kind}");
                        st.settings.pinned_items.retain(|k| k != &key);
                        st.settings.remove_item_from_folders(&key);
                        let _ = st.settings.save();
                    } else if !st
                        .playlists
                        .iter()
                        .any(|p| p.owner_uid() == owner_uid && p.kind == kind)
                    {
                        st.playlists.push(playlist.clone());
                    }
                }
                self.emit(CoreNotification::LibraryUpdated);
                self.emit(CoreNotification::Toast(if already {
                    format!("Плейлист «{}» убран из медиатеки", playlist.title)
                } else {
                    format!("Плейлист «{}» сохранён в медиатеку", playlist.title)
                }));
            }
            Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка плейлиста: {e}"))),
        }
    }

    pub async fn ensure_playlist_liked(self: &Arc<Self>, playlist: noctune_api::Playlist) {
        let already = self
            .state
            .read()
            .playlists
            .iter()
            .any(|p| p.owner_uid() == playlist.owner_uid() && p.kind == playlist.kind);
        if !already {
            self.toggle_like_playlist(playlist).await;
        }
    }

    pub async fn fetch_tracks_by_ids(self: &Arc<Self>, ids: Vec<String>) {
        let Some(cli) = self.client() else { return };
        if ids.is_empty() {
            return;
        }
        if let Ok(tracks) = cli.get_tracks(&ids).await
            && !tracks.is_empty()
        {
            self.emit(CoreNotification::StatsTracksResolved(tracks));
        }
    }

    pub async fn clear_all_offline_tracks(self: &Arc<Self>) {
        let cache = self.cache.clone();
        match tokio::task::spawn_blocking(move || cache.clear_all_offline_tracks()).await {
            Ok(Ok(count)) => {
                {
                    let mut st = self.state.write();
                    st.offline_ids.clear();
                    st.offline_tracks.clear();
                }
                self.emit(CoreNotification::LibraryUpdated);
                self.emit(CoreNotification::Toast(if count == 0 {
                    "Офлайн-кеш уже пуст".into()
                } else {
                    format!("Удалено офлайн-треков: {count}")
                }));
            }
            Ok(Err(e)) => {
                self.emit(CoreNotification::Toast(format!(
                    "Ошибка очистки офлайн-кеша: {e}"
                )));
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!(
                    "Ошибка очистки офлайн-кеша: {e}"
                )));
            }
        }
    }

    pub async fn dislike_track(self: &Arc<Self>, track: Track) {
        let Some(cli) = self.client() else { return };
        let (already, was_liked) = {
            let st = self.state.read();
            (
                st.disliked_ids.contains(&track.id),
                st.liked_ids.contains(&track.id),
            )
        };
        let res = if already {
            cli.undislike_track(&track.id).await
        } else {
            cli.dislike_track(&track.id).await
        };
        match res {
            Ok(()) => {
                let mut next_changed = false;
                {
                    let mut st = self.state.write();
                    if already {
                        st.disliked_ids.remove(&track.id);
                    } else {
                        st.disliked_ids.insert(track.id.clone());
                        st.liked_ids.remove(&track.id);
                        st.liked_tracks.retain(|t| t.id != track.id);
                        // Drop upcoming copies of this disliked track from the queue so it won't play.
                        let start = (st.queue_index + 1).min(st.queue.len());
                        if start < st.queue.len() {
                            let old_next = st.queue.get(start).map(|t| t.id.clone());
                            let tail: Vec<Track> = st
                                .queue
                                .drain(start..)
                                .filter(|t| t.id != track.id)
                                .collect();
                            st.queue.extend(tail);
                            let new_next = st.queue.get(start).map(|t| t.id.clone());
                            next_changed = old_next != new_next;
                            st.queue_revision = st.queue_revision.wrapping_add(1);
                        }
                    }
                }
                if !already {
                    let rev = *self.liked_revision.read();
                    let likes_copy = self.state.read().liked_tracks.clone();
                    let _ = self.cache.save_liked_tracks(rev, &likes_copy);
                }
                self.emit(CoreNotification::LibraryUpdated);
                self.send_rotor_feedback(
                    if already { "undislike" } else { "dislike" },
                    &track.id,
                    None,
                );
                if already {
                    self.emit(CoreNotification::Toast("Дизлайк снят".into()));
                } else {
                    self.emit(CoreNotification::DislikedTrack {
                        track: track.clone(),
                        was_liked,
                    });
                    let is_cur = self
                        .state
                        .read()
                        .current_track
                        .as_ref()
                        .map(|t| t.id == track.id)
                        .unwrap_or(false);
                    if is_cur {
                        #[cfg(target_os = "android")]
                        self.mobile_skip(true, true).await;
                        #[cfg(not(target_os = "android"))]
                        self.next_track().await;
                    } else if next_changed {
                        self.clear_preload_sync();
                        self.maybe_preload_next().await;
                    }
                }
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!("Ошибка дизлайка: {e}")));
            }
        }
    }

    pub async fn undo_dislike_track(self: &Arc<Self>, track: Track, restore_like: bool) {
        let Some(cli) = self.client() else { return };
        if let Err(e) = cli.undislike_track(&track.id).await {
            self.emit(CoreNotification::Toast(format!(
                "Не удалось отменить дизлайк: {e}"
            )));
            return;
        }
        if restore_like {
            let _ = cli.like_track(&track.id).await;
        }
        {
            let mut st = self.state.write();
            st.disliked_ids.remove(&track.id);
            if restore_like {
                st.liked_ids.insert(track.id.clone());
                if !st.liked_tracks.iter().any(|t| t.id == track.id) {
                    st.liked_tracks.insert(0, track.clone());
                }
            }
        }
        if restore_like {
            let rev = *self.liked_revision.read();
            let likes_copy = self.state.read().liked_tracks.clone();
            let _ = self.cache.save_liked_tracks(rev, &likes_copy);
        }
        self.send_rotor_feedback("undislike", &track.id, None);
        self.emit(CoreNotification::LibraryUpdated);
        self.emit(CoreNotification::Toast(if restore_like {
            format!("«{}» возвращён в любимые", track.title)
        } else {
            "Дизлайк отменён".into()
        }));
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
            let mut bytes = cli
                .http()
                .get(&url)
                .send()
                .await?
                .error_for_status()?
                .bytes()
                .await?
                .to_vec();
            if info.transport == "encraw"
                && let Some(ref key_hex) = info.key {
                    let key = decode_hex_key(key_hex)?;
                    decrypt_encraw_in_place(&key, 0, &mut bytes);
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
        if let Err(e) = self.cache.remove_offline_track(track_id) {
            tracing::warn!("Failed to remove download: {e}");
            self.emit(CoreNotification::Toast("Не удалось удалить загрузку".into()));
            return;
        }
        let offline_list = self.cache.list_offline_tracks();
        let mut st = self.state.write();
        st.offline_ids = offline_list.iter().map(|(t, _)| t.id.clone()).collect();
        st.offline_tracks = offline_list
            .into_iter()
            .map(|(t, e)| (t, e.size_bytes))
            .collect();
        drop(st);
        self.emit(CoreNotification::LibraryUpdated);
        self.emit(CoreNotification::Toast("Трек удалён из загрузок".into()));
    }

    pub async fn refresh_ynison(self: &Arc<Self>, notify_result: bool) {
        let Some(cli) = self.client() else {
            if notify_result {
                self.emit(CoreNotification::Toast("Ynison: нет активной сессии".into()));
            }
            return;
        };
        let yn = YnisonClient::new(cli.token());
        match yn.pull_state().await {
            Ok(snap) => {
                let devices = snap.device_count;
                {
                    let mut st = self.state.write();
                    if (cfg!(target_os = "android") && !st.settings.ynison_enabled)
                        || self.client().is_none_or(|current| current.token() != cli.token())
                    {
                        return;
                    }
                    st.ynison = Some(snap.clone());
                }
                self.emit(CoreNotification::YnisonUpdated(snap));
                if notify_result {
                    self.emit(CoreNotification::Toast(format!(
                        "Ynison синхронизирован · устройств: {devices}"
                    )));
                }
            }
            Err(e) => {
                tracing::debug!("Ynison sync skipped: {e:#}");
                if notify_result {
                    self.emit(CoreNotification::Toast(format!("Ошибка Ynison: {e}")));
                }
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
            self.insert_cover_map(&url, disk_path.clone());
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
        self.rt_handle.spawn(async move {
            let res = me.cache.ensure_cover_cached(&url).await;
            me.cover_inflight.write().remove(&url);
            if let Ok(path) = res {
                me.insert_cover_map(&url, path.clone());
                me.maybe_update_current_cover(&url, &path);
                me.emit(CoreNotification::CoverReady { url, path });
                me.push_mpris_now().await;
            }
        });
    }

    fn insert_cover_map(&self, url: &str, path: PathBuf) {
        let cap = if cfg!(target_os = "android") { 256 } else { 512 };
        let mut map = self.cover_map.write();
        if map.len() >= cap && !map.contains_key(url) {
            let st = self.state.read();
            let cur_urls: [Option<String>; 2] = [
                st.current_track.as_ref().and_then(|t| t.cover_url(300)),
                st.current_track.as_ref().and_then(|t| t.cover_url(600)),
            ];
            map.retain(|k, _| cur_urls.iter().flatten().any(|u| u == k));
        }
        map.insert(url.to_string(), path);
    }

    pub fn trim_on_background(&self) {
        self.cache.trim_memory();
        let (cur_urls, is_playing, cur_id, next_id) = {
            let st = self.state.read();
            let urls: [Option<String>; 2] = [
                st.current_track.as_ref().and_then(|t| t.cover_url(300)),
                st.current_track.as_ref().and_then(|t| t.cover_url(600)),
            ];
            let cur_id = st.current_track.as_ref().map(|t| t.id.clone());
            let next_id = st.queue.get(st.queue_index + 1).map(|t| t.id.clone());
            (urls, st.is_playing, cur_id, next_id)
        };
        self.cover_map
            .write()
            .retain(|k, _| cur_urls.iter().flatten().any(|u| u == k));
        if !is_playing {
            let mut st = self.state.write();
            if st.dj_analyses.len() > 8 {
                st.dj_analyses.retain(|id, _| {
                    cur_id.as_deref() == Some(id.as_str())
                        || next_id.as_deref() == Some(id.as_str())
                });
            }
            if st.wave_track_params.len() > 16 {
                st.wave_track_params.retain(|id, _| {
                    cur_id.as_deref() == Some(id.as_str())
                        || next_id.as_deref() == Some(id.as_str())
                });
            }
        }
        let mut unc = self.uncensor_cache.write();
        if unc.len() > 64 {
            unc.clear();
        }
    }

    pub fn trim_mobile_artwork(&self, budget: u64) -> Result<bool> {
        let removed = self.cache.trim_cover_cache(budget)?;
        if removed.is_empty() { return Ok(false); }
        self.cover_map.write().retain(|_, path| !removed.contains(path));
        let mut st = self.state.write();
        if st.current_cover_path.as_ref().is_some_and(|p| removed.contains(p)) {
            st.current_cover_path = None;
        }
        Ok(true)
    }

    pub fn clear_cover_cache(&self) -> Result<()> {
        self.cover_map.write().clear();
        self.cover_inflight.write().clear();
        self.state.write().current_cover_path = None;
        self.cache.clear_cover_cache()
    }

    pub(super) fn maybe_update_current_cover(&self, url: &str, path: &std::path::Path) {
        let mut st = self.state.write();
        if let Some(ref cur) = st.current_track
            && (cur.cover_url(300).as_deref() == Some(url)
                || cur.cover_url(600).as_deref() == Some(url))
            {
                st.current_cover_path = Some(path.to_path_buf());
            }
    }

}
