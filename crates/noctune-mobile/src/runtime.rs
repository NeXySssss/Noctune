//! Process-wide Tokio runtime and shared `PlayerCore` singleton.
//!
//! Shared between the interactive Makepad UI (`App`) and headless mobile OS services
//! (Android Auto `YmAutoMediaService`, iOS NowPlaying / CarPlay) so playback can start
//! directly from the car dashboard even when the phone screen is locked.

use makepad_widgets::SignalToUI;
use parking_lot::{Mutex, RwLock};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Once, OnceLock};
use tokio::runtime::Runtime;
use noctune_core::{CoreNotification, PlayerCore};

static TOKIO_RT: OnceLock<Runtime> = OnceLock::new();
static SHARED_CORE: OnceLock<RwLock<Option<Arc<PlayerCore>>>> = OnceLock::new();
static BOOT_STARTED: OnceLock<Mutex<bool>> = OnceLock::new();
static HOOKS_INIT: Once = Once::new();
static PENDING_NOTIFS: OnceLock<Mutex<VecDeque<CoreNotification>>> = OnceLock::new();
static MEM_TRIM_REQUESTED: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "android")]
static NDK_CTX_INIT: OnceLock<jni::objects::GlobalRef> = OnceLock::new();

#[cfg(target_os = "android")]
pub fn has_android_context() -> bool {
    NDK_CTX_INIT.get().is_some()
}

/// Bridge Makepad's JavaVM + Activity (or Android Auto Service ApplicationContext) into
/// `ndk-context` so the native Android `AudioTrack` sink works seamlessly on Android without crashing.
#[cfg(target_os = "android")]
pub fn ensure_ndk_context(vm_override: *mut std::ffi::c_void, ctx_override: *mut std::ffi::c_void) {
    let vm = if !vm_override.is_null() {
        vm_override
    } else {
        makepad_android_state::get_java_vm() as *mut std::ffi::c_void
    };
    let ctx = if !ctx_override.is_null() {
        ctx_override
    } else {
        makepad_android_state::get_activity() as *mut std::ffi::c_void
    };
    if vm.is_null() || ctx.is_null() || NDK_CTX_INIT.get().is_some() {
        return;
    }
    // Both Activity and MediaBrowserService share one application reference.
    // Never retain an Activity after a configuration change.
    let Ok(java_vm) = (unsafe { jni::JavaVM::from_raw(vm.cast()) }) else {
        return;
    };
    let Ok(mut env) = java_vm.attach_current_thread() else {
        return;
    };
    let context = unsafe { jni::objects::JObject::from_raw(ctx.cast()) };
    let application = env.with_local_frame(4, |env| -> jni::errors::Result<_> {
        let app = env
            .call_method(
                &context,
                "getApplicationContext",
                "()Landroid/content/Context;",
                &[],
            )?
            .l()?;
        env.new_global_ref(app)
    });
    if let Ok(app) = application {
        NDK_CTX_INIT.get_or_init(|| {
            unsafe { ndk_context::initialize_android_context(vm, app.as_raw().cast()) };
            app
        });
    } else {
        let _ = env.exception_clear();
    }
}

pub fn tokio_rt() -> &'static Runtime {
    TOKIO_RT.get_or_init(|| {
        let mut builder = tokio::runtime::Builder::new_multi_thread();
        builder.worker_threads(2);
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            builder
                .max_blocking_threads(6)
                .thread_stack_size(1024 * 1024);
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            builder.max_blocking_threads(4);
        }
        builder
            .enable_all()
            .build()
            .expect("failed to build mobile Tokio runtime")
    })
}

fn core_slot() -> &'static RwLock<Option<Arc<PlayerCore>>> {
    SHARED_CORE.get_or_init(|| RwLock::new(None))
}

fn notif_queue() -> &'static Mutex<VecDeque<CoreNotification>> {
    PENDING_NOTIFS.get_or_init(|| Mutex::new(VecDeque::with_capacity(64)))
}

/// Wake the Makepad UI event loop so `App::handle_signal` drains pending channel updates immediately.
pub(crate) fn notify_ui() {
    SignalToUI::set_ui_signal();
}

/// Request `App` (M2) to evict non-active decoded cover textures from `ImageCache` and `cover_paths`.
pub fn request_ui_mem_trim() {
    MEM_TRIM_REQUESTED.store(true, Ordering::Release);
}

/// Consume the pending UI memory-trim request flag (checked by `App` in `app.rs`).
pub fn take_ui_mem_trim() -> bool {
    MEM_TRIM_REQUESTED.swap(false, Ordering::AcqRel)
}

