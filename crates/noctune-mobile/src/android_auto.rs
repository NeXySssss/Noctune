//! Pure-Rust JNI backend for Android Auto (`YmAutoMediaService.java`).
//!
//! Loaded from `libmakepad.so` (the same native library used by the Makepad GPU UI).
//! Allows Android Auto and Android lock-screen media controls to browse Wave, Likes,
//! Playlists, Queue, and Offline tracks and control playback even headlessly.

#![cfg(target_os = "android")]

use crate::runtime;
use jni::JNIEnv;
use jni::objects::{GlobalRef, JClass, JString};
use jni::sys::{jint, jlong, jstring};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use noctune_os_media::mobile_bridge::{self, MobileCommand};

/// Start the existing browser service from a visible player. It promotes
/// itself when playback begins, using the same session as Android Auto.
pub(crate) fn start_playback_service() -> anyhow::Result<()> {
    use jni::objects::{JObject, JValue};
    anyhow::ensure!(
        runtime::has_android_context(),
        "Android context unavailable"
    );
    let ctx = ndk_context::android_context();
    // SAFETY: ensure_ndk_context registered these process-wide references.
    let vm = unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) }?;
    let mut env = vm.attach_current_thread()?;
    let result = env.with_local_frame(12, |env| -> jni::errors::Result<bool> {
        let context = unsafe { JObject::from_raw(ctx.context().cast()) };
        let intent = env.new_object("android/content/Intent", "()V", &[])?;
        let name = env.new_string("ru.nexys.ymrust.YmAutoMediaService")?;
        env.call_method(
            &intent,
            "setClassName",
            "(Landroid/content/Context;Ljava/lang/String;)Landroid/content/Intent;",
            &[JValue::Object(&context), JValue::Object(&name)],
        )?;
        let component = env
            .call_method(
                &context,
                "startService",
                "(Landroid/content/Intent;)Landroid/content/ComponentName;",
                &[JValue::Object(&intent)],
            )?
            .l()?;
        Ok(!component.is_null())
    });
    if env.exception_check()? {
        env.exception_clear()?;
        anyhow::bail!("Android rejected media service start");
    }
    anyhow::ensure!(result?, "Media service unavailable");
    Ok(())
}

static SERVICE_ALIVE: AtomicBool = AtomicBool::new(false);
static SERVICE_CLASS: OnceLock<GlobalRef> = OnceLock::new();

pub(crate) fn service_responding() -> bool {
    SERVICE_ALIVE.load(Ordering::Acquire)
}

pub(crate) fn notify_service_if_alive() {
    if !service_responding() || !runtime::has_android_context() {
        return;
    }
    let Some(cls_ref) = SERVICE_CLASS.get() else {
        return;
    };
    let ctx = ndk_context::android_context();
    let Ok(vm) = (unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) }) else {
        return;
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return;
    };
    let cls_obj = cls_ref.as_obj();
    let jcls: &JClass = cls_obj.into();
    let _ = env.call_static_method(jcls, "notifyStateChanged", "()V", &[]);
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
}

pub(crate) fn notify_or_start_playback_service() -> anyhow::Result<()> {
    if service_responding() {
        notify_service_if_alive();
        return Ok(());
    }
    start_playback_service()
}

