use crate::config::{
    ResolvedRunConfig, SpeakerPaths, SpeakerProviderMode, normalize_optional_yt_proxy,
};
use anyhow::{Context, Result, bail};
use noctune_cache::{
    ConnectConfig, load_connect_config, load_or_init_connect_secrets,
    load_or_init_connect_secrets_at, normalize_relay_http_base,
};
use noctune_connect_proto::{DeviceKind, PubKey32};
use noctune_core::{
    CoreNotification, PlayerCore, PlayerCoreConnectOverride, PlayerCoreOptions,
};
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

const IDLE_POLL_INTERVAL: Duration = Duration::from_millis(200);

#[derive(Debug, Clone, Copy)]
pub struct IdleReleaseTracker {
    idle_release_secs: u64,
    idle_since: Option<Instant>,
}

impl IdleReleaseTracker {
    pub fn new(idle_release_secs: u64) -> Self {
        Self {
            idle_release_secs,
            idle_since: None,
        }
    }

    pub fn poll(
        &mut self,
        is_locally_active: bool,
        is_output_open: bool,
        now: Instant,
    ) -> bool {
        if self.idle_release_secs == 0 || is_locally_active || !is_output_open {
            self.idle_since = None;
            return false;
        }
        let since = *self.idle_since.get_or_insert(now);
        if now.duration_since(since) >= Duration::from_secs(self.idle_release_secs) {
            self.idle_since = None;
            true
        } else {
            false
        }
    }
}

#[derive(Debug, Clone)]
pub struct SpeakerDaemonOptions {
    pub config: ResolvedRunConfig,
    pub isolated_dir: Option<PathBuf>,
    pub coordinator_pk_override: Option<PubKey32>,
    pub allow_unauthenticated: bool,
    pub bus_suffix: Option<String>,
}

pub struct SpeakerDaemon {
    core: Arc<PlayerCore>,
    notify_drain_task: tokio::task::JoinHandle<()>,
    idle_release_secs: u64,
}

fn apply_run_overrides_to_connect_config(
    cfg: &mut ConnectConfig,
    run_cfg: &ResolvedRunConfig,
) -> Result<()> {
    if let Some(ref name) = run_cfg.name {
        cfg.device_name = name.clone();
    }
    if let Some(mode) = run_cfg.relay_mode {
        cfg.relay_mode = mode.to_connect_relay_mode();
    }
    if let Some(ref raw_url) = run_cfg.relay_url {
        let norm_http = normalize_relay_http_base(raw_url)
            .ok_or_else(|| anyhow::anyhow!("invalid relay_url '{raw_url}'"))?;
        if cfg.relay_mode.is_private() {
            cfg.set_private_relay_url(raw_url);
        } else {
            cfg.coordinator_url = norm_http;
        }
    }
    if cfg.relay_mode.is_private() && normalize_relay_http_base(&cfg.private_relay_url).is_none() {
        bail!("relay_mode = \"private\" requires a valid non-empty relay_url");
    }
    Ok(())
}

fn is_core_locally_active(core: &PlayerCore) -> bool {
    if core.playback_target().is_remote() {
        return false;
    }
    let st = core.state.read();
    st.is_playing || st.is_buffering
}

fn spawn_notify_drainer(mut rx: mpsc::UnboundedReceiver<CoreNotification>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        while let Some(notif) = rx.recv().await {
            match notif {
                CoreNotification::Toast(msg) => {
                    tracing::info!(target: "noctune_speaker::core", "{msg}");
                }
                CoreNotification::AccountUpdateFailed(err) => {
                    tracing::warn!(target: "noctune_speaker::core", "account update failed: {err}");
                }
                CoreNotification::AuthRequired(_) => {
                    tracing::warn!(target: "noctune_speaker::core", "Yandex Music auth required");
                }
                _ => {}
            }
        }
    })
}

