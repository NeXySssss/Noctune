use crate::{updater, CoreNotification, PlayerCore};
use std::sync::Arc;
use ym_api::AudioQuality;
use ym_audio::{
    AudioCommand, EqSettings,
};
use ym_cache::{AppSettings, RepeatMode};

impl PlayerCore {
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

    pub fn set_wave_options(
        &self,
        ai_reduced: bool,
        incognito: bool,
        allow_explicit: bool,
        child_safe: bool,
    ) {
        let mut st = self.state.write();
        st.settings.wave_ai_reduced = ai_reduced;
        st.settings.wave_incognito = incognito;
        st.settings.wave_allow_explicit = allow_explicit;
        st.settings.wave_child_safe = child_safe;
        st.wave_ai_reduced = ai_reduced;
        st.wave_incognito = incognito;
        let _ = st.settings.save();
    }
}
