use crate::media_sync::repeat_to_wire;
use crate::{updater, CoreNotification, PlayerCore};
use std::sync::Arc;
use noctune_api::AudioQuality;
use noctune_audio::{
    AudioCommand, EqSettings,
};
use noctune_cache::{AppSettings, RepeatMode};
use noctune_connect_proto::{QueueDelta, QueueDeltaOp, RemotePlaybackCmd};

fn clamp_finite(val: f32, default: f32, min: f32, max: f32) -> f32 {
    if val.is_finite() {
        val.clamp(min, max)
    } else {
        default
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_sync_yt_lan_gateway(
    yt: &Arc<crate::ytmusic::YtService>,
    connect: &crate::connect::ConnectEngine,
    provider_mode_gen: &Arc<std::sync::atomic::AtomicU64>,
    yt_enabled_atomic: &Arc<std::sync::atomic::AtomicBool>,
    notify_tx: &tokio::sync::mpsc::UnboundedSender<CoreNotification>,
    mode_gen: u64,
    enabled: bool,
    port: u16,
    egress_proxy: Option<String>,
    group_key: Option<[u8; 32]>,
) {
    match yt
        .start_or_update_lan_gateway(enabled, port, egress_proxy, group_key)
        .await
    {
        Ok(_) => {
            if provider_mode_gen.load(std::sync::atomic::Ordering::Acquire) != mode_gen
                && !yt_enabled_atomic.load(std::sync::atomic::Ordering::Acquire)
            {
                yt.stop_lan_gateway().await;
            }
            let desired = yt.gateway_info(connect.device_kind());
            connect.set_local_yt_gateway(desired);
        }
        Err(err) => {
            if provider_mode_gen.load(std::sync::atomic::Ordering::Acquire) != mode_gen {
                return;
            }
            tracing::warn!("Failed starting/updating YT LAN gateway: {err:#}");
            let _ = notify_tx.send(CoreNotification::Toast(format!(
                "Не удалось запустить LAN-шлюз YT: {err}"
            )));
        }
    }
}

impl PlayerCore {
    pub fn set_repeat(self: &Arc<Self>, mode: RepeatMode) {
        self.record_user_action();
        if self.playback_target().is_remote() {
            self.send_remote_cmd(RemotePlaybackCmd::SetRepeat {
                repeat: repeat_to_wire(mode),
            });
            return;
        }
        self.set_repeat_local(mode);
    }

    pub(crate) fn set_repeat_local(self: &Arc<Self>, mode: RepeatMode) {
        let delta_opt = {
            let mut st = self.state.write();
            st.ensure_queue_item_ids_sync();
            let base_rev = st.queue_revision;
            st.repeat = mode;
            st.settings.repeat = mode;
            st.queue_revision = st.queue_revision.wrapping_add(1);
            let new_rev = st.queue_revision;
            self.save_settings_if_persistent(&st.settings);
            let active_item_id = st.active_queue_item_id();
            (new_rev > base_rev).then_some(QueueDelta {
                base_rev,
                new_rev,
                active_item_id,
                op: QueueDeltaOp::SetRepeat {
                    repeat: repeat_to_wire(mode),
                },
            })
        };
        if let Some(delta) = delta_opt {
            self.publish_connect_queue_delta(delta);
        }
        self.publish_connect_state();
        // Immediately drop any stale preloaded track (e.g. Track-repeat self-preload!)
        // and asynchronously preload the real next track + update MPRIS LoopStatus.
        self.clear_preload_sync();
        let me = self.clone();
        self.rt_handle.spawn(async move {
            me.maybe_preload_next().await;
            me.push_mpris_now().await;
        });
    }

    pub fn set_quality(self: &Arc<Self>, q: AudioQuality) {
        if self.locked_quality.is_some() {
            return;
        }
        {
            let mut st = self.state.write();
            st.settings.quality = q;
            self.save_settings_if_persistent(&st.settings);
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        self.mark_sync_dirty();
        // Drop any preloaded next track and supersede lookahead prefetch so the new tier applies immediately.
        self.prefetch_gen
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        self.clear_preload_sync();
        let me = self.clone();
        self.rt_handle.spawn(async move {
            me.maybe_preload_next().await;
            me.spawn_lookahead_prefetch(false);
        });
    }

    pub fn set_adaptive_quality(self: &Arc<Self>, enabled: bool) {
        if self.locked_quality.is_some() {
            return;
        }
        {
            let mut st = self.state.write();
            st.settings.adaptive_quality = enabled;
            self.save_settings_if_persistent(&st.settings);
        }
        self.prefetch_gen
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        self.clear_preload_sync();
        let me = self.clone();
        self.rt_handle.spawn(async move {
            me.maybe_preload_next().await;
            me.spawn_lookahead_prefetch(false);
        });
    }

    pub fn set_normalization(&self, enabled: bool) {
        self.audio.send(AudioCommand::SetNormalization(enabled));
        {
            let mut st = self.state.write();
            st.settings.normalization = enabled;
            self.save_settings_if_persistent(&st.settings);
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        self.mark_sync_dirty();
    }

    pub fn set_crossfade(&self, secs: f32) {
        let s = clamp_finite(secs, 0.0, 0.0, 10.0);
        self.audio.send(AudioCommand::SetCrossfadeSecs(s));
        {
            let mut st = self.state.write();
            st.settings.crossfade_secs = s;
            self.save_settings_if_persistent(&st.settings);
        }
        self.mark_sync_dirty();
    }

    /// Apply a drag preview without writing settings on every pointer event.
    pub fn preview_mobile_eq(&self, eq: EqSettings) {
        self.audio.send(AudioCommand::SetEq(eq.clone()));
        self.state.write().settings.eq = eq;
    }

    pub fn set_eq(&self, eq: EqSettings) {
        self.audio.send(AudioCommand::SetEq(eq.clone()));
        {
            let mut st = self.state.write();
            st.settings.eq = eq;
            self.save_settings_if_persistent(&st.settings);
        }
        self.mark_sync_dirty();
    }

    pub fn set_minimize_to_tray(&self, v: bool) {
        let mut st = self.state.write();
        st.settings.minimize_to_tray = v;
        self.save_settings_if_persistent(&st.settings);
    }

    pub fn set_macos_menubar_widget(&self, v: bool) {
        {
            let mut st = self.state.write();
            st.settings.macos_menubar_widget = v;
            self.save_settings_if_persistent(&st.settings);
        }
        self.os_media.set_menubar_widget_enabled(v);
    }

    pub fn set_ynison_enabled(&self, v: bool) {
        let mut st = self.state.write();
        st.settings.ynison_enabled = v;
        self.save_settings_if_persistent(&st.settings);
    }

    pub fn set_discord_rpc_enabled(&self, v: bool) {
        {
            let mut st = self.state.write();
            st.settings.discord_rpc_enabled = v;
            self.save_settings_if_persistent(&st.settings);
        }
        self.discord.set_enabled(v);
    }

    /// Mutate and persist `AppSettings` (pins, custom renames, folders, wave presets) atomically.
    pub fn mutate_settings(&self, f: impl FnOnce(&mut AppSettings)) {
        {
            let mut st = self.state.write();
            f(&mut st.settings);
            self.sync_provider_atomics_from(&st.settings);
            self.save_settings_if_persistent(&st.settings);
        }
        self.sync_audio_spectrum_needed();
        self.sync_yt_service_from_settings();
        self.mark_sync_dirty();
        self.sync_mobile_browse_tree();
        self.emit(CoreNotification::LibraryUpdated);
    }

    /// Check for a newer Noctune release. Returns `true` when the caller should retry soon
    /// (transient network/API error or a newer release whose platform asset is still building).
    pub async fn check_for_updates(self: &Arc<Self>, silent: bool) -> bool {
        match updater::check_for_update().await {
            Ok(updater::UpdateCheckOutcome::Available(info)) => {
                self.emit(CoreNotification::UpdateAvailable(info));
                false
            }
            Ok(updater::UpdateCheckOutcome::UpToDate) => {
                if !silent {
                    self.emit(CoreNotification::UpdateUpToDate);
                }
                false
            }
            Ok(updater::UpdateCheckOutcome::PendingPlatformAsset { version }) => {
                if !silent {
                    self.emit(CoreNotification::UpdatePendingBuild(version));
                } else {
                    tracing::info!(
                        "Release v{version} exists on GitHub, but asset for this OS is not ready yet"
                    );
                }
                true
            }
            Err(e) => {
                if !silent {
                    self.emit(CoreNotification::UpdateFailed(e.to_string()));
                } else {
                    tracing::warn!("Silent update check failed: {e:#}");
                }
                true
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

    pub fn set_desktop_fps(&self, fps: u16) {
        let mut st = self.state.write();
        st.settings.desktop_fps = fps;
        self.save_settings_if_persistent(&st.settings);
    }

    pub fn set_scrollbar(&self, enabled: bool) {
        let mut st = self.state.write();
        st.settings.show_scrollbar = enabled;
        self.save_settings_if_persistent(&st.settings);
    }

    pub fn set_beta_updates_enabled(&self, enabled: bool) {
        let mut st = self.state.write();
        st.settings.beta_updates_enabled = enabled;
        self.save_settings_if_persistent(&st.settings);
    }

    pub fn acknowledge_release(&self, version: &str) {
        let mut st = self.state.write();
        st.settings.last_seen_release = version.to_owned();
        self.save_settings_if_persistent(&st.settings);
    }

    pub fn set_ui_layout(&self, ui_scale: f32, sidebar_width: f32, right_panel_width: f32) {
        let mut st = self.state.write();
        st.settings.ui_scale = clamp_finite(ui_scale, 1.0, 0.75, 1.50);
        st.settings.sidebar_width = clamp_finite(sidebar_width, 274.0, 190.0, 440.0);
        st.settings.right_panel_width = clamp_finite(right_panel_width, 302.0, 240.0, 540.0);
        self.save_settings_if_persistent(&st.settings);
    }

    pub fn set_theme(&self, accent: String, bg: String) {
        {
            let mut st = self.state.write();
            st.settings.theme_accent = accent;
            st.settings.theme_bg = bg;
            self.save_settings_if_persistent(&st.settings);
        }
        self.mark_sync_dirty();
    }

    pub fn set_wave_options(
        self: &Arc<Self>,
        ai_reduced: bool,
        incognito: bool,
        allow_explicit: bool,
        child_safe: bool,
    ) {
        let (need_refresh, delta_opt, queue_changed) = {
            let mut st = self.state.write();
            let tightened = (!allow_explicit && st.settings.wave_allow_explicit)
                || (child_safe && !st.settings.wave_child_safe)
                || (ai_reduced && !st.settings.wave_ai_reduced);
            st.settings.wave_ai_reduced = ai_reduced;
            st.settings.wave_incognito = incognito;
            st.settings.wave_allow_explicit = allow_explicit;
            st.settings.wave_child_safe = child_safe;
            st.wave_ai_reduced = ai_reduced;
            st.wave_incognito = incognito;
            st.wave_allow_explicit = allow_explicit;
            st.wave_child_safe = child_safe;
            self.save_settings_if_persistent(&st.settings);
            if st.wave_active && tightened {
                st.ensure_queue_item_ids_sync();
                let start = st.queue_index.saturating_add(1).min(st.queue.len());
                let before = st.queue.len();
                let filter_explicit = !allow_explicit || child_safe;
                let removed_ids: Vec<u64> = if start < st.queue.len() && filter_explicit {
                    st.queue[start..]
                        .iter()
                        .zip(st.queue_item_ids[start..].iter())
                        .filter_map(|(t, &qid)| t.is_explicit().then_some(qid))
                        .collect()
                } else {
                    Vec::new()
                };
                if start < st.queue.len() {
                    st.drain_filter_queue_tail(start, |t| {
                        if filter_explicit {
                            !t.is_explicit()
                        } else {
                            true
                        }
                    });
                }
                let changed = st.queue.len() != before;
                let delta = if changed {
                    let base_rev = st.queue_revision;
                    st.queue_revision = st.queue_revision.wrapping_add(1);
                    let new_rev = st.queue_revision;
                    let active_item_id = st.active_queue_item_id();
                    (!removed_ids.is_empty() && new_rev > base_rev).then_some(QueueDelta {
                        base_rev,
                        new_rev,
                        active_item_id,
                        op: QueueDeltaOp::Remove {
                            item_ids: removed_ids,
                        },
                    })
                } else {
                    None
                };
                (true, delta, changed)
            } else {
                (false, None, false)
            }
        };
        self.mark_sync_dirty();
        if queue_changed {
            if let Some(delta) = delta_opt {
                self.publish_connect_queue_delta(delta);
            }
            self.publish_connect_state();
            self.emit(CoreNotification::LibraryUpdated);
        }
        if need_refresh {
            self.clear_preload_sync();
            let me = self.clone();
            self.rt_handle.spawn(async move {
                me.maybe_refill_rotor_bg();
                me.maybe_preload_next().await;
            });
        }
    }

    // ─────────────────────────── YouTube Music Settings ───────────────────────────

    pub(crate) fn sync_yt_service_from_settings(&self) {
        let yt_cfg = {
            let st = self.state.read();
            self.sync_provider_atomics_from(&st.settings);
            st.settings.yt_music.clone()
        };
        if let Err(err) = self
            .yt
            .apply_settings(&yt_cfg, self.yt_proxy_override.as_deref(), None)
        {
            tracing::warn!("Failed applying YouTube Music settings: {err:#}");
        }
        let (status, text) = if self.is_youtube_enabled() {
            let s = self.yt.status();
            let t = s.ui_label();
            (s, t)
        } else {
            (
                noctune_ytmusic::YtTransportStatus::Unavailable {
                    reason: "YouTube Music отключён".to_string(),
                },
                "YT: отключён".to_string(),
            )
        };
        {
            let mut st = self.state.write();
            st.yt_transport_status = status.clone();
            st.yt_transport_status_text = text.clone();
        }
        self.emit(CoreNotification::YtStatusUpdated { status, text });
    }

    fn yt_lan_gateway_params(&self) -> (bool, u16, Option<String>, Option<[u8; 32]>) {
        let yt_enabled = self.is_youtube_enabled();
        let (enabled, port, egress_proxy) = {
            let st = self.state.read();
            let enabled = if !yt_enabled || cfg!(any(target_os = "android", target_os = "ios")) {
                false
            } else {
                self.yt_lan_gateway_override
                    .unwrap_or(st.settings.yt_music.lan_gateway_host_enabled)
            };
            let port = self
                .yt_lan_gateway_port_override
                .unwrap_or(st.settings.yt_music.lan_gateway_port);
            let proxy = self.yt_proxy_override.clone().or_else(|| {
                let p = st.settings.yt_music.proxy_url.trim();
                (!p.is_empty()).then(|| p.to_string())
            });
            (enabled, port, proxy)
        };
        let group_key = self.yt.group_key();
        (enabled, port, egress_proxy, group_key)
    }

    pub async fn sync_yt_lan_gateway(&self) {
        let mode_gen = self
            .provider_mode_gen
            .load(std::sync::atomic::Ordering::Acquire);
        let (enabled, port, egress_proxy, group_key) = self.yt_lan_gateway_params();
        run_sync_yt_lan_gateway(
            &self.yt,
            &self.connect,
            &self.provider_mode_gen,
            &self.yt_enabled_atomic,
            &self.notify_tx,
            mode_gen,
            enabled,
            port,
            egress_proxy,
            group_key,
        )
        .await;
    }

    pub async fn check_yt_connectivity(&self) -> noctune_ytmusic::YtTransportStatus {
        let mode_gen = self
            .provider_mode_gen
            .load(std::sync::atomic::Ordering::Acquire);
        if !self.is_youtube_enabled() {
            let status = noctune_ytmusic::YtTransportStatus::Unavailable {
                reason: "YouTube Music отключён".to_string(),
            };
            let text = "YT: отключён".to_string();
            {
                let mut st = self.state.write();
                st.yt_transport_status = status.clone();
                st.yt_transport_status_text = text.clone();
            }
            self.emit(CoreNotification::YtStatusUpdated {
                status: status.clone(),
                text,
            });
            return status;
        }
        self.yt.bump_network_generation();
        let status = self.yt.check_connectivity().await;
        if self
            .provider_mode_gen
            .load(std::sync::atomic::Ordering::Acquire)
            != mode_gen
            || !self.is_youtube_enabled()
        {
            return noctune_ytmusic::YtTransportStatus::Unavailable {
                reason: "YouTube Music отключён".to_string(),
            };
        }
        let text = status.ui_label();
        {
            let mut st = self.state.write();
            st.yt_transport_status = status.clone();
            st.yt_transport_status_text = text.clone();
        }
        self.emit(CoreNotification::YtStatusUpdated {
            status: status.clone(),
            text,
        });
        status
    }

    /// Synchronously switch `MusicProviderMode` (updating settings, bumping `provider_mode_gen`,
    /// filtering in-memory library state for the new mode) and spawn the async transition
    /// (landing/library reload, YT gateway toggle, or YM auth restore).
    /// Prefer this from UI callers so the UI state cannot snap back before the async task runs.
    pub fn switch_provider_mode(self: &Arc<Self>, mode: noctune_cache::MusicProviderMode) {
        let prev = self.provider_mode();
        let mode_gen = self
            .provider_mode_gen
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1;
        *self.yt_wave_state.write() = crate::YtWaveSessionState::default();
        self.yt_search_continuations.write().clear();
        {
            let mut st = self.state.write();
            st.settings.set_provider_mode(mode);
            self.sync_provider_atomics_from(&st.settings);
            self.save_settings_if_persistent(&st.settings);
        }
        self.filter_state_for_provider_mode(mode);
        let me = self.clone();
        self.rt_handle.spawn(async move {
            me.set_provider_mode_transition(prev, mode, mode_gen).await;
        });
    }

    pub async fn set_provider_mode(
        self: &Arc<Self>,
        mode: noctune_cache::MusicProviderMode,
    ) {
        let prev = self.provider_mode();
        let mode_gen = self
            .provider_mode_gen
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1;
        *self.yt_wave_state.write() = crate::YtWaveSessionState::default();
        self.yt_search_continuations.write().clear();
        {
            let mut st = self.state.write();
            st.settings.set_provider_mode(mode);
            self.sync_provider_atomics_from(&st.settings);
            self.save_settings_if_persistent(&st.settings);
        }
        self.filter_state_for_provider_mode(mode);
        self.set_provider_mode_transition(prev, mode, mode_gen).await;
    }

    pub(crate) async fn set_provider_mode_transition(
        self: &Arc<Self>,
        prev: noctune_cache::MusicProviderMode,
        mode: noctune_cache::MusicProviderMode,
        mode_gen: u64,
    ) {
        if self
            .provider_mode_gen
            .load(std::sync::atomic::Ordering::Acquire)
            != mode_gen
        {
            return;
        }
        self.sync_yt_service_from_settings();
        self.clear_preload_sync();
        self.mark_sync_dirty();
        self.sync_mobile_browse_tree();
        self.emit(CoreNotification::ProviderModeChanged(mode));

        if self
            .provider_mode_gen
            .load(std::sync::atomic::Ordering::Acquire)
            != mode_gen
        {
            return;
        }

        if mode.uses_youtube() {
            let me = self.clone();
            self.rt_handle.spawn(async move {
                if me
                    .provider_mode_gen
                    .load(std::sync::atomic::Ordering::Acquire)
                    != mode_gen
                {
                    return;
                }
                me.sync_yt_lan_gateway().await;
                if me
                    .provider_mode_gen
                    .load(std::sync::atomic::Ordering::Acquire)
                    != mode_gen
                {
                    return;
                }
                me.check_yt_connectivity().await;
            });
        } else {
            self.yt.stop_lan_gateway().await;
            if self
                .provider_mode_gen
                .load(std::sync::atomic::Ordering::Acquire)
                != mode_gen
            {
                return;
            }
            self.sync_local_yt_gateway_presence();
        }

        if self
            .provider_mode_gen
            .load(std::sync::atomic::Ordering::Acquire)
            != mode_gen
        {
            return;
        }

        if mode.is_youtube_only() {
            *self.rotor.write() = None;
            self.emit(CoreNotification::LibraryUpdated);
            let me_l = self.clone();
            self.rt_handle.spawn(async move {
                me_l.load_landing().await;
            });
            let me_s = self.clone();
            self.rt_handle.spawn(async move {
                me_s.sync_library().await;
            });
            return;
        }

        // Switching to YandexOnly or Hybrid
        if self.client.read().is_some() {
            if let Some(acc) = self.state.read().account.clone() {
                self.emit(CoreNotification::AuthReady(acc));
            }
            self.emit(CoreNotification::LibraryUpdated);
            if prev.is_youtube_only() {
                let me_l = self.clone();
                self.rt_handle.spawn(async move {
                    me_l.load_landing().await;
                });
                let me_s = self.clone();
                self.rt_handle.spawn(async move {
                    me_s.sync_library().await;
                });
            } else if prev != mode {
                let me_s = self.clone();
                self.rt_handle.spawn(async move {
                    me_s.sync_library().await;
                });
            }
        } else {
            // Try seamlessly restoring saved Yandex session; if none exists, open Yandex login.
            match self.try_restore_saved_auth().await {
                Ok(Some(_)) => {}
                Ok(None) => {
                    if self
                        .provider_mode_gen
                        .load(std::sync::atomic::Ordering::Acquire)
                        == mode_gen
                    {
                        self.emit(CoreNotification::AuthRequired(None));
                    }
                }
                Err(e) => {
                    if self
                        .provider_mode_gen
                        .load(std::sync::atomic::Ordering::Acquire)
                        == mode_gen
                    {
                        self.emit(CoreNotification::AuthRequired(Some(e.to_string())));
                    }
                }
            }
        }
    }

    pub async fn enter_youtube_only_mode(self: &Arc<Self>) {
        self.set_provider_mode(noctune_cache::MusicProviderMode::YoutubeOnly)
            .await;
    }

    pub fn set_yt_enabled(self: &Arc<Self>, enabled: bool) {
        let prev = self.provider_mode();
        let next = if enabled {
            if prev.is_yandex_only() {
                noctune_cache::MusicProviderMode::Hybrid
            } else {
                prev
            }
        } else {
            noctune_cache::MusicProviderMode::YandexOnly
        };
        let mode_gen = self
            .provider_mode_gen
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1;
        *self.yt_wave_state.write() = crate::YtWaveSessionState::default();
        self.yt_search_continuations.write().clear();
        {
            let mut st = self.state.write();
            st.settings.set_provider_mode(next);
            self.sync_provider_atomics_from(&st.settings);
            self.save_settings_if_persistent(&st.settings);
        }
        self.filter_state_for_provider_mode(next);
        let me = self.clone();
        self.rt_handle.spawn(async move {
            me.set_provider_mode_transition(prev, next, mode_gen).await;
        });
    }

    pub fn set_yt_proxy(self: &Arc<Self>, proxy_url: String) {
        let trimmed = proxy_url.trim();
        let normalized = if trimmed.is_empty() {
            String::new()
        } else {
            match noctune_ytmusic::normalize_yt_proxy_url(trimmed) {
                Ok(n) => n,
                Err(e) => {
                    self.emit(CoreNotification::Toast(format!(
                        "Некорректный адрес прокси YT: {e}"
                    )));
                    return;
                }
            }
        };
        {
            let mut st = self.state.write();
            st.settings.yt_music.proxy_url = normalized;
            self.save_settings_if_persistent(&st.settings);
        }
        self.sync_yt_service_from_settings();
        self.yt.bump_network_generation();
        self.yt.clear_stream_cache();
        self.emit(CoreNotification::LibraryUpdated);
        if self.is_youtube_enabled() {
            let me = self.clone();
            self.rt_handle.spawn(async move {
                me.sync_yt_lan_gateway().await;
                me.check_yt_connectivity().await;
            });
        }
    }

    pub fn set_yt_use_lan_gateway(self: &Arc<Self>, enabled: bool) {
        {
            let mut st = self.state.write();
            st.settings.yt_music.use_lan_gateway = enabled;
            self.save_settings_if_persistent(&st.settings);
        }
        self.sync_yt_service_from_settings();
        self.mark_sync_dirty();
        self.emit(CoreNotification::LibraryUpdated);
        if self.is_youtube_enabled() {
            let me = self.clone();
            self.rt_handle.spawn(async move {
                me.check_yt_connectivity().await;
            });
        }
    }

    pub fn set_yt_lan_gateway_host(self: &Arc<Self>, enabled: bool, port: u16) {
        let effective_enabled =
            !cfg!(any(target_os = "android", target_os = "ios")) && enabled;
        let effective_port = if port == 0 {
            noctune_ytmusic::YT_GATEWAY_DEFAULT_PORT
        } else {
            port
        };
        {
            let mut st = self.state.write();
            st.settings.yt_music.lan_gateway_host_enabled = effective_enabled;
            st.settings.yt_music.lan_gateway_port = effective_port;
            self.save_settings_if_persistent(&st.settings);
        }
        self.emit(CoreNotification::LibraryUpdated);
        if self.is_youtube_enabled() {
            let me = self.clone();
            self.rt_handle.spawn(async move {
                me.sync_yt_lan_gateway().await;
            });
        }
    }

    pub fn set_yt_auto_fallback(&self, enabled: bool) {
        {
            let mut st = self.state.write();
            st.settings.yt_music.auto_fallback = enabled;
            self.save_settings_if_persistent(&st.settings);
        }
        self.clear_preload_sync();
        self.mark_sync_dirty();
        self.emit(CoreNotification::LibraryUpdated);
    }

    pub fn set_yt_auto_uncensor(&self, enabled: bool) {
        {
            let mut st = self.state.write();
            st.settings.yt_music.auto_uncensor = enabled;
            self.save_settings_if_persistent(&st.settings);
        }
        self.clear_preload_sync();
        self.mark_sync_dirty();
        self.emit(CoreNotification::LibraryUpdated);
    }

    pub fn set_yt_unified_search(&self, enabled: bool) {
        {
            let mut st = self.state.write();
            st.settings.yt_music.unified_search = enabled;
            self.save_settings_if_persistent(&st.settings);
        }
        self.mark_sync_dirty();
        self.emit(CoreNotification::LibraryUpdated);
    }

    pub fn set_yt_super_wave_percent(&self, percent: u8) {
        let clamped = percent.min(100);
        {
            let mut st = self.state.write();
            st.settings.yt_music.super_wave_yt_percent = clamped;
            self.save_settings_if_persistent(&st.settings);
        }
        self.mark_sync_dirty();
        self.emit(CoreNotification::LibraryUpdated);
    }

    pub fn set_yt_dlp_fallback(&self, enabled: bool) {
        let effective = !cfg!(any(target_os = "android", target_os = "ios")) && enabled;
        {
            let mut st = self.state.write();
            st.settings.yt_music.yt_dlp_fallback = effective;
            st.settings.yt_music.yt_dlp_fallback_explicit = true;
            self.save_settings_if_persistent(&st.settings);
        }
        self.sync_yt_service_from_settings();
        self.emit(CoreNotification::LibraryUpdated);
    }

    pub fn import_yt_cookies(
        self: &Arc<Self>,
        cookie_header: String,
        oauth_token: Option<String>,
    ) {
        let clean_cookie = cookie_header.trim().to_string();
        let clean_oauth = oauth_token
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        {
            let mut st = self.state.write();
            st.settings.yt_music.cookie_header = clean_cookie;
            st.settings.yt_music.oauth_token = clean_oauth;
            st.settings.yt_music.account_name.clear();
            st.settings.yt_music.account_handle.clear();
            st.settings.yt_music.account_avatar_url.clear();
            st.settings.yt_music.account_is_premium = false;
            st.settings.yt_music.auth_updated_at = chrono::Utc::now().timestamp();
            self.sync_provider_atomics_from(&st.settings);
            self.save_settings_if_persistent(&st.settings);
        }
        self.mark_sync_dirty();
        self.sync_yt_service_from_settings();
        self.yt.bump_network_generation();
        self.yt.clear_stream_cache();
        self.maybe_spawn_yt_auth_sync();
        self.emit(CoreNotification::LibraryUpdated);
        self.emit(CoreNotification::Toast(
            "Данные аккаунта YouTube Music сохранены".into(),
        ));
        if self.is_youtube_only() {
            let me = Arc::clone(self);
            self.rt_handle.spawn(async move {
                me.load_landing().await;
                me.sync_library().await;
            });
        }
    }

    pub fn yt_apply_authenticated_session(
        &self,
        cookie_header: String,
        oauth_token: Option<String>,
        info: &noctune_ytmusic::YtAccountInfo,
    ) {
        let clean_cookie = cookie_header.trim().to_string();
        let clean_oauth = oauth_token
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let mut switched_to_hybrid = false;
        {
            let mut st = self.state.write();
            if st.settings.effective_provider_mode().is_yandex_only() {
                st.settings.set_provider_mode(noctune_cache::MusicProviderMode::Hybrid);
                switched_to_hybrid = true;
            } else {
                st.settings.yt_music.enabled = true;
            }
            st.settings.yt_music.cookie_header = clean_cookie;
            st.settings.yt_music.oauth_token = clean_oauth;
            st.settings.yt_music.account_name = info.name.clone();
            st.settings.yt_music.account_handle = info.handle.clone().unwrap_or_default();
            st.settings.yt_music.account_avatar_url = info.avatar_url.clone().unwrap_or_default();
            st.settings.yt_music.account_is_premium = info.is_premium;
            st.settings.yt_music.auth_updated_at = chrono::Utc::now().timestamp();
            self.sync_provider_atomics_from(&st.settings);
            self.save_settings_if_persistent(&st.settings);
        }
        let switched_mode_gen = if switched_to_hybrid {
            let mode_gen = self
                .provider_mode_gen
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
                + 1;
            *self.yt_wave_state.write() = crate::YtWaveSessionState::default();
            self.yt_search_continuations.write().clear();
            self.filter_state_for_provider_mode(noctune_cache::MusicProviderMode::Hybrid);
            self.clear_preload_sync();
            Some(mode_gen)
        } else {
            None
        };
        self.mark_sync_dirty();
        self.sync_yt_service_from_settings();
        self.yt.bump_network_generation();
        self.yt.clear_stream_cache();
        let yt_warm = self.yt.clone();
        self.rt_handle.spawn(async move {
            yt_warm.warm_native_tv_player().await;
        });
        if let Some(mode_gen) = switched_mode_gen {
            self.sync_mobile_browse_tree();
            self.emit(CoreNotification::ProviderModeChanged(
                noctune_cache::MusicProviderMode::Hybrid,
            ));
            let (enabled, port, egress_proxy, group_key) = self.yt_lan_gateway_params();
            let yt = self.yt.clone();
            let connect = self.connect.clone();
            let provider_mode_gen = self.provider_mode_gen.clone();
            let yt_enabled_atomic = self.yt_enabled_atomic.clone();
            let notify_tx = self.notify_tx.clone();
            self.rt_handle.spawn(async move {
                if provider_mode_gen.load(std::sync::atomic::Ordering::Acquire) != mode_gen {
                    return;
                }
                run_sync_yt_lan_gateway(
                    &yt,
                    &connect,
                    &provider_mode_gen,
                    &yt_enabled_atomic,
                    &notify_tx,
                    mode_gen,
                    enabled,
                    port,
                    egress_proxy,
                    group_key,
                )
                .await;
            });
        }
        self.emit(CoreNotification::LibraryUpdated);
    }

    /// Persist rotated YouTube session cookies (e.g. `__Secure-1PSIDTS`, `SIDCC`) returned by
    /// `yt-dlp` without disrupting active HTTP pools or stream caches.
    pub(crate) fn apply_rotated_yt_cookie(&self, merged_cookie: String) {
        let clean = merged_cookie.trim().to_string();
        if clean.is_empty() {
            return;
        }
        let oauth = {
            let mut st = self.state.write();
            if st.settings.yt_music.cookie_header == clean {
                return;
            }
            st.settings.yt_music.cookie_header = clean.clone();
            st.settings.yt_music.auth_updated_at = chrono::Utc::now().timestamp();
            self.save_settings_if_persistent(&st.settings);
            st.settings.yt_music.oauth_token.clone()
        };
        self.yt.update_cookie_header_in_place(&clean, &oauth);
        self.mark_sync_dirty();
    }

    /// Silently attempt to re-extract a valid YouTube Music session from installed desktop
    /// browsers when Google rejects or revokes the stored cookie jar. Rate-limited to once
    /// per 60 seconds and disabled under `isolated_storage` test runs.
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    pub(crate) async fn try_auto_refresh_yt_cookies_from_browser(&self) -> bool {
        if self.isolated_storage {
            return false;
        }
        let mut last_attempt = self.yt_browser_refresh_lock.lock().await;
        if last_attempt
            .is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(60))
        {
            return false;
        }

        let (current_cookie, expected_handle, proxy_url) = {
            let st = self.state.read();
            let raw_proxy = st.settings.yt_music.proxy_url.trim().to_string();
            let normalized_proxy = if raw_proxy.is_empty() {
                None
            } else {
                noctune_ytmusic::normalize_yt_proxy_url(&raw_proxy).ok()
            };
            (
                st.settings.yt_music.cookie_header.trim().to_string(),
                st.settings.yt_music.account_handle.trim().to_string(),
                normalized_proxy,
            )
        };

        let installed = noctune_ytmusic::detect_installed_browsers();
        let gecko: Vec<noctune_ytmusic::BrowserKind> = installed
            .iter()
            .filter(|b| b.kind.is_gecko())
            .map(|b| b.kind)
            .collect();
        let chromium: Vec<noctune_ytmusic::BrowserKind> = installed
            .iter()
            .filter(|b| !b.kind.is_gecko())
            .map(|b| b.kind)
            .collect();

        // Check fast native Gecko SQLite profiles first (~5 ms); only probe Chromium via yt-dlp
        // if no valid fresh Gecko session was found — except when `expected_handle` is set and
        // Gecko did not match it, in which case we keep searching Chromium for the exact account.
        let mut fallback_valid: Option<(
            noctune_ytmusic::BrowserCookieCandidate,
            noctune_ytmusic::YtAccountInfo,
        )> = None;
        let mut exact_match: Option<(
            noctune_ytmusic::BrowserCookieCandidate,
            noctune_ytmusic::YtAccountInfo,
        )> = None;

        for phase in [gecko, chromium] {
            if phase.is_empty() {
                continue;
            }

            for browser_kind in phase {
                let candidates = noctune_ytmusic::extract_browser_candidates(
                    Some(browser_kind),
                    proxy_url.as_deref(),
                )
                .await;
                for cand in candidates {
                    let cand_cookie = cand.cookie_header.trim();
                    if cand_cookie.is_empty() || cand_cookie == current_cookie {
                        continue;
                    }
                    let auth = noctune_ytmusic::YtCookieAuth::from_cookie_str(cand_cookie);
                    if let Ok(info) = self.yt.client().get_account_info_with_auth(&auth).await {
                        let matches_handle = !expected_handle.is_empty()
                            && info
                                .handle
                                .as_deref()
                                .is_some_and(|h| h.eq_ignore_ascii_case(&expected_handle));
                        if matches_handle {
                            exact_match = Some((cand, info));
                            break;
                        }
                        if fallback_valid.is_none() {
                            fallback_valid = Some((cand, info));
                        }
                    }
                }
                if exact_match.is_some() {
                    break;
                }
            }

            if exact_match.is_some() {
                break;
            }
            if expected_handle.is_empty() && fallback_valid.is_some() {
                break;
            }
        }

        if let Some((cand, info)) = exact_match.or(fallback_valid) {
            let label = cand.browser.label();
            let same_account = !expected_handle.is_empty()
                && info
                    .handle
                    .as_deref()
                    .is_some_and(|h| h.eq_ignore_ascii_case(&expected_handle));
            if same_account {
                // Rotating SIDTS/SIDCC refresh for the same account: update in-place without
                // wiping pre-warmed stream URLs or resetting the native InnerTube cooldown!
                self.apply_rotated_yt_cookie(cand.cookie_header);
            } else {
                self.yt_apply_authenticated_session(cand.cookie_header, None, &info);
                self.emit(CoreNotification::Toast(format!(
                    "Сессия YouTube Music обновлена автоматически ({label})"
                )));
            }
            *last_attempt = Some(std::time::Instant::now());
            return true;
        }

        *last_attempt = Some(std::time::Instant::now());
        false
    }

    #[cfg(any(target_os = "android", target_os = "ios"))]
    pub(crate) async fn try_auto_refresh_yt_cookies_from_browser(&self) -> bool {
        false
    }

    pub async fn yt_login_from_browser(
        self: &Arc<Self>,
        browser: Option<noctune_ytmusic::BrowserKind>,
    ) -> std::result::Result<noctune_ytmusic::YtAccountInfo, String> {
        let proxy_url = {
            let st = self.state.read();
            let raw = st.settings.yt_music.proxy_url.trim().to_string();
            if raw.is_empty() {
                None
            } else {
                noctune_ytmusic::normalize_yt_proxy_url(&raw).ok()
            }
        };

        let candidates =
            noctune_ytmusic::extract_browser_candidates(browser, proxy_url.as_deref()).await;
        if candidates.is_empty() {
            let msg = match browser {
                Some(b) if !b.is_gecko() => format!(
                    "Не удалось извлечь сессию YouTube из {}. Убедись, что выполнен вход на music.youtube.com (для Chromium-браузеров также может потребоваться yt-dlp).",
                    b.label()
                ),
                Some(b) => format!(
                    "В {} не найдена активная сессия YouTube. Открой music.youtube.com в браузере, войди в Google и нажми кнопку снова.",
                    b.label()
                ),
                None => "В установленных браузерах не найдена сессия YouTube. Открой music.youtube.com, войди в Google и попробуй снова.".to_string(),
            };
            self.emit(CoreNotification::Toast(msg.clone()));
            return Err(msg);
        }

        let mut last_network_err: Option<String> = None;
        for cand in candidates {
            let auth = noctune_ytmusic::YtCookieAuth::from_cookie_str(&cand.cookie_header);
            match self.yt.client().get_account_info_with_auth(&auth).await {
                Ok(info) => {
                    self.yt_apply_authenticated_session(cand.cookie_header, None, &info);
                    self.maybe_spawn_yt_auth_sync();
                    if self.is_youtube_only() {
                        let me = Arc::clone(self);
                        self.rt_handle.spawn(async move {
                            me.load_landing().await;
                            me.sync_library().await;
                        });
                    }
                    let badge = if info.is_premium { " (Premium)" } else { "" };
                    self.emit(CoreNotification::Toast(format!(
                        "YouTube Music: вход через {} — {}{badge}",
                        cand.browser.label(),
                        info.name
                    )));
                    return Ok(info);
                }
                Err(noctune_ytmusic::YtMusicError::Unauthorized(_)) => {
                    continue;
                }
                Err(e) => {
                    last_network_err = Some(e.to_string());
                }
            }
        }

        let msg = if let Some(net_err) = last_network_err {
            format!(
                "Нет связи с music.youtube.com ({net_err}). Проверь SOCKS5 прокси или LAN-шлюз."
            )
        } else {
            "Найденные в браузере профили YouTube не авторизованы. Открой music.youtube.com, войди в Google и повтори вход.".to_string()
        };
        self.emit(CoreNotification::Toast(msg.clone()));
        Err(msg)
    }

    pub async fn yt_login_with_input(
        self: &Arc<Self>,
        raw: String,
    ) -> std::result::Result<noctune_ytmusic::YtAccountInfo, String> {
        let Some(parsed) = noctune_ytmusic::parse_flexible_yt_auth(&raw) else {
            let msg = "Не удалось распознать данные входа (поддерживаются QR-код переноса, Copy as cURL, заголовки DevTools, cookies.txt или Cookie)".to_string();
            self.emit(CoreNotification::Toast(msg.clone()));
            return Err(msg);
        };

        let mut auth = noctune_ytmusic::YtCookieAuth::from_cookie_str(&parsed.cookie_header);
        if let Some(ref tok) = parsed.oauth_token {
            auth = auth.with_oauth_bearer(tok.clone());
        }
        if !auth.is_authenticated() {
            let msg = "В переданных данных нет токена или cookie YouTube Music".to_string();
            self.emit(CoreNotification::Toast(msg.clone()));
            return Err(msg);
        }

        match self.yt.client().get_account_info_with_auth(&auth).await {
            Ok(info) => {
                self.yt_apply_authenticated_session(
                    parsed.cookie_header,
                    parsed.oauth_token,
                    &info,
                );
                self.maybe_spawn_yt_auth_sync();
                if self.is_youtube_only() {
                    let me = Arc::clone(self);
                    self.rt_handle.spawn(async move {
                        me.load_landing().await;
                        me.sync_library().await;
                    });
                }
                let badge = if info.is_premium { " (Premium)" } else { "" };
                self.emit(CoreNotification::Toast(format!(
                    "YouTube Music: вошли как {}{badge}",
                    info.name
                )));
                Ok(info)
            }
            Err(noctune_ytmusic::YtMusicError::Unauthorized(e)) => {
                let msg = format!("Сессия отклонена YouTube: {e}");
                self.emit(CoreNotification::Toast(msg.clone()));
                Err(msg)
            }
            Err(e) => {
                let msg = format!(
                    "Не удалось проверить аккаунт YouTube ({e}). Проверь прокси или LAN-шлюз."
                );
                self.emit(CoreNotification::Toast(msg.clone()));
                Err(msg)
            }
        }
    }

    pub async fn yt_verify_account(
        self: &Arc<Self>,
    ) -> std::result::Result<noctune_ytmusic::YtAccountInfo, String> {
        match self.yt.client().get_account_info().await {
            Ok(info) => {
                {
                    let mut st = self.state.write();
                    st.settings.yt_music.account_name = info.name.clone();
                    st.settings.yt_music.account_handle = info.handle.clone().unwrap_or_default();
                    st.settings.yt_music.account_avatar_url =
                        info.avatar_url.clone().unwrap_or_default();
                    st.settings.yt_music.account_is_premium = info.is_premium;
                    self.save_settings_if_persistent(&st.settings);
                }
                self.emit(CoreNotification::LibraryUpdated);
                self.emit(CoreNotification::Toast(format!(
                    "Сессия YouTube Music активна: {}",
                    info.name
                )));
                Ok(info)
            }
            Err(e) => {
                let msg = format!("Проверка аккаунта YouTube: {e}");
                self.emit(CoreNotification::Toast(msg.clone()));
                Err(msg)
            }
        }
    }

    pub fn yt_auth_qr_uri(&self) -> std::result::Result<String, String> {
        let cookie = self.state.read().settings.yt_music.cookie_header.clone();
        noctune_ytmusic::encode_yt_auth_qr_uri(&cookie).map_err(|e| e.to_string())
    }

    fn maybe_spawn_yt_auth_sync(self: &Arc<Self>) {
        let cfg = self.cloud_sync_config();
        if cfg.is_configured() && cfg.auto_sync && cfg.sync_yt_auth {
            let core = Arc::clone(self);
            self.rt_handle.spawn(async move {
                core.run_cloud_sync(true).await;
            });
        }
    }

    pub fn clear_yt_cookies(self: &Arc<Self>) {
        {
            let mut st = self.state.write();
            st.settings.yt_music.cookie_header.clear();
            st.settings.yt_music.oauth_token.clear();
            st.settings.yt_music.account_name.clear();
            st.settings.yt_music.account_handle.clear();
            st.settings.yt_music.account_avatar_url.clear();
            st.settings.yt_music.account_is_premium = false;
            st.settings.yt_music.auth_updated_at = chrono::Utc::now().timestamp();
            self.sync_provider_atomics_from(&st.settings);
            self.save_settings_if_persistent(&st.settings);
        }
        self.mark_sync_dirty();
        self.sync_yt_service_from_settings();
        self.yt.bump_network_generation();
        self.yt.clear_stream_cache();
        self.emit(CoreNotification::LibraryUpdated);
        self.emit(CoreNotification::Toast(
            "Выход из аккаунта YouTube Music выполнен".into(),
        ));
        if self.is_youtube_only() {
            let me = Arc::clone(self);
            self.rt_handle.spawn(async move {
                me.load_landing().await;
                me.sync_library().await;
            });
        }
    }
}
