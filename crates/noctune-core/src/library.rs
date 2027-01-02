use crate::media_sync::track_to_compact;
use crate::{CoreNotification, PlayerCore, TrackSource, UnifiedSearchResponse};
use anyhow::Result;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, OnceLock};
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

fn auth_io_lock() -> &'static parking_lot::Mutex<()> {
    static LOCK: OnceLock<parking_lot::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| parking_lot::Mutex::new(()))
}

fn auth_seq() -> &'static std::sync::atomic::AtomicU64 {
    static SEQ: OnceLock<std::sync::atomic::AtomicU64> = OnceLock::new();
    SEQ.get_or_init(|| std::sync::atomic::AtomicU64::new(0))
}

fn likes_db_lock() -> &'static parking_lot::Mutex<()> {
    static LOCK: OnceLock<parking_lot::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| parking_lot::Mutex::new(()))
}

fn entity_like_inflight() -> &'static parking_lot::Mutex<HashSet<String>> {
    static SET: OnceLock<parking_lot::Mutex<HashSet<String>>> = OnceLock::new();
    SET.get_or_init(|| parking_lot::Mutex::new(HashSet::new()))
}

fn offline_download_inflight() -> &'static parking_lot::Mutex<HashSet<String>> {
    static SET: OnceLock<parking_lot::Mutex<HashSet<String>>> = OnceLock::new();
    SET.get_or_init(|| parking_lot::Mutex::new(HashSet::new()))
}

struct StaticInflightGuard {
    set: &'static parking_lot::Mutex<HashSet<String>>,
    key: String,
}

impl StaticInflightGuard {
    fn try_acquire(
        set: &'static parking_lot::Mutex<HashSet<String>>,
        key: String,
    ) -> Option<Self> {
        if set.lock().insert(key.clone()) {
            Some(Self { set, key })
        } else {
            None
        }
    }
}

impl Drop for StaticInflightGuard {
    fn drop(&mut self) {
        self.set.lock().remove(&self.key);
    }
}

struct CoverInflightGuard {
    inflight: Arc<parking_lot::RwLock<HashSet<String>>>,
    url: String,
}

impl Drop for CoverInflightGuard {
    fn drop(&mut self) {
        self.inflight.write().remove(&self.url);
    }
}

struct TempFileGuard {
    path: PathBuf,
    disarmed: bool,
}

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            disarmed: false,
        }
    }

    fn disarm(&mut self) {
        self.disarmed = true;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if !self.disarmed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

fn is_windows_reserved_stem(stem: &str) -> bool {
    let upper = stem.to_ascii_uppercase();
    if matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        return true;
    }
    if let Some(num) = upper
        .strip_prefix("COM")
        .or_else(|| upper.strip_prefix("LPT"))
    {
        return num.len() == 1 && num.bytes().all(|b| matches!(b, b'1'..=b'9'));
    }
    false
}

fn safe_offline_stem(track_id: &str) -> String {
    let is_simple_safe = !track_id.is_empty()
        && track_id.len() <= 64
        && track_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if is_simple_safe && !is_windows_reserved_stem(track_id) {
        track_id.to_string()
    } else {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(track_id.as_bytes());
        let hex_full = hex::encode(digest);
        format!("trk_{}", &hex_full[..32])
    }
}