impl SpeakerDaemon {
    pub async fn start(opts: SpeakerDaemonOptions) -> Result<Self> {
        if opts.isolated_dir.is_none()
            && let Some(ref data_dir) = opts.config.data_dir
        {
            std::fs::create_dir_all(data_dir)
                .with_context(|| format!("failed creating data_dir {}", data_dir.display()))?;
            noctune_api::set_auth_root(data_dir.clone());
            noctune_cache::set_storage_root(data_dir.clone());
        }

        let resolved_paths = SpeakerPaths::resolve(
            opts.isolated_dir
                .as_deref()
                .or(opts.config.data_dir.as_deref()),
        );

        let connect_override = if let Some(ref iso) = opts.isolated_dir {
            let paths = SpeakerPaths::resolve(Some(iso));
            let mut cfg = ConnectConfig::load_from_path(&paths.connect_config_json);
            let (secrets, _) = load_or_init_connect_secrets_at(&paths.connect_secrets_json, None)?;
            if let Some(id) = secrets.device_id() {
                cfg.device_id = id;
            }
            apply_run_overrides_to_connect_config(&mut cfg, &opts.config)?;
            Some(PlayerCoreConnectOverride {
                config: cfg,
                secrets,
                coordinator_pk_override: opts.coordinator_pk_override,
                persist_to_disk: false,
            })
        } else if opts.config.data_dir.is_some() {
            let mut cfg = ConnectConfig::load_from_path(&resolved_paths.connect_config_json);
            let (secrets, _) =
                load_or_init_connect_secrets_at(&resolved_paths.connect_secrets_json, None)?;
            if let Some(id) = secrets.device_id() {
                cfg.device_id = id;
            }
            apply_run_overrides_to_connect_config(&mut cfg, &opts.config)?;
            let persist_to_disk =
                noctune_cache::connect_config_path() == resolved_paths.connect_config_json;
            if !persist_to_disk {
                tracing::warn!(
                    storage_root = %noctune_cache::connect_config_path().display(),
                    config_data_dir = %resolved_paths.connect_config_json.display(),
                    "Process storage root differs from config.data_dir; disabling Connect disk persistence to avoid cross-directory writes"
                );
            }
            Some(PlayerCoreConnectOverride {
                config: cfg,
                secrets,
                coordinator_pk_override: opts.coordinator_pk_override,
                persist_to_disk,
            })
        } else if opts.config.name.is_some()
            || opts.config.relay_mode.is_some()
            || opts.config.relay_url.is_some()
            || opts.coordinator_pk_override.is_some()
        {
            let mut cfg = load_connect_config();
            let secrets = load_or_init_connect_secrets()?;
            if let Some(id) = secrets.device_id() {
                cfg.device_id = id;
            }
            apply_run_overrides_to_connect_config(&mut cfg, &opts.config)?;
            Some(PlayerCoreConnectOverride {
                config: cfg,
                secrets,
                coordinator_pk_override: opts.coordinator_pk_override,
                persist_to_disk: true,
            })
        } else {
            None
        };

        let stream_cache_dir = opts
            .config
            .cache_dir
            .clone()
            .unwrap_or(resolved_paths.stream_cache_dir);

        let yt_proxy_override = normalize_optional_yt_proxy(opts.config.yt_proxy.as_deref())?;

        let player_opts = PlayerCoreOptions {
            bus_suffix: opts.bus_suffix.clone(),
            enable_tray: false,
            device_kind: Some(DeviceKind::Speaker),
            audio_output_device: opts.config.audio_device.clone(),
            headless_audio: opts.config.headless_audio,
            initial_volume: Some(opts.config.initial_volume_f32()),
            max_volume: Some(opts.config.max_volume_f32()),
            locked_quality: Some(opts.config.quality.to_audio_quality()),
            stream_cache_dir: Some(stream_cache_dir),
            stream_cache_max_bytes: Some(opts.config.stream_cache_max_bytes()),
            connect_override,
            isolated_dir: opts.isolated_dir.clone(),
            uncensor_mode: opts.config.uncensor.to_core_mode(),
            uncensor_manifest_urls: opts.config.uncensor_manifests.clone(),
            local_audio_dir: opts.config.local_audio_dir.clone(),
            yt_proxy_override,
            yt_lan_gateway_enabled: Some(opts.config.yt_lan_gateway),
            yt_lan_gateway_port: Some(opts.config.yt_lan_gateway_port),
            provider_mode_override: opts
                .config
                .provider_mode
                .map(SpeakerProviderMode::to_core_mode),
        };

        let (core, notify_rx) = PlayerCore::start_with_options(player_opts)
            .await
            .context("failed starting Noctune PlayerCore")?;
        let notify_drain_task = spawn_notify_drainer(notify_rx);

        if opts.isolated_dir.is_none() {
            if core.provider_mode().is_youtube_only() {
                tracing::info!(
                    "Running in YouTube Music-only mode; skipping Yandex Music authentication"
                );
            } else if opts.config.data_dir.is_some()
                && noctune_api::auth::auth_config_path() != resolved_paths.auth_json
            {
                let active_auth_path = noctune_api::auth::auth_config_path();
                if !opts.allow_unauthenticated {
                    notify_drain_task.abort();
                    core.shutdown_gracefully().await;
                    bail!(
                        "Process auth root ({}) differs from config.data_dir ({}); call set_auth_root before starting SpeakerDaemon",
                        active_auth_path.display(),
                        resolved_paths.auth_json.display()
                    );
                }
                tracing::warn!(
                    auth_root = %active_auth_path.display(),
                    config_auth_path = %resolved_paths.auth_json.display(),
                    "Skipping saved Yandex Music auth restore because process auth root differs from config.data_dir"
                );
            } else {
                match core.try_restore_saved_auth().await {
                    Ok(Some(status)) => {
                        tracing::info!(
                            uid = status.account.uid,
                            login = %status.account.login,
                            "Restored Yandex Music session"
                        );
                    }
                    Ok(None) => {
                        if !opts.allow_unauthenticated {
                            notify_drain_task.abort();
                            core.shutdown_gracefully().await;
                            bail!(
                                "Not logged in to Yandex Music. Run `noctune-speaker login` first."
                            );
                        }
                        tracing::warn!("Running without Yandex Music authentication");
                    }
                    Err(err) => {
                        if !opts.allow_unauthenticated {
                            notify_drain_task.abort();
                            core.shutdown_gracefully().await;
                            return Err(err).context(
                                "Failed restoring Yandex Music session; re-authenticate with `noctune-speaker login`",
                            );
                        }
                        tracing::warn!(error = %err, "Failed restoring Yandex Music session; continuing unauthenticated");
                    }
                }
            }
        } else if !opts.allow_unauthenticated && !core.provider_mode().is_youtube_only() {
            notify_drain_task.abort();
            core.shutdown_gracefully().await;
            bail!("Isolated mode requires allow_unauthenticated = true or explicit token setup");
        }

        Ok(Self {
            core,
            notify_drain_task,
            idle_release_secs: opts.config.idle_release_secs,
        })
    }

