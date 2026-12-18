//! Process-wide Tokio runtime and shared `PlayerCore` singleton.
//!
//! Shared between the interactive Makepad UI (`App`) and headless mobile OS services
//! (Android Auto `YmAutoMediaService`, iOS NowPlaying / CarPlay) so playback can start
//! directly from the car dashboard even when the phone screen is locked.

use makepad_widgets::SignalToUI;
use parking_lot::{Mutex, RwLock};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use tokio::runtime::Runtime;
use noctune_api::auto_discover_token;
use noctune_core::{CoreNotification, PlayerCore};

static TOKIO_RT: OnceLock<Runtime> = OnceLock::new();
static SHARED_CORE: OnceLock<RwLock<Option<Arc<PlayerCore>>>> = OnceLock::new();
static BOOT_STARTED: OnceLock<Mutex<bool>> = OnceLock::new();
static PENDING_NOTIFS: OnceLock<Mutex<VecDeque<CoreNotification>>> = OnceLock::new();

#[cfg(target_os = "android")]
static NDK_CTX_INIT: OnceLock<()> = OnceLock::new();

/// Bridge Makepad's JavaVM + Activity (or Android Auto Service ApplicationContext) into
/// `ndk-context` so `cpal`/Oboe AAudio works seamlessly on Android without crashing.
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
    if !vm.is_null() && !ctx.is_null() {
        NDK_CTX_INIT.get_or_init(|| unsafe {
            ndk_context::initialize_android_context(vm, ctx);
        });
    }
}

pub fn tokio_rt() -> &'static Runtime {
    TOKIO_RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .max_blocking_threads(4)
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

pub fn get_core() -> Option<Arc<PlayerCore>> {
    core_slot().read().clone()
}

pub fn drain_notifications() -> Vec<CoreNotification> {
    let mut q = notif_queue().lock();
    q.drain(..).collect()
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
    ensure_ndk_context(std::ptr::null_mut(), std::ptr::null_mut());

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

    let rt = tokio_rt();
    rt.spawn(async move {
        match PlayerCore::start(Some("noctune_mobile"), false).await {
            Ok((core, mut rx)) => {
                *core_slot().write() = Some(core.clone());
                SignalToUI::set_ui_signal();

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
                        SignalToUI::set_ui_signal();
                    }
                });

                // Auto-login from saved token if available (retry transient cold-boot DNS/WiFi delays)
                if let Some(token) = auto_discover_token() {
                    let mut last_err = None;
                    for attempt in 0..4 {
                        match core.login_with_token(token.clone()).await {
                            Ok(_) => {
                                last_err = None;
                                core.load_landing().await;
                                break;
                            }
                            Err(err) => {
                                let msg = format!("{err:#}");
                                tracing::warn!(
                                    "Mobile auto-login attempt {} failed: {msg}",
                                    attempt + 1
                                );
                                // Do not retry explicit 401/403 auth rejections
                                if msg.contains("401") || msg.contains("403") {
                                    last_err = Some(msg);
                                    break;
                                }
                                last_err = Some(msg);
                                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                            }
                        }
                    }
                    if let Some(err) = last_err {
                        core.emit(CoreNotification::AuthRequired(Some(format!(
                            "Не удалось войти автоматически: {err}"
                        ))));
                    }
                } else {
                    core.emit(CoreNotification::AuthRequired(None));
                }
            }
            Err(err) => {
                tracing::error!("Failed to start PlayerCore on mobile: {err:#}");
            }
        }
    });
}