/// Trim background caches (SQLite page cache/WAL, `cover_map`, notifications, and UI `ImageCache` flag).
pub fn trim_memory(level: i32) {
    if let Some(core) = get_core() {
        let _ = tokio_rt().spawn_blocking(move || core.trim_on_background());
    }
    request_ui_mem_trim();
    if level >= 60 {
        let mut q = notif_queue().lock();
        if q.len() > 16 {
            q.retain(|n| !matches!(n, CoreNotification::CoverReady { .. }));
        }
        if q.len() > 64 {
            let drop_n = q.len() - 64;
            q.drain(0..drop_n);
        }
    }
    notify_ui();
}

pub fn get_core() -> Option<Arc<PlayerCore>> {
    core_slot().read().clone()
}

pub fn drain_notifications() -> Vec<CoreNotification> {
    let mut q = notif_queue().lock();
    q.drain(..).collect()
}

#[cfg(test)]
pub fn push_test_notification(n: CoreNotification) {
    notif_queue().lock().push_back(n);
}

/// Spawn an async task on the shared mobile Tokio runtime.
pub fn spawn<F>(fut: F)
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    tokio_rt().spawn(fut);
}

/// Initialize writable storage paths (Android `getFilesDir()`, iOS `Documents/`) and start
/// the shared `PlayerCore` once per process. Safe to call multiple times from both UI and
/// Android Auto `MediaBrowserService::onCreate()`.
pub fn ensure_core_started(storage_root: Option<PathBuf>) {
    #[cfg(target_os = "android")]
    {
        ensure_ndk_context(std::ptr::null_mut(), std::ptr::null_mut());
        if let Some(ext_audio) = crate::android_auto::external_local_audio_dir() {
            let _ = std::fs::create_dir_all(&ext_audio);
            noctune_cache::set_local_audio_root(ext_audio);
        }
    }

    if let Some(root) = storage_root {
        if !root.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(&root);
            noctune_api::set_auth_root(root.clone());
            noctune_cache::set_storage_root(root);
        }
    }

    let mut started = BOOT_STARTED.get_or_init(|| Mutex::new(false)).lock();
    if *started {
        return;
    }
    *started = true;
    drop(started);

    HOOKS_INIT.call_once(|| {
        noctune_core::diagnostics::init_logging(false);

        #[cfg(target_os = "android")]
        {
            crate::android_auto::init_connect_vault_hook();
            noctune_os_media::mobile_bridge::set_service_start_hook(|| {
                let _ = crate::android_auto::notify_or_start_playback_service();
            });
            noctune_os_media::mobile_bridge::set_service_notify_hook(|| {
                crate::android_auto::notify_service_if_alive();
            });
        }

        #[cfg(target_os = "ios")]
        {
            crate::ios_bridge::init_connect_vault_hook();
            crate::ios_bridge::init_memory_warning_hook();
            crate::ios_bridge::init_live_activity_bridge();
        }
    });

    let rt = tokio_rt();
    rt.spawn(async move {
        match PlayerCore::start(Some("noctune_mobile"), false).await {
            Ok((core, mut rx)) => {
                *core_slot().write() = Some(core.clone());
                notify_ui();

                // Forward notifications to Makepad UI thread
                tokio::spawn(async move {
                    while let Some(notif) = rx.recv().await {
                        {
                            let mut q = notif_queue().lock();
                            if q.len() > 256 {
                                q.pop_front();
                            }
                            q.push_back(notif);
                        }
                        notify_ui();
                    }
                });

                // Bootstrap session according to active MusicProviderMode (YandexOnly / Hybrid / YoutubeOnly).
                core.bootstrap_session().await;

                // Background Cloud Sync loop (matches desktop: initial sync 12s after start,
                // then incremental sync every 60s when dirty or every 10 minutes; 0 network when off).
                let c_sync = core.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_secs(12)).await;
                    let mut idle_ticks = 0u32;
                    let cfg0 = c_sync.cloud_sync_config();
                    if cfg0.auto_sync && cfg0.is_configured() {
                        c_sync.run_cloud_sync(true).await;
                    }
                    loop {
                        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                        idle_ticks += 1;
                        let cfg = c_sync.cloud_sync_config();
                        if cfg.auto_sync
                            && cfg.is_configured()
                            && (c_sync.is_sync_dirty() || idle_ticks >= 10)
                        {
                            idle_ticks = 0;
                            c_sync.run_cloud_sync(true).await;
                        }
                    }
                });
            }
            Err(err) => {
                tracing::error!("Failed to start PlayerCore on mobile: {err:#}");
                *BOOT_STARTED.get_or_init(|| Mutex::new(false)).lock() = false;
                {
                    let mut q = notif_queue().lock();
                    if q.len() > 256 {
                        q.pop_front();
                    }
                    q.push_back(CoreNotification::Toast(format!(
                        "Не удалось запустить ядро плеера: {err}"
                    )));
                }
                notify_ui();
            }
        }
    });
}

