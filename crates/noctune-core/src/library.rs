use crate::media_sync::track_to_compact;
use crate::{CoreNotification, PlayerCore};
use anyhow::Result;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use noctune_api::{
    clear_auth, decode_hex_key, decrypt_encraw_in_place, exchange_x_token_for_music_token,
    load_saved_auth, poll_device_token, poll_magic_qr, refresh_oauth_token, request_device_code,
    revoke_oauth_token, save_auth, stable_device_id, start_magic_qr, AccountStatus, Album,
    ArtistBriefInfo, ArtistDirectAlbumsResponse, DeviceCodeResponse, DevicePollResult,
    LandingBlock, LandingEntity, LandingResponse, MagicQrPollResult, MagicQrSession,
    NoctuneApiClient, OAuthTokenResponse, StoredAuth, Track, YnisonClient,
};
use noctune_audio::AudioCommand;
use noctune_connect_proto::{PlaybackContext, RemotePlaybackCmd};

/// Bounded FIFO map of cover URL -> cached disk path.
/// Intentionally decoupled from `PlayerCore::state` so `cached_cover_path` / `insert_cover_map`
/// can NEVER acquire `state.read()` while a caller already holds `state.read()` (avoiding
/// write-preferring `parking_lot::RwLock` self-deadlock and AB-BA lock inversion).
#[derive(Default)]
pub(crate) struct CoverMap {
    entries: HashMap<String, PathBuf>,
    order: VecDeque<String>,
}

impl CoverMap {
    pub(crate) fn get(&self, url: &str) -> Option<&PathBuf> {
        self.entries.get(url)
    }

