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
            Destination::Login(_) => "android.intent.action.VIEW",
        })?;
        let intent = env.new_object("android/content/Intent", "(Ljava/lang/String;)V",
                                    &[JValue::Object(&action)])?;
        match destination {
            Destination::Notifications => {
                let key = env.new_string("android.provider.extra.APP_PACKAGE")?;
                let package = env.call_method(&context, "getPackageName", "()Ljava/lang/String;", &[])?.l()?;
                env.call_method(&intent, "putExtra",
                    "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;",
                    &[JValue::Object(&key), JValue::Object(&package)])?;
            }
            Destination::Login(url) => {
                let link = env.new_string(url)?;
                let uri = env.call_static_method("android/net/Uri", "parse",
                    "(Ljava/lang/String;)Landroid/net/Uri;", &[JValue::Object(&link)])?.l()?;
                env.call_method(&intent, "setData", "(Landroid/net/Uri;)Landroid/content/Intent;",
                    &[JValue::Object(&uri)])?;
            }
        }
        // FLAG_ACTIVITY_NEW_TASK is required when launching from an Application.
        env.call_method(&intent, "addFlags", "(I)Landroid/content/Intent;", &[JValue::Int(0x10000000)])?;
        env.call_method(&context, "startActivity", "(Landroid/content/Intent;)V",
            &[JValue::Object(&intent)])?;
        Ok(())
    });
    if env.exception_check()? {
        env.exception_clear()?;
        anyhow::bail!("Android could not open this activity");
    }
    Ok(result?)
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