use crate::state::MobileConnectState;
use noctune_cache::{normalize_relay_http_base, ConnectRelayMode};
use noctune_connect_proto::{
    encode_connect_pairing_uri, normalize_spake2_code, parse_connect_pairing_uri,
    ConnectPairingUri,
};

pub fn sync_connect_state_from_core(state: &mut MobileConnectState, core: &PlayerCore) {
    let had_qr = state.pairing_qr_uri.clone();
    let snap = core.connect_snapshot();
    let is_remote = snap.target.is_remote();
    state.apply_core_snapshot(snap);
    if state.pairing_qr_uri.is_none()
        && state.sheet_open
        && state.sheet_mode == crate::state::ConnectSheetMode::ShowQr
    {
        state.pairing_qr_uri = had_qr;
    }
    if !is_remote {
        let st = core.state.read();
        state.active_volume = st.volume;
        state.active_muted = st.muted;
    }
}

pub fn connect_on_background(core: &PlayerCore) {
    core.on_mobile_background();
}

pub fn connect_on_foreground(core: &PlayerCore) {
    core.on_mobile_foreground();
}

pub fn connect_toggle_enabled(core: &PlayerCore, state: &mut MobileConnectState) {
    let mut cfg = core.connect_config();
    cfg.enabled = !cfg.enabled;
    core.connect_set_config(cfg.clone());
    state.last_error = None;
    state.status_text = if cfg.enabled {
        "Подключение…".to_owned()
    } else {
        "Выключено".to_owned()
    };
    state.sync_from_config(cfg);
}

pub fn connect_set_device_name(
    core: &PlayerCore,
    state: &mut MobileConnectState,
    name: String,
) -> Result<(), String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Введите имя устройства".to_owned());
    }
    let mut cfg = core.connect_config();
    cfg.device_name = trimmed.chars().take(48).collect();
    core.connect_set_config(cfg.clone());
    state.sync_from_config(cfg);
    Ok(())
}

pub fn connect_set_relay_mode(
    core: &PlayerCore,
    state: &mut MobileConnectState,
    mode: ConnectRelayMode,
) {
    let mut cfg = core.connect_config();
    cfg.relay_mode = mode;
    core.connect_set_config(cfg.clone());
    state.last_error = None;
    state.sync_from_config(cfg);
}

pub fn connect_set_private_url(
    core: &PlayerCore,
    state: &mut MobileConnectState,
    raw: String,
) -> Result<(), String> {
    let trimmed = raw.trim();
    if !trimmed.is_empty() && normalize_relay_http_base(trimmed).is_none() {
        return Err("Некорректный адрес сервера relay".to_owned());
    }
    let mut cfg = core.connect_config();
    cfg.set_private_relay_url(trimmed);
    if !trimmed.is_empty() {
        cfg.relay_mode = ConnectRelayMode::Private;
    }
    core.connect_set_config(cfg.clone());
    state.last_error = None;
    state.sync_from_config(cfg);
    Ok(())
}

pub fn connect_generate_qr(core: &PlayerCore, state: &mut MobileConnectState) -> Result<(), String> {
    core.connect_refresh_qr();
    let snap = core.connect_snapshot();
    state.pairing_qr_uri = snap.pairing_qr_uri;
    state.last_error = None;
    Ok(())
}

pub fn connect_create_code(core: &PlayerCore, state: &mut MobileConnectState) {
    state.busy = true;
    state.last_error = None;
    core.connect_create_spake2_code();
}

pub fn connect_join_qr_uri(
    core: &PlayerCore,
    state: &mut MobileConnectState,
    uri: ConnectPairingUri,
) -> Result<String, String> {
    let encoded = encode_connect_pairing_uri(&uri.room_secret, &uri.relay_url, &uri.host_name);
    core.connect_pair_qr_uri(encoded);
    state.busy = true;
    state.last_error = None;
    Ok(format!("Подключаемся к комнате ({})…", uri.host_name))
}

