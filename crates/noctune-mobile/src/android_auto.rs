//! Pure-Rust JNI backend for Android Auto (`YmAutoMediaService.java`).
//!
//! Loaded from `libmakepad.so` (the same native library used by the Makepad GPU UI).
//! Allows Android Auto and Android lock-screen media controls to browse Wave, Likes,
//! Playlists, Queue, and Offline tracks and control playback even headlessly.

#![cfg(target_os = "android")]

use crate::runtime;
use jni::objects::{JClass, JString};
use jni::sys::{jlong, jstring};
use jni::JNIEnv;
use std::path::PathBuf;
use noctune_os_media::mobile_bridge::{self, MobileCommand};

fn read_jstring(env: &mut JNIEnv, s: JString) -> String {
    env.get_string(&s)
        .map(|js| js.into())
        .unwrap_or_default()
}

fn to_jstring(env: &JNIEnv, s: &str) -> jstring {
    env.new_string(s)
        .map(|js| js.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_nexys_ymrust_YmAutoMediaService_nativeInitHeadless(
    mut env: JNIEnv,
    _class: JClass,
    app_context: jni::objects::JObject,
    data_dir: JString,
) {
    if let (Ok(vm), Ok(global_ctx)) = (env.get_java_vm(), env.new_global_ref(&app_context)) {
        let raw_vm = vm.get_java_vm_pointer() as *mut std::ffi::c_void;
        let raw_ctx = global_ctx.as_raw() as *mut std::ffi::c_void;
        // Leak global ref intentionally for process-lifetime ApplicationContext needed by Oboe/AAudio
        std::mem::forget(global_ctx);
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
    let json = mobile_bridge::playback_snapshot_json();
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
        _ => None,
    };
    if let Some(c) = cmd {
        let _ = mobile_bridge::send_command(c);
    }
}