pub(crate) enum Destination<'a> {
    Notifications,
    Login(&'a str),
    ExternalUrl(&'a str),
}

pub(crate) fn open_activity(destination: Destination<'_>) -> anyhow::Result<()> {
    use jni::objects::{JObject, JValue};
    anyhow::ensure!(runtime::has_android_context(), "No Android context");
    let ctx = ndk_context::android_context();
    // SAFETY: the application context and Java VM live for the lifetime of the process.
    let vm = unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) }?;
    let mut env = vm.attach_current_thread()?;
    let result = env.with_local_frame(16, |env| -> jni::errors::Result<()> {
        // SAFETY: ensure_ndk_context holds a global reference to the application.
        let context = unsafe { JObject::from_raw(ctx.context().cast()) };
        let action = env.new_string(match destination {
            Destination::Notifications => "android.settings.APP_NOTIFICATION_SETTINGS",
            Destination::Login(_) | Destination::ExternalUrl(_) => "android.intent.action.VIEW",
        })?;
        let intent = env.new_object(
            "android/content/Intent",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&action)],
        )?;
        match destination {
            Destination::Notifications => {
                let key = env.new_string("android.provider.extra.APP_PACKAGE")?;
                let package = env
                    .call_method(&context, "getPackageName", "()Ljava/lang/String;", &[])?
                    .l()?;
                env.call_method(
                    &intent,
                    "putExtra",
                    "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;",
                    &[JValue::Object(&key), JValue::Object(&package)],
                )?;
            }
            Destination::Login(url) | Destination::ExternalUrl(url) => {
                let link = env.new_string(url)?;
                let uri = env
                    .call_static_method(
                        "android/net/Uri",
                        "parse",
                        "(Ljava/lang/String;)Landroid/net/Uri;",
                        &[JValue::Object(&link)],
                    )?
                    .l()?;
                env.call_method(
                    &intent,
                    "setData",
                    "(Landroid/net/Uri;)Landroid/content/Intent;",
                    &[JValue::Object(&uri)],
                )?;
            }
        }
        // FLAG_ACTIVITY_NEW_TASK is required when launching from an Application.
        env.call_method(
            &intent,
            "addFlags",
            "(I)Landroid/content/Intent;",
            &[JValue::Int(0x10000000)],
        )?;
        env.call_method(
            &context,
            "startActivity",
            "(Landroid/content/Intent;)V",
            &[JValue::Object(&intent)],
        )?;
        Ok(())
    });
    if env.exception_check()? {
        env.exception_clear()?;
        anyhow::bail!("Android could not open this activity");
    }
    Ok(result?)
}

pub(crate) fn check_permission_granted(permission: &str) -> bool {
    use jni::objects::{JObject, JValue};
    if !runtime::has_android_context() {
        return true;
    }
    let ctx = ndk_context::android_context();
    // SAFETY: application context and JavaVM live for the process lifetime.
    let Ok(vm) = (unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) }) else {
        return true;
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return true;
    };
    let granted = env
        .with_local_frame(16, |env| -> jni::errors::Result<bool> {
            let context = unsafe { JObject::from_raw(ctx.context().cast()) };
            let sdk = env
                .get_static_field("android/os/Build$VERSION", "SDK_INT", "I")?
                .i()?;
            if permission == "android.permission.POST_NOTIFICATIONS" && sdk < 33 {
                let svc_name = env.new_string("notification")?;
                let mgr = env
                    .call_method(
                        &context,
                        "getSystemService",
                        "(Ljava/lang/String;)Ljava/lang/Object;",
                        &[JValue::Object(&svc_name)],
                    )?
                    .l()?;
                if mgr.is_null() {
                    return Ok(true);
                }
                return env
                    .call_method(&mgr, "areNotificationsEnabled", "()Z", &[])?
                    .z();
            }
            let perm_str = env.new_string(permission)?;
            let code = env
                .call_method(
                    &context,
                    "checkSelfPermission",
                    "(Ljava/lang/String;)I",
                    &[JValue::Object(&perm_str)],
                )?
                .i()?;
            if code != 0 {
                return Ok(false);
            }
            if permission == "android.permission.POST_NOTIFICATIONS" {
                let svc_name = env.new_string("notification")?;
                let mgr = env
                    .call_method(
                        &context,
                        "getSystemService",
                        "(Ljava/lang/String;)Ljava/lang/Object;",
                        &[JValue::Object(&svc_name)],
                    )?
                    .l()?;
                if !mgr.is_null() {
                    return env
                        .call_method(&mgr, "areNotificationsEnabled", "()Z", &[])?
                        .z();
                }
            }
            Ok(true)
        })
        .unwrap_or(true);
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    granted
}