pub fn connect_join_input(
    core: &PlayerCore,
    state: &mut MobileConnectState,
    raw: &str,
) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Введите 8-значный код или ссылку подключения".to_owned());
    }
    if parse_connect_pairing_uri(trimmed).is_some() {
        core.connect_pair_qr_uri(trimmed.to_owned());
        state.busy = true;
        state.last_error = None;
        return Ok("Подключаемся по ссылке…".to_owned());
    }
    let normalized = normalize_spake2_code(trimmed).map_err(|_| {
        "Нужен 8-значный код вида XXXX-XXXX или ссылка noctune-connect://".to_owned()
    })?;
    core.connect_join_spake2_code(normalized.clone());
    state.busy = true;
    state.last_error = None;
    Ok(format!("Подключаемся по коду {normalized}…"))
}

pub fn connect_derive_from_cloud_sync(
    core: &PlayerCore,
    state: &mut MobileConnectState,
) -> Result<String, String> {
    if !core.cloud_sync_config().is_configured() {
        return Err("Сначала настройте облачную синхронизацию".to_owned());
    }
    core.connect_derive_from_sync();
    state.busy = true;
    state.last_error = None;
    Ok("Подключаем комнату по ключу синхронизации…".to_owned())
}

pub fn connect_set_active_volume(core: &PlayerCore, state: &mut MobileConnectState, volume: f32) {
    let clamped = volume.clamp(0.0, 1.0);
    state.active_volume = clamped;
    core.connect_set_active_volume(clamped);
}

pub fn connect_toggle_active_mute(core: &PlayerCore, state: &mut MobileConnectState) {
    let next_muted = !state.active_muted;
    state.active_muted = next_muted;
    core.connect_set_active_muted(next_muted);
}

pub fn connect_transfer_to(core: &PlayerCore, target_device_id: String) {
    core.connect_transfer_to(target_device_id);
}

pub fn connect_listen_here(core: &PlayerCore) {
    core.connect_listen_here();
}

pub fn connect_revoke_device(core: &PlayerCore, device_id: String) {
    core.connect_revoke_device(device_id);
}

pub fn yt_check_connectivity(core: &Arc<PlayerCore>) {
    let core = Arc::clone(core);
    tokio_rt().spawn(async move {
        let _ = core.check_yt_connectivity().await;
    });
}

pub fn yt_load_versions(core: &Arc<PlayerCore>, track: noctune_api::Track) {
    let core = Arc::clone(core);
    tokio_rt().spawn(async move {
        core.load_yt_versions(track).await;
    });
}

pub fn yt_import_playlist(core: &Arc<PlayerCore>, url_or_id: String) {
    let core = Arc::clone(core);
    tokio_rt().spawn(async move {
        core.import_yt_playlist(url_or_id).await;
    });
}

pub fn yt_play_version(core: &Arc<PlayerCore>, yt_track: noctune_core::YtTrack) {
    let core = Arc::clone(core);
    tokio_rt().spawn(async move {
        core.play_yt_version(yt_track).await;
    });
}

pub fn yt_queue_version(core: &Arc<PlayerCore>, yt_track: noctune_core::YtTrack, next: bool) {
    let core = Arc::clone(core);
    tokio_rt().spawn(async move {
        core.queue_yt_version(yt_track, next).await;
    });
}

pub fn yt_pin_version(
    core: &Arc<PlayerCore>,
    ym_track_id: String,
    yt_track: noctune_core::YtTrack,
) {
    let core = Arc::clone(core);
    tokio_rt().spawn(async move {
        core.pin_yt_version(ym_track_id, yt_track).await;
    });
}

pub fn yt_unpin_version(core: &Arc<PlayerCore>, ym_track_id: String) {
    let core = Arc::clone(core);
    tokio_rt().spawn(async move {
        core.unpin_yt_version(&ym_track_id).await;
    });
}

pub fn yt_search_unified(core: &Arc<PlayerCore>, query: String) {
    let core = Arc::clone(core);
    tokio_rt().spawn(async move {
        core.search_unified(&query).await;
    });
}

/// Exercise the production core without restoring a user session or using their settings.
#[cfg(all(test, target_os = "linux"))]
pub(crate) fn isolated_preview_core() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let dir = std::env::temp_dir().join(format!("noctune-preview-{}-{nanos}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    noctune_api::set_auth_root(dir.clone());
    noctune_cache::set_storage_root(dir);
    if let Ok((core, _rx)) = tokio_rt().block_on(PlayerCore::start(Some("noctune_preview"), false)) {
        *core_slot().write() = Some(core);
    }
}
