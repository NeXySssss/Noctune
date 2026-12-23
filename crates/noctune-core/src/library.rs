use crate::media_sync::track_to_compact;
use crate::{CoreNotification, PlayerCore, TrackSource, UnifiedSearchResponse};
use anyhow::Result;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use noctune_api::{
    clear_auth, decode_hex_key, decrypt_encraw_in_place, exchange_x_token_for_music_token,
    load_saved_auth, poll_device_token, poll_magic_qr, refresh_oauth_token, request_device_code,
    revoke_oauth_token, save_auth, stable_device_id, start_magic_qr, AccountStatus, Album,
    Artist, ArtistBriefInfo, ArtistDirectAlbumsResponse, DeviceCodeResponse, DevicePollResult,
    LandingBlock, LandingEntity, LandingResponse, MagicQrPollResult, MagicQrSession,
    NoctuneApiClient, OAuthTokenResponse, Playlist, SearchBucket, SearchResponse, StoredAuth,
    Track, YnisonClient,
};
use noctune_audio::{AudioCommand, TrackMediaInput};
use noctune_cache::{
    CanonicalLinkKind, CanonicalTrackLink, HybridPlaylistRecord, is_canonical_track_match,
    normalize_match_text,
};
use noctune_connect_proto::{PlaybackContext, RemotePlaybackCmd};
use noctune_ytmusic::{YtSearchFilter, YtTrack};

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

    /// Unified startup session bootstrap for both Desktop and Mobile:
    /// - In `YoutubeOnly` mode: NEVER requires Yandex auth, immediately loads YT Home & Library,
    ///   restores playback session, and verifies YT transport connectivity.
    /// - In `YandexOnly` / `Hybrid` mode: restores saved Yandex auth or emits `AuthRequired`.
    pub async fn bootstrap_session(self: &Arc<Self>) {
        if self.is_youtube_only() {
            let mode = self.provider_mode();
            self.emit(CoreNotification::ProviderModeChanged(mode));
            let me1 = self.clone();
            self.rt_handle.spawn(async move {
                me1.load_landing().await;
            });
            let me2 = self.clone();
            self.rt_handle.spawn(async move {
                me2.sync_library().await;
            });
            let me3 = self.clone();
            self.rt_handle.spawn(async move {
                me3.restore_playback_after_auth().await;
            });
            let me4 = self.clone();
            self.rt_handle.spawn(async move {
                me4.sync_yt_lan_gateway().await;
                me4.check_yt_connectivity().await;
            });
            return;
        }
        match self.try_restore_saved_auth().await {
            Ok(Some(_)) => {}
            Ok(None) => self.emit(CoreNotification::AuthRequired(None)),
            Err(e) => self.emit(CoreNotification::AuthRequired(Some(e.to_string()))),
        }
    }

    /// Restore Noctune's own saved session on startup, silently renewing expiring/expired tokens
    /// via `refresh_token` or `x_token`. Never reads external apps automatically (opt-in via button).
    pub async fn try_restore_saved_auth(self: &Arc<Self>) -> Result<Option<AccountStatus>> {
        if self.is_youtube_only() {
            return Ok(None);
        }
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
        if self.is_youtube_only() {
            self.sync_yt_only_library().await;
            return;
        }
        let Some(cli) = self.client() else { return };

        // 1. Likes (incremental by revision; preserve locally liked yt: tracks!)
        if let Ok(lib) = cli.get_liked_track_ids().await {
            let existing_yt_likes: Vec<Track> = self
                .state
                .read()
                .liked_tracks
                .iter()
                .filter(|t| t.is_youtube())
                .cloned()
                .collect();
            let mut ids: HashSet<String> = lib.tracks.iter().map(|t| t.id.clone()).collect();
            for yt in &existing_yt_likes {
                ids.insert(yt.id.clone());
            }
            self.state.write().liked_ids = ids;

            let old_rev = *self.liked_revision.read();
            let cached_empty = self.state.read().liked_tracks.is_empty();
            if lib.revision != old_rev || cached_empty {
                let id_list: Vec<String> = lib
                    .tracks
                    .iter()
                    .filter(|t| !t.id.starts_with(noctune_api::YT_ID_PREFIX))
                    .map(|t| t.id.clone())
                    .collect();
                if let Ok(mut tracks) = cli.get_tracks(&id_list).await {
                    for yt in existing_yt_likes {
                        if !tracks.iter().any(|t| t.id == yt.id) {
                            tracks.push(yt);
                        }
                    }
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

        // 3. Playlists (own + liked editorial/yearly/other playlists + local hybrid playlists)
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
                for rec in self.cache.load_hybrid_playlists() {
                    let pl = rec.to_playlist();
                    if seen.insert((pl.owner_uid(), pl.kind)) {
                        merged.push(pl);
                    }
                }
                self.state.write().playlists = merged;
            }
        }

        // 4. Liked albums & artists (preserve any locally liked yt: entries)
        if let Ok(mut albums) = cli.get_liked_albums().await {
            let yt_albums: Vec<Album> = self
                .state
                .read()
                .liked_albums
                .iter()
                .filter(|a| a.is_youtube())
                .cloned()
                .collect();
            for ya in yt_albums {
                if !albums.iter().any(|a| a.id == ya.id) {
                    albums.push(ya);
                }
            }
            self.state.write().liked_albums = albums;
        }
        if let Ok(mut artists) = cli.get_liked_artists().await {
            let yt_artists: Vec<Artist> = self
                .state
                .read()
                .liked_artists
                .iter()
                .filter(|a| a.is_youtube())
                .cloned()
                .collect();
            for ya in yt_artists {
                if !artists.iter().any(|a| a.id == ya.id) {
                    artists.push(ya);
                }
            }
            self.state.write().liked_artists = artists;
        }

        self.sync_mobile_browse_tree();
        self.emit(CoreNotification::LibraryUpdated);
    }

    async fn sync_yt_only_library(self: &Arc<Self>) {
        // 1. Always preserve local YT likes & local/hybrid playlists from SQLite.
        let mut likes: Vec<Track> = self
            .state
            .read()
            .liked_tracks
            .iter()
            .filter(|t| t.is_youtube())
            .cloned()
            .collect();
        let mut playlists: Vec<Playlist> = self
            .cache
            .load_hybrid_playlists()
            .into_iter()
            .map(|rec| rec.to_playlist())
            .collect();
        let mut albums: Vec<Album> = self
            .state
            .read()
            .liked_albums
            .iter()
            .filter(|a| a.is_youtube())
            .cloned()
            .collect();
        let mut artists: Vec<Artist> = self
            .state
            .read()
            .liked_artists
            .iter()
            .filter(|a| a.is_youtube())
            .cloned()
            .collect();

        // 2. When authenticated in YouTube Music, sync real YT Liked Songs (`LM`),
        //    personal library playlists, albums, and artists in parallel!
        if self.is_yt_authenticated() {
            let (lm_res, pls_res, albs_res, arts_res) = tokio::join!(
                self.yt.client().get_liked_songs(),
                self.yt.client().get_library_playlists(),
                self.yt.client().get_library_albums(),
                self.yt.client().get_library_artists(),
            );
            if let Ok(yt_likes) = lm_res {
                let mut seen: HashSet<String> = HashSet::new();
                let mut merged = Vec::with_capacity(yt_likes.len() + likes.len());
                for tr in yt_likes.iter().map(crate::ytmusic::yt_track_to_model) {
                    if seen.insert(tr.id.clone()) {
                        merged.push(tr);
                    }
                }
                for tr in likes {
                    if seen.insert(tr.id.clone()) {
                        merged.push(tr);
                    }
                }
                likes = merged;
            }
            if let Ok(yt_pls) = pls_res {
                let mut seen_kinds: HashSet<u64> = playlists.iter().map(|p| p.kind).collect();
                let mut discovered = self.yt_discovered_playlists.write();
                for yt_pl in yt_pls {
                    if yt_pl.playlist_id.is_empty() || yt_pl.playlist_id == "LM" {
                        continue;
                    }
                    let pl = crate::ytmusic::yt_playlist_to_model(&yt_pl);
                    discovered.insert(pl.kind, pl.clone());
                    if seen_kinds.insert(pl.kind) {
                        playlists.push(pl);
                    }
                }
            }
            if let Ok(yt_albs) = albs_res {
                let mut seen: HashSet<String> = HashSet::new();
                let mut merged = Vec::with_capacity(yt_albs.len() + albums.len());
                for a in yt_albs.iter().map(crate::ytmusic::yt_album_to_model) {
                    if seen.insert(a.id.clone()) {
                        merged.push(a);
                    }
                }
                for a in albums {
                    if seen.insert(a.id.clone()) {
                        merged.push(a);
                    }
                }
                albums = merged;
            }
            if let Ok(yt_arts) = arts_res {
                let mut seen: HashSet<String> = HashSet::new();
                let mut merged = Vec::with_capacity(yt_arts.len() + artists.len());
                for a in yt_arts.iter().map(crate::ytmusic::yt_artist_to_model) {
                    if seen.insert(a.id.clone()) {
                        merged.push(a);
                    }
                }
                for a in artists {
                    if seen.insert(a.id.clone()) {
                        merged.push(a);
                    }
                }
                artists = merged;
            }
        }

        let rev = *self.liked_revision.read();
        let _ = self.cache.save_liked_tracks(rev, &likes);
        {
            let mut st = self.state.write();
            st.liked_ids = likes.iter().map(|t| t.id.clone()).collect();
            st.liked_tracks = likes;
            st.playlists = playlists;
            st.liked_albums = albums;
            st.liked_artists = artists;
        }
        self.sync_mobile_browse_tree();
        self.emit(CoreNotification::LibraryUpdated);
    }

    pub async fn load_landing(self: &Arc<Self>) {
        if self.is_youtube_only() {
            match self.yt.client().get_home_shelves().await {
                Ok(shelves) => {
                    let (resp, discovered_pls) = crate::ytmusic::yt_home_shelves_to_landing(&shelves);
                    if !discovered_pls.is_empty() {
                        let mut map = self.yt_discovered_playlists.write();
                        for pl in discovered_pls {
                            map.insert(pl.kind, pl);
                        }
                    }
                    if resp.blocks.is_empty() {
                        self.emit(CoreNotification::LandingLoadFailed(
                            "YouTube Music не вернул подборки — проверь сеть или прокси в Настройках".into(),
                        ));
                    } else {
                        self.emit(CoreNotification::LandingLoaded(resp));
                    }
                }
                Err(e) => {
                    tracing::warn!("YouTube Music home load failed: {e:#}");
                    self.emit(CoreNotification::LandingLoadFailed(format!(
                        "YouTube Music недоступен: {e}"
                    )));
                }
            }
            return;
        }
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

    pub async fn search_unified(&self, query: &str) {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return;
        }
        let yt_enabled = self.is_youtube_enabled();
        let cli_opt = self.client();
        if cli_opt.is_none() && !yt_enabled {
            self.emit(CoreNotification::SearchFailed("Нет активной сессии".into()));
            return;
        }

        let ym_fut = async {
            match cli_opt {
                Some(ref cli) => Some(cli.search(trimmed, "all", 0).await),
                None => None,
            }
        };
        let yt_fut = async {
            if yt_enabled {
                Some(self.yt.client().search(trimmed, YtSearchFilter::All).await)
            } else {
                None
            }
        };
        let (ym_res, yt_res) = tokio::join!(ym_fut, yt_fut);

        let ym_ok = ym_res.as_ref().and_then(|r| r.as_ref().ok()).cloned();
        let yt_ok = yt_res.as_ref().and_then(|r| r.as_ref().ok()).cloned();

        if ym_ok.is_none() && yt_ok.is_none() {
            let err_msg = ym_res
                .and_then(|r| r.err())
                .map(|e| e.to_string())
                .or_else(|| yt_res.and_then(|r| r.err()).map(|e| e.to_string()))
                .unwrap_or_else(|| "Поиск не удался".to_string());
            self.emit(CoreNotification::SearchFailed(err_msg));
            return;
        }

        let unified = build_unified_search_response(trimmed, ym_ok.as_ref(), yt_ok.as_ref());
        self.state.write().unified_search = Some(unified.clone());
        self.emit(CoreNotification::UnifiedSearchLoaded(unified));
    }

    pub fn switch_unified_search_source(&self, canonical_key: &str) -> Option<TrackSource> {
        let updated = {
            let mut st = self.state.write();
            let resp = st.unified_search.as_mut()?;
            let group = resp
                .tracks
                .iter_mut()
                .find(|g| g.canonical_key == canonical_key)?;
            if !group.can_switch_source() {
                return None;
            }
            group.toggle_source();
            let src = group.selected_source.clone();
            let snap = resp.clone();
            Some((src, snap))
        };
        if let Some((src, snap)) = updated {
            self.emit(CoreNotification::UnifiedSearchLoaded(snap));
            Some(src)
        } else {
            None
        }
    }

    pub async fn search_page(self: &Arc<Self>, query: String, kind: String, page: u32) {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return;
        }
        let (yt_enabled, unified_enabled) = {
            let st = self.state.read();
            (
                st.settings.effective_provider_mode().uses_youtube() && st.settings.yt_music.enabled,
                st.settings.yt_music.unified_search,
            )
        };
        let cli_opt = self.client();

        if page == 0 && yt_enabled && unified_enabled && cli_opt.is_some() && (kind == "all" || kind == "track") {
            let ym_fut = async {
                match cli_opt {
                    Some(ref cli) => Some(cli.search(trimmed, &kind, 0).await),
                    None => None,
                }
            };
            let yt_fut = self.yt.client().search(trimmed, YtSearchFilter::All);
            let (ym_res, yt_res) = tokio::join!(ym_fut, yt_fut);
            let ym_ok = ym_res.as_ref().and_then(|r| r.as_ref().ok()).cloned();
            let yt_ok = yt_res.ok();

            if ym_ok.is_none() && yt_ok.is_none() {
                let err_msg = ym_res
                    .and_then(|r| r.err())
                    .map(|e| e.to_string())
                    .unwrap_or_else(|| "Ошибка поиска".to_string());
                self.emit(CoreNotification::SearchFailed(err_msg.clone()));
                self.emit(CoreNotification::Toast(format!("Ошибка поиска: {err_msg}")));
                return;
            }

            let unified = build_unified_search_response(trimmed, ym_ok.as_ref(), yt_ok.as_ref());
            if !unified.playlists.is_empty() {
                let mut map = self.yt_discovered_playlists.write();
                for pl in &unified.playlists {
                    if pl.owner_uid() == 0 {
                        map.insert(pl.kind, pl.clone());
                    }
                }
            }
            self.state.write().unified_search = Some(unified.clone());
            self.emit(CoreNotification::UnifiedSearchLoaded(unified));

            if let Some(ym) = ym_ok {
                self.emit(CoreNotification::SearchLoaded(ym));
            } else if let Some(ref yt) = yt_ok {
                self.emit(CoreNotification::SearchLoaded(yt_search_to_ym_response(
                    trimmed, yt,
                )));
            }
            return;
        }

        let Some(cli) = cli_opt else {
            if page == 0 && yt_enabled {
                let filter = match kind.as_str() {
                    "album" => YtSearchFilter::Albums,
                    "artist" => YtSearchFilter::Artists,
                    "playlist" => YtSearchFilter::Playlists,
                    "track" => YtSearchFilter::Songs,
                    _ => YtSearchFilter::All,
                };
                match self.yt.client().search(trimmed, filter).await {
                    Ok(yt) => {
                        let unified = build_unified_search_response(trimmed, None, Some(&yt));
                        if !unified.playlists.is_empty() {
                            let mut map = self.yt_discovered_playlists.write();
                            for pl in &unified.playlists {
                                if pl.owner_uid() == 0 {
                                    map.insert(pl.kind, pl.clone());
                                }
                            }
                        }
                        self.state.write().unified_search = Some(unified.clone());
                        self.emit(CoreNotification::UnifiedSearchLoaded(unified));
                        self.emit(CoreNotification::SearchLoaded(yt_search_to_ym_response(
                            trimmed, &yt,
                        )));
                    }
                    Err(e) => {
                        self.emit(CoreNotification::SearchFailed(e.to_string()));
                        self.emit(CoreNotification::Toast(format!("Ошибка поиска: {e}")));
                    }
                }
                return;
            }
            if page == 0 {
                self.emit(CoreNotification::SearchFailed("Нет активной сессии".into()));
            } else {
                self.emit(CoreNotification::SearchPageFailed("Нет активной сессии".into()));
            }
            return;
        };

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

    pub async fn load_yt_versions(&self, track: Track) {
        self.state.write().yt_versions_loading = true;
        if !self.is_youtube_enabled() {
            self.state.write().yt_versions_loading = false;
            self.emit(CoreNotification::YtVersionsFailed {
                track_id: track.id,
                error: "YouTube Music отключён в настройках".into(),
            });
            return;
        }
        let artist = if track.artists.is_empty() {
            String::new()
        } else {
            track.artist_names()
        };
        let base = crate::uncensor::base_title(&track.title);
        let title = if base.is_empty() {
            track.title.clone()
        } else {
            base
        };
        match self.yt.client().search_versions(&artist, &title).await {
            Ok(versions) => {
                {
                    let mut st = self.state.write();
                    st.yt_versions_loading = false;
                    st.yt_versions_for_track = Some((track.id.clone(), versions.clone()));
                }
                self.emit(CoreNotification::YtVersionsLoaded {
                    track_id: track.id,
                    versions,
                });
            }
            Err(e) => {
                self.state.write().yt_versions_loading = false;
                self.emit(CoreNotification::YtVersionsFailed {
                    track_id: track.id,
                    error: e.to_string(),
                });
            }
        }
    }

    pub async fn pin_yt_version(self: &Arc<Self>, ym_track_id: String, yt_track: YtTrack) {
        let ym_id = ym_track_id.trim().to_string();
        let vid = yt_track.video_id.trim().to_string();
        if ym_id.is_empty() || vid.is_empty() {
            return;
        }
        let ym_dur = {
            let st = self.state.read();
            st.current_track
                .iter()
                .chain(st.queue.iter())
                .chain(st.liked_tracks.iter())
                .chain(st.history_tracks.iter())
                .find(|t| t.id == ym_id)
                .map(|t| t.duration_ms)
                .or_else(|| self.cache.get_track(&ym_id).map(|t| t.duration_ms))
                .unwrap_or(0)
        };
        let link = CanonicalTrackLink {
            ym_track_id: ym_id.clone(),
            yt_video_id: vid,
            isrc: None,
            norm_artist: normalize_match_text(&yt_track.artist_names()),
            norm_title: normalize_match_text(&yt_track.title),
            ym_duration_ms: ym_dur,
            yt_duration_ms: yt_track.duration_secs.unwrap_or(0).saturating_mul(1000),
            link_kind: CanonicalLinkKind::Manual,
            yt_codec: None,
            yt_bitrate_kbps: None,
            updated_at: chrono::Utc::now().timestamp(),
        };
        if let Err(e) = self.cache.upsert_canonical_link(&link) {
            self.emit(CoreNotification::Toast(format!(
                "Не удалось закрепить версию: {e}"
            )));
            return;
        }
        self.uncensor_cache.write().remove(&ym_id);
        self.clear_preload_sync();
        self.emit(CoreNotification::LibraryUpdated);
        self.emit(CoreNotification::Toast(format!(
            "Закреплена версия YouTube: {}",
            yt_track.title
        )));
        self.reload_current_track_if_matching(&ym_id);
    }

    pub async fn unpin_yt_version(self: &Arc<Self>, ym_track_id: &str) {
        let ym_id = ym_track_id.trim().to_string();
        if ym_id.is_empty() {
            return;
        }
        let _ = self
            .cache
            .delete_canonical_link(&ym_id, Some(CanonicalLinkKind::Manual));
        self.uncensor_cache.write().remove(&ym_id);
        self.clear_preload_sync();
        self.emit(CoreNotification::LibraryUpdated);
        self.emit(CoreNotification::Toast(
            "Закрепление версии YouTube снято".into(),
        ));
        self.reload_current_track_if_matching(&ym_id);
    }

    pub async fn play_yt_version(self: &Arc<Self>, yt_track: YtTrack) {
        let model = crate::ytmusic::yt_track_to_model(&yt_track);
        let _ = self.cache.upsert_tracks(std::slice::from_ref(&model));
        self.play_queue(vec![model], 0, false).await;
    }

    pub async fn queue_yt_version(self: &Arc<Self>, yt_track: YtTrack, next: bool) {
        let model = crate::ytmusic::yt_track_to_model(&yt_track);
        let _ = self.cache.upsert_tracks(std::slice::from_ref(&model));
        if next {
            self.enqueue_next(model).await;
        } else {
            self.enqueue_tail(model);
        }
    }

    pub async fn fetch_merged_artist_discography(&self, artist_id: &str) -> Result<ArtistBriefInfo> {
        let yt_enabled = self.is_youtube_enabled();
        let cli_opt = self.client();

        if artist_id.starts_with(noctune_api::YT_ID_PREFIX) {
            if !yt_enabled {
                anyhow::bail!("YouTube Music отключён в настройках");
            }
            let yt_detail = self.yt.client().get_artist(artist_id).await?;
            let mut brief = crate::ytmusic::yt_artist_to_brief_info(&yt_detail);
            if let Some(cli) = cli_opt {
                let clean_yt_name = crate::playback::clean_yt_artist_for_ym(&yt_detail.name);
                if !clean_yt_name.trim().is_empty()
                    && let Ok(Ok(sr)) = tokio::time::timeout(
                        Duration::from_secs(4),
                        cli.search(&clean_yt_name, "artist", 0),
                    )
                    .await
                {
                    let target_norm = normalize_match_text(&clean_yt_name);
                    if let Some(ym_art) = sr.artists.and_then(|b| {
                        b.results
                            .into_iter()
                            .find(|a| normalize_match_text(&a.name) == target_norm)
                    }) {
                        let (ym_brief_res, ym_direct_res) = tokio::join!(
                            cli.get_artist_brief(&ym_art.id),
                            cli.get_artist_direct_albums(
                                &ym_art.id,
                                0,
                                ARTIST_ALBUMS_PAGE_SIZE,
                                "year",
                            ),
                        );
                        if let Ok(mut ym_brief) = ym_brief_res {
                            merge_artist_releases(&mut ym_brief, ym_direct_res.ok());
                            let yt_releases: Vec<_> = yt_detail
                                .albums
                                .into_iter()
                                .chain(yt_detail.singles)
                                .collect();
                            ym_brief.albums =
                                crate::ytmusic::merge_unified_albums(ym_brief.albums, yt_releases);
                            for yt_tr in yt_detail.top_tracks {
                                let model = crate::ytmusic::yt_track_to_model(&yt_tr);
                                if !ym_brief.popular_tracks.iter().any(|ym| {
                                    is_canonical_track_match(
                                        &ym.artist_names(),
                                        &ym.display_title(),
                                        ym.duration_ms,
                                        None,
                                        &model.artist_names(),
                                        &model.display_title(),
                                        model.duration_ms,
                                        None,
                                    )
                                }) {
                                    ym_brief.popular_tracks.push(model);
                                }
                            }
                            ym_brief.source_id = Some(artist_id.to_string());
                            brief = ym_brief;
                        }
                    }
                }
            }
            return Ok(brief);
        }

        let Some(cli) = cli_opt else {
            anyhow::bail!("Нет активной сессии");
        };
        let (brief_res, direct_res) = tokio::join!(
            cli.get_artist_brief(artist_id),
            cli.get_artist_direct_albums(artist_id, 0, ARTIST_ALBUMS_PAGE_SIZE, "year"),
        );
        let mut info = brief_res?;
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

        if yt_enabled && !info.artist.name.trim().is_empty() {
            let target_norm = normalize_match_text(&info.artist.name);
            if let Ok(Ok(sr)) = tokio::time::timeout(
                Duration::from_secs(4),
                self.yt.client().search(&info.artist.name, YtSearchFilter::Artists),
            )
            .await
                && let Some(yt_art) = sr
                    .artists
                    .into_iter()
                    .find(|a| normalize_match_text(&a.name) == target_norm)
                && let Ok(Ok(yt_detail)) = tokio::time::timeout(
                    Duration::from_secs(4),
                    self.yt.client().get_artist(&yt_art.browse_id),
                )
                .await
            {
                let yt_releases: Vec<_> = yt_detail
                    .albums
                    .into_iter()
                    .chain(yt_detail.singles)
                    .collect();
                info.albums =
                    crate::ytmusic::merge_unified_albums(std::mem::take(&mut info.albums), yt_releases);
                for yt_tr in yt_detail.top_tracks {
                    let model = crate::ytmusic::yt_track_to_model(&yt_tr);
                    if !info.popular_tracks.iter().any(|ym| {
                        is_canonical_track_match(
                            &ym.artist_names(),
                            &ym.display_title(),
                            ym.duration_ms,
                            None,
                            &model.artist_names(),
                            &model.display_title(),
                            model.duration_ms,
                            None,
                        )
                    }) {
                        info.popular_tracks.push(model);
                    }
                }
            }
        }
        Ok(info)
    }

    pub async fn load_artist(self: &Arc<Self>, artist_id: String) {
        match self.fetch_merged_artist_discography(&artist_id).await {
            Ok(info) => self.emit(CoreNotification::ArtistLoaded(info)),
            Err(e) => {
                let msg = e.to_string();
                self.emit(CoreNotification::ArtistLoadFailed {
                    artist_id,
                    error: msg.clone(),
                });
                if msg != "Нет активной сессии" {
                    self.emit(CoreNotification::Toast(format!("Ошибка артиста: {msg}")));
                }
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
        if album_id.starts_with(noctune_api::YT_ID_PREFIX) {
            if !self.is_youtube_enabled() {
                self.emit(CoreNotification::AlbumLoadFailed {
                    album_id,
                    error: "YouTube Music отключён в настройках".into(),
                });
                return;
            }
            match self.yt.client().get_album(&album_id).await {
                Ok(yt_alb) => {
                    let alb = crate::ytmusic::yt_album_with_tracks(&yt_alb);
                    let tracks = alb.all_tracks();
                    if !tracks.is_empty() {
                        let _ = self.cache.upsert_tracks(&tracks);
                    }
                    self.emit(CoreNotification::AlbumLoaded(alb));
                }
                Err(e) => {
                    self.emit(CoreNotification::AlbumLoadFailed {
                        album_id,
                        error: e.to_string(),
                    });
                    self.emit(CoreNotification::Toast(format!("Ошибка альбома: {e}")));
                }
            }
            return;
        }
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
        if album_id.starts_with(noctune_api::YT_ID_PREFIX) {
            if !self.is_youtube_enabled() {
                self.emit(CoreNotification::Toast(
                    "YouTube Music отключён в настройках".into(),
                ));
                return;
            }
            match self.yt.client().get_album(&album_id).await {
                Ok(yt_alb) => {
                    let alb = crate::ytmusic::yt_album_with_tracks(&yt_alb);
                    let alb_title = alb.title.clone();
                    let tracks = alb.all_tracks();
                    if tracks.is_empty() {
                        self.emit(CoreNotification::Toast(
                            "В альбоме нет доступных треков".into(),
                        ));
                    } else {
                        let _ = self.cache.upsert_tracks(&tracks);
                        *self.active_playback_context.write() = PlaybackContext::Album {
                            album_id,
                            title: alb_title,
                        };
                        self.play_queue(tracks, 0, false).await;
                    }
                }
                Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка альбома: {e}"))),
            }
            return;
        }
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

    pub(crate) async fn resolve_yt_or_hybrid_playlist_with_client(
        &self,
        yt: &noctune_ytmusic::YtMusicClient,
        kind: u64,
    ) -> std::result::Result<Playlist, String> {
        if let Some(rec) = self.cache.get_hybrid_playlist_by_kind(kind) {
            return Ok(rec.to_playlist());
        }
        let candidate = {
            let st = self.state.read();
            st.unified_search
                .as_ref()
                .and_then(|u| {
                    u.playlists
                        .iter()
                        .find(|p| p.owner_uid() == 0 && p.kind == kind)
                        .cloned()
                })
                .or_else(|| {
                    st.playlists
                        .iter()
                        .find(|p| p.owner_uid() == 0 && p.kind == kind)
                        .cloned()
                })
                .or_else(|| self.yt_discovered_playlists.read().get(&kind).cloned())
        };
        let Some(stub) = candidate else {
            return Err("Гибридный плейлист не найден".to_string());
        };
        let yt_pid = stub
            .description
            .as_deref()
            .and_then(noctune_ytmusic::parse_playlist_id);
        let Some(pid) = yt_pid else {
            if !stub.tracks.is_empty() {
                return Ok(stub);
            }
            return Err("Гибридный плейлист не найден".to_string());
        };
        if !self.is_youtube_enabled() {
            if !stub.tracks.is_empty() {
                return Ok(stub);
            }
            return Err("YouTube Music отключён в настройках".to_string());
        }
        match yt.get_playlist(&pid).await {
            Ok(yt_pl) => {
                let mut pl = crate::ytmusic::yt_playlist_to_model(&yt_pl);
                pl.uid = 0;
                pl.kind = kind;
                if pl.title.trim().is_empty() && !stub.title.trim().is_empty() {
                    pl.title = stub.title;
                }
                if pl.cover.is_none() {
                    pl.cover = stub.cover;
                    pl.og_image = stub.og_image;
                }
                Ok(pl)
            }
            Err(e) => {
                if !stub.tracks.is_empty() {
                    Ok(stub)
                } else {
                    Err(format!("Не удалось загрузить плейлист YouTube: {e}"))
                }
            }
        }
    }

    pub async fn play_playlist_by_id(self: &Arc<Self>, owner_uid: u64, kind: u64) {
        self.play_playlist_by_id_with_yt(self.yt.client(), owner_uid, kind)
            .await;
    }

    pub(crate) async fn play_playlist_by_id_with_yt(
        self: &Arc<Self>,
        yt: &noctune_ytmusic::YtMusicClient,
        owner_uid: u64,
        kind: u64,
    ) {
        if owner_uid == 0 {
            match self.resolve_yt_or_hybrid_playlist_with_client(yt, kind).await {
                Ok(pl) => {
                    let pl_title = pl.title.clone();
                    let tracks: Vec<Track> = pl.tracks.into_iter().filter_map(|e| e.track).collect();
                    if tracks.is_empty() {
                        self.emit(CoreNotification::Toast("В плейлисте нет треков".into()));
                    } else {
                        let _ = self.cache.upsert_tracks(&tracks);
                        *self.active_playback_context.write() = PlaybackContext::Playlist {
                            owner_uid,
                            kind,
                            title: pl_title,
                        };
                        self.play_queue(tracks, 0, false).await;
                    }
                }
                Err(err) => {
                    self.emit(CoreNotification::Toast(err));
                }
            }
            return;
        }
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
        self.load_playlist_with_yt(self.yt.client(), owner_uid, kind)
            .await;
    }

    pub(crate) async fn load_playlist_with_yt(
        self: &Arc<Self>,
        yt: &noctune_ytmusic::YtMusicClient,
        owner_uid: u64,
        kind: u64,
    ) {
        if owner_uid == 0 {
            match self.resolve_yt_or_hybrid_playlist_with_client(yt, kind).await {
                Ok(pl) => self.emit(CoreNotification::PlaylistLoaded(pl)),
                Err(error) => {
                    self.emit(CoreNotification::PlaylistLoadFailed {
                        owner_uid,
                        kind,
                        error,
                    });
                }
            }
            return;
        }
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

    pub async fn import_yt_playlist(self: &Arc<Self>, url_or_id: String) {
        if !self.is_youtube_enabled() {
            let msg = "YouTube Music отключён в настройках".to_string();
            self.emit(CoreNotification::HybridPlaylistImportFailed(msg.clone()));
            self.emit(CoreNotification::Toast(msg));
            return;
        }
        let trimmed = url_or_id.trim();
        if trimmed.is_empty() {
            let msg = "Укажи ссылку или ID плейлиста YouTube Music".to_string();
            self.emit(CoreNotification::HybridPlaylistImportFailed(msg.clone()));
            self.emit(CoreNotification::Toast(msg));
            return;
        }
        match self.yt.client().get_playlist(trimmed).await {
            Ok(yt_pl) => {
                let rec = crate::ytmusic::yt_playlist_to_hybrid_record(&yt_pl);
                match self.cache.save_hybrid_playlist(&rec) {
                    Ok(saved) => {
                        let pl = saved.to_playlist();
                        {
                            let mut st = self.state.write();
                            st.playlists
                                .retain(|p| !(p.owner_uid() == 0 && p.kind == pl.kind));
                            st.playlists.insert(0, pl.clone());
                        }
                        self.mark_sync_dirty();
                        self.sync_mobile_browse_tree();
                        self.emit(CoreNotification::HybridPlaylistImported(pl.clone()));
                        self.emit(CoreNotification::LibraryUpdated);
                        self.emit(CoreNotification::Toast(format!(
                            "Импортирован плейлист «{}» ({} треков)",
                            pl.title, pl.track_count
                        )));
                    }
                    Err(e) => {
                        let msg = format!("Ошибка сохранения плейлиста: {e}");
                        self.emit(CoreNotification::HybridPlaylistImportFailed(msg.clone()));
                        self.emit(CoreNotification::Toast(msg));
                    }
                }
            }
            Err(e) => {
                let msg = format!("Не удалось импортировать плейлист YouTube: {e}");
                self.emit(CoreNotification::HybridPlaylistImportFailed(msg.clone()));
                self.emit(CoreNotification::Toast(msg));
            }
        }
    }

    /// Import the signed-in user's YouTube Music liked songs (`LM`) and personal library
    /// playlists into Noctune's hybrid playlist collection.
    pub async fn yt_import_personal_library(
        self: &Arc<Self>,
    ) -> std::result::Result<usize, String> {
        if !self.is_yt_authenticated() {
            let msg = "Сначала войди в аккаунт YouTube Music".to_string();
            self.emit(CoreNotification::Toast(msg.clone()));
            return Err(msg);
        }

        let mut imported_count = 0usize;
        let mut last_err: Option<String> = None;

        // 1. Liked Music ("LM")
        match self.yt.client().get_playlist("LM").await {
            Ok(mut liked_pl) if !liked_pl.tracks.is_empty() => {
                if liked_pl.title.trim().is_empty()
                    || liked_pl.title.eq_ignore_ascii_case("YouTube Playlist")
                {
                    liked_pl.title = "Мне нравится · YouTube Music".to_string();
                }
                let rec = crate::ytmusic::yt_playlist_to_hybrid_record(&liked_pl);
                if let Ok(saved) = self.cache.save_hybrid_playlist(&rec) {
                    let pl = saved.to_playlist();
                    let mut st = self.state.write();
                    st.playlists
                        .retain(|p| !(p.owner_uid() == 0 && p.kind == pl.kind));
                    st.playlists.insert(0, pl);
                    imported_count += 1;
                }
            }
            Ok(_) => {}
            Err(e) => last_err = Some(e.to_string()),
        }

        // 2. Personal library playlists (up to 15 playlists per sync)
        match self.yt.client().get_library_playlists().await {
            Ok(summaries) => {
                for summary in summaries.into_iter().take(15) {
                    if summary.playlist_id.is_empty() || summary.playlist_id == "LM" {
                        continue;
                    }
                    if let Ok(full_pl) = self.yt.client().get_playlist(&summary.playlist_id).await {
                        let rec = crate::ytmusic::yt_playlist_to_hybrid_record(&full_pl);
                        if let Ok(saved) = self.cache.save_hybrid_playlist(&rec) {
                            let pl = saved.to_playlist();
                            let mut st = self.state.write();
                            st.playlists
                                .retain(|p| !(p.owner_uid() == 0 && p.kind == pl.kind));
                            st.playlists.insert(0, pl);
                            imported_count += 1;
                        }
                    }
                }
            }
            Err(e) => {
                if last_err.is_none() {
                    last_err = Some(e.to_string());
                }
            }
        }

        if imported_count > 0 {
            self.mark_sync_dirty();
            self.sync_mobile_browse_tree();
            self.emit(CoreNotification::LibraryUpdated);
            self.emit(CoreNotification::Toast(format!(
                "Медиатека YouTube Music загружена: {imported_count} плейлист(ов)"
            )));
            Ok(imported_count)
        } else {
            let msg = match last_err {
                Some(e) => format!("Не удалось загрузить медиатеку YouTube Music: {e}"),
                None => "Личные плейлисты YouTube Music не найдены".to_string(),
            };
            self.emit(CoreNotification::Toast(msg.clone()));
            Err(msg)
        }
    }

    pub async fn fetch_lyrics(self: &Arc<Self>, track_id: String) {
        self.load_lyrics(track_id).await;
    }

    pub async fn load_lyrics(self: &Arc<Self>, track_id: String) {
        let yt_vid = track_id
            .strip_prefix(noctune_api::YT_ID_PREFIX)
            .map(str::to_string);
        let yt_enabled = self.is_youtube_enabled();
        let cli_opt = self.client();

        // Native YouTube Music lyrics path when in YoutubeOnly (or when Yandex session is absent).
        if cli_opt.is_none() {
            if let Some(vid) = yt_vid
                && yt_enabled
            {
                match self.yt.client().get_lyrics(&vid).await {
                    Ok(Some(yt_lyr)) => {
                        let lyr = crate::ytmusic::yt_lyrics_to_model(&track_id, yt_lyr);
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
                    Ok(None) => self.emit(CoreNotification::LyricsFailed {
                        track_id,
                        error: "Текст песни недоступен в YouTube Music".into(),
                    }),
                    Err(e) => self.emit(CoreNotification::LyricsFailed {
                        track_id,
                        error: e.to_string(),
                    }),
                }
                return;
            }
            self.emit(CoreNotification::LyricsFailed {
                track_id,
                error: "Нет активной сессии".into(),
            });
            return;
        }
        let Some(cli) = cli_opt else { return };

        let target_ym_id = if let Some(vid) = track_id.strip_prefix(noctune_api::YT_ID_PREFIX) {
            if let Some(link) = self.cache.get_canonical_link_for_yt(vid) {
                link.ym_track_id
            } else {
                let meta_track = {
                    let st = self.state.read();
                    st.current_track
                        .iter()
                        .chain(st.queue.iter())
                        .chain(st.liked_tracks.iter())
                        .chain(st.history_tracks.iter())
                        .find(|t| t.id == track_id)
                        .cloned()
                }
                .or_else(|| self.cache.get_track(&track_id));
                let yt_track = match meta_track {
                    Some(t) => Some(t),
                    None if self.is_youtube_enabled() => self
                        .yt
                        .client()
                        .get_track_meta(vid)
                        .await
                        .ok()
                        .flatten()
                        .map(|yt| crate::ytmusic::yt_track_to_model(&yt)),
                    None => None,
                };
                let Some(yt_tr) = yt_track.filter(|t| !t.artists.is_empty() && !t.title.trim().is_empty()) else {
                    self.emit(CoreNotification::LyricsFailed {
                        track_id,
                        error: "Текст песни недоступен".into(),
                    });
                    return;
                };
                let yt_artist = yt_tr.artist_names();
                let yt_title = yt_tr.display_title();
                let base = crate::uncensor::base_title(&yt_tr.title);
                let title_q = if base.is_empty() { yt_tr.title.trim() } else { base.as_str() };
                let query = format!("{yt_artist} {title_q}");
                let matched_ym = match cli.search(&query, "track", 0).await {
                    Ok(resp) => resp
                        .tracks
                        .into_iter()
                        .flat_map(|b| b.results)
                        .find(|cand| {
                            is_canonical_track_match(
                                &cand.artist_names(),
                                &cand.display_title(),
                                cand.duration_ms,
                                None,
                                &yt_artist,
                                &yt_title,
                                yt_tr.duration_ms,
                                None,
                            ) || is_canonical_track_match(
                                &cand.artist_names(),
                                &cand.title,
                                cand.duration_ms,
                                None,
                                &yt_artist,
                                &yt_tr.title,
                                yt_tr.duration_ms,
                                None,
                            )
                        }),
                    Err(_) => None,
                };
                let Some(ym_tr) = matched_ym else {
                    // Fallback to native YouTube Music lyrics before giving up.
                    if yt_enabled
                        && let Ok(Some(yt_lyr)) = self.yt.client().get_lyrics(vid).await
                    {
                        let lyr = crate::ytmusic::yt_lyrics_to_model(&track_id, yt_lyr);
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
                        return;
                    }
                    self.emit(CoreNotification::LyricsFailed {
                        track_id,
                        error: "Текст песни недоступен".into(),
                    });
                    return;
                };
                let _ = self.cache.upsert_canonical_link(&CanonicalTrackLink {
                    ym_track_id: ym_tr.id.clone(),
                    yt_video_id: vid.to_string(),
                    isrc: None,
                    norm_artist: normalize_match_text(&yt_artist),
                    norm_title: normalize_match_text(&yt_title),
                    ym_duration_ms: ym_tr.duration_ms,
                    yt_duration_ms: yt_tr.duration_ms,
                    link_kind: CanonicalLinkKind::Fallback,
                    yt_codec: None,
                    yt_bitrate_kbps: None,
                    updated_at: chrono::Utc::now().timestamp(),
                });
                ym_tr.id
            }
        } else {
            track_id.clone()
        };

        match cli.get_lyrics(&target_ym_id).await {
            Ok(mut lyr) => {
                lyr.track_id = track_id.clone();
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

    pub fn cached_live_lyrics_for(&self, track_id: &str) -> Option<noctune_api::TrackLyrics> {
        self.live_lyrics
            .read()
            .as_ref()
            .filter(|lyr| lyr.track_id == track_id)
            .cloned()
    }

    fn upsert_hybrid_playlist_in_state(&self, pl: &Playlist) {
        let mut st = self.state.write();
        st.playlists
            .retain(|p| !(p.owner_uid() == 0 && p.kind == pl.kind));
        st.playlists.insert(0, pl.clone());
    }

    pub async fn create_playlist(self: &Arc<Self>, title: String) {
        let clean = title.trim();
        if clean.is_empty() {
            return;
        }
        let Some(cli) = self.client() else {
            let rec = HybridPlaylistRecord {
                id: format!("hybrid:{}", uuid::Uuid::new_v4()),
                kind: 0,
                title: clean.to_string(),
                description: None,
                cover_url: None,
                source_yt_playlist_id: None,
                tracks: Vec::new(),
                updated_at: chrono::Utc::now().timestamp(),
            };
            match self.cache.save_hybrid_playlist(&rec) {
                Ok(saved) => {
                    let pl = saved.to_playlist();
                    self.upsert_hybrid_playlist_in_state(&pl);
                    self.mark_sync_dirty();
                    self.sync_mobile_browse_tree();
                    self.emit(CoreNotification::Toast(format!("Плейлист «{}» создан", pl.title)));
                    self.emit(CoreNotification::PlaylistLoaded(pl));
                    self.emit(CoreNotification::LibraryUpdated);
                }
                Err(e) => self.emit(CoreNotification::Toast(format!(
                    "Не удалось создать плейлист: {e}"
                ))),
            }
            return;
        };
        match cli.create_playlist(clean, "private").await {
            Ok(pl) => {
                self.emit(CoreNotification::Toast(format!("Плейлист «{}» создан", pl.title)));
                self.sync_library().await;
            }
            Err(e) => self.emit(CoreNotification::Toast(format!("Не удалось создать плейлист: {e}"))),
        }
    }

    pub async fn create_playlist_with_track(self: &Arc<Self>, title: String, track: Track) {
        let clean = title.trim();
        if clean.is_empty() {
            return;
        }
        if track.is_youtube() || self.client().is_none() {
            let rec = HybridPlaylistRecord {
                id: format!("hybrid:{}", uuid::Uuid::new_v4()),
                kind: 0,
                title: clean.to_string(),
                description: None,
                cover_url: track.cover_url(300),
                source_yt_playlist_id: None,
                tracks: vec![track],
                updated_at: chrono::Utc::now().timestamp(),
            };
            match self.cache.save_hybrid_playlist(&rec) {
                Ok(saved) => {
                    let pl = saved.to_playlist();
                    self.upsert_hybrid_playlist_in_state(&pl);
                    self.mark_sync_dirty();
                    self.sync_mobile_browse_tree();
                    self.emit(CoreNotification::Toast(format!(
                        "Создан «{}» и добавлен трек",
                        pl.title
                    )));
                    self.emit(CoreNotification::PlaylistLoaded(pl));
                    self.emit(CoreNotification::LibraryUpdated);
                }
                Err(e) => self.emit(CoreNotification::Toast(format!(
                    "Не удалось создать гибридный плейлист: {e}"
                ))),
            }
            return;
        }
        let Some(cli) = self.client() else { return };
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
        let clean = new_title.trim();
        if clean.is_empty() {
            return;
        }
        if let Some(mut rec) = self.cache.get_hybrid_playlist_by_kind(kind) {
            rec.title = clean.to_string();
            rec.updated_at = chrono::Utc::now().timestamp();
            match self.cache.save_hybrid_playlist(&rec) {
                Ok(saved) => {
                    let pl = saved.to_playlist();
                    {
                        let mut st = self.state.write();
                        let pl_key = format!("pl:0:{kind}");
                        if st.settings.custom_names.remove(&pl_key).is_some() {
                            let _ = st.settings.save();
                        }
                    }
                    self.upsert_hybrid_playlist_in_state(&pl);
                    self.mark_sync_dirty();
                    self.sync_mobile_browse_tree();
                    self.emit(CoreNotification::Toast(format!(
                        "Переименовано в «{}»",
                        pl.title
                    )));
                    self.emit(CoreNotification::PlaylistLoaded(pl));
                    self.emit(CoreNotification::LibraryUpdated);
                }
                Err(e) => {
                    self.emit(CoreNotification::Toast(format!("Ошибка переименования: {e}")));
                }
            }
            return;
        }
        let Some(cli) = self.client() else { return };
        let uid = cli.uid();
        match cli.rename_playlist(kind, clean).await {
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
        if let Some(rec) = self.cache.get_hybrid_playlist_by_kind(kind) {
            match self.cache.delete_hybrid_playlist(&rec.id) {
                Ok(_) => {
                    {
                        let mut st = self.state.write();
                        st.playlists
                            .retain(|p| !(p.owner_uid() == 0 && p.kind == kind));
                        let pl_key = format!("pl:0:{kind}");
                        st.settings.custom_names.remove(&pl_key);
                        st.settings.pinned_items.retain(|k| k != &pl_key);
                        st.settings.remove_item_from_folders(&pl_key);
                        let _ = st.settings.save();
                    }
                    self.mark_sync_dirty();
                    self.sync_mobile_browse_tree();
                    self.emit(CoreNotification::PlaylistDeleted { owner_uid: 0, kind });
                    self.emit(CoreNotification::Toast("Плейлист удалён".into()));
                    self.emit(CoreNotification::LibraryUpdated);
                }
                Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка удаления: {e}"))),
            }
            return;
        }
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
        if let Some(rec) = self.cache.get_hybrid_playlist_by_kind(kind) {
            if rec.tracks.iter().any(|t| t.id == track.id) {
                self.emit(CoreNotification::Toast(format!(
                    "Трек уже есть в «{}»",
                    rec.title
                )));
                return;
            }
            match self.cache.add_track_to_hybrid_playlist(&rec.id, track) {
                Ok(saved) => {
                    let pl = saved.to_playlist();
                    self.upsert_hybrid_playlist_in_state(&pl);
                    self.mark_sync_dirty();
                    self.sync_mobile_browse_tree();
                    self.emit(CoreNotification::Toast(format!("Добавлено в «{}»", pl.title)));
                    self.emit(CoreNotification::PlaylistLoaded(pl));
                    self.emit(CoreNotification::LibraryUpdated);
                }
                Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка добавления: {e}"))),
            }
            return;
        }

        if track.is_youtube() {
            let existing_meta = {
                let st = self.state.read();
                st.playlists
                    .iter()
                    .find(|p| p.kind == kind && p.owner_uid() != 0)
                    .or_else(|| st.playlists.iter().find(|p| p.kind == kind))
                    .cloned()
            };
            let ym_owner_uid = existing_meta
                .as_ref()
                .map(|p| p.owner_uid())
                .or_else(|| self.client().map(|c| c.uid()))
                .unwrap_or(0);
            let promoted_id = format!("hybrid:ym:{ym_owner_uid}:{kind}");
            if let Some(existing_hybrid) = self.cache.get_hybrid_playlist(&promoted_id) {
                if existing_hybrid.tracks.iter().any(|t| t.id == track.id) {
                    self.emit(CoreNotification::Toast(format!(
                        "Трек уже есть в «{}»",
                        existing_hybrid.title
                    )));
                    return;
                }
                match self
                    .cache
                    .add_track_to_hybrid_playlist(&existing_hybrid.id, track)
                {
                    Ok(saved) => {
                        let pl = saved.to_playlist();
                        self.upsert_hybrid_playlist_in_state(&pl);
                        self.mark_sync_dirty();
                        self.sync_mobile_browse_tree();
                        self.emit(CoreNotification::Toast(format!("Добавлено в «{}»", pl.title)));
                        self.emit(CoreNotification::PlaylistLoaded(pl));
                        self.emit(CoreNotification::LibraryUpdated);
                    }
                    Err(e) => {
                        self.emit(CoreNotification::Toast(format!("Ошибка добавления: {e}")));
                    }
                }
                return;
            }

            let ym_pl = if ym_owner_uid > 0
                && let Some(cli) = self.client()
            {
                cli.get_playlist(ym_owner_uid, kind)
                    .await
                    .ok()
                    .or(existing_meta)
            } else {
                existing_meta
            };
            let mut tracks: Vec<Track> = ym_pl
                .as_ref()
                .map(|p| p.tracks.iter().filter_map(|e| e.track.clone()).collect())
                .unwrap_or_default();
            let base_title = ym_pl
                .as_ref()
                .map(|p| p.title.trim())
                .filter(|t| !t.is_empty())
                .unwrap_or("Гибридный плейлист");
            if tracks.iter().any(|t| t.id == track.id) {
                self.emit(CoreNotification::Toast(format!(
                    "Трек уже есть в «{}»",
                    base_title
                )));
                return;
            }
            let cover_url = ym_pl
                .as_ref()
                .and_then(|p| p.cover_url(300))
                .or_else(|| track.cover_url(300));
            let description = ym_pl.as_ref().and_then(|p| p.description.clone());
            tracks.push(track);
            let rec = HybridPlaylistRecord {
                id: promoted_id,
                kind: 0,
                title: format!("{base_title} (Гибрид)"),
                description,
                cover_url,
                source_yt_playlist_id: None,
                tracks,
                updated_at: chrono::Utc::now().timestamp(),
            };
            match self.cache.save_hybrid_playlist(&rec) {
                Ok(saved) => {
                    let pl = saved.to_playlist();
                    self.upsert_hybrid_playlist_in_state(&pl);
                    self.mark_sync_dirty();
                    self.sync_mobile_browse_tree();
                    self.emit(CoreNotification::Toast(format!(
                        "Создана гибридная копия «{}» с треком YouTube",
                        pl.title
                    )));
                    self.emit(CoreNotification::PlaylistLoaded(pl));
                    self.emit(CoreNotification::LibraryUpdated);
                }
                Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка сохранения: {e}"))),
            }
            return;
        }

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
        if let Some(mut rec) = self.cache.get_hybrid_playlist_by_kind(kind) {
            let local_index = if let Some(ref tid) = expected_track_id {
                if rec.tracks.get(hint_index).is_some_and(|t| t.id == *tid) {
                    Some(hint_index)
                } else {
                    rec.tracks.iter().position(|t| t.id == *tid)
                }
            } else {
                (hint_index < rec.tracks.len()).then_some(hint_index)
            };
            let Some(idx) = local_index else {
                self.emit(CoreNotification::Toast("Трек уже отсутствует в плейлисте".into()));
                self.emit(CoreNotification::PlaylistLoaded(rec.to_playlist()));
                return;
            };
            rec.tracks.remove(idx);
            rec.updated_at = chrono::Utc::now().timestamp();
            match self.cache.save_hybrid_playlist(&rec) {
                Ok(saved) => {
                    let pl = saved.to_playlist();
                    self.upsert_hybrid_playlist_in_state(&pl);
                    self.mark_sync_dirty();
                    self.sync_mobile_browse_tree();
                    self.emit(CoreNotification::Toast("Трек удалён из плейлиста".into()));
                    self.emit(CoreNotification::PlaylistLoaded(pl));
                    self.emit(CoreNotification::LibraryUpdated);
                }
                Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка удаления: {e}"))),
            }
            return;
        }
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
        if track.is_youtube() {
            let (already, likes_copy) = {
                let mut st = self.state.write();
                let already = st.liked_ids.contains(&track.id);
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
                (already, st.liked_tracks.clone())
            };
            let rev = *self.liked_revision.read();
            let _ = self.cache.save_liked_tracks(rev, &likes_copy);
            if self.is_yt_authenticated()
                && let Some(vid) = track.youtube_video_id().map(str::to_string)
            {
                let yt_client = self.yt.client_arc().clone();
                let target_status = if already {
                    noctune_ytmusic::YtLikeStatus::Indifferent
                } else {
                    noctune_ytmusic::YtLikeStatus::Like
                };
                self.rt_handle.spawn(async move {
                    if let Err(e) = yt_client.set_like_status(&vid, target_status).await {
                        tracing::debug!("YouTube Music like sync skipped for {vid}: {e}");
                    }
                });
            }
            self.sync_mobile_browse_tree();
            self.emit(CoreNotification::LibraryUpdated);
            if already {
                self.emit(CoreNotification::UnlikedTrack { track });
            }
            return;
        }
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
        if artist.is_youtube() {
            let already = {
                let mut st = self.state.write();
                let already = st.liked_artists.iter().any(|a| a.id == artist.id);
                if already {
                    st.liked_artists.retain(|a| a.id != artist.id);
                } else if !st.liked_artists.iter().any(|a| a.id == artist.id) {
                    st.liked_artists.insert(0, artist.clone());
                }
                already
            };
            self.sync_mobile_browse_tree();
            self.emit(CoreNotification::LibraryUpdated);
            self.emit(CoreNotification::Toast(if already {
                format!("«{}» убран из любимых артистов", artist.name)
            } else {
                format!("«{}» добавлен в любимые артисты", artist.name)
            }));
            return;
        }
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
        if album.is_youtube() {
            let already = {
                let mut st = self.state.write();
                let already = st.liked_albums.iter().any(|a| a.id == album.id);
                if already {
                    st.liked_albums.retain(|a| a.id != album.id);
                    let key = format!("alb:{}", album.id);
                    st.settings.pinned_items.retain(|k| k != &key);
                    st.settings.remove_item_from_folders(&key);
                    let _ = st.settings.save();
                } else if !st.liked_albums.iter().any(|a| a.id == album.id) {
                    st.liked_albums.insert(0, album.clone());
                }
                already
            };
            self.sync_mobile_browse_tree();
            self.emit(CoreNotification::LibraryUpdated);
            self.emit(CoreNotification::Toast(if already {
                format!("Альбом «{}» убран из медиатеки", album.title)
            } else {
                format!("Альбом «{}» сохранён в медиатеку", album.title)
            }));
            return;
        }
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
        let owner_uid = playlist.owner_uid();
        if owner_uid == 0 {
            return;
        }
        let Some(cli) = self.client() else { return };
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
        if ids.is_empty() {
            return;
        }
        let mut ym_ids = Vec::new();
        let mut yt_ids = Vec::new();
        for id in ids {
            if id.starts_with(noctune_api::YT_ID_PREFIX) {
                yt_ids.push(id);
            } else if !id.is_empty() {
                ym_ids.push(id);
            }
        }
        let mut resolved = Vec::new();
        if !ym_ids.is_empty()
            && let Some(cli) = self.client()
            && let Ok(tracks) = cli.get_tracks(&ym_ids).await
        {
            resolved.extend(tracks);
        }
        let yt_enabled = self.is_youtube_enabled();
        for ytid in yt_ids {
            if let Some(cached) = self.cache.get_track(&ytid) {
                resolved.push(cached);
            } else if yt_enabled
                && let Some(vid) = ytid.strip_prefix(noctune_api::YT_ID_PREFIX)
                && let Ok(Some(meta)) = self.yt.client().get_track_meta(vid).await
            {
                let model = crate::ytmusic::yt_track_to_model(&meta);
                let _ = self.cache.upsert_tracks(std::slice::from_ref(&model));
                resolved.push(model);
            }
        }
        if !resolved.is_empty() {
            self.emit(CoreNotification::StatsTracksResolved(resolved));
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
        let (already, was_liked) = {
            let st = self.state.read();
            (
                st.disliked_ids.contains(&track.id),
                st.liked_ids.contains(&track.id),
            )
        };
        let res = if track.is_youtube() {
            if self.is_yt_authenticated()
                && let Some(vid) = track.youtube_video_id().map(str::to_string)
            {
                let yt_client = self.yt.client_arc().clone();
                let target_status = if already {
                    noctune_ytmusic::YtLikeStatus::Indifferent
                } else {
                    noctune_ytmusic::YtLikeStatus::Dislike
                };
                self.rt_handle.spawn(async move {
                    if let Err(e) = yt_client.set_like_status(&vid, target_status).await {
                        tracing::debug!("YouTube Music dislike sync skipped for {vid}: {e}");
                    }
                });
            }
            Ok(())
        } else {
            let Some(cli) = self.client() else { return };
            if already {
                cli.undislike_track(&track.id).await
            } else {
                cli.dislike_track(&track.id).await
            }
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
        if !track.is_youtube() {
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
        let tid = track.id.clone();

        if let Some(vid) = track.youtube_video_id().map(str::to_string) {
            let yt_enabled = self.is_youtube_enabled();
            let result: Result<()> = async {
                if !yt_enabled {
                    anyhow::bail!("YouTube Music отключён в настройках");
                }
                let resolved = self.yt.resolve_playable_m4a_or_opus(&vid).await?;
                let TrackMediaInput::YtStreamUrl {
                    url,
                    codec_hint,
                    proxy_url,
                    headers,
                    ..
                } = resolved.media
                else {
                    anyhow::bail!("Неподдерживаемый тип медиапотока YT");
                };
                let codec = codec_hint.unwrap_or_else(|| resolved.format.container.clone());
                let ext = if codec.contains("webm") || codec.contains("weba") {
                    "webm"
                } else if codec.contains("mka") {
                    "mka"
                } else if codec.contains("ogg") || codec.contains("opus") {
                    "ogg"
                } else {
                    "m4a"
                };
                let mut builder = reqwest::Client::builder()
                    .connect_timeout(Duration::from_secs(12))
                    .read_timeout(Duration::from_secs(30));
                if let Some(ref raw_proxy) = proxy_url {
                    let norm = noctune_ytmusic::normalize_yt_proxy_url(raw_proxy)
                        .map_err(|e| anyhow::anyhow!("Некорректный прокси YT: {e}"))?;
                    builder = builder.proxy(reqwest::Proxy::all(&norm)?);
                } else {
                    builder = builder.no_proxy();
                }
                let http = builder.build()?;
                let mut req = http.get(&url);
                for (name, val) in &headers {
                    if !name.eq_ignore_ascii_case("host") {
                        req = req.header(name.as_str(), val.as_str());
                    }
                }
                let bytes = req.send().await?.error_for_status()?.bytes().await?;
                tokio::fs::create_dir_all(self.cache.offline_dir()).await?;
                let safe_stem = tid.replace(':', "_");
                let dest = self.cache.offline_dir().join(format!("{safe_stem}.{ext}"));
                let tmp = dest.with_extension("tmp");
                tokio::fs::write(&tmp, &bytes).await?;
                tokio::fs::rename(&tmp, &dest).await?;
                self.cache
                    .save_offline_track(&track, dest, &codec, bytes.len() as u64)?;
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
            return;
        }

        let Some(cli) = self.client() else { return };
        let quality = self.state.read().settings.quality;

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
            let res = if noctune_cache::is_youtube_media_host(&url) {
                match me.yt.fetch_cover_bytes_routed(&url).await {
                    Ok(bytes) => me.cache.store_cover_bytes(&url, &bytes).await,
                    Err(e) => Err(e),
                }
            } else {
                me.cache.ensure_cover_cached(&url).await
            };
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

pub(crate) fn build_unified_search_response(
    query: &str,
    ym: Option<&SearchResponse>,
    yt: Option<&noctune_ytmusic::YtSearchResults>,
) -> UnifiedSearchResponse {
    let ym_tracks: Vec<Track> = ym
        .and_then(|r| r.tracks.as_ref())
        .map(|b| b.results.clone())
        .unwrap_or_default();
    let ym_albums: Vec<Album> = ym
        .and_then(|r| r.albums.as_ref())
        .map(|b| b.results.clone())
        .unwrap_or_default();
    let ym_artists: Vec<Artist> = ym
        .and_then(|r| r.artists.as_ref())
        .map(|b| b.results.clone())
        .unwrap_or_default();
    let mut playlists: Vec<Playlist> = ym
        .and_then(|r| r.playlists.as_ref())
        .map(|b| b.results.clone())
        .unwrap_or_default();

    let yt_tracks: Vec<YtTrack> = yt
        .map(|r| {
            let mut combined = r.tracks.clone();
            let mut seen: HashSet<String> = combined.iter().map(|t| t.video_id.clone()).collect();
            for v in &r.videos {
                if seen.insert(v.video_id.clone()) {
                    combined.push(v.clone());
                }
            }
            combined
        })
        .unwrap_or_default();
    let yt_albums = yt.map(|r| r.albums.clone()).unwrap_or_default();
    let yt_artists = yt.map(|r| r.artists.clone()).unwrap_or_default();
    if let Some(yt_res) = yt {
        for yt_pl in &yt_res.playlists {
            playlists.push(crate::ytmusic::yt_playlist_to_model(yt_pl));
        }
    }

    UnifiedSearchResponse {
        query: query.to_string(),
        tracks: crate::ytmusic::deduplicate_unified_tracks(ym_tracks, yt_tracks),
        albums: crate::ytmusic::merge_unified_albums(ym_albums, yt_albums),
        artists: crate::ytmusic::merge_unified_artists(ym_artists, yt_artists),
        playlists,
    }
}

fn yt_search_to_ym_response(query: &str, yt: &noctune_ytmusic::YtSearchResults) -> SearchResponse {
    let mut tracks: Vec<Track> = yt
        .tracks
        .iter()
        .map(crate::ytmusic::yt_track_to_model)
        .collect();
    let mut seen: HashSet<String> = tracks.iter().map(|t| t.id.clone()).collect();
    for v in &yt.videos {
        let model = crate::ytmusic::yt_track_to_model(v);
        if seen.insert(model.id.clone()) {
            tracks.push(model);
        }
    }
    let albums: Vec<Album> = yt
        .albums
        .iter()
        .map(crate::ytmusic::yt_album_to_model)
        .collect();
    let artists: Vec<Artist> = yt
        .artists
        .iter()
        .map(crate::ytmusic::yt_artist_to_model)
        .collect();
    let playlists: Vec<Playlist> = yt
        .playlists
        .iter()
        .map(crate::ytmusic::yt_playlist_to_model)
        .collect();

    SearchResponse {
        text: query.to_string(),
        tracks: if tracks.is_empty() {
            None
        } else {
            Some(SearchBucket {
                total: tracks.len() as u32,
                per_page: tracks.len() as u32,
                results: tracks,
            })
        },
        artists: if artists.is_empty() {
            None
        } else {
            Some(SearchBucket {
                total: artists.len() as u32,
                per_page: artists.len() as u32,
                results: artists,
            })
        },
        albums: if albums.is_empty() {
            None
        } else {
            Some(SearchBucket {
                total: albums.len() as u32,
                per_page: albums.len() as u32,
                results: albums,
            })
        },
        playlists: if playlists.is_empty() {
            None
        } else {
            Some(SearchBucket {
                total: playlists.len() as u32,
                per_page: playlists.len() as u32,
                results: playlists,
            })
        },
        podcasts: None,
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

    #[tokio::test]
    async fn unified_search_deduplicates_tracks_merges_catalog_and_toggles_source() {
        let (_guard, _root) = crate::test_core_lock().await;
        let (core, _rx) = PlayerCore::start(Some("noctune_unified_search_test"), false)
            .await
            .unwrap();

        let ym_track = Track {
            id: "10001".into(),
            title: "Midnight City".into(),
            artists: vec![Artist {
                id: "501".into(),
                name: "M83".into(),
                ..Default::default()
            }],
            duration_ms: 243_000,
            available: true,
            ..Default::default()
        };
        let ym_resp_unavail = SearchResponse {
            text: "M83".into(),
            tracks: Some(SearchBucket {
                total: 1,
                per_page: 20,
                results: vec![Track {
                    available: false,
                    ..ym_track.clone()
                }],
            }),
            albums: None,
            artists: None,
            playlists: None,
            podcasts: None,
        };
        let ym_resp = SearchResponse {
            text: "M83".into(),
            tracks: Some(SearchBucket {
                total: 1,
                per_page: 20,
                results: vec![ym_track],
            }),
            albums: Some(SearchBucket {
                total: 1,
                per_page: 20,
                results: vec![make_album("7001", "Hurry Up, We're Dreaming", "2011-10-18", None)],
            }),
            artists: Some(SearchBucket {
                total: 1,
                per_page: 20,
                results: vec![Artist {
                    id: "501".into(),
                    name: "M83".into(),
                    ..Default::default()
                }],
            }),
            playlists: None,
            podcasts: None,
        };

        let yt_match = YtTrack {
            video_id: "dX3k_QDnzHE".into(),
            title: "Midnight City".into(),
            artists: vec![noctune_ytmusic::YtArtistRef {
                browse_id: Some("UCm83".into()),
                name: "M83".into(),
            }],
            duration_secs: Some(244), // +1s within +-3s canonical tolerance
            category: noctune_ytmusic::YtTrackCategory::Song,
            ..Default::default()
        };
        let yt_unique_video = YtTrack {
            video_id: "9a9b9c9d9e9".into(),
            title: "Outro Live Session".into(),
            artists: vec![noctune_ytmusic::YtArtistRef {
                browse_id: Some("UCm83".into()),
                name: "M83".into(),
            }],
            duration_secs: Some(250),
            category: noctune_ytmusic::YtTrackCategory::Live,
            ..Default::default()
        };
        let yt_resp = noctune_ytmusic::YtSearchResults {
            tracks: vec![yt_match],
            videos: vec![yt_unique_video],
            albums: vec![noctune_ytmusic::YtAlbum {
                browse_id: "MPREb_junk_album".into(),
                title: "Junk".into(),
                artists: vec![noctune_ytmusic::YtArtistRef {
                    browse_id: Some("UCm83".into()),
                    name: "M83".into(),
                }],
                year: Some(2016),
                ..Default::default()
            }],
            artists: vec![noctune_ytmusic::YtArtistDetail {
                browse_id: "UCother".into(),
                name: "Kiasmos".into(),
                ..Default::default()
            }],
            ..Default::default()
        };

        let unified = build_unified_search_response("M83", Some(&ym_resp), Some(&yt_resp));
        assert_eq!(unified.tracks.len(), 2);

        let merged = unified
            .tracks
            .iter()
            .find(|g| g.ym_track.is_some() && g.yt_track.is_some())
            .expect("matching YM + YT tracks should merge into one UnifiedTrackGroup");
        assert!(merged.can_switch_source());
        assert_eq!(merged.selected_source, TrackSource::Yandex);
        assert_eq!(merged.active_track().map(|t| t.id.as_str()), Some("10001"));

        let yt_only = unified
            .tracks
            .iter()
            .find(|g| g.ym_track.is_none() && g.yt_track.is_some())
            .expect("unique YT video must stay in unified results");
        assert!(!yt_only.can_switch_source());
        assert_eq!(
            yt_only.selected_source,
            TrackSource::YouTube {
                video_id: "9a9b9c9d9e9".into(),
            }
        );
        assert_eq!(unified.albums.len(), 2);
        assert_eq!(unified.artists.len(), 2);

        let key = merged.canonical_key.clone();
        let yt_only_key = yt_only.canonical_key.clone();
        core.state.write().unified_search = Some(unified);

        assert_eq!(
            core.switch_unified_search_source(&key),
            Some(TrackSource::YouTube {
                video_id: "dX3k_QDnzHE".into(),
            })
        );
        assert_eq!(
            core.switch_unified_search_source(&key),
            Some(TrackSource::Yandex)
        );
        assert_eq!(
            core.switch_unified_search_source(&yt_only_key),
            None
        );

        let unavail_unified =
            build_unified_search_response("M83", Some(&ym_resp_unavail), Some(&yt_resp));
        let unavail_merged = unavail_unified
            .tracks
            .iter()
            .find(|g| g.ym_track.is_some() && g.yt_track.is_some())
            .expect("unavailable YM + YT match should still merge");
        assert_eq!(
            unavail_merged.selected_source,
            TrackSource::YouTube {
                video_id: "dX3k_QDnzHE".into(),
            }
        );
    }

    #[tokio::test]
    async fn guest_yt_likes_tracks_by_ids_and_hybrid_playlist_work_without_ym_auth() {
        let (_guard, _root) = crate::test_core_lock().await;
        let (core, mut rx) = PlayerCore::start(Some("noctune_guest_yt_lib_test"), false)
            .await
            .unwrap();
        assert!(core.client().is_none(), "test assumes guest mode without YM auth");

        let yt_model = crate::ytmusic::yt_track_to_model(&YtTrack {
            video_id: "dQw4w9WgXcQ".into(),
            title: "Guest YT Track".into(),
            artists: vec![noctune_ytmusic::YtArtistRef {
                browse_id: None,
                name: "Guest Artist".into(),
            }],
            duration_secs: Some(213),
            category: noctune_ytmusic::YtTrackCategory::Song,
            ..Default::default()
        });

        // 1. Guest YT like toggles locally without requiring YM auth.
        core.toggle_like_track_local(yt_model.clone()).await;
        assert!(core.state.read().liked_ids.contains("yt:dQw4w9WgXcQ"));
        assert!(core
            .state
            .read()
            .liked_tracks
            .iter()
            .any(|t| t.id == "yt:dQw4w9WgXcQ"));

        // 2. Partitioned fetch_tracks_by_ids resolves cached YT tracks without YM client.
        core.cache
            .upsert_tracks(std::slice::from_ref(&yt_model))
            .unwrap();
        while rx.try_recv().is_ok() {}
        core.fetch_tracks_by_ids(vec!["999999".into(), "yt:dQw4w9WgXcQ".into()])
            .await;
        let mut resolved_ids = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            if let CoreNotification::StatsTracksResolved(tracks) = ev {
                resolved_ids.extend(tracks.into_iter().map(|t| t.id));
            }
        }
        assert_eq!(resolved_ids, vec!["yt:dQw4w9WgXcQ".to_string()]);

        // 3. Hybrid playlist (`owner_uid == 0`) loads from local CacheStore without YM auth.
        let rec = crate::ytmusic::yt_playlist_to_hybrid_record(&noctune_ytmusic::YtPlaylist {
            playlist_id: "PLguest123".into(),
            browse_id: "VLPLguest123".into(),
            title: "Guest Hybrid Mix".into(),
            author: Some("YouTube".into()),
            cover_url: None,
            tracks: vec![YtTrack {
                video_id: "dQw4w9WgXcQ".into(),
                title: "Guest YT Track".into(),
                artists: vec![noctune_ytmusic::YtArtistRef {
                    browse_id: None,
                    name: "Guest Artist".into(),
                }],
                duration_secs: Some(213),
                ..Default::default()
            }],
            continuation: None,
        });
        let saved = core.cache.save_hybrid_playlist(&rec).unwrap();
        core.load_playlist(0, saved.kind).await;

        let mut loaded_title = None;
        while let Ok(ev) = rx.try_recv() {
            if let CoreNotification::PlaylistLoaded(pl) = ev {
                loaded_title = Some(pl.title);
            }
        }
        assert_eq!(loaded_title.as_deref(), Some("Guest Hybrid Mix"));
    }

    #[tokio::test]
    async fn hybrid_playlist_crud_and_yt_promotion_work_without_ym_auth() {
        let (_guard, _root) = crate::test_core_lock().await;
        let (core, mut rx) = PlayerCore::start(Some("noctune_hybrid_crud_test"), false)
            .await
            .unwrap();
        assert!(core.client().is_none(), "test assumes guest mode without YM auth");

        let yt_track = crate::ytmusic::yt_track_to_model(&YtTrack {
            video_id: "hybVid1".into(),
            title: "Hybrid YT Song".into(),
            artists: vec![noctune_ytmusic::YtArtistRef {
                browse_id: None,
                name: "YT Artist".into(),
            }],
            duration_secs: Some(195),
            ..Default::default()
        });
        let yt_track_2 = crate::ytmusic::yt_track_to_model(&YtTrack {
            video_id: "hybVid2".into(),
            title: "Hybrid YT Song 2".into(),
            artists: vec![noctune_ytmusic::YtArtistRef {
                browse_id: None,
                name: "YT Artist".into(),
            }],
            duration_secs: Some(205),
            ..Default::default()
        });
        let ym_track = Track {
            id: "888001".into(),
            title: "Mixed YM Song".into(),
            artists: vec![Artist {
                id: "901".into(),
                name: "YM Artist".into(),
                ..Default::default()
            }],
            duration_ms: 210_000,
            available: true,
            ..Default::default()
        };

        // 1. create_playlist_with_track with yt: track creates HybridPlaylistRecord
        core.create_playlist_with_track("YT Test Mix".into(), yt_track.clone())
            .await;
        let created = core
            .state
            .read()
            .playlists
            .iter()
            .find(|p| p.owner_uid() == 0 && p.title == "YT Test Mix")
            .cloned()
            .expect("hybrid playlist should be inserted into state");
        let h_kind = created.kind;

        // 2. add_track_to_playlist mixes YM track into owner_uid == 0 hybrid playlist & ignores dupes
        core.add_track_to_playlist(h_kind, ym_track.clone()).await;
        core.add_track_to_playlist(h_kind, yt_track.clone()).await;
        let after_add = core.cache.get_hybrid_playlist_by_kind(h_kind).unwrap();
        assert_eq!(after_add.tracks.len(), 2);
        assert_eq!(after_add.tracks[0].id, "yt:hybVid1");
        assert_eq!(after_add.tracks[1].id, "888001");

        // 3. rename_playlist updates owner_uid == 0 hybrid playlist locally
        core.rename_playlist(h_kind, "Renamed Hybrid Mix".into())
            .await;
        let renamed = core.cache.get_hybrid_playlist_by_kind(h_kind).unwrap();
        assert_eq!(renamed.title, "Renamed Hybrid Mix");
        assert!(core
            .state
            .read()
            .playlists
            .iter()
            .any(|p| p.owner_uid() == 0 && p.kind == h_kind && p.title == "Renamed Hybrid Mix"));

        // 4. remove_track_from_playlist removes yt: track cleanly from owner_uid == 0
        core.remove_track_from_playlist(h_kind, 0, Some(yt_track.id.clone()))
            .await;
        let after_rm = core.cache.get_hybrid_playlist_by_kind(h_kind).unwrap();
        assert_eq!(after_rm.tracks.len(), 1);
        assert_eq!(after_rm.tracks[0].id, "888001");

        // 5. Adding a yt: track to an existing YM playlist promotes/appends in CacheStore cleanly
        core.state.write().playlists.push(Playlist {
            uid: 777,
            kind: 4242,
            title: "Original YM List".into(),
            track_count: 0,
            ..Default::default()
        });
        core.add_track_to_playlist(4242, yt_track.clone()).await;
        core.add_track_to_playlist(4242, yt_track_2.clone()).await;
        let promoted = core
            .cache
            .get_hybrid_playlist("hybrid:ym:777:4242")
            .expect("adding yt: track to YM playlist must promote to hybrid playlist");
        assert_eq!(promoted.tracks.len(), 2);
        assert_eq!(promoted.tracks[0].id, "yt:hybVid1");
        assert_eq!(promoted.tracks[1].id, "yt:hybVid2");

        // 6. delete_playlist removes owner_uid == 0 hybrid playlist & emits PlaylistDeleted
        while rx.try_recv().is_ok() {}
        core.delete_playlist(h_kind).await;
        assert!(core.cache.get_hybrid_playlist_by_kind(h_kind).is_none());
        assert!(!core
            .state
            .read()
            .playlists
            .iter()
            .any(|p| p.owner_uid() == 0 && p.kind == h_kind));
        let mut saw_deleted = false;
        while let Ok(ev) = rx.try_recv() {
            if let CoreNotification::PlaylistDeleted { owner_uid: 0, kind } = ev
                && kind == h_kind
            {
                saw_deleted = true;
            }
        }
        assert!(saw_deleted);
    }

    #[tokio::test]
    async fn yt_artist_album_and_hybrid_playlist_like_guards_skip_ym_api() {
        let (_guard, _root) = crate::test_core_lock().await;
        let (core, _rx) = PlayerCore::start(Some("noctune_yt_like_guards_test"), false)
            .await
            .unwrap();
        assert!(core.client().is_none(), "test assumes guest mode without YM auth");

        let yt_artist = Artist {
            id: "yt:UCtestArtist".into(),
            name: "YT Test Artist".into(),
            ..Default::default()
        };
        assert!(yt_artist.is_youtube());
        core.toggle_like_artist(yt_artist.clone()).await;
        assert!(core
            .state
            .read()
            .liked_artists
            .iter()
            .any(|a| a.id == "yt:UCtestArtist"));
        core.toggle_like_artist(yt_artist).await;
        assert!(!core
            .state
            .read()
            .liked_artists
            .iter()
            .any(|a| a.id == "yt:UCtestArtist"));

        let yt_album = Album {
            id: "yt:MPREb_testAlbum".into(),
            title: "YT Test Album".into(),
            ..Default::default()
        };
        assert!(yt_album.is_youtube());
        core.toggle_like_album(yt_album.clone()).await;
        assert!(core
            .state
            .read()
            .liked_albums
            .iter()
            .any(|a| a.id == "yt:MPREb_testAlbum"));
        core.toggle_like_album(yt_album).await;
        assert!(!core
            .state
            .read()
            .liked_albums
            .iter()
            .any(|a| a.id == "yt:MPREb_testAlbum"));

        let hybrid_pl = Playlist {
            uid: 0,
            kind: 99999,
            title: "Hybrid Guard Test".into(),
            ..Default::default()
        };
        core.toggle_like_playlist(hybrid_pl).await;
        assert!(!core
            .state
            .read()
            .playlists
            .iter()
            .any(|p| p.kind == 99999));
    }

    #[tokio::test]
    async fn unimported_yt_search_playlist_opens_and_plays_without_sqlite_pollution() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let (_guard, root) = crate::test_core_lock().await;
        let iso = root.join(format!("yt-search-pl-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&iso).unwrap();
        let (core, mut rx) = PlayerCore::start_with_options(crate::PlayerCoreOptions {
            bus_suffix: Some("noctune_yt_search_pl_test".into()),
            headless_audio: true,
            isolated_dir: Some(iso.clone()),
            ..Default::default()
        })
        .await
        .unwrap();
        assert!(core.client().is_none(), "test runs in guest mode");

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let browse_body = serde_json::json!({
            "header": {
                "musicDetailHeaderRenderer": {
                    "title": { "runs": [{ "text": "Search YT Playlist" }] },
                    "subtitle": { "runs": [{ "text": "YouTube Creator" }] }
                }
            },
            "contents": {
                "singleColumnBrowseResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [{
                                        "musicPlaylistShelfRenderer": {
                                            "contents": [
                                                {
                                                    "musicResponsiveListItemRenderer": {
                                                        "playlistItemData": { "videoId": "srchPlVid1" },
                                                        "flexColumns": [
                                                            { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Track One" }] } } },
                                                            { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Artist A" }] } } }
                                                        ],
                                                        "fixedColumns": [
                                                            { "musicResponsiveListItemFixedColumnRenderer": { "text": { "runs": [{ "text": "3:15" }] } } }
                                                        ]
                                                    }
                                                },
                                                {
                                                    "musicResponsiveListItemRenderer": {
                                                        "playlistItemData": { "videoId": "srchPlVid2" },
                                                        "flexColumns": [
                                                            { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Track Two" }] } } },
                                                            { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Artist B" }] } } }
                                                        ],
                                                        "fixedColumns": [
                                                            { "musicResponsiveListItemFixedColumnRenderer": { "text": { "runs": [{ "text": "4:02" }] } } }
                                                        ]
                                                    }
                                                }
                                            ]
                                        }
                                    }]
                                }
                            }
                        }
                    }]
                }
            }
        })
        .to_string();

        let srv = tokio::spawn(async move {
            let dummy_audio = b"DUMMY_M4A_BYTES_0123456789";
            for _ in 0..8 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let body_clone = browse_body.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req_txt = String::from_utf8_lossy(&buf[..n]);
                    if req_txt.starts_with("POST ") {
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body_clone.len()
                        );
                        let _ = sock.write_all(hdr.as_bytes()).await;
                        let _ = sock.write_all(body_clone.as_bytes()).await;
                    } else {
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            dummy_audio.len()
                        );
                        let _ = sock.write_all(hdr.as_bytes()).await;
                        let _ = sock.write_all(dummy_audio).await;
                    }
                });
            }
        });

        // Pre-populate StreamCache for the first track so play_playlist_by_id resolves locally.
        let audio_url = format!("http://{addr}/stream.m4a");
        core.stream_cache
            .download_to_cache_routed(
                None,
                None,
                &[],
                &crate::stream_cache::yt_stream_cache_key("srchPlVid1"),
                noctune_api::AudioQuality::High,
                &audio_url,
                None,
                "m4a",
                &|| false,
                None,
            )
            .await
            .unwrap();

        let yt_stub = noctune_ytmusic::YtPlaylist {
            playlist_id: "PLsearch999".into(),
            browse_id: "VLPLsearch999".into(),
            title: "Search YT Playlist".into(),
            author: Some("YouTube Creator".into()),
            cover_url: None,
            tracks: Vec::new(),
            continuation: None,
        };
        let unified = build_unified_search_response(
            "search pl",
            None,
            Some(&noctune_ytmusic::YtSearchResults {
                playlists: vec![yt_stub],
                ..Default::default()
            }),
        );
        let pl_kind = unified.playlists[0].kind;
        assert_eq!(unified.playlists[0].owner_uid(), 0);
        assert!(core.cache.load_hybrid_playlists().is_empty());
        core.state.write().unified_search = Some(unified);

        let mock_yt = noctune_ytmusic::YtMusicClient::with_endpoints(
            Arc::clone(core.yt.router()),
            noctune_ytmusic::YtEndpointConfig::with_mock_base(format!("http://{addr}")),
        );

        while rx.try_recv().is_ok() {}
        core.load_playlist_with_yt(&mock_yt, 0, pl_kind).await;

        let mut loaded_pl = None;
        while let Ok(ev) = rx.try_recv() {
            if let CoreNotification::PlaylistLoaded(pl) = ev {
                loaded_pl = Some(pl);
            }
        }
        let loaded_pl = loaded_pl.expect("unimported YT search playlist should emit PlaylistLoaded");
        assert_eq!(loaded_pl.owner_uid(), 0);
        assert_eq!(loaded_pl.kind, pl_kind);
        assert_eq!(loaded_pl.title, "Search YT Playlist");
        assert_eq!(loaded_pl.tracks.len(), 2);
        assert!(
            core.cache.load_hybrid_playlists().is_empty(),
            "opening YT search playlist must NOT pollute SQLite hybrid_playlists"
        );

        core.play_playlist_by_id_with_yt(&mock_yt, 0, pl_kind).await;
        {
            let st = core.state.read();
            assert_eq!(st.queue.len(), 2);
            assert_eq!(st.queue[0].id, "yt:srchPlVid1");
            assert_eq!(st.queue[1].id, "yt:srchPlVid2");
        }
        assert!(
            core.cache.load_hybrid_playlists().is_empty(),
            "playing YT search playlist must NOT pollute SQLite hybrid_playlists"
        );

        // Unknown synthetic kind still returns PlaylistLoadFailed cleanly
        while rx.try_recv().is_ok() {}
        core.load_playlist(0, 123_456_789).await;
        let mut saw_failed = false;
        while let Ok(ev) = rx.try_recv() {
            if let CoreNotification::PlaylistLoadFailed { owner_uid: 0, kind: 123_456_789, .. } = ev {
                saw_failed = true;
            }
        }
        assert!(saw_failed);

        srv.abort();
        let _ = std::fs::remove_dir_all(&iso);
    }

    #[tokio::test]
    async fn provider_mode_youtube_only_bootstraps_without_auth_required_and_resolves_discovered_playlists() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let (_guard, root) = crate::test_core_lock().await;
        noctune_api::set_auth_root(root.clone());
        let iso = root.join(format!("provider-mode-yt-only-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&iso).expect("create isolated test dir");

        let (core, mut rx) = PlayerCore::start_with_options(crate::PlayerCoreOptions {
            bus_suffix: Some("noctune_provider_mode_yt_only_test".into()),
            enable_tray: false,
            headless_audio: true,
            isolated_dir: Some(iso.clone()),
            ..Default::default()
        })
        .await
        .expect("start isolated PlayerCore");

        // 1. Switch to YoutubeOnly and verify mode predicates + client() guard.
        core.set_provider_mode(noctune_cache::MusicProviderMode::YoutubeOnly)
            .await;
        assert_eq!(
            core.provider_mode(),
            noctune_cache::MusicProviderMode::YoutubeOnly
        );
        assert!(core.is_youtube_only());
        assert!(core.is_youtube_enabled());
        assert!(core.client().is_none());

        // Even if an internal YM client exists, YoutubeOnly strictly hides it from client().
        *core.client.write() =
            Some(NoctuneApiClient::new("dummy_ym_token", 42).expect("build dummy client"));
        assert!(
            core.client().is_none(),
            "client() must return None in YoutubeOnly even if an internal YM client is held"
        );
        *core.client.write() = None;

        // Wait briefly for the spawned unauthenticated sync_library from set_provider_mode, then drain.
        let _ = tokio::time::timeout(Duration::from_millis(200), async {
            while let Some(ev) = rx.recv().await {
                if matches!(ev, CoreNotification::LibraryUpdated) {
                    break;
                }
            }
        })
        .await;
        while rx.try_recv().is_ok() {}

        // 2. bootstrap_session() in YoutubeOnly emits ProviderModeChanged(YoutubeOnly) and NEVER AuthRequired(_).
        core.bootstrap_session().await;
        let mut saw_provider_mode_yt_only = false;
        let mut saw_auth_required = false;
        let _ = tokio::time::timeout(Duration::from_secs(2), async {
            while let Some(ev) = rx.recv().await {
                match ev {
                    CoreNotification::ProviderModeChanged(
                        noctune_cache::MusicProviderMode::YoutubeOnly,
                    ) => {
                        saw_provider_mode_yt_only = true;
                    }
                    CoreNotification::AuthRequired(_) => {
                        saw_auth_required = true;
                    }
                    CoreNotification::LibraryUpdated if saw_provider_mode_yt_only => {
                        break;
                    }
                    _ => {}
                }
            }
        })
        .await;
        while let Ok(ev) = rx.try_recv() {
            if matches!(ev, CoreNotification::AuthRequired(_)) {
                saw_auth_required = true;
            }
        }
        assert!(
            saw_provider_mode_yt_only,
            "bootstrap_session in YoutubeOnly must emit ProviderModeChanged(YoutubeOnly)"
        );
        assert!(
            !saw_auth_required,
            "bootstrap_session in YoutubeOnly must NEVER emit AuthRequired"
        );

        // 3. Discovered YT Home playlist resolves via yt_discovered_playlists without polluting SQLite.
        let home_shelf = noctune_ytmusic::YtHomeShelf {
            title: "Home Mixes".into(),
            items: vec![noctune_ytmusic::YtHomeItem::Playlist(
                noctune_ytmusic::YtPlaylist {
                    playlist_id: "PL_HOME_DISC_1".into(),
                    browse_id: "VLPL_HOME_DISC_1".into(),
                    title: "Discovered YT Mix".into(),
                    author: Some("YouTube Music".into()),
                    cover_url: None,
                    tracks: Vec::new(),
                    continuation: None,
                },
            )],
        };
        let (_landing, discovered) = crate::ytmusic::yt_home_shelves_to_landing(&[home_shelf]);
        assert_eq!(discovered.len(), 1);
        let disc_kind = discovered[0].kind;
        core.yt_discovered_playlists
            .write()
            .insert(disc_kind, discovered[0].clone());

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock yt playlist server");
        let addr = listener.local_addr().expect("mock server addr");
        let browse_body = serde_json::json!({
            "header": {
                "musicDetailHeaderRenderer": {
                    "title": { "runs": [{ "text": "Discovered YT Mix" }] },
                    "subtitle": { "runs": [{ "text": "YouTube Music" }] }
                }
            },
            "contents": {
                "musicPlaylistShelfRenderer": {
                    "contents": [{
                        "musicResponsiveListItemRenderer": {
                            "playlistItemData": { "videoId": "discVid1" },
                            "flexColumns": [
                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Discovered Song" }] } } },
                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "YT Artist" }, { "text": "3:10" }] } } }
                            ]
                        }
                    }]
                }
            }
        })
        .to_string();

        let srv = tokio::spawn(async move {
            for _ in 0..4 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let body_clone = browse_body.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let _ = sock.read(&mut buf).await;
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body_clone.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(body_clone.as_bytes()).await;
                });
            }
        });

        let mock_yt = noctune_ytmusic::YtMusicClient::with_endpoints(
            Arc::clone(core.yt.router()),
            noctune_ytmusic::YtEndpointConfig::with_mock_base(format!("http://{addr}")),
        );
        mock_yt.set_visitor_data(Some("CgtMOCKVISITOR1".into()));

        while rx.try_recv().is_ok() {}
        core.load_playlist_with_yt(&mock_yt, 0, disc_kind).await;
        let mut loaded_disc_pl = None;
        while let Ok(ev) = rx.try_recv() {
            if let CoreNotification::PlaylistLoaded(pl) = ev {
                loaded_disc_pl = Some(pl);
            }
        }
        let loaded_disc_pl =
            loaded_disc_pl.expect("discovered YT playlist must emit PlaylistLoaded");
        assert_eq!(loaded_disc_pl.owner_uid(), 0);
        assert_eq!(loaded_disc_pl.kind, disc_kind);
        assert_eq!(loaded_disc_pl.title, "Discovered YT Mix");
        assert_eq!(loaded_disc_pl.tracks.len(), 1);
        assert_eq!(loaded_disc_pl.tracks[0].id, "yt:discVid1");
        assert!(
            core.cache.load_hybrid_playlists().is_empty(),
            "resolving discovered YT playlist must not pollute hybrid_playlists"
        );
        srv.abort();

        // 4. load_rotor_catalog() in YoutubeOnly emits a non-empty station catalog.
        while rx.try_recv().is_ok() {}
        core.load_rotor_catalog().await;
        let mut rotor_station_count = None;
        while let Ok(ev) = rx.try_recv() {
            if let CoreNotification::RotorCatalogLoaded {
                stations,
                dashboard,
                ..
            } = ev
            {
                assert!(!dashboard.is_empty(), "YoutubeOnly dashboard must be non-empty");
                rotor_station_count = Some(stations.len());
            }
        }
        assert!(
            rotor_station_count.is_some_and(|n| n > 0),
            "load_rotor_catalog in YoutubeOnly must emit non-empty RotorCatalogLoaded"
        );

        // 5. save_queue_to_playlist in YoutubeOnly saves a local hybrid playlist into st.playlists.
        let yt_queue_track = crate::ytmusic::yt_track_to_model(&YtTrack {
            video_id: "queueSaveVid1".into(),
            title: "Queue Track One".into(),
            artists: vec![noctune_ytmusic::YtArtistRef {
                browse_id: None,
                name: "YT Performer".into(),
            }],
            duration_secs: Some(190),
            ..Default::default()
        });
        core.state
            .write()
            .set_queue_with_fresh_ids(vec![yt_queue_track]);
        while rx.try_recv().is_ok() {}
        core.save_queue_to_playlist("My YT Queue Mix".into()).await;

        let mut toasts = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            if let CoreNotification::Toast(msg) = ev {
                toasts.push(msg);
            }
        }
        assert!(
            !toasts.iter().any(|t| t.contains("Сначала войди в аккаунт")),
            "save_queue_to_playlist in YoutubeOnly must not fail with login prompt: {toasts:?}"
        );
        assert!(
            toasts.iter().any(|t| t.contains("My YT Queue Mix")),
            "expected confirmation toast for saved queue playlist, got: {toasts:?}"
        );
        {
            let st = core.state.read();
            let saved_pl = st
                .playlists
                .iter()
                .find(|p| p.owner_uid() == 0 && p.title == "My YT Queue Mix")
                .expect("saved queue playlist must be present in st.playlists");
            assert_eq!(saved_pl.track_count, 1);
            assert_eq!(saved_pl.tracks.len(), 1);
            assert_eq!(saved_pl.tracks[0].id, "yt:queueSaveVid1");
        }

        // 6. Switching to YandexOnly disables YouTube and clears unified_search.
        core.state.write().unified_search = Some(UnifiedSearchResponse {
            query: "synthwave".into(),
            ..Default::default()
        });
        core.set_provider_mode(noctune_cache::MusicProviderMode::YandexOnly)
            .await;
        assert_eq!(
            core.provider_mode(),
            noctune_cache::MusicProviderMode::YandexOnly
        );
        assert!(!core.is_youtube_only());
        assert!(!core.is_youtube_enabled());
        assert!(
            core.state.read().unified_search.is_none(),
            "switching to YandexOnly must clear unified_search"
        );

        let _ = std::fs::remove_dir_all(&iso);
    }
}