    pub fn core(&self) -> &Arc<PlayerCore> {
        &self.core
    }

    pub fn poll_idle_release(&self, tracker: &mut IdleReleaseTracker) -> bool {
        if self.idle_release_secs == 0 {
            tracker.idle_since = None;
            return false;
        }
        let output_open = self.core.is_audio_output_open();
        if !output_open {
            tracker.idle_since = None;
            return false;
        }
        let locally_active = is_core_locally_active(&self.core);
        if tracker.poll(locally_active, output_open, Instant::now()) {
            let released = self.core.release_audio_output_if_idle();
            if released {
                tracing::info!(
                    idle_release_secs = self.idle_release_secs,
                    "Released idle audio output device"
                );
            }
            return released;
        }
        false
    }

    pub async fn run_until_shutdown<F>(self, shutdown: F) -> Result<()>
    where
        F: Future<Output = ()>,
    {
        if self.idle_release_secs == 0 {
            shutdown.await;
            self.shutdown().await;
            return Ok(());
        }

        let mut tracker = IdleReleaseTracker::new(self.idle_release_secs);
        let mut interval = tokio::time::interval(IDLE_POLL_INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        tokio::pin!(shutdown);
        loop {
            tokio::select! {
                _ = &mut shutdown => {
                    break;
                }
                _ = interval.tick() => {
                    self.poll_idle_release(&mut tracker);
                }
            }
        }

        self.shutdown().await;
        Ok(())
    }

    pub async fn run_until_signal(self) -> Result<()> {
        self.run_until_shutdown(wait_for_shutdown_signal()).await
    }

    pub async fn shutdown(self) {
        self.notify_drain_task.abort();
        self.core.shutdown_gracefully().await;
    }
}

pub struct ShutdownListener {
    #[cfg(unix)]
    sigterm: Option<tokio::signal::unix::Signal>,
}

impl ShutdownListener {
    pub fn register() -> Self {
        #[cfg(unix)]
        let sigterm =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
        Self {
            #[cfg(unix)]
            sigterm,
        }
    }