fn offline_track_file_paths(
    offline_dir: &Path,
    track_id: &str,
    ext: &str,
) -> Result<(PathBuf, PathBuf)> {
    if ext.is_empty() || !ext.bytes().all(|b| b.is_ascii_alphanumeric()) {
        anyhow::bail!("Некорректное расширение офлайн-файла");
    }
    let stem = safe_offline_stem(track_id);
    let dest_name = format!("{stem}.{ext}");
    let tmp_name = format!("{stem}.{ext}.{}.tmp", uuid::Uuid::new_v4().simple());
    for name in [&dest_name, &tmp_name] {
        let mut comps = Path::new(name).components();
        if !matches!(comps.next(), Some(Component::Normal(_))) || comps.next().is_some() {
            anyhow::bail!("Небезопасное имя офлайн-файла");
        }
    }
    let dest = offline_dir.join(&dest_name);
    let tmp = offline_dir.join(&tmp_name);
    if dest.parent() != Some(offline_dir) || tmp.parent() != Some(offline_dir) {
        anyhow::bail!("Путь офлайн-файла выходит за пределы каталога загрузок");
    }
    Ok((dest, tmp))
}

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
        self.finish_login_inner(token, refresh_token, x_token, expires_at, device_id, None)
            .await
    }

    async fn finish_login_inner(
        self: &Arc<Self>,
        token: String,
        refresh_token: Option<String>,
        x_token: Option<String>,
        expires_at: Option<u64>,
        device_id: Option<String>,
        expected_mode_gen: Option<u64>,
    ) -> Result<AccountStatus> {
        let start_load_gen = self
            .load_generation
            .load(std::sync::atomic::Ordering::Acquire);
        let tmp = NoctuneApiClient::new(token.clone(), 0)?;
        let status = tmp.account_status_full().await?;
        let uid = status.account.uid;
        if uid == 0 {
            anyhow::bail!("Токен недействителен (uid = 0)");
        }
        if let Some(expected_gen) = expected_mode_gen
            && (self
                .provider_mode_gen
                .load(std::sync::atomic::Ordering::Acquire)
                != expected_gen
                || self.is_youtube_only())
        {
            return Ok(status);
        }
        let client = tmp.with_uid(uid);
        let auth_method = if x_token.is_some() {
            "Magic QR (Passport)"
        } else if refresh_token.is_some() {
            "OAuth (автообновление)"
        } else {
            "OAuth-токен"
        }
        .to_string();
        let save_err = {
            let _auth_guard = auth_io_lock().lock();
            if self
                .load_generation
                .load(std::sync::atomic::Ordering::Acquire)
                != start_load_gen
            {
                anyhow::bail!("Сессия была сброшена во время входа");
            }
            if let Some(expected_gen) = expected_mode_gen
                && (self
                    .provider_mode_gen
                    .load(std::sync::atomic::Ordering::Acquire)
                    != expected_gen
                    || self.is_youtube_only())
            {
                return Ok(status);
            }
            auth_seq().fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            let err = save_auth(&StoredAuth {
                token,
                uid,
                login: status.account.login.clone(),
                refresh_token,
                x_token,
                expires_at,
                device_id,
                avatar_id: status.avatar_id.clone(),
            })
            .err();
            *self.client.write() = Some(client);
            err
        };
        if let Some(e) = save_err {
            tracing::warn!("Failed to save auth credentials: {e:#}");
            self.emit(CoreNotification::Toast(format!(
                "Не удалось сохранить сессию: {e}"
            )));
        }
        if !self.is_headless_speaker
            && let Some(av_url) = status.avatar_url()
        {
            self.request_cover(av_url);
        }
        {
            let mut st = self.state.write();
            st.account = Some(status.clone());
            st.auth_method = auth_method;
            st.token_expires_at = expires_at;
        }
        self.emit(CoreNotification::AuthReady(status.clone()));

        // Headless Connect speakers receive tracks/queues remotely — skip fetching desktop
        // landing shelves, full library collections, Ynison, and desktop session restore so
        // 238 MiB embedded targets stay well under RAM limits.
        if !self.is_headless_speaker {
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
        }

        Ok(status)
    }

    /// Authenticate with a raw Yandex OAuth token, validate against `account/status`, persist, and sync library.
    pub async fn login_with_token(self: &Arc<Self>, token: String) -> Result<AccountStatus> {
        self.finish_login(token, None, None, None, None).await
    }

    /// Re-fetch full account status (Plus subscription, expiry, options, avatar) from Yandex API.
    pub async fn refresh_account_status(self: &Arc<Self>) -> Result<AccountStatus> {
        let Some(client) = self.client() else {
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
        {
            let _auth_guard = auth_io_lock().lock();
            if let Some(mut saved) = load_saved_auth()
                && saved.uid == status.account.uid
                && (saved.avatar_id != status.avatar_id || saved.login != status.account.login)
            {
                saved.login = status.account.login.clone();
                saved.avatar_id = status.avatar_id.clone();
                if let Err(e) = save_auth(&saved) {
                    tracing::warn!("Failed to update saved auth profile: {e:#}");
                }
            }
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
        device_id: Option<&str>,
        expected_mode_gen: Option<u64>,
    ) -> Option<AccountStatus> {
        if let Some(rt) = refresh_token
            && let Ok(fresh) = refresh_oauth_token(rt).await
        {
            let expires_at = fresh.expires_at_unix();
            let next_refresh = fresh
                .refresh_token
                .or_else(|| refresh_token.map(str::to_string));
            let next_x = x_token.map(str::to_string);
            let next_device_id = device_id
                .map(str::to_string)
                .or_else(|| Some(stable_device_id()));
            if let Ok(status) = self
                .finish_login_inner(
                    fresh.access_token,
                    next_refresh,
                    next_x,
                    expires_at,
                    next_device_id,
                    expected_mode_gen,
                )
                .await
            {
                return Some(status);
            }
        }
        if let Some(xt) = x_token
            && let Ok(fresh) = exchange_x_token_for_music_token(xt).await
        {
            let expires_at = fresh.expires_at_unix();
            let next_refresh = fresh
                .refresh_token
                .or_else(|| refresh_token.map(str::to_string));
            let next_device_id = device_id.map(str::to_string);
            if let Ok(status) = self
                .finish_login_inner(
                    fresh.access_token,
                    next_refresh,
                    Some(xt.to_string()),
                    expires_at,
                    next_device_id,
                    expected_mode_gen,
                )
                .await
            {
                return Some(status);
            }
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
        let mode_gen = self
            .provider_mode_gen
            .load(std::sync::atomic::Ordering::Acquire);
        match self.try_restore_saved_auth().await {
            Ok(Some(_)) => {}
            Ok(None) => {
                if self
                    .provider_mode_gen
                    .load(std::sync::atomic::Ordering::Acquire)
                    == mode_gen
                    && !self.is_youtube_only()
                {
                    self.emit(CoreNotification::AuthRequired(None));
                }
            }
            Err(e) => {
                if self
                    .provider_mode_gen
                    .load(std::sync::atomic::Ordering::Acquire)
                    == mode_gen
                    && !self.is_youtube_only()
                {
                    self.emit(CoreNotification::AuthRequired(Some(e.to_string())));
                }
            }
        }
    }

    /// Restore Noctune's own saved session on startup, silently renewing expiring/expired tokens
    /// via `refresh_token` or `x_token`. Never reads external apps automatically (opt-in via button).
    pub async fn try_restore_saved_auth(self: &Arc<Self>) -> Result<Option<AccountStatus>> {
        let mode_gen = self
            .provider_mode_gen
            .load(std::sync::atomic::Ordering::Acquire);
        if self.is_youtube_only() {
            return Ok(None);
        }
        let Some(saved) = load_saved_auth() else {
            return Ok(None);
        };
        if saved.is_expiring_soon(86_400)
            && let Some(status) = self
                .renew_saved_session(
                    saved.refresh_token.as_deref(),
                    saved.x_token.as_deref(),
                    saved.device_id.as_deref(),
                    Some(mode_gen),
                )
                .await
        {
            if self
                .provider_mode_gen
                .load(std::sync::atomic::Ordering::Acquire)
                != mode_gen
                || self.is_youtube_only()
            {
                return Ok(None);
            }
            return Ok(Some(status));
        }

        let saved_refresh = saved.refresh_token.clone();
        let saved_x = saved.x_token.clone();
        let saved_device_id = saved.device_id.clone();
        match self
            .finish_login_inner(
                saved.token,
                saved.refresh_token,
                saved.x_token,
                saved.expires_at,
                saved.device_id,
                Some(mode_gen),
            )
            .await
        {
            Ok(status) => {
                if self
                    .provider_mode_gen
                    .load(std::sync::atomic::Ordering::Acquire)
                    != mode_gen
                    || self.is_youtube_only()
                {
                    return Ok(None);
                }
                Ok(Some(status))
            }
            Err(first_err) => {
                if self
                    .provider_mode_gen
                    .load(std::sync::atomic::Ordering::Acquire)
                    != mode_gen
                    || self.is_youtube_only()
                {
                    return Ok(None);
                }
                if let Some(status) = self
                    .renew_saved_session(
                        saved_refresh.as_deref(),
                        saved_x.as_deref(),
                        saved_device_id.as_deref(),
                        Some(mode_gen),
                    )
                    .await
                {
                    if self
                        .provider_mode_gen
                        .load(std::sync::atomic::Ordering::Acquire)
                        != mode_gen
                        || self.is_youtube_only()
                    {
                        return Ok(None);
                    }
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
        let logout_seq = auth_seq()
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            .wrapping_add(1);
        #[cfg(any(target_os = "android", target_os = "ios"))]
        self.play_generation.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        // Only revoke on Yandex's server if Noctune itself issued this device-bound token
        // (never revoke tokens auto-imported from the official Yandex Music desktop app).
        let cache = self.cache.clone();
        self.rt_handle.spawn(async move {
            let revoke_tok = tokio::task::spawn_blocking(move || {
                let _auth_guard = auth_io_lock().lock();
                if auth_seq().load(std::sync::atomic::Ordering::Acquire) != logout_seq {
                    return None;
                }
                let tok = load_saved_auth()
                    .filter(|a| a.device_id.is_some())
                    .map(|a| a.token);
                clear_auth();
                noctune_cache::PlaybackSession::clear();
                let _ = cache.clear_account_data();
                tok
            })
            .await
            .ok()
            .flatten();
            if let Some(tok) = revoke_tok
                && let Err(e) = revoke_oauth_token(&tok).await
            {
                tracing::debug!("Server token revoke skipped: {e}");
            }
        });
        *self.client.write() = None;
        *self.rotor.write() = None;
        *self.yt_wave_state.write() = crate::YtWaveSessionState::default();
        self.yt_search_continuations.write().clear();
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

    pub(crate) fn load_yt_liked_tracks_with_migration(&self) -> Vec<Track> {
        let yt_likes = self.cache.load_yt_liked_tracks();
        if !yt_likes.is_empty() {
            return yt_likes;
        }
        let (_, legacy_likes) = self.cache.load_liked_tracks();
        let migrated: Vec<Track> = legacy_likes
            .into_iter()
            .filter(Track::is_youtube)
            .collect();
        if !migrated.is_empty() {
            let _ = self.cache.save_yt_liked_tracks(&migrated);
        }
        migrated
    }

    pub(crate) fn filter_state_for_provider_mode(&self, mode: noctune_cache::MusicProviderMode) {
        let (_, raw_ym_likes) = self.cache.load_liked_tracks();
        let ym_likes_disk: Vec<Track> = raw_ym_likes
            .into_iter()
            .filter(|t| !t.is_youtube())
            .collect();
        let yt_likes_disk: Vec<Track> = if mode.uses_youtube() {
            self.load_yt_liked_tracks_with_migration()
        } else {
            Vec::new()
        };
        let restored_likes_disk: Vec<Track> = if mode.uses_yandex() {
            self.cache.load_restored_liked_tracks()
        } else {
            Vec::new()
        };
        let restored_albums_disk: Vec<Album> = if mode.uses_yandex() {
            self.cache.load_restored_liked_albums()
        } else {
            Vec::new()
        };
        let active_manifest = self.active_uncensor_manifest();
        let yt_albums_disk: Vec<Album> = if mode.uses_youtube() {
            self.cache.load_yt_liked_albums()
        } else {
            Vec::new()
        };
        let yt_artists_disk: Vec<Artist> = if mode.uses_youtube() {
            self.cache.load_yt_liked_artists()
        } else {
            Vec::new()
        };
        let ym_playlists_disk: Vec<Playlist> = if mode.uses_yandex() {
            self.cache
                .load_playlists()
                .into_iter()
                .filter(|p| !p.is_hybrid_or_youtube())
                .collect()
        } else {
            Vec::new()
        };
        let hybrid_playlists_disk: Vec<Playlist> = if mode.uses_youtube() {
            self.cache
                .load_hybrid_playlists()
                .into_iter()
                .map(|r| r.to_playlist())
                .collect()
        } else {
            Vec::new()
        };
        let yt_saved_playlists_disk: Vec<Playlist> = if mode.uses_youtube() {
            self.cache.load_yt_saved_playlists()
        } else {
            Vec::new()
        };

        if mode.uses_youtube() && !yt_saved_playlists_disk.is_empty() {
            let mut disc = self.yt_discovered_playlists.write();
            for pl in &yt_saved_playlists_disk {
                disc.entry(pl.kind).or_insert_with(|| pl.clone());
            }
        }

        let canonical_links: HashMap<String, String> = if mode == noctune_cache::MusicProviderMode::Hybrid {
            let mut vids: HashSet<String> = yt_likes_disk
                .iter()
                .filter_map(|t| t.youtube_video_id().map(str::to_string))
                .collect();
            {
                let st_r = self.state.read();
                for t in st_r.liked_tracks.iter().filter(|t| t.is_youtube()) {
                    if let Some(vid) = t.youtube_video_id() {
                        vids.insert(vid.to_string());
                    }
                }
            }
            resolve_canonical_links_map(&self.cache, vids)
        } else {
            HashMap::new()
        };

        let mut st = self.state.write();
        match mode {
            noctune_cache::MusicProviderMode::YoutubeOnly => {
                let mut seen_t = HashSet::new();
                let mut likes = Vec::new();
                for t in yt_likes_disk
                    .into_iter()
                    .chain(st.liked_tracks.iter().filter(|t| t.is_youtube()).cloned())
                {
                    if t.is_youtube() && seen_t.insert(t.id.clone()) {
                        likes.push(t);
                    }
                }
                st.liked_ids = likes.iter().map(|t| t.id.clone()).collect();
                st.liked_tracks = likes;

                let mut seen_a = HashSet::new();
                let mut albums = Vec::new();
                for a in yt_albums_disk
                    .into_iter()
                    .chain(st.liked_albums.iter().filter(|a| a.is_youtube()).cloned())
                {
                    if a.is_youtube() && seen_a.insert(a.id.clone()) {
                        albums.push(a);
                    }
                }
                st.liked_albums = albums;

                let mut seen_ar = HashSet::new();
                let mut artists = Vec::new();
                for a in yt_artists_disk
                    .into_iter()
                    .chain(st.liked_artists.iter().filter(|a| a.is_youtube()).cloned())
                {
                    if a.is_youtube() && seen_ar.insert(a.id.clone()) {
                        artists.push(a);
                    }
                }
                st.liked_artists = artists;

                let mut seen_p = HashSet::new();
                let mut playlists = Vec::new();
                for p in hybrid_playlists_disk
                    .into_iter()
                    .chain(yt_saved_playlists_disk)
                    .chain(
                        st.playlists
                            .iter()
                            .filter(|p| p.owner_uid() == 0)
                            .cloned(),
                    )
                {
                    if p.owner_uid() == 0 && seen_p.insert((p.owner_uid(), p.kind)) {
                        playlists.push(p);
                    }
                }
                st.playlists = playlists;

                st.ynison = None;
                st.multivibe_rooms.clear();
                st.unified_search = None;
                if st.wave_active && !st.current_track.as_ref().is_some_and(Track::is_youtube) {
                    st.wave_active = false;
                    st.wave_generative_active = false;
                    st.wave_session_id = None;
                }
            }
            noctune_cache::MusicProviderMode::YandexOnly => {
                let mut seen_t = HashSet::new();
                let mut likes = Vec::new();
                for mut t in restored_likes_disk
                    .into_iter()
                    .chain(ym_likes_disk)
                    .chain(st.liked_tracks.iter().filter(|t| !t.is_youtube()).cloned())
                {
                    if !t.is_youtube() && seen_t.insert(t.id.clone()) {
                        if let Some(ref m) = active_manifest {
                            m.apply_track_override(&mut t);
                        }
                        likes.push(t);
                    }
                }
                st.liked_ids = likes.iter().map(|t| t.id.clone()).collect();
                st.liked_tracks = likes;

                let mut seen_a = HashSet::new();
                let mut albums = Vec::new();
                for mut a in restored_albums_disk
                    .into_iter()
                    .chain(st.liked_albums.iter().filter(|a| !a.is_youtube()).cloned())
                {
                    if !a.is_youtube() && seen_a.insert(a.id.clone()) {
                        if let Some(ref m) = active_manifest {
                            m.apply_album_override(&mut a);
                        }
                        albums.push(a);
                    }
                }
                st.liked_albums = albums;
                st.liked_artists.retain(|a| !a.is_youtube());

                let mut seen_p = HashSet::new();
                let mut playlists = Vec::new();
                for p in ym_playlists_disk.into_iter().chain(
                    st.playlists
                        .iter()
                        .filter(|p| !p.is_hybrid_or_youtube())
                        .cloned(),
                ) {
                    if !p.is_hybrid_or_youtube() && seen_p.insert((p.owner_uid(), p.kind)) {
                        playlists.push(p);
                    }
                }
                st.playlists = playlists;

                st.unified_search = None;
                st.yt_versions_for_track = None;
                st.yt_versions_loading = false;
                if st.wave_active && st.current_track.as_ref().is_some_and(Track::is_youtube) {
                    st.wave_active = false;
                    st.wave_generative_active = false;
                    st.wave_session_id = None;
                }
            }
            noctune_cache::MusicProviderMode::Hybrid => {
                let mut seen_ym = HashSet::new();
                let mut ym_likes: Vec<Track> = Vec::new();
                for mut t in restored_likes_disk
                    .into_iter()
                    .chain(ym_likes_disk)
                    .chain(st.liked_tracks.iter().filter(|t| !t.is_youtube()).cloned())
                {
                    if !t.is_youtube() && seen_ym.insert(t.id.clone()) {
                        if let Some(ref m) = active_manifest {
                            m.apply_track_override(&mut t);
                        }
                        ym_likes.push(t);
                    }
                }
                let yt_likes: Vec<Track> = yt_likes_disk
                    .into_iter()
                    .chain(st.liked_tracks.iter().filter(|t| t.is_youtube()).cloned())
                    .collect();
                let mut unusable_ym_ids: HashSet<String> = st.unavailable_track_ids.clone();
                for t in &ym_likes {
                    let covered = active_manifest
                        .as_ref()
                        .is_some_and(|m| m.has_audio_replacement(&t.id));
                    if !covered && !t.is_youtube() && Self::is_track_blocked_in_state(&st, t) {
                        unusable_ym_ids.insert(t.id.clone());
                    }
                }
                let (likes, liked_ids) = dedupe_hybrid_liked_tracks(
                    &canonical_links,
                    ym_likes,
                    yt_likes,
                    &unusable_ym_ids,
                );
                st.liked_ids = liked_ids;
                st.liked_tracks = likes;

                let mut seen_ym_a = HashSet::new();
                let mut ym_albums: Vec<Album> = Vec::new();
                for mut a in restored_albums_disk
                    .into_iter()
                    .chain(st.liked_albums.iter().filter(|a| !a.is_youtube()).cloned())
                {
                    if !a.is_youtube() && seen_ym_a.insert(a.id.clone()) {
                        if let Some(ref m) = active_manifest {
                            m.apply_album_override(&mut a);
                        }
                        ym_albums.push(a);
                    }
                }
                let yt_albums: Vec<Album> = yt_albums_disk
                    .into_iter()
                    .chain(st.liked_albums.iter().filter(|a| a.is_youtube()).cloned())
                    .collect();
                st.liked_albums = dedupe_hybrid_liked_albums(ym_albums, yt_albums);

                let ym_artists: Vec<Artist> = st
                    .liked_artists
                    .iter()
                    .filter(|a| !a.is_youtube())
                    .cloned()
                    .collect();
                let yt_artists: Vec<Artist> = yt_artists_disk
                    .into_iter()
                    .chain(st.liked_artists.iter().filter(|a| a.is_youtube()).cloned())
                    .collect();
                st.liked_artists = dedupe_hybrid_liked_artists(ym_artists, yt_artists);

                let mut seen_p = HashSet::new();
                let mut playlists = Vec::new();
                for p in ym_playlists_disk
                    .into_iter()
                    .chain(
                        st.playlists
                            .iter()
                            .filter(|p| !p.is_hybrid_or_youtube())
                            .cloned(),
                    )
                    .chain(hybrid_playlists_disk)
                    .chain(yt_saved_playlists_disk)
                    .chain(
                        st.playlists
                            .iter()
                            .filter(|p| p.owner_uid() == 0)
                            .cloned(),
                    )
                {
                    if seen_p.insert((p.owner_uid(), p.kind)) {
                        playlists.push(p);
                    }
                }
                st.playlists = playlists;
            }
        }
    }

    pub async fn sync_library(self: &Arc<Self>) {
        if self.is_headless_speaker {
            return;
        }
        let mode_gen = self
            .provider_mode_gen
            .load(std::sync::atomic::Ordering::Acquire);
        let load_gen = self
            .load_generation
            .load(std::sync::atomic::Ordering::Acquire);
        let mode = self.provider_mode();
        if mode.is_youtube_only() {
            self.sync_yt_only_library(mode_gen, load_gen).await;
            return;
        }
        let Some(cli) = self.client() else { return };
        let is_stale = || {
            self.provider_mode_gen
                .load(std::sync::atomic::Ordering::Acquire)
                != mode_gen
                || self
                    .load_generation
                    .load(std::sync::atomic::Ordering::Acquire)
                    != load_gen
                || self.client().is_none()
        };
        let include_yt = mode.uses_youtube();
        let active_manifest = self.active_uncensor_manifest();
        let restored_likes_disk = self.cache.load_restored_liked_tracks();
        let restored_albums_disk = self.cache.load_restored_liked_albums();

        // 1. Likes (incremental by revision; YM likes stored purely in `liked_tracks`, YT likes isolated in `yt_liked_tracks`!)
        if let Ok(lib) = cli.get_liked_track_ids().await {
            if is_stale() {
                return;
            }
            let yt_likes: Vec<Track> = if include_yt {
                self.load_yt_liked_tracks_with_migration()
            } else {
                Vec::new()
            };
            let mut ids: HashSet<String> = lib
                .tracks
                .iter()
                .filter(|t| !t.id.starts_with(noctune_api::YT_ID_PREFIX))
                .map(|t| t.id.clone())
                .collect();
            for yt in &yt_likes {
                ids.insert(yt.id.clone());
            }
            for rt in &restored_likes_disk {
                ids.insert(rt.id.clone());
            }

            let old_rev = *self.liked_revision.read();
            let id_list: Vec<String> = lib
                .tracks
                .iter()
                .filter(|t| !t.id.starts_with(noctune_api::YT_ID_PREFIX))
                .map(|t| t.id.clone())
                .collect();
            let lib_ym_ids: HashSet<String> = id_list.iter().cloned().collect();
            let (ym_cached_empty, ym_ids_mismatch) = {
                let st_r = self.state.read();
                let empty = st_r.liked_tracks.iter().all(Track::is_youtube);
                let mut cached_ym_ids = HashSet::new();
                for t in &st_r.liked_tracks {
                    if !t.is_youtube() && !crate::uncensor::is_synthetic_track_id(&t.id) {
                        cached_ym_ids.insert(t.id.clone());
                    }
                }
                let has_stale_ym = cached_ym_ids.iter().any(|id| !lib_ym_ids.contains(id));
                let has_missing_ym = lib_ym_ids.iter().any(|id| {
                    !cached_ym_ids.contains(id)
                        && (!include_yt || !st_r.unavailable_track_ids.contains(id))
                        && (!include_yt
                            || !st_r
                                .liked_tracks
                                .iter()
                                .any(|t| t.is_youtube()))
                });
                let mismatch = if include_yt {
                    let yt_present = st_r.liked_tracks.iter().any(Track::is_youtube);
                    has_stale_ym || (has_missing_ym && !yt_present)
                } else {
                    cached_ym_ids != lib_ym_ids
                };
                (empty, mismatch)
            };
            if lib.revision != old_rev || ym_cached_empty || ym_ids_mismatch {
                if let Ok(ym_tracks) = cli.get_tracks(&id_list).await {
                    if is_stale() {
                        return;
                    }
                    let mut pure_ym: Vec<Track> = ym_tracks
                        .into_iter()
                        .filter(|t| !t.is_youtube())
                        .collect();
                    {
                        let _db_guard = likes_db_lock().lock();
                        let _ = self.cache.save_liked_tracks(lib.revision, &pure_ym);
                        *self.liked_revision.write() = lib.revision;
                    }
                    if let Some(ref m) = active_manifest {
                        for tr in &mut pure_ym {
                            m.apply_track_override(tr);
                        }
                    }
                    let mut seen_r = HashSet::new();
                    let mut ym_with_restored: Vec<Track> = Vec::new();
                    for mut rt in restored_likes_disk.clone() {
                        if seen_r.insert(rt.id.clone()) {
                            if let Some(ref m) = active_manifest {
                                m.apply_track_override(&mut rt);
                            }
                            ym_with_restored.push(rt);
                        }
                    }
                    for t in pure_ym {
                        if seen_r.insert(t.id.clone()) {
                            ym_with_restored.push(t);
                        }
                    }
                    let canonical_links = if include_yt {
                        let vids: HashSet<String> = yt_likes
                            .iter()
                            .filter_map(|t| t.youtube_video_id().map(str::to_string))
                            .collect();
                        resolve_canonical_links_map(&self.cache, vids)
                    } else {
                        HashMap::new()
                    };
                    let mut st = self.state.write();
                    let (combined, merged_ids) = if include_yt {
                        let mut unusable_ym_ids = st.unavailable_track_ids.clone();
                        for t in &ym_with_restored {
                            let covered = active_manifest
                                .as_ref()
                                .is_some_and(|m| m.has_audio_replacement(&t.id));
                            if !covered && Self::is_track_blocked_in_state(&st, t) {
                                unusable_ym_ids.insert(t.id.clone());
                            }
                        }
                        dedupe_hybrid_liked_tracks(
                            &canonical_links,
                            ym_with_restored,
                            yt_likes,
                            &unusable_ym_ids,
                        )
                    } else {
                        let merged = ym_with_restored
                            .iter()
                            .map(|t| t.id.clone())
                            .collect::<HashSet<_>>();
                        (ym_with_restored, ids.union(&merged).cloned().collect())
                    };
                    st.liked_ids = ids.union(&merged_ids).cloned().collect();
                    st.liked_tracks = combined;
                }
            } else {
                let canonical_links = if include_yt {
                    let mut vids: HashSet<String> = yt_likes
                        .iter()
                        .filter_map(|t| t.youtube_video_id().map(str::to_string))
                        .collect();
                    {
                        let st_r = self.state.read();
                        for t in st_r.liked_tracks.iter().filter(|t| t.is_youtube()) {
                            if let Some(vid) = t.youtube_video_id() {
                                vids.insert(vid.to_string());
                            }
                        }
                    }
                    resolve_canonical_links_map(&self.cache, vids)
                } else {
                    HashMap::new()
                };
                let mut st = self.state.write();
                st.liked_tracks.retain(|t| {
                    t.is_youtube()
                        || crate::uncensor::is_synthetic_track_id(&t.id)
                        || ids.contains(&t.id)
                });
                st.liked_ids = ids;
                if let Some(ref m) = active_manifest {
                    for tr in &mut st.liked_tracks {
                        if !tr.is_youtube() {
                            m.apply_track_override(tr);
                        }
                    }
                }
                if !include_yt {
                    st.liked_tracks.retain(|t| !t.is_youtube());
                    for mut rt in restored_likes_disk.clone() {
                        if !st.liked_tracks.iter().any(|t| t.id == rt.id) {
                            if let Some(ref m) = active_manifest {
                                m.apply_track_override(&mut rt);
                            }
                            st.liked_tracks.insert(0, rt);
                        }
                    }
                } else {
                    let mut seen_ym = HashSet::new();
                    let mut existing_ym: Vec<Track> = Vec::new();
                    for mut t in restored_likes_disk
                        .clone()
                        .into_iter()
                        .chain(st.liked_tracks.iter().filter(|t| !t.is_youtube()).cloned())
                    {
                        if !t.is_youtube() && seen_ym.insert(t.id.clone()) {
                            if let Some(ref m) = active_manifest {
                                m.apply_track_override(&mut t);
                            }
                            existing_ym.push(t);
                        }
                    }
                    let existing_yt: Vec<Track> = st
                        .liked_tracks
                        .iter()
                        .filter(|t| t.is_youtube())
                        .cloned()
                        .chain(yt_likes)
                        .collect();
                    let mut unusable_ym_ids = st.unavailable_track_ids.clone();
                    for t in &existing_ym {
                        let covered = active_manifest
                            .as_ref()
                            .is_some_and(|m| m.has_audio_replacement(&t.id));
                        if !covered && Self::is_track_blocked_in_state(&st, t) {
                            unusable_ym_ids.insert(t.id.clone());
                        }
                    }
                    let (combined, merged_ids) = dedupe_hybrid_liked_tracks(
                        &canonical_links,
                        existing_ym,
                        existing_yt,
                        &unusable_ym_ids,
                    );
                    st.liked_ids.extend(merged_ids);
                    st.liked_tracks = combined;
                }
            }
        }

        if is_stale() {
            return;
        }

        // 2. Dislikes
        if let Ok(dis) = cli.get_disliked_track_ids().await {
            if is_stale() {
                return;
            }
            self.state.write().disliked_ids = dis.tracks.into_iter().map(|t| t.id).collect();
        }

        // 3. Playlists (own + liked editorial/yearly/other playlists; append local hybrid/YT saved playlists ONLY when mode uses YouTube)
        {
            let cli_uid = cli.uid();
            let (own_res, liked_pls_res) =
                tokio::join!(cli.get_playlists(), cli.get_liked_playlists());
            if is_stale() {
                return;
            }
            let own_ok = own_res.is_ok();
            let liked_ok = liked_pls_res.is_ok();
            if own_ok || liked_ok {
                let (fallback_own, fallback_liked) = if !own_ok || !liked_ok {
                    let cached_state: Vec<Playlist> = self
                        .state
                        .read()
                        .playlists
                        .iter()
                        .filter(|p| !p.is_hybrid_or_youtube())
                        .cloned()
                        .collect();
                    let mut own_fb = Vec::new();
                    let mut liked_fb = Vec::new();
                    for pl in cached_state {
                        if pl.owner_uid() == cli_uid {
                            own_fb.push(pl);
                        } else {
                            liked_fb.push(pl);
                        }
                    }
                    let need_cache_own = !own_ok && own_fb.is_empty();
                    let need_cache_liked = !liked_ok && liked_fb.is_empty();
                    if need_cache_own || need_cache_liked {
                        for pl in self
                            .cache
                            .load_playlists()
                            .into_iter()
                            .filter(|p| !p.is_hybrid_or_youtube())
                        {
                            if pl.owner_uid() == cli_uid {
                                if need_cache_own {
                                    own_fb.push(pl);
                                }
                            } else if need_cache_liked {
                                liked_fb.push(pl);
                            }
                        }
                    }
                    (own_fb, liked_fb)
                } else {
                    (Vec::new(), Vec::new())
                };

                let mut merged = Vec::new();
                let mut seen = HashSet::new();
                let own_list = match own_res {
                    Ok(own) => own,
                    Err(_) => fallback_own,
                };
                for pl in own_list {
                    if !pl.is_hybrid_or_youtube() && seen.insert((pl.owner_uid(), pl.kind)) {
                        merged.push(pl);
                    }
                }
                let liked_list = match liked_pls_res {
                    Ok(liked_pls) => liked_pls,
                    Err(_) => fallback_liked,
                };
                for pl in liked_list {
                    if !pl.is_hybrid_or_youtube() && seen.insert((pl.owner_uid(), pl.kind)) {
                        merged.push(pl);
                    }
                }
                let _ = self.cache.save_playlists(&merged);
                if include_yt {
                    for rec in self.cache.load_hybrid_playlists() {
                        let pl = rec.to_playlist();
                        if seen.insert((pl.owner_uid(), pl.kind)) {
                            merged.push(pl);
                        }
                    }
                    let saved_yt = self.cache.load_yt_saved_playlists();
                    if !saved_yt.is_empty() {
                        let mut disc = self.yt_discovered_playlists.write();
                        for pl in saved_yt {
                            disc.entry(pl.kind).or_insert_with(|| pl.clone());
                            if seen.insert((pl.owner_uid(), pl.kind)) {
                                merged.push(pl);
                            }
                        }
                    }
                }
                self.state.write().playlists = merged;
            }
        }

        // 4. Liked albums & artists (merge isolated YT entries ONLY when mode uses YouTube)
        if let Ok(albums) = cli.get_liked_albums().await {
            if is_stale() {
                return;
            }
            let mut seen_a = HashSet::new();
            let mut ym_albums = Vec::new();
            for mut a in restored_albums_disk.into_iter().chain(albums) {
                if seen_a.insert(a.id.clone()) {
                    if let Some(ref m) = active_manifest {
                        m.apply_album_override(&mut a);
                    }
                    ym_albums.push(a);
                }
            }
            let merged_albums = if include_yt {
                dedupe_hybrid_liked_albums(ym_albums, self.cache.load_yt_liked_albums())
            } else {
                ym_albums
            };
            self.state.write().liked_albums = merged_albums;
        }
        if let Ok(artists) = cli.get_liked_artists().await {
            if is_stale() {
                return;
            }
            let merged_artists = if include_yt {
                dedupe_hybrid_liked_artists(artists, self.cache.load_yt_liked_artists())
            } else {
                artists
            };
            self.state.write().liked_artists = merged_artists;
        }

        if is_stale() {
            return;
        }
        self.sync_mobile_browse_tree();
        self.emit(CoreNotification::LibraryUpdated);
    }

    async fn sync_yt_only_library(self: &Arc<Self>, mode_gen: u64, load_gen: u64) {
        // 1. Seed from isolated YT SQLite tables + local hybrid playlists (NEVER touch Yandex `liked_tracks`!).
        let mut likes = self.load_yt_liked_tracks_with_migration();
        let mut playlists: Vec<Playlist> = self
            .cache
            .load_hybrid_playlists()
            .into_iter()
            .map(|rec| rec.to_playlist())
            .collect();
        let mut seen_kinds: HashSet<u64> = playlists.iter().map(|p| p.kind).collect();
        let saved_yt_pls = self.cache.load_yt_saved_playlists();
        if !saved_yt_pls.is_empty() {
            let mut disc = self.yt_discovered_playlists.write();
            for pl in saved_yt_pls {
                disc.entry(pl.kind).or_insert_with(|| pl.clone());
                if seen_kinds.insert(pl.kind) {
                    playlists.push(pl);
                }
            }
        }
        let mut albums = self.cache.load_yt_liked_albums();
        let mut artists = self.cache.load_yt_liked_artists();

        let mut lm_updated = false;
        let mut albs_updated = false;
        let mut arts_updated = false;

        // 2. When authenticated in YouTube Music, sync real YT Liked Songs (`LM`),
        //    personal library playlists, albums, and artists in parallel!
        //    Treat remote responses as authoritative when a call succeeds so items
        //    unliked outside Noctune are not resurrected from stale SQLite rows.
        if self.is_yt_authenticated() {
            let (lm_res, pls_res, albs_res, arts_res) = tokio::join!(
                self.yt.client().get_liked_songs(),
                self.yt.client().get_library_playlists(),
                self.yt.client().get_library_albums(),
                self.yt.client().get_library_artists(),
            );
            if self
                .provider_mode_gen
                .load(std::sync::atomic::Ordering::Acquire)
                != mode_gen
                || self
                    .load_generation
                    .load(std::sync::atomic::Ordering::Acquire)
                    != load_gen
            {
                return;
            }
            if let Ok(yt_likes) = lm_res {
                let mut seen: HashSet<String> = HashSet::new();
                let mut remote = Vec::with_capacity(yt_likes.len());
                for tr in yt_likes.iter().map(crate::ytmusic::yt_track_to_model) {
                    if seen.insert(tr.id.clone()) {
                        remote.push(tr);
                    }
                }
                likes = remote;
                lm_updated = true;
            }
            if let Ok(yt_pls) = pls_res {
                let mut discovered = self.yt_discovered_playlists.write();
                for yt_pl in yt_pls {
                    if yt_pl.playlist_id.is_empty()
                        || yt_pl.playlist_id == "LM"
                        || yt_pl.playlist_id == "SE"
                    {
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
                let mut remote = Vec::with_capacity(yt_albs.len());
                for a in yt_albs.iter().map(crate::ytmusic::yt_album_to_model) {
                    if seen.insert(a.id.clone()) {
                        remote.push(a);
                    }
                }
                albums = remote;
                albs_updated = true;
            }
            if let Ok(yt_arts) = arts_res {
                let mut seen: HashSet<String> = HashSet::new();
                let mut remote = Vec::with_capacity(yt_arts.len());
                for a in yt_arts.iter().map(crate::ytmusic::yt_artist_to_model) {
                    if seen.insert(a.id.clone()) {
                        remote.push(a);
                    }
                }
                artists = remote;
                arts_updated = true;
            }
        }

        if self
            .provider_mode_gen
            .load(std::sync::atomic::Ordering::Acquire)
            != mode_gen
            || self
                .load_generation
                .load(std::sync::atomic::Ordering::Acquire)
                != load_gen
        {
            return;
        }
        if lm_updated {
            let _db_guard = likes_db_lock().lock();
            let _ = self.cache.save_yt_liked_tracks(&likes);
        }
        if albs_updated {
            let _ = self.cache.save_yt_liked_albums(&albums);
        }
        if arts_updated {
            let _ = self.cache.save_yt_liked_artists(&artists);
        }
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
        if self.is_headless_speaker {
            return;
        }
        let mode_gen = self
            .provider_mode_gen
            .load(std::sync::atomic::Ordering::Acquire);
        let load_gen = self
            .load_generation
            .load(std::sync::atomic::Ordering::Acquire);
        if self.is_youtube_only() {
            match self.yt.client().get_home_shelves().await {
                Ok(shelves) => {
                    if self
                        .provider_mode_gen
                        .load(std::sync::atomic::Ordering::Acquire)
                        != mode_gen
                        || self
                            .load_generation
                            .load(std::sync::atomic::Ordering::Acquire)
                            != load_gen
                    {
                        return;
                    }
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
                    if self
                        .provider_mode_gen
                        .load(std::sync::atomic::Ordering::Acquire)
                        != mode_gen
                        || self
                            .load_generation
                            .load(std::sync::atomic::Ordering::Acquire)
                            != load_gen
                    {
                        return;
                    }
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
        if self
            .provider_mode_gen
            .load(std::sync::atomic::Ordering::Acquire)
            != mode_gen
            || self
                .load_generation
                .load(std::sync::atomic::Ordering::Acquire)
                != load_gen
            || self.client().is_none()
        {
            return;
        }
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

    fn yt_filter_for_search_kind(kind: &str) -> YtSearchFilter {
        match kind {
            "album" => YtSearchFilter::Albums,
            "artist" => YtSearchFilter::Artists,
            "playlist" => YtSearchFilter::Playlists,
            "track" => YtSearchFilter::Songs,
            _ => YtSearchFilter::All,
        }
    }

    fn register_discovered_yt_playlists(&self, playlists: &[Playlist]) {
        if playlists.is_empty() {
            return;
        }
        let mut map = self.yt_discovered_playlists.write();
        for pl in playlists {
            if pl.owner_uid() == 0 {
                map.insert(pl.kind, pl.clone());
            }
        }
    }

    fn store_yt_search_continuation(&self, query: &str, kind: &str, token: Option<String>) {
        let key = (query.trim().to_lowercase(), kind.to_string());
        let mut map = self.yt_search_continuations.write();
        if let Some(tok) = token.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            if map.len() >= 64 && !map.contains_key(&key) {
                map.clear();
            }
            map.insert(key, tok);
        } else {
            map.remove(&key);
        }
    }

    fn take_yt_search_continuation(&self, query: &str, kind: &str) -> Option<String> {
        let key = (query.trim().to_lowercase(), kind.to_string());
        self.yt_search_continuations.write().remove(&key)
    }

    fn merge_unified_search_into_state(
        &self,
        query: &str,
        kind: &str,
        fresh: UnifiedSearchResponse,
        append: bool,
    ) -> UnifiedSearchResponse {
        let mut st = self.state.write();
        let next = if kind != "all"
            && let Some(mut existing) = st.unified_search.take()
            && existing.query.eq_ignore_ascii_case(query)
        {
            match kind {
                "track" => {
                    if append {
                        let mut seen: HashSet<String> = existing
                            .tracks
                            .iter()
                            .map(|g| g.canonical_key.clone())
                            .collect();
                        for g in fresh.tracks {
                            if seen.insert(g.canonical_key.clone()) {
                                existing.tracks.push(g);
                            }
                        }
                    } else {
                        existing.tracks = fresh.tracks;
                    }
                }
                "album" => {
                    if append {
                        let mut seen: HashSet<String> =
                            existing.albums.iter().map(|a| a.id.clone()).collect();
                        for a in fresh.albums {
                            if a.id.is_empty() || seen.insert(a.id.clone()) {
                                existing.albums.push(a);
                            }
                        }
                    } else {
                        existing.albums = fresh.albums;
                    }
                }
                "artist" => {
                    if append {
                        let mut seen: HashSet<String> =
                            existing.artists.iter().map(|a| a.id.clone()).collect();
                        for a in fresh.artists {
                            if a.id.is_empty() || seen.insert(a.id.clone()) {
                                existing.artists.push(a);
                            }
                        }
                    } else {
                        existing.artists = fresh.artists;
                    }
                }
                "playlist" => {
                    if append {
                        let mut seen: HashSet<(u64, u64)> = existing
                            .playlists
                            .iter()
                            .map(|p| (p.owner_uid(), p.kind))
                            .collect();
                        for p in fresh.playlists {
                            if seen.insert((p.owner_uid(), p.kind)) {
                                existing.playlists.push(p);
                            }
                        }
                    } else {
                        existing.playlists = fresh.playlists;
                    }
                }
                _ => existing = fresh,
            }
            existing
        } else if append
            && let Some(mut existing) = st.unified_search.take()
            && existing.query.eq_ignore_ascii_case(query)
        {
            let mut seen_t: HashSet<String> = existing
                .tracks
                .iter()
                .map(|g| g.canonical_key.clone())
                .collect();
            for g in fresh.tracks {
                if seen_t.insert(g.canonical_key.clone()) {
                    existing.tracks.push(g);
                }
            }
            let mut seen_a: HashSet<String> =
                existing.albums.iter().map(|a| a.id.clone()).collect();
            for a in fresh.albums {
                if a.id.is_empty() || seen_a.insert(a.id.clone()) {
                    existing.albums.push(a);
                }
            }
            let mut seen_ar: HashSet<String> =
                existing.artists.iter().map(|a| a.id.clone()).collect();
            for a in fresh.artists {
                if a.id.is_empty() || seen_ar.insert(a.id.clone()) {
                    existing.artists.push(a);
                }
            }
            let mut seen_p: HashSet<(u64, u64)> = existing
                .playlists
                .iter()
                .map(|p| (p.owner_uid(), p.kind))
                .collect();
            for p in fresh.playlists {
                if seen_p.insert((p.owner_uid(), p.kind)) {
                    existing.playlists.push(p);
                }
            }
            existing
        } else {
            fresh
        };
        st.unified_search = Some(next.clone());
        next
    }

    pub async fn search_unified(&self, query: &str) {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return;
        }
        let yt_enabled = self.is_youtube_enabled();
        let cli_opt = self.client();
        if cli_opt.is_none() && !yt_enabled {
            self.emit(CoreNotification::SearchFailed {
                query: trimmed.to_string(),
                request_id: None,
                error: "Нет активной сессии".into(),
            });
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
            self.emit(CoreNotification::SearchFailed {
                query: trimmed.to_string(),
                request_id: None,
                error: err_msg,
            });
            return;
        }

        if let Some(ref yt) = yt_ok {
            self.store_yt_search_continuation(trimmed, "all", yt.continuation.clone());
        }
        let mut unified = build_unified_search_response(trimmed, ym_ok.as_ref(), yt_ok.as_ref());
        self.merge_manifest_into_unified_search(trimmed, "all", &mut unified);
        self.register_discovered_yt_playlists(&unified.playlists);
        self.state.write().unified_search = Some(unified.clone());
        self.emit(CoreNotification::UnifiedSearchLoaded(unified));
    }

    fn merge_manifest_into_search_response(
        &self,
        query: &str,
        kind: &str,
        resp: &mut SearchResponse,
    ) {
        let Some(manifest) = self.active_uncensor_manifest() else {
            return;
        };
        if let Some(ref mut bucket) = resp.tracks {
            for t in &mut bucket.results {
                if !t.is_youtube() {
                    manifest.apply_track_override(t);
                }
            }
        }
        if let Some(ref mut bucket) = resp.albums {
            for a in &mut bucket.results {
                if !a.is_youtube() {
                    manifest.apply_album_override(a);
                }
            }
        }
        let max_tracks = match kind {
            "all" => 8,
            "track" => 15,
            _ => 0,
        };
        let max_albums = match kind {
            "all" => 6,
            "album" => 12,
            _ => 0,
        };
        let (extra_tracks, extra_albums) = manifest.search_restored(query, max_tracks, max_albums);
        if !extra_tracks.is_empty() {
            let bucket = resp.tracks.get_or_insert_with(|| noctune_api::SearchBucket {
                total: 0,
                per_page: 20,
                results: Vec::new(),
            });
            let mut seen: HashSet<String> = bucket.results.iter().map(|t| t.id.clone()).collect();
            for tr in extra_tracks {
                if seen.insert(tr.id.clone()) {
                    bucket.results.push(tr);
                    bucket.total = bucket.total.saturating_add(1);
                }
            }
        }
        if !extra_albums.is_empty() {
            let bucket = resp.albums.get_or_insert_with(|| noctune_api::SearchBucket {
                total: 0,
                per_page: 20,
                results: Vec::new(),
            });
            let mut seen: HashSet<String> = bucket.results.iter().map(|a| a.id.clone()).collect();
            for alb in extra_albums {
                if seen.insert(alb.id.clone()) {
                    bucket.results.push(alb);
                    bucket.total = bucket.total.saturating_add(1);
                }
            }
        }
    }

    fn merge_manifest_into_unified_search(
        &self,
        query: &str,
        kind: &str,
        unified: &mut UnifiedSearchResponse,
    ) {
        let Some(manifest) = self.active_uncensor_manifest() else {
            return;
        };
        for g in &mut unified.tracks {
            if let Some(ref mut ym) = g.ym_track {
                manifest.apply_track_override(ym);
            }
        }
        for a in &mut unified.albums {
            if !a.is_youtube() {
                manifest.apply_album_override(a);
            }
        }
        let max_tracks = match kind {
            "all" => 8,
            "track" => 15,
            _ => 0,
        };
        let max_albums = match kind {
            "all" => 6,
            "album" => 12,
            _ => 0,
        };
        let (extra_tracks, extra_albums) = manifest.search_restored(query, max_tracks, max_albums);
        if !extra_tracks.is_empty() {
            let mut seen_ym: HashSet<String> = unified
                .tracks
                .iter()
                .filter_map(|g| g.ym_track.as_ref().map(|t| t.id.clone()))
                .collect();
            for tr in extra_tracks {
                if seen_ym.insert(tr.id.clone()) {
                    let key = format!("fc:{}", tr.id);
                    unified.tracks.push(crate::types::UnifiedTrackGroup {
                        canonical_key: key,
                        ym_track: Some(tr),
                        yt_track: None,
                        default_source: TrackSource::Yandex,
                        selected_source: TrackSource::Yandex,
                        badge: "YM",
                    });
                }
            }
        }
        if !extra_albums.is_empty() {
            let mut seen_a: HashSet<String> =
                unified.albums.iter().map(|a| a.id.clone()).collect();
            for alb in extra_albums {
                if seen_a.insert(alb.id.clone()) {
                    unified.albums.push(alb);
                }
            }
        }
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
        self.search_page_with_request_id(query, kind, page, None)
            .await;
    }

    pub async fn search_page_with_request_id(
        self: &Arc<Self>,
        query: String,
        kind: String,
        page: u32,
        request_id: Option<u64>,
    ) {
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
        let yt_filter = Self::yt_filter_for_search_kind(&kind);

        if page == 0 && yt_enabled && unified_enabled && cli_opt.is_some() {
            let ym_fut = async {
                match cli_opt {
                    Some(ref cli) => Some(cli.search(trimmed, &kind, 0).await),
                    None => None,
                }
            };
            let yt_fut = self.yt.client().search(trimmed, yt_filter);
            let (ym_res, yt_res) = tokio::join!(ym_fut, yt_fut);
            let ym_ok = ym_res.as_ref().and_then(|r| r.as_ref().ok()).cloned();
            let yt_ok = yt_res.ok();

            if ym_ok.is_none() && yt_ok.is_none() {
                let err_msg = ym_res
                    .and_then(|r| r.err())
                    .map(|e| e.to_string())
                    .unwrap_or_else(|| "Ошибка поиска".to_string());
                self.emit(CoreNotification::SearchFailed {
                    query: trimmed.to_string(),
                    request_id,
                    error: err_msg.clone(),
                });
                if request_id.is_none() {
                    self.emit(CoreNotification::Toast(format!("Ошибка поиска: {err_msg}")));
                }
                return;
            }

            if let Some(ref yt) = yt_ok {
                self.store_yt_search_continuation(trimmed, &kind, yt.continuation.clone());
            }
            let mut raw_unified =
                build_unified_search_response(trimmed, ym_ok.as_ref(), yt_ok.as_ref());
            self.merge_manifest_into_unified_search(trimmed, &kind, &mut raw_unified);
            self.register_discovered_yt_playlists(&raw_unified.playlists);
            let merged_unified =
                self.merge_unified_search_into_state(trimmed, &kind, raw_unified, false);
            self.emit(CoreNotification::UnifiedSearchLoaded(merged_unified));

            if let Some(mut ym) = ym_ok {
                self.merge_manifest_into_search_response(trimmed, &kind, &mut ym);
                self.emit(CoreNotification::SearchLoaded(ym));
            } else if let Some(ref yt) = yt_ok {
                let mut resp = yt_search_to_ym_response(trimmed, yt);
                self.merge_manifest_into_search_response(trimmed, &kind, &mut resp);
                self.emit(CoreNotification::SearchLoaded(resp));
            }
            return;
        }

        if page > 0 && yt_enabled && unified_enabled && let Some(ref cli) = cli_opt {
            let yt_token = self.take_yt_search_continuation(trimmed, &kind);
            let ym_fut = cli.search(trimmed, &kind, page);
            let yt_fut = async {
                match yt_token {
                    Some(ref tok) => Some(self.yt.client().search_continuation(tok, yt_filter).await),
                    None => None,
                }
            };
            let (ym_res, yt_res) = tokio::join!(ym_fut, yt_fut);
            let ym_ok = ym_res.as_ref().ok().cloned();
            let yt_ok = yt_res.as_ref().and_then(|r| r.as_ref().ok()).cloned();

            if ym_ok.is_none() && yt_ok.is_none() {
                let err_msg = ym_res
                    .err()
                    .map(|e| e.to_string())
                    .or_else(|| yt_res.and_then(|r| r.err()).map(|e| e.to_string()))
                    .unwrap_or_else(|| "Ошибка поиска".to_string());
                self.emit(CoreNotification::SearchPageFailed(err_msg.clone()));
                if request_id.is_none() {
                    self.emit(CoreNotification::Toast(format!("Ошибка поиска: {err_msg}")));
                }
                return;
            }

            if let Some(ref yt) = yt_ok {
                self.store_yt_search_continuation(trimmed, &kind, yt.continuation.clone());
            }
            let raw_unified =
                build_unified_search_response(trimmed, ym_ok.as_ref(), yt_ok.as_ref());
            self.register_discovered_yt_playlists(&raw_unified.playlists);
            let merged_unified =
                self.merge_unified_search_into_state(trimmed, &kind, raw_unified, true);
            self.emit(CoreNotification::UnifiedSearchLoaded(merged_unified));

            let response = if let Some(ym) = ym_ok {
                ym
            } else if let Some(ref yt) = yt_ok {
                yt_search_to_ym_response(trimmed, yt)
            } else {
                SearchResponse {
                    text: trimmed.to_string(),
                    ..Default::default()
                }
            };
            self.emit(CoreNotification::SearchPageLoaded {
                query: trimmed.to_string(),
                kind,
                page,
                response,
            });
            return;
        }

        let Some(cli) = cli_opt else {
            if yt_enabled {
                if page == 0 {
                    match self.yt.client().search(trimmed, yt_filter).await {
                        Ok(yt) => {
                            self.store_yt_search_continuation(
                                trimmed,
                                &kind,
                                yt.continuation.clone(),
                            );
                            let raw_unified =
                                build_unified_search_response(trimmed, None, Some(&yt));
                            self.register_discovered_yt_playlists(&raw_unified.playlists);
                            let merged_unified = self.merge_unified_search_into_state(
                                trimmed,
                                &kind,
                                raw_unified,
                                false,
                            );
                            self.emit(CoreNotification::UnifiedSearchLoaded(merged_unified));
                            self.emit(CoreNotification::SearchLoaded(yt_search_to_ym_response(
                                trimmed, &yt,
                            )));
                        }
                        Err(e) => {
                            self.emit(CoreNotification::SearchFailed {
                                query: trimmed.to_string(),
                                request_id,
                                error: e.to_string(),
                            });
                            if request_id.is_none() {
                                self.emit(CoreNotification::Toast(format!("Ошибка поиска: {e}")));
                            }
                        }
                    }
                    return;
                }
                if let Some(token) = self.take_yt_search_continuation(trimmed, &kind) {
                    match self
                        .yt
                        .client()
                        .search_continuation(&token, yt_filter)
                        .await
                    {
                        Ok(yt) => {
                            self.store_yt_search_continuation(
                                trimmed,
                                &kind,
                                yt.continuation.clone(),
                            );
                            let raw_unified =
                                build_unified_search_response(trimmed, None, Some(&yt));
                            self.register_discovered_yt_playlists(&raw_unified.playlists);
                            let merged_unified = self.merge_unified_search_into_state(
                                trimmed,
                                &kind,
                                raw_unified,
                                true,
                            );
                            self.emit(CoreNotification::UnifiedSearchLoaded(merged_unified));
                            self.emit(CoreNotification::SearchPageLoaded {
                                query: trimmed.to_string(),
                                kind,
                                page,
                                response: yt_search_to_ym_response(trimmed, &yt),
                            });
                        }
                        Err(e) => {
                            self.emit(CoreNotification::SearchPageFailed(e.to_string()));
                            self.emit(CoreNotification::Toast(format!("Ошибка поиска: {e}")));
                        }
                    }
                } else {
                    self.emit(CoreNotification::SearchPageLoaded {
                        query: trimmed.to_string(),
                        kind,
                        page,
                        response: SearchResponse {
                            text: trimmed.to_string(),
                            ..Default::default()
                        },
                    });
                }
                return;
            }
            if page == 0 {
                self.emit(CoreNotification::SearchFailed {
                    query: trimmed.to_string(),
                    request_id,
                    error: "Нет активной сессии".into(),
                });
            } else {
                self.emit(CoreNotification::SearchPageFailed("Нет активной сессии".into()));
            }
            return;
        };

        if page == 0 && !unified_enabled {
            self.state.write().unified_search = None;
        }

        match cli.search(trimmed, &kind, page).await {
            Ok(mut res) => {
                if page == 0 {
                    self.merge_manifest_into_search_response(trimmed, &kind, &mut res);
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
                    self.emit(CoreNotification::SearchFailed {
                        query: trimmed.to_string(),
                        request_id,
                        error: e.to_string(),
                    });
                } else {
                    self.emit(CoreNotification::SearchPageFailed(e.to_string()));
                }
                if request_id.is_none() {
                    self.emit(CoreNotification::Toast(format!("Ошибка поиска: {e}")));
                }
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

    async fn enrich_artist_brief_with_manifest(
        &self,
        info: &mut ArtistBriefInfo,
        cli: &NoctuneApiClient,
    ) {
        let Some(manifest) = self.active_uncensor_manifest() else {
            return;
        };
        let mut existing_albums: HashSet<String> =
            info.albums.iter().map(|a| a.id.clone()).collect();
        for a in &info.last_releases {
            existing_albums.insert(a.id.clone());
        }
        let existing_tracks: HashSet<String> =
            info.popular_tracks.iter().map(|t| t.id.clone()).collect();
        let (missing_album_ids, missing_track_ids) = manifest.collect_artist_missing_ym_ids(
            &info.artist.id,
            &existing_albums,
            &existing_tracks,
        );
        let (alb_res, tr_res) = tokio::join!(
            async {
                if missing_album_ids.is_empty() {
                    None
                } else {
                    cli.get_albums_by_ids(&missing_album_ids).await.ok()
                }
            },
            async {
                if missing_track_ids.is_empty() {
                    None
                } else {
                    cli.get_tracks(&missing_track_ids).await.ok()
                }
            }
        );
        let fetched_albums: HashMap<String, Album> = alb_res
            .unwrap_or_default()
            .into_iter()
            .map(|a| (a.id.clone(), a))
            .collect();
        let fetched_tracks: HashMap<String, Track> = tr_res
            .unwrap_or_default()
            .into_iter()
            .map(|t| (t.id.clone(), t))
            .collect();
        manifest.apply_artist_restoration(info, &fetched_albums, &fetched_tracks);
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
                    let target_key = noctune_cache::canonical_artist_key(&clean_yt_name);
                    if !target_key.is_empty()
                        && let Some(ym_art) = sr.artists.and_then(|b| {
                            b.results
                                .into_iter()
                                .find(|a| noctune_cache::canonical_artist_key(&a.name) == target_key)
                        })
                    {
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
                            self.enrich_artist_brief_with_manifest(&mut ym_brief, &cli).await;
                            let unavailable_ids = self.state.read().unavailable_track_ids.clone();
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
                                    is_ym_track_playable(ym, &unavailable_ids)
                                        && is_canonical_track_match(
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
        self.enrich_artist_brief_with_manifest(&mut info, &cli).await;

        if yt_enabled && !info.artist.name.trim().is_empty() {
            let target_key = noctune_cache::canonical_artist_key(&info.artist.name);
            if !target_key.is_empty()
                && let Ok(Ok(sr)) = tokio::time::timeout(
                    Duration::from_secs(4),
                    self.yt.client().search(&info.artist.name, YtSearchFilter::Artists),
                )
                .await
                && let Some(yt_art) = sr
                    .artists
                    .into_iter()
                    .find(|a| noctune_cache::canonical_artist_key(&a.name) == target_key)
                && let Ok(Ok(yt_detail)) = tokio::time::timeout(
                    Duration::from_secs(4),
                    self.yt.client().get_artist(&yt_art.browse_id),
                )
                .await
            {
                let unavailable_ids = self.state.read().unavailable_track_ids.clone();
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
                        is_ym_track_playable(ym, &unavailable_ids)
                            && is_canonical_track_match(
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
        if artist_id.starts_with(noctune_api::YT_ID_PREFIX) {
            self.emit(CoreNotification::ArtistAlbumsPageLoaded {
                artist_id,
                sort_by,
                page,
                pager: noctune_api::Pager {
                    page,
                    per_page: ARTIST_ALBUMS_PAGE_SIZE,
                    total: 0,
                },
                albums: Vec::new(),
            });
            return;
        }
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
            Ok(mut resp) => {
                if page == 0 && self.active_uncensor_manifest().is_some() {
                    let mut tmp = ArtistBriefInfo {
                        artist: Artist {
                            id: artist_id.clone(),
                            ..Default::default()
                        },
                        albums: std::mem::take(&mut resp.albums),
                        albums_pager: Some(resp.pager.clone()),
                        ..Default::default()
                    };
                    self.enrich_artist_brief_with_manifest(&mut tmp, &cli).await;
                    resp.albums = tmp.albums;
                    if let Some(p) = tmp.albums_pager {
                        resp.pager = p;
                    }
                }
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

    async fn fetch_resolved_ym_album(&self, album_id: &str) -> Result<noctune_api::AlbumWithTracks> {
        let manifest = self.active_uncensor_manifest();
        let cli_opt = self.client();
        if crate::uncensor::is_synthetic_album_id(album_id) {
            let Some(m) = manifest else {
                anyhow::bail!(
                    "Восстановленный альбом недоступен — подключите базу FkCensorData в модуле Uncensor"
                );
            };
            let missing = m.collect_missing_ym_track_ids_for_album(album_id, &HashSet::new());
            let fetched_tracks: HashMap<String, Track> = if !missing.is_empty()
                && let Some(ref cli) = cli_opt
            {
                cli.get_tracks(&missing)
                    .await
                    .unwrap_or_default()
                    .into_iter()
                    .map(|t| (t.id.clone(), t))
                    .collect()
            } else {
                HashMap::new()
            };
            return m.build_album_with_tracks(album_id, &fetched_tracks).ok_or_else(|| {
                anyhow::anyhow!(
                    "Восстановленный альбом недоступен — подключите базу FkCensorData в модуле Uncensor"
                )
            });
        }

        let Some(cli) = cli_opt else {
            anyhow::bail!("Нет активной сессии");
        };
        match cli.get_album_with_tracks(album_id).await {
            Ok(alb) => {
                if let Some(m) = manifest {
                    let existing: HashSet<String> =
                        alb.volumes.iter().flatten().map(|t| t.id.clone()).collect();
                    let missing = m.collect_missing_ym_track_ids_for_album(album_id, &existing);
                    let fetched_tracks: HashMap<String, Track> = if !missing.is_empty() {
                        cli.get_tracks(&missing)
                            .await
                            .unwrap_or_default()
                            .into_iter()
                            .map(|t| (t.id.clone(), t))
                            .collect()
                    } else {
                        HashMap::new()
                    };
                    Ok(m.patch_album_with_tracks(alb, &fetched_tracks))
                } else {
                    Ok(alb)
                }
            }
            Err(e) => {
                let err_lower = e.to_string().to_ascii_lowercase();
                let is_not_found = err_lower.contains("404")
                    || err_lower.contains("not found")
                    || err_lower.contains("not-found");
                if is_not_found && let Some(m) = manifest {
                    let missing =
                        m.collect_missing_ym_track_ids_for_album(album_id, &HashSet::new());
                    let fetched_tracks: HashMap<String, Track> = if !missing.is_empty() {
                        cli.get_tracks(&missing)
                            .await
                            .unwrap_or_default()
                            .into_iter()
                            .map(|t| (t.id.clone(), t))
                            .collect()
                    } else {
                        HashMap::new()
                    };
                    if let Some(alb) = m.build_album_with_tracks(album_id, &fetched_tracks) {
                        return Ok(alb);
                    }
                }
                Err(e)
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
        match self.fetch_resolved_ym_album(&album_id).await {
            Ok(alb) => self.emit(CoreNotification::AlbumLoaded(alb)),
            Err(e) => {
                let msg = e.to_string();
                self.emit(CoreNotification::AlbumLoadFailed {
                    album_id,
                    error: msg.clone(),
                });
                if msg != "Нет активной сессии" {
                    self.emit(CoreNotification::Toast(format!("Ошибка альбома: {msg}")));
                }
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
        match self.fetch_resolved_ym_album(&album_id).await {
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
            Err(e) => {
                let msg = e.to_string();
                if msg != "Нет активной сессии" {
                    self.emit(CoreNotification::Toast(format!("Ошибка альбома: {msg}")));
                }
            }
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
                if (pl.title.trim().is_empty() || pl.title == "YouTube Music Mix")
                    && !stub.title.trim().is_empty()
                {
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
            Ok(mut pl) => {
                if let Some(m) = self.active_uncensor_manifest() {
                    for entry in &mut pl.tracks {
                        if let Some(ref mut tr) = entry.track
                            && !tr.is_youtube()
                        {
                            m.apply_track_override(tr);
                        }
                    }
                }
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
                        error: error.clone(),
                    });
                    self.emit(CoreNotification::Toast(format!("Ошибка плейлиста: {error}")));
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
            Ok(mut pl) => {
                if let Some(m) = self.active_uncensor_manifest() {
                    for entry in &mut pl.tracks {
                        if let Some(ref mut tr) = entry.track
                            && !tr.is_youtube()
                        {
                            m.apply_track_override(tr);
                        }
                    }
                }
                self.emit(CoreNotification::PlaylistLoaded(pl));
            }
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
                    if summary.playlist_id.is_empty()
                        || summary.playlist_id == "LM"
                        || summary.playlist_id == "SE"
                    {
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

    fn store_live_lyrics_if_current(&self, lyr: &noctune_api::TrackLyrics) {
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
    }

    fn find_local_track_meta(&self, track_id: &str) -> Option<Track> {
        {
            let st = self.state.read();
            if let Some(found) = st
                .current_track
                .iter()
                .chain(st.queue.iter())
                .chain(st.liked_tracks.iter())
                .chain(st.history_tracks.iter())
                .find(|t| t.id == track_id)
            {
                return Some(found.clone());
            }
        }
        self.cache.get_track(track_id)
    }

    pub(crate) async fn fetch_yt_and_lrclib_lyrics(
        &self,
        track_id: &str,
        yt_vid: Option<&str>,
        meta: Option<&Track>,
    ) -> Option<noctune_api::TrackLyrics> {
        let yt_enabled = self.is_youtube_enabled();
        let yt_model = if let Some(vid) = yt_vid
            && yt_enabled
        {
            self.yt
                .client()
                .get_lyrics(vid)
                .await
                .ok()
                .flatten()
                .map(|yl| crate::ytmusic::yt_lyrics_to_model(track_id, yl))
                .filter(|l| !l.lines.is_empty())
        } else {
            None
        };

        if let Some(ref ym) = yt_model
            && ym.synced
        {
            return yt_model;
        }

        let lrclib_opt = if let Some(tr) = meta {
            let artist = if tr.artists.is_empty() {
                String::new()
            } else {
                tr.artist_names()
            };
            let dur = (tr.duration_ms > 0).then_some(tr.duration_ms / 1000);
            fetch_lrclib_lyrics(&self.http, track_id, &tr.title, &artist, dur).await
        } else {
            None
        };

        if let Some(ref lrc) = lrclib_opt
            && lrc.synced
            && !lrc.lines.is_empty()
        {
            return lrclib_opt;
        }
        yt_model.or(lrclib_opt)
    }

    pub async fn load_lyrics(self: &Arc<Self>, track_id: String) {
        let yt_vid = track_id
            .strip_prefix(noctune_api::YT_ID_PREFIX)
            .map(str::to_string);
        let yt_enabled = self.is_youtube_enabled();
        let cli_opt = self.client();

        let mut meta = self.find_local_track_meta(&track_id);
        if meta.is_none()
            && yt_enabled
            && let Some(ref vid) = yt_vid
            && let Ok(Some(yt_meta)) = self.yt.client().get_track_meta(vid).await
        {
            meta = Some(crate::ytmusic::yt_track_to_model(&yt_meta));
        }

        // Manifest-provided lyrics take precedence for restored tracks (and work even without YM).
        if yt_vid.is_none()
            && let Some(manifest) = self.active_uncensor_manifest()
            && let Some(lyr_url) = manifest.lyrics_url_for(&track_id)
            && let Some(lyr) =
                crate::uncensor::fetch_manifest_lyrics_for_manifest(
                    &self.http,
                    &track_id,
                    lyr_url,
                    &manifest.allowed_loopback_origins,
                )
                .await
        {
            self.store_live_lyrics_if_current(&lyr);
            self.emit(CoreNotification::LyricsLoaded(lyr));
            return;
        }

        // Native YouTube Music + LRCLIB lyrics path when in YoutubeOnly (or when Yandex session is absent).
        if cli_opt.is_none() {
            if yt_enabled || meta.is_some() {
                if let Some(lyr) = self
                    .fetch_yt_and_lrclib_lyrics(&track_id, yt_vid.as_deref(), meta.as_ref())
                    .await
                {
                    self.store_live_lyrics_if_current(&lyr);
                    self.emit(CoreNotification::LyricsLoaded(lyr));
                    return;
                }
                self.emit(CoreNotification::LyricsFailed {
                    track_id,
                    error: "Текст песни недоступен".into(),
                });
                return;
            }
            self.emit(CoreNotification::LyricsFailed {
                track_id,
                error: "Нет активной сессии".into(),
            });
            return;
        }
        let Some(cli) = cli_opt else { return };

        let target_ym_id: Option<String> = if let Some(ref vid) = yt_vid {
            if let Some(link) = self.cache.get_canonical_link_for_yt(vid) {
                Some(link.ym_track_id)
            } else if let Some(ref yt_tr) = meta
                && !yt_tr.artists.is_empty()
                && !yt_tr.title.trim().is_empty()
            {
                let yt_artist = yt_tr.artist_names();
                let yt_title = yt_tr.display_title();
                let base = crate::uncensor::base_title(&yt_tr.title);
                let title_q = if base.is_empty() {
                    yt_tr.title.trim()
                } else {
                    base.as_str()
                };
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
                if let Some(ym_tr) = matched_ym {
                    let _ = self.cache.upsert_canonical_link(&CanonicalTrackLink {
                        ym_track_id: ym_tr.id.clone(),
                        yt_video_id: vid.clone(),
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
                    Some(ym_tr.id)
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            Some(track_id.clone())
        };

        let mut ym_err: Option<String> = None;
        if let Some(ref ym_id) = target_ym_id
            && !crate::uncensor::is_synthetic_track_id(ym_id)
        {
            match cli.get_lyrics(ym_id).await {
                Ok(mut lyr) if !lyr.lines.is_empty() => {
                    lyr.track_id = track_id.clone();
                    self.store_live_lyrics_if_current(&lyr);
                    self.emit(CoreNotification::LyricsLoaded(lyr));
                    return;
                }
                Ok(_) => {}
                Err(e) => {
                    ym_err = Some(e.to_string());
                }
            }
        }

        // Fallback: for `yt:` tracks try YT native -> LRCLIB; for YM tracks try LRCLIB.
        if let Some(lyr) = self
            .fetch_yt_and_lrclib_lyrics(&track_id, yt_vid.as_deref(), meta.as_ref())
            .await
        {
            self.store_live_lyrics_if_current(&lyr);
            self.emit(CoreNotification::LyricsLoaded(lyr));
            return;
        }

        self.emit(CoreNotification::LyricsFailed {
            track_id,
            error: ym_err.unwrap_or_else(|| "Текст песни недоступен".to_string()),
        });
    }

    pub fn cached_live_lyrics_for(&self, track_id: &str) -> Option<noctune_api::TrackLyrics> {
        self.live_lyrics
            .read()
            .as_ref()
            .filter(|lyr| lyr.track_id == track_id)
            .cloned()
    }

    pub(crate) fn upsert_hybrid_playlist_in_state(&self, pl: &Playlist) {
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
        if track.is_youtube()
            || crate::uncensor::is_synthetic_track_id(&track.id)
            || self.client().is_none()
        {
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
                    let settings_to_save = {
                        let mut st = self.state.write();
                        let pl_key = format!("pl:0:{kind}");
                        st.settings
                            .custom_names
                            .remove(&pl_key)
                            .map(|_| st.settings.clone())
                    };
                    if let Some(settings) = settings_to_save {
                        self.save_settings_async_if_persistent(settings);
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
                let settings_to_save = {
                    let mut st = self.state.write();
                    let pl_key = format!("pl:{uid}:{kind}");
                    st.settings
                        .custom_names
                        .remove(&pl_key)
                        .map(|_| st.settings.clone())
                };
                if let Some(settings) = settings_to_save {
                    self.save_settings_async_if_persistent(settings);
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
                    let _ = self.cache.delete_yt_saved_playlist_by_kind(kind);
                    let settings_to_save = {
                        let mut st = self.state.write();
                        st.playlists
                            .retain(|p| !(p.owner_uid() == 0 && p.kind == kind));
                        let pl_key = format!("pl:0:{kind}");
                        st.settings.custom_names.remove(&pl_key);
                        st.settings.pinned_items.retain(|k| k != &pl_key);
                        st.settings.remove_item_from_folders(&pl_key);
                        st.settings.clone()
                    };
                    self.save_settings_async_if_persistent(settings_to_save);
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
                let settings_to_save = {
                    let mut st = self.state.write();
                    let pl_key = format!("pl:{uid}:{kind}");
                    st.settings.custom_names.remove(&pl_key);
                    st.settings.pinned_items.retain(|k| k != &pl_key);
                    st.settings.remove_item_from_folders(&pl_key);
                    st.settings.clone()
                };
                self.save_settings_async_if_persistent(settings_to_save);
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

        // If `kind` belongs to a discovered/synced YT playlist (`owner_uid == 0`) not yet saved
        // in `hybrid_playlists`, resolve its FULL track list FIRST before creating the local copy
        // so existing tracks are NEVER lost!
        let has_ym_playlist_with_kind = self
            .state
            .read()
            .playlists
            .iter()
            .any(|p| p.kind == kind && p.owner_uid() != 0);
        let is_yt_zero_playlist = !has_ym_playlist_with_kind
            && ({
                let st = self.state.read();
                st.playlists.iter().any(|p| p.owner_uid() == 0 && p.kind == kind)
                    || st.unified_search.as_ref().is_some_and(|u| {
                        u.playlists.iter().any(|p| p.owner_uid() == 0 && p.kind == kind)
                    })
            } || self.yt_discovered_playlists.read().contains_key(&kind));

        if is_yt_zero_playlist {
            let resolved_pl = match self
                .resolve_yt_or_hybrid_playlist_with_client(self.yt.client(), kind)
                .await
            {
                Ok(pl) => pl,
                Err(e) => {
                    self.emit(CoreNotification::Toast(format!("Ошибка плейлиста: {e}")));
                    return;
                }
            };
            let mut tracks: Vec<Track> = resolved_pl
                .tracks
                .iter()
                .filter_map(|e| e.track.clone())
                .collect();
            if tracks.iter().any(|t| t.id == track.id) {
                self.emit(CoreNotification::Toast(format!(
                    "Трек уже есть в «{}»",
                    resolved_pl.title
                )));
                return;
            }
            let source_yt_pid = resolved_pl
                .description
                .as_deref()
                .and_then(noctune_ytmusic::parse_playlist_id);
            let rec_id = match source_yt_pid {
                Some(ref pid) => format!("ytpl:{pid}"),
                None => format!("hybrid:yt:{kind}"),
            };
            let cover_url = resolved_pl
                .cover_url(300)
                .or_else(|| track.cover_url(300));
            tracks.push(track);
            let rec = HybridPlaylistRecord {
                id: rec_id,
                kind,
                title: if resolved_pl.title.trim().is_empty() {
                    "YouTube Music Плейлист".to_string()
                } else {
                    resolved_pl.title.clone()
                },
                description: resolved_pl.description.clone(),
                cover_url,
                source_yt_playlist_id: source_yt_pid,
                tracks,
                updated_at: chrono::Utc::now().timestamp(),
            };
            match self.cache.save_hybrid_playlist(&rec) {
                Ok(saved) => {
                    let _ = self.cache.delete_yt_saved_playlist_by_kind(kind);
                    let pl = saved.to_playlist();
                    self.upsert_hybrid_playlist_in_state(&pl);
                    self.mark_sync_dirty();
                    self.sync_mobile_browse_tree();
                    self.emit(CoreNotification::Toast(format!("Добавлено в «{}»", pl.title)));
                    self.emit(CoreNotification::PlaylistLoaded(pl));
                    self.emit(CoreNotification::LibraryUpdated);
                }
                Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка сохранения: {e}"))),
            }
            return;
        }

        if track.is_youtube() {
            // Primary + Sub architecture: if this YT track exists in Yandex Music,
            // promote and add the native Yandex track directly to the YM playlist!
            if self.provider_mode().uses_yandex()
                && let Some(cli) = self.client()
                && let Some(vid) = track.youtube_video_id().map(str::to_string)
                && let Some(ym_tr) = self.find_matching_ym_track_for_yt(&cli, &track, &vid).await
                && self
                    .state
                    .read()
                    .playlists
                    .iter()
                    .any(|p| p.kind == kind && p.owner_uid() != 0)
            {
                let owner_uid = cli.uid();
                if let Ok(pl) = cli.get_playlist(owner_uid, kind).await {
                    let already_present = pl.tracks.iter().any(|e| {
                        e.id == ym_tr.id || e.track.as_ref().is_some_and(|t| t.id == ym_tr.id)
                    });
                    if already_present {
                        self.emit(CoreNotification::Toast(format!(
                            "Трек уже есть в плейлисте ЯМ «{}»",
                            pl.title
                        )));
                        return;
                    }
                    match cli
                        .playlist_add_track(kind, pl.revision, &ym_tr.id, ym_tr.album_id())
                        .await
                    {
                        Ok(updated) => {
                            self.emit(CoreNotification::Toast(format!(
                                "Добавлено в плейлист ЯМ «{}»",
                                updated.title
                            )));
                            self.emit(CoreNotification::PlaylistLoaded(updated));
                            self.sync_library().await;
                            return;
                        }
                        Err(e) => {
                            tracing::warn!(
                                "YM playlist add failed for promoted track {}: {e}; falling back to hybrid",
                                ym_tr.id
                            );
                        }
                    }
                }
            }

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
                        self.emit(CoreNotification::Toast(format!(
                            "Добавлено в «{}» (только YT · нет в ЯМ)",
                            pl.title
                        )));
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
                        "Создана гибридная копия «{}» (только YT · нет в ЯМ)",
                        pl.title
                    )));
                    self.emit(CoreNotification::PlaylistLoaded(pl));
                    self.emit(CoreNotification::LibraryUpdated);
                }
                Err(e) => self.emit(CoreNotification::Toast(format!("Ошибка сохранения: {e}"))),
            }
            return;
        }

        if crate::uncensor::is_synthetic_track_id(&track.id) {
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
            self.emit(CoreNotification::Toast(
                "Восстановленный трек можно добавить только в локальный плейлист".into(),
            ));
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
                            "Добавлено в плейлист ЯМ «{}»",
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
        if let Some(mut rec) = self.cache.get_hybrid_playlist_by_kind(kind) {
            let before = rec.tracks.len();
            let mut seen_ids: HashSet<String> = HashSet::with_capacity(before);
            let mut seen_canon: HashSet<(String, String)> = HashSet::with_capacity(before);
            let mut deduped = Vec::with_capacity(before);
            for tr in rec.tracks {
                if !tr.id.is_empty() && !seen_ids.insert(tr.id.clone()) {
                    continue;
                }
                let norm_t = normalize_match_text(&tr.display_title());
                let norm_a = normalize_match_text(&tr.artist_names());
                if !norm_t.is_empty()
                    && !norm_a.is_empty()
                    && !seen_canon.insert((norm_t, norm_a))
                {
                    continue;
                }
                deduped.push(tr);
            }
            let removed = before.saturating_sub(deduped.len());
            if removed == 0 {
                self.emit(CoreNotification::Toast("Дубликатов не найдено".into()));
                return;
            }
            rec.tracks = deduped;
            rec.updated_at = chrono::Utc::now().timestamp();
            match self.cache.save_hybrid_playlist(&rec) {
                Ok(saved) => {
                    let pl = saved.to_playlist();
                    self.upsert_hybrid_playlist_in_state(&pl);
                    self.mark_sync_dirty();
                    self.sync_mobile_browse_tree();
                    self.emit(CoreNotification::Toast(format!(
                        "Удалено дубликатов: {removed}"
                    )));
                    self.emit(CoreNotification::PlaylistLoaded(pl));
                    self.emit(CoreNotification::LibraryUpdated);
                }
                Err(e) => self.emit(CoreNotification::Toast(format!(
                    "Ошибка дедупликации плейлиста: {e}"
                ))),
            }
            return;
        }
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
            if self.client().is_some() || track.is_youtube() {
                if let Some((target_track, liked)) =
                    self.toggle_like_track_local_outcome(track).await
                {
                    self.send_remote_cmd(RemotePlaybackCmd::LikeTrack {
                        track: track_to_compact(&target_track),
                        liked: Some(liked),
                    });
                }
            } else {
                self.send_remote_cmd(RemotePlaybackCmd::LikeTrack {
                    track: track_to_compact(&track),
                    liked: None,
                });
            }
            return;
        }
        let _ = self.toggle_like_track_local_outcome(track).await;
    }

    pub(crate) async fn toggle_like_track_local(self: &Arc<Self>, track: Track) {
        let _ = self.toggle_like_track_local_outcome(track).await;
    }

    async fn toggle_like_track_local_outcome(
        self: &Arc<Self>,
        track: Track,
    ) -> Option<(Track, bool)> {
        if crate::uncensor::is_synthetic_track_id(&track.id) {
            let already = {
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
                already
            };
            {
                let _db_guard = likes_db_lock().lock();
                let mut restored = self.cache.load_restored_liked_tracks();
                if already {
                    restored.retain(|t| t.id != track.id);
                } else if !restored.iter().any(|t| t.id == track.id) {
                    restored.insert(0, track.clone());
                }
                let _ = self.cache.save_restored_liked_tracks(&restored);
            }
            self.sync_mobile_browse_tree();
            self.emit(CoreNotification::LibraryUpdated);
            if already {
                self.emit(CoreNotification::UnlikedTrack {
                    track: track.clone(),
                });
            }
            return Some((track, !already));
        }
        if track.is_youtube() {
            let already_liked = self.state.read().liked_ids.contains(&track.id);
            let mut ym_like_error: Option<String> = None;
            // Primary + Sub architecture: in Hybrid mode, check Yandex Music FIRST when liking
            // a YT track so tracks present in YM get real YM likes (FLAC, synced to account)
            // instead of silent YT-only entries.
            if !already_liked
                && self.provider_mode().uses_yandex()
                && let Some(cli) = self.client()
                && let Some(vid) = track.youtube_video_id().map(str::to_string)
                && let Some(ym_tr) = self.find_matching_ym_track_for_yt(&cli, &track, &vid).await
            {
                let ym_usable = {
                    let st = self.state.read();
                    is_ym_track_playable(&ym_tr, &st.unavailable_track_ids)
                        && !Self::is_track_blocked_in_state(&st, &ym_tr)
                };
                if ym_usable {
                    match cli.like_track(&ym_tr.id).await {
                        Ok(new_rev) => {
                            self.finish_promote_yt_to_ym_like(&track, &vid, &ym_tr, new_rev);
                            self.emit(CoreNotification::Toast(
                                "Добавлено в Яндекс Музыку".into(),
                            ));
                            return Some((ym_tr, true));
                        }
                        Err(e) => {
                            ym_like_error = Some(e.to_string());
                        }
                    }
                }
            }

            // Resolve canonical link outside the global state write lock.
            let pre_link = track.youtube_video_id().and_then(|vid| {
                self.cache
                    .get_canonical_link_for_yt(vid)
                    .map(|link| (vid.to_string(), link.ym_track_id))
            });
            let mut canonical_links = HashMap::new();
            if let Some((vid, ym_id)) = pre_link {
                canonical_links.insert(vid, ym_id);
            }
            let hybrid_ym = self.provider_mode().uses_yandex();
            let mut unliked_ym_twins: Vec<String> = Vec::new();
            let already = {
                let mut st = self.state.write();
                let already = st.liked_ids.contains(&track.id);
                if already {
                    st.liked_ids.remove(&track.id);
                    st.liked_tracks.retain(|t| t.id != track.id);
                    if hybrid_ym {
                        let unavailable_ids = st.unavailable_track_ids.clone();
                        for t in &st.liked_tracks {
                            if !t.is_youtube()
                                && is_canonical_ym_yt_pair_cached(&canonical_links, t, &track)
                            {
                                let ym_usable = is_ym_track_playable(t, &unavailable_ids)
                                    && !Self::is_track_blocked_in_state(&st, t);
                                if !ym_usable {
                                    unliked_ym_twins.push(t.id.clone());
                                }
                            }
                        }
                        if !unliked_ym_twins.is_empty() {
                            for ym_id in &unliked_ym_twins {
                                st.liked_ids.remove(ym_id);
                            }
                            st.liked_tracks
                                .retain(|t| !unliked_ym_twins.contains(&t.id));
                        }
                    }
                } else {
                    st.liked_ids.insert(track.id.clone());
                    st.disliked_ids.remove(&track.id);
                    let ym_twin_idx = st.liked_tracks.iter().position(|t| {
                        !t.is_youtube()
                            && is_canonical_ym_yt_pair_cached(&canonical_links, t, &track)
                    });
                    if let Some(idx) = ym_twin_idx {
                        let ym_usable = is_ym_track_playable(
                            &st.liked_tracks[idx],
                            &st.unavailable_track_ids,
                        ) && !Self::is_track_blocked_in_state(&st, &st.liked_tracks[idx]);
                        if !ym_usable {
                            // Prefer playable YT twin when YM track is unavailable/blocked.
                            st.liked_tracks[idx] = track.clone();
                        }
                    } else if !st.liked_tracks.iter().any(|t| t.id == track.id) {
                        st.liked_tracks.insert(0, track.clone());
                    }
                }
                already
            };
            // Persist strictly in isolated `yt_liked_tracks` table (NEVER touch Yandex `liked_tracks`!)
            {
                let _db_guard = likes_db_lock().lock();
                let mut yt_likes = self.load_yt_liked_tracks_with_migration();
                if already {
                    yt_likes.retain(|t| t.id != track.id);
                } else if !yt_likes.iter().any(|t| t.id == track.id) {
                    yt_likes.insert(0, track.clone());
                }
                let _ = self.cache.save_yt_liked_tracks(&yt_likes);
            }
            if !unliked_ym_twins.is_empty() {
                self.persist_ym_liked_tracks_cache(None);
                if let Some(cli) = self.client() {
                    let me = self.clone();
                    self.rt_handle.spawn(async move {
                        for ym_id in unliked_ym_twins {
                            match cli.unlike_track(&ym_id).await {
                                Ok(new_rev) => {
                                    me.persist_ym_liked_tracks_cache(new_rev);
                                }
                                Err(e) => {
                                    tracing::debug!(
                                        "YM twin unlike skipped for {ym_id}: {e}"
                                    );
                                }
                            }
                        }
                    });
                }
            }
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
                self.emit(CoreNotification::UnlikedTrack {
                    track: track.clone(),
                });
            } else if self.provider_mode().uses_yandex() {
                let msg = if ym_like_error.is_some() {
                    "Добавлено только в YT · ошибка ЯМ"
                } else {
                    "Добавлено только в YT · в ЯМ не найден"
                };
                self.emit(CoreNotification::Toast(msg.into()));
            }
            return Some((track, !already));
        }
        let cli = self.client()?;
        let _inflight =
            StaticInflightGuard::try_acquire(entity_like_inflight(), format!("ym_like:{}", track.id))?;
        let already = self.state.read().liked_ids.contains(&track.id);
        let res = if already {
            cli.unlike_track(&track.id).await
        } else {
            cli.like_track(&track.id).await
        };
        match res {
            Ok(new_rev) => {
                let mut removed_yt_twin_vids: Vec<String> = Vec::new();
                // Pre-resolve canonical links for all in-memory YT liked tracks outside the write lock.
                let canonical_links = if !already {
                    let vids: HashSet<String> = self
                        .state
                        .read()
                        .liked_tracks
                        .iter()
                        .filter_map(|t| t.youtube_video_id().map(str::to_string))
                        .collect();
                    resolve_canonical_links_map(&self.cache, vids)
                } else {
                    HashMap::new()
                };
                {
                    let mut st = self.state.write();
                    if already {
                        st.liked_ids.remove(&track.id);
                        st.liked_tracks.retain(|t| t.id != track.id);
                    } else {
                        st.liked_ids.insert(track.id.clone());
                        st.disliked_ids.remove(&track.id);
                        let ym_usable = is_ym_track_playable(&track, &st.unavailable_track_ids)
                            && !Self::is_track_blocked_in_state(&st, &track);
                        let has_yt_twin = st.liked_tracks.iter().any(|t| {
                            t.is_youtube()
                                && is_canonical_ym_yt_pair_cached(&canonical_links, &track, t)
                        });
                        if ym_usable {
                            // Drop any canonically duplicate YT twin from the displayed list so
                            // Hybrid "Мне нравится" shows only the playable YM entry.
                            st.liked_tracks.retain(|t| {
                                !t.is_youtube()
                                    || !is_canonical_ym_yt_pair_cached(&canonical_links, &track, t)
                            });
                            if !st.liked_tracks.iter().any(|t| t.id == track.id) {
                                st.liked_tracks.insert(0, track.clone());
                            }
                        } else if !has_yt_twin && !st.liked_tracks.iter().any(|t| t.id == track.id) {
                            st.liked_tracks.insert(0, track.clone());
                        }
                    }
                }
                if already && self.provider_mode().uses_youtube() {
                    // Also remove canonically paired YT twin from YT likes so unliking the YM
                    // track does not resurrect a hidden `[YT]` duplicate on the next sync.
                    let removed_ids = {
                        let _db_guard = likes_db_lock().lock();
                        let mut yt_likes = self.load_yt_liked_tracks_with_migration();
                        let mut removed_ids: Vec<String> = Vec::new();
                        yt_likes.retain(|yt| {
                            if is_canonical_ym_yt_pair(&self.cache, &track, yt) {
                                removed_ids.push(yt.id.clone());
                                if let Some(vid) = yt.youtube_video_id() {
                                    removed_yt_twin_vids.push(vid.to_string());
                                }
                                false
                            } else {
                                true
                            }
                        });
                        if !removed_ids.is_empty() {
                            let _ = self.cache.save_yt_liked_tracks(&yt_likes);
                        }
                        removed_ids
                    };
                    if !removed_ids.is_empty() {
                        let mut st = self.state.write();
                        for rid in &removed_ids {
                            st.liked_ids.remove(rid);
                        }
                        st.liked_tracks.retain(|t| !removed_ids.contains(&t.id));
                    }
                    if self.is_yt_authenticated() && !removed_yt_twin_vids.is_empty() {
                        let yt_client = self.yt.client_arc().clone();
                        self.rt_handle.spawn(async move {
                            for vid in removed_yt_twin_vids {
                                let _ = yt_client
                                    .set_like_status(&vid, noctune_ytmusic::YtLikeStatus::Indifferent)
                                    .await;
                            }
                        });
                    }
                }
                self.persist_ym_liked_tracks_cache(new_rev);
                self.send_rotor_feedback(if already { "unlike" } else { "like" }, &track.id, None);
                self.sync_mobile_browse_tree();
                self.emit(CoreNotification::LibraryUpdated);
                if already {
                    self.emit(CoreNotification::UnlikedTrack {
                        track: track.clone(),
                    });
                } else if self.provider_mode().uses_youtube() {
                    self.emit(CoreNotification::Toast(
                        "Добавлено в Яндекс Музыку".into(),
                    ));
                }
                Some((track, !already))
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!("Ошибка лайка: {e}")));
                None
            }
        }
    }

    fn persist_ym_liked_tracks_cache(&self, new_revision: Option<i64>) {
        let _db_guard = likes_db_lock().lock();
        let rev = if let Some(r) = new_revision {
            *self.liked_revision.write() = r;
            r
        } else {
            *self.liked_revision.read()
        };
        let ym_likes: Vec<Track> = self
            .state
            .read()
            .liked_tracks
            .iter()
            .filter(|t| !t.is_youtube() && !crate::uncensor::is_synthetic_track_id(&t.id))
            .cloned()
            .collect();
        let _ = self.cache.save_liked_tracks(rev, &ym_likes);
    }

    fn finish_promote_yt_to_ym_like(
        &self,
        yt_track: &Track,
        vid: &str,
        ym_tr: &Track,
        new_revision: Option<i64>,
    ) {
        if self.cache.get_canonical_link_for_yt(vid).is_none() {
            let _ = self.cache.upsert_canonical_link(&CanonicalTrackLink {
                ym_track_id: ym_tr.id.clone(),
                yt_video_id: vid.to_string(),
                isrc: None,
                norm_artist: normalize_match_text(&ym_tr.artist_names()),
                norm_title: normalize_match_text(&ym_tr.display_title()),
                ym_duration_ms: ym_tr.duration_ms,
                yt_duration_ms: yt_track.duration_ms,
                link_kind: CanonicalLinkKind::Version,
                yt_codec: None,
                yt_bitrate_kbps: None,
                updated_at: chrono::Utc::now().timestamp(),
            });
        }
        let removed_ids = {
            let _db_guard = likes_db_lock().lock();
            let mut yt_likes = self.load_yt_liked_tracks_with_migration();
            let mut removed_ids: Vec<String> = Vec::new();
            yt_likes.retain(|t| {
                if t.id == yt_track.id || is_canonical_ym_yt_pair(&self.cache, ym_tr, t) {
                    removed_ids.push(t.id.clone());
                    false
                } else {
                    true
                }
            });
            if !removed_ids.is_empty() {
                let _ = self.cache.save_yt_liked_tracks(&yt_likes);
            }
            removed_ids
        };
        let canonical_links = {
            let vids: HashSet<String> = self
                .state
                .read()
                .liked_tracks
                .iter()
                .filter_map(|t| t.youtube_video_id().map(str::to_string))
                .collect();
            resolve_canonical_links_map(&self.cache, vids)
        };
        {
            let mut st = self.state.write();
            for rid in &removed_ids {
                st.liked_ids.remove(rid);
            }
            st.liked_ids.remove(&yt_track.id);
            st.liked_tracks.retain(|t| {
                t.id != yt_track.id
                    && !removed_ids.contains(&t.id)
                    && (!t.is_youtube()
                        || !is_canonical_ym_yt_pair_cached(&canonical_links, ym_tr, t))
            });
            st.liked_ids.insert(ym_tr.id.clone());
            st.disliked_ids.remove(&ym_tr.id);
            if !st.liked_tracks.iter().any(|t| t.id == ym_tr.id) {
                st.liked_tracks.insert(0, ym_tr.clone());
            }
        }
        self.persist_ym_liked_tracks_cache(new_revision);
        self.send_rotor_feedback("like", &ym_tr.id, None);
        self.sync_mobile_browse_tree();
        self.emit(CoreNotification::LibraryUpdated);
    }

    pub async fn promote_yt_track_to_ym(self: &Arc<Self>, track: Track) {
        if !track.is_youtube() {
            return;
        }
        if !self.provider_mode().uses_yandex() {
            self.emit(CoreNotification::Toast(
                "Режим «Только YouTube Music» — Яндекс Музыка отключена".into(),
            ));
            return;
        }
        let Some(cli) = self.client() else {
            self.emit(CoreNotification::Toast(
                "Войдите в Яндекс Музыку для переноса трека".into(),
            ));
            return;
        };
        let Some(vid) = track.youtube_video_id().map(str::to_string) else {
            return;
        };
        let Some(ym_tr) = self.find_matching_ym_track_for_yt(&cli, &track, &vid).await else {
            self.emit(CoreNotification::Toast(
                "В Яндекс Музыке трек не найден".into(),
            ));
            return;
        };
        let ym_usable = {
            let st = self.state.read();
            is_ym_track_playable(&ym_tr, &st.unavailable_track_ids)
                && !Self::is_track_blocked_in_state(&st, &ym_tr)
        };
        if !ym_usable {
            self.emit(CoreNotification::Toast(
                "Трек найден в ЯМ, но сейчас недоступен".into(),
            ));
            return;
        }
        match cli.like_track(&ym_tr.id).await {
            Ok(new_rev) => {
                self.finish_promote_yt_to_ym_like(&track, &vid, &ym_tr, new_rev);
                self.emit(CoreNotification::Toast(format!(
                    "Перенесено в Яндекс Музыку: {}",
                    ym_tr.display_title()
                )));
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!(
                    "Ошибка добавления в ЯМ: {e}"
                )));
            }
        }
    }

    pub async fn toggle_like_artist(self: &Arc<Self>, artist: noctune_api::Artist) {
        if artist.is_youtube() {
            let norm_name = noctune_cache::canonical_artist_key(&artist.name);
            let already = {
                let mut st = self.state.write();
                let already = st.liked_artists.iter().any(|a| a.id == artist.id);
                if already {
                    st.liked_artists.retain(|a| a.id != artist.id);
                } else {
                    let has_ym_twin = !norm_name.is_empty()
                        && st.liked_artists.iter().any(|a| {
                            !a.is_youtube()
                                && noctune_cache::canonical_artist_key(&a.name) == norm_name
                        });
                    if !has_ym_twin && !st.liked_artists.iter().any(|a| a.id == artist.id) {
                        st.liked_artists.insert(0, artist.clone());
                    }
                }
                already
            };
            if already {
                let _ = self.cache.delete_yt_liked_artist(&artist.id);
            } else {
                let _ = self.cache.upsert_yt_liked_artist(&artist);
            }
            if self.is_yt_authenticated()
                && let Some(cid) = artist.youtube_browse_id().map(str::to_string)
            {
                let yt_client = self.yt.client_arc().clone();
                let subscribe = !already;
                self.rt_handle.spawn(async move {
                    if let Err(e) = yt_client.set_artist_subscribed(&cid, subscribe).await {
                        tracing::debug!("YouTube Music artist subscribe sync skipped for {cid}: {e}");
                    }
                });
            }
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
        let Some(_inflight) = StaticInflightGuard::try_acquire(
            entity_like_inflight(),
            format!("ym_artist:{}", artist.id),
        ) else {
            return;
        };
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
                    let norm_name = noctune_cache::canonical_artist_key(&artist.name);
                    let mut st = self.state.write();
                    if already {
                        st.liked_artists.retain(|a| a.id != artist.id);
                    } else {
                        if !norm_name.is_empty() {
                            st.liked_artists.retain(|a| {
                                !a.is_youtube()
                                    || noctune_cache::canonical_artist_key(&a.name) != norm_name
                            });
                        }
                        if !st.liked_artists.iter().any(|a| a.id == artist.id) {
                            st.liked_artists.insert(0, artist.clone());
                        }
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
        if crate::uncensor::is_synthetic_album_id(&album.id) {
            let (already, settings_to_save) = {
                let mut st = self.state.write();
                let already = st.liked_albums.iter().any(|a| a.id == album.id);
                let settings_to_save = if already {
                    st.liked_albums.retain(|a| a.id != album.id);
                    let key_pin = format!("alb:{}", album.id);
                    st.settings.pinned_items.retain(|k| k != &key_pin);
                    st.settings.remove_item_from_folders(&key_pin);
                    Some(st.settings.clone())
                } else {
                    if !st.liked_albums.iter().any(|a| a.id == album.id) {
                        st.liked_albums.insert(0, album.clone());
                    }
                    None
                };
                (already, settings_to_save)
            };
            if let Some(settings) = settings_to_save {
                self.save_settings_async_if_persistent(settings);
            }
            let mut restored = self.cache.load_restored_liked_albums();
            if already {
                restored.retain(|a| a.id != album.id);
            } else if !restored.iter().any(|a| a.id == album.id) {
                restored.insert(0, album.clone());
            }
            let _ = self.cache.save_restored_liked_albums(&restored);
            self.sync_mobile_browse_tree();
            self.emit(CoreNotification::LibraryUpdated);
            self.emit(CoreNotification::Toast(if already {
                format!("Альбом «{}» убран из медиатеки", album.title)
            } else {
                format!("Альбом «{}» сохранён в медиатеку", album.title)
            }));
            return;
        }
        if album.is_youtube() {
            let key = album_dedupe_key(&album);
            let (already, settings_to_save) = {
                let mut st = self.state.write();
                let already = st.liked_albums.iter().any(|a| a.id == album.id);
                let settings_to_save = if already {
                    st.liked_albums.retain(|a| a.id != album.id);
                    let key_pin = format!("alb:{}", album.id);
                    st.settings.pinned_items.retain(|k| k != &key_pin);
                    st.settings.remove_item_from_folders(&key_pin);
                    Some(st.settings.clone())
                } else {
                    let ym_twin_idx = key.as_ref().and_then(|k| {
                        st.liked_albums
                            .iter()
                            .position(|a| !a.is_youtube() && album_dedupe_key(a).as_ref() == Some(k))
                    });
                    if let Some(idx) = ym_twin_idx {
                        if st.liked_albums[idx].available == Some(false) {
                            st.liked_albums[idx] = album.clone();
                        }
                    } else if !st.liked_albums.iter().any(|a| a.id == album.id) {
                        st.liked_albums.insert(0, album.clone());
                    }
                    None
                };
                (already, settings_to_save)
            };
            if let Some(settings) = settings_to_save {
                self.save_settings_async_if_persistent(settings);
            }
            if already {
                let _ = self.cache.delete_yt_liked_album(&album.id);
            } else {
                let _ = self.cache.upsert_yt_liked_album(&album);
            }
            if self.is_yt_authenticated()
                && let Some(bid) = album.youtube_browse_id().map(str::to_string)
            {
                let yt_client = self.yt.client_arc().clone();
                let like = !already;
                self.rt_handle.spawn(async move {
                    if let Err(e) = yt_client.set_playlist_liked(&bid, like).await {
                        tracing::debug!("YouTube Music album like sync skipped for {bid}: {e}");
                    }
                });
            }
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
        let Some(_inflight) = StaticInflightGuard::try_acquire(
            entity_like_inflight(),
            format!("ym_album:{}", album.id),
        ) else {
            return;
        };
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
                let settings_to_save = {
                    let key = album_dedupe_key(&album);
                    let mut st = self.state.write();
                    if already {
                        st.liked_albums.retain(|a| a.id != album.id);
                        let key_pin = format!("alb:{}", album.id);
                        st.settings.pinned_items.retain(|k| k != &key_pin);
                        st.settings.remove_item_from_folders(&key_pin);
                        Some(st.settings.clone())
                    } else {
                        let ym_usable = album.available != Some(false);
                        let has_yt_twin = key.as_ref().is_some_and(|k| {
                            st.liked_albums.iter().any(|a| {
                                a.is_youtube() && album_dedupe_key(a).as_ref() == Some(k)
                            })
                        });
                        if ym_usable {
                            if let Some(ref k) = key {
                                st.liked_albums.retain(|a| {
                                    !a.is_youtube() || album_dedupe_key(a).as_ref() != Some(k)
                                });
                            }
                            if !st.liked_albums.iter().any(|a| a.id == album.id) {
                                st.liked_albums.insert(0, album.clone());
                            }
                        } else if !has_yt_twin && !st.liked_albums.iter().any(|a| a.id == album.id) {
                            st.liked_albums.insert(0, album.clone());
                        }
                        None
                    }
                };
                if let Some(settings) = settings_to_save {
                    self.save_settings_async_if_persistent(settings);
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
        let kind = playlist.kind;
        if owner_uid == 0 {
            // Locally created/owned hybrid playlists are managed via delete_playlist, not like/unlike.
            if self.cache.get_hybrid_playlist_by_kind(kind).is_some() {
                return;
            }
            let yt_pid = playlist
                .description
                .as_deref()
                .and_then(noctune_ytmusic::parse_playlist_id)
                .or_else(|| {
                    self.yt_discovered_playlists
                        .read()
                        .get(&kind)
                        .and_then(|p| p.description.as_deref())
                        .and_then(noctune_ytmusic::parse_playlist_id)
                });
            let already_in_state = self
                .state
                .read()
                .playlists
                .iter()
                .any(|p| p.owner_uid() == 0 && p.kind == kind);
            let already_in_db = self
                .cache
                .load_yt_saved_playlists()
                .iter()
                .any(|p| p.kind == kind);
            let already = already_in_state || already_in_db;

            if already {
                let _ = self.cache.delete_yt_saved_playlist_by_kind(kind);
                let settings_to_save = {
                    let mut st = self.state.write();
                    st.playlists
                        .retain(|p| !(p.owner_uid() == 0 && p.kind == kind));
                    let key = format!("pl:0:{kind}");
                    st.settings.pinned_items.retain(|k| k != &key);
                    st.settings.remove_item_from_folders(&key);
                    st.settings.clone()
                };
                self.save_settings_async_if_persistent(settings_to_save);
                if self.is_yt_authenticated()
                    && let Some(pid) = yt_pid
                {
                    let yt_client = self.yt.client_arc().clone();
                    self.rt_handle.spawn(async move {
                        if let Err(e) = yt_client.set_playlist_liked(&pid, false).await {
                            tracing::debug!(
                                "YouTube Music playlist unlike sync skipped for {pid}: {e}"
                            );
                        }
                    });
                }
                self.sync_mobile_browse_tree();
                self.emit(CoreNotification::LibraryUpdated);
                self.emit(CoreNotification::Toast(format!(
                    "Плейлист «{}» убран из медиатеки",
                    playlist.title
                )));
                return;
            }

            let Some(pid) = yt_pid else {
                return;
            };
            let _ = self.cache.upsert_yt_saved_playlist(&pid, &playlist);
            self.yt_discovered_playlists
                .write()
                .insert(kind, playlist.clone());
            {
                let mut st = self.state.write();
                if !st
                    .playlists
                    .iter()
                    .any(|p| p.owner_uid() == 0 && p.kind == kind)
                {
                    st.playlists.push(playlist.clone());
                }
            }
            if self.is_yt_authenticated() {
                let yt_client = self.yt.client_arc().clone();
                self.rt_handle.spawn(async move {
                    if let Err(e) = yt_client.set_playlist_liked(&pid, true).await {
                        tracing::debug!(
                            "YouTube Music playlist like sync skipped for {pid}: {e}"
                        );
                    }
                });
            }
            self.sync_mobile_browse_tree();
            self.emit(CoreNotification::LibraryUpdated);
            self.emit(CoreNotification::Toast(format!(
                "Плейлист «{}» сохранён в медиатеку",
                playlist.title
            )));
            return;
        }
        let Some(cli) = self.client() else { return };
        if owner_uid == cli.uid() {
            return;
        }
        let Some(_inflight) = StaticInflightGuard::try_acquire(
            entity_like_inflight(),
            format!("ym_pl:{owner_uid}:{kind}"),
        ) else {
            return;
        };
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
                let settings_to_save = {
                    let mut st = self.state.write();
                    if already {
                        st.playlists
                            .retain(|p| !(p.owner_uid() == owner_uid && p.kind == kind));
                        let key = format!("pl:{owner_uid}:{kind}");
                        st.settings.pinned_items.retain(|k| k != &key);
                        st.settings.remove_item_from_folders(&key);
                        Some(st.settings.clone())
                    } else {
                        if !st
                            .playlists
                            .iter()
                            .any(|p| p.owner_uid() == owner_uid && p.kind == kind)
                        {
                            st.playlists.push(playlist.clone());
                        }
                        None
                    }
                };
                if let Some(settings) = settings_to_save {
                    self.save_settings_async_if_persistent(settings);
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
        if !ym_ids.is_empty() {
            let cache = self.cache.clone();
            let (cached_ym, missing_ym) = tokio::task::spawn_blocking(move || {
                let mut found = Vec::new();
                let mut missing = Vec::new();
                for ymid in ym_ids {
                    if let Some(cached) = cache.get_track(&ymid) {
                        found.push(cached);
                    } else {
                        missing.push(ymid);
                    }
                }
                (found, missing)
            })
            .await
            .unwrap_or_default();
            resolved.extend(cached_ym);
            if !missing_ym.is_empty()
                && let Some(cli) = self.client()
                && let Ok(tracks) = cli.get_tracks(&missing_ym).await
            {
                let cache = self.cache.clone();
                let to_upsert = tracks.clone();
                let _ = tokio::task::spawn_blocking(move || cache.upsert_tracks(&to_upsert)).await;
                resolved.extend(tracks);
            }
        }
        let yt_enabled = self.is_youtube_enabled();
        if !yt_ids.is_empty() {
            let cache = self.cache.clone();
            let (cached_yt, missing_yt) = tokio::task::spawn_blocking(move || {
                let mut found = Vec::new();
                let mut missing = Vec::new();
                for ytid in yt_ids {
                    if let Some(cached) = cache.get_track(&ytid) {
                        found.push(cached);
                    } else {
                        missing.push(ytid);
                    }
                }
                (found, missing)
            })
            .await
            .unwrap_or_default();
            resolved.extend(cached_yt);
            if yt_enabled && !missing_yt.is_empty() {
                let mut fetched_yt = Vec::new();
                for ytid in missing_yt {
                    if let Some(vid) = ytid.strip_prefix(noctune_api::YT_ID_PREFIX)
                        && let Ok(Some(meta)) = self.yt.client().get_track_meta(vid).await
                    {
                        fetched_yt.push(crate::ytmusic::yt_track_to_model(&meta));
                    }
                }
                if !fetched_yt.is_empty() {
                    let cache = self.cache.clone();
                    let to_upsert = fetched_yt.clone();
                    let _ =
                        tokio::task::spawn_blocking(move || cache.upsert_tracks(&to_upsert)).await;
                    resolved.extend(fetched_yt);
                }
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
        let Some(_inflight) = StaticInflightGuard::try_acquire(
            entity_like_inflight(),
            format!("dislike:{}", track.id),
        ) else {
            return;
        };
        let (already, was_liked) = {
            let st = self.state.read();
            (
                st.disliked_ids.contains(&track.id),
                st.liked_ids.contains(&track.id),
            )
        };
        let is_synthetic = crate::uncensor::is_synthetic_track_id(&track.id);
        let res = if is_synthetic {
            Ok(())
        } else if track.is_youtube() {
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
                let mut queue_delta: Option<noctune_connect_proto::QueueDelta> = None;
                {
                    let mut st = self.state.write();
                    if already {
                        st.disliked_ids.remove(&track.id);
                    } else {
                        st.disliked_ids.insert(track.id.clone());
                        st.liked_ids.remove(&track.id);
                        st.liked_tracks.retain(|t| t.id != track.id);
                        // Drop upcoming copies of this disliked track from the queue so it won't play.
                        st.ensure_queue_item_ids_sync();
                        let start = (st.queue_index + 1).min(st.queue.len());
                        if start < st.queue.len() {
                            let removed_item_ids: Vec<u64> = st.queue[start..]
                                .iter()
                                .zip(st.queue_item_ids[start..].iter())
                                .filter_map(|(t, qid)| (t.id == track.id).then_some(*qid))
                                .collect();
                            if !removed_item_ids.is_empty() {
                                let old_next = st.queue.get(start).map(|t| t.id.clone());
                                st.drain_filter_queue_tail(start, |t| t.id != track.id);
                                let new_next = st.queue.get(start).map(|t| t.id.clone());
                                next_changed = old_next != new_next;
                                let base_rev = st.queue_revision;
                                st.queue_revision = st.queue_revision.wrapping_add(1);
                                let active_item_id =
                                    st.queue_item_ids.get(st.queue_index).copied();
                                queue_delta = Some(noctune_connect_proto::QueueDelta {
                                    base_rev,
                                    new_rev: st.queue_revision,
                                    active_item_id,
                                    op: noctune_connect_proto::QueueDeltaOp::Remove {
                                        item_ids: removed_item_ids,
                                    },
                                });
                            }
                        }
                    }
                }
                if let Some(delta) = queue_delta {
                    self.publish_connect_queue_delta(delta);
                }
                if !already {
                    if is_synthetic {
                        let _db_guard = likes_db_lock().lock();
                        let mut restored = self.cache.load_restored_liked_tracks();
                        restored.retain(|t| t.id != track.id);
                        let _ = self.cache.save_restored_liked_tracks(&restored);
                    } else if track.is_youtube() {
                        let _db_guard = likes_db_lock().lock();
                        let mut yt_likes = self.load_yt_liked_tracks_with_migration();
                        yt_likes.retain(|t| t.id != track.id);
                        let _ = self.cache.save_yt_liked_tracks(&yt_likes);
                    } else {
                        self.persist_ym_liked_tracks_cache(None);
                    }
                }
                self.emit(CoreNotification::LibraryUpdated);
                if !is_synthetic {
                    self.send_rotor_feedback(
                        if already { "undislike" } else { "dislike" },
                        &track.id,
                        None,
                    );
                }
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
        let mut restored_rev: Option<i64> = None;
        let is_synthetic = crate::uncensor::is_synthetic_track_id(&track.id);
        if is_synthetic {
            // Local-only undo for synthetic F_ckCensor tracks (never hit Yandex API).
        } else if track.is_youtube() {
            if self.is_yt_authenticated()
                && let Some(vid) = track.youtube_video_id().map(str::to_string)
            {
                let yt_client = self.yt.client_arc().clone();
                let target_status = if restore_like {
                    noctune_ytmusic::YtLikeStatus::Like
                } else {
                    noctune_ytmusic::YtLikeStatus::Indifferent
                };
                self.rt_handle.spawn(async move {
                    if let Err(e) = yt_client.set_like_status(&vid, target_status).await {
                        tracing::debug!("YouTube Music undo-dislike sync skipped for {vid}: {e}");
                    }
                });
            }
        } else {
            let Some(cli) = self.client() else { return };
            if let Err(e) = cli.undislike_track(&track.id).await {
                self.emit(CoreNotification::Toast(format!(
                    "Не удалось отменить дизлайк: {e}"
                )));
                return;
            }
            if restore_like
                && let Ok(new_rev) = cli.like_track(&track.id).await
            {
                restored_rev = new_rev;
            }
        }
        let canonical_links = if restore_like {
            let mut vids: HashSet<String> = HashSet::new();
            if track.is_youtube() {
                if let Some(vid) = track.youtube_video_id() {
                    vids.insert(vid.to_string());
                }
            } else {
                let st_r = self.state.read();
                for t in st_r.liked_tracks.iter().filter(|t| t.is_youtube()) {
                    if let Some(vid) = t.youtube_video_id() {
                        vids.insert(vid.to_string());
                    }
                }
            }
            resolve_canonical_links_map(&self.cache, vids)
        } else {
            HashMap::new()
        };
        {
            let mut st = self.state.write();
            st.disliked_ids.remove(&track.id);
            if restore_like {
                st.liked_ids.insert(track.id.clone());
                if track.is_youtube() {
                    let ym_twin_idx = st.liked_tracks.iter().position(|t| {
                        !t.is_youtube()
                            && is_canonical_ym_yt_pair_cached(&canonical_links, t, &track)
                    });
                    if let Some(idx) = ym_twin_idx {
                        let ym_usable = is_ym_track_playable(&st.liked_tracks[idx], &st.unavailable_track_ids)
                            && !Self::is_track_blocked_in_state(&st, &st.liked_tracks[idx]);
                        if !ym_usable {
                            st.liked_tracks[idx] = track.clone();
                        }
                    } else if !st.liked_tracks.iter().any(|t| t.id == track.id) {
                        st.liked_tracks.insert(0, track.clone());
                    }
                } else {
                    let ym_usable = is_ym_track_playable(&track, &st.unavailable_track_ids)
                        && !Self::is_track_blocked_in_state(&st, &track);
                    let has_yt_twin = st.liked_tracks.iter().any(|t| {
                        t.is_youtube()
                            && is_canonical_ym_yt_pair_cached(&canonical_links, &track, t)
                    });
                    if ym_usable {
                        st.liked_tracks.retain(|t| {
                            !t.is_youtube()
                                || !is_canonical_ym_yt_pair_cached(&canonical_links, &track, t)
                        });
                        if !st.liked_tracks.iter().any(|t| t.id == track.id) {
                            st.liked_tracks.insert(0, track.clone());
                        }
                    } else if !has_yt_twin && !st.liked_tracks.iter().any(|t| t.id == track.id) {
                        st.liked_tracks.insert(0, track.clone());
                    }
                }
            }
        }
        if restore_like {
            if is_synthetic {
                let _db_guard = likes_db_lock().lock();
                let mut restored = self.cache.load_restored_liked_tracks();
                if !restored.iter().any(|t| t.id == track.id) {
                    restored.insert(0, track.clone());
                }
                let _ = self.cache.save_restored_liked_tracks(&restored);
            } else if track.is_youtube() {
                let _db_guard = likes_db_lock().lock();
                let mut yt_likes = self.load_yt_liked_tracks_with_migration();
                if !yt_likes.iter().any(|t| t.id == track.id) {
                    yt_likes.insert(0, track.clone());
                }
                let _ = self.cache.save_yt_liked_tracks(&yt_likes);
            } else {
                self.persist_ym_liked_tracks_cache(restored_rev);
            }
        }
        if !is_synthetic {
            self.send_rotor_feedback("undislike", &track.id, None);
        }
        self.emit(CoreNotification::LibraryUpdated);
        self.emit(CoreNotification::Toast(if restore_like {
            format!("«{}» возвращён в любимые", track.title)
        } else {
            "Дизлайк отменён".into()
        }));
    }

    /// Download & decrypt a track for offline playback.
    pub async fn download_offline_track(self: &Arc<Self>, track: Track) {
        use futures_util::StreamExt;
        use tokio::io::AsyncWriteExt;

        let tid = track.id.clone();
        let Some(_dl_guard) =
            StaticInflightGuard::try_acquire(offline_download_inflight(), tid.clone())
        else {
            tracing::debug!("Offline download already in flight for {tid}");
            return;
        };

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
                    .read_timeout(Duration::from_secs(90));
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
                let resp = req.send().await?.error_for_status()?;
                let offline_dir = self.cache.offline_dir();
                tokio::fs::create_dir_all(offline_dir).await?;
                let (dest, tmp) = offline_track_file_paths(offline_dir, &tid, ext)?;
                let mut tmp_guard = TempFileGuard::new(tmp.clone());
                let mut total_bytes: u64 = 0;
                {
                    let mut file = tokio::fs::File::create(&tmp).await?;
                    let mut stream = resp.bytes_stream();
                    while let Some(chunk) = stream.next().await {
                        let data = chunk?;
                        file.write_all(&data).await?;
                        total_bytes = total_bytes.saturating_add(data.len() as u64);
                    }
                    file.flush().await?;
                }
                if let Err(e) = tokio::fs::rename(&tmp, &dest).await {
                    tmp_guard.disarm();
                    let _ = tokio::fs::remove_file(&tmp).await;
                    return Err(e.into());
                }
                tmp_guard.disarm();
                let cache = self.cache.clone();
                let track_for_save = track.clone();
                let codec_for_save = codec.clone();
                tokio::task::spawn_blocking(move || {
                    cache.save_offline_track(&track_for_save, dest, &codec_for_save, total_bytes)
                })
                .await
                .map_err(|e| anyhow::anyhow!("Ошибка сохранения офлайн-трека: {e}"))??;
                Ok(())
            }
            .await;

            match result {
                Ok(()) => {
                    let cache = self.cache.clone();
                    if let Ok(offline_list) =
                        tokio::task::spawn_blocking(move || cache.list_offline_tracks()).await
                    {
                        let mut st = self.state.write();
                        st.offline_ids = offline_list.iter().map(|(t, _)| t.id.clone()).collect();
                        st.offline_tracks = offline_list
                            .into_iter()
                            .map(|(t, e)| (t, e.size_bytes))
                            .collect();
                    }
                    self.emit(CoreNotification::LibraryUpdated);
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
            let encraw_key = if info.transport == "encraw"
                && let Some(ref key_hex) = info.key
            {
                Some(decode_hex_key(key_hex)?)
            } else {
                None
            };
            let ext = if info.codec.contains("mp4") {
                "m4a"
            } else if info.codec.contains("flac") {
                "flac"
            } else if info.codec.contains("aac") {
                "aac"
            } else {
                "mp3"
            };
            let resp = cli.http().get(&url).send().await?.error_for_status()?;
            let offline_dir = self.cache.offline_dir();
            tokio::fs::create_dir_all(offline_dir).await?;
            let (dest, tmp) = offline_track_file_paths(offline_dir, &tid, ext)?;
            let mut tmp_guard = TempFileGuard::new(tmp.clone());
            let mut total_bytes: u64 = 0;
            {
                let mut file = tokio::fs::File::create(&tmp).await?;
                let mut stream = resp.bytes_stream();
                while let Some(chunk) = stream.next().await {
                    let mut buf = chunk?.to_vec();
                    if let Some(ref key) = encraw_key {
                        decrypt_encraw_in_place(key, total_bytes, &mut buf);
                    }
                    file.write_all(&buf).await?;
                    total_bytes = total_bytes.saturating_add(buf.len() as u64);
                }
                file.flush().await?;
            }
            if let Err(e) = tokio::fs::rename(&tmp, &dest).await {
                tmp_guard.disarm();
                let _ = tokio::fs::remove_file(&tmp).await;
                return Err(e.into());
            }
            tmp_guard.disarm();
            let cache = self.cache.clone();
            let track_for_save = track.clone();
            let codec_for_save = info.codec.clone();
            tokio::task::spawn_blocking(move || {
                cache.save_offline_track(&track_for_save, dest, &codec_for_save, total_bytes)
            })
            .await
            .map_err(|e| anyhow::anyhow!("Ошибка сохранения офлайн-трека: {e}"))??;
            Ok(())
        }
        .await;

        match result {
            Ok(()) => {
                let cache = self.cache.clone();
                if let Ok(offline_list) =
                    tokio::task::spawn_blocking(move || cache.list_offline_tracks()).await
                {
                    let mut st = self.state.write();
                    st.offline_ids = offline_list.iter().map(|(t, _)| t.id.clone()).collect();
                    st.offline_tracks = offline_list
                        .into_iter()
                        .map(|(t, e)| (t, e.size_bytes))
                        .collect();
                }
                self.emit(CoreNotification::LibraryUpdated);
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
                    let still_valid = st.settings.effective_provider_mode().uses_yandex()
                        && self
                            .client
                            .read()
                            .as_ref()
                            .is_some_and(|current| current.token() == cli.token());
                    if (cfg!(any(target_os = "android", target_os = "ios"))
                        && !st.settings.ynison_enabled)
                        || !still_valid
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
        if self.is_headless_speaker {
            return;
        }
        if let Some(p) = self.cover_map.read().get(&url).cloned() {
            self.maybe_update_current_cover(&url, &p);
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
            let inflight_guard = CoverInflightGuard {
                inflight: me.cover_inflight.clone(),
                url: url.clone(),
            };
            let res = if noctune_cache::is_youtube_media_host(&url) {
                if !me.is_youtube_enabled() {
                    Err(anyhow::anyhow!("YouTube Music отключён"))
                } else {
                    match me.yt.fetch_cover_bytes_routed(&url).await {
                        Ok(bytes) => me.cache.store_cover_bytes(&url, &bytes).await,
                        Err(e) => Err(e),
                    }
                }
            } else {
                me.cache.ensure_cover_cached(&url).await
            };
            drop(inflight_guard);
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

pub(crate) fn parse_lrc_lines(lrc: &str) -> Vec<noctune_api::LyricLine> {
    let mut lines: Vec<noctune_api::LyricLine> = Vec::new();
    for raw_line in lrc.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut rest = trimmed;
        let mut timestamps: Vec<f64> = Vec::new();
        while let Some(after_open) = rest.strip_prefix('[') {
            let Some(close_idx) = after_open.find(']') else {
                break;
            };
            let tag = &after_open[..close_idx];
            if let Some(secs) = parse_lrc_timestamp(tag) {
                timestamps.push(secs);
                rest = after_open[close_idx + 1..].trim_start();
            } else if timestamps.is_empty() {
                // Metadata tag like [ar:...], [ti:...], [al:...] — skip before any timestamp
                rest = after_open[close_idx + 1..].trim_start();
            } else {
                // Preserve bracketed lyric text like [Chorus] once timestamps exist
                break;
            }
        }
        if timestamps.is_empty() {
            continue;
        }
        let text = rest.trim().to_string();
        for time_secs in timestamps {
            lines.push(noctune_api::LyricLine {
                time_secs,
                text: text.clone(),
            });
        }
    }
    lines.sort_by(|a, b| a.time_secs.total_cmp(&b.time_secs));
    lines
}

fn parse_lrc_timestamp(tag: &str) -> Option<f64> {
    let (min_s, sec_s) = tag.trim().split_once(':')?;
    if min_s.is_empty() || !min_s.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let mins: f64 = min_s.parse().ok()?;
    let secs: f64 = sec_s.parse().ok()?;
    if !mins.is_finite() || !secs.is_finite() || secs < 0.0 || secs >= 60.0 {
        return None;
    }
    let total = mins * 60.0 + secs;
    if !total.is_finite() {
        return None;
    }
    Some(total)
}

#[derive(serde::Deserialize)]
struct LrcLibResponse {
    #[serde(rename = "syncedLyrics")]
    synced_lyrics: Option<String>,
    #[serde(rename = "plainLyrics")]
    plain_lyrics: Option<String>,
}

pub(crate) async fn fetch_lrclib_lyrics(
    http: &reqwest::Client,
    track_id: &str,
    title: &str,
    artist: &str,
    duration_secs: Option<u64>,
) -> Option<noctune_api::TrackLyrics> {
    let clean_base = crate::uncensor::base_title(title);
    let track_name = if clean_base.trim().is_empty() {
        title.trim()
    } else {
        clean_base.trim()
    };
    if track_name.is_empty() {
        return None;
    }
    let artist_name = artist.trim();

    let mut params: Vec<(&str, String)> = vec![("track_name", track_name.to_string())];
    if !artist_name.is_empty() {
        params.push(("artist_name", artist_name.to_string()));
    }
    if let Some(dur) = duration_secs.filter(|&d| d > 0) {
        params.push(("duration", dur.to_string()));
    }

    let resp = tokio::time::timeout(
        Duration::from_secs(5),
        http.get("https://lrclib.net/api/get")
            .header(
                reqwest::header::USER_AGENT,
                concat!("Noctune/", env!("CARGO_PKG_VERSION"), " (https://noctune.app)"),
            )
            .query(&params)
            .send(),
    )
    .await
    .ok()?
    .ok()?;

    if !resp.status().is_success() {
        return None;
    }
    let body: LrcLibResponse = resp.json().await.ok()?;

    if let Some(ref synced) = body.synced_lyrics {
        let lines = parse_lrc_lines(synced);
        if !lines.is_empty() {
            return Some(noctune_api::TrackLyrics {
                track_id: track_id.to_string(),
                synced: true,
                lines,
                writers: vec!["LRCLIB".to_string()],
            });
        }
    }

    if let Some(ref plain) = body.plain_lyrics {
        let lines: Vec<noctune_api::LyricLine> = plain
            .lines()
            .map(|l| noctune_api::LyricLine {
                time_secs: 0.0,
                text: l.trim_end().to_string(),
            })
            .collect();
        if lines.iter().any(|l| !l.text.trim().is_empty()) {
            return Some(noctune_api::TrackLyrics {
                track_id: track_id.to_string(),
                synced: false,
                lines,
                writers: vec!["LRCLIB".to_string()],
            });
        }
    }

    None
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

    let extra_more: u32 = if yt.continuation.is_some() { 20 } else { 0 };
    SearchResponse {
        text: query.to_string(),
        tracks: if tracks.is_empty() {
            None
        } else {
            let len = tracks.len() as u32;
            Some(SearchBucket {
                total: len.saturating_add(extra_more),
                per_page: len,
                results: tracks,
            })
        },
        artists: if artists.is_empty() {
            None
        } else {
            let len = artists.len() as u32;
            Some(SearchBucket {
                total: len.saturating_add(extra_more),
                per_page: len,
                results: artists,
            })
        },
        albums: if albums.is_empty() {
            None
        } else {
            let len = albums.len() as u32;
            Some(SearchBucket {
                total: len.saturating_add(extra_more),
                per_page: len,
                results: albums,
            })
        },
        playlists: if playlists.is_empty() {
            None
        } else {
            let len = playlists.len() as u32;
            Some(SearchBucket {
                total: len.saturating_add(extra_more),
                per_page: len,
                results: playlists,
            })
        },
        podcasts: None,
    }
}

/// Pre-resolve `yt_video_id -> ym_track_id` canonical links outside any global state lock.
fn resolve_canonical_links_map(
    cache: &noctune_cache::CacheStore,
    yt_video_ids: HashSet<String>,
) -> HashMap<String, String> {
    let mut out = HashMap::with_capacity(yt_video_ids.len());
    for vid in yt_video_ids {
        if let Some(link) = cache.get_canonical_link_for_yt(&vid) {
            out.insert(vid, link.ym_track_id);
        }
    }
    out
}

/// Lock-free canonical pair check using a pre-resolved `yt_video_id -> ym_track_id` map.
fn is_canonical_ym_yt_pair_cached(
    canonical_links: &HashMap<String, String>,
    ym: &Track,
    yt: &Track,
) -> bool {
    if ym.is_youtube() || !yt.is_youtube() {
        return false;
    }
    if let Some(vid) = yt.youtube_video_id()
        && canonical_links.get(vid).map(String::as_str) == Some(ym.id.as_str())
    {
        return true;
    }
    noctune_cache::is_canonical_track_match(
        &ym.artist_names(),
        &ym.display_title(),
        ym.duration_ms,
        None,
        &yt.artist_names(),
        &yt.display_title(),
        yt.duration_ms,
        None,
    )
}

/// Returns `true` when `ym` (a Yandex Music track) and `yt` (a YouTube Music track)
/// refer to the same canonical song — either via a stored `canonical_track_links` entry
/// or via `noctune_cache::is_canonical_track_match` (artist + title + duration within 3s).
fn is_canonical_ym_yt_pair(
    cache: &noctune_cache::CacheStore,
    ym: &Track,
    yt: &Track,
) -> bool {
    if ym.is_youtube() || !yt.is_youtube() {
        return false;
    }
    if let Some(vid) = yt.youtube_video_id()
        && let Some(link) = cache.get_canonical_link_for_yt(vid)
        && link.ym_track_id == ym.id
    {
        return true;
    }
    noctune_cache::is_canonical_track_match(
        &ym.artist_names(),
        &ym.display_title(),
        ym.duration_ms,
        None,
        &yt.artist_names(),
        &yt.display_title(),
        yt.duration_ms,
        None,
    )
}

/// Returns `true` when a Yandex Music track is playable (available, no error, and not marked
/// unavailable or blocked).
fn is_ym_track_playable(t: &Track, unavailable_ids: &HashSet<String>) -> bool {
    t.available && t.error.is_none() && !unavailable_ids.contains(&t.id)
}

/// Collect candidate lookup keys for a track's artist(s) using `canonical_artist_key`
/// so YouTube suffixes (`- Topic`, `VEVO`, `Official`, etc.) and multi-artist credits match.
fn track_artist_keys(t: &Track) -> Vec<String> {
    let mut keys = Vec::new();
    let full = noctune_cache::canonical_artist_key(&t.artist_names());
    if !full.is_empty() {
        keys.push(full);
    }
    for ar in &t.artists {
        let k = noctune_cache::canonical_artist_key(&ar.name);
        if !k.is_empty() && !keys.contains(&k) {
            keys.push(k);
        }
    }
    keys
}

/// Collect title lookup keys including dash-split fragments (e.g. `"Artist - Song"`).
fn track_title_keys(t: &Track) -> Vec<String> {
    let mut keys = Vec::new();
    for raw in [t.title.as_str(), t.display_title().as_str()] {
        let norm = noctune_cache::normalize_match_text(raw);
        if !norm.is_empty() && !keys.contains(&norm) {
            keys.push(norm);
        }
        for sep in [" - ", " — ", " – "] {
            if let Some((left, right)) = raw.split_once(sep) {
                for part in [left, right] {
                    let pn = noctune_cache::normalize_match_text(part);
                    if !pn.is_empty() && !keys.contains(&pn) {
                        keys.push(pn);
                    }
                }
            }
        }
    }
    keys
}

/// Merge Yandex Music and YouTube Music liked tracks for `MusicProviderMode::Hybrid`,
/// keeping every intact YM track first and suppressing YT twins that canonically match it
/// (so "Мне нравится" never shows both `"во снах"` and `"во снах [YT]"`). When a matching
/// YM track is unavailable or blocked, the YT twin replaces it in place so the song remains
/// playable in the list.
///
/// Pure in-memory operation (zero SQLite calls) — pass pre-resolved `canonical_links` map.
/// Returns `(deduplicated_display_tracks, all_liked_ids)` where `all_liked_ids` still
/// contains every liked YM & YT track ID so hearts stay accurate across both providers.
fn dedupe_hybrid_liked_tracks(
    canonical_links: &HashMap<String, String>,
    ym_tracks: Vec<Track>,
    yt_tracks: Vec<Track>,
    unavailable_ym_ids: &HashSet<String>,
) -> (Vec<Track>, HashSet<String>) {
    let mut seen_ids: HashSet<String> = HashSet::with_capacity(ym_tracks.len() + yt_tracks.len());
    let mut liked_ids: HashSet<String> = HashSet::with_capacity(ym_tracks.len() + yt_tracks.len());
    let mut combined: Vec<Track> = Vec::with_capacity(ym_tracks.len() + yt_tracks.len());

    // Fast O(1) indexes over YM tracks for linear-time canonical matching even on huge libraries.
    let mut ym_id_to_idx: HashMap<String, usize> = HashMap::with_capacity(ym_tracks.len());
    let mut ym_by_title: HashMap<String, Vec<usize>> = HashMap::with_capacity(ym_tracks.len());
    let mut ym_by_artist: HashMap<String, Vec<usize>> = HashMap::with_capacity(ym_tracks.len());

    for t in ym_tracks {
        if t.is_youtube() || !seen_ids.insert(t.id.clone()) {
            continue;
        }
        liked_ids.insert(t.id.clone());
        let idx = combined.len();
        ym_id_to_idx.insert(t.id.clone(), idx);
        for key in track_title_keys(&t) {
            ym_by_title.entry(key).or_default().push(idx);
        }
        for key in track_artist_keys(&t) {
            ym_by_artist.entry(key).or_default().push(idx);
        }
        combined.push(t);
    }

    for yt in yt_tracks {
        if !yt.is_youtube() || !seen_ids.insert(yt.id.clone()) {
            continue;
        }
        liked_ids.insert(yt.id.clone());

        // 1. Stored canonical link hit in O(1) (no SQLite call under lock).
        let mut matched_idx: Option<usize> = yt
            .youtube_video_id()
            .and_then(|vid| canonical_links.get(vid))
            .and_then(|ym_id| ym_id_to_idx.get(ym_id).copied());

        // 2. Canonical artist + title + duration match against indexed YM candidates.
        if matched_idx.is_none() {
            let yt_artist = yt.artist_names();
            let yt_title = yt.display_title();
            let yt_dur = yt.duration_ms;
            let title_keys = track_title_keys(&yt);
            let mut artist_keys = track_artist_keys(&yt);
            // Also probe artist keys and stripped titles extracted from `"Artist - Title"` YT titles.
            let mut yt_title_variants: Vec<String> = vec![yt_title.clone()];
            for sep in [" - ", " — ", " – "] {
                if let Some((left, right)) = yt.title.split_once(sep) {
                    for part in [left, right] {
                        let ak = noctune_cache::canonical_artist_key(part);
                        if !ak.is_empty() && !artist_keys.contains(&ak) {
                            artist_keys.push(ak);
                        }
                    }
                    let left_ak = noctune_cache::canonical_artist_key(left);
                    if !left_ak.is_empty() && artist_keys.iter().any(|k| k == &left_ak) {
                        let stripped = right.trim();
                        if !stripped.is_empty()
                            && !yt_title_variants.iter().any(|v| v == stripped)
                        {
                            yt_title_variants.push(stripped.to_string());
                        }
                    }
                }
            }

            let mut candidate_indices: Vec<usize> = Vec::new();
            for tk in &title_keys {
                if let Some(cands) = ym_by_title.get(tk) {
                    for &idx in cands {
                        if !candidate_indices.contains(&idx) {
                            candidate_indices.push(idx);
                        }
                    }
                }
            }
            for ak in &artist_keys {
                if let Some(cands) = ym_by_artist.get(ak) {
                    for &idx in cands {
                        if !candidate_indices.contains(&idx) {
                            candidate_indices.push(idx);
                        }
                    }
                }
            }

            for &idx in &candidate_indices {
                let existing = &combined[idx];
                if !existing.is_youtube()
                    && yt_title_variants.iter().any(|cand_title| {
                        noctune_cache::is_canonical_track_match(
                            &existing.artist_names(),
                            &existing.display_title(),
                            existing.duration_ms,
                            None,
                            &yt_artist,
                            cand_title,
                            yt_dur,
                            None,
                        )
                    })
                {
                    matched_idx = Some(idx);
                    break;
                }
            }
            // If an earlier YT twin already replaced an unavailable YM track at `idx`,
            // check matching against that YT slot so a second YT duplicate is also collapsed.
            if matched_idx.is_none() {
                for &idx in &candidate_indices {
                    let existing = &combined[idx];
                    if existing.is_youtube()
                        && yt_title_variants.iter().any(|cand_title| {
                            noctune_cache::is_canonical_track_match(
                                &existing.artist_names(),
                                &existing.display_title(),
                                existing.duration_ms,
                                None,
                                &yt_artist,
                                cand_title,
                                yt_dur,
                                None,
                            )
                        })
                    {
                        matched_idx = Some(idx);
                        break;
                    }
                }
            }
        }

        if let Some(idx) = matched_idx {
            let slot = &combined[idx];
            if !slot.is_youtube() && !is_ym_track_playable(slot, unavailable_ym_ids) {
                // YM twin is unavailable or blocked — prefer the playable YT track in place.
                combined[idx] = yt;
            }
        } else {
            combined.push(yt);
        }
    }

    (combined, liked_ids)
}

fn album_dedupe_key(a: &Album) -> Option<(String, String)> {
    let norm_title = noctune_cache::normalize_match_text(&a.title);
    if norm_title.is_empty() {
        return None;
    }
    let norm_artist = a
        .artists
        .first()
        .map(|ar| noctune_cache::canonical_artist_key(&ar.name))
        .unwrap_or_default();
    Some((norm_title, norm_artist))
}

/// Merge Yandex Music and YouTube Music liked albums for `MusicProviderMode::Hybrid`,
/// preferring intact YM albums and falling back to YT when the YM album is marked unavailable.
fn dedupe_hybrid_liked_albums(ym_albums: Vec<Album>, yt_albums: Vec<Album>) -> Vec<Album> {
    let mut seen_ids: HashSet<String> = HashSet::with_capacity(ym_albums.len() + yt_albums.len());
    let mut by_key: HashMap<(String, String), usize> = HashMap::with_capacity(ym_albums.len());
    let mut combined: Vec<Album> = Vec::with_capacity(ym_albums.len() + yt_albums.len());

    for a in ym_albums {
        if a.is_youtube() || !seen_ids.insert(a.id.clone()) {
            continue;
        }
        let idx = combined.len();
        if let Some(key) = album_dedupe_key(&a) {
            by_key.entry(key).or_insert(idx);
        }
        combined.push(a);
    }

    for ya in yt_albums {
        if !ya.is_youtube() || !seen_ids.insert(ya.id.clone()) {
            continue;
        }
        if let Some(key) = album_dedupe_key(&ya)
            && let Some(&idx) = by_key.get(&key)
        {
            if !combined[idx].is_youtube() && combined[idx].available == Some(false) {
                combined[idx] = ya;
            }
            continue;
        }
        combined.push(ya);
    }

    combined
}

/// Merge Yandex Music and YouTube Music liked artists for `MusicProviderMode::Hybrid`,
/// deduplicating canonical twins by `canonical_artist_key` (strips `- Topic`, `VEVO`, etc.)
/// while preferring YM entries.
fn dedupe_hybrid_liked_artists(ym_artists: Vec<Artist>, yt_artists: Vec<Artist>) -> Vec<Artist> {
    let mut seen_ids: HashSet<String> = HashSet::with_capacity(ym_artists.len() + yt_artists.len());
    let mut seen_names: HashSet<String> = HashSet::with_capacity(ym_artists.len());
    let mut combined: Vec<Artist> = Vec::with_capacity(ym_artists.len() + yt_artists.len());

    for a in ym_artists {
        if a.is_youtube() || !seen_ids.insert(a.id.clone()) {
            continue;
        }
        let norm = noctune_cache::canonical_artist_key(&a.name);
        if !norm.is_empty() {
            seen_names.insert(norm);
        }
        combined.push(a);
    }

    for ya in yt_artists {
        if !ya.is_youtube() || !seen_ids.insert(ya.id.clone()) {
            continue;
        }
        let norm = noctune_cache::canonical_artist_key(&ya.name);
        if !norm.is_empty() && seen_names.contains(&norm) {
            continue;
        }
        combined.push(ya);
    }

    combined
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

    #[tokio::test]
    async fn mode_switching_preserves_ym_likes_revision_and_filters_yandex_only_cleanly() {
        let (_guard, root) = crate::test_core_lock().await;
        let iso = root.join(format!("mode-iso-persist-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&iso).unwrap();

        let (core, mut rx) = PlayerCore::start_with_options(crate::PlayerCoreOptions {
            bus_suffix: Some("noctune_mode_persist_test".into()),
            enable_tray: false,
            headless_audio: true,
            isolated_dir: Some(iso.clone()),
            ..Default::default()
        })
        .await
        .unwrap();

        // Seed Yandex likes (revision 42), YM playlist, YT likes, YT album/artist/saved playlist, hybrid playlist.
        let ym_track = Track {
            id: "111222".into(),
            title: "Yandex Song".into(),
            available: true,
            ..Default::default()
        };
        let yt_track = crate::ytmusic::yt_track_to_model(&YtTrack {
            video_id: "ytLike1".into(),
            title: "YouTube Song".into(),
            artists: vec![noctune_ytmusic::YtArtistRef {
                browse_id: Some("UCyt1".into()),
                name: "YT Artist".into(),
            }],
            duration_secs: Some(200),
            ..Default::default()
        });
        let ym_pl = Playlist {
            uid: 505,
            kind: 3,
            title: "YM Favorites".into(),
            ..Default::default()
        };
        core.cache
            .save_liked_tracks(42, std::slice::from_ref(&ym_track))
            .unwrap();
        *core.liked_revision.write() = 42;
        core.cache
            .save_playlists(std::slice::from_ref(&ym_pl))
            .unwrap();
        core.cache
            .save_yt_liked_tracks(std::slice::from_ref(&yt_track))
            .unwrap();

        let yt_album = Album {
            id: "yt:MPREb_persist1".into(),
            title: "YT Persisted Album".into(),
            ..Default::default()
        };
        let yt_artist = Artist {
            id: "yt:UC_persist1".into(),
            name: "YT Persisted Artist".into(),
            ..Default::default()
        };
        let yt_saved_pl = Playlist {
            uid: 0,
            kind: noctune_cache::fnv1a_64_nonzero("ytpl:PL_PERSIST_1"),
            title: "Saved YT Mix".into(),
            description: Some("https://music.youtube.com/playlist?list=PL_PERSIST_1".into()),
            ..Default::default()
        };
        core.toggle_like_album(yt_album.clone()).await;
        core.toggle_like_artist(yt_artist.clone()).await;
        core.toggle_like_playlist(yt_saved_pl.clone()).await;

        // Verify persisted in isolated SQLite YT tables
        assert_eq!(core.cache.load_yt_liked_albums().len(), 1);
        assert_eq!(core.cache.load_yt_liked_artists().len(), 1);
        assert_eq!(core.cache.load_yt_saved_playlists().len(), 1);

        // 1. Switch Hybrid -> YoutubeOnly: sync_yt_only_library runs and MUST NOT overwrite YM liked_tracks or revision!
        core.set_provider_mode(noctune_cache::MusicProviderMode::YoutubeOnly)
            .await;
        core.sync_library().await;
        {
            let st = core.state.read();
            assert!(st.liked_tracks.iter().all(Track::is_youtube));
            assert!(st.liked_tracks.iter().any(|t| t.id == "yt:ytLike1"));
            assert!(st.liked_albums.iter().any(|a| a.id == yt_album.id));
            assert!(st.liked_artists.iter().any(|a| a.id == yt_artist.id));
            assert!(st.playlists.iter().any(|p| p.kind == yt_saved_pl.kind));
            assert!(
                !st.playlists.iter().any(|p| p.owner_uid() == 505),
                "YM playlists must be hidden in YoutubeOnly"
            );
        }
        // Toggle another YT like in YoutubeOnly and verify Yandex liked_tracks & revision 42 remain 100% intact on disk!
        let yt_track2 = crate::ytmusic::yt_track_to_model(&YtTrack {
            video_id: "ytLike2".into(),
            title: "YouTube Song 2".into(),
            ..Default::default()
        });
        core.toggle_like_track_local(yt_track2).await;
        let (ym_rev_after, ym_likes_after) = core.cache.load_liked_tracks();
        assert_eq!(ym_rev_after, 42, "Yandex likes_revision must be preserved");
        assert_eq!(ym_likes_after.len(), 1);
        assert_eq!(ym_likes_after[0].id, "111222");

        // 2. Switch YoutubeOnly -> Hybrid: BOTH Yandex and YouTube libraries merge back seamlessly!
        core.set_provider_mode(noctune_cache::MusicProviderMode::Hybrid)
            .await;
        {
            let st = core.state.read();
            assert!(st.liked_ids.contains("111222"));
            assert!(st.liked_ids.contains("yt:ytLike1"));
            assert!(st.liked_ids.contains("yt:ytLike2"));
            assert!(st.playlists.iter().any(|p| p.owner_uid() == 505 && p.kind == 3));
            assert!(st.playlists.iter().any(|p| p.owner_uid() == 0 && p.kind == yt_saved_pl.kind));
            assert!(st.liked_albums.iter().any(|a| a.id == yt_album.id));
            assert!(st.liked_artists.iter().any(|a| a.id == yt_artist.id));
        }

        // 3. Switch Hybrid -> YandexOnly: strips ALL yt: likes/albums/artists and YT/hybrid playlists from RAM
        //    while keeping them safely on disk, and plugs connectivity leak!
        core.set_provider_mode(noctune_cache::MusicProviderMode::YandexOnly)
            .await;
        {
            let st = core.state.read();
            assert!(st.liked_tracks.iter().all(|t| !t.is_youtube()));
            assert!(st.liked_ids.contains("111222"));
            assert!(!st.liked_ids.contains("yt:ytLike1"));
            assert!(st.liked_albums.iter().all(|a| !a.is_youtube()));
            assert!(st.liked_artists.iter().all(|a| !a.is_youtube()));
            assert!(st.playlists.iter().all(|p| !p.is_hybrid_or_youtube()));
            assert!(st.playlists.iter().any(|p| p.owner_uid() == 505 && p.kind == 3));
        }
        // Disk still keeps YT persistence intact for when user re-enables Hybrid/YoutubeOnly!
        assert_eq!(core.cache.load_yt_liked_tracks().len(), 2);
        assert_eq!(core.cache.load_yt_liked_albums().len(), 1);
        assert_eq!(core.cache.load_yt_liked_artists().len(), 1);
        assert_eq!(core.cache.load_yt_saved_playlists().len(), 1);

        // Connectivity check in YandexOnly returns Unavailable immediately without probing network.
        let conn = core.check_yt_connectivity().await;
        assert!(matches!(conn, noctune_ytmusic::YtTransportStatus::Unavailable { .. }));

        // Unlike YT album/artist/playlist in Hybrid and verify SQLite deletion
        core.set_provider_mode(noctune_cache::MusicProviderMode::Hybrid)
            .await;
        core.toggle_like_album(yt_album).await;
        core.toggle_like_artist(yt_artist).await;
        core.toggle_like_playlist(yt_saved_pl).await;
        assert!(core.cache.load_yt_liked_albums().is_empty());
        assert!(core.cache.load_yt_liked_artists().is_empty());
        assert!(core.cache.load_yt_saved_playlists().is_empty());

        // YT artist pagination returns empty has_more == false immediately without calling YM
        while rx.try_recv().is_ok() {}
        core.load_artist_albums_page("yt:UCtest".into(), 1, "year".into())
            .await;
        let mut saw_empty_page = false;
        while let Ok(ev) = rx.try_recv() {
            if let CoreNotification::ArtistAlbumsPageLoaded {
                artist_id,
                pager,
                albums,
                ..
            } = ev
                && artist_id == "yt:UCtest"
            {
                assert!(!pager.has_more());
                assert!(albums.is_empty());
                saw_empty_page = true;
            }
        }
        assert!(saw_empty_page);

        // Search page > 0 in YoutubeOnly without continuation returns empty SearchPageLoaded (NOT "Нет активной сессии")
        core.set_provider_mode(noctune_cache::MusicProviderMode::YoutubeOnly)
            .await;
        while rx.try_recv().is_ok() {}
        core.search_page("synthwave".into(), "track".into(), 1).await;
        let mut saw_page_loaded = false;
        let mut saw_no_session = false;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                CoreNotification::SearchPageLoaded { page: 1, .. } => saw_page_loaded = true,
                CoreNotification::SearchPageFailed(msg) if msg.contains("Нет активной сессии") => {
                    saw_no_session = true;
                }
                _ => {}
            }
        }
        assert!(saw_page_loaded);
        assert!(!saw_no_session);

        let _ = std::fs::remove_dir_all(&iso);
    }

    #[tokio::test]
    async fn deduplicate_playlist_removes_exact_and_canonical_duplicates_on_hybrid_playlist() {
        let (_guard, root) = crate::test_core_lock().await;
        let iso = root.join(format!("dedup-hybrid-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&iso).unwrap();

        let (core, mut rx) = PlayerCore::start_with_options(crate::PlayerCoreOptions {
            bus_suffix: Some("noctune_dedup_hybrid_test".into()),
            enable_tray: false,
            headless_audio: true,
            isolated_dir: Some(iso.clone()),
            ..Default::default()
        })
        .await
        .unwrap();

        let tr1 = Track {
            id: "yt:vidA".into(),
            title: "Nightcall".into(),
            artists: vec![Artist {
                id: "yt:UC1".into(),
                name: "Kavinsky".into(),
                ..Default::default()
            }],
            available: true,
            ..Default::default()
        };
        let tr1_exact_dup = tr1.clone();
        let tr1_canon_dup = Track {
            id: "999111".into(),
            title: "Nightcall (Official Audio)".into(),
            artists: vec![Artist {
                id: "10".into(),
                name: "Kavinsky".into(),
                ..Default::default()
            }],
            available: true,
            ..Default::default()
        };
        let tr2 = Track {
            id: "yt:vidB".into(),
            title: "Midnight City".into(),
            artists: vec![Artist {
                id: "yt:UC2".into(),
                name: "M83".into(),
                ..Default::default()
            }],
            available: true,
            ..Default::default()
        };

        let saved = core
            .cache
            .save_hybrid_playlist(&HybridPlaylistRecord {
                id: "hybrid:dedup-test".into(),
                kind: 0,
                title: "Dedup Mix".into(),
                description: None,
                cover_url: None,
                source_yt_playlist_id: None,
                tracks: vec![tr1, tr1_exact_dup, tr1_canon_dup, tr2],
                updated_at: 100,
            })
            .unwrap();
        let kind = saved.kind;
        core.upsert_hybrid_playlist_in_state(&saved.to_playlist());

        while rx.try_recv().is_ok() {}
        core.deduplicate_playlist(kind).await;

        let after = core.cache.get_hybrid_playlist_by_kind(kind).unwrap();
        assert_eq!(after.tracks.len(), 2);
        assert_eq!(after.tracks[0].id, "yt:vidA");
        assert_eq!(after.tracks[1].id, "yt:vidB");

        let mut saw_loaded = false;
        let mut saw_toast = false;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                CoreNotification::PlaylistLoaded(pl) if pl.kind == kind && pl.tracks.len() == 2 => {
                    saw_loaded = true;
                }
                CoreNotification::Toast(msg) if msg.contains("2") => {
                    saw_toast = true;
                }
                _ => {}
            }
        }
        assert!(saw_loaded);
        assert!(saw_toast);

        let _ = std::fs::remove_dir_all(&iso);
    }

    #[test]
    fn parse_lrc_lines_parses_synced_timestamps_and_skips_metadata() {
        let lrc = "[ti:Test]\n[ar:Artist]\n[00:12.50]First line\n[01:02.25][02:00.00]Chorus\n";
        let parsed = parse_lrc_lines(lrc);
        assert_eq!(parsed.len(), 3);
        assert!((parsed[0].time_secs - 12.5).abs() < 1e-4);
        assert_eq!(parsed[0].text, "First line");
        assert!((parsed[1].time_secs - 62.25).abs() < 1e-4);
        assert_eq!(parsed[1].text, "Chorus");
        assert!((parsed[2].time_secs - 120.0).abs() < 1e-4);
        assert_eq!(parsed[2].text, "Chorus");
    }

    #[tokio::test]
    async fn provider_mode_and_client_never_deadlock_while_state_write_lock_held() {
        let iso = std::env::temp_dir().join(format!(
            "noctune-lockfree-mode-{}",
            uuid::Uuid::new_v4()
        ));
        let _ = std::fs::create_dir_all(&iso);
        let opts = crate::PlayerCoreOptions {
            isolated_dir: Some(iso.clone()),
            headless_audio: true,
            enable_tray: false,
            ..Default::default()
        };
        let (core, _rx) = PlayerCore::start_with_options(opts)
            .await
            .expect("start isolated PlayerCore");

        // Regression test for startup Ynison self-deadlock: calling provider_mode(),
        // is_youtube_only(), is_youtube_enabled(), and client() while holding `state.write()`
        // MUST be lock-free and never block.
        {
            let _guard = core.state.write();
            assert_eq!(core.provider_mode(), noctune_cache::MusicProviderMode::Hybrid);
            assert!(!core.is_youtube_only());
            assert!(core.is_youtube_enabled());
            assert!(core.client().is_none());
        }

        core.set_provider_mode(noctune_cache::MusicProviderMode::YoutubeOnly)
            .await;
        {
            let _guard = core.state.write();
            assert_eq!(
                core.provider_mode(),
                noctune_cache::MusicProviderMode::YoutubeOnly
            );
            assert!(core.is_youtube_only());
            assert!(core.is_youtube_enabled());
            assert!(core.client().is_none());
        }

        core.set_provider_mode(noctune_cache::MusicProviderMode::YandexOnly)
            .await;
        {
            let _guard = core.state.write();
            assert_eq!(
                core.provider_mode(),
                noctune_cache::MusicProviderMode::YandexOnly
            );
            assert!(!core.is_youtube_only());
            assert!(!core.is_youtube_enabled());
        }

        core.shutdown_gracefully().await;
        let _ = std::fs::remove_dir_all(&iso);
    }

    #[test]
    fn dedupe_hybrid_liked_tracks_collapses_canonical_ym_and_yt_twins() {
        let links = HashMap::new();
        let ym_vo_snah = Track {
            id: "123456".into(),
            title: "во снах".into(),
            artists: vec![Artist {
                id: "99".into(),
                name: "тринадцать карат".into(),
                ..Default::default()
            }],
            duration_ms: 120_000,
            available: true,
            ..Default::default()
        };
        let yt_vo_snah = Track {
            id: "yt:voSnahVid01".into(),
            title: "во снах".into(),
            artists: vec![Artist {
                id: "yt:UC13karat".into(),
                name: "тринадцать карат".into(),
                ..Default::default()
            }],
            duration_ms: 121_000,
            available: true,
            ..Default::default()
        };
        let yt_exclusive = Track {
            id: "yt:onlyOnYt99".into(),
            title: "Уникальный трек с YouTube".into(),
            artists: vec![Artist {
                id: "yt:UCindie".into(),
                name: "Инди Артист".into(),
                ..Default::default()
            }],
            duration_ms: 185_000,
            available: true,
            ..Default::default()
        };

        let unusable = HashSet::new();
        let (merged, liked_ids) = dedupe_hybrid_liked_tracks(
            &links,
            vec![ym_vo_snah.clone()],
            vec![yt_vo_snah.clone(), yt_exclusive.clone()],
            &unusable,
        );

        // Only the intact YM version of "во снах" + the YT-only exclusive should appear in the list.
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].id, "123456");
        assert_eq!(merged[1].id, "yt:onlyOnYt99");
        // All three IDs remain in liked_ids so heart states stay accurate.
        assert!(liked_ids.contains("123456"));
        assert!(liked_ids.contains("yt:voSnahVid01"));
        assert!(liked_ids.contains("yt:onlyOnYt99"));
    }

    #[test]
    fn dedupe_hybrid_liked_tracks_handles_topic_suffix_and_dash_title() {
        let links = HashMap::new();
        let ym = Track {
            id: "123456".into(),
            title: "во снах".into(),
            artists: vec![Artist {
                id: "99".into(),
                name: "тринадцать карат".into(),
                ..Default::default()
            }],
            duration_ms: 120_000,
            available: true,
            ..Default::default()
        };
        let yt_topic_dash = Track {
            id: "yt:voSnahTopic".into(),
            title: "тринадцать карат - во снах".into(),
            artists: vec![Artist {
                id: "yt:UC13karat".into(),
                name: "тринадцать карат - Topic".into(),
                ..Default::default()
            }],
            duration_ms: 121_000,
            available: true,
            ..Default::default()
        };
        let (merged, liked_ids) = dedupe_hybrid_liked_tracks(
            &links,
            vec![ym],
            vec![yt_topic_dash],
            &HashSet::new(),
        );
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].id, "123456");
        assert!(liked_ids.contains("123456"));
        assert!(liked_ids.contains("yt:voSnahTopic"));
    }

    #[test]
    fn dedupe_hybrid_liked_tracks_prefers_yt_when_ym_is_unavailable_or_blocked() {
        let links = HashMap::new();
        let ym_unavail = Track {
            id: "111".into(),
            title: "во снах".into(),
            artists: vec![Artist {
                id: "99".into(),
                name: "тринадцать карат".into(),
                ..Default::default()
            }],
            duration_ms: 120_000,
            available: false,
            ..Default::default()
        };
        let yt_vo_snah = Track {
            id: "yt:voSnahPlay".into(),
            title: "во снах".into(),
            artists: vec![Artist {
                id: "yt:UC13karat".into(),
                name: "тринадцать карат".into(),
                ..Default::default()
            }],
            duration_ms: 121_000,
            available: true,
            ..Default::default()
        };
        let yt_vo_snah_dup = Track {
            id: "yt:voSnahDup2".into(),
            title: "во снах".into(),
            artists: vec![Artist {
                id: "yt:UC13karat".into(),
                name: "тринадцать карат".into(),
                ..Default::default()
            }],
            duration_ms: 120_500,
            available: true,
            ..Default::default()
        };

        let (merged, liked_ids) = dedupe_hybrid_liked_tracks(
            &links,
            vec![ym_unavail],
            vec![yt_vo_snah, yt_vo_snah_dup],
            &HashSet::new(),
        );
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].id, "yt:voSnahPlay");
        assert!(liked_ids.contains("111"));
        assert!(liked_ids.contains("yt:voSnahPlay"));
        assert!(liked_ids.contains("yt:voSnahDup2"));

        // Also prefer YT when YM track has `available: true` but is in `unavailable_ym_ids` (e.g. blocked).
        let ym_blocked = Track {
            id: "222".into(),
            title: "Трек".into(),
            artists: vec![Artist {
                id: "7".into(),
                name: "Артист".into(),
                ..Default::default()
            }],
            duration_ms: 180_000,
            available: true,
            ..Default::default()
        };
        let yt_twin = Track {
            id: "yt:twin222".into(),
            title: "Трек".into(),
            artists: vec![Artist {
                id: "yt:UC7".into(),
                name: "Артист".into(),
                ..Default::default()
            }],
            duration_ms: 181_000,
            available: true,
            ..Default::default()
        };
        let mut blocked = HashSet::new();
        blocked.insert("222".to_string());
        let (merged2, ids2) =
            dedupe_hybrid_liked_tracks(&links, vec![ym_blocked], vec![yt_twin], &blocked);
        assert_eq!(merged2.len(), 1);
        assert_eq!(merged2[0].id, "yt:twin222");
        assert!(ids2.contains("222") && ids2.contains("yt:twin222"));
    }

    #[test]
    fn dedupe_hybrid_liked_tracks_keeps_distinct_duration_remix() {
        let links = HashMap::new();
        let ym_orig = Track {
            id: "555".into(),
            title: "во снах".into(),
            artists: vec![Artist {
                id: "99".into(),
                name: "тринадцать карат".into(),
                ..Default::default()
            }],
            duration_ms: 120_000,
            available: true,
            ..Default::default()
        };
        let yt_slowed = Track {
            id: "yt:slowedVer".into(),
            title: "во снах (slowed + reverb)".into(),
            artists: vec![Artist {
                id: "yt:UC13karat".into(),
                name: "тринадцать карат".into(),
                ..Default::default()
            }],
            duration_ms: 152_000,
            available: true,
            ..Default::default()
        };

        let (merged, _) = dedupe_hybrid_liked_tracks(
            &links,
            vec![ym_orig],
            vec![yt_slowed],
            &HashSet::new(),
        );
        assert_eq!(
            merged.len(),
            2,
            "Distinct remix with >3s duration difference must not be hidden"
        );
    }

    #[test]
    fn dedupe_hybrid_liked_albums_and_artists_collapse_twins_and_keep_distinct() {
        let ym_alb = Album {
            id: "100".into(),
            title: "13 причин почему".into(),
            artists: vec![Artist {
                id: "1".into(),
                name: "тринадцать карат".into(),
                ..Default::default()
            }],
            available: Some(true),
            ..Default::default()
        };
        let yt_alb_dup = Album {
            id: "yt:MPREb_dup".into(),
            title: "13 причин почему".into(),
            artists: vec![Artist {
                id: "yt:UC1".into(),
                name: "тринадцать карат - Topic".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let yt_alb_other_artist = Album {
            id: "yt:MPREb_other".into(),
            title: "13 причин почему".into(),
            artists: vec![Artist {
                id: "yt:UC2".into(),
                name: "Другой Артист".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let ym_alb_dead = Album {
            id: "101".into(),
            title: "Удалённый".into(),
            artists: vec![Artist {
                id: "1".into(),
                name: "тринадцать карат".into(),
                ..Default::default()
            }],
            available: Some(false),
            ..Default::default()
        };
        let yt_alb_dead_twin = Album {
            id: "yt:MPREb_live".into(),
            title: "Удалённый".into(),
            artists: vec![Artist {
                id: "yt:UC1".into(),
                name: "тринадцать карат".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let albums = dedupe_hybrid_liked_albums(
            vec![ym_alb, ym_alb_dead],
            vec![yt_alb_dup, yt_alb_other_artist, yt_alb_dead_twin],
        );
        assert_eq!(albums.len(), 3);
        assert_eq!(albums[0].id, "100");
        assert_eq!(albums[1].id, "yt:MPREb_live");
        assert_eq!(albums[2].id, "yt:MPREb_other");

        let artists = dedupe_hybrid_liked_artists(
            vec![Artist {
                id: "1".into(),
                name: "тринадцать карат".into(),
                ..Default::default()
            }],
            vec![
                Artist {
                    id: "yt:UC1".into(),
                    name: "Тринадцать Карат - Topic".into(),
                    ..Default::default()
                },
                Artist {
                    id: "yt:UC9".into(),
                    name: "Only YT Artist".into(),
                    ..Default::default()
                },
            ],
        );
        assert_eq!(artists.len(), 2);
        assert_eq!(artists[0].id, "1");
        assert_eq!(artists[1].id, "yt:UC9");
    }

    #[tokio::test]
    async fn hybrid_mode_dedups_and_preserves_yt_liked_tracks_on_disk_across_switches() {
        let iso = std::env::temp_dir().join(format!(
            "noctune-hybrid-dedupe-switch-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&iso).unwrap();
        let (core, _rx) = PlayerCore::start_with_options(crate::PlayerCoreOptions {
            isolated_dir: Some(iso.clone()),
            headless_audio: true,
            enable_tray: false,
            bus_suffix: Some("noctune_hybrid_dedupe_test".into()),
            ..Default::default()
        })
        .await
        .unwrap();

        let ym_vo_snah = Track {
            id: "123456".into(),
            title: "во снах".into(),
            artists: vec![Artist {
                id: "99".into(),
                name: "тринадцать карат".into(),
                ..Default::default()
            }],
            duration_ms: 120_000,
            available: true,
            ..Default::default()
        };
        let yt_vo_snah = Track {
            id: "yt:voSnahSwitch".into(),
            title: "во снах".into(),
            artists: vec![Artist {
                id: "yt:UC13karat".into(),
                name: "тринадцать карат".into(),
                ..Default::default()
            }],
            duration_ms: 121_000,
            available: true,
            ..Default::default()
        };
        core.cache
            .save_liked_tracks(10, std::slice::from_ref(&ym_vo_snah))
            .unwrap();
        core.cache
            .save_yt_liked_tracks(std::slice::from_ref(&yt_vo_snah))
            .unwrap();

        core.set_provider_mode(noctune_cache::MusicProviderMode::Hybrid)
            .await;
        {
            let st = core.state.read();
            assert_eq!(st.liked_tracks.len(), 1);
            assert_eq!(st.liked_tracks[0].id, "123456");
            assert!(st.liked_ids.contains("123456"));
            assert!(st.liked_ids.contains("yt:voSnahSwitch"));
        }

        // Switching to YoutubeOnly must surface the untouched YT track from disk.
        core.set_provider_mode(noctune_cache::MusicProviderMode::YoutubeOnly)
            .await;
        {
            let st = core.state.read();
            assert_eq!(st.liked_tracks.len(), 1);
            assert_eq!(st.liked_tracks[0].id, "yt:voSnahSwitch");
        }
        assert_eq!(core.cache.load_yt_liked_tracks().len(), 1);
        assert_eq!(core.cache.load_yt_liked_tracks()[0].id, "yt:voSnahSwitch");

        // Switching back to Hybrid deduplicates again while keeping both IDs.
        core.set_provider_mode(noctune_cache::MusicProviderMode::Hybrid)
            .await;
        {
            let st = core.state.read();
            assert_eq!(st.liked_tracks.len(), 1);
            assert_eq!(st.liked_tracks[0].id, "123456");
            assert!(st.liked_ids.contains("123456"));
            assert!(st.liked_ids.contains("yt:voSnahSwitch"));
        }

        core.shutdown_gracefully().await;
        let _ = std::fs::remove_dir_all(&iso);
    }

    #[tokio::test]
    async fn restored_synthetic_likes_and_manifest_are_isolated_from_youtube_only() {
        let (_guard, root) = crate::test_core_lock().await;
        let iso = root.join(format!("fc-iso-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&iso).unwrap();

        let (core, _rx) = PlayerCore::start(Some("noctune_fc_iso_test"), false)
            .await
            .unwrap();

        let manifest_json = r#"{
            "sources": [{
                "tracksStorages": [{
                    "urlTemplate": "cdn.example/tracks/%%",
                    "trackIds": [{ "id": 600000000000001, "durationMs": 180000 }]
                }],
                "tracks": {
                    "600000000000001": {
                        "title": "Restored Secret",
                        "artists": [{ "id": 10, "name": "Test Artist" }],
                        "durationMs": 180000
                    }
                },
                "albums": {
                    "2000000001": {
                        "title": "Restored LP",
                        "artists": [{ "id": 10, "name": "Test Artist" }],
                        "volumes": [[600000000000001]]
                    }
                }
            }]
        }"#;
        let manifest_path = iso.join("list_v2.json");
        std::fs::write(&manifest_path, manifest_json).unwrap();

        {
            let mut st = core.state.write();
            st.settings.modules.prefer_original_tracks = true;
            st.settings.modules.uncensor_manifest_urls =
                vec![manifest_path.display().to_string()];
            st.settings.provider_mode = Some(noctune_cache::MusicProviderMode::Hybrid);
        }
        core.reload_uncensor_manifests(false).await;
        assert!(core.active_uncensor_manifest().is_some());
        assert_eq!(core.state.read().uncensor_manifest_albums_count, 1);

        let synth_track = Track {
            id: "600000000000001".into(),
            title: "Restored Secret".into(),
            available: true,
            duration_ms: 180_000,
            ..Default::default()
        };
        let synth_album = Album {
            id: "2000000001".into(),
            title: "Restored LP".into(),
            available: Some(true),
            ..Default::default()
        };

        // Like synthetic track & album without any Yandex session
        core.toggle_like_track_local(synth_track.clone()).await;
        core.toggle_like_album(synth_album.clone()).await;
        assert!(core.state.read().liked_ids.contains(&synth_track.id));
        assert!(core.state.read().liked_albums.iter().any(|a| a.id == synth_album.id));
        assert_eq!(core.cache.load_restored_liked_tracks().len(), 1);
        assert_eq!(core.cache.load_restored_liked_albums().len(), 1);

        // Dislike and undo-dislike synthetic track locally
        core.dislike_track(synth_track.clone()).await;
        assert!(core.state.read().disliked_ids.contains(&synth_track.id));
        assert!(!core.state.read().liked_ids.contains(&synth_track.id));
        assert!(core.cache.load_restored_liked_tracks().is_empty());

        core.undo_dislike_track(synth_track.clone(), true).await;
        assert!(!core.state.read().disliked_ids.contains(&synth_track.id));
        assert!(core.state.read().liked_ids.contains(&synth_track.id));
        assert_eq!(core.cache.load_restored_liked_tracks().len(), 1);

        // Search merge works in Hybrid
        let mut resp = SearchResponse {
            text: "restored secret".into(),
            ..Default::default()
        };
        core.merge_manifest_into_search_response("restored secret", "all", &mut resp);
        assert_eq!(
            resp.tracks.as_ref().map(|b| b.results.len()).unwrap_or(0),
            1
        );

        // Switching to YoutubeOnly MUST strictly isolate manifest + restored likes + albums
        core.set_provider_mode(noctune_cache::MusicProviderMode::YoutubeOnly)
            .await;
        assert!(core.active_uncensor_manifest().is_none());
        assert!(!core.state.read().liked_ids.contains(&synth_track.id));
        assert!(!core.state.read().liked_tracks.iter().any(|t| t.id == synth_track.id));
        assert!(!core.state.read().liked_albums.iter().any(|a| a.id == synth_album.id));

        let mut yt_resp = SearchResponse {
            text: "restored secret".into(),
            ..Default::default()
        };
        core.merge_manifest_into_search_response("restored secret", "all", &mut yt_resp);
        assert!(yt_resp.tracks.is_none());

        // Switching back to YandexOnly restores them cleanly
        core.set_provider_mode(noctune_cache::MusicProviderMode::YandexOnly)
            .await;
        assert!(core.active_uncensor_manifest().is_some());
        assert!(core.state.read().liked_ids.contains(&synth_track.id));
        assert!(core.state.read().liked_albums.iter().any(|a| a.id == synth_album.id));

        // Synthetic album resolves directly without YM API session
        let alb = core.fetch_resolved_ym_album("2000000001").await.unwrap();
        assert_eq!(alb.title, "Restored LP");
        assert_eq!(alb.all_tracks().len(), 1);

        core.shutdown_gracefully().await;
        let _ = std::fs::remove_dir_all(&iso);
    }

    #[tokio::test]
    async fn hybrid_like_yt_track_reports_honest_yt_only_toast_and_promotes_cleanly() {
        let (_guard, _root) = crate::test_core_lock().await;
        let iso = std::env::temp_dir().join(format!(
            "noctune-primary-sub-like-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&iso).unwrap();
        let (core, mut rx) = PlayerCore::start_with_options(crate::PlayerCoreOptions {
            bus_suffix: Some("noctune_primary_sub_test".into()),
            enable_tray: false,
            isolated_dir: Some(iso.clone()),
            headless_audio: true,
            ..Default::default()
        })
        .await
        .expect("start core");
        core.set_provider_mode(noctune_cache::MusicProviderMode::Hybrid)
            .await;

        let yt_track = Track::from_youtube(
            "pSubTestVid9",
            "Unique Sub Track".to_string(),
            vec![Artist {
                id: "yt:art:sub".into(),
                name: "Sub Artist".into(),
                ..Default::default()
            }],
            None,
            213_000,
            None,
            false,
        );
        core.toggle_like_track_local(yt_track.clone()).await;
        assert!(core.state.read().liked_ids.contains(&yt_track.id));
        assert_eq!(core.cache.load_yt_liked_tracks().len(), 1);

        let mut saw_yt_only_toast = false;
        while let Ok(ev) = rx.try_recv() {
            if let CoreNotification::Toast(msg) = ev
                && msg == "Добавлено только в YT · в ЯМ не найден"
            {
                saw_yt_only_toast = true;
            }
        }
        assert!(
            saw_yt_only_toast,
            "Hybrid YT-only like must emit honest toast"
        );

        let ym_track = Track {
            id: "777888999".into(),
            title: "Unique Sub Track".into(),
            duration_ms: 213_000,
            available: true,
            artists: vec![Artist {
                id: "123".into(),
                name: "Sub Artist".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        core.finish_promote_yt_to_ym_like(&yt_track, "pSubTestVid9", &ym_track, Some(55));
        assert!(core.state.read().liked_ids.contains(&ym_track.id));
        assert!(!core.state.read().liked_ids.contains(&yt_track.id));
        assert!(core.cache.load_yt_liked_tracks().is_empty());
        assert_eq!(
            core.cache.load_liked_tracks(),
            (55, vec![ym_track.clone()]),
            "promoting YT track to YM must persist updated YM likes and revision to SQLite immediately"
        );
        assert_eq!(
            core.cache
                .get_canonical_link_for_yt("pSubTestVid9")
                .map(|l| l.ym_track_id),
            Some("777888999".to_string())
        );

        // Removing the YM track from state and persisting updates SQLite cache immediately so restart cannot resurrect it.
        {
            let mut st = core.state.write();
            st.liked_ids.remove(&ym_track.id);
            st.liked_tracks.retain(|t| t.id != ym_track.id);
        }
        core.persist_ym_liked_tracks_cache(Some(56));
        assert_eq!(core.cache.load_liked_tracks(), (56, vec![]));

        core.shutdown_gracefully().await;
        let _ = std::fs::remove_dir_all(&iso);
    }
}