    pub(crate) fn insert_bounded(&mut self, url: &str, path: PathBuf, cap: usize) {
        if self.entries.contains_key(url) {
            self.entries.insert(url.to_string(), path);
            return;
        }
        while self.entries.len() >= cap {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            } else {
                self.entries.clear();
                break;
            }
        }
        let key = url.to_string();
        self.entries.insert(key.clone(), path);
        self.order.push_back(key);
    }

    pub(crate) fn remove(&mut self, url: &str) {
        if self.entries.remove(url).is_some() {
            self.order.retain(|k| k != url);
        }
    }

    pub(crate) fn retain(&mut self, mut f: impl FnMut(&String, &mut PathBuf) -> bool) {
        self.entries.retain(|k, v| f(k, v));
        self.order.retain(|k| self.entries.contains_key(k));
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

/// Bounded page size for `GET /artists/{id}/direct-albums` (always passed explicitly so
/// prolific artists like Mozart never return thousands of albums in a single response).
pub const ARTIST_ALBUMS_PAGE_SIZE: u32 = 60;

/// Maximum number of new releases resolved from `GET /landing3/new-releases` + `POST /albums`.
pub const LANDING_NEW_RELEASES_LIMIT: usize = 100;

/// Merges `brief-info` with `direct-albums` (sorted newest-first), preserving `popular_album_ids`
/// and falling back to `last_releases` + `brief.albums` sorted by release date when `direct-albums` fails.
/// Never merges `also_albums` into `albums` to avoid duplicate compilation editions.
pub(crate) fn merge_artist_releases(
    brief: &mut ArtistBriefInfo,
    direct: Option<ArtistDirectAlbumsResponse>,
) {
    let mut seen_pop = HashSet::new();
    brief.popular_album_ids = brief
        .albums
        .iter()
        .filter(|a| !a.id.is_empty() && seen_pop.insert(a.id.clone()))
        .map(|a| a.id.clone())
        .collect();

    // Deduplicate and sort last_releases newest-first.
    let mut seen_last = HashSet::new();
    brief
        .last_releases
        .retain(|a| !a.id.is_empty() && seen_last.insert(a.id.clone()));
    brief
        .last_releases
        .sort_by_key(|a| std::cmp::Reverse(a.release_sort_key()));

    let use_direct = direct
        .as_ref()
        .is_some_and(|d| !d.albums.is_empty() || (brief.albums.is_empty() && brief.last_releases.is_empty()));

    if use_direct && let Some(direct_resp) = direct {
        let mut merged = Vec::with_capacity(direct_resp.albums.len() + brief.last_releases.len());
        let mut seen = HashSet::new();

        // Prepend any brand-new release from `lastReleases` not yet present in `direct-albums`
        // (or ahead of the first page).
        let mut prepended = false;
        {
            let direct_ids: HashSet<&str> = direct_resp
                .albums
                .iter()
                .filter(|a| !a.id.is_empty())
                .map(|a| a.id.as_str())
                .collect();
            for lr in &brief.last_releases {
                if !direct_ids.contains(lr.id.as_str()) && seen.insert(lr.id.clone()) {
                    merged.push(lr.clone());
                    prepended = true;
                }
            }
        }
        for alb in direct_resp.albums {
            if alb.id.is_empty() || seen.insert(alb.id.clone()) {
                merged.push(alb);
            }
        }
        // Keep newest-first strictly consistent if any `last_releases` were prepended.
        if prepended {
            merged.sort_by_key(|a| std::cmp::Reverse(a.release_sort_key()));
        }
        brief.albums = merged;
        brief.albums_pager = Some(direct_resp.pager);
    } else {
        let mut merged = Vec::with_capacity(brief.last_releases.len() + brief.albums.len());
        let mut seen = HashSet::new();
        for alb in brief
            .last_releases
            .iter()
            .cloned()
            .chain(std::mem::take(&mut brief.albums))
        {
            if alb.id.is_empty() || seen.insert(alb.id.clone()) {
                merged.push(alb);
            }
        }
        merged.sort_by_key(|a| std::cmp::Reverse(a.release_sort_key()));
        brief.albums = merged;
        brief.albums_pager = None;
    }
}

/// Replaces/expands the `new-releases` block in `LandingResponse` with up to 100 full `Album`
/// objects resolved via `GET /landing3/new-releases` + `POST /albums`, preserving order and any
/// original block entries not present in the expanded list.
pub(crate) fn merge_landing_new_releases(
    resp: &mut LandingResponse,
    expanded: Option<(String, Vec<Album>)>,
) {
    let Some((expanded_title, albums)) = expanded else {
        return;
    };
    if albums.is_empty() {
        return;
    }
    let mut seen = HashSet::with_capacity(albums.len());
    let mut entities = Vec::with_capacity(albums.len());
    for alb in albums {
        if !alb.id.is_empty() && !seen.insert(alb.id.clone()) {
            continue;
        }
        if let Ok(data) = serde_json::to_value(&alb) {
            entities.push(LandingEntity {
                id: alb.id,
                entity_type: "album".to_string(),
                data,
            });
        }
    }
    if entities.is_empty() {
        return;
    }
    if let Some(block) = resp
        .blocks
        .iter_mut()
        .find(|b| b.block_type == "new-releases")
    {
        for orig in std::mem::take(&mut block.entities) {
            let orig_id = serde_json::from_value::<Album>(orig.data.clone())
                .ok()
                .map(|a| a.id)
                .filter(|id| !id.is_empty());
            if orig_id.as_deref().is_none_or(|id| seen.insert(id.to_string())) {
                entities.push(orig);
            }
        }
        block.entities = entities;
        if block.title.trim().is_empty() {
            block.title = expanded_title;
        }
    } else {
        resp.blocks.push(LandingBlock {
            id: "new-releases".to_string(),
            block_type: "new-releases".to_string(),
            title: expanded_title,
            entities,
        });
    }
}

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

        // Kick off landing, library & Ynison IN PARALLEL so Home renders in <300ms!
        // Wave settings are fetched lazily when the user opens Wave / AI Playlist.
        let me1 = self.clone();
        self.rt_handle.spawn(async move {
            me1.load_landing().await;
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
        #[cfg(any(target_os = "android", target_os = "ios"))]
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
            st.set_queue_with_fresh_ids(Vec::new());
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
        let (landing_res, new_releases_res) = tokio::join!(
            cli.get_landing(),
            cli.get_new_releases(LANDING_NEW_RELEASES_LIMIT),
        );
        match landing_res {
            Ok(mut resp) => {
                let expanded = match new_releases_res {
                    Ok(nr) => Some(nr),
                    Err(e) => {
                        tracing::warn!("Expanded new-releases fetch failed (keeping landing3 block): {e:#}");
                        None
                    }
                };
                merge_landing_new_releases(&mut resp, expanded);
                self.emit(CoreNotification::LandingLoaded(resp));
            }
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
        self.search_page(query, kind, 0).await;
    }

    pub async fn search_page(self: &Arc<Self>, query: String, kind: String, page: u32) {
        let Some(cli) = self.client() else {
            if page == 0 {
                self.emit(CoreNotification::SearchFailed("Нет активной сессии".into()));
            } else {
                self.emit(CoreNotification::SearchPageFailed("Нет активной сессии".into()));
            }
            return;
        };
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return;
        }
        match cli.search(trimmed, &kind, page).await {
            Ok(res) => {
                if page == 0 {
                    self.emit(CoreNotification::SearchLoaded(res));
                } else {
                    self.emit(CoreNotification::SearchPageLoaded {
                        query: trimmed.to_string(),
                        kind,
                        page,
                        response: res,
                    });
                }
            }
            Err(e) => {
                if page == 0 {
                    self.emit(CoreNotification::SearchFailed(e.to_string()));
                } else {
                    self.emit(CoreNotification::SearchPageFailed(e.to_string()));
                }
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
        let (brief_res, direct_res) = tokio::join!(
            cli.get_artist_brief(&artist_id),
            cli.get_artist_direct_albums(&artist_id, 0, ARTIST_ALBUMS_PAGE_SIZE, "year"),
        );
        match brief_res {
            Ok(mut info) => {
                let direct = match direct_res {
                    Ok(d) => Some(d),
                    Err(e) => {
                        tracing::warn!(
                            "direct-albums failed for artist {artist_id}, falling back to lastReleases + brief.albums: {e:#}"
                        );
                        None
                    }
                };
                merge_artist_releases(&mut info, direct);
                self.emit(CoreNotification::ArtistLoaded(info));
            }
            Err(e) => {
                self.emit(CoreNotification::ArtistLoadFailed {
                    artist_id,
                    error: e.to_string(),
                });
                self.emit(CoreNotification::Toast(format!("Ошибка артиста: {e}")));
            }
        }
    }

    pub async fn load_artist_albums_page(
        self: &Arc<Self>,
        artist_id: String,
        page: u32,
        sort_by: String,
    ) {
        let Some(cli) = self.client() else {
            self.emit(CoreNotification::ArtistAlbumsPageFailed {
                artist_id,
                sort_by,
                error: "Нет активной сессии".into(),
            });
            return;
        };
        match cli
            .get_artist_direct_albums(&artist_id, page, ARTIST_ALBUMS_PAGE_SIZE, &sort_by)
            .await
        {
            Ok(resp) => {
                self.emit(CoreNotification::ArtistAlbumsPageLoaded {
                    artist_id,
                    sort_by,
                    page,
                    pager: resp.pager,
                    albums: resp.albums,
                });
            }
            Err(e) => {
                self.emit(CoreNotification::ArtistAlbumsPageFailed {
                    artist_id,
                    sort_by,
                    error: e.to_string(),
                });
                self.emit(CoreNotification::Toast(format!(
                    "Не удалось загрузить альбомы: {e}"
                )));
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
                let alb_title = alb.title.clone();
                let tracks = alb.all_tracks();
                if tracks.is_empty() {
                    self.emit(CoreNotification::Toast("В альбоме нет доступных треков".into()));
                } else {
                    *self.active_playback_context.write() = PlaybackContext::Album {
                        album_id,
                        title: alb_title,
                    };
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
                let pl_title = pl.title.clone();
                let tracks: Vec<Track> = pl.tracks.into_iter().filter_map(|e| e.track).collect();
                if tracks.is_empty() {
                    self.emit(CoreNotification::Toast("В плейлисте нет треков".into()));
                } else {
                    *self.active_playback_context.write() = PlaybackContext::Playlist {
                        owner_uid,
                        kind,
                        title: pl_title,
                    };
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
            Ok(lyr) => {
                if self
                    .state
                    .read()
                    .current_track
                    .as_ref()
                    .is_some_and(|t| t.id == lyr.track_id)
                {
                    *self.live_lyrics.write() = Some(lyr.clone());
                    *self.live_lyrics_requested.write() = Some(lyr.track_id.clone());
                    self.tick_wake.notify_one();
                }
                self.emit(CoreNotification::LyricsLoaded(lyr));
            }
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
        self.record_user_action();
        if self.playback_target().is_remote() {
            let already = self.state.read().liked_ids.contains(&track.id);
            if self.client().is_some() {
                self.toggle_like_track_local(track.clone()).await;
                self.send_remote_cmd(RemotePlaybackCmd::LikeTrack {
                    track: track_to_compact(&track),
                    liked: Some(!already),
                });
            } else {
                self.send_remote_cmd(RemotePlaybackCmd::LikeTrack {
                    track: track_to_compact(&track),
                    liked: None,
                });
            }
            return;
        }
        self.toggle_like_track_local(track).await;
    }

    pub(crate) async fn toggle_like_track_local(self: &Arc<Self>, track: Track) {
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
                            st.drain_filter_queue_tail(start, |t| t.id != track.id);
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
                        #[cfg(any(target_os = "android", target_os = "ios"))]
                        self.mobile_skip(true, true).await;
                        #[cfg(not(any(target_os = "android", target_os = "ios")))]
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
                    if (cfg!(any(target_os = "android", target_os = "ios")) && !st.settings.ynison_enabled)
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

    /// Fast O(1) in-memory check for an already-cached cover without touching disk or spawning tasks.
    pub fn cached_cover_path(&self, url: &str) -> Option<PathBuf> {
        if let Some(p) = self.cover_map.read().get(url).cloned() {
            return Some(p);
        }
        if let Some(disk_path) = self.cache.existing_cover_path(url) {
            self.insert_cover_map(url, disk_path.clone());
            return Some(disk_path);
        }
        None
    }

    pub fn request_cover(self: &Arc<Self>, url: String) {
        if let Some(p) = self.cover_map.read().get(&url).cloned() {
            self.emit(CoreNotification::CoverReady { url, path: p });
            return;
        }
        if let Some(disk_path) = self.cache.existing_cover_path(&url) {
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
        let cap = if cfg!(any(target_os = "android", target_os = "ios")) { 256 } else { 512 };
        self.cover_map.write().insert_bounded(url, path, cap);
    }

    /// Evict a missing or corrupt cover from both in-memory `cover_map` and disk/`cover_index`
    /// so subsequent requests can re-download a fresh copy.
    pub fn invalidate_cover(&self, url: Option<&str>, path: &Path) {
        {
            let mut map = self.cover_map.write();
            if let Some(u) = url {
                map.remove(u);
            }
            map.retain(|_, p| p.as_path() != path);
        }
        self.cache.invalidate_cover_path(path);
        if let Some(u) = url {
            self.cache.invalidate_cover(u);
        }
        if let Some(mut st) = self.state.try_write()
            && st.current_cover_path.as_deref() == Some(path)
        {
            st.current_cover_path = None;
        }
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
            unc.shrink_to_fit();
        }
    }

    pub fn storage_usage_bytes(&self) -> (u64, u64) {
        let (covers, offline) = self.cache.cache_usage_bytes();
        (covers.saturating_add(self.stream_cache.total_bytes()), offline)
    }

    pub fn stream_cache_bytes(&self) -> u64 {
        self.stream_cache.total_bytes()
    }

    pub fn trim_mobile_artwork(&self, budget: u64) -> Result<bool> {
        let stream_cleared = if budget == 0 {
            let had_stream = self.stream_cache.total_bytes() > 0;
            let _ = self.stream_cache.clear();
            had_stream
        } else {
            false
        };
        let removed = self.cache.trim_cover_cache(budget)?;
        if removed.is_empty() {
            return Ok(stream_cleared);
        }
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
        let _ = self.stream_cache.clear();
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

#[cfg(test)]
mod tests {
    use super::*;
    use noctune_api::{Artist, Pager};

    fn make_album(id: &str, title: &str, date: &str, album_type: Option<&str>) -> Album {
        Album {
            id: id.into(),
            title: title.into(),
            year: date.get(..4).and_then(|y| y.parse().ok()),
            release_date: Some(date.into()),
            album_type: album_type.map(str::to_string),
            ..Default::default()
        }
    }

    #[test]
    fn merge_artist_releases_replaces_rating_capped_brief_with_direct_albums() {
        let mut brief = ArtistBriefInfo {
            artist: Artist {
                id: "6373919".into(),
                name: "плм".into(),
                ..Default::default()
            },
            albums: vec![
                make_album("10", "old hit 1", "2023-05-01T00:00:00+03:00", None),
                make_album("11", "old hit 2", "2022-03-01T00:00:00+03:00", None),
            ],
            also_albums: vec![make_album("999", "compilation", "2025-01-01", None)],
            last_releases: vec![make_album(
                "45451495",
                "коммершл",
                "2026-12-18T00:00:00+03:00",
                None,
            )],
            ..Default::default()
        };
        let direct = ArtistDirectAlbumsResponse {
            pager: Pager {
                page: 0,
                per_page: 60,
                total: 29,
            },
            albums: vec![
                make_album("45451495", "коммершл", "2026-12-18T00:00:00+03:00", None),
                make_album("45000001", "новый сингл", "2026-11-01T00:00:00+03:00", Some("single")),
                make_album("10", "old hit 1", "2023-05-01T00:00:00+03:00", None),
            ],
        };

        merge_artist_releases(&mut brief, Some(direct));
        assert_eq!(brief.albums.len(), 3);
        assert_eq!(brief.albums[0].id, "45451495");
        assert_eq!(brief.albums[0].title, "коммершл");
        assert_eq!(brief.popular_album_ids, vec!["10", "11"]);
        assert_eq!(brief.albums_pager.as_ref().map(|p| p.total), Some(29));
        // `also_albums` stays separate, never naively merged into `albums`.
        assert_eq!(brief.also_albums.len(), 1);
        assert!(!brief.albums.iter().any(|a| a.id == "999"));
    }

    #[test]
    fn merge_artist_releases_prepends_missing_last_release_and_falls_back_on_error() {
        // Case 1: direct-albums fails -> falls back to last_releases + brief.albums sorted newest-first.
        let mut fallback = ArtistBriefInfo {
            albums: vec![
                make_album("10", "old 2022", "2022-01-01", None),
                make_album("11", "mid 2024", "2024-06-10", None),
            ],
            last_releases: vec![
                make_album("45451495", "коммершл", "2026-12-18T00:00:00+03:00", None),
                make_album("11", "mid 2024", "2024-06-10", None),
            ],
            ..Default::default()
        };
        merge_artist_releases(&mut fallback, None);
        let ids: Vec<&str> = fallback.albums.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, vec!["45451495", "11", "10"]);
        assert!(fallback.albums_pager.is_none());

        // Case 2: direct-albums succeeds but hasn't indexed a brand-new lastRelease yet.
        let mut stale_direct = ArtistBriefInfo {
            last_releases: vec![make_album(
                "45451495",
                "коммершл",
                "2026-12-18T00:00:00+03:00",
                None,
            )],
            ..Default::default()
        };
        let direct = ArtistDirectAlbumsResponse {
            pager: Pager {
                page: 0,
                per_page: 60,
                total: 1,
            },
            albums: vec![make_album("100", "older", "2025-12-01", None)],
        };
        merge_artist_releases(&mut stale_direct, Some(direct));
        let ids2: Vec<&str> = stale_direct.albums.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids2, vec!["45451495", "100"]);
    }

    #[test]
    fn merge_landing_new_releases_expands_and_deduplicates_block() {
        let orig_album = make_album("1", "From landing3", "2026-12-18", Some("single"));
        let extra_orig = make_album("999", "Extra from landing3", "2026-12-17", None);
        let mut resp = LandingResponse {
            blocks: vec![LandingBlock {
                id: "new-releases".into(),
                block_type: "new-releases".into(),
                title: "Новые релизы".into(),
                entities: vec![
                    LandingEntity {
                        id: "1".into(),
                        entity_type: "album".into(),
                        data: serde_json::to_value(&orig_album).unwrap(),
                    },
                    LandingEntity {
                        id: "999".into(),
                        entity_type: "album".into(),
                        data: serde_json::to_value(&extra_orig).unwrap(),
                    },
                ],
            }],
        };

        let expanded = vec![
            make_album("1", "From landing3", "2026-12-18", Some("single")),
            make_album("45451495", "коммершл", "2026-12-18", None),
        ];
        merge_landing_new_releases(&mut resp, Some(("Новые релизы".into(), expanded)));
        let block = resp
            .blocks
            .iter()
            .find(|b| b.block_type == "new-releases")
            .unwrap();
        let ids: Vec<String> = block
            .entities
            .iter()
            .map(|e| serde_json::from_value::<Album>(e.data.clone()).unwrap().id)
            .collect();
        assert_eq!(ids, vec!["1", "45451495", "999"]);
    }

    #[tokio::test]
    #[ignore = "live read-only probe against Yandex Music API (requires local saved auth)"]
    async fn live_yandex_artist_direct_albums_and_expanded_new_releases() {
        let Some(saved) = load_saved_auth() else {
            eprintln!("SKIP: no local saved auth found");
            return;
        };
        let cli = NoctuneApiClient::new(saved.token, saved.uid).expect("api client");

        // 1. Artist `плм` (6373919): direct-albums + brief-info merge must surface `коммершл` (45451495) at #1.
        let (brief_res, direct_res) = tokio::join!(
            cli.get_artist_brief("6373919"),
            cli.get_artist_direct_albums("6373919", 0, ARTIST_ALBUMS_PAGE_SIZE, "year"),
        );
        let mut brief = brief_res.expect("brief-info");
        let direct = direct_res.expect("direct-albums");
        eprintln!(
            "brief.albums={}, brief.last_releases={}, direct.albums={}, pager={:?}",
            brief.albums.len(),
            brief.last_releases.len(),
            direct.albums.len(),
            direct.pager
        );
        merge_artist_releases(&mut brief, Some(direct));
        assert!(
            brief.albums.len() > 9,
            "expected >9 releases after direct-albums merge, got {}",
            brief.albums.len()
        );
        assert!(
            brief.albums.iter().any(|a| a.id == "45451495"),
            "expected album 45451495 (коммершл) in artist albums"
        );
        let top = &brief.albums[0];
        eprintln!(
            "Top release: id={} title={} type={:?} date={:?} full_album={}",
            top.id,
            top.display_title(),
            top.album_type,
            top.release_date,
            top.is_full_album()
        );

        // 2. Explicit pagination cap check (`page-size=5`).
        let page0 = cli
            .get_artist_direct_albums("6373919", 0, 5, "year")
            .await
            .expect("direct-albums page-size=5");
        assert_eq!(page0.albums.len(), 5);
        assert!(page0.pager.has_more());

        // 3. Expanded landing new-releases (GET /landing3/new-releases + POST /albums).
        let (landing_res, nr_res) = tokio::join!(
            cli.get_landing(),
            cli.get_new_releases(LANDING_NEW_RELEASES_LIMIT),
        );
        let mut landing = landing_res.expect("get_landing");
        let nr = nr_res.expect("get_new_releases");
        let full_count = nr.1.iter().filter(|a| a.is_full_album()).count();
        let has_45451495 = nr.1.iter().any(|a| a.id == "45451495");
        eprintln!(
            "new_releases: total={}, full_albums={}, contains_45451495={}",
            nr.1.len(),
            full_count,
            has_45451495
        );
        assert!(nr.1.len() >= 50, "expected >= 50 new releases, got {}", nr.1.len());
        assert!(full_count > 0);
        merge_landing_new_releases(&mut landing, Some(nr));
        let nr_block = landing
            .blocks
            .iter()
            .find(|b| b.block_type == "new-releases")
            .expect("new-releases block");
        assert!(nr_block.entities.len() >= 50);

        // 4. AlbumWithTracks metadata + tracks.
        let alb = cli
            .get_album_with_tracks("45451495")
            .await
            .expect("album 45451495");
        assert_eq!(alb.id, "45451495");
        assert!(!alb.all_tracks().is_empty());
        assert!(alb.release_date.is_some());
        eprintln!(
            "AlbumWithTracks: title={} tracks={} date={:?} kind={}",
            alb.display_title(),
            alb.all_tracks().len(),
            alb.release_date,
            alb.kind_label()
        );

        // 5. Prolific artist (`9170` Mozart): bounded page-size and `sort-by=rating` vs `year`.
        let (moz_year, moz_rating) = tokio::join!(
            cli.get_artist_direct_albums("9170", 0, ARTIST_ALBUMS_PAGE_SIZE, "year"),
            cli.get_artist_direct_albums("9170", 0, ARTIST_ALBUMS_PAGE_SIZE, "rating"),
        );
        let moz_year = moz_year.expect("mozart year");
        let moz_rating = moz_rating.expect("mozart rating");
        assert_eq!(moz_year.albums.len(), ARTIST_ALBUMS_PAGE_SIZE as usize);
        assert!(moz_year.pager.has_more());
        assert_eq!(moz_rating.albums.len(), ARTIST_ALBUMS_PAGE_SIZE as usize);
        assert!(moz_rating.pager.has_more());
        assert_ne!(
            moz_year.albums[0].id, moz_rating.albums[0].id,
            "rating and year sorts should diverge for prolific artists"
        );

        // 6. Search pagination page 0 vs page 1 (`type=album`).
        let s0 = cli.search("rock", "album", 0).await.expect("search p0");
        let s1 = cli.search("rock", "album", 1).await.expect("search p1");
        let b0 = s0.albums.expect("search p0 albums");
        let b1 = s1.albums.expect("search p1 albums");
        assert!(!b0.results.is_empty());
        assert!(!b1.results.is_empty());
        assert!(b0.has_more(0));
        let ids0: HashSet<&str> = b0.results.iter().map(|a| a.id.as_str()).collect();
        assert!(
            b1.results.iter().any(|a| !ids0.contains(a.id.as_str())),
            "page 1 search albums must introduce new results"
        );
    }

    #[tokio::test]
    async fn insert_cover_map_never_deadlocks_under_write_preferring_state_read_lock() {
        let (_guard, _root) = crate::test_core_lock().await;
        let (core, _rx) = PlayerCore::start(Some("noctune_cover_dl_test"), false)
            .await
            .unwrap();

        // Hold `core.state.read()` AND park a contending writer thread on `core.state.write()`.
        // With write-preferring `parking_lot::RwLock`, ANY re-entrant `core.state.read()` on
        // this thread inside `insert_cover_map` would self-deadlock immediately!
        let state_read = core.state.read();
        let state_for_writer = core.state.clone();
        let writer_ready = Arc::new(std::sync::Barrier::new(2));
        let writer_ready_bg = writer_ready.clone();
        let writer_handle = std::thread::spawn(move || {
            writer_ready_bg.wait();
            let _w = state_for_writer.write();
        });
        writer_ready.wait();
        std::thread::sleep(std::time::Duration::from_millis(20));

        let cap = if cfg!(any(target_os = "android", target_os = "ios")) { 256 } else { 512 };
        for i in 0..(cap + 32) {
            core.insert_cover_map(&format!("https://example.invalid/{i}.jpg"), PathBuf::from(format!("/tmp/{i}.jpg")));
        }
        assert_eq!(core.cover_map.read().len(), cap);
        assert!(core.cover_map.read().get("https://example.invalid/0.jpg").is_none());
        assert!(core.cover_map.read().get(&format!("https://example.invalid/{}.jpg", cap + 31)).is_some());

        drop(state_read);
        writer_handle.join().unwrap();
    }

    #[tokio::test]
    async fn invalidate_cover_clears_memory_index_and_corrupt_file() {
        let (_guard, _root) = crate::test_core_lock().await;
        let (core, _rx) = PlayerCore::start(Some("noctune_cover_inv_test"), false)
            .await
            .unwrap();

        let url = "https://avatars.yandex.net/get-music-content/1/corrupt-cover/300x300";
        let path = core.cache.cover_cache_path(url);
        std::fs::write(&path, [0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]).unwrap();
        core.insert_cover_map(url, path.clone());
        core.state.write().current_cover_path = Some(path.clone());

        core.invalidate_cover(Some(url), &path);

        assert!(core.cover_map.read().get(url).is_none());
        assert!(core.cache.existing_cover_path(url).is_none());
        assert!(!path.exists());
        assert_eq!(core.state.read().current_cover_path, None);
    }
}
