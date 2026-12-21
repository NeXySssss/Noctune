use crate::media_sync::repeat_to_wire;
use crate::{updater, CoreNotification, PlayerCore};
use std::sync::Arc;
use noctune_api::AudioQuality;
use noctune_audio::{
    AudioCommand, EqSettings,
};
use noctune_cache::{AppSettings, RepeatMode};
use noctune_connect_proto::{QueueDelta, QueueDeltaOp, RemotePlaybackCmd};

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

    /// Apply a drag preview without writing settings on every pointer event.
    pub fn preview_mobile_eq(&self, eq: EqSettings) {
        self.audio.send(AudioCommand::SetEq(eq.clone()));
        self.state.write().settings.eq = eq;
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

    pub fn set_macos_menubar_widget(&self, v: bool) {
        {
            let mut st = self.state.write();
            st.settings.macos_menubar_widget = v;
            let _ = st.settings.save();
        }
        self.os_media.set_menubar_widget_enabled(v);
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
        self.sync_audio_spectrum_needed();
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

    pub fn set_wave_options(
        self: &Arc<Self>,
        ai_reduced: bool,
        incognito: bool,
        allow_explicit: bool,
        child_safe: bool,
    ) {
        let need_refresh = {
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
            let _ = st.settings.save();
            if st.wave_active && tightened {
                let start = (st.queue_index + 1).min(st.queue.len());
                let before = st.queue.len();
                if start < st.queue.len() {
                    st.drain_filter_queue_tail(start, |t| {
                        if !allow_explicit || child_safe {
                            !t.is_explicit()
                        } else {
                            true
                        }
                    });
                }
                if st.queue.len() != before {
                    st.queue_revision = st.queue_revision.wrapping_add(1);
                }
                true
            } else {
                false
            }
        };
        if need_refresh {
            self.clear_preload_sync();
            let me = self.clone();
            self.rt_handle.spawn(async move {
                me.maybe_refill_rotor_bg();
                me.maybe_preload_next().await;
            });
        }
    }
}