pub(crate) fn request_runtime_permission(
    permission: &str,
    fallback_settings: bool,
) -> anyhow::Result<()> {
    use jni::objects::{JObject, JValue};
    anyhow::ensure!(runtime::has_android_context(), "No Android context");
    let ctx = ndk_context::android_context();
    // SAFETY: application context and JavaVM live for the process lifetime.
    let vm = unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) }?;
    let mut env = vm.attach_current_thread()?;
    let res = env.with_local_frame(16, |env| -> jni::errors::Result<()> {
        let context = unsafe { JObject::from_raw(ctx.context().cast()) };
        let intent = env.new_object("android/content/Intent", "()V", &[])?;
        let pkg = env
            .call_method(&context, "getPackageName", "()Ljava/lang/String;", &[])?
            .l()?;
        let cls = env.new_string("ru.nexys.ymrust.NoctunePermissionActivity")?;
        env.call_method(
            &intent,
            "setClassName",
            "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;",
            &[JValue::Object(&pkg), JValue::Object(&cls)],
        )?;
        let k_perm = env.new_string("noctune_permission")?;
        let v_perm = env.new_string(permission)?;
        env.call_method(
            &intent,
            "putExtra",
            "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;",
            &[JValue::Object(&k_perm), JValue::Object(&v_perm)],
        )?;
        let k_fb = env.new_string("noctune_fallback_settings")?;
        env.call_method(
            &intent,
            "putExtra",
            "(Ljava/lang/String;Z)Landroid/content/Intent;",
            &[JValue::Object(&k_fb), JValue::Bool(u8::from(fallback_settings))],
        )?;
        env.call_method(
            &intent,
            "addFlags",
            "(I)Landroid/content/Intent;",
            &[JValue::Int(0x10000000)],
        )?;
        env.call_method(
            &context,
            "startActivity",
            "(Landroid/content/Intent;)V",
            &[JValue::Object(&intent)],
        )?;
        Ok(())
    });
    if env.exception_check()? {
        env.exception_clear()?;
        anyhow::bail!("Failed to start NoctunePermissionActivity");
    }
    Ok(res?)
}

pub(crate) fn open_qr_scanner() -> anyhow::Result<()> {
    use jni::objects::{JObject, JValue};
    anyhow::ensure!(runtime::has_android_context(), "No Android context");
    let ctx = ndk_context::android_context();
    // SAFETY: application context and JavaVM live for the process lifetime.
    let vm = unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) }?;
    let mut env = vm.attach_current_thread()?;
    let res = env.with_local_frame(16, |env| -> jni::errors::Result<()> {
        let context = unsafe { JObject::from_raw(ctx.context().cast()) };
        let intent = env.new_object("android/content/Intent", "()V", &[])?;
        let pkg = env
            .call_method(&context, "getPackageName", "()Ljava/lang/String;", &[])?
            .l()?;
        let cls = env.new_string("ru.nexys.ymrust.NoctuneQrScannerActivity")?;
        env.call_method(
            &intent,
            "setClassName",
            "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;",
            &[JValue::Object(&pkg), JValue::Object(&cls)],
        )?;
        env.call_method(
            &intent,
            "addFlags",
            "(I)Landroid/content/Intent;",
            &[JValue::Int(0x10000000)],
        )?;
        env.call_method(
            &context,
            "startActivity",
            "(Landroid/content/Intent;)V",
            &[JValue::Object(&intent)],
        )?;
        Ok(())
    });
    if env.exception_check()? {
        env.exception_clear()?;
        anyhow::bail!("Failed to start NoctuneQrScannerActivity");
    }
    Ok(res?)
}