    pub async fn wait(self) {
        #[cfg(unix)]
        {
            let mut sigterm = self.sigterm;
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {
                    tracing::info!("Received SIGINT; shutting down gracefully");
                }
                _ = async {
                    if let Some(ref mut s) = sigterm {
                        let _ = s.recv().await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                } => {
                    tracing::info!("Received SIGTERM; shutting down gracefully");
                }
            }
        }
        #[cfg(not(unix))]
        {
            let _ = tokio::signal::ctrl_c().await;
            tracing::info!("Received Ctrl-C; shutting down gracefully");
        }
    }
}

pub async fn wait_for_shutdown_signal() {
    ShutdownListener::register().wait().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_release_tracker_waits_for_threshold_and_resets_on_activity() {
        let t0 = Instant::now();
        let mut tracker = IdleReleaseTracker::new(30);

        // Active playback never triggers release
        assert!(!tracker.poll(true, true, t0));
        assert!(!tracker.poll(true, true, t0 + Duration::from_secs(60)));

        // Idle starts clock
        assert!(!tracker.poll(false, true, t0 + Duration::from_secs(61)));
        assert!(!tracker.poll(false, true, t0 + Duration::from_secs(90)));
        assert!(tracker.poll(false, true, t0 + Duration::from_secs(91)));

        // Once closed, does not keep firing
        assert!(!tracker.poll(false, false, t0 + Duration::from_secs(120)));

        // Disabled when idle_release_secs == 0
        let mut disabled = IdleReleaseTracker::new(0);
        assert!(!disabled.poll(false, true, t0));
        assert!(!disabled.poll(false, true, t0 + Duration::from_secs(10_000)));
    }

    #[tokio::test]
    async fn speaker_daemon_boots_in_youtube_only_mode_without_yandex_auth() {
        let iso = std::env::temp_dir().join(format!(
            "noctune-speaker-yt-only-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&iso).unwrap();

        let daemon = SpeakerDaemon::start(SpeakerDaemonOptions {
            config: ResolvedRunConfig {
                headless_audio: true,
                provider_mode: Some(SpeakerProviderMode::YoutubeOnly),
                ..Default::default()
            },
            isolated_dir: Some(iso.clone()),
            coordinator_pk_override: None,
            allow_unauthenticated: false,
            bus_suffix: Some("noctune_spk_yt_only_test".into()),
        })
        .await
        .expect("speaker daemon must boot straight into youtube-only mode without YM auth");

        assert!(daemon.core().provider_mode().is_youtube_only());
        assert!(daemon.core().is_youtube_enabled());
        assert!(daemon.core().client().is_none());

        // Headless speaker must not load desktop library tables or download cover art.
        {
            let st = daemon.core().state.read();
            assert!(st.liked_tracks.is_empty());
            assert!(st.playlists.is_empty());
            assert!(st.history_tracks.is_empty());
        }
        daemon
            .core()
            .request_cover("https://example.invalid/cover.jpg".to_string());
        assert!(daemon.core().state.read().current_cover_path.is_none());

        daemon.shutdown().await;
        let _ = std::fs::remove_dir_all(&iso);
    }
}