pub(crate) fn read_clipboard_text() -> Option<String> {
    use jni::objects::{JObject, JString, JValue};
    if !runtime::has_android_context() {
        return None;
    }
    let ctx = ndk_context::android_context();
    // SAFETY: application context and JavaVM live for the process lifetime.
    let vm = unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) }.ok()?;
    let mut env = vm.attach_current_thread().ok()?;
    let out = env
        .with_local_frame(16, |env| -> jni::errors::Result<Option<String>> {
            let context = unsafe { JObject::from_raw(ctx.context().cast()) };
            let svc_name = env.new_string("clipboard")?;
            let mgr = env
                .call_method(
                    &context,
                    "getSystemService",
                    "(Ljava/lang/String;)Ljava/lang/Object;",
                    &[JValue::Object(&svc_name)],
                )?
                .l()?;
            if mgr.is_null() {
                return Ok(None);
            }
            let has_clip = env
                .call_method(&mgr, "hasPrimaryClip", "()Z", &[])?
                .z()?;
            if !has_clip {
                return Ok(None);
            }
            let clip = env
                .call_method(&mgr, "getPrimaryClip", "()Landroid/content/ClipData;", &[])?
                .l()?;
            if clip.is_null() {
                return Ok(None);
            }
            let count = env.call_method(&clip, "getItemCount", "()I", &[])?.i()?;
            if count <= 0 {
                return Ok(None);
            }
            let item = env
                .call_method(
                    &clip,
                    "getItemAt",
                    "(I)Landroid/content/ClipData$Item;",
                    &[JValue::Int(0)],
                )?
                .l()?;
            if item.is_null() {
                return Ok(None);
            }
            let seq = env
                .call_method(
                    &item,
                    "coerceToText",
                    "(Landroid/content/Context;)Ljava/lang/CharSequence;",
                    &[JValue::Object(&context)],
                )?
                .l()?;
            if seq.is_null() {
                return Ok(None);
            }
            let str_obj = env
                .call_method(&seq, "toString", "()Ljava/lang/String;", &[])?
                .l()?;
            let text = read_jstring(env, JString::from(str_obj));
            Ok((!text.trim().is_empty()).then_some(text))
        })
        .ok()
        .flatten();
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    out
}

/// Resolve Android's permission-free, USB-MTP/file-manager-accessible app directory:
/// `/storage/emulated/0/Android/data/<package>/files/local_audio`.
pub(crate) fn external_local_audio_dir() -> Option<PathBuf> {
    use jni::objects::{JObject, JString, JValue};
    if !runtime::has_android_context() {
        return None;
    }
    let ctx = ndk_context::android_context();
    // SAFETY: application context and JavaVM live for the process lifetime.
    let vm = unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) }.ok()?;
    let mut env = vm.attach_current_thread().ok()?;
    let out = env
        .with_local_frame(8, |env| -> jni::errors::Result<Option<PathBuf>> {
            let context = unsafe { JObject::from_raw(ctx.context().cast()) };
            let sub = env.new_string("local_audio")?;
            let file_obj = env
                .call_method(
                    &context,
                    "getExternalFilesDir",
                    "(Ljava/lang/String;)Ljava/io/File;",
                    &[JValue::Object(&sub)],
                )?
                .l()?;
            if file_obj.is_null() {
                return Ok(None);
            }
            let path_obj = env
                .call_method(&file_obj, "getAbsolutePath", "()Ljava/lang/String;", &[])?
                .l()?;
            if path_obj.is_null() {
                return Ok(None);
            }
            let raw = read_jstring(env, JString::from(path_obj));
            Ok((!raw.trim().is_empty()).then(|| PathBuf::from(raw)))
        })
        .ok()
        .flatten();
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    out
}

/// Appropriate Android runtime audio-read permission (`READ_MEDIA_AUDIO` on API 33+,
/// `READ_EXTERNAL_STORAGE` on API <= 32).
pub(crate) fn audio_storage_permission() -> &'static str {
    if !runtime::has_android_context() {
        return "android.permission.READ_MEDIA_AUDIO";
    }
    let ctx = ndk_context::android_context();
    // SAFETY: application context and JavaVM live for the process lifetime.
    let Ok(vm) = (unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) }) else {
        return "android.permission.READ_MEDIA_AUDIO";
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return "android.permission.READ_MEDIA_AUDIO";
    };
    let sdk = env
        .get_static_field("android/os/Build$VERSION", "SDK_INT", "I")
        .and_then(|v| v.i())
        .unwrap_or(33);
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    if sdk >= 33 {
        "android.permission.READ_MEDIA_AUDIO"
    } else {
        "android.permission.READ_EXTERNAL_STORAGE"
    }
}

fn read_jstring(env: &mut JNIEnv, s: JString) -> String {
    env.get_string(&s).map(|js| js.into()).unwrap_or_default()
}

fn to_jstring(env: &JNIEnv, s: &str) -> jstring {
    env.new_string(s)
        .map(|js| js.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_nexys_ymrust_YmAutoMediaService_nativeInitHeadless(
    mut env: JNIEnv,
    class: JClass,
    app_context: jni::objects::JObject,
    data_dir: JString,
) {
    SERVICE_ALIVE.store(true, Ordering::Release);
    if SERVICE_CLASS.get().is_none()
        && let Ok(global_cls) = env.new_global_ref(&class)
    {
        let _ = SERVICE_CLASS.set(global_cls);
    }
    if let (Ok(vm), Ok(global_ctx)) = (env.get_java_vm(), env.new_global_ref(&app_context)) {
        let raw_vm = vm.get_java_vm_pointer() as *mut std::ffi::c_void;
        let raw_ctx = global_ctx.as_raw() as *mut std::ffi::c_void;
        runtime::ensure_ndk_context(raw_vm, raw_ctx);
    }
    let dir = read_jstring(&mut env, data_dir);
    let root = if dir.is_empty() {
        None
    } else {
        Some(PathBuf::from(dir))
    };
    runtime::ensure_core_started(root);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_nexys_ymrust_YmAutoMediaService_nativeServiceDestroyed(
    _env: JNIEnv,
    _class: JClass,
) {
    SERVICE_ALIVE.store(false, Ordering::Release);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_nexys_ymrust_YmAutoMediaService_nativeTrimMemory(
    _env: JNIEnv,
    _class: JClass,
    level: jint,
) {
    runtime::trim_memory(level);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_nexys_ymrust_YmAutoMediaService_nativeGetBrowseChildren(
    mut env: JNIEnv,
    _class: JClass,
    parent_id: JString,
) -> jstring {
    let parent = read_jstring(&mut env, parent_id);
    if let Some(core) = runtime::get_core() {
        core.sync_mobile_browse_tree();
    }
    let json = mobile_bridge::browse_children_json(&parent);
    to_jstring(&env, &json)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_nexys_ymrust_YmAutoMediaService_nativeGetPlaybackState(
    env: JNIEnv,
    _class: JClass,
) -> jstring {
    let mut snapshot = mobile_bridge::playback_snapshot();
    if let Some(core) = runtime::get_core() {
        let pos = core.live_position_secs();
        let state = core.state.read();
        if let Some(track) = state.current_track.as_ref() {
            snapshot.track_id = track.id.clone();
            snapshot.is_liked = state.liked_ids.contains(&track.id);
            snapshot.is_disliked = state.disliked_ids.contains(&track.id);
            snapshot.title = track.title.clone();
            snapshot.artist = track.artist_names();
            snapshot.duration_ms = (state.duration_secs * 1000.) as i64;
            snapshot.position_ms = (pos * 1000.) as i64;
            snapshot.speed = state.playback_speed;
            snapshot.state = if state.is_playing && state.is_buffering {
                "buffering"
            } else if state.is_playing {
                "playing"
            } else {
                "paused"
            }
            .into();
            snapshot.can_next = !state.queue.is_empty();
            snapshot.can_prev = !state.queue.is_empty();
            snapshot.art_url = state
                .current_cover_path
                .as_ref()
                .map(|p| format!("file://{}", p.display()))
                .unwrap_or_default();
        } else {
            snapshot = Default::default();
            snapshot.state = "stopped".into();
            snapshot.speed = state.playback_speed;
        }
    }
    let json = serde_json::to_string(&snapshot).unwrap_or_else(|_| "{}".into());
    to_jstring(&env, &json)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_nexys_ymrust_YmAutoMediaService_nativePlayMediaId(
    mut env: JNIEnv,
    _class: JClass,
    media_id: JString,
) {
    let id = read_jstring(&mut env, media_id);
    if !id.is_empty() {
        let _ = mobile_bridge::send_command(MobileCommand::PlayMediaId(id));
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_nexys_ymrust_YmAutoMediaService_nativeSearchAndPlay(
    mut env: JNIEnv,
    _class: JClass,
    query: JString,
) {
    let q = read_jstring(&mut env, query);
    let _ = mobile_bridge::send_command(MobileCommand::SearchAndPlay(q));
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_nexys_ymrust_YmAutoMediaService_nativeMediaAction(
    mut env: JNIEnv,
    _class: JClass,
    action: JString,
    arg: jlong,
) {
    let act = read_jstring(&mut env, action);
    let cmd = match act.as_str() {
        "play" => Some(MobileCommand::Play),
        "pause" => Some(MobileCommand::Pause),
        "play_pause" => Some(MobileCommand::PlayPause),
        "stop" => Some(MobileCommand::Stop),
        "next" => Some(MobileCommand::Next),
        "prev" => Some(MobileCommand::Previous),
        "seek" => Some(MobileCommand::SeekMs(arg)),
        "toggle_like" => Some(MobileCommand::ToggleLike),
        "toggle_dislike" => Some(MobileCommand::ToggleDislike),
        _ => None,
    };
    if let Some(c) = cmd {
        let _ = mobile_bridge::send_command(c);
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_nexys_ymrust_NoctunePermissionActivity_nativeOnPermissionResult(
    mut env: JNIEnv,
    _class: JClass,
    permission: JString,
    granted: jni::sys::jint,
) {
    let perm = read_jstring(&mut env, permission);
    crate::qr_scan::push_platform_event(crate::qr_scan::PlatformEvent::PermissionResult {
        permission: perm,
        granted: granted != 0,
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_nexys_ymrust_NoctuneQrScannerActivity_nativeOnPermissionResult(
    mut env: JNIEnv,
    _class: JClass,
    permission: JString,
    granted: jni::sys::jint,
) {
    let perm = read_jstring(&mut env, permission);
    crate::qr_scan::push_platform_event(crate::qr_scan::PlatformEvent::PermissionResult {
        permission: perm,
        granted: granted != 0,
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_nexys_ymrust_NoctuneQrScannerActivity_nativeDecodeQrGrayscale(
    env: JNIEnv,
    _class: JClass,
    y_plane: jni::objects::JByteArray,
    width: jni::sys::jint,
    height: jni::sys::jint,
    row_stride: jni::sys::jint,
) -> jstring {
    if width <= 0 || height <= 0 || row_stride <= 0 {
        return std::ptr::null_mut();
    }
    let Ok(bytes) = env.convert_byte_array(&y_plane) else {
        return std::ptr::null_mut();
    };
    let Some(raw) = crate::qr_scan::decode_qr_grayscale(
        &bytes,
        width as usize,
        height as usize,
        row_stride as usize,
    ) else {
        return std::ptr::null_mut();
    };
    if crate::qr_scan::classify_qr_payload(&raw).is_some() {
        to_jstring(&env, &raw)
    } else {
        to_jstring(&env, "__INVALID__")
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_nexys_ymrust_NoctuneQrScannerActivity_nativeOnQrScanned(
    mut env: JNIEnv,
    _class: JClass,
    payload: JString,
) {
    let raw = read_jstring(&mut env, payload);
    if !raw.is_empty() {
        crate::qr_scan::push_platform_event(crate::qr_scan::PlatformEvent::QrScanned(raw));
    }
}
